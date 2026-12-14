// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Radio "My stations": the personal list kept on the unit, the stream health checks, and the
//! pre-play probe.
//!
//! What is stored, and where:
//!
//! - `<config>/radio.json`: the personal list (an ordered list of station keys), the built-in
//!   stations the user hid, when each station was last played, and replacement stream URLs the
//!   user picked with "Find new stream". Small, edited by hand-sized operations, and kept with the
//!   rest of the configuration.
//! - `<radio dir>/health.json`: the last check of every station (when, whether it answered, since
//!   when it has not). The radio dir is `/data/tbase/radio` when the data drive is mounted and
//!   `<data>/radio` otherwise. It is a cache: losing it only means every station is checked again.
//!
//! A station key is the catalog id for a built-in station and `u:<stream url>` for a stream the
//! user added (the console's `streams.m3u`); the URL form survives a library rescan.
//!
//! A check opens the stream with `curl` (under `taskset -c 0-2 nice -n 19`, never the audio
//! CPU), reads the first few kilobytes, and closes it. A station is checked when it is first added
//! (a stream added in the console) and when it is selected for play (the console probes before
//! Play). The background re-check is the setting `radio.background_check`: "off" (default,
//! opt-in), "daily" or "weekly". It spreads one check at a time evenly over the period, oldest first, and
//! only checks a station that is a full period old (or was never checked), so there is no burst.
//! Playback is never started or touched by a check.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::radio::public_url;
use crate::state::App;
use tbase_core::netpolicy::Feature;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/radio/state", "My stations: {mine:[key], hidden:[id], played:{key:unix}, overrides:{key:{url,codec,br}}, health:{key:{checked, ok, ok_at, fail_at, since, fails, note, codec, play_ok_at, play_fail_at, play_note}}, now, check_hours, background_check, offline_days}"),
    ("PUT", "/api/v1/radio/mine", "{keys:[key]} replace the ordered personal list (reorder, remove from the list; nothing is deleted)"),
    ("POST", "/api/v1/radio/mine", "{add:[key], remove:[key], front:bool} change the personal list"),
    ("PUT", "/api/v1/radio/hidden", "{ids:[id]} replace the set of built-in stations hidden from the lists"),
    ("POST", "/api/v1/radio/played", "{key} record that a station was just played (for the Recently played sort)"),
    ("PUT", "/api/v1/radio/override", "{key, url, codec, br} use another stream for a built-in station; an empty url goes back to the built-in one"),
    ("POST", "/api/v1/radio/migrate", "{favs:[key]} one-time import of the browser's old starred list; ignored once done"),
    ("POST", "/api/v1/radio/check", "{url, key?} probe a stream now (a few seconds): {ok, note, checked, codec}; recorded when the key is a listed station"),
];

const OFFLINE_AFTER: u64 = 3 * 86400;
const MAX_KEYS: usize = 3000;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/radio/state", get(state))
        .route("/radio/mine", put(mine_put).post(mine_post))
        .route("/radio/hidden", put(hidden_put))
        .route("/radio/played", post(played))
        .route("/radio/override", put(override_put))
        .route("/radio/migrate", post(migrate))
        .route("/radio/check", post(check))
}

type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn bad(msg: &str) -> (StatusCode, Json<Value>) {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": msg })))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Over {
    url: String,
    #[serde(default)]
    codec: String,
    #[serde(default)]
    br: i64,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    mine: Vec<String>,
    #[serde(default)]
    hidden: Vec<String>,
    #[serde(default)]
    played: HashMap<String, u64>,
    #[serde(default)]
    overrides: HashMap<String, Over>,
    #[serde(default)]
    migrated: bool,
}

/// The outcome of the latest check of one station.
#[derive(Default, Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Health {
    /// Unix seconds of the latest check (0 = never).
    pub checked: u64,
    pub ok: bool,
    /// Latest time it answered with audio (0 = never seen working by this unit).
    pub ok_at: u64,
    pub fail_at: u64,
    /// When the current run of failures began (0 while it answers).
    pub since: u64,
    pub fails: u32,
    pub note: String,
    /// The format the stream really sends, sniffed from its first bytes (mp3, aac, ogg, flac,
    /// mp4; empty when not known).
    pub codec: String,
    /// The latest real play on this unit that delivered audio, and the latest that did not
    /// (the player stopped by itself or reported an error), with why. A station whose latest
    /// play failed shows "Won't play here" even while the reachability check passes.
    pub play_ok_at: u64,
    pub play_fail_at: u64,
    pub play_note: String,
}

impl Health {
    /// Fold one result in. `since` keeps the start of an unbroken run of failures.
    pub fn record(&mut self, ok: bool, note: &str, at: u64) {
        self.checked = at;
        self.ok = ok;
        self.note = note.to_string();
        if ok {
            self.ok_at = at;
            self.since = 0;
            self.fails = 0;
        } else {
            self.fail_at = at;
            if self.since == 0 {
                self.since = at;
            }
            self.fails = self.fails.saturating_add(1);
        }
    }
}

struct Store {
    saved_path: PathBuf,
    health_path: PathBuf,
    saved: Mutex<Saved>,
    health: Mutex<HashMap<String, Health>>,
}

static STORE: OnceLock<Store> = OnceLock::new();

fn store() -> Option<&'static Store> {
    STORE.get()
}

/// `/data/tbase/radio` when the data drive is mounted there (a separate filesystem from the SD
/// card, and writable); else `<data>/radio`.
pub fn radio_dir(app: &App) -> PathBuf {
    static D: OnceLock<PathBuf> = OnceLock::new();
    D.get_or_init(|| {
        if let (Ok(m), Ok(root)) = (std::fs::metadata("/data/tbase"), std::fs::metadata("/")) {
            if m.is_dir() && m.dev() != root.dev() {
                let p = PathBuf::from("/data/tbase/radio");
                if std::fs::create_dir_all(&p).is_ok() {
                    return p;
                }
            }
        }
        app.paths.data.join("radio")
    })
    .clone()
}

fn load<T: for<'a> Deserialize<'a> + Default>(p: &Path) -> T {
    match std::fs::read(p) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|_| {
            let _ = crate::paths::keep_bad_copy(p);
            T::default()
        }),
        Err(_) => T::default(),
    }
}

fn write_json<T: Serialize>(p: &Path, v: &T) {
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(b) = serde_json::to_vec(v) {
        let _ = crate::paths::write_atomic(p, &b);
    }
}

/// Valid station keys: a catalog id, or `u:` plus a public stream URL.
pub fn valid_key(k: &str) -> bool {
    match k.strip_prefix("u:") {
        Some(u) => public_url(u),
        None => {
            !k.is_empty()
                && k.len() <= 64
                && k.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        }
    }
}

fn clean_keys(v: &[String]) -> Result<Vec<String>, (StatusCode, Json<Value>)> {
    if v.len() > MAX_KEYS {
        return Err(bad("too many stations in the list"));
    }
    let mut seen = HashSet::new();
    let mut out = vec![];
    for k in v {
        let k = k.trim();
        if !valid_key(k) {
            return Err(bad("a station key is not valid"));
        }
        if seen.insert(k.to_string()) {
            out.push(k.to_string());
        }
    }
    Ok(out)
}

impl Store {
    fn save(&self) {
        write_json(&self.saved_path, &*self.saved.lock().unwrap());
    }
    fn save_health(&self) {
        write_json(&self.health_path, &*self.health.lock().unwrap());
    }
}

fn st() -> Result<&'static Store, (StatusCode, Json<Value>)> {
    store().ok_or_else(|| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "radio is still starting" })),
        )
    })
}

// ---- probe ----------------------------------------------------------------------------------

#[derive(Debug, PartialEq, Default)]
pub struct Probe {
    pub ok: bool,
    pub note: String,
    /// What the stream really sends (see `sniff_codec`).
    pub codec: String,
}

/// The audio format of the first bytes of a stream: "mp3", "aac" (ADTS), "ogg", "flac",
/// "mp4", or "" when it cannot tell. ADTS and MP3 share a sync word, so a format is only
/// named when several frames in a row agree.
pub fn sniff_codec(b: &[u8]) -> &'static str {
    if b.starts_with(b"OggS") {
        return "ogg";
    }
    if b.starts_with(b"fLaC") {
        return "flac";
    }
    if b.get(4..8) == Some(b"ftyp") {
        return "mp4";
    }
    let mut b = b;
    if b.starts_with(b"ID3") && b.len() > 10 {
        let n = ((b[6] as usize & 0x7f) << 21)
            | ((b[7] as usize & 0x7f) << 14)
            | ((b[8] as usize & 0x7f) << 7)
            | (b[9] as usize & 0x7f);
        b = b.get(10 + n..).unwrap_or(&[]);
    }
    let adts_len = |i: usize| -> Option<usize> {
        let h = b.get(i..i + 7)?;
        if h[0] != 0xFF || h[1] & 0xF6 != 0xF0 {
            return None;
        }
        let n = ((h[3] as usize & 0x03) << 11) | ((h[4] as usize) << 3) | ((h[5] as usize) >> 5);
        (n >= 7).then_some(n)
    };
    let mp3_len = |i: usize| -> Option<usize> {
        let h = b.get(i..i + 4)?;
        if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 || h[1] & 0x06 == 0 {
            return None;
        }
        let ver = (h[1] >> 3) & 3; // 3 = MPEG-1, 2 = MPEG-2, 0 = MPEG-2.5
        let layer = (h[1] >> 1) & 3; // 1 = layer III
        let bri = (h[2] >> 4) as usize;
        let sri = ((h[2] >> 2) & 3) as usize;
        if ver == 1 || layer != 1 || bri == 0 || bri == 15 || sri == 3 {
            return None;
        }
        const BR1: [u32; 15] = [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ];
        const BR2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        let sr = [44100u32, 48000, 32000][sri]
            >> if ver == 3 {
                0
            } else if ver == 2 {
                1
            } else {
                2
            };
        let br = if ver == 3 { BR1[bri] } else { BR2[bri] } * 1000;
        let pad = ((h[2] >> 1) & 1) as u32;
        let n = if ver == 3 {
            144 * br / sr + pad
        } else {
            72 * br / sr + pad
        } as usize;
        (n > 4).then_some(n)
    };
    // Three frames in a row of the same kind.
    let chain = |f: &dyn Fn(usize) -> Option<usize>, i: usize| -> bool {
        let mut at = i;
        for _ in 0..3 {
            match f(at) {
                Some(n) => at += n,
                None => return false,
            }
        }
        true
    };
    for i in 0..b.len().min(8192) {
        if b[i] != 0xFF {
            continue;
        }
        if chain(&adts_len, i) {
            return "aac";
        }
        if chain(&mp3_len, i) {
            return "mp3";
        }
    }
    ""
}

/// The format the player will assume from an address's suffix (it picks its decoder by suffix
/// before content type), or "" when the suffix says nothing.
pub fn suffix_codec(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    let Some((_, ext)) = last.rsplit_once('.') else {
        return "";
    };
    match ext.to_ascii_lowercase().as_str() {
        "mp3" | "mp2" | "mpga" => "mp3",
        "aac" | "aacp" | "adts" => "aac",
        "ogg" | "oga" | "opus" => "ogg",
        "flac" => "flac",
        "m4a" | "mp4" => "mp4",
        _ => "",
    }
}

const HINT: &str = "#tbase.";

/// The address to give the player for a stream whose format is `codec`. When the address's
/// suffix names another format (an AAC stream served at `…/voi.mp3`), the player would pick the
/// wrong decoder, read noise and stop; a fragment with the right suffix (`#tbase.aac`) makes it
/// pick the right one. A fragment is never sent to the server.
pub fn hinted(url: &str, codec: &str) -> String {
    let base = strip_hint(url);
    let have = suffix_codec(base);
    if codec.is_empty() || have.is_empty() || have == codec {
        return base.to_string();
    }
    let ext = match codec {
        "mp4" => "m4a",
        c => c,
    };
    format!("{base}{HINT}{ext}")
}

/// The station's own address, without the unit's decoder hint (for display and matching).
pub fn strip_hint(uri: &str) -> &str {
    match uri.find(HINT) {
        Some(i) => &uri[..i],
        None => uri,
    }
}

fn codec_cache() -> &'static Mutex<HashMap<String, String>> {
    static C: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The address the player should open for this stream (see `hinted`), from the latest check of
/// this address on this unit (the Radio page checks right before it plays).
pub fn play_uri(url: &str) -> String {
    let base = strip_hint(url);
    let mut codec = codec_cache()
        .lock()
        .unwrap()
        .get(base)
        .cloned()
        .unwrap_or_default();
    if codec.is_empty() {
        if let Some(s) = store() {
            let h = s.health.lock().unwrap();
            if let Some(c) = targets()
                .into_iter()
                .filter(|(_, u)| u == base)
                .find_map(|(k, _)| h.get(&k).map(|x| x.codec.clone()).filter(|c| !c.is_empty()))
            {
                codec = c;
            }
        }
    }
    hinted(base, &codec)
}

/// The outcome of a real play of `url` on this unit: kept on every station with that address
/// so its card shows "Won't play here" at once (not after days of failed checks).
pub fn note_play(url: &str, ok: bool, note: &str) {
    let Some(s) = store() else { return };
    let base = strip_hint(url);
    let at = now();
    let keys: Vec<String> = targets()
        .into_iter()
        .filter(|(_, u)| u == base)
        .map(|(k, _)| k)
        .collect();
    if keys.is_empty() {
        return;
    }
    {
        let mut h = s.health.lock().unwrap();
        for k in keys {
            let e = h.entry(k).or_default();
            if ok {
                e.play_ok_at = at;
            } else {
                e.play_fail_at = at;
                e.play_note = note.to_string();
            }
        }
    }
    s.save_health();
}

fn looks_like_audio(b: &[u8]) -> bool {
    b.starts_with(b"ID3")
        || b.starts_with(b"OggS")
        || b.starts_with(b"fLaC")
        || b.starts_with(b"RIFF")
        || b.windows(4)
            .take(4096)
            .any(|w| w[0] == 0xFF && (w[1] & 0xE0) == 0xE0 && (w[1] & 0x06) != 0x00 && w[2] != 0xFF)
        || b.get(4..8) == Some(b"ftyp")
}

/// Judge the bytes curl printed with `-i` (every redirect's header block, then the body).
pub fn judge(buf: &[u8]) -> Probe {
    let fail = |n: &str| Probe {
        ok: false,
        note: n.to_string(),
        codec: String::new(),
    };
    if buf.is_empty() {
        return fail("no answer");
    }
    let mut rest = buf;
    let (status, ctype);
    loop {
        let Some(i) = rest.windows(4).position(|w| w == b"\r\n\r\n") else {
            return fail("no answer");
        };
        let head = String::from_utf8_lossy(&rest[..i]).to_string();
        let mut lines = head.lines();
        let st = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse().ok())
            .unwrap_or(0u16);
        let ct = lines
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.trim().to_ascii_lowercase())
            .unwrap_or_default();
        rest = &rest[i + 4..];
        if !(rest.starts_with(b"HTTP/") || rest.starts_with(b"ICY ")) {
            (status, ctype) = (st, ct);
            break;
        }
    }
    if !(200..300).contains(&status) {
        return fail(&format!("answered {status}"));
    }
    if ctype.starts_with("text/html") {
        return fail("a web page, not audio");
    }
    if rest.starts_with(b"[playlist]") || rest.starts_with(b"#EXTM3U") {
        return Probe {
            ok: true,
            note: "playlist".into(),
            codec: String::new(),
        };
    }
    if rest.len() < 2048 {
        return fail("sent too little audio");
    }
    let audio_ct = ctype.contains("audio")
        || ctype.contains("ogg")
        || ctype.contains("mpeg")
        || ctype.contains("aac");
    if audio_ct || looks_like_audio(rest) {
        Probe {
            ok: true,
            note: String::new(),
            codec: sniff_codec(rest).to_string(),
        }
    } else {
        fail("not audio")
    }
}

/// Check `url` for `f`, or why the network policy does not allow it (then nothing is
/// opened and nothing is recorded: offline mode never marks a station as failing).
pub fn probe_for(f: Feature, url: &str) -> Result<Probe, String> {
    let st = APP.get().map(|a| a.settings()).unwrap_or_default();
    let cmd = crate::net::curl(&st, f, true)?;
    Ok(probe(cmd, url))
}

/// Open the stream, read about 12 KB, close. Blocks for at most ~10 s.
fn probe(mut cmd: Command, url: &str) -> Probe {
    if !public_url(url) {
        return Probe {
            ok: false,
            note: "not a public address".into(),
            ..Default::default()
        };
    }
    let mut child = match cmd
        .args([
            "-sS",
            "-i",
            "-L",
            "-m",
            "9",
            "--connect-timeout",
            "5",
            "--max-redirs",
            "5",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "-A",
            "trillium-base-radio/1",
            "-H",
            "Icy-MetaData: 0",
            url,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => {
            return Probe {
                ok: false,
                note: "could not run the check".into(),
                ..Default::default()
            }
        }
    };
    let mut buf = Vec::with_capacity(16384);
    if let Some(mut out) = child.stdout.take() {
        let mut chunk = [0u8; 4096];
        while buf.len() < 14000 {
            match out.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let mut r = judge(&buf);
    if !r.codec.is_empty() {
        let have = suffix_codec(url);
        if !have.is_empty() && have != r.codec {
            r.note = format!(
                "sends {} at a .{} address (played as {})",
                r.codec.to_uppercase(),
                url.split(['?', '#'])
                    .next()
                    .unwrap_or("")
                    .rsplit('.')
                    .next()
                    .unwrap_or(""),
                r.codec.to_uppercase()
            );
        }
        codec_cache()
            .lock()
            .unwrap()
            .insert(url.to_string(), r.codec.clone());
    }
    r
}

// ---- background pass ------------------------------------------------------------------------

/// Every station the unit knows how to reach: (key, url, built-in). Overrides win.
fn targets() -> Vec<(String, String)> {
    static CAT: OnceLock<Vec<(String, String)>> = OnceLock::new();
    let cat = CAT.get_or_init(|| {
        let v: Value = crate::assets::get("/data/radio-stations.json")
            .and_then(|(_, b)| serde_json::from_slice(b).ok())
            .unwrap_or_default();
        v["stations"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| {
                        Some((
                            s["id"].as_str()?.to_string(),
                            s["url"].as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    let Some(s) = store() else { return vec![] };
    let saved = s.saved.lock().unwrap().clone();
    let mut out: Vec<(String, String)> = cat
        .iter()
        .map(|(k, u)| {
            (
                k.clone(),
                saved
                    .overrides
                    .get(k)
                    .map(|o| o.url.clone())
                    .unwrap_or_else(|| u.clone()),
            )
        })
        .collect();
    let mut have: HashSet<String> = out.iter().map(|(k, _)| k.clone()).collect();
    let streams = s
        .saved_path
        .parent()
        .map(|d| d.join("music/streams.m3u"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| tbase_music::m3u::parse(&t))
        .unwrap_or_default();
    for e in streams {
        let k = format!("u:{}", e.url);
        if have.insert(k.clone()) {
            out.push((k, e.url));
        }
    }
    for k in &saved.mine {
        if k.starts_with("u:") && have.insert(k.clone()) {
            out.push((k.clone(), k[2..].to_string()));
        }
    }
    out
}

/// Pick the station due for a background re-check: the one checked longest ago among those a full
/// `period` old or never checked. A listed (My stations) station that is due goes first. None
/// when nothing is due, so a station is never checked more often than the period.
fn pick(
    t: &[(String, String)],
    health: &HashMap<String, Health>,
    mine: &[String],
    at: u64,
    period: u64,
) -> Option<(String, String)> {
    let age = |k: &String| health.get(k).map(|h| h.checked).unwrap_or(0);
    let due = |k: &String| {
        let c = age(k);
        c == 0 || at.saturating_sub(c) >= period
    };
    let listed: HashSet<&String> = mine.iter().collect();
    let first = t
        .iter()
        .filter(|(k, _)| listed.contains(k) && due(k))
        .min_by_key(|(k, _)| age(k));
    first
        .or_else(|| t.iter().filter(|(k, _)| due(k)).min_by_key(|(k, _)| age(k)))
        .cloned()
}

/// Seconds between two background checks of one station, from the setting; None when off.
fn background_period() -> (String, Option<u64>) {
    let mode = APP
        .get()
        .map(|a| a.settings().radio.background_check.clone())
        .unwrap_or_else(|| "off".into());
    let p = match mode.as_str() {
        "off" => None,
        "daily" => Some(86400),
        "weekly" => Some(7 * 86400),
        _ => None,
    };
    (if p.is_none() { "off".into() } else { mode }, p)
}

static APP: OnceLock<Arc<App>> = OnceLock::new();

/// Check one stream in the background and record it under `key` (a stream just added).
pub fn check_added(key: String, url: String) {
    tokio::spawn(async move {
        let Some(s) = store() else { return };
        let _slot = crate::radio::net_slots().acquire().await;
        let Ok(Ok(r)) =
            tokio::task::spawn_blocking(move || probe_for(Feature::StationAdded, &url)).await
        else {
            return;
        };
        {
            let mut h = s.health.lock().unwrap();
            let e = h.entry(key).or_default();
            e.record(r.ok, &r.note, now());
            if !r.codec.is_empty() {
                e.codec = r.codec.clone();
            }
        }
        s.save_health();
    });
}

pub fn start(app: Arc<App>) {
    let dir = radio_dir(&app);
    let s = Store {
        saved_path: app.paths.config.join("radio.json"),
        health_path: dir.join("health.json"),
        saved: Mutex::new(Saved::default()),
        health: Mutex::new(HashMap::new()),
    };
    *s.saved.lock().unwrap() = load(&s.saved_path);
    *s.health.lock().unwrap() = load(&s.health_path);
    if STORE.set(s).is_err() {
        return;
    }
    // Logos cached by an earlier build under <data>/radio-art move to the radio dir.
    let old = app.paths.data.join("radio-art");
    let new = dir.join("art");
    if old != new && old.is_dir() {
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&new);
            if let Ok(rd) = std::fs::read_dir(&old) {
                for e in rd.flatten() {
                    let to = new.join(e.file_name());
                    if !to.exists() {
                        let _ = std::fs::copy(e.path(), &to);
                    }
                    if to.exists() {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
            let _ = std::fs::remove_dir(&old);
        });
    }
    let _ = APP.set(app);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(120)).await;
        let mut since_save = 0u32;
        loop {
            let (_, period) = background_period();
            // Off, or offline mode on: no background checks (and no "checked" times recorded).
            let allowed = APP
                .get()
                .is_some_and(|a| a.settings().net_allows(Feature::RadioCheck).is_ok());
            let Some(period) = period.filter(|_| allowed) else {
                tokio::time::sleep(Duration::from_secs(300)).await;
                continue;
            };
            let s = store().expect("store set");
            let t = targets();
            if t.is_empty() {
                tokio::time::sleep(Duration::from_secs(600)).await;
                continue;
            }
            // One check at a time, spread evenly over the period (at most one a minute when
            // stations are newly due, at most one every six hours when the list is short).
            let gap = (period / t.len() as u64).clamp(60, 6 * 3600);
            let (health, mine) = (
                s.health.lock().unwrap().clone(),
                s.saved.lock().unwrap().mine.clone(),
            );
            if let Some((k, u)) = pick(&t, &health, &mine, now(), period) {
                let _slot = crate::radio::net_slots().acquire().await;
                let r =
                    match tokio::task::spawn_blocking(move || probe_for(Feature::RadioCheck, &u))
                        .await
                    {
                        Ok(Ok(r)) => r,
                        Ok(Err(_)) => continue,
                        Err(_) => Probe {
                            ok: false,
                            note: "check failed".into(),
                            codec: String::new(),
                        },
                    };
                {
                    let mut h = s.health.lock().unwrap();
                    let e = h.entry(k).or_default();
                    e.record(r.ok, &r.note, now());
                    if !r.codec.is_empty() {
                        e.codec = r.codec.clone();
                    }
                }
                since_save += 1;
                if since_save >= 20 {
                    s.save_health();
                    since_save = 0;
                }
                tokio::time::sleep(Duration::from_secs(gap)).await;
            } else {
                // Nothing due: wait until the oldest check reaches the period (bounded).
                let oldest = t
                    .iter()
                    .map(|(k, _)| health.get(k).map(|h| h.checked).unwrap_or(0))
                    .min()
                    .unwrap_or(0);
                let wait = (oldest + period).saturating_sub(now()).clamp(60, 6 * 3600);
                tokio::time::sleep(Duration::from_secs(wait)).await;
            }
        }
    });
}

// ---- handlers -------------------------------------------------------------------------------

async fn state() -> R {
    let s = st()?;
    let saved = s.saved.lock().unwrap().clone();
    let health = s.health.lock().unwrap().clone();
    Ok(Json(json!({
        "mine": saved.mine, "hidden": saved.hidden, "played": saved.played, "overrides": saved.overrides, "migrated": saved.migrated,
        "health": health, "now": now(), "background_check": background_period().0, "check_hours": background_period().1.map(|p| p / 3600), "offline_days": OFFLINE_AFTER / 86400,
    })))
}

#[derive(Deserialize)]
struct KeysBody {
    keys: Vec<String>,
}

async fn mine_put(Json(b): Json<KeysBody>) -> R {
    let s = st()?;
    let keys = clean_keys(&b.keys)?;
    s.saved.lock().unwrap().mine = keys.clone();
    s.save();
    Ok(Json(json!({ "ok": true, "mine": keys })))
}

#[derive(Deserialize)]
struct EditBody {
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
    #[serde(default)]
    front: bool,
}

async fn mine_post(Json(b): Json<EditBody>) -> R {
    let s = st()?;
    let add = clean_keys(&b.add)?;
    let remove: HashSet<String> = clean_keys(&b.remove)?.into_iter().collect();
    let mut g = s.saved.lock().unwrap();
    g.mine.retain(|k| !remove.contains(k));
    for k in add
        .iter()
        .rev()
        .filter(|k| !g.mine.contains(k))
        .cloned()
        .collect::<Vec<_>>()
    {
        if b.front {
            g.mine.insert(0, k);
        }
    }
    if !b.front {
        for k in add {
            if !g.mine.contains(&k) {
                g.mine.push(k);
            }
        }
    }
    let mine = g.mine.clone();
    drop(g);
    s.save();
    Ok(Json(json!({ "ok": true, "mine": mine })))
}

#[derive(Deserialize)]
struct IdsBody {
    ids: Vec<String>,
}

async fn hidden_put(Json(b): Json<IdsBody>) -> R {
    let s = st()?;
    let ids: Vec<String> = clean_keys(&b.ids)?
        .into_iter()
        .filter(|k| !k.starts_with("u:"))
        .collect();
    s.saved.lock().unwrap().hidden = ids.clone();
    s.save();
    Ok(Json(json!({ "ok": true, "hidden": ids })))
}

#[derive(Deserialize)]
struct KeyBody {
    key: String,
}

async fn played(Json(b): Json<KeyBody>) -> R {
    let s = st()?;
    if !valid_key(&b.key) {
        return Err(bad("a station key is not valid"));
    }
    let mut g = s.saved.lock().unwrap();
    g.played.insert(b.key, now());
    if g.played.len() > 400 {
        let mut v: Vec<(String, u64)> = g.played.drain().collect();
        v.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
        v.truncate(300);
        g.played = v.into_iter().collect();
    }
    drop(g);
    s.save();
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct OverBody {
    key: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    codec: String,
    #[serde(default)]
    br: i64,
}

async fn override_put(Json(b): Json<OverBody>) -> R {
    let s = st()?;
    if !valid_key(&b.key) || b.key.starts_with("u:") {
        return Err(bad("only a built-in station can use another stream"));
    }
    let url = b.url.trim().to_string();
    if !url.is_empty() && !public_url(&url) {
        return Err(bad("the stream address is not a public http(s) address"));
    }
    {
        let mut g = s.saved.lock().unwrap();
        if url.is_empty() {
            g.overrides.remove(&b.key);
        } else {
            g.overrides.insert(
                b.key.clone(),
                Over {
                    url,
                    codec: b.codec.chars().take(12).collect(),
                    br: b.br.clamp(0, 5000),
                },
            );
        }
    }
    s.health.lock().unwrap().remove(&b.key);
    s.save();
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct FavsBody {
    favs: Vec<String>,
}

async fn migrate(Json(b): Json<FavsBody>) -> R {
    let s = st()?;
    let favs: Vec<String> = b
        .favs
        .into_iter()
        .filter(|k| valid_key(k))
        .take(500)
        .collect();
    let mut g = s.saved.lock().unwrap();
    if !g.migrated {
        for k in favs {
            if !g.mine.contains(&k) {
                g.mine.push(k);
            }
        }
        g.migrated = true;
    }
    let mine = g.mine.clone();
    drop(g);
    s.save();
    Ok(Json(json!({ "ok": true, "mine": mine })))
}

#[derive(Deserialize)]
struct CheckBody {
    url: String,
    #[serde(default)]
    key: Option<String>,
}

async fn check(Json(b): Json<CheckBody>) -> R {
    let s = st()?;
    if !public_url(&b.url) {
        return Err(bad("the stream address is not a public http(s) address"));
    }
    let url = b.url.clone();
    let _slot = crate::radio::net_slots()
        .acquire()
        .await
        .map_err(|_| bad("busy"))?;
    // The check just before or after Play: the owner's own request, allowed in offline mode.
    let r = tokio::task::spawn_blocking(move || probe_for(Feature::RadioPlay, &url))
        .await
        .map_err(|_| bad("check failed"))?
        .map_err(|e| bad(&e))?;
    let at = now();
    if let Some(k) = b.key.filter(|k| valid_key(k)) {
        {
            let mut h = s.health.lock().unwrap();
            let e = h.entry(k).or_default();
            e.record(r.ok, &r.note, at);
            if !r.codec.is_empty() {
                e.codec = r.codec.clone();
            }
        }
        s.save_health();
    }
    Ok(Json(
        json!({ "ok": r.ok, "note": r.note, "checked": at, "codec": r.codec }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(head: &str, body: &[u8]) -> Vec<u8> {
        let mut v = head.replace('\n', "\r\n").into_bytes();
        v.extend_from_slice(b"\r\n\r\n");
        v.extend_from_slice(body);
        v
    }

    #[test]
    fn judging_streams() {
        let mp3: Vec<u8> = [&b"ID3"[..], &[0u8; 4000]].concat();
        assert!(judge(&resp("HTTP/1.1 200 OK\nContent-Type: audio/mpeg", &mp3)).ok);
        assert!(judge(&resp("ICY 200 OK\nicy-name: x", &mp3)).ok);
        // a redirect's header block comes first
        let two = [
            resp("HTTP/1.1 302 Found\nLocation: http://x/", b"").as_slice(),
            &resp(
                "HTTP/2 200\ncontent-type: application/ogg",
                &b"OggS"
                    .iter()
                    .chain([0u8; 3000].iter())
                    .copied()
                    .collect::<Vec<u8>>(),
            ),
        ]
        .concat();
        assert!(judge(&two).ok);
        assert_eq!(
            judge(&resp("HTTP/1.1 404 Not Found", b"x")).note,
            "answered 404"
        );
        assert_eq!(
            judge(&resp(
                "HTTP/1.1 200 OK\nContent-Type: text/html",
                &[b'a'; 5000]
            ))
            .note,
            "a web page, not audio"
        );
        assert_eq!(
            judge(&resp("HTTP/1.1 200 OK\nContent-Type: audio/mpeg", b"short")).note,
            "sent too little audio"
        );
        assert_eq!(
            judge(&resp(
                "HTTP/1.1 200 OK\nContent-Type: application/octet-stream",
                &[7u8; 5000]
            ))
            .note,
            "not audio"
        );
        assert!(
            judge(&resp(
                "HTTP/1.1 200 OK\nContent-Type: audio/x-scpls",
                b"[playlist]\nFile1=http://x"
            ))
            .ok
        );
        assert_eq!(judge(b"").note, "no answer");
    }

    #[test]
    fn health_runs() {
        let mut h = Health::default();
        h.record(false, "no answer", 100);
        h.record(false, "no answer", 200);
        assert_eq!((h.since, h.fails, h.fail_at), (100, 2, 200));
        h.record(true, "", 300);
        assert_eq!((h.since, h.fails, h.ok_at, h.ok), (0, 0, 300, true));
        h.record(false, "x", 400);
        assert_eq!(h.since, 400);
    }

    #[test]
    fn keys() {
        assert!(
            valid_key("nts1") && valid_key("u:https://example.org/stream") && valid_key("a.b-c_d")
        );
        for k in [
            "",
            "a b",
            "u:http://127.0.0.1/x",
            "u:ftp://x.org/a",
            "../x",
            "a/b",
        ] {
            assert!(!valid_key(k), "{k}");
        }
    }

    #[test]
    fn picks_oldest_due_only_listed_first() {
        let week = 7 * 86400;
        let t: Vec<(String, String)> = ["a", "b", "c"]
            .iter()
            .map(|k| (k.to_string(), format!("http://x.org/{k}")))
            .collect();
        let mut h = HashMap::new();
        h.insert(
            "a".to_string(),
            Health {
                checked: 900,
                ..Default::default()
            },
        );
        h.insert(
            "b".to_string(),
            Health {
                checked: 500,
                ..Default::default()
            },
        );
        h.insert(
            "c".to_string(),
            Health {
                checked: 800,
                ..Default::default()
            },
        );
        // None is a week old: nothing is due, so the background pass waits.
        assert!(pick(&t, &h, &[], 1000, week).is_none());
        let now = week + 850;
        assert_eq!(pick(&t, &h, &[], now, week).unwrap().0, "b");
        assert_eq!(pick(&t, &h, &["c".to_string()], now, week).unwrap().0, "c");
        // A listed station that is not due does not jump the queue.
        assert_eq!(
            pick(&t, &h, &["c".to_string()], week + 750, week)
                .unwrap()
                .0,
            "b"
        );
        // Never checked counts as due; daily is a day.
        assert!(pick(&t, &HashMap::new(), &[], 1000, 86400)
            .unwrap()
            .1
            .starts_with("http"));
    }

    #[test]
    fn sniffs_the_real_format() {
        // ADTS AAC frames (the Voice of Indonesia stream starts like this), length 0x1A0 each.
        let frame = |n: usize| {
            let mut f = vec![
                0xFF,
                0xF1,
                0x50,
                0x80 | ((n >> 11) as u8 & 3),
                (n >> 3) as u8,
                ((n & 7) << 5) as u8 | 0x1F,
                0xFC,
            ];
            f.resize(n, 0x21);
            f
        };
        let aac: Vec<u8> = [
            vec![0x12u8; 207],
            frame(416),
            frame(416),
            frame(416),
            frame(416),
        ]
        .concat();
        assert_eq!(sniff_codec(&aac), "aac");
        // MPEG-1 layer III, 128 kbit/s, 44.1 kHz: 417-byte frames.
        let mf = |pad: u8| {
            let mut f = vec![0xFF, 0xFB, 0x90 | (pad << 1), 0x64];
            f.resize(417 + pad as usize, 0);
            f
        };
        let mp3: Vec<u8> = [mf(0), mf(0), mf(0), mf(0)].concat();
        assert_eq!(sniff_codec(&mp3), "mp3");
        assert_eq!(sniff_codec(b"OggS\0\0"), "ogg");
        assert_eq!(sniff_codec(&[7u8; 3000]), "");
    }

    #[test]
    fn decoder_hint_only_when_the_suffix_lies() {
        let u = "https://stream-node0.rri.co.id/streaming/25/9125/voi.mp3";
        assert_eq!(suffix_codec(u), "mp3");
        assert_eq!(hinted(u, "aac"), format!("{u}#tbase.aac"));
        assert_eq!(strip_hint(&hinted(u, "aac")), u);
        assert_eq!(hinted(u, "mp3"), u);
        assert_eq!(hinted(u, ""), u);
        assert_eq!(hinted("https://x.org/live", "aac"), "https://x.org/live");
        assert_eq!(
            hinted("https://x.org/a.aac?x=1.mp3", "aac"),
            "https://x.org/a.aac?x=1.mp3"
        );
        assert_eq!(hinted(&hinted(u, "aac"), "aac"), format!("{u}#tbase.aac"));
    }

    #[test]
    fn old_health_files_still_load() {
        let h: HashMap<String, Health> = serde_json::from_str(
            r#"{"a":{"checked":5,"ok":true,"ok_at":5,"fail_at":0,"since":0,"fails":0,"note":""}}"#,
        )
        .unwrap();
        assert_eq!(h["a"].play_fail_at, 0);
    }
}
