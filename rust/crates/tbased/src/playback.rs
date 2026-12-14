// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The playback arbiter: who plays on each destination (see docs/playback-architecture.md).
//!
//! A destination is an output sink (by PipeWire node name), or `default` when none is in
//! use. Each destination has at most one media owner at a time, like a car stereo: a player
//! that starts on a destination first takes it from any other media player there, which is
//! paused (its position kept) and remembered as "parked". Stopping the owner leaves the
//! destination quiet; nothing resumes by itself. Claims are keyed per destination, so two
//! players on different speakers never displace each other (per-player outputs, step 2).
//!
//! Music (MPD, including Radio and Listen takes) and Spoken are arbitrated. Each plays on its
//! own speakers (music_out::targets_for_source: the default list, or its own list): on shared
//! speakers they hand off, on different speakers they play side by side. The synth and the
//! AirPlay receiver are not arbitrated (kinds reserved; the fabric view reports them).
//!
//! A light reconcile pass (once a second) keeps the zones true to the players: an owner whose
//! player stopped or paused by itself is released, and a player that started without asking
//! (another MPD client, a resume elsewhere) is given its destination.

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::state::App;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/playback", "Who plays where: {zones:[{dest, dest_label, owner:{kind, title, state, since_ms}|null, parked:{kind, title, why, switched, by, at_ms}|null}], active_count, active:[{kind, label, title, dests}]}"),
    ("POST", "/api/v1/playback/stop", "Stop (pause, keeping the position) the media playing: {kind:\"music\"|\"spoken\"} for one player, or no body for every active one; nothing resumes by itself"),
];

/// Destination key used when no output sink is in use.
pub const DEFAULT_DEST: &str = "default";
/// Longest wait for a displaced player to pause.
const SUSPEND_WAIT: Duration = Duration::from_secs(4);
/// A claim this recent is not undone by the reconcile pass (the player is still starting).
const GRACE_MS: u64 = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Music,
    Spoken,
    /// Reserved (step 2): the AirPlay receiver as a media owner.
    #[allow(dead_code)]
    AirplayRx,
    /// Reserved: the synth stays independent (never arbitrated).
    #[allow(dead_code)]
    Synth,
}

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Kind::Music => "music",
            Kind::Spoken => "spoken",
            Kind::AirplayRx => "airplay-receiver",
            Kind::Synth => "synth",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Kind::Music => "Music",
            Kind::Spoken => "Spoken",
            Kind::AirplayRx => "AirPlay",
            Kind::Synth => "Synth",
        }
    }
    pub fn parse(s: &str) -> Option<Kind> {
        match s {
            "music" | "radio" => Some(Kind::Music),
            "spoken" => Some(Kind::Spoken),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub kind: Kind,
    pub title: String,
    pub since_ms: u64,
}

/// The owner a destination had last: displaced by another player (`by`) or stopped.
#[derive(Clone, Debug, PartialEq)]
pub struct Parked {
    pub kind: Kind,
    pub title: String,
    pub why: String,
    pub by: Option<Kind>,
    pub at_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zone {
    pub label: String,
    pub owner: Option<Owner>,
    pub parked: Option<Parked>,
}

/// Destinations and their owners. Pure state (no players, no I/O), so it is tested directly.
#[derive(Debug, Default)]
pub struct Zones {
    map: BTreeMap<String, Zone>,
}

fn or_default(dests: &[(String, String)]) -> Vec<(String, String)> {
    if dests.is_empty() {
        vec![(DEFAULT_DEST.to_string(), "Default output".to_string())]
    } else {
        dests.to_vec()
    }
}

impl Zones {
    /// `kind` takes `dests`. Returns the other players it displaced (to be paused), each
    /// once. A displaced player loses every destination it had (it is paused as a whole).
    pub fn claim(
        &mut self,
        kind: Kind,
        title: &str,
        dests: &[(String, String)],
        now_ms: u64,
    ) -> Vec<Kind> {
        let dests = or_default(dests);
        let mut displaced: Vec<Kind> = vec![];
        for (k, _) in &dests {
            if let Some(o) = self.map.get(k).and_then(|z| z.owner.as_ref()) {
                if o.kind != kind && !displaced.contains(&o.kind) {
                    displaced.push(o.kind);
                }
            }
        }
        for d in &displaced {
            self.park(
                *d,
                &format!("paused for {}", kind.label()),
                Some(kind),
                now_ms,
            );
        }
        for (k, l) in &dests {
            let z = self.map.entry(k.clone()).or_default();
            z.label = l.clone();
            match z.owner.as_mut() {
                Some(o) if o.kind == kind => {
                    if !title.is_empty() {
                        o.title = title.to_string();
                    }
                }
                _ => {
                    z.owner = Some(Owner {
                        kind,
                        title: title.to_string(),
                        since_ms: now_ms,
                    })
                }
            }
            if z.parked.as_ref().is_some_and(|p| p.kind == kind) {
                z.parked = None;
            }
        }
        displaced
    }

    fn park(&mut self, kind: Kind, why: &str, by: Option<Kind>, now_ms: u64) -> bool {
        let mut changed = false;
        for z in self.map.values_mut() {
            if z.owner.as_ref().is_some_and(|o| o.kind == kind) {
                let o = z.owner.take().unwrap();
                z.parked = Some(Parked {
                    kind,
                    title: o.title,
                    why: why.to_string(),
                    by,
                    at_ms: now_ms,
                });
                changed = true;
            }
        }
        changed
    }

    /// `kind` stopped, paused or ended by itself: its destinations go quiet. True if it owned any.
    pub fn release(&mut self, kind: Kind, why: &str, now_ms: u64) -> bool {
        self.park(kind, why, None, now_ms)
    }

    pub fn owns(&self, kind: Kind) -> bool {
        self.map
            .values()
            .any(|z| z.owner.as_ref().is_some_and(|o| o.kind == kind))
    }

    /// When `kind` took its destinations (the earliest), if it owns any.
    pub fn since(&self, kind: Kind) -> Option<u64> {
        self.map
            .values()
            .filter_map(|z| {
                z.owner
                    .as_ref()
                    .filter(|o| o.kind == kind)
                    .map(|o| o.since_ms)
            })
            .min()
    }

    /// The most recent claim by anyone.
    pub fn last_claim(&self) -> Option<u64> {
        self.map
            .values()
            .filter_map(|z| z.owner.as_ref().map(|o| o.since_ms))
            .max()
    }

    pub fn owners(&self) -> Vec<Kind> {
        let mut v: Vec<Kind> = self
            .map
            .values()
            .filter_map(|z| z.owner.as_ref().map(|o| o.kind))
            .collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn set_title(&mut self, kind: Kind, title: &str) -> bool {
        let mut changed = false;
        for z in self.map.values_mut() {
            if let Some(o) = z.owner.as_mut().filter(|o| o.kind == kind) {
                if o.title != title {
                    o.title = title.to_string();
                    changed = true;
                }
            }
        }
        changed
    }

    /// The speakers of a playing player changed: drop it from the destinations it no longer
    /// plays on and return its title, so the caller claims the new ones (handing off where
    /// they overlap another player). None when it does not play or nothing changed.
    pub fn retarget_kind(&mut self, kind: Kind, dests: &[(String, String)]) -> Option<String> {
        let dests = or_default(dests);
        let mine: Vec<String> = self
            .map
            .iter()
            .filter(|(_, z)| z.owner.as_ref().is_some_and(|o| o.kind == kind))
            .map(|(k, _)| k.clone())
            .collect();
        if mine.is_empty() {
            return None;
        }
        let same = mine.len() == dests.len()
            && dests
                .iter()
                .all(|(k, l)| mine.contains(k) && self.map.get(k).is_some_and(|z| &z.label == l));
        if same {
            return None;
        }
        let mut title = String::new();
        for k in &mine {
            let keep = dests.iter().any(|(d, _)| d == k);
            if let Some(z) = self.map.get_mut(k) {
                if keep {
                    if let Some(o) = z.owner.as_ref() {
                        title = o.title.clone();
                    }
                } else if let Some(o) = z.owner.take() {
                    title = o.title;
                }
            }
        }
        Some(title)
    }

    pub fn json(&self) -> Value {
        let zones: Vec<Value> = self
            .map
            .iter()
            .filter(|(_, z)| z.owner.is_some() || z.parked.is_some())
            .map(|(k, z)| {
                json!({
                    "dest": k,
                    "dest_label": z.label,
                    "owner": z.owner.as_ref().map(|o| json!({ "kind": o.kind.id(), "label": o.kind.label(), "title": o.title, "state": "playing", "since_ms": o.since_ms })),
                    "parked": z.parked.as_ref().map(|p| json!({ "kind": p.kind.id(), "label": p.kind.label(), "title": p.title, "why": p.why, "switched": p.by.is_some(), "by": p.by.map(|b| b.id()), "at_ms": p.at_ms })),
                })
            })
            .collect();
        let active: Vec<Value> = self
            .owners()
            .into_iter()
            .map(|k| {
                let ds: Vec<&Zone> = self
                    .map
                    .values()
                    .filter(|z| z.owner.as_ref().is_some_and(|o| o.kind == k))
                    .collect();
                json!({
                    "kind": k.id(),
                    "label": k.label(),
                    "title": ds.first().and_then(|z| z.owner.as_ref()).map(|o| o.title.clone()).unwrap_or_default(),
                    "dests": ds.iter().map(|z| z.label.clone()).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({ "zones": zones, "active_count": active.len(), "active": active })
    }
}

/// What the arbiter needs from the rest of the unit (players, outputs, the console).
pub trait Hooks: Send + Sync {
    /// Pause `kind` (keep its position) because `by` takes its destination.
    fn suspend(&self, kind: Kind, by: Kind);
    /// The destinations one player plays on now: (sink node name, label).
    fn dests(&self, kind: Kind) -> Vec<(String, String)>;
    /// Ownership changed: the new snapshot.
    fn changed(&self, _snapshot: &Value) {}
    /// A handoff happened (console event log).
    fn event(&self, _text: String) {}
}

pub struct Arbiter {
    zones: Mutex<Zones>,
    /// Serializes claims (and the reconcile pass) end to end, including the pauses they cause.
    gate: Mutex<()>,
    hooks: Arc<dyn Hooks>,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Arbiter {
    pub fn new(hooks: Arc<dyn Hooks>) -> Arbiter {
        Arbiter {
            zones: Mutex::new(Zones::default()),
            gate: Mutex::new(()),
            hooks,
        }
    }

    /// `kind` is about to play on the current destinations. Returns the players it paused.
    pub fn claim(&self, kind: Kind, title: &str) -> Vec<Kind> {
        let _g = self.gate.lock().unwrap();
        let d = self.hooks.dests(kind);
        self.claim_locked(kind, title, &d)
    }

    /// `kind` is about to play on `dests`.
    #[cfg_attr(not(test), allow(dead_code))] // step 2: per-player destinations
    pub fn claim_on(&self, kind: Kind, title: &str, dests: &[(String, String)]) -> Vec<Kind> {
        let _g = self.gate.lock().unwrap();
        self.claim_locked(kind, title, dests)
    }

    fn claim_locked(&self, kind: Kind, title: &str, dests: &[(String, String)]) -> Vec<Kind> {
        let (displaced, changed, where_) = {
            let mut z = self.zones.lock().unwrap();
            let before = z.json();
            let d = z.claim(kind, title, dests, now_ms());
            let where_ = or_default(dests)
                .into_iter()
                .map(|x| x.1)
                .collect::<Vec<_>>()
                .join(", ");
            (d, z.json() != before, where_)
        };
        // Pause the displaced players outside the zone lock (a player's pause may release).
        for k in &displaced {
            self.suspend_bounded(*k, kind);
        }
        if !displaced.is_empty() {
            let names: Vec<&str> = displaced.iter().map(|k| k.label()).collect();
            self.hooks.event(format!(
                "playback: {} on {where_}; {} paused",
                kind.label(),
                names.join(", ")
            ));
        }
        if changed {
            self.notify();
        }
        displaced
    }

    fn suspend_bounded(&self, kind: Kind, by: Kind) {
        let (tx, rx) = mpsc::channel();
        let h = self.hooks.clone();
        let spawned = std::thread::Builder::new()
            .name("playback-pause".into())
            .spawn(move || {
                h.suspend(kind, by);
                let _ = tx.send(());
            });
        if spawned.is_ok() && rx.recv_timeout(SUSPEND_WAIT).is_err() {
            self.hooks.event(format!(
                "playback: {} did not pause within {} s",
                kind.label(),
                SUSPEND_WAIT.as_secs()
            ));
        }
    }

    /// `kind` stopped, paused or ended: its destinations go quiet (nothing resumes).
    pub fn release(&self, kind: Kind, why: &str) {
        let changed = self.zones.lock().unwrap().release(kind, why, now_ms());
        if changed {
            self.notify();
        }
    }

    pub fn set_title(&self, kind: Kind, title: &str) {
        let changed = self.zones.lock().unwrap().set_title(kind, title);
        if changed {
            self.notify();
        }
    }

    pub fn owns(&self, kind: Kind) -> bool {
        self.zones.lock().unwrap().owns(kind)
    }

    pub fn owners(&self) -> Vec<Kind> {
        self.zones.lock().unwrap().owners()
    }

    pub fn snapshot(&self) -> Value {
        self.zones.lock().unwrap().json()
    }

    fn notify(&self) {
        let v = self.snapshot();
        self.hooks.changed(&v);
    }

    /// One reconcile step from what the players report: `music` / `spoken` are Some(title) while
    /// audible, None while not. `misses` / `hits` count consecutive disagreeing reads per player.
    pub fn reconcile(&self, music: Option<String>, spoken: Option<String>, st: &mut Reconcile) {
        let _g = self.gate.lock().unwrap();
        let now = now_ms();
        for (kind, heard) in [(Kind::Music, music), (Kind::Spoken, spoken)] {
            let d = self.hooks.dests(kind);
            // The player's speakers changed while it plays: move it there, handing off where
            // they now overlap another player.
            let moved = self.zones.lock().unwrap().retarget_kind(kind, &d);
            if let Some(t) = moved {
                self.claim_locked(kind, &t, &d);
            }
            let (owns, since, last) = {
                let z = self.zones.lock().unwrap();
                (z.owns(kind), z.since(kind), z.last_claim())
            };
            let c = st.counts.entry(kind).or_default();
            match (owns, heard) {
                (true, None) => {
                    c.1 = 0;
                    c.0 += 1;
                    let settled = since.is_none_or(|s| now.saturating_sub(s) >= GRACE_MS);
                    if c.0 >= 2 && settled {
                        c.0 = 0;
                        self.release(kind, "stopped");
                    }
                }
                (false, Some(t)) => {
                    c.0 = 0;
                    c.1 += 1;
                    let settled = last.is_none_or(|s| now.saturating_sub(s) >= GRACE_MS);
                    if c.1 >= 2 && settled {
                        c.1 = 0;
                        self.claim_locked(kind, &t, &d);
                    }
                }
                (true, Some(t)) => {
                    *c = (0, 0);
                    if !t.is_empty() {
                        self.set_title(kind, &t);
                    }
                }
                (false, None) => *c = (0, 0),
            }
        }
    }
}

/// Reconcile counters: (reads not playing while owner, reads playing while not owner).
#[derive(Default)]
pub struct Reconcile {
    counts: BTreeMap<Kind, (u32, u32)>,
}

// ---- the unit's arbiter ------------------------------------------------------------------------

struct Live {
    app: Arc<App>,
}

static LAST_PUSH: Mutex<Option<String>> = Mutex::new(None);

impl Hooks for Live {
    fn suspend(&self, kind: Kind, by: Kind) {
        match kind {
            Kind::Music => {
                crate::music::pause_player(true);
            }
            Kind::Spoken => crate::spoken::suspend(&format!("paused for {}", by.label())),
            Kind::AirplayRx | Kind::Synth => {}
        }
    }
    fn dests(&self, kind: Kind) -> Vec<(String, String)> {
        let src = match kind {
            Kind::Music => crate::music_out::Source::Music,
            Kind::Spoken => crate::music_out::Source::Spoken,
            Kind::AirplayRx | Kind::Synth => return vec![],
        };
        crate::music_out::get()
            .map(|o| o.targets_for(src))
            .unwrap_or_default()
    }
    fn changed(&self, snapshot: &Value) {
        let v = json!({ "t": "playback", "playback": snapshot });
        *LAST_PUSH.lock().unwrap() = Some(v.to_string());
        self.app.broadcast(&v);
    }
    fn event(&self, text: String) {
        self.app.event("info", text);
    }
}

static ARB: OnceLock<Arbiter> = OnceLock::new();

/// The last playback frame sent over the WebSocket (for a browser that just connected).
pub fn last_push() -> Option<String> {
    LAST_PUSH.lock().unwrap().clone()
}

/// `kind` is about to play: pause any other media player on its destinations first.
pub fn claim(kind: Kind, title: &str) {
    if let Some(a) = ARB.get() {
        a.claim(kind, title);
    }
}

/// `kind` stopped, paused or ended: its destinations go quiet.
pub fn release(kind: Kind, why: &str) {
    if let Some(a) = ARB.get() {
        a.release(kind, why);
    }
}

pub fn snapshot() -> Value {
    ARB.get()
        .map(|a| a.snapshot())
        .unwrap_or_else(|| Zones::default().json())
}

/// Start the arbiter and its reconcile pass (after music and spoken).
pub fn init(app: Arc<App>) {
    let _ = ARB.set(Arbiter::new(Arc::new(Live { app })));
    std::thread::Builder::new()
        .name("playback".into())
        .spawn(|| {
            std::thread::sleep(Duration::from_secs(3));
            let mut st = Reconcile::default();
            let mut tick: u64 = 0;
            loop {
                if let Some(a) = ARB.get() {
                    // None (player unreachable) is not "stopped": skip this read.
                    if let Some(b) = crate::music::player_brief() {
                        let playing = b.0 == "play";
                        // The title is read every few seconds (it costs a fuller player read).
                        let title = if playing && (tick % 5 == 0 || !a.owns(Kind::Music)) {
                            crate::music::now_title().unwrap_or_default()
                        } else {
                            String::new()
                        };
                        let music = playing.then_some(title);
                        a.reconcile(music, crate::spoken::audible_title(), &mut st);
                    }
                }
                tick += 1;
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .ok();
}

// ---- HTTP -------------------------------------------------------------------------------------

type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

async fn get_playback() -> R {
    Ok(Json(snapshot()))
}

async fn stop(body: Bytes) -> R {
    let kind = if body.iter().all(|b| b.is_ascii_whitespace()) {
        None
    } else {
        let v: Value = serde_json::from_slice(&body).map_err(|e| {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("body: {e}") })),
            )
        })?;
        match v["kind"].as_str() {
            None | Some("") | Some("all") => None,
            Some(k) => Some(Kind::parse(k).ok_or((
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "kind: music or spoken" })),
            ))?),
        }
    };
    tokio::task::spawn_blocking(move || {
        let kinds = match kind {
            Some(k) => vec![k],
            None => ARB.get().map(|a| a.owners()).unwrap_or_default(),
        };
        for k in kinds {
            match k {
                Kind::Music => {
                    crate::music::pause_player(true);
                }
                Kind::Spoken => crate::spoken::suspend("stopped"),
                Kind::AirplayRx | Kind::Synth => {}
            }
            release(k, "stopped");
        }
        snapshot()
    })
    .await
    .map(Json)
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
    })
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/playback", get(get_playback))
        .route("/playback/stop", post(stop))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(k: &str) -> Vec<(String, String)> {
        vec![(k.to_string(), k.to_uppercase())]
    }

    #[derive(Default)]
    struct Mock {
        dests: Mutex<Vec<(String, String)>>,
        per: Mutex<BTreeMap<Kind, Vec<(String, String)>>>,
        paused: Mutex<Vec<(Kind, Kind)>>,
        notes: Mutex<usize>,
    }

    impl Hooks for Mock {
        fn suspend(&self, kind: Kind, by: Kind) {
            self.paused.lock().unwrap().push((kind, by));
        }
        fn dests(&self, kind: Kind) -> Vec<(String, String)> {
            self.per
                .lock()
                .unwrap()
                .get(&kind)
                .cloned()
                .unwrap_or_else(|| self.dests.lock().unwrap().clone())
        }
        fn changed(&self, _s: &Value) {
            *self.notes.lock().unwrap() += 1;
        }
    }

    fn arb(dest: &str) -> (Arc<Mock>, Arbiter) {
        let m = Arc::new(Mock::default());
        *m.dests.lock().unwrap() = d(dest);
        (m.clone(), Arbiter::new(m))
    }

    #[test]
    fn music_then_spoken_on_one_destination_pauses_music() {
        let (m, a) = arb("dac");
        assert!(a.claim(Kind::Music, "Song").is_empty());
        assert_eq!(a.claim(Kind::Spoken, "Book"), vec![Kind::Music]);
        assert_eq!(*m.paused.lock().unwrap(), vec![(Kind::Music, Kind::Spoken)]);
        let s = a.snapshot();
        assert_eq!(s["active_count"], 1);
        assert_eq!(s["zones"][0]["owner"]["kind"], "spoken");
        assert_eq!(s["zones"][0]["parked"]["kind"], "music");
        assert_eq!(s["zones"][0]["parked"]["switched"], true);
    }

    #[test]
    fn spoken_then_music_on_one_destination_pauses_spoken() {
        let (m, a) = arb("office");
        a.claim(Kind::Spoken, "Book");
        assert_eq!(a.claim(Kind::Music, "Song"), vec![Kind::Spoken]);
        assert_eq!(*m.paused.lock().unwrap(), vec![(Kind::Spoken, Kind::Music)]);
        assert!(a.owns(Kind::Music) && !a.owns(Kind::Spoken));
    }

    #[test]
    fn disjoint_destinations_coexist() {
        let (m, a) = arb("x");
        assert!(a.claim_on(Kind::Music, "Song", &d("office")).is_empty());
        assert!(a.claim_on(Kind::Spoken, "Book", &d("dac")).is_empty());
        assert!(m.paused.lock().unwrap().is_empty());
        let s = a.snapshot();
        assert_eq!(s["active_count"], 2);
        assert_eq!(s["zones"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn overlapping_destinations_displace_the_whole_player() {
        let (_m, a) = arb("x");
        let both = vec![
            ("office".to_string(), "Office".to_string()),
            ("dac".to_string(), "DAC".to_string()),
        ];
        a.claim_on(Kind::Music, "Song", &both);
        assert_eq!(
            a.claim_on(Kind::Spoken, "Book", &d("dac")),
            vec![Kind::Music]
        );
        // Music was paused as a whole: it no longer owns Office either.
        assert!(!a.owns(Kind::Music));
    }

    #[test]
    fn stopping_the_owner_leaves_the_zone_quiet() {
        let (m, a) = arb("dac");
        a.claim(Kind::Music, "Song");
        a.claim(Kind::Spoken, "Book");
        a.release(Kind::Spoken, "stopped");
        assert!(a.owners().is_empty());
        // Nothing resumed: Music was paused once (by the switch) and never asked to play.
        assert_eq!(m.paused.lock().unwrap().len(), 1);
        let s = a.snapshot();
        assert_eq!(s["active_count"], 0);
        assert_eq!(s["zones"][0]["parked"]["kind"], "spoken");
        assert_eq!(s["zones"][0]["parked"]["switched"], false);
    }

    #[test]
    fn reclaiming_by_the_same_player_displaces_nothing() {
        let (m, a) = arb("dac");
        a.claim(Kind::Spoken, "Book");
        assert!(a.claim(Kind::Spoken, "Book").is_empty());
        assert!(m.paused.lock().unwrap().is_empty());
    }

    #[test]
    fn queue_only_actions_never_claim_so_spoken_keeps_playing() {
        // Queue-only Music actions (append, next) do not call claim (music.rs); the zone and
        // Spoken are untouched by anything that is not a claim.
        let (m, a) = arb("dac");
        a.claim(Kind::Spoken, "Book");
        assert!(crate::music::queue_mode_starts_playback("replace"));
        assert!(crate::music::queue_mode_starts_playback(""));
        assert!(!crate::music::queue_mode_starts_playback("append"));
        assert!(!crate::music::queue_mode_starts_playback("next"));
        assert!(a.owns(Kind::Spoken));
        assert!(m.paused.lock().unwrap().is_empty());
    }

    #[test]
    fn empty_destinations_use_the_default_key() {
        let (_m, a) = arb("x");
        a.claim_on(Kind::Music, "Song", &[]);
        assert_eq!(a.snapshot()["zones"][0]["dest"], DEFAULT_DEST);
    }

    #[test]
    fn retarget_moves_a_playing_player_to_its_new_speakers() {
        let mut z = Zones::default();
        z.claim(Kind::Music, "Song", &d("dac"), 1);
        assert_eq!(
            z.retarget_kind(Kind::Music, &d("office")),
            Some("Song".to_string())
        );
        assert!(z.json()["active"].as_array().unwrap().is_empty() || !z.owns(Kind::Music));
        assert_eq!(
            z.retarget_kind(Kind::Spoken, &d("office")),
            None,
            "not playing"
        );
        z.claim(Kind::Music, "Song", &d("office"), 2);
        assert_eq!(
            z.retarget_kind(Kind::Music, &d("office")),
            None,
            "unchanged"
        );
    }

    #[test]
    fn per_player_speakers_disjoint_play_side_by_side() {
        let (m, a) = arb("dac");
        m.per.lock().unwrap().insert(Kind::Music, d("office"));
        m.per.lock().unwrap().insert(Kind::Spoken, d("dac"));
        assert!(a.claim(Kind::Music, "Song").is_empty());
        assert!(a.claim(Kind::Spoken, "Book").is_empty());
        assert!(m.paused.lock().unwrap().is_empty());
        assert_eq!(a.snapshot()["active_count"], 2);
    }

    #[test]
    fn per_player_speakers_overlapping_hand_off() {
        let (m, a) = arb("dac");
        let both = vec![
            ("office".to_string(), "OFFICE".to_string()),
            ("dac".to_string(), "DAC".to_string()),
        ];
        m.per.lock().unwrap().insert(Kind::Music, both);
        m.per.lock().unwrap().insert(Kind::Spoken, d("dac"));
        a.claim(Kind::Music, "Song");
        assert_eq!(a.claim(Kind::Spoken, "Book"), vec![Kind::Music]);
        assert!(!a.owns(Kind::Music));
    }

    #[test]
    fn moving_a_player_onto_anothers_speakers_hands_off() {
        let (m, a) = arb("dac");
        m.per.lock().unwrap().insert(Kind::Music, d("office"));
        m.per.lock().unwrap().insert(Kind::Spoken, d("dac"));
        {
            let mut z = a.zones.lock().unwrap();
            z.claim(Kind::Music, "Song", &d("office"), now_ms() - 10_000);
            z.claim(Kind::Spoken, "Book", &d("dac"), now_ms() - 10_000);
        }
        // Spoken is moved to Office (where Music plays): Music pauses, Spoken owns Office.
        m.per.lock().unwrap().insert(Kind::Spoken, d("office"));
        let mut st = Reconcile::default();
        a.reconcile(Some("Song".into()), Some("Book".into()), &mut st);
        assert_eq!(*m.paused.lock().unwrap(), vec![(Kind::Music, Kind::Spoken)]);
        assert!(a.owns(Kind::Spoken) && !a.owns(Kind::Music));
    }

    #[test]
    fn reconcile_releases_a_player_that_stopped_by_itself_after_the_grace() {
        let (_m, a) = arb("dac");
        {
            let mut z = a.zones.lock().unwrap();
            z.claim(Kind::Music, "Song", &d("dac"), now_ms() - 10_000);
        }
        let mut st = Reconcile::default();
        a.reconcile(None, None, &mut st);
        assert!(a.owns(Kind::Music), "one read is not enough");
        a.reconcile(None, None, &mut st);
        assert!(!a.owns(Kind::Music));
    }

    #[test]
    fn reconcile_keeps_a_fresh_claim_while_the_player_starts() {
        let (_m, a) = arb("dac");
        a.claim(Kind::Spoken, "Book");
        let mut st = Reconcile::default();
        a.reconcile(None, None, &mut st);
        a.reconcile(None, None, &mut st);
        assert!(a.owns(Kind::Spoken));
    }

    #[test]
    fn reconcile_gives_the_speakers_to_a_player_that_started_elsewhere() {
        let (m, a) = arb("dac");
        {
            let mut z = a.zones.lock().unwrap();
            z.claim(Kind::Spoken, "Book", &d("dac"), now_ms() - 10_000);
        }
        let mut st = Reconcile::default();
        // MPD started from another client while Spoken plays: Music takes over, Spoken pauses.
        a.reconcile(Some("Song".into()), Some("Book".into()), &mut st);
        a.reconcile(Some("Song".into()), Some("Book".into()), &mut st);
        assert!(a.owns(Kind::Music));
        assert_eq!(*m.paused.lock().unwrap(), vec![(Kind::Spoken, Kind::Music)]);
    }

    #[test]
    fn concurrent_claims_end_with_one_owner() {
        let (_m, a) = arb("dac");
        let a = Arc::new(a);
        let hs: Vec<_> = (0..16)
            .map(|i| {
                let a = a.clone();
                std::thread::spawn(move || {
                    a.claim(
                        if i % 2 == 0 {
                            Kind::Music
                        } else {
                            Kind::Spoken
                        },
                        "x",
                    );
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert_eq!(a.owners().len(), 1);
    }
}
