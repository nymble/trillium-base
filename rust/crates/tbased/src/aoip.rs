// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Network audio: AES67/RTP send and receive streams, and hub mix buses.
//!
//! Everything runs in one separate PipeWire client process, `tbase-aes67.service`
//! (`pipewire -c tbase-aes67.conf`), the same pattern as the AirPlay sender, so adding or
//! removing a stream never restarts the main real-time graph. tbased writes that config from
//! `aoip.json`, starts the unit when anything is enabled and stops it when nothing is.
//!
//! - A **send** is an `rtp-sink` (48 kHz, L24, 1 ms packets, TTL 1) announced over SAP.
//! - A **receive** is an `rtp-source` (manual, or picked from the SAP list).
//! - A **bus** is a `filter-chain` virtual sink with gain, mute and a delay in whole samples;
//!   each bus input is a small `filter-chain` "strip" with its own gain, mute and delay that
//!   reads a source (a receive, a capture device, a sink monitor or another bus) and plays
//!   into the bus. PipeWire mixes everything linked into the bus input. The bus output goes to
//!   the local DAC, an AirPlay or other sink, a send, or nowhere.
//!
//! Gain, mute and delay change live (`pw-cli set-param`; delays measured sample-exact live and
//! after a restart). Anything else rewrites the config and restarts only this client (about
//! a second of silence on its streams). Nothing here touches MPD, the DAC volume or the synth.
//!
//! The unit mode (settings `[system].profile`) is one of two: `airplay` (the default; PTP
//! off, AirPlay 2 receive may run, EEE left as negotiated) or `multi-device` (PTP on over
//! UDP, AirPlay 2 receive and nqptp stopped, EEE off on eth0). They cannot share UDP
//! 319/320. The system clock is not changed in either mode.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, UdpSocket};
use std::os::fd::FromRawFd;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::paths;
use crate::state::App;

pub const UNIT: &str = "tbase-aes67.service";
pub const RATE: f64 = 48000.0;
const SAP_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 255);
const SAP_PORT: u16 = 9875;
const MAX_DELAY_S: f64 = 1.0;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/aoip", "Network audio: sends, receives, buses, discovered streams, stream stats, PTP and profile status"),
    ("PUT", "/api/v1/aoip", "Replace the network audio config (sends, receives, buses); gain, mute and delay apply live"),
    ("POST", "/api/v1/aoip/off", "Disable every send, receive and bus and stop the network audio client"),
    ("POST", "/api/v1/aoip/discover", "Listen for SAP announcements for 60 s"),
    ("GET", "/api/v1/net/ptp", "PTP state: ptp4l and phc2sys, port state, offset from the grandmaster, path delay; EEE on eth0"),
];

// ------------------------------------------------------------------ config

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Aoip {
    pub sends: Vec<Send>,
    pub receives: Vec<Recv>,
    pub buses: Vec<Bus>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Send {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// Multicast group (239.x.y.z).
    pub group: String,
    pub port: u16,
    /// What feeds the send besides a bus routed to it ("" = only buses). Source spec, see `target`.
    pub from: String,
    /// Announce over SAP (so other units and Dante Controller see it).
    pub announce: bool,
    /// Also deliver the multicast to this unit (needed to receive our own stream).
    pub loopback: bool,
}

impl Default for Send {
    fn default() -> Self {
        Send {
            id: String::new(),
            name: String::new(),
            enabled: false,
            group: "239.69.83.1".into(),
            port: 5004,
            from: String::new(),
            announce: true,
            loopback: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recv {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub group: String,
    pub port: u16,
    /// Receiver buffer (ms). A few ms on a clean LAN; more on Wi-Fi.
    pub latency_ms: u32,
    pub channels: u8,
}

impl Default for Recv {
    fn default() -> Self {
        Recv {
            id: String::new(),
            name: String::new(),
            enabled: false,
            group: "239.69.83.1".into(),
            port: 5004,
            latency_ms: 5,
            channels: 2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bus {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// "none", "dac", "sink:<node.name>" (AirPlay or any sink) or "send:<id>".
    pub out: String,
    pub gain_db: f32,
    pub mute: bool,
    /// Output (zone) delay in samples at 48 kHz.
    pub delay_samples: u32,
    pub inputs: Vec<Strip>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Strip {
    /// Source spec: "recv:<id>", "bus:<id>", "node:<node.name>" (a capture) or "monitor:<sink node.name>" / "monitor:dac".
    pub from: String,
    pub gain_db: f32,
    pub mute: bool,
    pub delay_samples: u32,
}

fn ok_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 24
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn ok_name(s: &str) -> bool {
    s.len() <= 200 && !s.chars().any(|c| c == '"' || c == '\\' || c.is_control())
}

fn ok_group(s: &str) -> bool {
    s.parse::<Ipv4Addr>()
        .map(|a| a.is_multicast() && a != SAP_GROUP)
        .unwrap_or(false)
}

impl Aoip {
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = std::collections::BTreeSet::new();
        for s in &self.sends {
            if !ok_id(&s.id) || !ids.insert(format!("send:{}", s.id)) {
                return Err(format!(
                    "send id {:?}: use 1-24 letters, digits, - or _, unique",
                    s.id
                ));
            }
            if !ok_group(&s.group) {
                return Err(format!(
                    "send {}: {} is not a multicast group (224-239.x.y.z)",
                    s.id, s.group
                ));
            }
            if s.port < 1024 || s.port % 2 == 1 {
                return Err(format!("send {}: use an even port of 1024 or more", s.id));
            }
            if !ok_name(&s.name) || !ok_name(&s.from) {
                return Err(format!("send {}: bad characters in name or source", s.id));
            }
        }
        for r in &self.receives {
            if !ok_id(&r.id) || !ids.insert(format!("recv:{}", r.id)) {
                return Err(format!(
                    "receive id {:?}: use 1-24 letters, digits, - or _, unique",
                    r.id
                ));
            }
            if !ok_group(&r.group) {
                return Err(format!(
                    "receive {}: {} is not a multicast group",
                    r.id, r.group
                ));
            }
            if r.port < 1024 {
                return Err(format!("receive {}: port below 1024", r.id));
            }
            if !(1..=500).contains(&r.latency_ms) {
                return Err(format!("receive {}: latency 1-500 ms", r.id));
            }
            if !(1..=8).contains(&r.channels) {
                return Err(format!("receive {}: 1-8 channels", r.id));
            }
            if !ok_name(&r.name) {
                return Err(format!("receive {}: bad characters in name", r.id));
            }
        }
        for b in &self.buses {
            if !ok_id(&b.id) || !ids.insert(format!("bus:{}", b.id)) {
                return Err(format!(
                    "bus id {:?}: use 1-24 letters, digits, - or _, unique",
                    b.id
                ));
            }
            if !ok_name(&b.name) || !ok_name(&b.out) {
                return Err(format!("bus {}: bad characters", b.id));
            }
            if !(b.out == "none"
                || b.out == "dac"
                || b.out.starts_with("sink:")
                || b.out.starts_with("send:"))
            {
                return Err(format!(
                    "bus {}: output must be none, dac, sink:<name> or send:<id>",
                    b.id
                ));
            }
            if b.inputs.len() > 16 {
                return Err(format!("bus {}: at most 16 inputs", b.id));
            }
            for g in std::iter::once((b.gain_db, b.delay_samples))
                .chain(b.inputs.iter().map(|i| (i.gain_db, i.delay_samples)))
            {
                if !(-90.0..=12.0).contains(&g.0) {
                    return Err(format!("bus {}: gain must be -90..+12 dB", b.id));
                }
                if g.1 as f64 > MAX_DELAY_S * RATE {
                    return Err(format!(
                        "bus {}: delay above {} samples (1 s)",
                        b.id,
                        (MAX_DELAY_S * RATE) as u32
                    ));
                }
            }
            for i in &b.inputs {
                if !ok_name(&i.from) || i.from.split_once(':').is_none() {
                    return Err(format!(
                        "bus {}: input source {:?} must be recv:, bus:, node: or monitor:",
                        b.id, i.from
                    ));
                }
                if i.from == format!("bus:{}", b.id) {
                    return Err(format!("bus {}: a bus cannot feed itself", b.id));
                }
            }
        }
        // Loops through other buses (a -> b -> a) would howl; refuse them.
        for b in &self.buses {
            let mut seen = vec![b.id.clone()];
            let mut stack: Vec<String> = b
                .inputs
                .iter()
                .filter_map(|i| i.from.strip_prefix("bus:").map(String::from))
                .collect();
            while let Some(x) = stack.pop() {
                if x == b.id {
                    return Err(format!("bus {}: routing loop through other buses", b.id));
                }
                if seen.contains(&x) {
                    continue;
                }
                seen.push(x.clone());
                if let Some(o) = self.buses.iter().find(|o| o.id == x) {
                    stack.extend(
                        o.inputs
                            .iter()
                            .filter_map(|i| i.from.strip_prefix("bus:").map(String::from)),
                    );
                }
            }
        }
        Ok(())
    }

    pub fn any_enabled(&self) -> bool {
        self.sends.iter().any(|s| s.enabled)
            || self.receives.iter().any(|r| r.enabled)
            || self.buses.iter().any(|b| b.enabled)
    }

    /// The config with live parameters (gain, mute, delay) cleared: equal keys mean a live update is enough.
    fn structure(&self) -> String {
        let mut c = self.clone();
        for b in &mut c.buses {
            b.gain_db = 0.0;
            b.mute = false;
            b.delay_samples = 0;
            for i in &mut b.inputs {
                i.gain_db = 0.0;
                i.mute = false;
                i.delay_samples = 0;
            }
        }
        serde_json::to_string(&c).unwrap_or_default()
    }
}

fn mult(db: f32, mute: bool) -> f64 {
    if mute {
        0.0
    } else {
        10f64.powf(db as f64 / 20.0)
    }
}

fn delay_s(samples: u32) -> f64 {
    samples as f64 / RATE
}

// ------------------------------------------------------------------ PipeWire config

/// (target node name, capture from a sink's monitor)
fn source_target(spec: &str, dac: &str) -> Option<(String, bool)> {
    let (k, v) = spec.split_once(':')?;
    Some(match k {
        "recv" => (format!("tbase-rx-{v}"), false),
        "bus" => (format!("tbase-bus-{v}"), true),
        "node" => (v.to_string(), false),
        "monitor" => (
            if v == "dac" {
                dac.to_string()
            } else {
                v.to_string()
            },
            true,
        ),
        _ => return None,
    })
}

fn strip_graph(prefix: &str, gain: f64, delay: f64) -> String {
    let _ = prefix;
    format!(
        r#"filter.graph = {{
            nodes = [
                {{ type = builtin name = dl label = delay config = {{ "max-delay" = {MAX_DELAY_S:.1} }} control = {{ "Delay (s)" = {delay:.9} }} }}
                {{ type = builtin name = dr label = delay config = {{ "max-delay" = {MAX_DELAY_S:.1} }} control = {{ "Delay (s)" = {delay:.9} }} }}
                {{ type = builtin name = gl label = linear control = {{ "Mult" = {gain:.6} "Add" = 0.0 }} }}
                {{ type = builtin name = gr label = linear control = {{ "Mult" = {gain:.6} "Add" = 0.0 }} }}
            ]
            links = [ {{ output = "dl:Out" input = "gl:In" }} {{ output = "dr:Out" input = "gr:In" }} ]
            inputs = [ "dl:In" "dr:In" ]
            outputs = [ "gl:Out" "gr:Out" ]
        }}"#
    )
}

pub fn pipewire_conf(c: &Aoip, dac: &str) -> String {
    let mut m = String::new();
    let sends: Vec<&Send> = c.sends.iter().filter(|s| s.enabled).collect();
    let recvs: Vec<&Recv> = c.receives.iter().filter(|r| r.enabled).collect();
    let buses: Vec<&Bus> = c.buses.iter().filter(|b| b.enabled).collect();
    let loop_any = sends.iter().any(|s| s.loopback);
    if sends.iter().any(|s| s.announce) {
        m += &format!(
            r#"    {{ name = libpipewire-module-rtp-sap
        args = {{
            local.ifname = "eth0"
            sap.ip = "{SAP_GROUP}"
            sap.port = {SAP_PORT}
            net.ttl = 1
            net.loop = {loop_any}
            stream.rules = [ {{ matches = [ {{ sess.sap.announce = true }} ] actions = {{ announce-stream = {{ }} }} }} ]
        }}
    }}
"#
        );
    }
    for s in &sends {
        let name = if s.name.is_empty() {
            format!("Trillium Base {}", s.id)
        } else {
            s.name.clone()
        };
        m += &format!(
            r#"    {{ name = libpipewire-module-rtp-sink
        args = {{
            local.ifname = "eth0"
            destination.ip = "{g}"
            destination.port = {p}
            net.mtu = 1280
            net.ttl = 1
            net.loop = {lp}
            sess.min-ptime = 1
            sess.max-ptime = 1
            sess.name = "{name}"
            sess.media = "audio"
            sess.ts-offset = 0
            sess.latency.msec = 2
            audio.format = "S24BE"
            audio.rate = 48000
            audio.channels = 2
            audio.position = [ FL FR ]
            stream.props = {{
                node.name = "tbase-tx-{id}"
                node.description = "Network send: {name}"
                media.class = "Audio/Sink"
                priority.session = 1
                priority.driver = 1
                sess.sap.announce = {ann}
                node.always-process = true
            }}
        }}
    }}
"#,
            g = s.group,
            p = s.port,
            lp = s.loopback,
            id = s.id,
            ann = s.announce
        );
        if let Some((t, mon)) = (!s.from.is_empty())
            .then(|| source_target(&s.from, dac))
            .flatten()
        {
            m += &strip_module(
                &format!("tbase-txin-{}", s.id),
                &format!("Into send {}", s.id),
                &t,
                mon,
                &format!("tbase-tx-{}", s.id),
                1.0,
                0.0,
            );
        }
    }
    for r in &recvs {
        let name = if r.name.is_empty() {
            format!("{}:{}", r.group, r.port)
        } else {
            r.name.clone()
        };
        let pos = if r.channels == 2 {
            "[ FL FR ]".to_string()
        } else if r.channels == 1 {
            "[ MONO ]".to_string()
        } else {
            format!(
                "[ {} ]",
                (0..r.channels)
                    .map(|i| format!("AUX{i}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        };
        m += &format!(
            r#"    {{ name = libpipewire-module-rtp-source
        args = {{
            local.ifname = "eth0"
            source.ip = "{g}"
            source.port = {p}
            sess.latency.msec = {lat}
            sess.ignore-ssrc = true
            sess.media = "audio"
            audio.format = "S24BE"
            audio.rate = 48000
            audio.channels = {ch}
            audio.position = {pos}
            stream.props = {{
                node.name = "tbase-rx-{id}"
                node.description = "Network receive: {name}"
                media.class = "Audio/Source"
                priority.session = 1
                node.always-process = true
            }}
        }}
    }}
"#,
            g = r.group,
            p = r.port,
            lat = r.latency_ms,
            ch = r.channels,
            id = r.id
        );
    }
    for b in &buses {
        let name = if b.name.is_empty() {
            b.id.clone()
        } else {
            b.name.clone()
        };
        let (target, auto) = match b.out.as_str() {
            "dac" => (Some(dac.to_string()), true),
            o if o.starts_with("sink:") => (Some(o[5..].to_string()), true),
            o if o.starts_with("send:") => (Some(format!("tbase-tx-{}", &o[5..])), true),
            _ => (None, false),
        };
        let target = target
            .map(|t| format!("target.object = \"{t}\"\n                "))
            .unwrap_or_default();
        m += &format!(
            r#"    {{ name = libpipewire-module-filter-chain
        args = {{
            node.description = "Hub bus: {name}"
            media.name = "Hub bus: {name}"
            {graph}
            audio.channels = 2
            audio.position = [ FL FR ]
            capture.props = {{
                node.name = "tbase-bus-{id}"
                media.class = "Audio/Sink"
                priority.session = 1
                priority.driver = 1
                node.always-process = true
            }}
            playback.props = {{
                node.name = "tbase-bus-{id}.out"
                {target}node.autoconnect = {auto}
                node.dont-fallback = true
                node.dont-reconnect = true
                stream.dont-remix = true
            }}
        }}
    }}
"#,
            id = b.id,
            graph = strip_graph("", mult(b.gain_db, b.mute), delay_s(b.delay_samples)),
        );
        for (i, s) in b.inputs.iter().enumerate() {
            if let Some((t, mon)) = source_target(&s.from, dac) {
                m += &strip_module(
                    &format!("tbase-strip-{}-{i}", b.id),
                    &format!("{} input {}", name, i + 1),
                    &t,
                    mon,
                    &format!("tbase-bus-{}", b.id),
                    mult(s.gain_db, s.mute),
                    delay_s(s.delay_samples),
                );
            }
        }
    }
    format!(
        r#"# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Written by tbased from aoip.json; edits here are overwritten. Network audio client
# (AES67/RTP sends and receives, hub buses), run by {UNIT}.
context.properties = {{
    log.level = 0
}}
context.spa-libs = {{
    audio.convert.* = audioconvert/libspa-audioconvert
    support.*       = support/libspa-support
}}
context.modules = [
    {{ name = libpipewire-module-rt
        args = {{ rt.prio = 20 }}
        flags = [ ifexists nofail ]
    }}
    {{ name = libpipewire-module-protocol-native }}
    {{ name = libpipewire-module-client-node }}
    {{ name = libpipewire-module-adapter }}
{m}]
"#
    )
}

fn strip_module(
    node: &str,
    desc: &str,
    from: &str,
    monitor: bool,
    to: &str,
    gain: f64,
    delay: f64,
) -> String {
    format!(
        r#"    {{ name = libpipewire-module-filter-chain
        args = {{
            node.description = "{desc}"
            media.name = "{desc}"
            {graph}
            audio.channels = 2
            audio.position = [ FL FR ]
            capture.props = {{
                node.name = "{node}"
                target.object = "{from}"
                stream.capture.sink = {monitor}
                node.dont-fallback = true
                node.dont-reconnect = true
                node.passive = true
            }}
            playback.props = {{
                node.name = "{node}.out"
                target.object = "{to}"
                node.dont-fallback = true
                node.dont-reconnect = true
                stream.dont-remix = true
            }}
        }}
    }}
"#,
        graph = strip_graph("", gain, delay)
    )
}

// ------------------------------------------------------------------ runtime state

#[derive(Clone, Debug, Default, Serialize)]
pub struct RxStat {
    pub packets: u64,
    pub lost: u64,
    pub loss_pct: f64,
    pub jitter_ms: f64,
    pub payload_bytes: usize,
    pub ptime_ms: f64,
    pub last_s_ago: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Disc {
    pub name: String,
    pub origin: String,
    pub group: String,
    pub port: u16,
    pub encoding: String,
    pub rate: u32,
    pub channels: u8,
    pub ptime: String,
    pub refclk: String,
    pub own: bool,
    #[serde(skip)]
    pub seen: Option<Instant>,
}

#[derive(Default)]
struct Rt {
    cfg: Aoip,
    applied: Option<String>,
    running: bool,
    error: Option<String>,
    stats: BTreeMap<String, (RxStat, Option<Instant>)>,
    disc: BTreeMap<String, Disc>,
    discover_until: Option<Instant>,
    sap_running: bool,
}

static RT: OnceLock<Mutex<Rt>> = OnceLock::new();
static GEN: AtomicU64 = AtomicU64::new(0);
static APPLY: Mutex<()> = Mutex::new(());

fn rt() -> &'static Mutex<Rt> {
    RT.get_or_init(|| Mutex::new(Rt::default()))
}

fn cfg_path(app: &App) -> std::path::PathBuf {
    app.paths.config.join("aoip.json")
}

fn conf_path() -> std::path::PathBuf {
    paths::home().join(".config/pipewire/tbase-aes67.conf")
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

pub fn config() -> Aoip {
    rt().lock().unwrap().cfg.clone()
}

/// Load aoip.json and the profile at startup. Never blocks: unit and network changes run on a thread.
pub fn init(app: Arc<App>) {
    let c: Aoip = std::fs::read(cfg_path(&app))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    rt().lock().unwrap().cfg = c;
    let a = app.clone();
    std::thread::spawn(move || {
        apply_profile(&a);
        apply_streams(&a, true);
    });
}

/// Replace the config: validate, save, then apply on a background thread.
pub fn put(app: &Arc<App>, c: Aoip) -> Result<(), String> {
    c.validate()?;
    let bytes = serde_json::to_vec_pretty(&c).map_err(|e| e.to_string())?;
    paths::write_atomic(&cfg_path(app), &bytes).map_err(|e| e.to_string())?;
    rt().lock().unwrap().cfg = c;
    let a = app.clone();
    std::thread::spawn(move || apply_streams(&a, false));
    Ok(())
}

pub fn all_off(app: &Arc<App>) -> Result<(), String> {
    let mut c = config();
    c.sends.iter_mut().for_each(|s| s.enabled = false);
    c.receives.iter_mut().for_each(|s| s.enabled = false);
    c.buses.iter_mut().for_each(|s| s.enabled = false);
    put(app, c)
}

fn apply_streams(app: &Arc<App>, startup: bool) {
    let _g = APPLY.lock().unwrap();
    let c = config();
    let dac = app.settings().audio.dac_sink;
    let (applied, running) = {
        let g = rt().lock().unwrap();
        (g.applied.clone(), g.running)
    };
    let res: Result<(), String> = (|| {
        if !c.any_enabled() {
            if running || !startup {
                let _ = run("systemctl", &["--user", "stop", UNIT], 10);
            }
            let mut g = rt().lock().unwrap();
            g.running = false;
            g.applied = None;
            return Ok(());
        }
        let key = c.structure();
        if running && applied.as_deref() == Some(key.as_str()) {
            // Same graph: push gain, mute and delay to the running nodes.
            if live_params(&c).is_ok() {
                std::fs::write(conf_path(), pipewire_conf(&c, &dac)).ok();
                return Ok(());
            }
        }
        std::fs::create_dir_all(conf_path().parent().unwrap()).ok();
        std::fs::write(conf_path(), pipewire_conf(&c, &dac)).map_err(|e| e.to_string())?;
        run("systemctl", &["--user", "restart", UNIT], 10)?;
        let mut g = rt().lock().unwrap();
        g.running = true;
        g.applied = Some(key);
        Ok(())
    })();
    {
        let mut g = rt().lock().unwrap();
        g.error = res.as_ref().err().cloned();
    }
    match &res {
        Ok(()) if c.any_enabled() => app.event(
            "info",
            format!(
                "network audio: {} send(s), {} receive(s), {} bus(es) on",
                c.sends.iter().filter(|s| s.enabled).count(),
                c.receives.iter().filter(|s| s.enabled).count(),
                c.buses.iter().filter(|s| s.enabled).count()
            ),
        ),
        Ok(()) => {}
        Err(e) => app.event("warn", format!("network audio: {e}")),
    }
    restart_monitors();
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

fn set_params(id: u64, gain: f64, delay: f64) -> Result<(), String> {
    let p = format!("{{ params = [ \"gl:Mult\" {gain:.6} \"gr:Mult\" {gain:.6} \"dl:Delay (s)\" {delay:.9} \"dr:Delay (s)\" {delay:.9} ] }}");
    run("pw-cli", &["set-param", &id.to_string(), "Props", &p], 3).map(|_| ())
}

fn live_params(c: &Aoip) -> Result<(), String> {
    let ids = node_ids();
    for b in c.buses.iter().filter(|b| b.enabled) {
        let id = ids
            .get(&format!("tbase-bus-{}", b.id))
            .ok_or("bus node missing")?;
        set_params(*id, mult(b.gain_db, b.mute), delay_s(b.delay_samples))?;
        for (i, s) in b.inputs.iter().enumerate() {
            if let Some(id) = ids.get(&format!("tbase-strip-{}-{i}", b.id)) {
                set_params(*id, mult(s.gain_db, s.mute), delay_s(s.delay_samples))?;
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ stream stats and SAP

fn mcast_socket(group: Ipv4Addr, port: u16) -> Result<UdpSocket, String> {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err("socket".into());
        }
        let one: libc::c_int = 1;
        let sz = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            &one as *const _ as *const libc::c_void,
            sz,
        );
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEPORT,
            &one as *const _ as *const libc::c_void,
            sz,
        );
        let mut sa: libc::sockaddr_in = std::mem::zeroed();
        sa.sin_family = libc::AF_INET as libc::sa_family_t;
        sa.sin_port = port.to_be();
        sa.sin_addr = libc::in_addr {
            s_addr: u32::from(group).to_be(),
        };
        if libc::bind(
            fd,
            &sa as *const _ as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        ) != 0
        {
            libc::close(fd);
            return Err(format!(
                "bind {group}:{port}: {}",
                std::io::Error::last_os_error()
            ));
        }
        let s = UdpSocket::from_raw_fd(fd);
        s.join_multicast_v4(&group, &Ipv4Addr::UNSPECIFIED)
            .map_err(|e| format!("join {group}: {e}"))?;
        s.set_read_timeout(Some(Duration::from_millis(500))).ok();
        Ok(s)
    }
}

/// Start the per-receive stat readers and the SAP listener for the current config.
fn restart_monitors() {
    let gen = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let (c, running) = {
        let g = rt().lock().unwrap();
        (g.cfg.clone(), g.running)
    };
    {
        let mut g = rt().lock().unwrap();
        g.stats
            .retain(|k, _| c.receives.iter().any(|r| r.enabled && &r.id == k));
    }
    if running {
        for r in c.receives.iter().filter(|r| r.enabled) {
            let (id, group, port) = (
                r.id.clone(),
                r.group.parse().unwrap_or(Ipv4Addr::UNSPECIFIED),
                r.port,
            );
            std::thread::Builder::new()
                .name(format!("aoip-rx-{id}"))
                .spawn(move || rx_stats(gen, id, group, port))
                .ok();
        }
    }
    ensure_sap();
}

fn rx_stats(gen: u64, id: String, group: Ipv4Addr, port: u16) {
    let sock = match mcast_socket(group, port) {
        Ok(s) => s,
        Err(e) => {
            rt().lock().unwrap().error = Some(format!("receive {id} stats: {e}"));
            return;
        }
    };
    let mut buf = [0u8; 2048];
    let (mut first, mut max_seq, mut cycles, mut received) = (None::<u16>, 0u16, 0u64, 0u64);
    let (mut jitter, mut last_transit) = (0f64, None::<f64>);
    let t0 = Instant::now();
    let mut flush = Instant::now();
    let mut st = RxStat::default();
    let mut last_seen = None;
    while GEN.load(Ordering::SeqCst) == gen {
        if let Ok(n) = sock.recv(&mut buf) {
            if n < 12 || buf[0] >> 6 != 2 {
                continue;
            }
            let cc = (buf[0] & 0x0f) as usize;
            let seq = u16::from_be_bytes([buf[2], buf[3]]);
            let ts = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
            let now = Instant::now();
            received += 1;
            match first {
                None => {
                    first = Some(seq);
                    max_seq = seq;
                }
                Some(_) => {
                    let d = seq.wrapping_sub(max_seq);
                    if d > 0 && d < 0x8000 {
                        if seq < max_seq {
                            cycles += 1 << 16;
                        }
                        max_seq = seq;
                    }
                }
            }
            // RFC 3550 interarrival jitter, in samples at 48 kHz.
            let arrival = now.duration_since(t0).as_secs_f64() * RATE;
            let transit = arrival - ts as f64;
            if let Some(lt) = last_transit {
                let d = (transit - lt).abs();
                if d < RATE {
                    jitter += (d - jitter) / 16.0;
                }
            }
            last_transit = Some(transit);
            st.payload_bytes = n - 12 - 4 * cc;
            st.ptime_ms = st.payload_bytes as f64 / 6.0 / 48.0; // 2 ch x 3 bytes
            last_seen = Some(now);
        }
        if flush.elapsed() >= Duration::from_millis(500) {
            flush = Instant::now();
            if let Some(f) = first {
                let expected = cycles + max_seq as u64 - f as u64 + 1;
                st.packets = received;
                st.lost = expected.saturating_sub(received);
                st.loss_pct = if expected > 0 {
                    100.0 * st.lost as f64 / expected as f64
                } else {
                    0.0
                };
                st.jitter_ms = jitter / 48.0;
            }
            rt().lock()
                .unwrap()
                .stats
                .insert(id.clone(), (st.clone(), last_seen));
        }
    }
}

fn ensure_sap() {
    let want = {
        let g = rt().lock().unwrap();
        g.running
            || g.discover_until
                .map(|t| t > Instant::now())
                .unwrap_or(false)
    };
    let mut g = rt().lock().unwrap();
    if !want || g.sap_running {
        return;
    }
    g.sap_running = true;
    drop(g);
    std::thread::Builder::new()
        .name("aoip-sap".into())
        .spawn(sap_loop)
        .ok();
}

fn sap_loop() {
    let sock = mcast_socket(SAP_GROUP, SAP_PORT);
    let mut buf = [0u8; 4096];
    loop {
        {
            let mut g = rt().lock().unwrap();
            let want = g.running
                || g.discover_until
                    .map(|t| t > Instant::now())
                    .unwrap_or(false);
            g.disc.retain(|_, d| {
                d.seen
                    .map(|t| t.elapsed() < Duration::from_secs(300))
                    .unwrap_or(false)
            });
            if !want || sock.is_err() {
                if let Err(e) = &sock {
                    g.error = Some(format!("SAP listener: {e}"));
                }
                g.sap_running = false;
                return;
            }
        }
        let Ok(s) = &sock else { return };
        let Ok((n, _)) = s.recv_from(&mut buf) else {
            continue;
        };
        if let Some((key, delete, d)) = parse_sap(&buf[..n]) {
            let mut g = rt().lock().unwrap();
            if delete {
                g.disc.remove(&key);
            } else if let Some(d) = d {
                g.disc.insert(key, d);
            }
        }
    }
}

/// SAP (RFC 2974) packet: (key, deletion, parsed SDP).
pub fn parse_sap(p: &[u8]) -> Option<(String, bool, Option<Disc>)> {
    if p.len() < 8 || p[0] >> 5 != 1 {
        return None;
    }
    let ipv6 = p[0] & 0x10 != 0;
    let delete = p[0] & 0x04 != 0;
    if p[0] & 0x03 != 0 {
        return None;
    } // encrypted or compressed
    let auth = p[1] as usize * 4;
    let hash = u16::from_be_bytes([p[2], p[3]]);
    let alen = if ipv6 { 16 } else { 4 };
    let origin = if ipv6 {
        "ipv6".to_string()
    } else {
        Ipv4Addr::new(p[4], p[5], p[6], p[7]).to_string()
    };
    let mut i = 4 + alen + auth;
    if i > p.len() {
        return None;
    }
    if !p[i..].starts_with(b"v=0") {
        let z = p[i..].iter().position(|&b| b == 0)?;
        i += z + 1;
    }
    let sdp = String::from_utf8_lossy(&p[i..]);
    let key = format!("{origin}/{hash}");
    let mut d = Disc {
        name: String::new(),
        origin,
        group: String::new(),
        port: 0,
        encoding: String::new(),
        rate: 0,
        channels: 0,
        ptime: String::new(),
        refclk: String::new(),
        own: false,
        seen: Some(Instant::now()),
    };
    let mut pt = String::new();
    for l in sdp.lines() {
        let l = l.trim();
        if let Some(v) = l.strip_prefix("s=") {
            d.name = v.to_string();
        } else if let Some(v) = l.strip_prefix("c=IN IP4 ") {
            d.group = v.split('/').next().unwrap_or("").to_string();
        } else if let Some(v) = l.strip_prefix("m=audio ") {
            let mut it = v.split_whitespace();
            d.port = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            pt = it.nth(1).unwrap_or("").to_string();
        } else if let Some(v) = l.strip_prefix("a=rtpmap:") {
            if let Some((p, enc)) = v.split_once(' ') {
                if p == pt || pt.is_empty() {
                    let mut e = enc.split('/');
                    d.encoding = e.next().unwrap_or("").to_string();
                    d.rate = e.next().and_then(|x| x.parse().ok()).unwrap_or(0);
                    d.channels = e.next().and_then(|x| x.parse().ok()).unwrap_or(1);
                }
            }
        } else if let Some(v) = l.strip_prefix("a=ptime:") {
            d.ptime = v.to_string();
        } else if let Some(v) = l.strip_prefix("a=ts-refclk:") {
            d.refclk = v.to_string();
        }
    }
    Some((key, delete, if d.port > 0 { Some(d) } else { None }))
}

pub fn discover() {
    rt().lock().unwrap().discover_until = Some(Instant::now() + Duration::from_secs(60));
    ensure_sap();
}

// ------------------------------------------------------------------ profile: PTP and EEE

fn ptp_instance(s: &tbase_core::settings::System) -> String {
    let tr = if s.ptp_transport == "L2" {
        "L2"
    } else {
        "UDPv4"
    };
    format!("tbase-ptp4l@{tr}-{}.service", s.ptp_priority1)
}

fn eee_marker() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into()))
        .join("tbase-eee-off")
}

/// What apply_profile will do. `profile_changed` is true when the user just picked a
/// new mode (start or stop the AirPlay 2 receiver). On a tbased restart it is false, so
/// an already-airplay unit leaves the receiver as found.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfilePlan {
    pub profile: String,
    pub ptp_unit: String,
    pub ptp: bool,
    /// phc2sys would set the system clock on a PTP follower; it is never started.
    pub phc2sys: bool,
    pub eee_off: bool,
    /// Some(false) stop, Some(true) start, None leave as found.
    pub airplay_rx: Option<bool>,
}

pub fn plan_profile(s: &tbase_core::settings::System, profile_changed: bool) -> ProfilePlan {
    let md = s.multi_device();
    ProfilePlan {
        profile: if md {
            "multi-device".into()
        } else {
            "airplay".into()
        },
        ptp_unit: ptp_instance(s),
        ptp: md,
        phc2sys: false,
        eee_off: md,
        airplay_rx: if md {
            Some(false)
        } else if profile_changed {
            Some(true)
        } else {
            None
        },
    }
}

fn rx_held() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into()))
        .join("tbase-airplay-rx-held")
}

/// Bring PTP, the AirPlay 2 receiver and EEE in line with the mode. Runs on a background thread.
/// Never starts phc2sys (the system clock stays with systemd-timesyncd).
pub fn apply_profile(app: &App) {
    apply_profile_changed(app, false);
}

pub fn apply_profile_changed(app: &App, profile_changed: bool) {
    let s = app.settings().system;
    let plan = plan_profile(&s, profile_changed);
    let mut notes = vec![];
    // AirPlay 2 receive vs PTP: they cannot share UDP 319/320. Stop the receiver (and nqptp)
    // before starting ptp4l; stop ptp4l before starting the receiver.
    if plan.airplay_rx == Some(false) {
        let on = run(
            "systemctl",
            &["--user", "is-active", "shairport-sync.service"],
            3,
        )
        .map(|o| o.trim() == "active")
        .unwrap_or(false)
            || run("systemctl", &["is-active", "nqptp.service"], 3)
                .map(|o| o.trim() == "active")
                .unwrap_or(false);
        if on {
            match run("tbase-airplay", &["receiver", "off"], 40) {
                Ok(_) => {
                    std::fs::write(rx_held(), b"1").ok();
                    notes.push("AirPlay 2 receive off (UDP 319/320 free for PTP)".into());
                }
                Err(e) => notes.push(format!("AirPlay 2 receive did not stop: {e}")),
            }
        }
    }
    let want = plan.ptp.then(|| plan.ptp_unit.clone());
    let active = run(
        "systemctl",
        &[
            "list-units",
            "--plain",
            "--no-legend",
            "--state=active",
            "tbase-ptp4l@*",
            "tbase-phc2sys.service",
        ],
        5,
    )
    .unwrap_or_default();
    for u in active.lines().filter_map(|l| l.split_whitespace().next()) {
        // Always stop phc2sys: it would set the system clock on a follower.
        if Some(u) != want.as_deref() {
            let _ = crate::privops::unit(u, tbase_priv::UnitAction::Stop);
            notes.push(format!("stopped {u}"));
        }
    }
    if let Some(u) = &want {
        if !active.contains(u.as_str()) {
            match crate::privops::unit(u, tbase_priv::UnitAction::Start) {
                Ok(_) => notes.push(format!("started {u}")),
                Err(e) => notes.push(format!("PTP did not start: {e}")),
            }
        }
    }
    if plan.airplay_rx == Some(true) && (profile_changed || rx_held().exists()) {
        match run("tbase-airplay", &["receiver", "on"], 40) {
            Ok(_) => {
                std::fs::remove_file(rx_held()).ok();
                notes.push("AirPlay 2 receive on".into());
            }
            Err(e) => notes.push(format!("AirPlay 2 receive did not start: {e}")),
        }
    }
    // EEE: off only in multi-device; put it back only if we turned it off. Changing EEE can
    // drop the link for a few seconds.
    let marker = eee_marker();
    if plan.eee_off {
        if !marker.exists() && eee_state().map(|v| v.0).unwrap_or(false) {
            match eee_set(false) {
                Ok(_) => {
                    std::fs::write(&marker, b"1").ok();
                    notes.push("EEE off on eth0".into());
                }
                Err(e) => notes.push(format!("EEE: {e}")),
            }
        }
    } else if marker.exists()
        && eee_set(true).is_ok()
    {
        std::fs::remove_file(&marker).ok();
        notes.push("EEE back on for eth0".into());
    }
    if !notes.is_empty() {
        app.event(
            "info",
            format!("mode {}: {}", plan.profile, notes.join("; ")),
        );
    }
}

/// Energy-Efficient Ethernet on eth0, through tbase-privd.
fn eee_set(on: bool) -> Result<serde_json::Value, String> {
    crate::privops::call(
        tbase_core::authz::Capability::ManageServices,
        tbase_priv::Request::EeeSet { on },
        None,
        std::time::Duration::from_secs(10),
    )
}

/// (enabled, active) for eth0.
fn eee_state() -> Option<(bool, bool)> {
    let o = crate::privops::call(
        tbase_core::authz::Capability::View,
        tbase_priv::Request::EeeShow,
        None,
        std::time::Duration::from_secs(5),
    )
    .ok()?["output"]
        .as_str()?
        .to_string();
    let l = o.lines().find(|l| l.contains("EEE status"))?;
    Some((l.contains("enabled"), l.contains("- active")))
}

pub fn ptp_json(app: &App) -> Value {
    let s = app.settings().system;
    let unit = ptp_instance(&s);
    let active = |u: &str| {
        run("systemctl", &["is-active", u], 3)
            .map(|o| o.trim() == "active")
            .unwrap_or(false)
    };
    let (p_on, s_on) = (active(&unit), active("tbase-phc2sys.service"));
    let rx = run(
        "systemctl",
        &["--user", "is-active", "shairport-sync.service"],
        3,
    )
    .map(|o| o.trim() == "active")
    .unwrap_or(false);
    let mut v = json!({
        "mode": if s.multi_device() { "multi-device" } else { "airplay" },
        "wanted": s.ptp_on(), "ptp4l": p_on, "phc2sys": s_on, "phc2sys_wanted": false,
        "unit": unit, "transport": s.ptp_transport,
        "nqptp_holds_udp_319_320": active("nqptp.service"),
        "airplay_rx": rx,
        "system_clock": "systemd-timesyncd",
    });
    if p_on {
        let me = format!("/tmp/tbase-pmc.{}", std::process::id());
        if let Ok(o) = run(
            "pmc",
            &[
                "-u",
                "-b",
                "0",
                "-s",
                "/var/run/ptp4lro",
                "-i",
                &me,
                "GET CURRENT_DATA_SET",
                "GET PORT_DATA_SET",
                "GET PARENT_DATA_SET",
            ],
            3,
        ) {
            let f = |k: &str| {
                o.lines()
                    .find_map(|l| l.trim().strip_prefix(k).map(|x| x.trim().to_string()))
            };
            v["offset_ns"] = json!(f("offsetFromMaster").and_then(|x| x.parse::<f64>().ok()));
            v["path_delay_ns"] = json!(f("meanPathDelay").and_then(|x| x.parse::<f64>().ok()));
            v["steps_removed"] = json!(f("stepsRemoved").and_then(|x| x.parse::<u32>().ok()));
            v["port_state"] = json!(f("portState"));
            v["grandmaster"] = json!(f("grandmasterIdentity"));
        }
        std::fs::remove_file(&me).ok();
    }
    let eee = eee_state();
    v["eee"] = json!({ "enabled": eee.map(|e| e.0), "active": eee.map(|e| e.1), "off_by_profile": eee_marker().exists(), "wanted_off": s.eee_off_on() });
    v
}

// ------------------------------------------------------------------ status

pub fn status_json(app: &App) -> Value {
    let unit = run("systemctl", &["--user", "is-active", UNIT], 3)
        .map(|o| o.trim().to_string())
        .unwrap_or_else(|e| {
            e.lines()
                .next()
                .unwrap_or("inactive")
                .split(':')
                .next_back()
                .unwrap_or("")
                .trim()
                .to_string()
        });
    let g = rt().lock().unwrap();
    let own: Vec<String> = g
        .cfg
        .sends
        .iter()
        .filter(|s| s.enabled)
        .map(|s| format!("{}:{}", s.group, s.port))
        .collect();
    let disc: Vec<Value> = g
        .disc
        .values()
        .map(|d| {
            let mut v = serde_json::to_value(d).unwrap_or_default();
            v["own"] = json!(own.contains(&format!("{}:{}", d.group, d.port)));
            v["age_s"] = json!(d.seen.map(|t| t.elapsed().as_secs()));
            v
        })
        .collect();
    let stats: BTreeMap<String, Value> = g
        .stats
        .iter()
        .map(|(k, (s, seen))| {
            let mut v = serde_json::to_value(s).unwrap_or_default();
            v["last_s_ago"] =
                json!(seen.map(|t| (t.elapsed().as_secs_f64() * 10.0).round() / 10.0));
            (k.clone(), v)
        })
        .collect();
    json!({
        "config": g.cfg,
        "client": { "unit": UNIT, "state": unit, "running": g.running },
        "error": g.error,
        "discovered": disc,
        "discovering": g.discover_until.map(|t| t > Instant::now()).unwrap_or(false),
        "stats": stats,
        "xruns": app.shared.xruns.load(Ordering::Relaxed),
        "profile": app.settings().system,
        "rate": RATE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sap_parses_sdp() {
        let mut p = vec![0x20, 0, 0x12, 0x34, 192, 168, 1, 9];
        p.extend_from_slice(b"application/sdp\0v=0\r\no=- 1 1 IN IP4 192.168.1.9\r\ns=Stage left\r\nc=IN IP4 239.69.1.2/32\r\nt=0 0\r\nm=audio 5004 RTP/AVP 98\r\na=rtpmap:98 L24/48000/2\r\na=ptime:1\r\n");
        let (k, del, d) = parse_sap(&p).unwrap();
        let d = d.unwrap();
        assert_eq!(
            (
                k.as_str(),
                del,
                d.name.as_str(),
                d.group.as_str(),
                d.port,
                d.encoding.as_str(),
                d.rate,
                d.channels
            ),
            (
                "192.168.1.9/4660",
                false,
                "Stage left",
                "239.69.1.2",
                5004,
                "L24",
                48000,
                2
            )
        );
    }

    #[test]
    fn refuses_loops_and_bad_groups() {
        let mut c = Aoip::default();
        c.buses.push(Bus {
            id: "a".into(),
            out: "none".into(),
            inputs: vec![Strip {
                from: "bus:b".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        c.buses.push(Bus {
            id: "b".into(),
            out: "none".into(),
            inputs: vec![Strip {
                from: "bus:a".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(c.validate().unwrap_err().contains("loop"));
        let mut c = Aoip::default();
        c.sends.push(Send {
            id: "x".into(),
            group: "10.0.0.1".into(),
            ..Default::default()
        });
        assert!(c.validate().is_err());
    }

    #[test]
    fn plan_airplay_leaves_receiver_on_restart() {
        let mut s = tbase_core::settings::System::default();
        s.profile = "standalone".into();
        s.normalize();
        let p = plan_profile(&s, false);
        assert_eq!(p.profile, "airplay");
        assert!(!p.ptp && !p.phc2sys && !p.eee_off && p.airplay_rx.is_none());
        let p = plan_profile(&s, true);
        assert_eq!(p.airplay_rx, Some(true));
    }

    #[test]
    fn plan_multi_device_stops_receiver_starts_ptp() {
        let mut s = tbase_core::settings::System::default();
        s.profile = "multi-unit".into();
        s.normalize();
        let p = plan_profile(&s, false);
        assert_eq!(p.profile, "multi-device");
        assert!(p.ptp && !p.phc2sys && p.eee_off);
        assert_eq!(p.airplay_rx, Some(false));
        assert!(p.ptp_unit.contains("UDPv4"));
        let p2 = plan_profile(&s, true);
        assert_eq!(p2.airplay_rx, Some(false));
    }

    #[test]
    fn live_change_keeps_structure() {
        let mut c = Aoip::default();
        c.buses.push(Bus {
            id: "a".into(),
            out: "dac".into(),
            enabled: true,
            ..Default::default()
        });
        let k = c.structure();
        c.buses[0].gain_db = -6.0;
        c.buses[0].mute = true;
        c.buses[0].delay_samples = 480;
        assert_eq!(k, c.structure());
        let conf = pipewire_conf(&c, "dac-sink");
        assert!(conf.contains("tbase-bus-a") && conf.contains("target.object = \"dac-sink\""));
        c.buses[0].out = "none".into();
        assert_ne!(k, c.structure());
    }
}
