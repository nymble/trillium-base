// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Where the player plays, and what happens when audio hardware comes and goes.
//!
//! The player's PipeWire stream is started with `node.autoconnect = false` (tbase-mpd.service),
//! so WirePlumber never links it and a newly plugged interface can never take it over. This
//! module links it by node *name* (never by ALSA card number) to the outputs chosen on the
//! Music page: the DAC by default, any other sink (a USB interface such as a Scarlett 2i2,
//! AirPlay speakers from the AirPlay sender), or several at once. A chosen output that is not
//! present is skipped; if none is present the DAC is used.
//!
//! The same loop watches for audio hardware being added or removed: it reports it as a
//! console event, never routes the synth or the input strip to it, and re-links the synth
//! to the DAC when the DAC's PipeWire node is re-created (e.g. after WirePlumber restarts).
//! It also flags a sound card the kernel has but PipeWire has not picked up.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::state::App;

/// node.name prefix of the player's stream(s) (MPD names them "mpd.<output name>").
pub const PLAYER_PREFIX: &str = "mpd.";

/// Streams the output picker routes: the music player's, and the Spoken app's player
/// (a PipeWire client, `tbase.spoken`), so both follow the outputs chosen on the Music page.
pub fn is_player_stream(name: &str) -> bool {
    name.starts_with(PLAYER_PREFIX) || name == tbase_spoken::engine::NODE_NAME
}
const LOOP: Duration = Duration::from_secs(2);
/// Longest wait between passes when the live graph monitor runs (checks that do not come
/// from the graph, such as kernel sound cards and the move watchdog, run at least this often).
const LOOP_IDLE: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Sink {
    pub id: u32,
    pub name: String,
    pub label: String,
    /// dac | usb | airplay | bluetooth | hdmi | other
    pub kind: String,
    pub channels: Vec<String>,
    #[serde(skip)]
    pub ports: Vec<(u32, String)>,
    pub state: String,
    pub card: Option<u32>,
    /// The sink's own PipeWire volume, cubic 0..1 (what a speaker's slider means).
    pub volume: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub id: u32,
    pub out_port: u32,
    pub in_port: u32,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub label: String,
    pub api: String,
    pub bus: String,
    pub card: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub sinks: Vec<Sink>,
    /// Player stream nodes: (node id, node name, output ports (id, channel))
    pub players: Vec<(u32, String, Vec<(u32, String)>)>,
    pub links: Vec<Link>,
    pub devices: Vec<Device>,
    /// Sources (inputs), for the hotplug report: (name, label)
    pub sources: Vec<(String, String)>,
    /// Input ports (id, channel) of the recorder's player capture, while a take records it.
    pub rec_ins: Vec<(u32, String)>,
    /// Output chain virtual sinks (`tbase-oc-<id>`), kept out of `sinks` so they never show in
    /// the speaker picker or count as a speaker (see eq.rs).
    pub chain_sinks: Vec<Sink>,
    /// Output chain playback streams (`tbase-oc-<id>.out`): node name, output ports (id, channel).
    pub chain_outs: Vec<(String, Vec<(u32, String)>)>,
}

/// node.name of the recorder's capture of the player (see `record.rs`).
pub const REC_NODE: &str = "tbase.rec.player";

fn s(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::String(x) => x.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Normalize a PipeWire channel or port name: "send_FL" / "playback_FL" / "FL" -> "FL".
pub fn chan_key(c: &str) -> String {
    let u = c
        .rsplit(|ch: char| !ch.is_ascii_alphanumeric())
        .find(|s| !s.is_empty())
        .unwrap_or(c);
    match u.to_ascii_uppercase().as_str() {
        "FL" | "LEFT" | "AUX0" => "FL".into(),
        "FR" | "RIGHT" | "AUX1" => "FR".into(),
        "FC" | "CENTER" => "FC".into(),
        "LFE" | "SUB" => "LFE".into(),
        "RL" | "RLS" => "RL".into(),
        "RR" | "RRS" => "RR".into(),
        "SL" => "SL".into(),
        "SR" => "SR".into(),
        other => other.to_string(),
    }
}

fn chan_rank(c: &str) -> usize {
    const ORDER: [&str; 8] = ["FL", "FR", "FC", "LFE", "RL", "RR", "SL", "SR"];
    let key = chan_key(c);
    if let Some(i) = ORDER.iter().position(|x| *x == key) {
        return i;
    }
    // AUX0, AUX1 ... / 1, 2 ...
    100 + key
        .trim_start_matches(|ch: char| !ch.is_ascii_digit())
        .parse::<usize>()
        .unwrap_or(50)
}

fn port_dir(info: &Value, props: &Value) -> String {
    let d = s(info, "direction");
    if !d.is_empty() {
        return d.to_ascii_lowercase();
    }
    s(props, "port.direction").to_ascii_lowercase()
}

pub fn kind_of(name: &str, api: &str, dac: &str) -> &'static str {
    if name == dac {
        "dac"
    } else if name.starts_with("raop_sink") || api == "raop" {
        "airplay"
    } else if api == "bluez5" || name.starts_with("bluez_") {
        "bluetooth"
    } else if name.contains("hdmi") {
        "hdmi"
    } else if name.contains("usb") {
        "usb"
    } else {
        "other"
    }
}

/// AirPlay (RAOP) receivers that are computers or phones, not speakers: a Mac advertises
/// "AirPlay Receiver" and PipeWire makes a sink for it, but it is not a place music should go
/// (it goes away when the Mac sleeps or the receiver setting changes). Matched on the
/// `am` model in the mDNS record (MacBookAir10,1, Mac16,10, Macmini9,1, iMac20,1, iPhone, iPad ...).
pub fn is_not_speaker(model: &str) -> bool {
    ["Mac", "iMac", "iPhone", "iPad", "Watch", "RealityDevice"]
        .iter()
        .any(|p| model.starts_with(p))
}

/// AirPlay service name -> model, from Avahi, refreshed in the background about every 30 s.
fn airplay_models() -> BTreeMap<String, String> {
    static CACHE: Mutex<Option<(std::time::Instant, BTreeMap<String, String>)>> = Mutex::new(None);
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let (stale, snap) = {
        let c = CACHE.lock().unwrap();
        match c.as_ref() {
            Some((t, m)) => (t.elapsed() > Duration::from_secs(30), m.clone()),
            None => (true, BTreeMap::new()),
        }
    };
    if stale && !BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(|| {
            let out = run_timeout("avahi-browse", &["-rtp", "_raop._tcp"], 8);
            if let Ok(o) = out {
                let m = parse_raop_models(&String::from_utf8_lossy(&o.stdout));
                if !m.is_empty() {
                    *CACHE.lock().unwrap() = Some((std::time::Instant::now(), m));
                }
            }
            BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }
    snap
}

/// `avahi-browse -rtp _raop._tcp` -> service name (after the MAC and "@") -> model (`am`).
pub fn parse_raop_models(text: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for l in text.lines() {
        let f: Vec<&str> = l.splitn(10, ';').collect();
        if f.len() < 10 || f[0] != "=" {
            continue;
        }
        let inst = avahi_unescape(f[3]);
        let name = inst
            .split_once('@')
            .map(|x| x.1)
            .unwrap_or(&inst)
            .to_string();
        let model = f[9]
            .split("\" \"")
            .map(|x| x.trim_matches('"'))
            .find_map(|kv| kv.strip_prefix("am="))
            .unwrap_or("");
        m.insert(name, model.to_string());
    }
    m
}

/// Avahi escapes bytes as `\DDD` (decimal) in `-p` output.
pub(crate) fn avahi_unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 4 <= b.len() && b[i + 1..i + 4].iter().all(|c| c.is_ascii_digit()) {
            let n: u32 = std::str::from_utf8(&b[i + 1..i + 4])
                .unwrap_or("0")
                .parse()
                .unwrap_or(0);
            out.push(n as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Drop AirPlay sinks that belong to computers or phones (see `is_not_speaker`).
pub fn drop_non_speakers(g: &mut Graph, models: &BTreeMap<String, String>) {
    g.sinks.retain(|s| {
        !(s.kind == "airplay" && models.get(&s.label).is_some_and(|m| is_not_speaker(m)))
    });
}

/// Parse `pw-dump` output.
pub fn parse(v: &Value, dac: &str) -> Graph {
    let mut g = Graph::default();
    let Some(arr) = v.as_array() else { return g };
    let mut ports: BTreeMap<u32, Vec<(u32, String, String)>> = BTreeMap::new(); // node -> (port, dir, channel)
    for o in arr {
        let ty = o["type"].as_str().unwrap_or("");
        let id = o["id"].as_u64().unwrap_or(0) as u32;
        let info = &o["info"];
        let p = &info["props"];
        match ty {
            "PipeWire:Interface:Port" => {
                let node = p["node.id"].as_u64().unwrap_or(0) as u32;
                if p["port.monitor"].as_bool() == Some(true) || s(p, "port.monitor") == "true" {
                    continue;
                }
                let ch = {
                    let c = s(p, "audio.channel");
                    if c.is_empty() {
                        s(p, "port.name")
                    } else {
                        c
                    }
                };
                ports
                    .entry(node)
                    .or_default()
                    .push((id, port_dir(info, p), chan_key(&ch)));
            }
            "PipeWire:Interface:Link" => g.links.push(Link {
                id,
                out_port: info["output-port-id"].as_u64().unwrap_or(0) as u32,
                in_port: info["input-port-id"].as_u64().unwrap_or(0) as u32,
            }),
            "PipeWire:Interface:Device" if s(p, "media.class") == "Audio/Device" => {
                g.devices.push(Device {
                    id,
                    name: s(p, "device.name"),
                    label: {
                        let d = s(p, "device.description");
                        if d.is_empty() {
                            s(p, "device.name")
                        } else {
                            d
                        }
                    },
                    api: s(p, "device.api"),
                    bus: s(p, "device.bus"),
                    card: s(p, "api.alsa.card").parse().ok(),
                })
            }
            _ => {}
        }
    }
    for o in arr {
        if o["type"].as_str() != Some("PipeWire:Interface:Node") {
            continue;
        }
        let id = o["id"].as_u64().unwrap_or(0) as u32;
        let p = &o["info"]["props"];
        let name = s(p, "node.name");
        let class = s(p, "media.class");
        let mut ps = ports.get(&id).cloned().unwrap_or_default();
        ps.sort_by_key(|x| chan_rank(&x.2));
        if class == "Audio/Sink" {
            let api = s(p, "device.api");
            let card_name = s(p, "alsa.card_name");
            let desc = s(p, "node.description");
            let label = if !card_name.is_empty() && api == "alsa" {
                card_name
            } else if desc.is_empty() {
                name.clone()
            } else {
                desc
            };
            let ins: Vec<(u32, String)> = ps
                .iter()
                .filter(|x| x.1 == "input")
                .map(|x| (x.0, x.2.clone()))
                .collect();
            let volume = o["info"]["params"]["Props"]
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .find(|x| x.get("channelVolumes").is_some())
                        .cloned()
                })
                .map(|pr| {
                    let cv: Vec<f32> = pr["channelVolumes"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_f64())
                                .map(|x| x as f32)
                                .collect()
                        })
                        .unwrap_or_default();
                    let lin = if cv.is_empty() {
                        pr["volume"].as_f64().unwrap_or(1.0) as f32
                    } else {
                        cv.iter().cloned().fold(0.0, f32::max)
                    };
                    lin.max(0.0).cbrt()
                });
            g.sinks.push(Sink {
                id,
                volume,
                kind: kind_of(&name, &api, dac).into(),
                channels: ins.iter().map(|x| x.1.clone()).collect(),
                ports: ins,
                state: o["info"]["state"].as_str().unwrap_or("").to_string(),
                // UCM sinks carry the card number on their device, not on the node.
                card: s(p, "api.alsa.card")
                    .parse()
                    .ok()
                    .or_else(|| s(p, "alsa.card").parse().ok())
                    .or_else(|| {
                        s(p, "device.id")
                            .parse::<u32>()
                            .ok()
                            .and_then(|d| g.devices.iter().find(|x| x.id == d).and_then(|x| x.card))
                    }),
                label,
                name,
            });
        } else if class == "Audio/Source" && !name.ends_with(".monitor") {
            let desc = s(p, "node.description");
            g.sources
                .push((name.clone(), if desc.is_empty() { name } else { desc }));
        } else if class == "Stream/Output/Audio" && is_player_stream(&name) {
            let outs: Vec<(u32, String)> = ps
                .iter()
                .filter(|x| x.1 == "output")
                .map(|x| (x.0, x.2.clone()))
                .collect();
            g.players.push((id, name, outs));
        } else if class == "Stream/Output/Audio"
            && name.starts_with(crate::eq::NODE_PREFIX)
            && name.ends_with(".out")
        {
            let outs: Vec<(u32, String)> = ps
                .iter()
                .filter(|x| x.1 == "output")
                .map(|x| (x.0, x.2.clone()))
                .collect();
            g.chain_outs.push((name, outs));
        } else if class == "Stream/Input/Audio" && name == REC_NODE {
            g.rec_ins = ps
                .iter()
                .filter(|x| x.1 == "input")
                .map(|x| (x.0, x.2.clone()))
                .collect();
        }
    }
    let (chain_sinks, sinks): (Vec<Sink>, Vec<Sink>) = std::mem::take(&mut g.sinks)
        .into_iter()
        .partition(|s| s.name.starts_with(crate::eq::NODE_PREFIX));
    g.sinks = sinks;
    g.chain_sinks = chain_sinks;
    drop_non_speakers(&mut g, &airplay_models());
    g.sinks.sort_by_key(|a| (a.kind != "dac", a.label.clone()));
    g
}

/// The outputs actually used: the chosen ones that are present, else the DAC.
pub fn effective(g: &Graph, want: &[String], dac: &str) -> Vec<String> {
    let v: Vec<String> = want
        .iter()
        .filter(|w| g.sinks.iter().any(|s| &s.name == *w && s.state != "error"))
        .cloned()
        .collect();
    if !v.is_empty() {
        return v;
    }
    if g.sinks.iter().any(|s| s.name == dac) {
        vec![dac.to_string()]
    } else {
        vec![]
    }
}

/// Links to add (out port, in port) and link ids to remove so that every player stream
/// feeds exactly the `targets` sinks: first output channel to the sink's first input,
/// second to its second; a one-input sink gets both.
/// The sources of the console. Each player stream plays on its own speakers: the default list,
/// or its own list when one is chosen for it. Players on the same speakers hand off, one at a
/// time (playback.rs); players on different speakers play side by side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// The music player (MPD): Music, Radio and Listen takes.
    Music,
    /// The Spoken player (tbase.spoken).
    Spoken,
    /// The synth and sound engines (always on the DAC; never routed here).
    #[allow(dead_code)]
    Synth,
}

impl Source {
    pub fn id(self) -> &'static str {
        match self {
            Source::Music => "music",
            Source::Spoken => "spoken",
            Source::Synth => "synth",
        }
    }

    pub fn parse(s: &str) -> Option<Source> {
        match s {
            "music" | "radio" => Some(Source::Music),
            "spoken" => Some(Source::Spoken),
            _ => None,
        }
    }

    /// The source a player stream (by node name) belongs to.
    pub fn of_stream(name: &str) -> Option<Source> {
        if name.starts_with(PLAYER_PREFIX) {
            Some(Source::Music)
        } else if name == tbase_spoken::engine::NODE_NAME {
            Some(Source::Spoken)
        } else {
            None
        }
    }
}

/// The speakers one source plays on: its own list when it has one, else the default list.
pub fn targets_for_source(
    source: Source,
    common: &[String],
    per: &BTreeMap<String, Vec<String>>,
) -> Vec<String> {
    match per.get(source.id()) {
        Some(v) if !v.is_empty() => v.clone(),
        _ => common.to_vec(),
    }
}

/// The input port of `sk` for each output port `outs` (channel match, else by position; a
/// one-input sink gets every channel).
fn pair_ports(outs: &[(u32, String)], sk: &Sink) -> Vec<(u32, u32)> {
    let mut v = vec![];
    if sk.ports.is_empty() {
        return v;
    }
    for (i, (op, och)) in outs.iter().enumerate() {
        let ip = sk
            .ports
            .iter()
            .find(|p| chan_key(&p.1) == chan_key(och))
            .map(|p| p.0)
            .or_else(|| {
                if sk.ports.len() == 1 {
                    Some(sk.ports[0].0)
                } else {
                    sk.ports.get(i).map(|x| x.0)
                }
            })
            .unwrap_or(sk.ports[sk.ports.len() - 1].0);
        v.push((*op, ip));
    }
    v
}

/// Targets with each speaker that has a running Output chain replaced by the chain's sink.
/// A chain is used only when both its sink and its output stream are in the graph; otherwise
/// the speaker is linked directly, as it is with no chain.
pub fn through_chains(g: &Graph, targets: &[String], routes: &[crate::eq::Route]) -> Vec<String> {
    targets
        .iter()
        .map(|t| {
            let key = level_key(t);
            match routes.iter().find(|r| r.key == key) {
                Some(r)
                    if g.chain_sinks.iter().any(|s| s.name == r.node)
                        && g.chain_outs
                            .iter()
                            .any(|o| o.0 == format!("{}.out", r.node)) =>
                {
                    r.node.clone()
                }
                _ => t.clone(),
            }
        })
        .collect()
}

/// Links to add and link ids to remove so that every player stream feeds exactly the
/// targets sinks (the same for every player).
#[cfg(test)]
pub fn plan(g: &Graph, targets: &[String]) -> (Vec<(u32, u32)>, Vec<u32>) {
    plan_per(g, &|_| targets.to_vec())
}

/// Per player: each player stream feeds exactly its own targets (never another player's).
pub fn plan_per(g: &Graph, targets: &dyn Fn(Source) -> Vec<String>) -> (Vec<(u32, u32)>, Vec<u32>) {
    let mut want: BTreeSet<(u32, u32)> = BTreeSet::new();
    for (_, name, outs) in &g.players {
        let Some(src) = Source::of_stream(name) else {
            continue;
        };
        for t in &targets(src) {
            let Some(sk) = g
                .sinks
                .iter()
                .chain(g.chain_sinks.iter())
                .find(|s| &s.name == t)
            else {
                continue;
            };
            want.extend(pair_ports(outs, sk));
        }
    }
    let player_ports: BTreeSet<u32> = g
        .players
        .iter()
        .flat_map(|p| p.2.iter().map(|x| x.0))
        .collect();
    // Only links into sinks are ours to manage (the console's meters also tap the player).
    let sink_ports: BTreeSet<u32> = g
        .sinks
        .iter()
        .chain(g.chain_sinks.iter())
        .flat_map(|s| s.ports.iter().map(|p| p.0))
        .collect();
    let mine = |l: &&Link| player_ports.contains(&l.out_port) && sink_ports.contains(&l.in_port);
    let have: BTreeSet<(u32, u32)> = g
        .links
        .iter()
        .filter(mine)
        .map(|l| (l.out_port, l.in_port))
        .collect();
    let add = want.difference(&have).cloned().collect();
    let rm = g
        .links
        .iter()
        .filter(mine)
        .filter(|l| !want.contains(&(l.out_port, l.in_port)))
        .map(|l| l.id)
        .collect();
    (add, rm)
}

/// Links from each running Output chain's output stream to its speaker (and nowhere else).
pub fn plan_chains(g: &Graph, routes: &[crate::eq::Route]) -> (Vec<(u32, u32)>, Vec<u32>) {
    let mut want: BTreeSet<(u32, u32)> = BTreeSet::new();
    for r in routes {
        let Some((_, outs)) = g
            .chain_outs
            .iter()
            .find(|o| o.0 == format!("{}.out", r.node))
        else {
            continue;
        };
        let Some(sk) = g.sinks.iter().find(|s| level_key(&s.name) == r.key) else {
            continue;
        };
        want.extend(pair_ports(outs, sk));
    }
    let out_ports: BTreeSet<u32> = g
        .chain_outs
        .iter()
        .flat_map(|o| o.1.iter().map(|x| x.0))
        .collect();
    let sink_ports: BTreeSet<u32> = g
        .sinks
        .iter()
        .flat_map(|s| s.ports.iter().map(|p| p.0))
        .collect();
    let mine = |l: &&Link| out_ports.contains(&l.out_port) && sink_ports.contains(&l.in_port);
    let have: BTreeSet<(u32, u32)> = g
        .links
        .iter()
        .filter(mine)
        .map(|l| (l.out_port, l.in_port))
        .collect();
    let add = want.difference(&have).cloned().collect();
    let rm = g
        .links
        .iter()
        .filter(mine)
        .filter(|l| !want.contains(&(l.out_port, l.in_port)))
        .map(|l| l.id)
        .collect();
    (add, rm)
}

/// Sinks the player currently feeds (by links), including through an Output chain: a chain the
/// player feeds counts as the speaker its output is linked to.
pub fn active(g: &Graph) -> Vec<String> {
    let mut srcs: BTreeSet<u32> = g
        .players
        .iter()
        .flat_map(|p| p.2.iter().map(|x| x.0))
        .collect();
    let direct: BTreeSet<u32> = g
        .links
        .iter()
        .filter(|l| srcs.contains(&l.out_port))
        .map(|l| l.in_port)
        .collect();
    for cs in &g.chain_sinks {
        if cs.ports.iter().any(|p| direct.contains(&p.0)) {
            if let Some((_, outs)) = g
                .chain_outs
                .iter()
                .find(|o| o.0 == format!("{}.out", cs.name))
            {
                srcs.extend(outs.iter().map(|x| x.0));
            }
        }
    }
    let ins: BTreeSet<u32> = g
        .links
        .iter()
        .filter(|l| srcs.contains(&l.out_port))
        .map(|l| l.in_port)
        .collect();
    g.sinks
        .iter()
        .filter(|s| s.ports.iter().any(|p| ins.contains(&p.0)))
        .map(|s| s.name.clone())
        .collect()
}

/// Human labels for sink node names (falls back to the name).
pub fn labels_for(g: &Graph, names: &[String]) -> String {
    names
        .iter()
        .map(|n| {
            g.sinks
                .iter()
                .find(|s| &s.name == n)
                .map(|s| s.label.clone())
                .unwrap_or_else(|| n.clone())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Why the player's links do not yet match `targets`. None means they do.
pub fn route_gap(g: &Graph, targets: &[String]) -> Option<String> {
    if g.players.is_empty() {
        return Some("the player stream was not found in PipeWire".into());
    }
    let act = active(g);
    let missing: Vec<String> = targets
        .iter()
        .filter(|t| !act.iter().any(|a| a == *t))
        .cloned()
        .collect();
    if missing.is_empty() {
        return None;
    }
    Some(format!(
        "could not route music to {}",
        labels_for(g, &missing)
    ))
}

/// The streams a take records: every player stream (the clean source, default), or, when the
/// recording tap is "heard" and an Output chain the player feeds is running, that chain's output.
fn rec_sources(g: &Graph, heard: bool) -> Vec<&Vec<(u32, String)>> {
    if heard {
        let player_ports: BTreeSet<u32> = g
            .players
            .iter()
            .flat_map(|p| p.2.iter().map(|x| x.0))
            .collect();
        let fed: BTreeSet<u32> = g
            .links
            .iter()
            .filter(|l| player_ports.contains(&l.out_port))
            .map(|l| l.in_port)
            .collect();
        for cs in &g.chain_sinks {
            if cs.ports.iter().any(|p| fed.contains(&p.0)) {
                if let Some((_, outs)) = g
                    .chain_outs
                    .iter()
                    .find(|o| o.0 == format!("{}.out", cs.name))
                {
                    return vec![outs];
                }
            }
        }
    }
    g.players.iter().map(|p| &p.2).collect()
}

/// Links to add so that the recorded streams also feed the recorder's capture (while a take
/// records the player; see `rec_sources`). Never removes anything: the capture's links go when
/// it closes.
pub fn plan_rec(g: &Graph) -> Vec<(u32, u32)> {
    plan_rec_tap(g, crate::eq::tap() == "heard")
}

fn plan_rec_tap(g: &Graph, heard: bool) -> Vec<(u32, u32)> {
    let mut add = vec![];
    if g.rec_ins.is_empty() {
        return add;
    }
    let have: BTreeSet<(u32, u32)> = g.links.iter().map(|l| (l.out_port, l.in_port)).collect();
    for outs in rec_sources(g, heard) {
        for (i, (op, och)) in outs.iter().enumerate() {
            let ip = g
                .rec_ins
                .iter()
                .find(|p| chan_key(&p.1) == chan_key(och))
                .map(|p| p.0)
                .or_else(|| g.rec_ins.get(i.min(g.rec_ins.len() - 1)).map(|p| p.0));
            if let Some(ip) = ip {
                if !have.contains(&(*op, ip)) {
                    add.push((*op, ip));
                }
            }
        }
    }
    add
}

// ---- speaker levels ------------------------------------------------------------------------
//
// Levels are human interface controls. The unit reads each speaker's current level and leaves
// it as it is: it never caps, restores or otherwise writes a speaker's level on its own, not on
// first use, not when a speaker's node is re-created, not when new links are made (a Spoken
// speed change, a new station, a format change) and not at startup. Only the user's own
// speaker slider writes a speaker level. The level last set by the user is remembered in
// `outputs.json` for display and for later listening presets; it is never written back.
//
// Routing: one list of chosen speakers, shared by every source (Music, Radio, Spoken, Listen,
// and the synth beside them). The console is modal, one source at a time, and changing the
// source never changes the speakers or the levels.

/// The key a speaker's level is kept under: an AirPlay sink's name without its network
/// address (`raop_sink.Kitchen.local.192.168.1.25.7000` -> `raop_sink.Kitchen.local`), so the
/// level survives the speaker getting a new address; other sinks by name.
pub fn level_key(name: &str) -> String {
    if let Some(r) = name.strip_prefix("raop_sink.") {
        if let Some(i) = r.find(".local") {
            return format!("raop_sink.{}", &r[..i + ".local".len()]);
        }
    }
    name.to_string()
}

pub(crate) fn run_timeout(
    cmd: &str,
    args: &[&str],
    secs: u64,
) -> Result<std::process::Output, String> {
    Command::new("timeout")
        .arg(format!("{secs}s"))
        .arg(cmd)
        .args(args)
        .output()
        .map_err(|e| format!("{cmd}: {e}"))
}

/// Remove one PipeWire link by id (fabric reconcile). A link already gone is not a failure.
pub(crate) fn unlink(id: u32) -> Result<(), String> {
    pw_link(&["-d", &id.to_string()])
}

fn pw_link(args: &[&str]) -> Result<(), String> {
    // pw-link can block for a long time if a RAOP sink is asleep or a crossed
    // channel pair is requested; never let that freeze the console.
    let o = run_timeout("pw-link", args, 2)?;
    if o.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&o.stderr);
    let out = String::from_utf8_lossy(&o.stdout);
    let m = [err.trim(), out.trim()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or("pw-link failed");
    if o.status.code() == Some(124) {
        return Err(format!("timed out: {m}"));
    }
    Err(m.to_string())
}

/// Whether the graph has a link from output port `o` to input port `i`.
fn link_exists(o: u32, i: u32) -> bool {
    let Some(v) = dump() else { return false };
    v.as_array().is_some_and(|a| {
        a.iter().any(|x| {
            x["type"].as_str() == Some("PipeWire:Interface:Link")
                && x["info"]["output-port-id"].as_u64() == Some(o as u64)
                && x["info"]["input-port-id"].as_u64() == Some(i as u64)
        })
    })
}

/// Make a link and return as soon as it shows up in the graph. `pw-link` itself can sit for
/// seconds after the link exists (it did 2 s per call while the player was paused, which kept
/// the music paused for 4 s on every output switch); the link outlives the process, so once the
/// graph has it the process is stopped.
fn pw_link_add(o: u32, i: u32) -> Result<(), String> {
    let mut child = Command::new("pw-link")
        .args([o.to_string(), i.to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("pw-link: {e}"))?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                if st.success() {
                    return Ok(());
                }
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    use std::io::Read;
                    let _ = e.read_to_string(&mut err);
                }
                // "File exists": something made the same link first; that is what we wanted.
                if link_exists(o, i) {
                    return Ok(());
                }
                let m = err.trim();
                return Err(if m.is_empty() {
                    "pw-link failed".into()
                } else {
                    m.to_string()
                });
            }
            Ok(None) => {}
            Err(e) => return Err(format!("pw-link: {e}")),
        }
        if link_exists(o, i) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(3) {
            let _ = child.kill();
            let _ = child.wait();
            return if link_exists(o, i) {
                Ok(())
            } else {
                Err("timed out: pw-link failed".into())
            };
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Kernel sound cards (`/proc/asound/cards`): (number, id, long name).
pub fn alsa_cards(text: &str) -> Vec<(u32, String, String)> {
    let mut v = vec![];
    let lines: Vec<&str> = text.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim_start();
        let Some((num, rest)) = t.split_once(' ') else {
            continue;
        };
        let Ok(n) = num.parse::<u32>() else { continue };
        let id = rest
            .trim_start()
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let long = lines
            .get(i + 1)
            .map(|x| x.trim().to_string())
            .unwrap_or_default();
        let short = rest
            .split_once("]: ")
            .map(|x| x.1.trim().to_string())
            .unwrap_or_default();
        v.push((n, id, if long.is_empty() { short } else { long }));
    }
    v
}

/// USB sound cards the kernel lists that PipeWire has not taken up: (card, id, name).
pub fn unclaimed_usb(
    cards: Vec<(u32, String, String)>,
    claimed: &BTreeSet<u32>,
    is_usb: impl Fn(u32) -> bool,
) -> Vec<(u32, String, String)> {
    cards
        .into_iter()
        .filter(|(n, _, _)| is_usb(*n) && !claimed.contains(n))
        .collect()
}

fn card_is_usb(n: u32) -> bool {
    std::fs::read_to_string(format!("/proc/asound/card{n}/usbid")).is_ok()
}

/// Unclaimed USB sound card numbers from a fresh read of the graph (for a restart's report).
pub fn unclaimed_usb_now() -> Vec<u32> {
    let dac = get().map(|o| o.dac()).unwrap_or_default();
    let claimed: BTreeSet<u32> = dump()
        .map(|v| {
            parse(&v, &dac)
                .devices
                .iter()
                .filter_map(|d| d.card)
                .collect()
        })
        .unwrap_or_default();
    let cards = alsa_cards(&std::fs::read_to_string("/proc/asound/cards").unwrap_or_default());
    unclaimed_usb(cards, &claimed, card_is_usb)
        .into_iter()
        .map(|c| c.0)
        .collect()
}

/// USB audio stream capabilities (`/proc/asound/cardN/stream0`): "2 out, 2 in; 44.1-192 kHz; 24-bit".
pub fn usb_caps(text: &str) -> Value {
    let mut out = json!({});
    let mut sec = "";
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with("Playback:") {
            sec = "playback";
        } else if t.starts_with("Capture:") {
            sec = "capture";
        } else if sec.is_empty() {
            continue;
        } else if let Some(c) = t.strip_prefix("Channels:") {
            out[sec]["channels"] = json!(c.trim().parse::<u32>().unwrap_or(0));
        } else if let Some(r) = t.strip_prefix("Rates:") {
            let rates: Vec<u32> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            out[sec]["rates"] = json!(rates);
        } else if let Some(b) = t.strip_prefix("Bits:") {
            out[sec]["bits"] = json!(b.trim().parse::<u32>().unwrap_or(0));
        } else if let Some(f) = t.strip_prefix("Format:") {
            out[sec]["format"] = json!(f.trim());
        }
    }
    out
}

// ---- runtime -----------------------------------------------------------------------------

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    outputs: Vec<String>,
    /// Each speaker's own level as the user left it (by `level_key`).
    #[serde(default)]
    levels: BTreeMap<String, f32>,
    /// A player's own speakers ("music", "spoken"); a player without an entry uses outputs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    per_source: BTreeMap<String, Vec<String>>,
}

pub struct Out {
    path: PathBuf,
    want: Mutex<Vec<String>>,
    last: Mutex<Graph>,
    pub unclaimed: Mutex<Vec<Value>>,
    app: Arc<App>,
    /// When music last moved between outputs, and the synth's xrun count then.
    moved: Mutex<Option<(std::time::Instant, u64)>>,
    /// Serialize apply() so the watch loop and a PUT cannot interleave pw-link.
    apply_lock: Mutex<()>,
    /// Chosen AirPlay speakers that are not in PipeWire right now, and since when.
    gone: Mutex<BTreeMap<String, std::time::Instant>>,
    /// The user's level per speaker (`level_key`), saved with the choice.
    levels: Mutex<BTreeMap<String, f32>>,
    /// A player's own speakers, by source id (see Saved::per_source).
    per: Mutex<BTreeMap<String, Vec<String>>>,
}

fn pause_player(on: bool) -> bool {
    crate::music::pause_player(on)
}

static OUT: OnceLock<Arc<Out>> = OnceLock::new();
static START: OnceLock<std::time::Instant> = OnceLock::new();

pub fn get() -> Option<Arc<Out>> {
    OUT.get().cloned()
}

fn dump() -> Option<Value> {
    crate::pwgraph::dump()
}

impl Out {
    fn dac(&self) -> String {
        self.app.settings().audio.dac_sink.clone()
    }

    /// The graph as the output loop last read it (no PipeWire call).
    pub fn graph(&self) -> Graph {
        self.last.lock().unwrap().clone()
    }

    pub fn wanted(&self) -> Vec<String> {
        self.want.lock().unwrap().clone()
    }

    /// Each player's own speakers (by source id); a player without an entry uses the default.
    pub fn overrides(&self) -> BTreeMap<String, Vec<String>> {
        self.per.lock().unwrap().clone()
    }

    /// The speakers one source plays on now, as (sink node name, label): its own or the default
    /// choice, the ones present, else the DAC (from the last graph read; no PipeWire call).
    pub fn targets_for(&self, src: Source) -> Vec<(String, String)> {
        let g = self.last.lock().unwrap().clone();
        let want = targets_for_source(src, &self.wanted(), &self.overrides());
        effective(&g, &want, &self.dac())
            .into_iter()
            .map(|n| {
                let l = labels_for(&g, std::slice::from_ref(&n));
                (n, l)
            })
            .collect()
    }

    /// Chosen speakers (default or a player's own) that are not in PipeWire now.
    pub fn missing(&self) -> Vec<String> {
        let g = self.last.lock().unwrap().clone();
        let mut all: BTreeSet<String> = self.wanted().into_iter().collect();
        for v in self.overrides().into_values() {
            all.extend(v);
        }
        all.into_iter()
            .filter(|w| !g.sinks.iter().any(|s| &s.name == w))
            .collect()
    }

    /// Choose the outputs for every player (source None: the default list; empty means the
    /// DAC), or one player's own list (names None or empty: that player follows the default).
    pub fn set_for(
        &self,
        source: Option<Source>,
        names: Option<Vec<String>>,
    ) -> Result<Value, String> {
        let names = names.unwrap_or_default();
        let mut v: Vec<String> = vec![];
        for n in names {
            if n.is_empty() || n.len() > 200 || n.contains('\n') {
                return Err("bad output name".into());
            }
            if !v.contains(&n) {
                v.push(n);
            }
        }
        if v.len() > 4 {
            return Err("at most 4 outputs at once".into());
        }
        match source {
            None => *self.want.lock().unwrap() = v.clone(),
            Some(s) if !v.is_empty() => {
                self.per
                    .lock()
                    .unwrap()
                    .insert(s.id().to_string(), v.clone());
            }
            Some(s) => {
                self.per.lock().unwrap().remove(s.id());
            }
        }
        self.save()?;
        let dac = self.dac();
        // The music player's stream always exists (MPD keeps it open), so its links tell
        // whether the routing took; Spoken has a stream only while it plays.
        let music_want = || targets_for_source(Source::Music, &self.wanted(), &self.overrides());
        let mut err = None;
        let mut g = Graph::default();
        for i in 0..5 {
            g = self.apply();
            let targets = effective(&g, &music_want(), &dac);
            err = route_gap(&g, &targets);
            if err.is_none() {
                break;
            }
            if i + 1 < 5 {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        let shown = match source {
            Some(s) => targets_for_source(s, &self.wanted(), &self.overrides()),
            None => self.wanted(),
        };
        let targets = effective(&g, &shown, &dac);
        let where_ = if targets.is_empty() {
            "no output".to_string()
        } else {
            labels_for(&g, &targets)
        };
        if let Some(e) = err {
            self.app.event("error", format!("music output: {e}"));
            return Err(e);
        }
        let who = match source {
            Some(s) if !v.is_empty() => format!("{} output", s.id()),
            Some(s) => format!("{} output (follows all players)", s.id()),
            None => "music output".to_string(),
        };
        self.app
            .event("info", format!("{who}: playing on {where_}"));
        Ok(self.json())
    }

    fn save(&self) -> Result<(), String> {
        let txt = serde_json::to_string_pretty(&Saved {
            outputs: self.wanted(),
            levels: self.levels.lock().unwrap().clone(),
            per_source: self.overrides(),
        })
        .unwrap_or_default();
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        std::fs::write(&self.path, txt).map_err(|e| format!("save outputs: {e}"))
    }

    /// A chosen speaker that has been missing from PipeWire for a while (asleep, off the
    /// network) is reported once. The choice itself is kept: only the user changes it. Until
    /// it is back, music plays on the chosen speakers that are there (else the DAC), and it
    /// rejoins the speaker by itself when it re-appears, at the user's level.
    fn note_gone(&self, g: &Graph) {
        // After a boot the sender can take a while to bring its speakers up; do not read that as "gone".
        if START
            .get()
            .is_none_or(|t| t.elapsed() < Duration::from_secs(90))
        {
            return;
        }
        let want = self.wanted();
        let mut gone = self.gone.lock().unwrap();
        let mut newly: Vec<String> = vec![];
        for w in &want {
            if g.sinks.iter().any(|s| &s.name == w) {
                gone.remove(w);
            } else {
                let e = gone
                    .entry(w.clone())
                    .or_insert_with(std::time::Instant::now);
                // Reported once, 20 s into an absence (the instant is pushed far ahead after).
                if e.elapsed() > Duration::from_secs(20)
                    && e.elapsed() < Duration::from_secs(86400 * 365)
                {
                    newly.push(w.clone());
                    *e = std::time::Instant::now() + Duration::from_secs(86400 * 366);
                }
            }
        }
        gone.retain(|k, _| want.contains(k));
        drop(gone);
        if newly.is_empty() {
            return;
        }
        let dac = self.dac();
        let now = effective(g, &want, &dac);
        let names: Vec<String> = newly
            .iter()
            .map(|d| {
                d.trim_start_matches("raop_sink.")
                    .split(".local")
                    .next()
                    .unwrap_or(d)
                    .to_string()
            })
            .collect();
        self.app.event("warn", format!("speaker {} is not on the network; it stays chosen, and music plays on {} until it is back", names.join(", "), labels_for(g, &now)));
    }

    /// Read the graph and make the player's links match the choice. Returns the graph.
    pub fn apply(&self) -> Graph {
        let _gate = self.apply_lock.lock().unwrap();
        let dac = self.dac();
        let gen0 = crate::pwgraph::generation();
        let Some(v) = dump() else {
            return self.last.lock().unwrap().clone();
        };
        let g = parse(&v, &dac);
        // Each player stream on its own speakers (see targets_for_source). A speaker with a
        // running Output chain is fed through it (eq.rs); with none, nothing changes.
        let (want, per) = (self.wanted(), self.overrides());
        let routes = crate::eq::routes();
        let per_src = |s: Source| {
            through_chains(
                &g,
                &effective(&g, &targets_for_source(s, &want, &per), &dac),
                &routes,
            )
        };
        let (mut add, mut rm) = plan_per(&g, &per_src);
        let (cadd, crm) = plan_chains(&g, &routes);
        add.extend(cadd);
        rm.extend(crm);
        // Moving a playing stream from one device's clock to another's made the synth's
        // graph stall once and left a USB input stuck re-syncing (bursts of synth xruns on
        // the Pi, DAC <- Scarlett). Pause the player across the move so its stream leaves
        // the old graph and joins the new one fresh, as it does when play starts.
        let moving = !rm.is_empty() && !add.is_empty();
        let paused = moving && pause_player(true);
        if paused {
            std::thread::sleep(Duration::from_millis(150));
        }
        for id in &rm {
            // A link that already went away is not a failure.
            let _ = pw_link(&["-d", &id.to_string()]);
        }
        for (o, i) in &add {
            if let Err(e) = pw_link_add(*o, *i) {
                eprintln!("[error] music output: pw-link {o}->{i}: {e}");
            }
        }
        // A take that records the player taps every player stream (see record.rs).
        let rec_add = plan_rec(&g);
        for (o, i) in &rec_add {
            if let Err(e) = pw_link_add(*o, *i) {
                eprintln!("[error] recorder: pw-link {o}->{i}: {e}");
            }
        }
        if paused {
            std::thread::sleep(Duration::from_millis(150));
            pause_player(false);
        }
        if moving {
            *self.moved.lock().unwrap() = Some((
                std::time::Instant::now(),
                self.app
                    .shared
                    .xruns
                    .load(std::sync::atomic::Ordering::Relaxed),
            ));
        }
        let g = if add.is_empty() && rm.is_empty() && rec_add.is_empty() {
            g
        } else {
            // Let the live graph catch up with the links just made or removed.
            crate::pwgraph::wait_change(gen0, Duration::from_millis(300));
            std::thread::sleep(Duration::from_millis(20));
            dump().map(|v| parse(&v, &dac)).unwrap_or(g)
        };
        *self.last.lock().unwrap() = g.clone();
        g
    }

    /// Set one output's own level (an AirPlay speaker's volume, or another sink's), cubic 0..1.
    /// The DAC is refused: its PipeWire level is the hardware default and stays as set; its
    /// control in the console is the player volume.
    pub fn set_volume(&self, name: &str, volume: f32) -> Result<Value, String> {
        if !volume.is_finite() {
            return Err("bad volume".into());
        }
        let g = self.last.lock().unwrap().clone();
        let s = g
            .sinks
            .iter()
            .find(|s| s.name == name)
            .ok_or("that output is not present")?;
        if s.kind == "dac" || s.name == self.dac() {
            return Err("the DAC level is not changed here; use the Music volume".into());
        }
        let v = volume.clamp(0.0, 1.0);
        let key = level_key(&s.name);
        self.app.mixer.set(s.id, &s.name, Some(v), None)?;
        self.levels.lock().unwrap().insert(key, v);
        self.save()?;
        Ok(json!({ "name": s.name, "volume": v }))
    }

    pub fn json(&self) -> Value {
        let g = self.last.lock().unwrap().clone();
        let dac = self.dac();
        let want = self.wanted();
        let eff = effective(&g, &want, &dac);
        let act = active(&g);
        let per = self.overrides();
        let per_json: serde_json::Map<String, Value> = [Source::Music, Source::Spoken]
            .into_iter()
            .map(|src| {
                (
                    src.id().to_string(),
                    json!({
                        "override": per.get(src.id()),
                        "used": effective(&g, &targets_for_source(src, &want, &per), &dac),
                    }),
                )
            })
            .collect();
        let caps = |card: Option<u32>| {
            card.and_then(|c| std::fs::read_to_string(format!("/proc/asound/card{c}/stream0")).ok())
                .map(|t| usb_caps(&t))
                .unwrap_or(Value::Null)
        };
        let outs: Vec<Value> = g
            .sinks
            .iter()
            .map(|s| {
                json!({
                    "name": s.name, "label": s.label, "kind": s.kind, "channels": s.channels, "state": s.state,
                    "chosen": want.contains(&s.name) || (want.is_empty() && s.name == dac),
                    "used": eff.contains(&s.name), "active": act.contains(&s.name),
                    "caps": if s.kind == "usb" { caps(s.card) } else { Value::Null },
                    "volume": if s.kind == "dac" { Value::Null } else { s.volume.map(|v| json!((v * 1000.0).round() / 1000.0)).unwrap_or(Value::Null) },
                    "level_saved": if s.kind == "dac" { Value::Null } else { self.levels.lock().unwrap().get(&level_key(&s.name)).map(|v| json!((v * 1000.0).round() / 1000.0)).unwrap_or(Value::Null) },
                    "latency": if s.kind == "airplay" { "about 2 s" } else if s.kind == "bluetooth" { "about 0.2 s" } else { "" },
                    // AirPlay session state and speaker role (see raop.rs).
                    "session": if s.kind == "airplay" { crate::raop::get().and_then(|r| r.session_for(&s.name)).unwrap_or(Value::Null) } else { Value::Null },
                })
            })
            .collect();
        let missing: Vec<&String> = want
            .iter()
            .filter(|w| !g.sinks.iter().any(|s| &s.name == *w))
            .collect();
        json!({
            "outputs": outs, "chosen": want, "used": eff, "active": act, "missing": missing,
            "dac": dac, "player_linked": !g.players.is_empty(),
            "unclaimed_cards": self.unclaimed.lock().unwrap().clone(),
            "default": want,
            "per_source": per_json,
        })
    }
}

/// Start the output/hotplug loop.
pub fn init(app: Arc<App>) {
    let path = app.paths.config.join("music/outputs.json");
    let saved = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
        .unwrap_or_default();
    let o = Arc::new(Out {
        path,
        want: Mutex::new(saved.outputs),
        last: Mutex::new(Graph::default()),
        unclaimed: Mutex::new(vec![]),
        app: app.clone(),
        moved: Mutex::new(None),
        apply_lock: Mutex::new(()),
        gone: Mutex::new(BTreeMap::new()),
        levels: Mutex::new(saved.levels),
        per: Mutex::new(saved.per_source),
    });
    let _ = OUT.set(o.clone());
    let _ = START.set(std::time::Instant::now());
    std::thread::Builder::new()
        .name("music-out".into())
        .spawn(move || {
            unsafe {
                let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
                libc::setpriority(libc::PRIO_PROCESS, tid, 10);
            }
            std::thread::sleep(Duration::from_secs(3));
            let mut first = true;
            let mut dac_id: Option<u32> = None;
            let mut devices: BTreeMap<String, String> = BTreeMap::new();
            let mut sinks: BTreeMap<String, String> = BTreeMap::new();
            // AirPlay speakers drop out of PipeWire discovery and come back every few minutes;
            // say "found" only for a new one or one gone for more than RAOP_GONE.
            let mut raop_last: HashMap<String, Instant> = HashMap::new();
            let mut cards_seen: BTreeSet<u32> = BTreeSet::new();
            let mut pending: Vec<String> = vec![];
            let mut ever: BTreeSet<String> = BTreeSet::new();
            let mut gen = crate::pwgraph::generation();
            let mut last_cards = std::time::Instant::now() - Duration::from_secs(60);
            loop {
                let g = o.apply();
                o.note_gone(&g);
                let dac = o.dac();
                // Right after a move, a burst of synth xruns means a device in the DAC's
                // graph is stuck re-syncing: reset the DAC at once instead of waiting for
                // the general watchdog (which needs 5/s held for 6 s).
                let mv = *o.moved.lock().unwrap();
                if let Some((t, x0)) = mv {
                    let d = o.app.shared.xruns.load(std::sync::atomic::Ordering::Relaxed).saturating_sub(x0);
                    if t.elapsed() > Duration::from_secs(20) {
                        *o.moved.lock().unwrap() = None;
                    } else if d >= 8 {
                        *o.moved.lock().unwrap() = None;
                        o.app.event("warn", format!("{d} synth dropouts right after music changed output; suspending and resuming {dac}"));
                        match crate::sys::bounce_sink(&dac) {
                            Ok(()) => o.app.event("info", "DAC sink resumed"),
                            Err(e) => o.app.event("error", format!("DAC reset: {e}")),
                        }
                    }
                }
                // The DAC node was re-created: put the synth back on it (links are by name).
                let now_dac = g.sinks.iter().find(|s| s.name == dac).map(|s| s.id);
                if !first && now_dac.is_some() && now_dac != dac_id {
                    if o.app.try_connect_outputs(false) {
                        o.app.event("info", "DAC reappeared in PipeWire; synth outputs re-linked by name");
                    }
                    o.app.connect_input();
                }
                if now_dac.is_none() && dac_id.is_some() {
                    o.app.event("warn", format!("DAC sink {dac} is gone from PipeWire"));
                }
                dac_id = now_dac;
                // Hardware added or removed (reported, never used automatically). A new device
                // is reported one loop later, once its outputs and inputs exist.
                let devs: BTreeMap<String, String> = g.devices.iter().map(|d| (d.name.clone(), d.label.clone())).collect();
                let snk: BTreeMap<String, String> = g.sinks.iter().map(|s| (s.name.clone(), s.label.clone())).collect();
                if !first {
                    for n in std::mem::take(&mut pending) {
                        let Some(l) = devs.get(&n) else { continue };
                        let key = n.trim_start_matches("alsa_card.").to_string();
                        let outs: Vec<String> = g.sinks.iter().filter(|s| s.name.contains(&key)).map(|s| format!("{} ({} ch)", s.label, s.channels.len())).collect();
                        let ins = g.sources.iter().filter(|s| s.0.contains(&key)).count();
                        let again = if ever.contains(&n) { "back" } else { "added" };
                        ever.insert(n.clone());
                        o.app.event("info", format!("audio device {again}: {l}: {} output(s){}, {ins} input(s). Not used until you pick it (Music output, Settings input)", outs.len(), if outs.is_empty() { String::new() } else { format!(" [{}]", outs.join(", ")) }));
                    }
                    for n in devs.keys() {
                        if !devices.contains_key(n) {
                            pending.push(n.clone());
                        }
                    }
                    for (n, l) in &devices {
                        if !devs.contains_key(n) {
                            o.app.event("info", format!("audio device removed: {l}"));
                        }
                    }
                    for (n, l) in &snk {
                        if !sinks.contains_key(n) && n.starts_with("raop_sink") && raop_is_news(raop_last.get(n).copied(), Instant::now()) {
                            o.app.event("info", format!("AirPlay speaker found: {l}"));
                        }
                    }
                } else {
                    ever.extend(devs.keys().cloned());
                }
                devices = devs;
                let now_i = Instant::now();
                for n in snk.keys().filter(|n| n.starts_with("raop_sink")) {
                    raop_last.insert(n.clone(), now_i);
                }
                sinks = snk;
                // Kernel sound cards PipeWire has not taken up: every ~10 s, every LOOP while one
                // is being watched for the automatic nudge (audio_recover).
                let watching = crate::audio_recover::with_machine(|m, _| m.tracking() > 0);
                let every = if watching { LOOP } else { Duration::from_secs(10) };
                if last_cards.elapsed() >= every {
                    last_cards = std::time::Instant::now();
                    let cards = alsa_cards(&std::fs::read_to_string("/proc/asound/cards").unwrap_or_default());
                    let claimed: BTreeSet<u32> = g.devices.iter().filter_map(|d| d.card).collect();
                    // HDMI cards without a profile are normal; only USB ones are reported.
                    let list = unclaimed_usb(cards, &claimed, card_is_usb);
                    let mut un = vec![];
                    for (n, id, long) in &list {
                        if !cards_seen.contains(n) {
                            o.app.event("warn", format!("sound card {n} ({long}) is attached but PipeWire has not set it up; restart audio devices (Settings) or replug it"));
                            cards_seen.insert(*n);
                        }
                        un.push(json!({ "card": n, "id": id, "name": long }));
                    }
                    cards_seen.retain(|n| list.iter().any(|c| c.0 == *n));
                    *o.unclaimed.lock().unwrap() = un;
                    let keys: Vec<crate::audio_recover::CardKey> = list.iter().map(|c| (c.0, c.1.clone())).collect();
                    let busy = crate::audio_recover::busy() || o.app.recorder.is_recording();
                    let step = crate::audio_recover::with_machine(|m, now| m.observe(now, &keys, busy));
                    let name = |k: &crate::audio_recover::CardKey| {
                        let l = list.iter().find(|c| c.0 == k.0).map(|c| c.2.clone()).unwrap_or_else(|| k.1.clone());
                        format!("{} ({l})", k.0)
                    };
                    for k in &step.recovered {
                        o.app.event("info", format!("sound card {} is set up now", k.0));
                    }
                    for k in &step.gave_up {
                        o.app.event("warn", format!("sound card {} is still not set up after the automatic restart of audio devices; replug it (no further automatic restarts for it)", name(k)));
                    }
                    if !step.nudge.is_empty() {
                        let names: Vec<String> = step.nudge.iter().map(name).collect();
                        o.app.event("warn", format!("sound card {} still not set up by PipeWire after {} s; restarting audio devices once (automatic, rate limited)", names.join(", "), crate::audio_recover::STUCK_MS / 1000));
                        let app = o.app.clone();
                        let _ = std::thread::Builder::new().name("audio-nudge".into()).spawn(move || {
                            if let Err(e) = app.restart_audio_devices("auto") {
                                app.event("warn", format!("automatic restart of audio devices skipped: {e}"));
                            }
                        });
                    }
                }
                first = false;
                // Wake when the PipeWire graph changes (live monitor), at the latest every
                // LOOP_IDLE; without the monitor, poll every LOOP as before.
                if crate::pwgraph::is_live() {
                    // Right after a move the watchdog above needs a look every LOOP.
                    let wait = if o.moved.lock().unwrap().is_some() || !pending.is_empty() || crate::audio_recover::with_machine(|m, _| m.pending()) { LOOP } else { LOOP_IDLE };
                    let _ = crate::pwgraph::wait_change(gen, wait);
                    // Settle: a device or a stream arrives as a burst of objects.
                    std::thread::sleep(Duration::from_millis(150));
                    gen = crate::pwgraph::generation();
                } else {
                    std::thread::sleep(LOOP);
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAC: &str = "alsa_output.platform-soc_sound.stereo-fallback";

    fn dump_fixture() -> Value {
        json!([
            {"id": 96, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Audio/Sink", "node.name": DAC, "node.description": "Built-in Audio Stereo", "device.api": "alsa", "alsa.card_name": "Allo Katana", "api.alsa.card": "3"}}},
            {"id": 200, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"media.class": "Audio/Sink", "node.name": "alsa_output.usb-Focusrite_Scarlett_2i2_USB-00.analog-stereo", "node.description": "Scarlett 2i2 USB Analog Stereo", "device.api": "alsa", "alsa.card_name": "Scarlett 2i2 USB", "device.id": 70}}},
            {"id": 300, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"media.class": "Audio/Sink", "node.name": "raop_sink.Kitchen.local", "node.description": "Kitchen"}}},
            {"id": 165, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Output/Audio", "node.name": "mpd.Trillium Base player"}}},
            {"id": 50, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165, "audio.channel": "FL", "port.name": "output_FL"}}},
            {"id": 53, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165, "audio.channel": "FR", "port.name": "output_FR"}}},
            {"id": 10, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 96, "audio.channel": "FR", "port.name": "playback_FR"}}},
            {"id": 11, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 96, "audio.channel": "FL", "port.name": "playback_FL"}}},
            {"id": 12, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 96, "audio.channel": "FL", "port.name": "monitor_FL", "port.monitor": true}}},
            {"id": 20, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 200, "audio.channel": "FL", "port.name": "playback_FL"}}},
            {"id": 21, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 200, "audio.channel": "FR", "port.name": "playback_FR"}}},
            {"id": 30, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 300, "audio.channel": "FL"}}},
            {"id": 31, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 300, "audio.channel": "FR"}}},
            {"id": 900, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 50, "input-port-id": 11}},
            {"id": 901, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 53, "input-port-id": 10}},
            {"id": 902, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 7, "input-port-id": 11}},
            {"id": 903, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 50, "input-port-id": 777}},
            {"id": 70, "type": "PipeWire:Interface:Device", "info": {"props": {"media.class": "Audio/Device", "device.name": "alsa_card.usb-Focusrite_Scarlett_2i2_USB-00", "device.description": "Scarlett 2i2 USB", "device.api": "alsa", "device.bus": "usb", "api.alsa.card": "5"}}}
        ])
    }

    #[test]
    fn parses_sinks_players_and_devices() {
        let g = parse(&dump_fixture(), DAC);
        assert_eq!(g.sinks.len(), 3);
        assert_eq!(g.sinks[0].kind, "dac");
        assert_eq!(g.sinks[0].label, "Allo Katana");
        assert_eq!(g.sinks[0].channels, vec!["FL", "FR"]); // sorted, monitor port dropped
        assert_eq!(g.sinks[0].card, Some(3));
        assert_eq!(
            g.sinks.iter().find(|s| s.kind == "usb").unwrap().card,
            Some(5),
            "card found through the sink's device"
        );
        assert!(g
            .sinks
            .iter()
            .any(|s| s.kind == "usb" && s.label == "Scarlett 2i2 USB"));
        assert!(g
            .sinks
            .iter()
            .any(|s| s.kind == "airplay" && s.label == "Kitchen"));
        assert_eq!(g.players.len(), 1);
        assert_eq!(g.devices[0].card, Some(5));
        assert_eq!(active(&g), vec![DAC.to_string()]);
    }

    #[test]
    fn plan_routes_by_name_and_falls_back_to_the_dac() {
        let g = parse(&dump_fixture(), DAC);
        // Already on the DAC: nothing to do (the synth's link 902 is never touched).
        assert_eq!(plan(&g, &effective(&g, &[], DAC)), (vec![], vec![]));
        // Move to the Scarlett: two new links, the two DAC links removed.
        let t = effective(
            &g,
            &["alsa_output.usb-Focusrite_Scarlett_2i2_USB-00.analog-stereo".into()],
            DAC,
        );
        let (add, rm) = plan(&g, &t);
        assert_eq!(add, vec![(50, 20), (53, 21)]);
        assert_eq!(rm, vec![900, 901]); // the meter tap (903) stays
                                        // DAC + AirPlay at once.
        let t = effective(&g, &[DAC.into(), "raop_sink.Kitchen.local".into()], DAC);
        let (add, rm) = plan(&g, &t);
        assert_eq!(add, vec![(50, 30), (53, 31)]);
        assert!(rm.is_empty());
        // A chosen output that is unplugged: back to the DAC.
        assert_eq!(
            effective(&g, &["alsa_output.usb-gone".into()], DAC),
            vec![DAC.to_string()]
        );
    }

    #[test]
    fn plan_matches_raop_channels_by_name_even_when_ports_are_reversed() {
        let dac = DAC;
        // FR listed first, and only port.name (send_FL) — not audio.channel.
        let v = json!([
            {"id": 96, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Audio/Sink", "node.name": dac, "node.description": "Allo Katana"}}},
            {"id": 300, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"media.class": "Audio/Sink", "node.name": "raop_sink.Kitchen.local", "node.description": "Kitchen", "device.api": "raop"}}},
            {"id": 165, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Output/Audio", "node.name": "mpd.Trillium Base player"}}},
            {"id": 50, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165, "audio.channel": "FL", "port.name": "output_FL"}}},
            {"id": 53, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165, "audio.channel": "FR", "port.name": "output_FR"}}},
            {"id": 31, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 300, "port.name": "send_FR"}}},
            {"id": 30, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 300, "port.name": "send_FL"}}},
        ]);
        let g = parse(&v, dac);
        let kitchen = g.sinks.iter().find(|s| s.kind == "airplay").unwrap();
        assert_eq!(kitchen.channels, vec!["FL", "FR"]);
        let (add, rm) = plan(&g, &["raop_sink.Kitchen.local".into()]);
        assert_eq!(
            add,
            vec![(50, 30), (53, 31)],
            "FL->send_FL, FR->send_FR, never a crossed pair"
        );
        assert!(rm.is_empty());
        assert_eq!(chan_key("send_FL"), "FL");
        assert_eq!(chan_key("playback_FR"), "FR");
    }

    #[test]
    fn route_gap_reports_unlinked_and_missing_player() {
        let g = parse(&dump_fixture(), DAC);
        assert_eq!(route_gap(&g, &[DAC.to_string()]), None);
        assert_eq!(
            route_gap(&g, &["raop_sink.Kitchen.local".into()]),
            Some("could not route music to Kitchen".into())
        );
        let mut empty = g.clone();
        empty.players.clear();
        assert_eq!(
            route_gap(&empty, &[DAC.to_string()]),
            Some("the player stream was not found in PipeWire".into())
        );
        assert_eq!(
            labels_for(&g, &[DAC.to_string(), "raop_sink.Kitchen.local".into()]),
            "Allo Katana, Kitchen"
        );
    }

    #[test]
    fn unclaimed_usb_skips_claimed_and_non_usb_cards() {
        let cards = vec![
            (0, "vc4hdmi0".to_string(), "vc4-hdmi-0".to_string()),
            (3, "Katana".to_string(), "Allo Katana".to_string()),
            (4, "Nano".to_string(), "Yeti Nano".to_string()),
            (5, "U192k".to_string(), "UMIK-1".to_string()),
        ];
        let claimed: BTreeSet<u32> = [3, 4].into_iter().collect();
        let un = unclaimed_usb(cards, &claimed, |n| n >= 4);
        assert_eq!(un.len(), 1);
        assert_eq!(un[0].0, 5);
        assert_eq!(un[0].2, "UMIK-1");
    }

    #[test]
    fn alsa_cards_and_usb_caps() {
        let cards = " 3 [Katana         ]: Allo_Katana - Allo Katana\n                      Allo Katana\n 5 [USB            ]: USB-Audio - Scarlett 2i2 USB\n                      Focusrite Scarlett 2i2 USB at usb-xhci-hcd.1-1, high speed\n";
        let c = alsa_cards(cards);
        assert_eq!(c.len(), 2);
        assert_eq!(c[1].0, 5);
        assert_eq!(c[1].1, "USB");
        assert!(c[1].2.starts_with("Focusrite Scarlett 2i2 USB"));
        let st = "Focusrite Scarlett 2i2 USB at usb-xhci-hcd.1-1, high speed : USB Audio\n\nPlayback:\n  Status: Stop\n  Interface 1\n    Altset 1\n    Format: S32_LE\n    Channels: 2\n    Rates: 44100, 48000, 88200, 96000, 176400, 192000\n    Bits: 24\n\nCapture:\n  Status: Stop\n    Format: S32_LE\n    Channels: 2\n    Rates: 44100, 48000\n    Bits: 24\n";
        let v = usb_caps(st);
        assert_eq!(v["playback"]["channels"], 2);
        assert_eq!(v["playback"]["rates"][5], 192000);
        assert_eq!(v["capture"]["bits"], 24);
    }

    #[test]
    fn computers_and_phones_are_not_airplay_speakers() {
        for m in [
            "MacBookAir10,1",
            "Mac16,10",
            "Macmini9,1",
            "iMac20,1",
            "iPhone15,2",
            "iPad13,1",
        ] {
            assert!(is_not_speaker(m), "{m}");
        }
        for m in [
            "AudioAccessory1,1",
            "AudioAccessory5,1",
            "AppleTV14,1",
            "AirPort10,115",
            "ShairportSync",
            "",
            "Sonos One",
        ] {
            assert!(!is_not_speaker(m), "{m}");
        }
    }

    #[test]
    fn raop_models_come_from_the_service_name_and_am() {
        let t = "=;eth0;IPv4;020000000006\\064Laptop;AirTunes Remote Audio;local;Laptop.local;192.168.1.24;7000;\"vv=0\" \"am=MacBookAir10,1\" \"md=0,1,2\"\n\
=;eth0;IPv4;020000000007\\064Dining\\032Speakers;AirTunes Remote Audio;local;Dining.local;169.254.10.7;7000;\"vs=366.0\" \"am=AirPort10,115\" \"md=2\"\n\
+;eth0;IPv4;ignored;AirTunes Remote Audio;local\n";
        let m = parse_raop_models(t);
        assert_eq!(m.get("Laptop").map(String::as_str), Some("MacBookAir10,1"));
        assert_eq!(
            m.get("Dining Speakers").map(String::as_str),
            Some("AirPort10,115")
        );
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn mac_sinks_are_dropped_from_the_picker_but_speakers_stay() {
        let v = json!([
            {"id": 96, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Audio/Sink", "node.name": DAC, "node.description": "Built-in Audio Stereo", "device.api": "alsa", "alsa.card_name": "Allo Katana"}}},
            {"id": 300, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"media.class": "Audio/Sink", "node.name": "raop_sink.Kitchen.local.192.168.1.25.7000", "node.description": "Kitchen"}}},
            {"id": 301, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"media.class": "Audio/Sink", "node.name": "raop_sink.Laptop.local.192.168.1.24.7000", "node.description": "Laptop"}}}
        ]);
        let mut g = parse(&v, DAC);
        let models: BTreeMap<String, String> = [
            ("Laptop", "MacBookAir10,1"),
            ("Kitchen", "AudioAccessory5,1"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        drop_non_speakers(&mut g, &models);
        let names: Vec<&str> = g.sinks.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(names, vec!["Allo Katana", "Kitchen"]);
        // A chosen Mac that is hidden falls back to the DAC.
        assert_eq!(
            effective(
                &g,
                &["raop_sink.Laptop.local.192.168.1.24.7000".to_string()],
                DAC
            ),
            vec![DAC.to_string()]
        );
    }

    #[test]
    fn level_keys_drop_the_address() {
        assert_eq!(
            level_key("raop_sink.Kitchen.local.192.168.1.25.7000"),
            "raop_sink.Kitchen.local"
        );
        assert_eq!(
            level_key("raop_sink.Kitchen.local.192.168.1.26.7000"),
            "raop_sink.Kitchen.local"
        );
        assert_eq!(
            level_key("alsa_output.usb-Focusrite.analog-stereo"),
            "alsa_output.usb-Focusrite.analog-stereo"
        );
    }

    #[test]
    fn one_routing_for_every_source() {
        let common = vec!["raop_sink.Dining.local".to_string(), DAC.to_string()];
        for src in [Source::Music, Source::Spoken] {
            assert_eq!(targets_for_source(src, &common, &BTreeMap::new()), common);
        }
    }

    #[test]
    fn the_recorder_taps_every_player_stream() {
        let v = json!([
            {"id": 165, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Output/Audio", "node.name": "mpd.Trillium Base player"}}},
            {"id": 170, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "node.name": REC_NODE}}},
            {"id": 1, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165, "audio.channel": "FL", "port.direction": "out"}}},
            {"id": 2, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165, "audio.channel": "FR", "port.direction": "out"}}},
            {"id": 3, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 170, "audio.channel": "FL", "port.direction": "in"}}},
            {"id": 4, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 170, "audio.channel": "FR", "port.direction": "in"}}},
            {"id": 9, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 1, "input-port-id": 3}}
        ]);
        let g = parse(&v, DAC);
        assert_eq!(g.rec_ins.len(), 2);
        assert_eq!(plan_rec(&g), vec![(2, 4)]);
        // The recorder's links are never the output picker's to remove.
        let (_, rm) = plan(&g, &[]);
        assert!(rm.is_empty());
    }

    // ---- Output chains (eq.rs)

    /// The DAC, the player, and a running chain for the DAC: player ports 1,2; chain sink in 41,42
    /// (node 400); chain output ports 51,52 (node 401); DAC inputs 10,11; the recorder 3,4.
    fn chain_fixture(player_to_chain: bool) -> Value {
        let mut v = vec![
            json!({"id": 96, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Audio/Sink", "node.name": DAC, "node.description": "Built-in Audio Stereo", "device.api": "alsa", "alsa.card_name": "Allo Katana"}}}),
            json!({"id": 165, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Output/Audio", "node.name": "mpd.Trillium Base player"}}}),
            json!({"id": 400, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Audio/Sink", "node.name": "tbase-oc-dac", "node.description": "Output chain: DAC"}}}),
            json!({"id": 401, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Output/Audio", "node.name": "tbase-oc-dac.out"}}}),
            json!({"id": 170, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Input/Audio", "node.name": REC_NODE}}}),
        ];
        let port = |id: u32, node: u32, dir: &str, ch: &str| json!({"id": id, "type": "PipeWire:Interface:Port", "info": {"direction": dir, "props": {"node.id": node, "audio.channel": ch}}});
        v.extend([
            port(1, 165, "output", "FL"),
            port(2, 165, "output", "FR"),
            port(10, 96, "input", "FL"),
            port(11, 96, "input", "FR"),
        ]);
        v.extend([
            port(41, 400, "input", "FL"),
            port(42, 400, "input", "FR"),
            port(51, 401, "output", "FL"),
            port(52, 401, "output", "FR"),
        ]);
        v.extend([port(3, 170, "input", "FL"), port(4, 170, "input", "FR")]);
        let link = |id: u32, o: u32, i: u32| json!({"id": id, "type": "PipeWire:Interface:Link", "info": {"output-port-id": o, "input-port-id": i}});
        if player_to_chain {
            v.extend([
                link(900, 1, 41),
                link(901, 2, 42),
                link(902, 51, 10),
                link(903, 52, 11),
            ]);
        } else {
            v.extend([link(910, 1, 10), link(911, 2, 11)]);
        }
        Value::Array(v)
    }

    fn dac_route() -> Vec<crate::eq::Route> {
        vec![crate::eq::Route {
            id: "dac".into(),
            node: "tbase-oc-dac".into(),
            key: DAC.into(),
        }]
    }

    #[test]
    fn chain_nodes_stay_out_of_the_speaker_list() {
        let g = parse(&chain_fixture(false), DAC);
        assert_eq!(g.sinks.len(), 1);
        assert_eq!(g.sinks[0].name, DAC);
        assert_eq!(g.chain_sinks.len(), 1);
        assert_eq!(g.chain_sinks[0].name, "tbase-oc-dac");
        assert_eq!(g.chain_outs.len(), 1);
        assert_eq!(g.chain_outs[0].0, "tbase-oc-dac.out");
        assert_eq!(
            g.players.len(),
            1,
            "the chain's output stream is not a player"
        );
    }

    #[test]
    fn with_no_chain_routing_is_unchanged() {
        let g = parse(&chain_fixture(false), DAC);
        let t = vec![DAC.to_string()];
        assert_eq!(through_chains(&g, &t, &[]), t);
        assert_eq!(plan_chains(&g, &[]), (vec![], vec![]));
        // The player is already on the DAC: nothing to do.
        assert_eq!(plan(&g, &t), (vec![], vec![]));
    }

    #[test]
    fn a_running_chain_takes_the_player_and_feeds_the_speaker() {
        let g = parse(&chain_fixture(false), DAC);
        let routed = through_chains(&g, &[DAC.to_string()], &dac_route());
        assert_eq!(routed, vec!["tbase-oc-dac".to_string()]);
        let (add, rm) = plan(&g, &routed);
        assert_eq!(add, vec![(1, 41), (2, 42)]);
        assert_eq!(rm, vec![910, 911], "the direct links to the speaker go");
        let (cadd, crm) = plan_chains(&g, &dac_route());
        assert_eq!(cadd, vec![(51, 10), (52, 11)]);
        assert!(crm.is_empty());
    }

    #[test]
    fn once_routed_through_the_chain_nothing_more_changes() {
        let g = parse(&chain_fixture(true), DAC);
        let routed = through_chains(&g, &[DAC.to_string()], &dac_route());
        assert_eq!(plan(&g, &routed), (vec![], vec![]));
        assert_eq!(plan_chains(&g, &dac_route()), (vec![], vec![]));
        assert_eq!(
            active(&g),
            vec![DAC.to_string()],
            "the speaker the chain feeds is the one reported"
        );
    }

    #[test]
    fn a_chain_that_is_gone_puts_the_speaker_back_on_the_player() {
        // The chain was turned off: its sink, stream and links are gone, but a stale route is listed.
        let mut v = chain_fixture(true);
        let gone = [400, 401, 41, 42, 51, 52, 900, 901, 902, 903];
        v.as_array_mut()
            .unwrap()
            .retain(|o| !gone.contains(&o["id"].as_u64().unwrap()));
        let g = parse(&v, DAC);
        assert!(g.chain_sinks.is_empty());
        let routed = through_chains(&g, &[DAC.to_string()], &dac_route());
        assert_eq!(
            routed,
            vec![DAC.to_string()],
            "a chain whose nodes are missing is not used"
        );
        assert_eq!(plan(&g, &routed).0, vec![(1, 10), (2, 11)]);
    }

    #[test]
    fn the_recorder_taps_the_chain_only_when_asked_and_fed() {
        let g = parse(&chain_fixture(true), DAC);
        // Default (source): the player's own streams.
        assert_eq!(plan_rec_tap(&g, false), vec![(1, 3), (2, 4)]);
        // Heard: the chain's output instead.
        assert_eq!(plan_rec_tap(&g, true), vec![(51, 3), (52, 4)]);
        // Heard, but nothing goes through a chain: falls back to the source.
        let g2 = parse(&chain_fixture(false), DAC);
        assert_eq!(plan_rec_tap(&g2, true), vec![(1, 3), (2, 4)]);
    }

    #[test]
    fn the_chains_own_links_are_not_the_players_to_remove() {
        let g = parse(&chain_fixture(true), DAC);
        let (_, rm) = plan(&g, &[]);
        // With no targets the player's links go; the chain's output link to the speaker stays.
        assert_eq!(rm, vec![900, 901]);
    }

    fn two_player_fixture() -> Value {
        json!([
            {"id": 96, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Audio/Sink", "node.name": DAC, "node.description": "Allo Katana"}}},
            {"id": 300, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Audio/Sink", "node.name": "raop_sink.Office.local", "node.description": "Office", "device.api": "raop"}}},
            {"id": 165, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Output/Audio", "node.name": "mpd.Trillium Base player"}}},
            {"id": 166, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Stream/Output/Audio", "node.name": "tbase.spoken"}}},
            {"id": 50, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165, "audio.channel": "FL"}}},
            {"id": 53, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165, "audio.channel": "FR"}}},
            {"id": 60, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 166, "audio.channel": "FL"}}},
            {"id": 63, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 166, "audio.channel": "FR"}}},
            {"id": 11, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 96, "audio.channel": "FL"}}},
            {"id": 10, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 96, "audio.channel": "FR"}}},
            {"id": 30, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 300, "audio.channel": "FL"}}},
            {"id": 31, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 300, "audio.channel": "FR"}}},
            {"id": 900, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 50, "input-port-id": 11}},
            {"id": 901, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 53, "input-port-id": 10}},
            {"id": 910, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 60, "input-port-id": 11}},
            {"id": 911, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 63, "input-port-id": 10}}
        ])
    }

    #[test]
    fn per_player_plan_links_each_player_only_to_its_own_speakers() {
        let g = parse(&two_player_fixture(), DAC);
        assert_eq!(g.players.len(), 2);
        let office = "raop_sink.Office.local".to_string();
        // Music to Office, Spoken stays on the DAC: Music's DAC links go, Music gains Office,
        // Spoken is untouched and never linked to Office.
        let t = |s: Source| match s {
            Source::Music => vec![office.clone()],
            _ => vec![DAC.to_string()],
        };
        let (add, rm) = plan_per(&g, &t);
        assert_eq!(add, vec![(50, 30), (53, 31)]);
        assert_eq!(rm, vec![900, 901]);
        // The same targets for both: the old all-to-all plan.
        assert_eq!(plan(&g, &[DAC.to_string()]), (vec![], vec![]));
    }

    #[test]
    fn a_player_without_its_own_list_follows_the_default() {
        let mut per = BTreeMap::new();
        let common = vec![DAC.to_string()];
        assert_eq!(targets_for_source(Source::Spoken, &common, &per), common);
        per.insert(
            "spoken".to_string(),
            vec!["raop_sink.Office.local".to_string()],
        );
        assert_eq!(
            targets_for_source(Source::Spoken, &common, &per),
            vec!["raop_sink.Office.local".to_string()]
        );
        assert_eq!(targets_for_source(Source::Music, &common, &per), common);
        per.insert("music".to_string(), vec![]);
        assert_eq!(
            targets_for_source(Source::Music, &common, &per),
            common,
            "an empty list follows the default"
        );
    }

    #[test]
    fn streams_map_to_their_sources_and_old_saved_files_still_load() {
        assert_eq!(
            Source::of_stream("mpd.Trillium Base player"),
            Some(Source::Music)
        );
        assert_eq!(Source::of_stream("tbase.spoken"), Some(Source::Spoken));
        assert_eq!(Source::of_stream("pw-cat"), None);
        let old: Saved = serde_json::from_str(r#"{"outputs":["x"],"levels":{}}"#).unwrap();
        assert!(old.per_source.is_empty());
        assert_eq!(old.outputs, vec!["x".to_string()]);
    }
}

/// How long an AirPlay speaker must be missing before its return is reported again.
const RAOP_GONE: Duration = Duration::from_secs(600);

/// Report an AirPlay speaker as found: first sighting, or back after RAOP_GONE.
fn raop_is_news(last_seen: Option<Instant>, now: Instant) -> bool {
    last_seen.is_none_or(|t| now.duration_since(t) >= RAOP_GONE)
}

#[cfg(test)]
mod raop_log_tests {
    use super::*;

    #[test]
    fn airplay_found_is_logged_once_not_on_every_flap() {
        let t0 = Instant::now();
        assert!(raop_is_news(None, t0));
        assert!(!raop_is_news(Some(t0), t0 + Duration::from_secs(30)));
        assert!(raop_is_news(Some(t0), t0 + RAOP_GONE));
    }
}
