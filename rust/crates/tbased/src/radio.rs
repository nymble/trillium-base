// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Radio page helpers: a station-logo cache and a directory search.
//!
//! Playing a station needs nothing here (the console asks MPD to play the stream URL through
//! `/music/play`). These two endpoints serve the page around it:
//!
//! - `GET /radio/art?u=<image url>`: a station logo. The unit fetches it once with `curl`, keeps
//!   it under `<radio dir>/art/` (the data drive when mounted, else `<data>/radio/`), and serves it from disk from then on, so a page view never
//!   reaches out to a station's website and a logo still shows when the network is down. A
//!   failed fetch is remembered for six hours so a dead logo is not retried on every view.
//! - `GET /radio/search`: a proxy for the public radio-browser.info directory (no key, no
//!   login), trimmed to what a card shows. Nothing is saved from it unless the user adds a
//!   station.
//!
//! Network work runs under `taskset -c 0-2 nice -n 19`, so it never lands on the audio CPU, and
//! at most three fetches run at once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::App;
use tbase_core::netpolicy::Feature;
use tbase_core::settings::Settings;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/radio/art?u=", "A station logo: fetched once from the given http(s) image URL, cached on the unit, then served from disk (404 when there is none)"),
    ("GET", "/api/v1/radio/search?q=&tag=&country=&limit=", "Search the public radio-browser.info directory for working stations: {stations:[{name, url, home, logo, tags, cc, place, codec, br, votes}]}"),
];

const UA: &str = "trillium-base-radio/1";
const MAX_IMG: usize = 1_500_000;
const MAX_CACHED: usize = 3000;
const MISS_TTL: Duration = Duration::from_secs(6 * 3600);
const SEARCH_TTL: Duration = Duration::from_secs(600);
const DIRECTORY: &[&str] = &["de1", "de2", "fi1", "nl1", "at1"];

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/radio/art", get(art))
        .route("/radio/search", get(search))
}

type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn fail(code: StatusCode, msg: &str) -> (StatusCode, Json<Value>) {
    (code, Json(json!({ "error": msg })))
}

/// `taskset -c 0-2 nice -n 19 curl …`: never the audio CPU, lowest priority, and only when the
/// network policy allows `f`.
fn curl(st: &Settings, f: Feature, args: &[&str]) -> Option<Vec<u8>> {
    let out = crate::net::curl(st, f, true)
        .ok()?
        .args([
            "-sSLf",
            "-m",
            "15",
            "--max-redirs",
            "4",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "-A",
            UA,
        ])
        .args(args)
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

pub fn net_slots() -> &'static tokio::sync::Semaphore {
    static S: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    S.get_or_init(|| tokio::sync::Semaphore::new(3))
}

/// A stable name for a cache file (FNV-1a, 64 bit): collisions only cost a wrong logo.
fn key(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// Only plain http(s) URLs to a public-looking host: no user info, no local names, no private or
/// loopback addresses. (The console token is needed to call this at all; this is a second guard.)
pub fn public_url(u: &str) -> bool {
    if u.len() > 600 || u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let rest = match u
        .strip_prefix("https://")
        .or_else(|| u.strip_prefix("http://"))
    {
        Some(r) => r,
        None => return false,
    };
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    if auth.is_empty() || auth.contains('@') || auth.starts_with('[') {
        return false;
    }
    let host = auth
        .rsplit_once(':')
        .map(|(h, p)| {
            if p.chars().all(|c| c.is_ascii_digit()) {
                h
            } else {
                auth
            }
        })
        .unwrap_or(auth)
        .to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".localdomain")
        || host.ends_with(".internal")
        || host.ends_with(".lan")
        || !host.contains('.')
    {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v) => {
                !(v.is_private()
                    || v.is_loopback()
                    || v.is_link_local()
                    || v.is_unspecified()
                    || v.is_broadcast()
                    || v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]))
            }
            std::net::IpAddr::V6(_) => false,
        };
    }
    true
}

/// The image type from its first bytes, or None when it is not an image we serve.
pub fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(&[0, 0, 1, 0]) {
        Some("image/x-icon")
    } else {
        let head = String::from_utf8_lossy(&b[..b.len().min(512)]).to_ascii_lowercase();
        let t = head.trim_start_matches('\u{feff}').trim_start();
        (t.starts_with("<svg") || (t.starts_with("<?xml") && t.contains("<svg")))
            .then_some("image/svg+xml")
    }
}

/// Logo cache: `<radio dir>/art` (on the data drive when it is mounted).
fn dir(app: &App) -> PathBuf {
    crate::radio_state::radio_dir(app).join("art")
}

fn image_response(ct: &'static str, bytes: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "private, max-age=2592000, immutable"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'; sandbox",
            ),
        ],
        bytes,
    )
        .into_response()
}

/// Keep the cache bounded: when it holds more than MAX_CACHED files, drop the oldest quarter.
fn prune(d: &Path) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    let mut files: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= MAX_CACHED {
        return;
    }
    files.sort();
    for (_, p) in files.into_iter().take(MAX_CACHED / 4) {
        let _ = std::fs::remove_file(p);
    }
}

#[derive(Deserialize)]
struct ArtQ {
    u: Option<String>,
}

async fn art(State(app): State<Arc<App>>, Query(q): Query<ArtQ>) -> Response {
    let url = q.u.unwrap_or_default();
    if !public_url(&url) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let d = dir(&app);
    let k = key(&url);
    let img = d.join(format!("{k}.img"));
    let miss = d.join(format!("{k}.none"));
    // Art already on the unit is served from disk, online or not.
    if let Ok(b) = std::fs::read(&img) {
        if let Some(ct) = sniff(&b) {
            return image_response(ct, b);
        }
    }
    if recent_miss(&miss) {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Not on the unit yet: fetch it only when radio cover art is allowed (and offline mode is
    // off); otherwise the page keeps the station logo or its placeholder.
    let st = app.settings();
    if st.net_allows(Feature::RadioArt).is_err() {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Never queue behind other network work for long: the page shows its placeholder.
    let Ok(Ok(_slot)) = tokio::time::timeout(SLOT_WAIT, net_slots().acquire()).await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let got = tokio::task::spawn_blocking(move || {
        let _ = std::fs::create_dir_all(&d);
        let out = fetch_art(&st, &url);
        match judge_art(out) {
            Art::Image(ct, body) => {
                let tmp = d.join(format!("{k}.tmp"));
                if std::fs::write(&tmp, &body).is_ok() && std::fs::rename(&tmp, &img).is_ok() {
                    let _ = std::fs::remove_file(&miss);
                    prune(&d);
                }
                Some((ct, body))
            }
            Art::Miss(why) => {
                let _ = std::fs::write(&miss, why.marker());
                None
            }
        }
    })
    .await
    .ok()
    .flatten();
    match got {
        Some((ct, b)) => image_response(ct, b),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// How long the page may wait for a free network slot before it shows its placeholder.
const SLOT_WAIT: Duration = Duration::from_secs(2);
/// After a network failure (no network, DNS, timeout) try again soon; the art may be fine.
const NET_MISS_TTL: Duration = Duration::from_secs(10 * 60);

/// Why there is no art for a URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissWhy {
    /// No network, DNS failure, refused connection or timeout: retried after NET_MISS_TTL.
    Network,
    /// HTTP error, not an image, empty, or too large: retried after MISS_TTL.
    Bad,
}

impl MissWhy {
    fn marker(self) -> &'static [u8] {
        match self {
            MissWhy::Network => b"net",
            MissWhy::Bad => b"bad",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Art {
    Image(&'static str, Vec<u8>),
    Miss(MissWhy),
}

fn recent_miss(miss: &Path) -> bool {
    let Ok(m) = std::fs::metadata(miss) else {
        return false;
    };
    let ttl = if std::fs::read(miss).map(|b| b == b"net").unwrap_or(false) {
        NET_MISS_TTL
    } else {
        MISS_TTL
    };
    m.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < ttl)
}

/// One short fetch: 3 s to connect, 8 s in all, at most MAX_IMG bytes, http(s) only.
/// `Err(curl exit code)` when curl failed (`None` when it could not run).
fn fetch_art(st: &Settings, url: &str) -> Result<Vec<u8>, Option<i32>> {
    let max = MAX_IMG.to_string();
    let mut c = crate::net::curl(st, Feature::RadioArt, true).map_err(|_| None)?;
    c.args([
        "-sSf",
        "-L",
        "--connect-timeout",
        "3",
        "-m",
        "8",
        "--max-redirs",
        "4",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "-A",
        UA,
        "--max-filesize",
        &max,
        url,
    ]);
    let o = c.output().map_err(|_| None)?;
    if o.status.success() {
        Ok(o.stdout)
    } else {
        Err(o.status.code())
    }
}

/// What a fetch result means for the page. Pure, so every failure path is tested.
pub fn judge_art(r: Result<Vec<u8>, Option<i32>>) -> Art {
    match r {
        // curl: 5 proxy, 6 host (DNS), 7 connect, 28 timeout, 35 TLS, 52 empty reply,
        // 55/56 send/receive failure. All mean "the network", not "this URL".
        Err(Some(5 | 6 | 7 | 28 | 35 | 52 | 55 | 56)) | Err(None) => Art::Miss(MissWhy::Network),
        // 22 HTTP error (-f), 63 over --max-filesize, anything else: this URL has no art.
        Err(Some(_)) => Art::Miss(MissWhy::Bad),
        Ok(b) if b.is_empty() || b.len() > MAX_IMG => Art::Miss(MissWhy::Bad),
        Ok(b) => match sniff(&b) {
            Some(ct) => Art::Image(ct, b),
            None => Art::Miss(MissWhy::Bad),
        },
    }
}

/// The cover a stream announces in its title, when it carries one (some broadcasters add
/// `amgArtworkURL="http://..."`). Only a public http(s) image address is kept; the title text
/// itself is never shown from here.
pub fn announced_art(raw_title: &str) -> Option<String> {
    for key in ["amgArtworkURL=\"", "artworkURL=\"", "StreamUrl='"] {
        if let Some(i) = raw_title.find(key) {
            let rest = &raw_title[i + key.len()..];
            let u = rest.split(['"', '\'']).next().unwrap_or("").trim();
            let lower = u.to_ascii_lowercase();
            let looks_image = [".jpg", ".jpeg", ".png", ".webp", ".gif"]
                .iter()
                .any(|e| lower.split(['?', '#']).next().unwrap_or("").ends_with(e))
                || key.starts_with("amg")
                || key.starts_with("artwork");
            if public_url(u) && looks_image {
                return Some(u.to_string());
            }
        }
    }
    None
}

#[derive(Deserialize)]
struct SearchQ {
    q: Option<String>,
    tag: Option<String>,
    country: Option<String>,
    limit: Option<usize>,
}

/// Percent-encode one query value.
fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn cache() -> &'static Mutex<HashMap<String, (Instant, Value)>> {
    static C: OnceLock<Mutex<HashMap<String, (Instant, Value)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Trim one radio-browser record to what a card needs; None when it can't be played here.
fn card(r: &Value) -> Option<Value> {
    let s = |k: &str| {
        r.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let url = s("url_resolved");
    let url = if url.is_empty() { s("url") } else { url };
    if !(url.starts_with("http://") || url.starts_with("https://"))
        || r.get("hls").and_then(Value::as_i64).unwrap_or(0) != 0
    {
        return None;
    }
    let name = s("name");
    if name.is_empty() {
        return None;
    }
    let tags: Vec<String> = s("tags")
        .split(',')
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty() && t.len() < 24)
        .take(4)
        .collect();
    let (state, country) = (s("state"), s("country"));
    let place = [state, country]
        .iter()
        .filter(|x| !x.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let logo = s("favicon");
    Some(json!({
        "name": name,
        "url": url,
        "home": s("homepage"),
        "logo": if logo.starts_with("http") { Value::String(logo) } else { Value::Null },
        "tags": tags,
        "cc": s("countrycode"),
        "place": place,
        "codec": s("codec"),
        "br": r.get("bitrate").and_then(Value::as_i64).unwrap_or(0),
        "votes": r.get("votes").and_then(Value::as_i64).unwrap_or(0),
    }))
}

async fn search(State(app): State<Arc<App>>, Query(q): Query<SearchQ>) -> R {
    let st = app.settings();
    st.net_allows(Feature::RadioDirectory)
        .map_err(|e| fail(StatusCode::FORBIDDEN, &e))?;
    let text = q.q.unwrap_or_default().trim().to_string();
    let tag = q.tag.unwrap_or_default().trim().to_string();
    let cc = q.country.unwrap_or_default().trim().to_ascii_uppercase();
    let limit = q.limit.unwrap_or(40).clamp(5, 80);
    if text.chars().count() > 80
        || tag.chars().count() > 40
        || !(cc.is_empty() || (cc.len() == 2 && cc.chars().all(|c| c.is_ascii_alphabetic())))
    {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "search is too long or the country is not a two-letter code",
        ));
    }
    if text.is_empty() && tag.is_empty() && cc.is_empty() {
        return Err(fail(
            StatusCode::BAD_REQUEST,
            "type a station name, a genre or a country",
        ));
    }
    let ck = format!("{text}\u{1}{tag}\u{1}{cc}\u{1}{limit}");
    if let Some((at, v)) = cache().lock().unwrap().get(&ck) {
        if at.elapsed() < SEARCH_TTL {
            return Ok(Json(v.clone()));
        }
    }
    let mut qs = format!(
        "hidebroken=true&order=clickcount&reverse=true&limit={}",
        limit * 2
    );
    if !text.is_empty() {
        qs += &format!("&name={}", pct(&text));
    }
    if !tag.is_empty() {
        qs += &format!("&tag={}&tagExact=false", pct(&tag));
    }
    if !cc.is_empty() {
        qs += &format!("&countrycode={cc}");
    }
    let _slot = net_slots()
        .acquire()
        .await
        .map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, "busy"))?;
    let body = tokio::task::spawn_blocking(move || {
        DIRECTORY.iter().find_map(|h| {
            curl(
                &st,
                Feature::RadioDirectory,
                &[
                    "--max-filesize",
                    "4000000",
                    &format!("https://{h}.api.radio-browser.info/json/stations/search?{qs}"),
                ],
            )
        })
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(|| {
        fail(
            StatusCode::BAD_GATEWAY,
            "the station directory (radio-browser.info) did not answer",
        )
    })?;
    let list: Vec<Value> = serde_json::from_slice(&body).map_err(|_| {
        fail(
            StatusCode::BAD_GATEWAY,
            "the station directory sent something unexpected",
        )
    })?;
    let mut seen = std::collections::HashSet::new();
    let stations: Vec<Value> = list
        .iter()
        .filter_map(card)
        .filter(|c| seen.insert(c["url"].as_str().unwrap_or("").to_string()))
        .take(limit)
        .collect();
    let v = json!({ "stations": stations, "source": "radio-browser.info" });
    let mut c = cache().lock().unwrap();
    if c.len() > 64 {
        c.clear();
    }
    c.insert(ck, (Instant::now(), v.clone()));
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];

    #[test]
    fn art_network_failures_retry_soon() {
        // 6 DNS, 7 no route / refused, 28 timeout, 35 TLS, 52 empty reply, 56 reset; None: curl
        // could not run (or the policy refused).
        for code in [
            Some(5),
            Some(6),
            Some(7),
            Some(28),
            Some(35),
            Some(52),
            Some(55),
            Some(56),
            None,
        ] {
            assert_eq!(
                judge_art(Err(code)),
                Art::Miss(MissWhy::Network),
                "{code:?}"
            );
        }
    }

    #[test]
    fn art_bad_answers_are_remembered() {
        assert_eq!(
            judge_art(Err(Some(22))),
            Art::Miss(MissWhy::Bad),
            "HTTP error"
        );
        assert_eq!(
            judge_art(Err(Some(63))),
            Art::Miss(MissWhy::Bad),
            "over --max-filesize"
        );
        assert_eq!(judge_art(Ok(vec![])), Art::Miss(MissWhy::Bad), "empty");
        assert_eq!(
            judge_art(Ok(b"<html><body>Not found</body></html>".to_vec())),
            Art::Miss(MissWhy::Bad),
            "a web page"
        );
        assert_eq!(
            judge_art(Ok(
                b"Executive Summary\n\nFor a Raspberry Pi 5 audio system...".to_vec()
            )),
            Art::Miss(MissWhy::Bad),
            "text"
        );
        assert_eq!(
            judge_art(Ok(b"{\"error\":\"x\"}".to_vec())),
            Art::Miss(MissWhy::Bad),
            "json"
        );
        let mut big = PNG.to_vec();
        big.resize(MAX_IMG + 1, 0);
        assert_eq!(judge_art(Ok(big)), Art::Miss(MissWhy::Bad), "oversized");
    }

    #[test]
    fn art_images_pass() {
        assert!(matches!(
            judge_art(Ok(PNG.to_vec())),
            Art::Image("image/png", _)
        ));
        assert!(matches!(
            judge_art(Ok(vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 0])),
            Art::Image("image/jpeg", _)
        ));
    }

    #[test]
    fn miss_markers_expire() {
        let d = std::env::temp_dir().join(format!("tbase-art-miss-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (n, b) = (d.join("n.none"), d.join("b.none"));
        std::fs::write(&n, MissWhy::Network.marker()).unwrap();
        std::fs::write(&b, MissWhy::Bad.marker()).unwrap();
        assert!(recent_miss(&n) && recent_miss(&b));
        assert!(!recent_miss(&d.join("absent.none")));
        assert!(
            NET_MISS_TTL < MISS_TTL,
            "a network failure is retried sooner than a bad answer"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn offline_or_off_fetches_nothing() {
        let mut st = Settings::default();
        assert!(st.network.radio_art, "approved: on by default");
        st.network.offline = true;
        assert_eq!(fetch_art(&st, "https://example.org/a.png"), Err(None));
        st.network.offline = false;
        st.network.radio_art = false;
        assert_eq!(fetch_art(&st, "https://example.org/a.png"), Err(None));
        assert_eq!(
            judge_art(Err(None)),
            Art::Miss(MissWhy::Network),
            "and the page keeps its logo or placeholder"
        );
    }

    /// One-shot local HTTP server answering `head` then `body`; returns its URL.
    fn serve(head: &'static str, body: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut c, _)) = l.accept() {
                let mut buf = [0u8; 2048];
                let _ = c.read(&mut buf);
                let _ = c.write_all(
                    format!(
                        "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                );
                let _ = c.write_all(&body);
            }
        });
        format!("http://127.0.0.1:{port}/art.png")
    }

    fn have_tools() -> bool {
        ["curl", "taskset", "nice"].iter().all(|t| {
            std::process::Command::new(t)
                .arg("--version")
                .output()
                .is_ok()
        })
    }

    /// Real fetches against a local server: every failure ends in a Miss (logo or placeholder).
    #[test]
    fn art_fetch_failure_paths() {
        if !have_tools() {
            eprintln!("curl/taskset not here; judge_art tests cover the mapping");
            return;
        }
        let st = Settings::default();
        let refused = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let p = l.local_addr().unwrap().port();
            drop(l);
            format!("http://127.0.0.1:{p}/a.png")
        };
        assert_eq!(
            judge_art(fetch_art(&st, &refused)),
            Art::Miss(MissWhy::Network),
            "no one listening"
        );
        // Direct: curl exit 6, a network miss. Behind a (transparent) proxy the proxy answers
        // with an HTTP error instead. Either way: no art, the page keeps its placeholder.
        assert!(
            matches!(
                judge_art(fetch_art(&st, "http://no-such-host.invalid/a.png")),
                Art::Miss(_)
            ),
            "DNS failure"
        );
        assert_eq!(
            judge_art(fetch_art(
                &st,
                &serve("HTTP/1.1 500 Internal Server Error", b"oops".to_vec())
            )),
            Art::Miss(MissWhy::Bad),
            "HTTP error"
        );
        assert_eq!(
            judge_art(fetch_art(
                &st,
                &serve("HTTP/1.1 404 Not Found", b"<html>gone</html>".to_vec())
            )),
            Art::Miss(MissWhy::Bad),
            "HTTP 404"
        );
        assert_eq!(
            judge_art(fetch_art(
                &st,
                &serve(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png",
                    b"<html>not an image</html>".to_vec()
                )
            )),
            Art::Miss(MissWhy::Bad),
            "junk with an image type"
        );
        let mut big = PNG.to_vec();
        big.resize(MAX_IMG + 4096, 0);
        assert_eq!(
            judge_art(fetch_art(
                &st,
                &serve("HTTP/1.1 200 OK\r\nContent-Type: image/png", big)
            )),
            Art::Miss(MissWhy::Bad),
            "oversized"
        );
        assert!(
            matches!(
                judge_art(fetch_art(
                    &st,
                    &serve("HTTP/1.1 200 OK\r\nContent-Type: image/png", PNG.to_vec())
                )),
                Art::Image("image/png", _)
            ),
            "a real image"
        );
    }

    #[test]
    fn announced_cover_is_an_address_only() {
        let raw = r#"Aerosmith - text="Rag Doll" song_spot="M" amgArtworkURL="http://assets.iheart.com/images/1080/MI0003824145" length="00:04:15""#;
        assert_eq!(
            announced_art(raw).as_deref(),
            Some("http://assets.iheart.com/images/1080/MI0003824145")
        );
        assert_eq!(
            announced_art(r#"x amgArtworkURL="http://10.0.0.5/a.jpg""#),
            None,
            "private address"
        );
        assert_eq!(announced_art(r#"x amgArtworkURL="""#), None);
        assert_eq!(
            announced_art("StreamUrl='https://station.example/now-playing'"),
            None,
            "a web page, not an image"
        );
        assert_eq!(
            announced_art("StreamUrl='https://cdn.example/c/123.jpg'").as_deref(),
            Some("https://cdn.example/c/123.jpg")
        );
        assert_eq!(announced_art("Miles Davis - So What"), None);
    }

    #[test]
    fn public_urls() {
        assert!(public_url(
            "https://api.somafm.com/logos/256/groovesalad256.png?v=1"
        ));
        assert!(public_url("http://example.org:8080/a.png"));
        for bad in [
            "ftp://example.org/a.png",
            "http://localhost/a.png",
            "http://127.0.0.1/a.png",
            "http://10.1.2.3/a.png",
            "http://192.168.1.5/a.png",
            "http://169.254.1.1/a",
            "https://user@example.org/a",
            "http://[::1]/a",
            "http://tbase/a",
            "http://tbase.local/a",
            "https://example.org/a b",
            "",
        ] {
            assert!(!public_url(bad), "{bad}");
        }
    }

    #[test]
    fn sniffing() {
        assert_eq!(sniff(&[0x89, b'P', b'N', b'G', 1, 2]), Some("image/png"));
        assert_eq!(
            sniff(b"<?xml version='1.0'?><svg></svg>"),
            Some("image/svg+xml")
        );
        assert_eq!(sniff(b"<html><svg>"), None);
        assert_eq!(sniff(b"hello"), None);
    }

    #[test]
    fn cards() {
        let r = json!({"name":" KEXP ","url_resolved":"https://x.org/s","hls":0,"tags":"indie, Rock ,","state":"WA","country":"USA","favicon":"https://x.org/f.png","codec":"AAC","bitrate":160,"countrycode":"US"});
        let c = card(&r).unwrap();
        assert_eq!(c["name"], "KEXP");
        assert_eq!(c["tags"], json!(["indie", "rock"]));
        assert_eq!(c["place"], "WA, USA");
        assert!(card(&json!({"name":"A","url_resolved":"https://x/a.m3u8","hls":1})).is_none());
        assert!(card(&json!({"name":"A","url_resolved":"mms://x/a"})).is_none());
    }

    #[test]
    fn keys_are_stable() {
        assert_eq!(key("a"), key("a"));
        assert_ne!(key("a"), key("b"));
    }
}
