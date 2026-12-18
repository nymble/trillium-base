// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! AirPlay (RAOP) sessions as first-class, supervised objects.
//!
//! The AirPlay sender (tbase-airplay-sender.service) runs PipeWire's raop-sink module, one
//! Audio/Sink per speaker. That module opens its RTSP session (TCP to the speaker's port 7000,
//! plus UDP control, timing and audio) only when the sink's format is set, that is when the
//! sink goes from suspended to running. If the speaker later closes the session (another
//! AirPlay source takes it over, the speaker restarts or drops off Wi-Fi briefly), the module
//! frees its sockets and never reconnects while the sink stays running: the player keeps
//! playing into a sink that sends nothing, and nothing in PipeWire reports it.
//!
//! This module makes that visible and heals it:
//! - every RAOP sink gets a live session state (streaming, connecting, idle, stalled, error)
//!   from the kernel's socket tables (/proc/net/{tcp,udp}{,6}) and the PipeWire graph;
//! - mDNS metadata (model, AirPlay 2, Apple stereo pair leader or follower) labels speakers;
//! - a stalled session is reconnected by suspending and resuming that one sink, which makes
//!   raop-sink tear down and open a fresh session. Volumes are never touched: the sink keeps
//!   its own volume, and PipeWire re-sends that same value to the speaker on connect;
//! - automatic reconnects are bounded (cooldown, and a cap per window) so a speaker that
//!   another device keeps taking over is never fought over in a loop.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

use crate::state::App;

/// A playing sink with no AirPlay stream for this long is stalled (a healthy session opens in
/// well under 2 s; HomePods have taken up to about 3 s).
pub const STALL_AFTER: Duration = Duration::from_secs(6);
/// Least time between two automatic reconnects of one speaker.
pub const AUTO_COOLDOWN: Duration = Duration::from_secs(60);
/// At most AUTO_MAX automatic reconnects per speaker within AUTO_WINDOW; then it waits for
/// the user (or for the session to come back by itself).
pub const AUTO_WINDOW: Duration = Duration::from_secs(600);
pub const AUTO_MAX: usize = 3;
/// Least time between two manual reconnects of one speaker.
pub const MANUAL_MIN_GAP: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_secs(2);
const META_EVERY: Duration = Duration::from_secs(60);

// ---- sink names ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Target {
    pub host: String,
    pub ip: String,
    pub port: u16,
}

/// raop-discover names sinks raop_sink.HOST.local.IP.PORT (the IP may be IPv6).
pub fn parse_sink_name(name: &str) -> Option<Target> {
    let rest = name.strip_prefix("raop_sink.")?;
    let (host, tail) = rest.split_once(".local.")?;
    let (ip, port) = tail.rsplit_once('.')?;
    let port: u16 = port.parse().ok()?;
    ip.parse::<IpAddr>().ok()?;
    Some(Target {
        host: host.to_string(),
        ip: ip.to_string(),
        port,
    })
}

// ---- mDNS metadata ------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Meta {
    /// AirPlay service name (what Apple menus show), e.g. "Office (2)".
    pub name: String,
    /// mDNS host without ".local", e.g. "Office-2" (matches the sink name).
    pub host: String,
    pub ip: String,
    pub model: String,
    /// The speaker speaks AirPlay 2 (it still accepts classic RAOP when et includes 0).
    pub airplay2: bool,
    /// Offered RAOP encryption types (et): 0 none, 1 RSA, 3 FairPlay, 4 MFi, 5 FairPlay SAPv2.5.
    pub encryption: Vec<u32>,
    pub transport: String,
    /// RAOP status flags (sf).
    pub status_flags: u64,
    /// AirPlay group id (gid) and Home group name (gpn).
    pub group_id: String,
    pub group_name: String,
    /// Apple stereo pair (tight-sync) id; empty for a single speaker.
    pub pair_id: String,
    /// solo | pair-leader | pair-follower
    pub role: String,
}

fn txt(rec: &str) -> BTreeMap<String, String> {
    rec.split("\" \"")
        .map(|x| x.trim_matches('"'))
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

struct Rec {
    proto: String,
    name: String,
    host: String,
    ip: String,
    txt: BTreeMap<String, String>,
}

fn avahi_recs(text: &str) -> Vec<Rec> {
    let mut v = vec![];
    for l in text.lines() {
        let f: Vec<&str> = l.splitn(10, ';').collect();
        if f.len() < 10 || f[0] != "=" || f[1] == "lo" {
            continue;
        }
        let inst = crate::music_out::avahi_unescape(f[3]);
        let name = inst
            .split_once('@')
            .map(|x| x.1)
            .unwrap_or(&inst)
            .to_string();
        v.push(Rec {
            proto: f[2].to_string(),
            name,
            host: f[6].trim_end_matches(".local").to_string(),
            ip: f[7].to_string(),
            txt: txt(f[9]),
        });
    }
    v
}

/// Merge avahi-browse -rtp output for _raop._tcp and _airplay._tcp into one entry per speaker.
/// An Apple stereo pair advertises a shared tight-sync id (tsid); the unit that leads the pair
/// has igl=1, the follower igl=0 and a parent group (pgid).
pub fn parse_meta(raop: &str, airplay: &str) -> Vec<Meta> {
    let mut by: BTreeMap<String, Meta> = BTreeMap::new();
    let mut recs = avahi_recs(raop);
    // IPv4 first so it wins as the address.
    recs.sort_by_key(|r| r.proto != "IPv4");
    for r in recs {
        let m = by.entry(r.name.clone()).or_default();
        if !m.name.is_empty() {
            continue;
        }
        m.name = r.name.clone();
        m.host = r.host.clone();
        m.ip = r.ip.clone();
        m.model = r.txt.get("am").cloned().unwrap_or_default();
        m.encryption = r
            .txt
            .get("et")
            .map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect())
            .unwrap_or_default();
        m.transport = r.txt.get("tp").cloned().unwrap_or_default();
        m.status_flags = r
            .txt
            .get("sf")
            .and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            .unwrap_or(0);
        m.airplay2 = r.txt.contains_key("vv") || m.encryption.iter().any(|e| *e == 3 || *e == 5);
        m.role = "solo".into();
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut ar = avahi_recs(airplay);
    ar.sort_by_key(|r| r.proto != "IPv4");
    for r in ar {
        if !seen.insert(r.name.clone()) {
            continue;
        }
        let Some(m) = by.get_mut(&r.name) else {
            continue;
        };
        let t = &r.txt;
        if m.model.is_empty() {
            m.model = t.get("model").cloned().unwrap_or_default();
        }
        m.group_id = t.get("gid").cloned().unwrap_or_default();
        m.group_name = t.get("gpn").cloned().unwrap_or_default();
        m.pair_id = t.get("tsid").cloned().unwrap_or_default();
        m.role = role(t).into();
    }
    by.into_values().collect()
}

fn role(t: &BTreeMap<String, String>) -> &'static str {
    let tsid = t.get("tsid").is_some_and(|s| !s.is_empty());
    if !tsid {
        return "solo";
    }
    let leader = t.get("igl").map(|s| s == "1").unwrap_or(false) && !t.contains_key("pgid");
    if leader {
        "pair-leader"
    } else {
        "pair-follower"
    }
}

/// Find the metadata of a sink's speaker (by mDNS host, then by address).
pub fn meta_for<'a>(all: &'a [Meta], t: &Target) -> Option<&'a Meta> {
    all.iter()
        .find(|m| m.host.eq_ignore_ascii_case(&t.host))
        .or_else(|| all.iter().find(|m| m.ip == t.ip))
}

/// The sink of the leader of a stereo pair a follower belongs to, if present.
pub fn pair_leader_of<'a>(all: &'a [Meta], m: &Meta) -> Option<&'a Meta> {
    if m.role != "pair-follower" || m.pair_id.is_empty() {
        return None;
    }
    all.iter()
        .find(|x| x.pair_id == m.pair_id && x.role == "pair-leader")
}

// ---- sockets -------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct NetSock {
    pub udp: bool,
    pub remote: IpAddr,
    pub rport: u16,
    /// Kernel socket state (1 = established; for UDP, connected).
    pub state: u8,
}

fn hex_ip(h: &str) -> Option<IpAddr> {
    if h.len() == 8 {
        let w = u32::from_str_radix(h, 16).ok()?;
        return Some(IpAddr::from(w.to_ne_bytes()));
    }
    if h.len() == 32 {
        let mut b = [0u8; 16];
        for i in 0..4 {
            let w = u32::from_str_radix(&h[i * 8..i * 8 + 8], 16).ok()?;
            b[i * 4..i * 4 + 4].copy_from_slice(&w.to_ne_bytes());
        }
        let v6 = std::net::Ipv6Addr::from(b);
        return Some(match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        });
    }
    None
}

/// Parse /proc/net/{tcp,udp}{,6}.
pub fn parse_proc_net(text: &str, udp: bool) -> Vec<NetSock> {
    let mut v = vec![];
    for l in text.lines().skip(1) {
        let c: Vec<&str> = l.split_whitespace().collect();
        if c.len() < 4 {
            continue;
        }
        let Some((rip, rport)) = c[2].split_once(':') else {
            continue;
        };
        let (Some(remote), Ok(rport), Ok(state)) = (
            hex_ip(rip),
            u16::from_str_radix(rport, 16),
            u8::from_str_radix(c[3], 16),
        ) else {
            continue;
        };
        v.push(NetSock {
            udp,
            remote,
            rport,
            state,
        });
    }
    v
}

fn read_socks() -> Vec<NetSock> {
    let mut v = vec![];
    for (f, udp) in [
        ("tcp", false),
        ("tcp6", false),
        ("udp", true),
        ("udp6", true),
    ] {
        if let Ok(t) = std::fs::read_to_string(format!("/proc/net/{f}")) {
            v.extend(parse_proc_net(&t, udp));
        }
    }
    v
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct PeerLink {
    /// An established RTSP (TCP) connection to the speaker's AirPlay port.
    pub rtsp: bool,
    /// Connected UDP sockets to the speaker (control and audio while a session runs).
    pub udp: u32,
}

pub fn peer_link(socks: &[NetSock], ip: &str, port: u16) -> PeerLink {
    let Ok(ip) = ip.parse::<IpAddr>() else {
        return PeerLink::default();
    };
    let mut p = PeerLink::default();
    for s in socks {
        if s.remote != ip {
            continue;
        }
        if !s.udp && s.state == 1 && s.rport == port {
            p.rtsp = true;
        }
        if s.udp && s.rport != 0 {
            p.udp += 1;
        }
    }
    p
}

// ---- classification ------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Connecting,
    Streaming,
    Stalled,
    Error,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Connecting => "connecting",
            State::Streaming => "streaming",
            State::Stalled => "stalled",
            State::Error => "error",
        }
    }
}

/// Session state from the sink's PipeWire node state, whether anything feeds it, the sockets
/// to the speaker, and how long it has been fed without a stream.
pub fn classify(
    node_state: &str,
    fed: bool,
    link: &PeerLink,
    starved: Option<Duration>,
    ip: &str,
) -> (State, String) {
    if node_state == "error" {
        return (
            State::Error,
            "PipeWire reports an error on this speaker's sink".into(),
        );
    }
    if node_state != "running" {
        return (State::Idle, String::new());
    }
    if !fed {
        return (State::Idle, "nothing is playing to this speaker".into());
    }
    if link.rtsp && link.udp > 0 {
        return (State::Streaming, String::new());
    }
    if starved.is_none_or(|d| d < STALL_AFTER) {
        return (State::Connecting, "opening the AirPlay session".into());
    }
    if link.rtsp {
        (State::Stalled, format!("AirPlay session stalled: {ip} accepted the connection but the AirPlay handshake never finished"))
    } else {
        (State::Stalled, format!("AirPlay session stalled: no active stream to {ip} (the speaker closed the session, or another device took it over)"))
    }
}

// ---- supervision ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct Track {
    starved_since: Option<Instant>,
    state: Option<State>,
    reason: String,
    auto: Vec<Instant>,
    manual: Option<Instant>,
    stalls: u32,
    last_stall: Option<Instant>,
    gave_up: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    AutoReconnect,
    GiveUp,
}

#[derive(Default)]
pub struct Supervisor {
    tracks: BTreeMap<String, Track>,
}

impl Supervisor {
    /// One look at one sink. Returns its state, the reason, and what to do.
    pub fn observe(
        &mut self,
        name: &str,
        node_state: &str,
        fed: bool,
        link: &PeerLink,
        ip: &str,
        now: Instant,
    ) -> (State, String, Action) {
        let t = self.tracks.entry(name.to_string()).or_default();
        let streaming = link.rtsp && link.udp > 0;
        if node_state == "running" && fed && !streaming {
            t.starved_since.get_or_insert(now);
        } else {
            t.starved_since = None;
        }
        let (st, reason) = classify(
            node_state,
            fed,
            link,
            t.starved_since.map(|s| now.saturating_duration_since(s)),
            ip,
        );
        if st == State::Stalled && t.state != Some(State::Stalled) {
            t.stalls += 1;
            t.last_stall = Some(now);
        }
        if st == State::Streaming {
            t.gave_up = false;
        }
        t.state = Some(st);
        t.reason = reason.clone();
        let mut act = Action::None;
        if st == State::Stalled {
            t.auto
                .retain(|a| now.saturating_duration_since(*a) < AUTO_WINDOW);
            if t.auto.len() >= AUTO_MAX {
                if !t.gave_up {
                    t.gave_up = true;
                    act = Action::GiveUp;
                }
            } else if t
                .auto
                .last()
                .is_none_or(|l| now.saturating_duration_since(*l) >= AUTO_COOLDOWN)
            {
                t.auto.push(now);
                // A fresh grace period for the new session.
                t.starved_since = None;
                act = Action::AutoReconnect;
            }
        }
        (st, reason, act)
    }

    /// A user-requested reconnect: allowed every MANUAL_MIN_GAP, and it re-arms automatic
    /// recovery for this speaker.
    pub fn manual(&mut self, name: &str, now: Instant) -> Result<(), String> {
        let t = self.tracks.entry(name.to_string()).or_default();
        if t.manual
            .is_some_and(|m| now.saturating_duration_since(m) < MANUAL_MIN_GAP)
        {
            return Err("a reconnect of this speaker just ran; try again in a few seconds".into());
        }
        t.manual = Some(now);
        t.gave_up = false;
        t.auto.clear();
        t.starved_since = None;
        Ok(())
    }

    /// Forget speakers that are gone from PipeWire.
    pub fn retain(&mut self, names: &[String]) {
        self.tracks.retain(|k, _| names.contains(k));
    }

    pub fn view(&self, name: &str, now: Instant) -> Value {
        let Some(t) = self.tracks.get(name) else {
            return json!({});
        };
        json!({
            "stalls": t.stalls,
            "last_stall_s_ago": t.last_stall.map(|x| now.saturating_duration_since(x).as_secs()),
            "auto_reconnects_recent": t.auto.iter().filter(|a| now.saturating_duration_since(**a) < AUTO_WINDOW).count(),
            "auto_paused": t.gave_up,
        })
    }
}

// ---- runtime -------------------------------------------------------------------------------

pub struct Sessions {
    app: Arc<App>,
    sup: Mutex<Supervisor>,
    view: Mutex<Vec<Value>>,
    meta: Mutex<Vec<Meta>>,
    /// One reconnect at a time.
    bounce_gate: Mutex<()>,
}

static S: OnceLock<Arc<Sessions>> = OnceLock::new();

pub fn get() -> Option<Arc<Sessions>> {
    S.get().cloned()
}

fn short(name: &str) -> String {
    parse_sink_name(name)
        .map(|t| t.host)
        .unwrap_or_else(|| name.to_string())
}

/// Suspend and resume one sink so raop-sink opens a fresh session. Never changes a volume.
fn bounce(name: &str) -> Result<(), String> {
    let a = crate::music_out::run_timeout("pactl", &["suspend-sink", name, "1"], 3)?;
    std::thread::sleep(Duration::from_millis(800));
    let b = crate::music_out::run_timeout("pactl", &["suspend-sink", name, "0"], 3)?;
    if a.status.success() && b.status.success() {
        Ok(())
    } else {
        Err(format!(
            "pactl suspend-sink failed: {}",
            String::from_utf8_lossy(&b.stderr).trim()
        ))
    }
}

fn wait_stream(t: &Target, within: Duration) -> bool {
    let end = Instant::now() + within;
    loop {
        let l = peer_link(&read_socks(), &t.ip, t.port);
        if l.rtsp && l.udp > 0 {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

impl Sessions {
    pub fn meta(&self) -> Vec<Meta> {
        self.meta.lock().unwrap().clone()
    }

    /// Session view of one sink (for the output picker).
    pub fn session_for(&self, name: &str) -> Option<Value> {
        self.view
            .lock()
            .unwrap()
            .iter()
            .find(|v| v["sink"] == name)
            .cloned()
    }

    pub fn sessions(&self) -> Vec<Value> {
        self.view.lock().unwrap().clone()
    }

    fn tick(&self) {
        let Some(o) = crate::music_out::get() else {
            return;
        };
        let g = o.graph();
        let raop: Vec<&crate::music_out::Sink> = g
            .sinks
            .iter()
            .filter(|s| s.name.starts_with("raop_sink."))
            .collect();
        let names: Vec<String> = raop.iter().map(|s| s.name.clone()).collect();
        let socks = if raop.iter().any(|s| s.state == "running") {
            read_socks()
        } else {
            vec![]
        };
        let meta = self.meta();
        let now = Instant::now();
        let mut rows = vec![];
        let mut acts = vec![];
        {
            let mut sup = self.sup.lock().unwrap();
            sup.retain(&names);
            for sk in &raop {
                let Some(t) = parse_sink_name(&sk.name) else {
                    continue;
                };
                let fed = g
                    .links
                    .iter()
                    .any(|l| sk.ports.iter().any(|p| p.0 == l.in_port));
                let link = peer_link(&socks, &t.ip, t.port);
                let (st, reason, act) = sup.observe(&sk.name, &sk.state, fed, &link, &t.ip, now);
                let m = meta_for(&meta, &t);
                let leader = m
                    .and_then(|m| pair_leader_of(&meta, m))
                    .map(|x| x.name.clone());
                rows.push(json!({
                    "sink": sk.name, "node_id": sk.id, "label": sk.label, "host": t.host, "ip": t.ip, "port": t.port,
                    "node_state": sk.state, "fed": fed, "rtsp": link.rtsp, "udp_sockets": link.udp,
                    "state": st.as_str(), "reason": reason,
                    "model": m.map(|m| m.model.clone()), "airplay2": m.map(|m| m.airplay2),
                    "encryption": m.map(|m| m.encryption.clone()),
                    "role": m.map(|m| m.role.clone()).unwrap_or_else(|| "solo".into()),
                    "pair_name": m.filter(|m| !m.pair_id.is_empty()).map(|m| m.group_name.clone()),
                    "pair_leader": leader,
                    "recovery": sup.view(&sk.name, now),
                }));
                if act != Action::None {
                    acts.push((sk.name.clone(), t, reason, act));
                }
            }
        }
        *self.view.lock().unwrap() = rows;
        for (name, t, reason, act) in acts {
            match act {
                Action::AutoReconnect => {
                    self.app.event("warn", format!("AirPlay {}: {reason}; reconnecting (volume unchanged)", short(&name)));
                    let _g = self.bounce_gate.lock().unwrap();
                    match bounce(&name) {
                        Ok(()) if wait_stream(&t, Duration::from_secs(5)) => self.app.event("info", format!("AirPlay {}: session restored", short(&name))),
                        Ok(()) => self.app.event("warn", format!("AirPlay {}: reconnect sent, no stream yet", short(&name))),
                        Err(e) => self.app.event("error", format!("AirPlay {}: reconnect failed: {e}", short(&name))),
                    }
                }
                Action::GiveUp => self.app.event("error", format!("AirPlay {}: the session keeps dropping ({AUTO_MAX} automatic reconnects in {} min); automatic reconnect paused. Another device may be using the speaker; use Reconnect in Music, Speakers", short(&name), AUTO_WINDOW.as_secs() / 60)),
                Action::None => {}
            }
        }
    }

    /// User-requested reconnect of one AirPlay speaker. Volumes are not touched.
    pub fn reconnect(&self, name: &str) -> Result<Value, String> {
        let Some(t) = parse_sink_name(name) else {
            return Err("not an AirPlay speaker".into());
        };
        let present =
            crate::music_out::get().is_some_and(|o| o.graph().sinks.iter().any(|s| s.name == name));
        if !present {
            return Err("that speaker is not in PipeWire right now".into());
        }
        self.sup.lock().unwrap().manual(name, Instant::now())?;
        let _g = self.bounce_gate.lock().unwrap();
        bounce(name)?;
        let ok = wait_stream(&t, Duration::from_secs(5));
        self.app.event(
            "info",
            format!(
                "AirPlay {}: reconnect requested{}",
                short(name),
                if ok { "; streaming" } else { "" }
            ),
        );
        Ok(
            json!({ "sink": name, "streaming": ok, "note": if ok { "" } else { "no stream yet: the speaker opens one only while something plays to it" } }),
        )
    }

    fn refresh_meta(&self) {
        let r = crate::music_out::run_timeout("avahi-browse", &["-rtp", "_raop._tcp"], 8);
        let a = crate::music_out::run_timeout("avahi-browse", &["-rtp", "_airplay._tcp"], 8);
        if let (Ok(r), Ok(a)) = (r, a) {
            let m = parse_meta(
                &String::from_utf8_lossy(&r.stdout),
                &String::from_utf8_lossy(&a.stdout),
            );
            if !m.is_empty() {
                *self.meta.lock().unwrap() = m;
            }
        }
    }
}

/// Start the session watch (every 2 s) and the mDNS metadata refresh (every 60 s).
pub fn init(app: Arc<App>) {
    let s = Arc::new(Sessions {
        app,
        sup: Mutex::new(Supervisor::default()),
        view: Mutex::new(vec![]),
        meta: Mutex::new(vec![]),
        bounce_gate: Mutex::new(()),
    });
    let _ = S.set(s.clone());
    let m = s.clone();
    let _ = std::thread::Builder::new()
        .name("raop-meta".into())
        .spawn(move || loop {
            m.refresh_meta();
            std::thread::sleep(META_EVERY);
        });
    let _ = std::thread::Builder::new()
        .name("raop-watch".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            loop {
                s.tick();
                std::thread::sleep(TICK);
            }
        });
}

// ---- PipeWire node view ---------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct NodeStat {
    pub id: u32,
    /// R running, I idle, S suspended, C creating, E error (pw-top's letters)
    pub state: String,
    pub quantum: u32,
    pub rate: u32,
    pub errors: u64,
    pub format: String,
    pub follower: bool,
    pub name: String,
}

/// Parse pw-top -b output; the last frame wins for each node id.
pub fn parse_pw_top(text: &str) -> Vec<NodeStat> {
    let mut by: BTreeMap<u32, NodeStat> = BTreeMap::new();
    for l in text.lines() {
        let c: Vec<&str> = l.split_whitespace().collect();
        if c.len() < 10 || c[0] == "S" && c[1] == "ID" {
            continue;
        }
        let Ok(id) = c[1].parse::<u32>() else {
            continue;
        };
        if c[0].len() != 1 {
            continue;
        }
        let mut rest = &c[9..];
        let mut format = String::new();
        if rest.len() >= 3
            && rest[0].len() >= 3
            && rest[0]
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            && rest[1].parse::<u32>().is_ok()
            && rest[2].parse::<u32>().is_ok()
        {
            format = rest[..3].join(" ");
            rest = &rest[3..];
        }
        let follower = rest.first() == Some(&"+");
        if follower {
            rest = &rest[1..];
        }
        by.insert(
            id,
            NodeStat {
                id,
                state: c[0].to_string(),
                quantum: c[2].parse().unwrap_or(0),
                rate: c[3].parse().unwrap_or(0),
                errors: c[8].parse().unwrap_or(0),
                format,
                follower,
                name: rest.join(" "),
            },
        );
    }
    by.into_values().collect()
}

/// Parse systemctl is-active output for the units asked, in order.
pub fn parse_is_active(units: &[&str], out: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = out.lines().collect();
    units
        .iter()
        .enumerate()
        .map(|(i, u)| {
            (
                u.to_string(),
                lines
                    .get(i)
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| "unknown".into()),
            )
        })
        .collect()
}

pub const AUDIO_UNITS: &[&str] = &[
    "pipewire.service",
    "wireplumber.service",
    "pipewire-pulse.service",
    "filter-chain.service",
    "tbase-mpd.service",
    "tbase-airplay-sender.service",
    "tbase-airplay-lladdr.service",
    "shairport-sync.service",
];

/// Everything the console's PipeWire and AirPlay panel shows. Blocking (runs pw-top for about
/// a second and systemctl); call off the async workers. Holds no lock across the commands.
pub fn snapshot() -> Value {
    let nodes = crate::music_out::run_timeout("pw-top", &["-b", "-n", "2"], 4)
        .map(|o| parse_pw_top(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    let mut args = vec!["--user", "is-active"];
    args.extend(AUDIO_UNITS.iter());
    let svc = crate::music_out::run_timeout("systemctl", &args, 4)
        .map(|o| parse_is_active(AUDIO_UNITS, &String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    let mut sessions = get().map(|s| s.sessions()).unwrap_or_default();
    for s in sessions.iter_mut() {
        let id = s["node_id"].as_u64().unwrap_or(0) as u32;
        if let Some(n) = nodes.iter().find(|n| n.id == id) {
            s["errors"] = json!(n.errors);
        }
    }
    json!({
        "nodes": nodes,
        "sessions": sessions,
        "services": svc.iter().map(|(u, st)| json!({ "unit": u, "state": st })).collect::<Vec<_>>(),
        "speakers": get().map(|s| s.meta()).unwrap_or_default(),
        "stall_after_s": STALL_AFTER.as_secs(),
        "auto_cooldown_s": AUTO_COOLDOWN.as_secs(),
        "auto_max": AUTO_MAX,
        "auto_window_s": AUTO_WINDOW.as_secs(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAOP: &str = r#"=;eth0;IPv4;020000000002\064Office\032\0402\041;AirTunes Remote Audio;local;Office-2.local;192.168.1.22;7000;"vv=1" "tp=UDP" "am=AudioAccessory1,1" "sf=0xb8c04" "et=0,3,5" "cn=0,1,2,3"
=;eth0;IPv4;020000000001\064Office;AirTunes Remote Audio;local;Office.local;192.168.1.21;7000;"vv=1" "tp=UDP" "am=AudioAccessory1,1" "sf=0x29a404" "et=0,3,5"
=;eth0;IPv4;020000000003\064Hall;AirTunes Remote Audio;local;Hall.local;169.254.10.3;7000;"tp=UDP" "sf=0x4" "am=AirPort10,115" "et=0,4"
=;lo;IPv4;020000000004\064tbase;AirTunes Remote Audio;local;tbase.local;127.0.0.1;7000;"am=ShairportSync" "et=0,1""#;
    const AIRPLAY: &str = r#"=;eth0;IPv4;Office;AirPlay Remote Video;local;Office.local;192.168.1.21;7000;"model=AudioAccessory1,1" "tsid=11112222" "gpn=Office" "gcgl=1" "igl=1" "gid=11112222+0+0001"
=;eth0;IPv4;Office\032\0402\041;AirPlay Remote Video;local;Office-2.local;192.168.1.22;7000;"model=AudioAccessory1,1" "tsid=11112222" "pgcgl=1" "pgid=11112222+0+0001" "gpn=Office" "gcgl=1" "igl=0" "gid=11112222+0+0001"
=;eth0;IPv4;Patio;AirPlay Remote Video;local;Patio.local;192.168.1.23;7000;"model=AudioAccessory5,1" "gcgl=1" "igl=1" "gid=0002+0003""#;

    #[test]
    fn sink_names() {
        let t = parse_sink_name("raop_sink.Office.local.192.168.1.21.7000").unwrap();
        assert_eq!(
            (t.host.as_str(), t.ip.as_str(), t.port),
            ("Office", "192.168.1.21", 7000)
        );
        let t =
            parse_sink_name("raop_sink.Kitchen.local.fd00:1111:2222:3333:4444:5555:6666:7777.7000")
                .unwrap();
        assert_eq!(t.ip, "fd00:1111:2222:3333:4444:5555:6666:7777");
        assert_eq!(
            parse_sink_name("raop_sink.Office-2.local.192.168.1.22.7000")
                .unwrap()
                .host,
            "Office-2"
        );
        assert!(parse_sink_name("alsa_output.x").is_none());
        assert!(parse_sink_name("raop_sink.X.local.notanip.7000").is_none());
    }

    #[test]
    fn stereo_pair_roles() {
        let m = parse_meta(RAOP, AIRPLAY);
        let get = |n: &str| m.iter().find(|x| x.name == n).unwrap().clone();
        let lead = get("Office");
        let fol = get("Office (2)");
        assert_eq!(lead.role, "pair-leader");
        assert_eq!(fol.role, "pair-follower");
        assert_eq!(lead.pair_id, fol.pair_id);
        assert_eq!(fol.host, "Office-2");
        assert!(lead.airplay2);
        assert_eq!(lead.encryption, vec![0, 3, 5]);
        assert_eq!(lead.status_flags, 0x29a404);
        assert_eq!(pair_leader_of(&m, &fol).unwrap().name, "Office");
        assert!(pair_leader_of(&m, &lead).is_none());
        let bath = get("Hall");
        assert_eq!(bath.role, "solo");
        assert!(!bath.airplay2);
        // Loopback records (the unit's own receiver) are ignored.
        assert!(m.iter().all(|x| x.name != "tbase"));
        let t = parse_sink_name("raop_sink.Office-2.local.192.168.1.22.7000").unwrap();
        assert_eq!(meta_for(&m, &t).unwrap().name, "Office (2)");
    }

    #[test]
    fn single_speaker_group_is_solo() {
        let ar = r#"=;eth0;IPv4;Patio;AirPlay Remote Video;local;Patio.local;192.168.1.23;7000;"model=AudioAccessory5,1" "gcgl=1" "igl=1" "gid=0002+0003""#;
        let rr = r#"=;eth0;IPv4;020000000005\064Patio;AirTunes Remote Audio;local;Patio.local;192.168.1.23;7000;"am=AudioAccessory5,1" "et=0,3,5""#;
        assert_eq!(parse_meta(rr, ar)[0].role, "solo");
    }

    const TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0A01A8C0:CFF8 1501A8C0:1B58 01 00000000:00000000 00:00000000 00000000  1000        0 1 1 0 20 4 30 10 -1
   1: 00000000:1B58 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 2 1 0 100 0 0 10 0
   2: 0A01A8C0:D000 1601A8C0:1B58 06 00000000:00000000 00:00000000 00000000  1000        0 3 1 0 100 0 0 10 0";
    const UDP: &str = "   sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops
  10: 0A01A8C0:1771 1501A8C0:C316 01 00000000:00000000 00:00000000 00000000  1000        0 4 2 0 0
  11: 0A01A8C0:87F7 1501A8C0:DE2D 01 00000000:00000000 00:00000000 00000000  1000        0 5 2 0 0
  12: 00000000:1772 00000000:0000 07 00000000:00000000 00:00000000 00000000  1000        0 6 2 0 0";

    #[test]
    fn proc_net_sockets() {
        let mut s = parse_proc_net(TCP, false);
        s.extend(parse_proc_net(UDP, true));
        assert_eq!(s[0].remote, "192.168.1.21".parse::<IpAddr>().unwrap());
        assert_eq!(s[0].rport, 7000);
        let l = peer_link(&s, "192.168.1.21", 7000);
        assert_eq!(l, PeerLink { rtsp: true, udp: 2 });
        // TIME_WAIT (06) to .22 is not a session.
        assert_eq!(peer_link(&s, "192.168.1.22", 7000), PeerLink::default());
        assert_eq!(peer_link(&s, "garbage", 7000), PeerLink::default());
    }

    #[test]
    fn proc_net_v6_mapped() {
        let t = "  sl local rem st\n   0: 0000000000000000FFFF00000A01A8C0:CFF8 0000000000000000FFFF00001501A8C0:1B58 01 0";
        let s = parse_proc_net(t, false);
        assert_eq!(s[0].remote, "192.168.1.21".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn classification() {
        let up = PeerLink { rtsp: true, udp: 2 };
        let none = PeerLink::default();
        let ip = "192.168.1.21";
        assert_eq!(classify("running", true, &up, None, ip).0, State::Streaming);
        assert_eq!(classify("suspended", true, &none, None, ip).0, State::Idle);
        assert_eq!(classify("idle", true, &none, None, ip).0, State::Idle);
        assert_eq!(classify("running", false, &none, None, ip).0, State::Idle);
        assert_eq!(classify("error", true, &up, None, ip).0, State::Error);
        assert_eq!(
            classify("running", true, &none, Some(Duration::from_secs(2)), ip).0,
            State::Connecting
        );
        let (st, why) = classify("running", true, &none, Some(Duration::from_secs(7)), ip);
        assert_eq!(st, State::Stalled);
        assert!(why.contains("no active stream to 192.168.1.21"));
        let (st, why) = classify(
            "running",
            true,
            &PeerLink { rtsp: true, udp: 0 },
            Some(Duration::from_secs(7)),
            ip,
        );
        assert_eq!(st, State::Stalled);
        assert!(why.contains("handshake"));
    }

    #[test]
    fn supervisor_stall_and_bounded_recovery() {
        let mut s = Supervisor::default();
        let n = "raop_sink.Office.local.192.168.1.21.7000";
        let ip = "192.168.1.21";
        let none = PeerLink::default();
        let t0 = Instant::now();
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        // Fed with no stream: connecting, then stalled after STALL_AFTER -> one reconnect.
        assert_eq!(
            s.observe(n, "running", true, &none, ip, at(0)).0,
            State::Connecting
        );
        assert_eq!(
            s.observe(n, "running", true, &none, ip, at(4)).2,
            Action::None
        );
        let (st, _, act) = s.observe(n, "running", true, &none, ip, at(7));
        assert_eq!((st, act), (State::Stalled, Action::AutoReconnect));
        // Still no stream: grace again, then stalled but within the cooldown -> nothing.
        assert_eq!(
            s.observe(n, "running", true, &none, ip, at(9)).0,
            State::Connecting
        );
        let (st, _, act) = s.observe(n, "running", true, &none, ip, at(20));
        assert_eq!((st, act), (State::Stalled, Action::None));
        // After the cooldown: second and third attempts, then it gives up once.
        assert_eq!(
            s.observe(n, "running", true, &none, ip, at(70)).2,
            Action::AutoReconnect
        );
        s.observe(n, "running", true, &none, ip, at(72));
        assert_eq!(
            s.observe(n, "running", true, &none, ip, at(140)).2,
            Action::AutoReconnect
        );
        s.observe(n, "running", true, &none, ip, at(142));
        assert_eq!(
            s.observe(n, "running", true, &none, ip, at(210)).2,
            Action::GiveUp
        );
        assert_eq!(
            s.observe(n, "running", true, &none, ip, at(280)).2,
            Action::None
        );
        // A manual reconnect re-arms it; manual reconnects are rate limited.
        assert!(s.manual(n, at(300)).is_ok());
        assert!(s.manual(n, at(302)).is_err());
        assert!(s.manual(n, at(306)).is_ok());
        s.observe(n, "running", true, &none, ip, at(306));
        assert_eq!(
            s.observe(n, "running", true, &none, ip, at(313)).2,
            Action::AutoReconnect
        );
        // Old attempts age out of the window.
        let mut s2 = Supervisor::default();
        for k in 0..3u64 {
            s2.observe(n, "running", true, &none, ip, at(k * 100));
            assert_eq!(
                s2.observe(n, "running", true, &none, ip, at(k * 100 + 7)).2,
                Action::AutoReconnect
            );
        }
        s2.observe(n, "running", true, &none, ip, at(700));
        assert_eq!(
            s2.observe(n, "running", true, &none, ip, at(708)).2,
            Action::AutoReconnect
        );
    }

    #[test]
    fn streaming_or_paused_never_reconnects() {
        let mut s = Supervisor::default();
        let n = "raop_sink.Office.local.192.168.1.21.7000";
        let t0 = Instant::now();
        let up = PeerLink { rtsp: true, udp: 2 };
        for k in 0..60u64 {
            assert_eq!(
                s.observe(
                    n,
                    "running",
                    true,
                    &up,
                    "192.168.1.21",
                    t0 + Duration::from_secs(k)
                )
                .2,
                Action::None
            );
            assert_eq!(
                s.observe(
                    n,
                    "suspended",
                    true,
                    &PeerLink::default(),
                    "192.168.1.21",
                    t0 + Duration::from_secs(k)
                )
                .2,
                Action::None
            );
        }
        let v = s.view(n, t0);
        assert_eq!(v["stalls"], 0);
        s.retain(&[]);
        assert_eq!(s.view(n, t0), json!({}));
    }

    #[test]
    fn pw_top_rows() {
        let t = "S   ID  QUANT   RATE    WAIT    BUSY   W/Q   B/Q  ERR FORMAT           NAME \n\
S  146      0      0    ---     ---   ---   ---     0                  raop_sink.Mini.local.192.168.1.27.7000\n\
R  172  10944  44100   8.0us  23.9us  0.01  0.02   29    S16LE 2 44100  + raop_sink.Office.local.192.168.1.21.7000\n\
R  131      0  48000  10.6us   3.8us  0.01  0.00    0    F32LE 2 48000  + mpd.Trillium Base player\n\
R  172  10944  44100   8.0us  23.9us  0.01  0.02   31    S16LE 2 44100  + raop_sink.Office.local.192.168.1.21.7000\n";
        let n = parse_pw_top(t);
        assert_eq!(n.len(), 3);
        let o = n.iter().find(|x| x.id == 172).unwrap();
        assert_eq!(
            (o.errors, o.rate, o.quantum, o.follower),
            (31, 44100, 10944, true)
        );
        assert_eq!(o.format, "S16LE 2 44100");
        assert_eq!(
            n.iter().find(|x| x.id == 131).unwrap().name,
            "mpd.Trillium Base player"
        );
        let m = n.iter().find(|x| x.id == 146).unwrap();
        assert_eq!(
            (m.state.as_str(), m.format.as_str(), m.follower),
            ("S", "", false)
        );
    }

    #[test]
    fn is_active_lines() {
        let v = parse_is_active(&["a.service", "b.service", "c.service"], "active\nfailed\n");
        assert_eq!(v[1], ("b.service".into(), "failed".into()));
        assert_eq!(v[2].1, "unknown");
    }
}
