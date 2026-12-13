// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial

//! The signal fabric: every origin (players, radio, synth, AirPlay and AES67 receivers,
//! inputs), every destination (DAC, AirPlay and AES67 senders, remote Trillium endpoints) and
//! the PipeWire links between them. A link is tracked when the console's routing made it;
//! links and streams nobody tracks are orphans, and reconcile removes them. Reconcile never
//! touches a volume or level.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Serialize;
use serde_json::{json, Value};

use crate::state::App;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/fabric", "Signal fabric: {origins:[{id, kind: player|radio|synth|airplay_rx|aes67_rx|input|stream, name, label, state, tags, targets, pipewire_node}], destinations:[{id, kind: dac|airplay_tx|aes67_tx|remote_trillium|output_chain|local, name, label, owner, health, mode}], links:[{origin, destination, tracked, link_ids}], orphans:[{what, origin, destination, action, detail}]}"),
    ("POST", "/api/v1/fabric/reconcile", "Remove orphans: unlink untracked links, stop an untracked Spoken stream, reapply routing; never touches volumes. Returns {actions, fabric}"),
    ("PUT", "/api/v1/music/outputs", "Per-player speakers: {source:\"music\"|\"spoken\", outputs:[sink names]|null|\"inherit\"}; without source, {outputs} sets the default for every player"),
];

#[derive(Clone, Debug, Default, Serialize)]
pub struct Origin {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub label: String,
    pub state: String,
    pub tags: Vec<String>,
    pub targets: Vec<String>,
    pub pipewire_node: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Destination {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub label: String,
    pub owner: Option<String>,
    pub health: String,
    pub mode: String,
    pub pipewire_node: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Link {
    pub origin: String,
    pub destination: String,
    pub tracked: bool,
    pub link_ids: Vec<u32>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Orphan {
    pub what: String,
    pub origin: String,
    pub destination: Option<String>,
    /// stop | unlink | report
    pub action: String,
    pub detail: String,
    #[serde(skip)]
    pub link_ids: Vec<u32>,
    #[serde(skip)]
    pub pid: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Fabric {
    pub origins: Vec<Origin>,
    pub destinations: Vec<Destination>,
    pub links: Vec<Link>,
    pub orphans: Vec<Orphan>,
}

/// What the console knows beside the PipeWire graph.
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    pub dac: String,
    /// Destination sink name -> owning player kind ("music", "spoken"), from the arbiter.
    pub owners: BTreeMap<String, String>,
    pub music_state: String,
    pub music_radio: bool,
    pub music_title: String,
    pub spoken_running: bool,
    pub spoken_title: String,
    /// The speakers each player should play on ("music", "spoken").
    pub targets: BTreeMap<String, Vec<String>>,
    /// Chosen speakers that are not in PipeWire now.
    pub missing: Vec<String>,
    /// AirPlay session health by sink name, when the sender reports it.
    pub sessions: BTreeMap<String, String>,
    /// Remote Trillium endpoints: (id, label, health).
    pub remotes: Vec<(String, String, String)>,
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn node_health(state: &str) -> &'static str {
    match state {
        "running" => "streaming",
        "idle" | "suspended" | "creating" => "idle",
        "error" => "stalled",
        _ => "unknown",
    }
}

struct Node {
    id: u32,
    name: String,
    label: String,
    class: String,
    state: String,
    pid: Option<u32>,
}

/// Build the fabric from a pw-dump and the console's context (pure; tested with fixtures).
pub fn build(dump: &Value, ctx: &Ctx) -> Fabric {
    let items = dump.as_array().cloned().unwrap_or_default();
    let mut nodes: BTreeMap<u32, Node> = BTreeMap::new();
    let mut port_node: BTreeMap<u32, u32> = BTreeMap::new();
    let mut raw_links: Vec<(u32, u32, u32)> = vec![];
    for it in &items {
        let id = it["id"].as_u64().unwrap_or(0) as u32;
        let info = &it["info"];
        match it["type"].as_str().unwrap_or("") {
            "PipeWire:Interface:Node" => {
                let p = &info["props"];
                let name = s(&p["node.name"]);
                let label = [&p["node.description"], &p["node.nick"], &p["media.name"]]
                    .iter()
                    .map(|v| s(v))
                    .find(|v| !v.is_empty())
                    .unwrap_or_else(|| name.clone());
                let pid = p["application.process.id"]
                    .as_u64()
                    .or_else(|| {
                        p["application.process.id"]
                            .as_str()
                            .and_then(|x| x.parse().ok())
                    })
                    .map(|x| x as u32);
                nodes.insert(
                    id,
                    Node {
                        id,
                        name,
                        label,
                        class: s(&p["media.class"]),
                        state: s(&info["state"]),
                        pid,
                    },
                );
            }
            "PipeWire:Interface:Port" => {
                if let Some(n) = info["props"]["node.id"].as_u64() {
                    port_node.insert(id, n as u32);
                }
            }
            "PipeWire:Interface:Link" => {
                let from = info["output-node-id"]
                    .as_u64()
                    .map(|x| x as u32)
                    .or_else(|| {
                        info["output-port-id"]
                            .as_u64()
                            .and_then(|p| port_node.get(&(p as u32)).copied())
                    });
                let to = info["input-node-id"]
                    .as_u64()
                    .map(|x| x as u32)
                    .or_else(|| {
                        info["input-port-id"]
                            .as_u64()
                            .and_then(|p| port_node.get(&(p as u32)).copied())
                    });
                if let (Some(f), Some(t)) = (from, to) {
                    raw_links.push((id, f, t));
                }
            }
            _ => {}
        }
    }
    // Ports may come after links in a dump: resolve again now that every port is known.
    let mut fixed = vec![];
    for it in &items {
        if it["type"] != "PipeWire:Interface:Link" {
            continue;
        }
        let info = &it["info"];
        let id = it["id"].as_u64().unwrap_or(0) as u32;
        let f = info["output-node-id"]
            .as_u64()
            .map(|x| x as u32)
            .or_else(|| {
                info["output-port-id"]
                    .as_u64()
                    .and_then(|p| port_node.get(&(p as u32)).copied())
            });
        let t = info["input-node-id"]
            .as_u64()
            .map(|x| x as u32)
            .or_else(|| {
                info["input-port-id"]
                    .as_u64()
                    .and_then(|p| port_node.get(&(p as u32)).copied())
            });
        if let (Some(f), Some(t)) = (f, t) {
            fixed.push((id, f, t));
        }
    }
    raw_links = fixed;

    let chain = crate::eq::NODE_PREFIX;
    let spoken_name = tbase_spoken::engine::NODE_NAME;
    let mut fab = Fabric::default();
    let mut origin_of: BTreeMap<u32, String> = BTreeMap::new();
    let mut dest_of: BTreeMap<u32, String> = BTreeMap::new();
    let mut spoken_nodes: Vec<&Node> = vec![];

    for n in nodes.values() {
        let synth = n.name == crate::brand::SYNTH_NAME
            || n.label == crate::brand::SYNTH_NAME
            || n.name.to_lowercase().contains("zynaddsubfx")
            || n.name.to_lowercase().contains("fluidsynth");
        let (id, kind, label, state, tags, targets): (
            String,
            &str,
            String,
            String,
            Vec<&str>,
            Vec<String>,
        ) = if n.name.starts_with(crate::music_out::PLAYER_PREFIX)
            && n.class.starts_with("Stream/Output")
        {
            let k = if ctx.music_radio { "radio" } else { "player" };
            let st = if ctx.music_state.is_empty() {
                n.state.clone()
            } else {
                ctx.music_state.clone()
            };
            let label = if ctx.music_title.is_empty() {
                "Music".to_string()
            } else {
                ctx.music_title.clone()
            };
            (
                "music".into(),
                k,
                label,
                st,
                vec!["music"],
                ctx.targets.get("music").cloned().unwrap_or_default(),
            )
        } else if n.name == spoken_name {
            spoken_nodes.push(n);
            continue;
        } else if n.name == "airplay-receiver" || n.name.starts_with("shairport") {
            (
                "airplay_rx".into(),
                "airplay_rx",
                n.label.clone(),
                n.state.clone(),
                vec!["airplay"],
                vec![],
            )
        } else if n.name.starts_with("tbase-rx-") {
            (
                n.name.clone(),
                "aes67_rx",
                n.label.clone(),
                n.state.clone(),
                vec!["aes67", "ethernet"],
                vec![],
            )
        } else if synth && !n.class.contains("Sink") {
            (
                format!("synth:{}", n.name),
                "synth",
                n.label.clone(),
                n.state.clone(),
                vec!["synth"],
                vec![ctx.dac.clone()],
            )
        } else if n.name.starts_with("alsa_input") && n.class == "Audio/Source" {
            (
                n.name.clone(),
                "input",
                n.label.clone(),
                n.state.clone(),
                vec!["input"],
                vec![],
            )
        } else if n.class == "Stream/Output/Audio"
            && !(n.name.starts_with(chain)
                || n.name.starts_with("tbase-bus-")
                || n.name == "tbase.rec.player")
        {
            (
                format!("stream:{}", n.id),
                "stream",
                n.label.clone(),
                n.state.clone(),
                vec![],
                vec![],
            )
        } else {
            if n.class == "Audio/Sink" {
                let (kind, mode) = if n.name.starts_with("raop_sink.") {
                    ("airplay_tx", "modal")
                } else if n.name.starts_with("tbase-tx-") {
                    ("aes67_tx", "mix")
                } else if n.name == ctx.dac {
                    ("dac", "modal")
                } else if n.name.starts_with(chain) {
                    ("output_chain", "chain")
                } else {
                    ("local", "modal")
                };
                let health = ctx
                    .sessions
                    .get(&n.name)
                    .cloned()
                    .unwrap_or_else(|| node_health(&n.state).to_string());
                dest_of.insert(n.id, n.name.clone());
                fab.destinations.push(Destination {
                    id: n.name.clone(),
                    kind: kind.into(),
                    name: n.name.clone(),
                    label: n.label.clone(),
                    owner: ctx.owners.get(&n.name).cloned(),
                    health,
                    mode: mode.into(),
                    pipewire_node: Some(n.id),
                });
            }
            continue;
        };
        origin_of.insert(n.id, id.clone());
        fab.origins.push(Origin {
            id,
            kind: kind.into(),
            name: n.name.clone(),
            label,
            state,
            tags: tags.into_iter().map(String::from).collect(),
            targets,
            pipewire_node: Some(n.id),
        });
    }

    // Spoken: the newest stream is the player; any other (or any while Spoken is stopped) is
    // an orphan left behind.
    spoken_nodes.sort_by_key(|n| n.id);
    let live_spoken = if ctx.spoken_running {
        spoken_nodes.last().map(|n| n.id)
    } else {
        None
    };
    for n in &spoken_nodes {
        if Some(n.id) == live_spoken {
            continue;
        }
        fab.orphans.push(Orphan {
            what: "spoken stream not tracked".into(),
            origin: format!("spoken:{}", n.id),
            destination: None,
            action: "stop".into(),
            detail: format!(
                "tbase.spoken node {} while {}",
                n.id,
                if ctx.spoken_running {
                    "a newer one plays"
                } else {
                    "Spoken is stopped"
                }
            ),
            link_ids: vec![],
            pid: n.pid,
        });
        origin_of.insert(n.id, format!("spoken:{}", n.id));
    }
    let sp_node = live_spoken.and_then(|id| nodes.get(&id));
    if let Some(n) = sp_node {
        origin_of.insert(n.id, "spoken".into());
    }
    fab.origins.push(Origin {
        id: "spoken".into(),
        kind: "player".into(),
        name: spoken_name.into(),
        label: if ctx.spoken_title.is_empty() {
            "Spoken".into()
        } else {
            ctx.spoken_title.clone()
        },
        state: if ctx.spoken_running {
            "play".into()
        } else {
            "stop".into()
        },
        tags: vec!["spoken".into()],
        targets: ctx.targets.get("spoken").cloned().unwrap_or_default(),
        pipewire_node: sp_node.map(|n| n.id),
    });

    for (name, label, health) in &ctx.remotes {
        fab.destinations.push(Destination {
            id: format!("remote:{name}"),
            kind: "remote_trillium".into(),
            name: name.clone(),
            label: label.clone(),
            owner: None,
            health: health.clone(),
            mode: "modal".into(),
            pipewire_node: None,
        });
    }
    for m in &ctx.missing {
        if !fab.destinations.iter().any(|d| &d.name == m) {
            fab.destinations.push(Destination {
                id: m.clone(),
                kind: if m.starts_with("raop_sink.") {
                    "airplay_tx".into()
                } else {
                    "local".into()
                },
                name: m.clone(),
                label: m.clone(),
                owner: ctx.owners.get(m).cloned(),
                health: "disconnected".into(),
                mode: "modal".into(),
                pipewire_node: None,
            });
        }
    }

    // Links, one entry per origin -> destination.
    let mut agg: BTreeMap<(String, String), Vec<u32>> = BTreeMap::new();
    for (lid, f, t) in &raw_links {
        let (Some(o), Some(d)) = (origin_of.get(f), dest_of.get(t)) else {
            continue;
        };
        agg.entry((o.clone(), d.clone())).or_default().push(*lid);
    }
    let kind_of: BTreeMap<String, String> = fab
        .origins
        .iter()
        .map(|o| (o.id.clone(), o.kind.clone()))
        .collect();
    for ((o, d), ids) in agg {
        let kind = kind_of.get(&o).cloned().unwrap_or_else(|| "stream".into());
        let to_chain = d.starts_with(chain);
        let tracked = match kind.as_str() {
            "player" | "radio" => {
                let key = if o == "music" { "music" } else { "spoken" };
                ctx.targets.get(key).is_some_and(|t| t.contains(&d)) || to_chain
            }
            "synth" => d == ctx.dac || to_chain,
            "airplay_rx" => ctx.owners.get(&d).is_none(),
            "aes67_rx" | "input" => true,
            _ => false,
        } && !o.starts_with("spoken:");
        if !tracked {
            let (what, action) = match kind.as_str() {
                "player" | "radio" => ("player linked to speakers it should not play on", "unlink"),
                "airplay_rx" => (
                    "AirPlay receiver mixing into speakers a player owns",
                    "unlink",
                ),
                _ if o.starts_with("spoken:") => ("link of an untracked spoken stream", "unlink"),
                _ => ("stream the console does not track", "report"),
            };
            fab.orphans.push(Orphan {
                what: what.into(),
                origin: o.clone(),
                destination: Some(d.clone()),
                action: action.into(),
                detail: format!("{} link(s)", ids.len()),
                link_ids: ids.clone(),
                pid: None,
            });
        }
        fab.links.push(Link {
            origin: o,
            destination: d,
            tracked,
            link_ids: ids,
        });
    }
    fab
}

type Probe = fn(&str) -> Option<Value>;
static PROBE: OnceLock<Probe> = OnceLock::new();

/// The AirPlay sender registers how to read one sink's session (health of a destination).
#[allow(dead_code)]
pub fn register_session_probe(p: Probe) {
    let _ = PROBE.set(p);
}

fn ctx(app: &App) -> Ctx {
    let mut c = Ctx {
        dac: app.settings().audio.dac_sink.clone(),
        ..Default::default()
    };
    if let Some(z) = crate::playback::snapshot()["zones"].as_array() {
        for z in z {
            if let Some(k) = z["owner"]["kind"].as_str() {
                c.owners.insert(s(&z["dest"]), k.to_string());
            }
        }
    }
    if let Some((st, radio, title)) = crate::music::now_brief() {
        c.music_state = st;
        c.music_radio = radio;
        c.music_title = title;
    }
    c.spoken_running = crate::spoken::engine_running();
    c.spoken_title = crate::spoken::audible_title().unwrap_or_default();
    if let Some(o) = crate::music_out::get() {
        use crate::music_out::Source;
        for src in [Source::Music, Source::Spoken] {
            c.targets.insert(
                src.id().into(),
                o.targets_for(src).into_iter().map(|(n, _)| n).collect(),
            );
        }
        c.missing = o.missing();
    }
    if let Some(p) = PROBE.get() {
        for sink in c
            .targets
            .values()
            .flatten()
            .filter(|n| n.starts_with("raop_sink."))
        {
            if let Some(v) = p(sink) {
                let h = v["health"]
                    .as_str()
                    .or(v["state"].as_str())
                    .unwrap_or("")
                    .to_string();
                if !h.is_empty() {
                    c.sessions.insert(sink.clone(), h);
                }
            }
        }
    }
    c
}

/// The live fabric now.
pub fn now(app: &App) -> Fabric {
    build(
        &crate::pwgraph::dump().unwrap_or(Value::Array(vec![])),
        &ctx(app),
    )
}

/// True when pid is a pw-cat child of this daemon (the only process reconcile may stop).
fn our_pw_cat(pid: u32) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let (Some(a), Some(b)) = (stat.find('('), stat.rfind(')')) else {
        return false;
    };
    let comm = &stat[a + 1..b];
    let ppid: u32 = stat[b + 1..]
        .split_whitespace()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .unwrap_or(0);
    comm == "pw-cat" && ppid == std::process::id()
}

/// Remove orphans, then reapply the console's routing. Never touches a volume.
pub fn reconcile(app: &App) -> Value {
    let before = now(app);
    let mut actions = vec![];
    let mut done: BTreeSet<u32> = BTreeSet::new();
    for o in &before.orphans {
        match o.action.as_str() {
            "stop" => {
                let r = match o.pid.filter(|p| our_pw_cat(*p)) {
                    Some(pid) => std::process::Command::new("kill")
                        .args(["-TERM", &pid.to_string()])
                        .status()
                        .map(|s| {
                            if s.success() {
                                "stopped".to_string()
                            } else {
                                "stop failed".into()
                            }
                        })
                        .unwrap_or_else(|e| e.to_string()),
                    None => "not ours; left running".into(),
                };
                actions.push(json!({"orphan": o.origin, "action": "stop", "result": r}));
            }
            "unlink" => {
                let mut res = vec![];
                for id in &o.link_ids {
                    if done.insert(*id) {
                        res.push(match crate::music_out::unlink(*id) {
                            Ok(()) => format!("{id} removed"),
                            Err(e) => format!("{id}: {e}"),
                        });
                    }
                }
                actions.push(json!({"orphan": o.origin, "destination": o.destination, "action": "unlink", "result": res}));
            }
            _ => {}
        }
    }
    if let Some(out) = crate::music_out::get() {
        out.apply();
        actions.push(json!({"action": "reapply routing", "result": "done"}));
    }
    if !actions.is_empty() {
        app.event(
            "info",
            format!("fabric: reconciled ({} action(s))", actions.len()),
        );
    }
    json!({ "actions": actions, "fabric": now(app) })
}

type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn err(e: impl ToString) -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": e.to_string() })),
    )
}

async fn get_fabric(State(app): State<Arc<App>>) -> R {
    tokio::task::spawn_blocking(move || serde_json::to_value(now(&app)).unwrap_or(Value::Null))
        .await
        .map(Json)
        .map_err(err)
}

async fn post_reconcile(State(app): State<Arc<App>>) -> R {
    tokio::task::spawn_blocking(move || reconcile(&app))
        .await
        .map(Json)
        .map_err(err)
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/fabric", get(get_fabric))
        .route("/fabric/reconcile", post(post_reconcile))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAC: &str = "alsa_output.platform-soc_107c000000_sound.stereo-fallback";

    fn node(id: u32, class: &str, name: &str, state: &str) -> Value {
        json!({"id": id, "type": "PipeWire:Interface:Node", "info": {"state": state, "props": {"media.class": class, "node.name": name, "node.description": name, "application.process.id": id + 10000}}})
    }
    fn link(id: u32, from: u32, to: u32) -> Value {
        json!({"id": id, "type": "PipeWire:Interface:Link", "info": {"output-node-id": from, "input-node-id": to}})
    }

    fn fixture() -> Value {
        json!([
            node(96, "Audio/Sink", DAC, "running"),
            node(300, "Audio/Sink", "raop_sink.Office.local", "running"),
            node(301, "Audio/Sink", "tbase-tx-studio", "idle"),
            node(
                165,
                "Stream/Output/Audio",
                "mpd.Trillium Base player",
                "running"
            ),
            node(166, "Stream/Output/Audio", "tbase.spoken", "running"),
            node(170, "Stream/Output/Audio", "airplay-receiver", "running"),
            node(171, "Stream/Output/Audio", "tbase-rx-desk", "running"),
            node(172, "Stream/Output/Audio", "Trillium Synth", "running"),
            node(173, "Audio/Source", "alsa_input.usb-mic", "running"),
            node(174, "Stream/Output/Audio", "browser", "running"),
            link(900, 165, 300),
            link(901, 165, 96),
            link(902, 170, 300),
            link(903, 172, 96),
            link(904, 174, 96),
            link(905, 171, 301)
        ])
    }

    fn ctx() -> Ctx {
        let mut c = Ctx {
            dac: DAC.into(),
            music_state: "play".into(),
            ..Default::default()
        };
        c.targets
            .insert("music".into(), vec!["raop_sink.Office.local".into()]);
        c.targets.insert("spoken".into(), vec![DAC.into()]);
        c.owners
            .insert("raop_sink.Office.local".into(), "music".into());
        c.missing = vec!["raop_sink.Kitchen.local".into()];
        c
    }

    #[test]
    fn origins_and_destinations_are_classified() {
        let f = build(&fixture(), &ctx());
        let k = |id: &str| {
            f.origins
                .iter()
                .find(|o| o.id == id)
                .map(|o| o.kind.clone())
        };
        assert_eq!(k("music").as_deref(), Some("player"));
        assert_eq!(k("airplay_rx").as_deref(), Some("airplay_rx"));
        assert_eq!(k("tbase-rx-desk").as_deref(), Some("aes67_rx"));
        assert_eq!(k("synth:Trillium Synth").as_deref(), Some("synth"));
        assert_eq!(k("alsa_input.usb-mic").as_deref(), Some("input"));
        assert_eq!(k("stream:174").as_deref(), Some("stream"));
        let d = |n: &str| {
            f.destinations
                .iter()
                .find(|d| d.name == n)
                .cloned()
                .unwrap()
        };
        assert_eq!(d(DAC).kind, "dac");
        assert_eq!(d("raop_sink.Office.local").kind, "airplay_tx");
        assert_eq!(d("raop_sink.Office.local").owner.as_deref(), Some("music"));
        assert_eq!(d("tbase-tx-studio").mode, "mix");
        assert_eq!(d("raop_sink.Kitchen.local").health, "disconnected");
        // Spoken is stopped: no node is its player, so it shows idle without a node.
        let sp = f.origins.iter().find(|o| o.id == "spoken").unwrap();
        assert_eq!(sp.pipewire_node, None);
        assert_eq!(sp.state, "stop");
    }

    #[test]
    fn untracked_links_and_streams_are_orphans() {
        let f = build(&fixture(), &ctx());
        let tracked = |o: &str, d: &str| {
            f.links
                .iter()
                .find(|l| l.origin == o && l.destination == d)
                .map(|l| l.tracked)
        };
        assert_eq!(tracked("music", "raop_sink.Office.local"), Some(true));
        assert_eq!(
            tracked("music", DAC),
            Some(false),
            "music should not be on the DAC"
        );
        assert_eq!(tracked("airplay_rx", "raop_sink.Office.local"), Some(false));
        assert_eq!(tracked("synth:Trillium Synth", DAC), Some(true));
        assert_eq!(tracked("tbase-rx-desk", "tbase-tx-studio"), Some(true));
        let acts: Vec<(String, String)> = f
            .orphans
            .iter()
            .map(|o| (o.origin.clone(), o.action.clone()))
            .collect();
        assert!(
            acts.contains(&("spoken:166".into(), "stop".into())),
            "{acts:?}"
        );
        assert!(acts.contains(&("music".into(), "unlink".into())));
        assert!(acts.contains(&("airplay_rx".into(), "unlink".into())));
        assert!(acts.contains(&("stream:174".into(), "report".into())));
        let music = f.orphans.iter().find(|o| o.origin == "music").unwrap();
        assert_eq!(music.link_ids, vec![901]);
    }

    #[test]
    fn a_playing_spoken_stream_is_tracked_and_older_ones_are_not() {
        let mut d = fixture();
        d.as_array_mut()
            .unwrap()
            .push(node(180, "Stream/Output/Audio", "tbase.spoken", "running"));
        d.as_array_mut().unwrap().push(link(906, 180, 96));
        let mut c = ctx();
        c.spoken_running = true;
        let f = build(&d, &c);
        let sp = f.origins.iter().find(|o| o.id == "spoken").unwrap();
        assert_eq!(sp.pipewire_node, Some(180));
        assert!(f
            .links
            .iter()
            .any(|l| l.origin == "spoken" && l.destination == DAC && l.tracked));
        let stops: Vec<&str> = f
            .orphans
            .iter()
            .filter(|o| o.action == "stop")
            .map(|o| o.origin.as_str())
            .collect();
        assert_eq!(stops, vec!["spoken:166"]);
    }

    #[test]
    fn links_resolve_through_ports_when_node_ids_are_absent() {
        let d = json!([
            node(96, "Audio/Sink", DAC, "running"),
            node(165, "Stream/Output/Audio", "mpd.Trillium Base player", "running"),
            {"id": 900, "type": "PipeWire:Interface:Link", "info": {"output-port-id": 50, "input-port-id": 11}},
            {"id": 50, "type": "PipeWire:Interface:Port", "info": {"direction": "output", "props": {"node.id": 165}}},
            {"id": 11, "type": "PipeWire:Interface:Port", "info": {"direction": "input", "props": {"node.id": 96}}}
        ]);
        let mut c = ctx();
        c.targets.insert("music".into(), vec![DAC.into()]);
        let f = build(&d, &c);
        assert_eq!(f.links.len(), 1);
        assert!(f.links[0].tracked);
        assert!(f.orphans.is_empty(), "{:?}", f.orphans);
    }
}
