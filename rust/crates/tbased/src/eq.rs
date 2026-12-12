// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Output chain: a parametric EQ, delay, polarity and trim for one speaker (stage E1 of
//! docs/eq.md).
//!
//! Each chain is a PipeWire `filter-chain` in its own client process (`tbase-eq@<id>.service`,
//! `pipewire -c tbase-eq-<id>.conf`), the same pattern as the network audio client, so adding,
//! changing or removing a chain never restarts the main real-time graph and one chain cannot
//! disturb another. The chain is a virtual sink (`tbase-oc-<id>`) whose playback side is
//! `tbase-oc-<id>.out`; music_out.rs links the player to that sink instead of the speaker, and
//! the chain's output to the speaker, only while the chain is on and running. With no chain
//! on, nothing here exists in the audio path and the audio is exactly what it was.
//!
//! Every band is a `bq_raw` biquad whose coefficients tbased computes (`eqdsp.rs`, the same
//! formulas as PipeWire's own builtins), 20 slots per channel, so any band can change
//! frequency, Q, gain or even type live with `pw-cli set-param`. Delay is a whole number of
//! samples (20.8 us at 48 kHz); polarity and trim are one gain stage.
//!
//! Levels are human controls. The trim is the user's own number and defaults to 0 dB; nothing
//! here changes a speaker's level, the player volume or the DAC, and an imported preamp is
//! only reported, never applied.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::eqdsp::{self, BandType, Coef, IDENTITY};
use crate::paths;
use crate::state::App;

pub const MAX_BANDS: usize = 20;
pub const MAX_CHAINS: usize = 4;
pub const MAX_DELAY_MS: f64 = 500.0;
const DELAY_BUFFER_S: f64 = 1.0;
const RATE: f64 = eqdsp::RATE;
pub const NODE_PREFIX: &str = "tbase-oc-";
const UNIT_FILE: &str = include_str!("../../../../home/.config/systemd/user/tbase-eq@.service");

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/eq", "Output chains: each chain's bands, delay, polarity, trim, state and response curve; speakers that can get one; recording tap"),
    ("PUT", "/api/v1/eq/outputs/{id}", "Create or replace one Output chain (bands, delay, polarity, trim, on/off); changes apply live"),
    ("DELETE", "/api/v1/eq/outputs/{id}", "Remove an Output chain (the speaker plays as before)"),
    ("POST", "/api/v1/eq/outputs/{id}/enabled", "Turn one Output chain on or off: {\"on\":true}"),
    ("POST", "/api/v1/eq/outputs/{id}/flat", "Reset one chain to flat: no bands, no delay, normal polarity, 0 dB trim"),
    ("POST", "/api/v1/eq/outputs/{id}/import", "Read EQ bands from text (Equalizer APO, AutoEq, REW export); a preamp line is reported, never applied"),
    ("GET", "/api/v1/eq/outputs/{id}/export", "The chain's bands as Equalizer APO text"),
    ("POST", "/api/v1/eq/outputs/{id}/check", "Check one chain: unit, nodes, links, and that its curve matches the settings"),
    ("PUT", "/api/v1/eq/tap", "Where a take records the player: {\"tap\":\"source\"} (before any EQ, default) or \"heard\" (after the Output chain)"),
];

// ------------------------------------------------------------------ config

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Band {
    #[serde(rename = "type")]
    pub kind: BandType,
    pub freq: f64,
    pub q: f64,
    pub gain_db: f64,
    /// "both", "left" or "right"
    pub ch: String,
    pub on: bool,
}

impl Default for Band {
    fn default() -> Band {
        Band {
            kind: BandType::Peak,
            freq: 1000.0,
            q: 1.0,
            gain_db: 0.0,
            ch: "both".into(),
            on: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chain {
    pub id: String,
    /// The speaker: its sink name, or for AirPlay the name without the network address
    /// (`music_out::level_key`).
    pub output: String,
    pub label: String,
    pub enabled: bool,
    pub bands: Vec<Band>,
    pub delay_ms: f64,
    pub invert: bool,
    pub trim_db: f64,
}

impl Default for Chain {
    fn default() -> Chain {
        Chain {
            id: String::new(),
            output: String::new(),
            label: String::new(),
            enabled: false,
            bands: vec![],
            delay_ms: 0.0,
            invert: false,
            trim_db: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub chains: Vec<Chain>,
    /// "source" (before any EQ: what a take records today) or "heard" (after the Output chain).
    pub tap: String,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            chains: vec![],
            tap: "source".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ch {
    Left,
    Right,
}

pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 24
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
}

fn finite(x: f64, lo: f64, hi: f64, what: &str) -> Result<(), String> {
    if x.is_finite() && x >= lo && x <= hi {
        Ok(())
    } else {
        Err(format!("{what} must be between {lo} and {hi}"))
    }
}

impl Band {
    pub fn coef(&self) -> Coef {
        if !self.on {
            return IDENTITY;
        }
        eqdsp::coef(self.kind, self.freq, self.q, self.gain_db, RATE)
    }
    fn validate(&self, n: usize) -> Result<(), String> {
        let w = |m: String| format!("band {}: {m}", n + 1);
        finite(self.freq, 20.0, 20000.0, "frequency (Hz)").map_err(w)?;
        finite(self.q, 0.1, 30.0, "Q").map_err(w)?;
        finite(self.gain_db, -24.0, 12.0, "gain (dB)").map_err(w)?;
        if !matches!(self.ch.as_str(), "both" | "left" | "right") {
            return Err(w("channel must be both, left or right".into()));
        }
        if !self.coef().usable() {
            return Err(w(
                "these settings are not stable; lower the gain or the Q".into()
            ));
        }
        Ok(())
    }
}

impl Chain {
    pub fn validate(&self) -> Result<(), String> {
        if !valid_id(&self.id) {
            return Err("id: 1 to 24 characters, a-z, 0-9 and -".into());
        }
        if self.output.is_empty() || self.output.len() > 200 || self.output.contains('\n') {
            return Err("output: choose a speaker".into());
        }
        if self.label.chars().count() > 60
            || self.label.contains('\n')
            || self.label.contains('"')
            || self.label.contains('\\')
        {
            return Err("label: at most 60 characters, no quotes".into());
        }
        finite(self.delay_ms, 0.0, MAX_DELAY_MS, "delay (ms)")?;
        finite(self.trim_db, -48.0, 6.0, "trim (dB)")?;
        for (n, b) in self.bands.iter().enumerate() {
            b.validate(n)?;
        }
        for ch in [Ch::Left, Ch::Right] {
            let k = self.bands.iter().filter(|b| band_on(b, ch)).count();
            if k > MAX_BANDS {
                return Err(format!(
                    "at most {MAX_BANDS} bands per channel (this has {k} on the {})",
                    if ch == Ch::Left { "left" } else { "right" }
                ));
            }
        }
        Ok(())
    }

    /// The 20 biquads of one channel: the bands for that channel in order, then flat slots.
    pub fn slots(&self, ch: Ch) -> Vec<Coef> {
        let mut v: Vec<Coef> = self
            .bands
            .iter()
            .filter(|b| band_on(b, ch))
            .map(|b| b.coef())
            .collect();
        v.resize(MAX_BANDS, IDENTITY);
        v
    }

    /// Gain stage: polarity and trim.
    pub fn mult(&self) -> f64 {
        (if self.invert { -1.0 } else { 1.0 }) * 10f64.powf(self.trim_db / 20.0)
    }

    /// Delay rounded to whole samples, in seconds.
    pub fn delay_s(&self) -> f64 {
        (self.delay_ms / 1000.0 * RATE).round() / RATE
    }

    pub fn delay_samples(&self) -> u32 {
        (self.delay_ms / 1000.0 * RATE).round() as u32
    }

    pub fn node(&self) -> String {
        format!("{NODE_PREFIX}{}", self.id)
    }

    /// The summed response of one channel on a log grid, dB.
    pub fn curve(&self, ch: Ch, grid: &[f64]) -> Vec<f64> {
        eqdsp::sum_db(&self.slots(ch), grid, RATE)
    }
}

fn band_on(b: &Band, ch: Ch) -> bool {
    match b.ch.as_str() {
        "left" => ch == Ch::Left,
        "right" => ch == Ch::Right,
        _ => true,
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.chains.len() > MAX_CHAINS {
            return Err(format!("at most {MAX_CHAINS} Output chains"));
        }
        let mut ids = vec![];
        let mut outs = vec![];
        for c in &self.chains {
            c.validate()?;
            if ids.contains(&c.id) {
                return Err(format!("two chains have the id {}", c.id));
            }
            let k = crate::music_out::level_key(&c.output);
            if outs.contains(&k) {
                return Err("a speaker can have one Output chain".into());
            }
            ids.push(c.id.clone());
            outs.push(k);
        }
        if !matches!(self.tap.as_str(), "source" | "heard") {
            return Err("tap must be source or heard".into());
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ PipeWire config

fn num(x: f64) -> String {
    format!("{x:.10}")
}

fn bq_node(name: &str, c: &Coef) -> String {
    format!(
        "                {{ type = builtin name = {name} label = bq_raw config = {{ coefficients = [ {{ rate = 48000 b0 = {} b1 = {} b2 = {} a0 = 1.0 a1 = {} a2 = {} }} ] }} }}\n",
        num(c.b0),
        num(c.b1),
        num(c.b2),
        num(c.a1),
        num(c.a2)
    )
}

fn graph(c: &Chain) -> String {
    let mut nodes = String::new();
    let mut links = String::new();
    let mult = num(c.mult());
    let delay = num(c.delay_s());
    for (tag, ch) in [("l", Ch::Left), ("r", Ch::Right)] {
        let slots = c.slots(ch);
        for (i, s) in slots.iter().enumerate() {
            nodes += &bq_node(&format!("b{tag}{i}"), s);
            if i > 0 {
                links += &format!(
                    "                {{ output = \"b{tag}{}:Out\" input = \"b{tag}{i}:In\" }}\n",
                    i - 1
                );
            }
        }
        nodes += &format!("                {{ type = builtin name = g{tag} label = linear control = {{ \"Mult\" = {mult} \"Add\" = 0.0 }} }}\n");
        nodes += &format!("                {{ type = builtin name = d{tag} label = delay config = {{ \"max-delay\" = {DELAY_BUFFER_S:.1} }} control = {{ \"Delay (s)\" = {delay} }} }}\n");
        links += &format!(
            "                {{ output = \"b{tag}{}:Out\" input = \"g{tag}:In\" }}\n",
            MAX_BANDS - 1
        );
        links += &format!("                {{ output = \"g{tag}:Out\" input = \"d{tag}:In\" }}\n");
    }
    format!(
        "filter.graph = {{\n            nodes = [\n{nodes}            ]\n            links = [\n{links}            ]\n            inputs = [ \"bl0:In\" \"br0:In\" ]\n            outputs = [ \"dl:Out\" \"dr:Out\" ]\n        }}"
    )
}

pub fn pipewire_conf(c: &Chain) -> String {
    let name = if c.label.is_empty() {
        c.id.clone()
    } else {
        c.label.clone()
    };
    format!(
        r#"# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Written by tbased from eq.json; edits here are overwritten. Output chain "{id}", run by tbase-eq@{id}.service.
context.properties = {{
    log.level = 0
}}
context.spa-libs = {{
    audio.convert.* = audioconvert/libspa-audioconvert
    support.*       = support/libspa-support
}}
context.modules = [
    {{ name = libpipewire-module-rt
        args = {{ rt.prio = 60 }}
        flags = [ ifexists nofail ]
    }}
    {{ name = libpipewire-module-protocol-native }}
    {{ name = libpipewire-module-client-node }}
    {{ name = libpipewire-module-adapter }}
    {{ name = libpipewire-module-filter-chain
        args = {{
            node.description = "Output chain: {name}"
            media.name = "Output chain: {name}"
            {graph}
            audio.channels = 2
            audio.position = [ FL FR ]
            audio.rate = 48000
            capture.props = {{
                node.name = "{node}"
                media.class = "Audio/Sink"
                priority.session = 1
            }}
            playback.props = {{
                node.name = "{node}.out"
                node.autoconnect = false
                node.dont-fallback = true
                stream.dont-remix = true
            }}
        }}
    }}
]
"#,
        id = c.id,
        node = c.node(),
        graph = graph(c),
    )
}

// ------------------------------------------------------------------ Equalizer APO text

/// Parse EQ bands from text in the Equalizer APO / AutoEq / REW-export style:
/// `Filter 1: ON PK Fc 105 Hz Gain -3.2 dB Q 1.41`. Returns the bands and a preamp (dB) if
/// one was given; the preamp is only reported.
pub fn parse_apo(text: &str) -> Result<(Vec<Band>, Option<f64>), String> {
    let mut bands = vec![];
    let mut preamp = None;
    for (ln, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('*') {
            continue;
        }
        let low = line.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("preamp:") {
            let v: f64 = rest
                .trim()
                .trim_end_matches("db")
                .trim()
                .parse()
                .map_err(|_| format!("line {}: bad preamp", ln + 1))?;
            preamp = Some(v);
            continue;
        }
        if !low.starts_with("filter") {
            continue;
        }
        let toks: Vec<&str> = low.split_whitespace().collect();
        // "filter 1: on pk fc 105 hz gain -3.2 db q 1.41" (the colon may stick to the number)
        let mut it = toks.iter().skip(1).peekable();
        if it
            .peek()
            .is_some_and(|t| t.ends_with(':') || t.chars().all(|c| c.is_ascii_digit()))
        {
            it.next();
        }
        if it.peek().is_some_and(|t| **t == ":") {
            it.next();
        }
        let state = it.next().ok_or(format!("line {}: incomplete", ln + 1))?;
        let on = match *state {
            "on" => true,
            "off" => false,
            _ => return Err(format!("line {}: expected ON or OFF", ln + 1)),
        };
        let ty = it
            .next()
            .ok_or(format!("line {}: no filter type", ln + 1))?;
        let kind = match *ty {
            "pk" | "peq" | "peak" => BandType::Peak,
            "lsc" | "ls" | "lowshelf" => BandType::LowShelf,
            "hsc" | "hs" | "highshelf" => BandType::HighShelf,
            "lp" | "lpq" => BandType::LowPass,
            "hp" | "hpq" => BandType::HighPass,
            "no" | "notch" => BandType::Notch,
            "ap" | "allpass" => BandType::AllPass,
            other => {
                return Err(format!(
                    "line {}: filter type {other} is not supported",
                    ln + 1
                ))
            }
        };
        let mut b = Band {
            kind,
            on,
            q: std::f64::consts::FRAC_1_SQRT_2,
            gain_db: 0.0,
            ..Band::default()
        };
        let rest: Vec<&str> = it.copied().collect();
        let mut i = 0;
        let mut got_fc = false;
        while i < rest.len() {
            let key = rest[i];
            let val = rest.get(i + 1).copied().unwrap_or("");
            let parse = |what: &str| -> Result<f64, String> {
                val.parse::<f64>()
                    .map_err(|_| format!("line {}: bad {what} '{val}'", ln + 1))
            };
            match key {
                "fc" => {
                    b.freq = parse("frequency")?;
                    got_fc = true;
                    i += 2;
                }
                "gain" => {
                    b.gain_db = parse("gain")?;
                    i += 2;
                }
                "q" => {
                    b.q = parse("Q")?;
                    i += 2;
                }
                "hz" | "db" => i += 1,
                _ => i += 1,
            }
        }
        if !got_fc {
            return Err(format!("line {}: no Fc (frequency)", ln + 1));
        }
        if !kind.has_gain() {
            b.gain_db = 0.0;
        }
        bands.push(b);
    }
    if bands.is_empty() {
        return Err(
            "no filters found (expected lines like: Filter 1: ON PK Fc 100 Hz Gain -3 dB Q 1.4)"
                .into(),
        );
    }
    Ok((bands, preamp))
}

pub fn to_apo(bands: &[Band]) -> String {
    let mut s = String::new();
    for (i, b) in bands.iter().enumerate() {
        let t = match b.kind {
            BandType::Peak => "PK",
            BandType::LowShelf => "LSC",
            BandType::HighShelf => "HSC",
            BandType::LowPass => "LPQ",
            BandType::HighPass => "HPQ",
            BandType::Notch => "NO",
            BandType::AllPass => "AP",
        };
        s += &format!(
            "Filter {}: {} {t} Fc {} Hz",
            i + 1,
            if b.on { "ON" } else { "OFF" },
            trim_num(b.freq)
        );
        if b.kind.has_gain() {
            s += &format!(" Gain {} dB", trim_num(b.gain_db));
        }
        s += &format!(" Q {}\n", trim_num(b.q));
    }
    s
}

fn trim_num(x: f64) -> String {
    let t = format!("{x:.3}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

// ------------------------------------------------------------------ runtime

/// A chain that is running: the settings the running client has now.
#[derive(Clone, Debug)]
struct Live {
    applied: Chain,
}

#[derive(Default)]
struct Rt {
    cfg: Config,
    live: BTreeMap<String, Live>,
    errors: BTreeMap<String, String>,
    /// Chains being started or restarted now (shown as "starting").
    busy: BTreeMap<String, Instant>,
}

static RT: OnceLock<Mutex<Rt>> = OnceLock::new();
static APPLY: Mutex<()> = Mutex::new(());

fn rt() -> &'static Mutex<Rt> {
    RT.get_or_init(|| Mutex::new(Rt::default()))
}

fn cfg_path(app: &App) -> std::path::PathBuf {
    app.paths.config.join("eq.json")
}

fn conf_path(id: &str) -> std::path::PathBuf {
    paths::home().join(format!(".config/pipewire/tbase-eq-{id}.conf"))
}

fn unit(id: &str) -> String {
    format!("tbase-eq@{id}.service")
}

fn run(cmd: &str, args: &[&str], secs: u64) -> Result<String, String> {
    let o = Command::new("timeout")
        .arg(secs.to_string())
        .arg(cmd)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    if o.status.success() {
        Ok(out)
    } else {
        Err(format!(
            "{cmd} {}: {}{}",
            args.join(" "),
            out.trim(),
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

pub fn config() -> Config {
    rt().lock().unwrap().cfg.clone()
}

pub fn tap() -> String {
    rt().lock().unwrap().cfg.tap.clone()
}

/// The tap a take started now would use: "heard" only when that is chosen and a chain is running.
pub fn tap_in_use() -> String {
    if tap() == "heard" && any_live() {
        "heard"
    } else {
        "source"
    }
    .to_string()
}

/// Whether any Output chain is on and running (the path is then processed, not bit-perfect).
pub fn any_live() -> bool {
    !rt().lock().unwrap().live.is_empty()
}

/// A running chain: its id, node name and the speaker key it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub id: String,
    pub node: String,
    pub key: String,
}

/// The chains music_out.rs routes through: on, running, and with their node in the graph.
pub fn routes() -> Vec<Route> {
    let g = rt().lock().unwrap();
    g.live
        .values()
        .filter(|l| {
            g.cfg
                .chains
                .iter()
                .any(|c| c.id == l.applied.id && c.enabled)
        })
        .map(|l| Route {
            id: l.applied.id.clone(),
            node: l.applied.node(),
            key: crate::music_out::level_key(&l.applied.output),
        })
        .collect()
}

/// Load eq.json at startup and bring up the chains the user left on. Never blocks.
pub fn init(app: Arc<App>) {
    let p = cfg_path(&app);
    let c: Config = match std::fs::read(&p) {
        Ok(b) => match serde_json::from_slice::<Config>(&b) {
            Ok(c) if c.validate().is_ok() => c,
            _ => {
                let kept = paths::keep_bad_copy(&p);
                app.event(
                    "warn",
                    format!(
                        "eq.json could not be read; Output chains are off{}",
                        kept.map(|k| format!(" (kept as {})", k.display()))
                            .unwrap_or_default()
                    ),
                );
                Config::default()
            }
        },
        Err(_) => Config::default(),
    };
    rt().lock().unwrap().cfg = c.clone();
    if c.chains.iter().any(|c| c.enabled) {
        let a = app.clone();
        std::thread::spawn(move || {
            // Let PipeWire, WirePlumber and the output loop settle after a boot or restart.
            std::thread::sleep(Duration::from_secs(4));
            reconcile(&a);
        });
    }
}

fn save(app: &App, c: &Config) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(c).map_err(|e| e.to_string())?;
    if let Some(d) = cfg_path(app).parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    paths::write_atomic(&cfg_path(app), &bytes).map_err(|e| format!("save eq.json: {e}"))
}

fn ensure_unit_file() -> Result<(), String> {
    let dir = paths::home().join(".config/systemd/user");
    let p = dir.join("tbase-eq@.service");
    if std::fs::read_to_string(&p)
        .map(|t| t == UNIT_FILE)
        .unwrap_or(false)
    {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(&p, UNIT_FILE).map_err(|e| format!("write {}: {e}", p.display()))?;
    run("systemctl", &["--user", "daemon-reload"], 10).map(|_| ())
}

/// Node ids by node.name from the live graph.
fn node_ids() -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    if let Some(Value::Array(objs)) = crate::pwgraph::dump() {
        for o in objs {
            if o["type"] == "PipeWire:Interface:Node" {
                if let (Some(id), Some(n)) =
                    (o["id"].as_u64(), o["info"]["props"]["node.name"].as_str())
                {
                    out.insert(n.to_string(), id);
                }
            }
        }
    }
    out
}

fn wait_nodes(node: &str, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let g = crate::pwgraph::generation();
        let ids = node_ids();
        if ids.contains_key(node) && ids.contains_key(&format!("{node}.out")) {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        crate::pwgraph::wait_change(g, Duration::from_millis(250));
    }
}

fn relink() {
    if let Some(o) = crate::music_out::get() {
        o.apply();
    }
}

/// Push what differs between the running chain and the wanted one to the live nodes.
fn live_set(old: &Chain, new: &Chain) -> Result<(), String> {
    let ids = node_ids();
    let id = *ids
        .get(&new.node())
        .ok_or("the chain's node is not in the graph")?;
    let mut p = String::new();
    for (tag, ch) in [("l", Ch::Left), ("r", Ch::Right)] {
        let (a, b) = (old.slots(ch), new.slots(ch));
        for i in 0..MAX_BANDS {
            if a[i] != b[i] {
                let c = &b[i];
                p += &format!(" \"b{tag}{i}:b0\" {} \"b{tag}{i}:b1\" {} \"b{tag}{i}:b2\" {} \"b{tag}{i}:a1\" {} \"b{tag}{i}:a2\" {}", num(c.b0), num(c.b1), num(c.b2), num(c.a1), num(c.a2));
            }
        }
        if (old.mult() - new.mult()).abs() > 0.0 {
            p += &format!(" \"g{tag}:Mult\" {}", num(new.mult()));
        }
        if old.delay_samples() != new.delay_samples() {
            p += &format!(" \"d{tag}:Delay (s)\" {}", num(new.delay_s()));
        }
    }
    if p.is_empty() {
        return Ok(());
    }
    run(
        "pw-cli",
        &[
            "set-param",
            &id.to_string(),
            "Props",
            &format!("{{ params = [{p} ] }}"),
        ],
        4,
    )
    .map(|_| ())
}

fn stop_chain(id: &str) {
    {
        let mut g = rt().lock().unwrap();
        g.live.remove(id);
    }
    relink();
    let _ = run("systemctl", &["--user", "stop", &unit(id)], 10);
}

fn start_chain(c: &Chain) -> Result<(), String> {
    ensure_unit_file()?;
    let p = conf_path(&c.id);
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&p, pipewire_conf(c)).map_err(|e| format!("write {}: {e}", p.display()))?;
    run("systemctl", &["--user", "restart", &unit(&c.id)], 15)?;
    if !wait_nodes(&c.node(), 10) {
        let why = run(
            "journalctl",
            &[
                "--user",
                "-u",
                &unit(&c.id),
                "-n",
                "3",
                "--no-pager",
                "-o",
                "cat",
            ],
            4,
        )
        .unwrap_or_default();
        let _ = run("systemctl", &["--user", "stop", &unit(&c.id)], 10);
        return Err(format!(
            "the Output chain did not start in PipeWire{}",
            if why.trim().is_empty() {
                String::new()
            } else {
                format!(": {}", why.trim().replace('\n', " | "))
            }
        ));
    }
    Ok(())
}

/// Make the running chains match the config. Serialised; safe to call at any time.
pub fn reconcile(app: &Arc<App>) {
    let _g = APPLY.lock().unwrap();
    let cfg = config();
    // Chains that are gone or off: stop them first, so the speaker is linked directly again.
    let stale: Vec<String> = {
        let g = rt().lock().unwrap();
        g.live
            .keys()
            .filter(|id| !cfg.chains.iter().any(|c| &c.id == *id && c.enabled))
            .cloned()
            .collect()
    };
    for id in &stale {
        stop_chain(id);
        app.event("info", format!("Output chain {id} off"));
    }
    // A chain that was removed from the config, or never started, may still have a unit.
    for c in cfg.chains.iter().filter(|c| !c.enabled) {
        if !stale.contains(&c.id) && unit_active(&c.id) {
            stop_chain(&c.id);
        }
    }
    for c in cfg.chains.iter().filter(|c| c.enabled) {
        let cur = rt().lock().unwrap().live.get(&c.id).cloned();
        let nodes_ok = cur.is_some() && node_ids().contains_key(&c.node());
        if let (Some(l), true) = (cur.clone(), nodes_ok) {
            if l.applied == *c {
                continue;
            }
            match live_set(&l.applied, c) {
                Ok(()) => {
                    let _ = std::fs::write(conf_path(&c.id), pipewire_conf(c));
                    let mut g = rt().lock().unwrap();
                    g.live.insert(c.id.clone(), Live { applied: c.clone() });
                    g.errors.remove(&c.id);
                    drop(g);
                    // A speaker change is a routing change.
                    if l.applied.output != c.output {
                        relink();
                    }
                    continue;
                }
                Err(e) => app.event(
                    "warn",
                    format!(
                        "Output chain {}: live change failed ({e}); restarting it",
                        c.id
                    ),
                ),
            }
        }
        // Start (or restart): audio goes straight to the speaker while the chain comes up.
        {
            let mut g = rt().lock().unwrap();
            g.live.remove(&c.id);
            g.busy.insert(c.id.clone(), Instant::now());
        }
        if cur.is_some() {
            relink();
        }
        let res = start_chain(c);
        let mut g = rt().lock().unwrap();
        g.busy.remove(&c.id);
        match res {
            Ok(()) => {
                g.live.insert(c.id.clone(), Live { applied: c.clone() });
                g.errors.remove(&c.id);
                drop(g);
                relink();
                app.event("info", format!("Output chain {} on ({})", c.id, c.label));
            }
            Err(e) => {
                g.errors.insert(c.id.clone(), e.clone());
                drop(g);
                app.event("warn", format!("Output chain {}: {e}", c.id));
            }
        }
    }
}

fn unit_active(id: &str) -> bool {
    run("systemctl", &["--user", "is-active", &unit(id)], 4)
        .map(|s| s.trim() == "active")
        .unwrap_or(false)
}

/// Replace or create one chain, apply it, and report what happened. A chain that cannot
/// start is saved off, with the reason in the error.
/// One change at a time: each reads the settings, changes them and saves, so two at once
/// (a second click, a slow request retried) would lose an edit or fight over the file.
fn edit_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn put_chain(app: &Arc<App>, c: Chain) -> Result<Value, String> {
    let _g = edit_lock();
    put_chain_locked(app, c)
}

fn put_chain_locked(app: &Arc<App>, mut c: Chain) -> Result<Value, String> {
    if c.label.is_empty() {
        c.label = c.id.clone();
    }
    let mut next = config();
    match next.chains.iter_mut().find(|x| x.id == c.id) {
        Some(x) => *x = c.clone(),
        None => next.chains.push(c.clone()),
    }
    next.validate()?;
    save(app, &next)?;
    rt().lock().unwrap().cfg = next;
    reconcile(app);
    let err = rt().lock().unwrap().errors.get(&c.id).cloned();
    if let (true, Some(e)) = (c.enabled, err) {
        // Keep the user's settings, but off: the unit is not running.
        let mut off = config();
        if let Some(x) = off.chains.iter_mut().find(|x| x.id == c.id) {
            x.enabled = false;
        }
        let _ = save(app, &off);
        rt().lock().unwrap().cfg = off;
        reconcile(app);
        return Err(e);
    }
    Ok(chain_json(&c.id))
}

pub fn delete_chain(app: &Arc<App>, id: &str) -> Result<(), String> {
    let _g = edit_lock();
    let mut next = config();
    let n = next.chains.len();
    next.chains.retain(|c| c.id != id);
    if next.chains.len() == n {
        return Err("no such Output chain".into());
    }
    save(app, &next)?;
    rt().lock().unwrap().cfg = next;
    reconcile(app);
    let _ = std::fs::remove_file(conf_path(id));
    rt().lock().unwrap().errors.remove(id);
    Ok(())
}

pub fn set_enabled(app: &Arc<App>, id: &str, on: bool) -> Result<Value, String> {
    let _g = edit_lock();
    let mut c = config()
        .chains
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("no such Output chain")?;
    c.enabled = on;
    put_chain_locked(app, c)
}

pub fn flat(app: &Arc<App>, id: &str) -> Result<Value, String> {
    let _g = edit_lock();
    let mut c = config()
        .chains
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("no such Output chain")?;
    c.bands.clear();
    c.delay_ms = 0.0;
    c.invert = false;
    c.trim_db = 0.0;
    put_chain_locked(app, c)
}

pub fn import_text(app: &Arc<App>, id: &str, text: &str, replace: bool) -> Result<Value, String> {
    if text.len() > 100_000 {
        return Err("that text is too long for a list of bands".into());
    }
    let (bands, preamp) = parse_apo(text)?;
    let _g = edit_lock();
    let mut c = config()
        .chains
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("no such Output chain")?;
    if replace {
        c.bands = bands.clone();
    } else {
        c.bands.extend(bands.clone());
    }
    let mut v = put_chain_locked(app, c)?;
    v["imported"] = json!(bands.len());
    if let Some(p) = preamp {
        v["preamp_db"] = json!(p);
        v["preamp_note"] = json!("The file asks for a preamp. It is not applied: levels are yours to set. If the boosts clip, lower the trim yourself.");
    }
    Ok(v)
}

pub fn export_text(id: &str) -> Result<String, String> {
    let c = config()
        .chains
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("no such Output chain")?;
    Ok(to_apo(&c.bands))
}

/// Where a take records the player. Refused while a take is running (its links are set).
pub fn set_tap(app: &Arc<App>, t: &str) -> Result<Value, String> {
    if !matches!(t, "source" | "heard") {
        return Err("tap must be source or heard".into());
    }
    if app.recorder.is_recording() {
        return Err("a take is recording; change the tap between takes".into());
    }
    let _g = edit_lock();
    let mut next = config();
    next.tap = t.to_string();
    save(app, &next)?;
    rt().lock().unwrap().cfg = next;
    Ok(json!({ "ok": true, "tap": t }))
}

// ------------------------------------------------------------------ status

fn grid() -> Vec<f64> {
    eqdsp::log_grid(20.0, 20000.0, 120)
}

fn round2(v: &[f64]) -> Vec<f64> {
    v.iter().map(|x| (x * 100.0).round() / 100.0).collect()
}

fn state_of(id: &str, enabled: bool) -> &'static str {
    let g = rt().lock().unwrap();
    if g.busy.contains_key(id) {
        "starting"
    } else if g.live.contains_key(id) {
        "on"
    } else if g.errors.contains_key(id) {
        "error"
    } else if enabled {
        "starting"
    } else {
        "off"
    }
}

fn chain_json(id: &str) -> Value {
    let c = match config().chains.into_iter().find(|c| c.id == id) {
        Some(c) => c,
        None => return Value::Null,
    };
    let gr = grid();
    let (l, r) = (
        round2(&c.curve(Ch::Left, &gr)),
        round2(&c.curve(Ch::Right, &gr)),
    );
    let err = rt().lock().unwrap().errors.get(id).cloned();
    let mut v = serde_json::to_value(&c).unwrap_or(Value::Null);
    v["state"] = json!(state_of(id, c.enabled));
    v["error"] = json!(err);
    v["delay_samples"] = json!(c.delay_samples());
    v["curve"] = json!({ "freq": round2(&gr), "left": l, "right": r });
    v["flat"] = json!(
        c.bands.iter().all(|b| b.coef() == IDENTITY)
            && c.delay_ms == 0.0
            && !c.invert
            && c.trim_db == 0.0
    );
    v
}

pub fn status_json(_app: &App) -> Value {
    let cfg = config();
    let outs = crate::music_out::get()
        .map(|o| o.json())
        .unwrap_or(Value::Null);
    let speakers: Vec<Value> = outs["outputs"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|o| {
                    let name = o["name"].as_str().unwrap_or("");
                    let key = crate::music_out::level_key(name);
                    let chain = cfg.chains.iter().find(|c| crate::music_out::level_key(&c.output) == key).map(|c| c.id.clone());
                    json!({ "name": name, "key": key, "label": o["label"], "kind": o["kind"], "chosen": o["chosen"], "chain": chain })
                })
                .collect()
        })
        .unwrap_or_default();
    let chains: Vec<Value> = cfg.chains.iter().map(|c| chain_json(&c.id)).collect();
    let live = any_live();
    json!({
        "chains": chains,
        "speakers": speakers,
        "tap": cfg.tap,
        "processed": live,
        "limits": { "max_bands": MAX_BANDS, "max_chains": MAX_CHAINS, "max_delay_ms": MAX_DELAY_MS, "freq": [20, 20000], "q": [0.1, 30], "gain_db": [-24, 12], "trim_db": [-48, 6], "types": ["peak", "lowshelf", "highshelf", "lowpass", "highpass", "notch", "allpass"] },
        "rate": RATE,
        "note": "Chains are off until you turn one on. The trim is yours: nothing here changes a level.",
    })
}

/// Checks on one chain: the unit, its nodes, its links, and the curve against the settings.
pub fn check(id: &str) -> Result<Value, String> {
    let c = config()
        .chains
        .into_iter()
        .find(|c| c.id == id)
        .ok_or("no such Output chain")?;
    let mut checks: Vec<Value> = vec![];
    let mut add = |name: &str, ok: bool, detail: String| {
        checks.push(json!({ "name": name, "ok": ok, "detail": detail }))
    };
    add(
        "settings valid",
        c.validate().is_ok(),
        c.validate().err().unwrap_or_default(),
    );
    // Every slot is a stable filter and the whole chain stays within the controls' range.
    let stable = [Ch::Left, Ch::Right]
        .iter()
        .all(|ch| c.slots(*ch).iter().all(|s| s.usable()));
    add("filters stable", stable, "every biquad's poles are inside the unit circle and its coefficients are within PipeWire's limits".into());
    if !c.enabled {
        add(
            "on",
            false,
            "the chain is off; nothing is in the audio path".into(),
        );
        return Ok(json!({ "ok": false, "enabled": false, "checks": checks }));
    }
    let active = unit_active(id);
    add("client running", active, unit(id));
    let ids = node_ids();
    add("sink node", ids.contains_key(&c.node()), c.node());
    add(
        "output node",
        ids.contains_key(&format!("{}.out", c.node())),
        format!("{}.out", c.node()),
    );
    let live = rt().lock().unwrap().live.get(id).cloned();
    add(
        "settings applied",
        live.as_ref().is_some_and(|l| l.applied == c),
        "the running chain holds these settings".into(),
    );
    if let Some(Value::Array(objs)) = crate::pwgraph::dump() {
        let g = crate::music_out::parse(&Value::Array(objs), "");
        let sink = g.chain_sinks.iter().find(|s| s.name == c.node());
        let out = g
            .chain_outs
            .iter()
            .find(|s| s.0 == format!("{}.out", c.node()));
        let key = crate::music_out::level_key(&c.output);
        let spk = g
            .sinks
            .iter()
            .find(|s| crate::music_out::level_key(&s.name) == key);
        add("speaker present", spk.is_some(), c.output.clone());
        if let (Some(out), Some(spk)) = (out, spk) {
            let ins: Vec<u32> = spk.ports.iter().map(|p| p.0).collect();
            let linked = g
                .links
                .iter()
                .any(|l| out.1.iter().any(|p| p.0 == l.out_port) && ins.contains(&l.in_port));
            add(
                "chain output linked to the speaker",
                linked,
                spk.label.clone(),
            );
        }
        if let Some(sink) = sink {
            let ins: Vec<u32> = sink.ports.iter().map(|p| p.0).collect();
            let fed = g.links.iter().any(|l| ins.contains(&l.in_port));
            add(
                "player linked to the chain",
                fed || g.players.is_empty(),
                if g.players.is_empty() {
                    "no player stream right now".into()
                } else {
                    "the player feeds the chain".into()
                },
            );
        }
    }
    let ok = checks.iter().all(|c| c["ok"].as_bool().unwrap_or(false));
    Ok(json!({ "ok": ok, "enabled": true, "checks": checks }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain() -> Chain {
        Chain {
            id: "dac".into(),
            output: "alsa_output.x".into(),
            label: "DAC".into(),
            enabled: true,
            ..Chain::default()
        }
    }

    #[test]
    fn empty_chain_is_flat_and_valid() {
        let c = chain();
        assert!(c.validate().is_ok());
        assert!(c.slots(Ch::Left).iter().all(|s| *s == IDENTITY));
        assert_eq!(c.slots(Ch::Left).len(), MAX_BANDS);
        assert_eq!(c.mult(), 1.0);
        assert_eq!(c.delay_samples(), 0);
    }

    #[test]
    fn polarity_trim_and_delay() {
        let mut c = chain();
        c.invert = true;
        c.trim_db = -6.0;
        c.delay_ms = 2.5;
        assert!((c.mult() + 0.501187).abs() < 1e-5);
        assert_eq!(c.delay_samples(), 120);
        assert!((c.delay_s() - 0.0025).abs() < 1e-9);
    }

    #[test]
    fn limits_are_checked() {
        let mut c = chain();
        c.bands = vec![Band {
            freq: 5.0,
            ..Band::default()
        }];
        assert!(c.validate().unwrap_err().contains("frequency"));
        c.bands = vec![Band {
            gain_db: 40.0,
            ..Band::default()
        }];
        assert!(c.validate().unwrap_err().contains("gain"));
        c.bands = vec![Band {
            q: 0.0,
            ..Band::default()
        }];
        assert!(c.validate().unwrap_err().contains("Q"));
        c.bands = vec![Band::default(); 21];
        assert!(c.validate().unwrap_err().contains("at most 20"));
        // 20 on the left plus 20 on the right is fine: the limit is per channel.
        c.bands = (0..40)
            .map(|i| Band {
                ch: if i % 2 == 0 {
                    "left".into()
                } else {
                    "right".into()
                },
                ..Band::default()
            })
            .collect();
        assert!(c.validate().is_ok());
        c.bands.clear();
        c.delay_ms = 900.0;
        assert!(c.validate().unwrap_err().contains("delay"));
        c.delay_ms = 0.0;
        c.trim_db = 3.0;
        assert!(c.validate().is_ok());
        c.trim_db = 20.0;
        assert!(c.validate().unwrap_err().contains("trim"));
        c.trim_db = 0.0;
        c.id = "Bad Id".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn extreme_bands_are_refused_not_clamped() {
        let mut c = chain();
        // A +12 dB shelf at 20 Hz with a very high Q is not usable in bq_raw's range.
        c.bands = vec![Band {
            kind: BandType::LowShelf,
            freq: 20.0,
            q: 30.0,
            gain_db: 12.0,
            ..Band::default()
        }];
        let r = c.validate();
        // Either valid within the limits or refused with a reason; never a silent clamp.
        if let Err(e) = r {
            assert!(e.contains("band 1"));
        } else {
            assert!(c.slots(Ch::Left)[0].usable());
        }
    }

    #[test]
    fn a_speaker_has_one_chain() {
        let mut cfg = Config::default();
        cfg.chains.push(chain());
        let mut b = chain();
        b.id = "other".into();
        cfg.chains.push(b.clone());
        assert!(cfg.validate().unwrap_err().contains("one Output chain"));
        b.output = "raop_sink.Kitchen.local.10.0.0.5.7000".into();
        cfg.chains[1] = b.clone();
        assert!(cfg.validate().is_ok());
        // The same AirPlay speaker at a new address is the same speaker.
        let mut d = b.clone();
        d.id = "third".into();
        d.output = "raop_sink.Kitchen.local.10.0.0.9.7000".into();
        cfg.chains.push(d);
        assert!(cfg.validate().is_err());
        cfg.chains.pop();
        cfg.tap = "elsewhere".into();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn config_default_is_off_and_source_tap() {
        let c = Config::default();
        assert!(c.chains.is_empty());
        assert_eq!(c.tap, "source");
        let parsed: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, c);
    }

    #[test]
    fn conf_names_every_node_and_stays_in_range() {
        let mut c = chain();
        c.bands = vec![
            Band {
                freq: 100.0,
                q: 2.0,
                gain_db: -4.5,
                ..Band::default()
            },
            Band {
                kind: BandType::HighShelf,
                freq: 8000.0,
                q: 0.7,
                gain_db: 3.0,
                ch: "left".into(),
                ..Band::default()
            },
        ];
        c.delay_ms = 1.0;
        let t = pipewire_conf(&c);
        assert!(t.contains("node.name = \"tbase-oc-dac\""));
        assert!(t.contains("node.name = \"tbase-oc-dac.out\""));
        assert!(t.contains("node.autoconnect = false"));
        assert_eq!(t.matches("label = bq_raw").count(), 2 * MAX_BANDS);
        assert!(
            t.contains("name = bl0 ")
                && t.contains("name = br19 ")
                && t.contains("name = dl ")
                && t.contains("name = gr ")
        );
        assert!(t.contains("inputs = [ \"bl0:In\" \"br0:In\" ]"));
        assert!(t.contains("outputs = [ \"dl:Out\" \"dr:Out\" ]"));
        assert!(t.contains("audio.rate = 48000"));
        assert!(
            t.contains("\"Delay (s)\" = 0.0010000000") || t.contains("\"Delay (s)\" = 0.00100"),
            "{t}"
        );
        // The left channel's second band is the shelf (right has only the bell).
        assert_eq!(
            c.slots(Ch::Left)[1],
            eqdsp::coef(BandType::HighShelf, 8000.0, 0.7, 3.0, RATE)
        );
        assert_eq!(c.slots(Ch::Right)[1], IDENTITY);
    }

    #[test]
    fn curve_of_a_bell_peaks_where_it_should() {
        let mut c = chain();
        c.bands = vec![Band {
            freq: 1000.0,
            q: 3.0,
            gain_db: 6.0,
            ..Band::default()
        }];
        let g = eqdsp::log_grid(500.0, 2000.0, 61);
        let v = c.curve(Ch::Left, &g);
        let (i, m) = v.iter().enumerate().fold(
            (0, f64::MIN),
            |a, (i, x)| if *x > a.1 { (i, *x) } else { a },
        );
        assert!((g[i] - 1000.0).abs() < 60.0 && (m - 6.0).abs() < 0.1);
    }

    #[test]
    fn disabled_band_is_flat() {
        let mut c = chain();
        c.bands = vec![Band {
            gain_db: 6.0,
            on: false,
            ..Band::default()
        }];
        assert_eq!(c.slots(Ch::Left)[0], IDENTITY);
    }

    #[test]
    fn apo_round_trip() {
        let txt = "Preamp: -6.2 dB\nFilter 1: ON PK Fc 105 Hz Gain -3.2 dB Q 1.41\nFilter 2: ON LSC Fc 80 Hz Gain 4 dB Q 0.71\nFilter 3: OFF HSC Fc 9000 Hz Gain -2 dB Q 0.7\nFilter 4: ON HPQ Fc 30 Hz Q 0.7\n";
        let (b, pre) = parse_apo(txt).unwrap();
        assert_eq!(pre, Some(-6.2));
        assert_eq!(b.len(), 4);
        assert_eq!(b[0].kind, BandType::Peak);
        assert_eq!(b[0].freq, 105.0);
        assert_eq!(b[0].gain_db, -3.2);
        assert_eq!(b[1].kind, BandType::LowShelf);
        assert!(!b[2].on);
        assert_eq!(b[3].kind, BandType::HighPass);
        assert_eq!(b[3].gain_db, 0.0);
        let out = to_apo(&b);
        let (b2, _) = parse_apo(&out).unwrap();
        assert_eq!(b, b2);
    }

    #[test]
    fn apo_errors_are_specific() {
        assert!(parse_apo("").unwrap_err().contains("no filters"));
        assert!(parse_apo("Filter 1: ON XX Fc 100 Hz")
            .unwrap_err()
            .contains("not supported"));
        assert!(parse_apo("Filter 1: ON PK Gain 3 dB Q 1")
            .unwrap_err()
            .contains("Fc"));
        assert!(parse_apo("Filter 1: ON PK Fc abc Hz")
            .unwrap_err()
            .contains("bad frequency"));
        assert!(parse_apo("Preamp: loud").unwrap_err().contains("preamp"));
    }

    #[test]
    fn unit_file_is_the_one_in_the_repo() {
        assert!(UNIT_FILE.contains("ExecStart=/usr/bin/pipewire -c tbase-eq-%i.conf"));
        assert!(UNIT_FILE.contains("CPUAffinity=0-2"));
        assert!(!UNIT_FILE.lines().any(|l| l.trim() == "[Install]"));
    }

    /// Writes a sample conf for the bench scripts (scripts/eq-bench.sh): `EQ_DUMP_CONF=path cargo test dump_sample_conf -- --ignored`.
    #[test]
    #[ignore]
    fn dump_sample_conf() {
        if let Some(p) = std::env::var_os("EQ_DUMP_CONF") {
            let mut c = chain();
            c.id = "test".into();
            c.bands = vec![
                Band {
                    kind: BandType::Peak,
                    freq: 1000.0,
                    q: 2.0,
                    gain_db: -6.0,
                    ..Band::default()
                },
                Band {
                    kind: BandType::LowShelf,
                    freq: 120.0,
                    q: 0.7,
                    gain_db: 4.0,
                    ..Band::default()
                },
                Band {
                    kind: BandType::HighPass,
                    freq: 30.0,
                    q: 0.707,
                    gain_db: 0.0,
                    ..Band::default()
                },
            ];
            c.delay_ms = 1.0;
            std::fs::write(p, pipewire_conf(&c)).unwrap();
        }
    }
}
