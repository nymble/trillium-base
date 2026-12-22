// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Music: the library index (tbase-music) and the player.
//!
//! Playback runs in MPD, a separate process (user unit tbase-mpd.service) reached over its
//! private UNIX socket (`$MPD_HOST`, set in tbased.service). MPD's PipeWire stream is not
//! auto-linked; music_out links it by name to the chosen outputs (the DAC by default)
//! beside the synth. Nothing here touches the DAC level
//! (0.70) or the synth master (-18 dB). Player volume is MPD's own software volume, starts
//! at DEFAULT_VOLUME and can be set from 0 to MAX_VOLUME (100).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tbase_music::display;
use tbase_music::scan::ScanCtl;
use tbase_music::{cache, discover, outbox, reindex, smb, ArtCache, Index, ScanReport, Sources};
use zpod_mpd::Client;

#[path = "muslib.rs"]
mod muslib;

use crate::state::App;

pub const DEFAULT_VOLUME: u8 = 40;
pub const MAX_VOLUME: u8 = 100;
/// The PipeWire graph rate the synth runs at; other rates are resampled by MPD (soxr) to it.
pub const GRAPH_RATE: u32 = 48_000;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/music/status", "Library counts, scan progress, player state (MPD), now playing, volume and its cap, output format"),
    ("GET", "/api/v1/music/sources", "Library sources (folders, drive, recordings, URL lists) with state and file counts"),
    ("PUT", "/api/v1/music/sources", "{source:[{id, kind, path, collection, name?, optional?, enabled?}]} replace the sources (saved) and rescan"),
    ("POST", "/api/v1/music/scan", "Start a background scan (incremental: only new or changed files are read)"),
    ("GET", "/api/v1/music/albums?sort=artist|title|year|added&source=&limit=&offset=", "Lean album grid: id, title, artist, year, art, format, holding badges; ETag / 304 / gzip"),
    ("GET", "/api/v1/music/albums/{id}", "One album and its tracks"),
    ("GET", "/api/v1/music/artists?source=", "Album artists, optionally limited to one library"),
    ("GET", "/api/v1/music/artists/{id}", "One artist: albums and appearances"),
    ("GET", "/api/v1/music/tracks?limit=&offset=&source=", "Songs, by title, optionally limited to one library"),
    ("GET", "/api/v1/music/search?q=&source=", "Search albums, artists, songs, recordings and streams (prefix, accent-insensitive); source limits music hits"),
    ("GET", "/api/v1/music/takes", "Recordings collection: takes made on this unit"),
    ("GET", "/api/v1/music/streams", "Internet radio and other URL streams"),
    ("POST", "/api/v1/music/streams", "{name, url} add a stream to the console's list"),
    ("DELETE", "/api/v1/music/streams/{id}", "Remove a stream from the console's list"),
    ("GET", "/api/v1/music/art/{key}?size=300|600", "Cover art thumbnail (JPEG)"),
    ("GET", "/api/v1/music/playlists", "Playlists"),
    ("POST", "/api/v1/music/playlists", "{name} create a playlist"),
    ("GET", "/api/v1/music/playlists/{id}", "A playlist and its items"),
    ("PUT", "/api/v1/music/playlists/{id}", "{name} rename"),
    ("DELETE", "/api/v1/music/playlists/{id}", "Delete a playlist"),
    ("POST", "/api/v1/music/playlists/{id}/items", "{items:[{kind: track|take|url|album, id, title?}]} append"),
    ("DELETE", "/api/v1/music/playlists/{id}/items/{pos}", "Remove one item"),
    ("POST", "/api/v1/music/playlists/{id}/move", "{from, to} reorder"),
    ("POST", "/api/v1/music/play", "{kind: album|artist|track|tracks|take|stream|playlist|url, id|ids, start?, mode?: replace|next|append, shuffle?}"),
    ("GET", "/api/v1/music/queue", "The play queue"),
    ("DELETE", "/api/v1/music/queue", "Clear the queue"),
    ("DELETE", "/api/v1/music/queue/{pos}", "Remove one queue entry"),
    ("POST", "/api/v1/music/queue/{pos}/play", "Jump to a queue entry"),
    ("POST", "/api/v1/music/queue/move", "{from, to} reorder the queue"),
    ("POST", "/api/v1/music/control", "{action: toggle|play|pause|stop|next|prev|seek|volume|repeat|random, value?}"),
    ("GET", "/api/v1/music/outputs", "Where music plays: every audio output (DAC, USB, AirPlay, ...) with channels, chosen/used/active, and sound cards PipeWire has not set up"),
    ("PUT", "/api/v1/music/outputs", "{outputs:[sink node.name, ...]} route music to these outputs (empty = the DAC); never moves the synth"),
    ("PUT", "/api/v1/music/outputs/volume", "{name, volume 0..1} one output's own level (an AirPlay speaker's volume; not the DAC, whose control is the player volume)"),
    ("POST", "/api/v1/music/outputs/reconnect", "{name} reopen one AirPlay speaker's session (suspend and resume its sink; volumes unchanged; rate limited)"),
    ("GET", "/api/v1/audio/pipewire", "PipeWire nodes (state, rate, quantum, errors), AirPlay sessions (streaming, connecting, idle, stalled, error; stereo pair role), audio service states"),
    ("DELETE", "/api/v1/music/takes/{id}", "Move a recording to the trash of its recordings folder (restorable; never published music)"),
    ("GET", "/api/v1/music/trash", "Recordings in the trash"),
    ("POST", "/api/v1/music/trash/{id}/restore", "Put a trashed recording back"),
    ("DELETE", "/api/v1/music/trash/{id}", "{confirm:\"delete\"} delete one trashed recording for good"),
    ("POST", "/api/v1/music/trash/empty", "{confirm:\"delete\"} empty the recordings trash for good"),
    ("GET", "/api/v1/music/libraries", "Configured library roots, discovery hints (addresses are hints; identity is library.yaml id), cache and outbox"),
    ("POST", "/api/v1/music/libraries", "{kind, host?, share?, path?, subpath?, name?, username?, password?} add a source; SMB password is POSTed once and written by the helper (never stored in sources.toml or returned)"),
    ("POST", "/api/v1/music/libraries/test", "Test a folder or an SMB connection (temp read-only mount, list, unmount). Password is not saved or returned."),
    ("GET", "/api/v1/music/libraries/{id}", "One library's connectivity and counts"),
    ("PATCH", "/api/v1/music/libraries/{id}", "Edit name, host, share, path, format, or replace credentials"),
    ("DELETE", "/api/v1/music/libraries/{id}", "{confirm: remove, delete_local?} remove a library; local cache copies are kept unless delete_local"),
    ("POST", "/api/v1/music/libraries/{id}/disconnect", "Unmount and leave the source disabled; credentials stay"),
    ("POST", "/api/v1/music/libraries/{id}/reconnect", "Enable, remount, and rescan"),
    ("POST", "/api/v1/music/libraries/{id}/rescan", "Rescan this library (runs the shared scanner)"),
    ("GET", "/api/v1/music/libraries/{id}/albums", "Albums in this library"),
    ("GET", "/api/v1/music/compare", "Compare two libraries (a, b): only-in-A, only-in-B, both, differ"),
    ("POST", "/api/v1/music/compare/extract", "Queue a copy of selected albums to the local cache; never writes a master library"),
    ("POST", "/api/v1/music/compare/merge", "Write a merge proposal to the outbox; never writes a master library"),
    ("GET", "/api/v1/music/jobs", "File-management job queue"),
    ("POST", "/api/v1/music/jobs", "{kind: copy|verify|uncache|pin|unpin, album_id}"),
    ("POST", "/api/v1/music/jobs/{id}/cancel", "Cancel a queued or running job"),
    ("GET", "/api/v1/music/discover", "Browse _tbase-library._tcp and _smb._tcp plus local USB mounts; cache addresses as hints only; nothing is mounted or added"),
    ("GET", "/api/v1/music/cache", "Cache budget, used bytes, and the initial estimate from free space"),
    ("PUT", "/api/v1/music/cache", "{budget_bytes} set the cache budget (console setting)"),
    ("POST", "/api/v1/music/cache/evict", "LRU-evict unpinned cache copies until the budget is met"),
    ("POST", "/api/v1/music/albums/{id}/unmerge", "Split an album that was matched by title; remembered on this unit"),
    ("POST", "/api/v1/music/albums/{id}/copy", "Copy this album to the local cache with sha256 verify; prefer the local copy afterwards"),
    ("POST", "/api/v1/music/albums/{id}/pin", "Pin cached copies of this album so LRU will not evict them"),
    ("DELETE", "/api/v1/music/albums/{id}/pin", "Unpin this album"),
    ("GET", "/api/v1/music/outbox", "Edits-back proposal bundles"),
    ("POST", "/api/v1/music/outbox", "{notes?, playlist_id?} write a proposal bundle (annotations, reports, optional playlist yaml + m3u8)"),
];

pub struct ScanState {
    pub running: bool,
    pub started: i64,
    pub finished: i64,
    pub last: Option<ScanReport>,
    pub error: String,
    pub ctl: Option<Arc<ScanCtl>>,
}

pub struct Music {
    pub db_path: PathBuf,
    pub sources_path: PathBuf,
    pub streams_path: PathBuf,
    pub art: ArtCache,
    pub ix: Mutex<Index>,
    mpd: Mutex<Option<Client>>,
    pub scan: Mutex<ScanState>,
    /// Last automatic player recovery (time, what), shown on the Music page.
    pub recovered: Mutex<Value>,
    /// Last successful player snapshot, used so a brief MPD stall is not shown as "not reachable".
    last_player: Mutex<Option<(std::time::Instant, Value)>>,
    /// Set when start_scan is called while a scan is already running; the
    /// current scan is followed by another pass so a newly added library is not skipped.
    pub pending_rescan: AtomicBool,
    app: Arc<App>,
}

static MUSIC: OnceLock<Arc<Music>> = OnceLock::new();

fn svc() -> Result<Arc<Music>, String> {
    MUSIC
        .get()
        .cloned()
        .ok_or_else(|| "music library not started".to_string())
}

fn state_home() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::paths::home().join(".local/state"))
}
fn cache_home() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::paths::home().join(".cache"))
}

/// Default MPD socket (same path the tbase-mpd unit binds).
pub fn mpd_socket() -> PathBuf {
    state_home().join("trillium-base/mpd/socket")
}

/// Open the index and start the first scan a little after boot. Never fails startup:
/// on error the Music page shows what went wrong.
pub fn init(app: Arc<App>) {
    // tbased.service sets MPD_HOST; when run by hand, use the unit's socket path.
    if std::env::var_os("MPD_HOST").is_none() {
        std::env::set_var("MPD_HOST", mpd_socket());
    }
    let cfg = app.paths.config.join("music");
    let db_path = state_home().join("trillium-base/music/library.sqlite");
    let ix = match Index::open(&db_path) {
        Ok(ix) => ix,
        Err(e) => {
            app.event(
                "error",
                format!("music library: {e}; using a temporary index"),
            );
            match Index::open_memory() {
                Ok(i) => i,
                Err(_) => return,
            }
        }
    };
    let m = Arc::new(Music {
        db_path,
        sources_path: cfg.join("sources.toml"),
        streams_path: cfg.join("streams.m3u"),
        art: ArtCache::new(cache_home().join("trillium-base/music-art")),
        ix: Mutex::new(ix),
        mpd: Mutex::new(None),
        scan: Mutex::new(ScanState {
            running: false,
            started: 0,
            finished: 0,
            last: None,
            error: String::new(),
            ctl: None,
        }),
        recovered: Mutex::new(Value::Null),
        last_player: Mutex::new(None),
        pending_rescan: AtomicBool::new(false),
        app: app.clone(),
    });
    let _ = MUSIC.set(m.clone());
    crate::music_out::init(app.clone());
    crate::raop::init(app.clone());
    spawn_watchdog(m.clone());
    crate::bitperfect::start(app.clone());
    spawn_push(m.clone());
    std::thread::Builder::new()
        .name("music-watch".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(15));
            let mut cat = tbase_music::librarian::CatalogWatch::default();
            cat.mark_scanned(catalog_stamp(&m));
            start_scan(&m);
            let mut last_rec = recordings_mtime(&m);
            let mut tick = 0u32;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(20));
                tick = tick.wrapping_add(1);
                // The shelf's catalog is rewritten when a filing run publishes; nothing else
                // tells the index that albums were added, so rescan when it changes (checked
                // once a minute, and only after the change has held still for a check).
                if tick % 3 == 0 && cat.check(catalog_stamp(&m)) {
                    m.app
                        .event("info", "music: library catalog changed, rescanning");
                    start_scan(&m);
                }
                // A new take shows up in Recordings without a manual rescan.
                let r = recordings_mtime(&m);
                if r != last_rec && !m.app.recorder.is_recording() {
                    last_rec = r;
                    start_scan(&m);
                }
                muslib::auto_reconnect(&m);
                // Hold the volume cap even if another MPD client raised it.
                let _ = m.with_mpd(|c| {
                    let st = c.status()?;
                    if st.volume.map(|v| v > MAX_VOLUME).unwrap_or(false) {
                        c.simple(&format!("setvol {MAX_VOLUME}"))?;
                    }
                    Ok(())
                });
            }
        })
        .ok();
}

/// Newest catalog stamp across the enabled library sources that are reachable. A share that
/// is not mounted is skipped, so checking never triggers a mount or waits on a dead network.
fn catalog_stamp(m: &Music) -> i64 {
    let Ok(srcs) = m.sources() else { return 0 };
    srcs.source
        .iter()
        .filter(|c| c.enabled && c.is_library_kind())
        .filter(|c| c.kind != "smb" || smb::is_mounted(&c.abs_path()))
        .map(|c| tbase_music::librarian::catalog_stamp(&c.library_root()))
        .max()
        .unwrap_or(0)
}

fn recordings_mtime(m: &Music) -> i64 {
    let d = m.app.recordings_dir();
    std::fs::metadata(&d)
        .and_then(|md| md.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Music {
    pub fn sources(&self) -> Result<Sources, String> {
        let rec = self.app.settings().recording.location.clone();
        let mut s = Sources::load_or_default(&self.sources_path, &rec)?;
        // The console's own stream list is always a source.
        if !s.source.iter().any(|x| x.kind == "urls") {
            s.source.extend(
                Sources::defaults(&rec)
                    .source
                    .into_iter()
                    .filter(|x| x.kind == "urls"),
            );
        }
        for x in s.source.iter_mut().filter(|x| x.id == "radio") {
            x.path = self.streams_path.to_string_lossy().to_string();
        }
        Ok(s)
    }

    /// Run `f` on the MPD connection, reconnecting once if the socket went away.
    fn with_mpd<T>(
        &self,
        mut f: impl FnMut(&mut Client) -> zpod_mpd::Result<T>,
    ) -> Result<T, String> {
        let mut g = self.mpd.lock().unwrap();
        for attempt in 0..3 {
            if g.is_none() {
                if std::env::var_os("MPD_HOST").is_none() {
                    return Err(
                        "player not configured (MPD_HOST unset; reinstall the console)".into(),
                    );
                }
                // Do not call blocking connect() while MPD's accept queue is full: that wait
                // has no timeout and would hold this mutex (and every music API call) forever.
                if let Err(e) = crate::mpd_io::wait_connectable(
                    &mpd_socket(),
                    std::time::Duration::from_millis(800),
                ) {
                    if attempt < 2 && crate::mpd_io::is_transient_io(e.kind()) {
                        continue;
                    }
                    return Err(if crate::mpd_io::is_transient_io(e.kind()) {
                        "player is busy".into()
                    } else {
                        format!("player (MPD) not reachable: {e}")
                    });
                }
                let mut c = match Client::connect_default() {
                    Ok(c) => c,
                    Err(e) => {
                        if attempt < 2 && crate::mpd_io::is_transient(&e) {
                            continue;
                        }
                        return Err(if crate::mpd_io::is_transient(&e) {
                            "player is busy".into()
                        } else {
                            format!("player (MPD) not reachable: {e}")
                        });
                    }
                };
                // First contact: never start above the cap; a fresh player starts at the default.
                if let Ok(st) = c.status() {
                    if st.volume.map(|v| v > MAX_VOLUME).unwrap_or(false) {
                        let _ = c.simple(&format!("setvol {DEFAULT_VOLUME}"));
                    }
                }
                let _ = c.simple("replay_gain_mode off");
                *g = Some(c);
            }
            match f(g.as_mut().unwrap()) {
                Ok(v) => return Ok(v),
                Err(zpod_mpd::Error::Ack(a)) => return Err(ack_text(&a)),
                Err(e) => {
                    *g = None;
                    if attempt < 2 && crate::mpd_io::is_transient(&e) {
                        continue;
                    }
                    return Err(if crate::mpd_io::is_transient(&e) {
                        "player is busy".into()
                    } else {
                        format!("player: {e}")
                    });
                }
            }
        }
        Err("player is busy".into())
    }
}

/// Pause (true) a playing player, or resume (false). Returns whether it was playing.
/// Uses the shared MPD connection so a move between outputs does not open a second
/// socket (and cannot fill MPD's small listen backlog).
/// The title of what the player is on now (a song, a station), for a take's card.
pub fn now_title() -> Option<String> {
    let m = svc().ok()?;
    let p = player_json(&m);
    let t = p["current"]["title"].as_str().unwrap_or("").to_string();
    let sub = p["current"]["subtitle"].as_str().unwrap_or("");
    (!t.is_empty()).then(|| {
        if sub.is_empty() || sub == "Internet radio" {
            t.clone()
        } else {
            format!("{t} — {sub}")
        }
    })
}

/// (state, the current item is a stream such as radio, title) of the player, for the fabric.
pub fn now_brief() -> Option<(String, bool, String)> {
    let m = svc().ok()?;
    let p = player_json(&m);
    Some((
        p["state"].as_str().unwrap_or("").to_string(),
        p["current"]["stream"].as_bool().unwrap_or(false),
        p["current"]["title"].as_str().unwrap_or("").to_string(),
    ))
}

/// (state, volume, decoder rate) of the player, for the bit-perfect controller.
pub fn player_brief() -> Option<(String, i64, u32)> {
    let m = svc().ok()?;
    let st = m.with_mpd(|c| c.cmd("status")).ok()?;
    let state = field(&st, "state").unwrap_or("").to_string();
    let vol = field(&st, "volume")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(-1);
    note_player_volume(vol);
    let rate = field(&st, "audio")
        .and_then(|a| a.split(':').next())
        .and_then(|r| r.parse::<u32>().ok())
        .unwrap_or(0);
    Some((state, vol, rate))
}

/// Restart the player process without starting playback (it is stopped or paused; MPD
/// restores the queue, position, volume and pause state from its state file).
pub fn restart_player_quiet(why: &str) {
    let Ok(m) = svc() else { return };
    if !player_installed() {
        return;
    }
    let mut g = m.mpd.lock().unwrap();
    let ok = std::process::Command::new("systemctl")
        .args(["--user", "restart", "tbase-mpd.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    *g = None;
    drop(g);
    std::thread::sleep(std::time::Duration::from_secs(2));
    m.app.event(
        "info",
        format!(
            "player restarted {why}{}",
            if ok { "" } else { " (restart failed)" }
        ),
    );
}

pub fn pause_player(on: bool) -> bool {
    let Ok(m) = svc() else { return false };
    m.with_mpd(|c| {
        if on {
            match c.status() {
                Ok(st) if st.state == "play" => c.simple("pause 1").map(|_| true),
                _ => Ok(false),
            }
        } else {
            c.simple("pause 0").map(|_| true)
        }
    })
    .unwrap_or(false)
}

fn ack_text(a: &str) -> String {
    // "ACK [50@0] {add} No such directory" -> "add: No such directory"
    let cmd = a
        .split('{')
        .nth(1)
        .and_then(|r| r.split('}').next())
        .unwrap_or("");
    let msg = a.rsplit('}').next().unwrap_or(a).trim();
    if cmd.is_empty() {
        msg.to_string()
    } else {
        format!("player {cmd}: {msg}")
    }
}

pub fn start_scan(m: &Arc<Music>) -> bool {
    {
        let mut s = m.scan.lock().unwrap();
        if s.running {
            m.pending_rescan.store(true, Ordering::SeqCst);
            return false;
        }
        s.running = true;
        s.started = tbase_music::now_unix();
        s.error.clear();
        m.pending_rescan.store(false, Ordering::SeqCst);
    }
    let m2 = m.clone();
    let spawned = std::thread::Builder::new()
        .name("music-scan".into())
        .spawn(move || {
            // Background priority: the synth has CPU 3 to itself; this stays on 0-2 (inherited)
            // and yields to everything else there.
            unsafe {
                let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
                libc::setpriority(libc::PRIO_PROCESS, tid, 15);
            }
            let app = m2.app.clone();
            let ctl = Arc::new(ScanCtl {
                pause: Some(Box::new(move || app.recorder.is_recording())),
                ..Default::default()
            });
            m2.scan.lock().unwrap().ctl = Some(ctl.clone());
            let res = (|| -> Result<ScanReport, String> {
                let srcs = m2.sources()?;
                let ix = Index::open(&m2.db_path)?;
                tbase_music::scan(&ix, &srcs.source, &m2.art, &ctl)
            })();
            let mut s = m2.scan.lock().unwrap();
            s.running = false;
            s.finished = tbase_music::now_unix();
            s.ctl = None;
            match res {
                Ok(r) => {
                    m2.app.event(
                        "info",
                        format!(
                            "music scan: {} albums, {} songs, {} recordings, {} streams in {:.1} s",
                            r.albums, r.tracks, r.takes, r.streams, r.seconds
                        ),
                    );
                    s.last = Some(r);
                    drop(s);
                    let _ = muslib::sync_sources_from_index(&m2);
                }
                Err(e) if e == "scan cancelled" => {
                    m2.app.event("info", "music scan cancelled");
                    s.error.clear();
                    drop(s);
                }
                Err(e) => {
                    m2.app.event("warn", format!("music scan: {e}"));
                    s.error = e;
                    drop(s);
                }
            }
            if m2.pending_rescan.swap(false, Ordering::SeqCst) {
                start_scan(&m2);
            }
        });
    if spawned.is_err() {
        m.scan.lock().unwrap().running = false;
        return false;
    }
    true
}

/// Rebuild releases from holdings already in the index (used after an Unmerge).
fn start_reindex(m: &Arc<Music>) -> bool {
    {
        let mut s = m.scan.lock().unwrap();
        if s.running {
            m.pending_rescan.store(true, Ordering::SeqCst);
            return false;
        }
        s.running = true;
        s.started = tbase_music::now_unix();
        s.error.clear();
        m.pending_rescan.store(false, Ordering::SeqCst);
    }
    let m2 = m.clone();
    let spawned = std::thread::Builder::new()
        .name("music-reindex".into())
        .spawn(move || {
            unsafe {
                let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
                libc::setpriority(libc::PRIO_PROCESS, tid, 15);
            }
            let app = m2.app.clone();
            let ctl = Arc::new(ScanCtl {
                pause: Some(Box::new(move || app.recorder.is_recording())),
                ..Default::default()
            });
            ctl.started
                .store(m2.scan.lock().unwrap().started as u64, Ordering::Relaxed);
            m2.scan.lock().unwrap().ctl = Some(ctl.clone());
            let res = (|| -> Result<ScanReport, String> {
                let srcs = m2.sources()?;
                let ix = Index::open(&m2.db_path)?;
                reindex(&ix, &srcs.source, &m2.art, &ctl)
            })();
            let mut s = m2.scan.lock().unwrap();
            s.running = false;
            s.finished = tbase_music::now_unix();
            s.ctl = None;
            match res {
                Ok(r) => {
                    m2.app.event(
                        "info",
                        format!(
                            "music reindex: {} albums, {} songs in {:.1} s",
                            r.albums, r.tracks, r.seconds
                        ),
                    );
                    s.last = Some(r);
                    drop(s);
                    let _ = muslib::sync_sources_from_index(&m2);
                }
                Err(e) => {
                    m2.app.event("warn", format!("music reindex: {e}"));
                    s.error = e;
                    drop(s);
                }
            }
            if m2.pending_rescan.swap(false, Ordering::SeqCst) {
                start_scan(&m2);
            }
        });
    if spawned.is_err() {
        m.scan.lock().unwrap().running = false;
        return false;
    }
    true
}

// ---- HTTP -------------------------------------------------------------------------------------

type R = Result<Json<Value>, (StatusCode, Json<Value>)>;
type S = State<Arc<App>>;

fn bad(e: impl ToString) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": e.to_string() })),
    )
}

/// Run blocking work (SQLite, MPD socket) off the async workers.
async fn blk(f: impl FnOnce(&Arc<Music>) -> Result<Value, String> + Send + 'static) -> R {
    let m = svc().map_err(bad)?;
    match tokio::task::spawn_blocking(move || f(&m)).await {
        Ok(Ok(v)) => Ok(Json(v)),
        Ok(Err(e)) if e.starts_with("not found") => {
            Err((StatusCode::NOT_FOUND, Json(json!({ "error": e }))))
        }
        Ok(Err(e)) => Err(bad(e)),
        Err(e) => Err(bad(e)),
    }
}

fn js<T: serde::Serialize>(v: T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/music/status", get(status))
        .route("/music/sources", get(sources_get).put(sources_put))
        .route("/music/scan", post(scan))
        .route("/music/scan/cancel", post(scan_cancel))
        .route("/music/scan/issues", get(scan_issues))
        .route("/music/albums", get(albums))
        .route("/music/albums/{id}", get(album))
        .route("/music/albums/{id}/unmerge", post(album_unmerge))
        .route("/music/artists", get(artists))
        .route("/music/artists/{id}", get(artist))
        .route("/music/tracks", get(tracks))
        .route("/music/search", get(search))
        .route("/music/takes", get(takes))
        .route("/music/streams", get(streams).post(stream_add))
        .route("/music/streams/{id}", delete(stream_del))
        .route("/music/art/{key}", get(art))
        .route("/music/playlists", get(playlists).post(playlist_new))
        .route(
            "/music/playlists/{id}",
            get(playlist_get).put(playlist_put).delete(playlist_del),
        )
        .route("/music/playlists/{id}/items", post(playlist_add))
        .route("/music/playlists/{id}/items/{pos}", delete(playlist_rm))
        .route("/music/playlists/{id}/move", post(playlist_move))
        .route("/music/play", post(play))
        .route("/music/queue", get(queue).delete(queue_clear))
        .route("/music/queue/move", post(queue_move))
        .route("/music/queue/{pos}", delete(queue_rm))
        .route("/music/queue/{pos}/play", post(queue_play))
        .route("/music/control", post(control))
        .route("/music/outputs", get(outputs_get).put(outputs_put))
        .route("/music/outputs/volume", put(outputs_volume))
        .route("/music/outputs/reconnect", post(outputs_reconnect))
        .route("/audio/pipewire", get(audio_pipewire))
        .route("/music/takes/{id}", delete(take_del))
        .route("/music/trash", get(trash_list))
        .route("/music/trash/empty", post(trash_empty))
        .route("/music/trash/{id}", delete(trash_purge))
        .route("/music/trash/{id}/restore", post(trash_restore))
        .route(
            "/music/libraries",
            get(muslib::libraries_get).post(muslib::libraries_add),
        )
        .route("/music/libraries/test", post(muslib::libraries_test))
        .route(
            "/music/libraries/{id}",
            get(muslib::library_get)
                .patch(muslib::library_patch)
                .delete(muslib::library_remove),
        )
        .route(
            "/music/libraries/{id}/disconnect",
            post(muslib::library_disconnect),
        )
        .route(
            "/music/libraries/{id}/reconnect",
            post(muslib::library_reconnect),
        )
        .route("/music/libraries/{id}/rescan", post(muslib::library_rescan))
        .route("/music/libraries/{id}/albums", get(muslib::library_albums))
        .route("/music/compare", get(muslib::compare_get))
        .route("/music/compare/extract", post(muslib::compare_extract))
        .route("/music/compare/merge", post(muslib::compare_merge))
        .route("/music/jobs", get(muslib::jobs_get).post(muslib::jobs_post))
        .route("/music/jobs/{id}/cancel", post(muslib::job_cancel))
        .route("/music/albums/{id}/verify", post(muslib::album_verify))
        .route("/music/albums/{id}/uncache", post(muslib::album_uncache))
        .route("/music/discover", get(discover_get))
        .route("/music/cache", get(cache_get).put(cache_put))
        .route("/music/cache/evict", post(cache_evict))
        .route("/music/albums/{id}/copy", post(album_copy))
        .route(
            "/music/albums/{id}/pin",
            post(album_pin).delete(album_unpin),
        )
        .route("/music/outbox", get(outbox_get).post(outbox_new))
}

/// MPD records: split a pair list at each "file" key.
fn records(p: &[(String, String)]) -> Vec<Vec<(String, String)>> {
    let mut out: Vec<Vec<(String, String)>> = vec![];
    for kv in p {
        if kv.0 == "file" || out.is_empty() {
            out.push(vec![]);
        }
        out.last_mut().unwrap().push(kv.clone());
    }
    out.into_iter()
        .filter(|r| r.iter().any(|(k, _)| k == "file"))
        .collect()
}

fn field<'a>(r: &'a [(String, String)], k: &str) -> Option<&'a str> {
    r.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
}

fn entry_json(m: &Music, r: &[(String, String)]) -> Value {
    // A stream may carry the unit's decoder hint (radio_state::hinted); show its own address.
    let file = crate::radio_state::strip_hint(field(r, "file").unwrap_or(""));
    let known = m.ix.lock().unwrap().lookup_uri(file).ok().flatten();
    let dur = field(r, "duration")
        .or(field(r, "Time"))
        .and_then(|v| v.parse::<f64>().ok())
        .unwrap_or(0.0);
    let pos = field(r, "Pos")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(-1);
    let id = field(r, "Id")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(-1);
    let is_stream = file.starts_with("http://") || file.starts_with("https://");
    // Streams: "Name" is the station, "Title" is the live ICY title. Both are remote text:
    // one plain line, capped, and dropped when it is not a title (tbase_music::display).
    let live = if is_stream {
        display::stream_title(field(r, "Title").unwrap_or(""))
    } else {
        String::new()
    };
    // The cover a stream announces for what is playing (an address only, fetched and kept by
    // /radio/art when radio cover art is on); never its text.
    let art_url = if is_stream {
        crate::radio::announced_art(field(r, "Title").unwrap_or("")).unwrap_or_default()
    } else {
        String::new()
    };
    // Year from the catalog, else the file's own date tag; 0 when neither has one.
    let tag_year = field(r, "OriginalDate")
        .or(field(r, "Date"))
        .and_then(|d| d.get(..4))
        .and_then(|y| y.parse::<i64>().ok())
        .filter(|y| *y > 0)
        .unwrap_or(0);
    match known {
        Some(k) => json!({
            "pos": pos, "songid": id, "kind": k.kind, "ref": k.id, "title": display::line(&k.title, display::TITLE_MAX), "subtitle": display::line(&k.subtitle, display::TITLE_MAX),
            "album_id": k.album_id.to_string(), "art": k.art, "duration": if dur > 0.0 { dur } else { k.duration }, "live": live, "stream": is_stream, "art_url": art_url,
            "url": if is_stream { file } else { "" },
            "codec": codec_label(&k.codec, k.bitrate, file), "bitrate": k.bitrate,
            "year": if k.year > 0 { k.year } else { tag_year }
        }),
        None => {
            let name = if is_stream {
                display::station_name(field(r, "Name").unwrap_or(""))
            } else {
                String::new()
            };
            let tagged = if is_stream {
                live.clone()
            } else {
                display::tag(field(r, "Title").unwrap_or(""))
            };
            let title = [name, tagged]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or_else(|| {
                    display::line(file.rsplit('/').next().unwrap_or(file), display::TITLE_MAX)
                });
            json!({
                "pos": pos, "songid": id, "kind": if is_stream { "stream" } else { "file" }, "ref": "", "title": title,
                "subtitle": if is_stream { "Internet radio".to_string() } else { display::tag(field(r, "Artist").unwrap_or("")) },
                "album_id": "0", "art": "", "duration": dur, "live": live, "stream": is_stream, "art_url": art_url,
                "url": if is_stream { file } else { "" },
                "codec": if is_stream { String::new() } else { codec_label("", 0, file) }, "bitrate": 0,
                "year": if is_stream { 0 } else { tag_year }
            })
        }
    }
}

/// Short codec name for the Now Playing line. The index stores "AAC/ALAC" for .m4a; at
/// 500 kbit/s and above it is taken as ALAC (lossless), below as AAC. Without an indexed
/// codec the file extension is used.
fn codec_label(codec: &str, bitrate: i64, file: &str) -> String {
    let c = codec.trim();
    if c.eq_ignore_ascii_case("AAC/ALAC") {
        return if bitrate >= 500 { "ALAC" } else { "AAC" }.to_string();
    }
    if !c.is_empty() {
        return c.to_string();
    }
    let ext = file
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "flac" => "FLAC",
        "mp3" => "MP3",
        "m4a" | "mp4" | "aac" => "AAC",
        "alac" => "ALAC",
        "ogg" | "oga" => "Vorbis",
        "opus" => "Opus",
        "wav" => "WAV",
        "aif" | "aiff" => "AIFF",
        "dsf" | "dff" => "DSD",
        _ => "",
    }
    .to_string()
}

static LAST_PUSH: Mutex<Option<String>> = Mutex::new(None);

/// The last music frame sent over the WebSocket (for a browser that just connected).
pub fn last_push() -> Option<String> {
    LAST_PUSH.lock().unwrap().clone()
}

/// What changes that a browser must show at once (elapsed time is counted in the browser).
fn push_key(p: &Value) -> String {
    let c = &p["current"];
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        p["connected"],
        p["state"],
        p["volume"],
        p["pos"],
        p["length"],
        p["repeat"],
        p["random"],
        p["single"],
        p["audio"],
        p["error"],
        c["ref"],
        c["songid"],
        c["live"],
        p["bit_perfect"]["active"]
    )
}

/// While a browser is connected: read the player every 0.5 s and push it when it changed
/// (and every 5 s, which also re-anchors elapsed time), so pages do not poll for it.
fn spawn_push(m: Arc<Music>) {
    std::thread::Builder::new()
        .name("music-push".into())
        .spawn(move || {
            let mut last_key = String::new();
            let mut last_sent = std::time::Instant::now();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if m.app.tx.receiver_count() == 0 {
                    last_key.clear();
                    continue;
                }
                let p = player_json(&m);
                let k = push_key(&p);
                if k != last_key || last_sent.elapsed() >= std::time::Duration::from_secs(5) {
                    let v = json!({ "t": "music", "player": p, "volume_max": MAX_VOLUME, "volume_default": DEFAULT_VOLUME });
                    *LAST_PUSH.lock().unwrap() = Some(v.to_string());
                    m.app.broadcast(&v);
                    last_key = k;
                    last_sent = std::time::Instant::now();
                }
            }
        })
        .ok();
}

fn player_json(m: &Music) -> Value {
    let res = m.with_mpd(|c| {
        let st = c.cmd("status")?;
        let cur = c.cmd("currentsong")?;
        Ok((st, cur, c.version.clone()))
    });
    match res {
        Ok((st, cur, version)) => {
            let s = zpod_mpd::Status::from_pairs(&st);
            let audio = field(&st, "audio").unwrap_or("").to_string(); // "44100:16:2" or "44100:f:2"
            let rate: u32 = audio
                .split(':')
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let current = records(&cur)
                .first()
                .map(|r| entry_json(m, r))
                .unwrap_or(Value::Null);
            let vol = s.volume.map(|v| v as i64).unwrap_or(-1);
            note_player_volume(vol);
            let bp = crate::bitperfect::json();
            let bp_native = bp["mode"].as_bool() == Some(true)
                && !bp["reason"].as_str().unwrap_or("").starts_with("waiting");
            let path = if rate == 0 {
                String::new()
            } else if bp["active"].as_bool() == Some(true) {
                format!(
                    "{} → DAC at {} kHz unchanged (bit-perfect mode)",
                    audio,
                    rate as f64 / 1000.0
                )
            } else if bp_native && rate != GRAPH_RATE {
                format!(
                    "{} → resampled to {} kHz by PipeWire (bit-perfect mode waits: {})",
                    audio,
                    GRAPH_RATE / 1000,
                    bp["reason"].as_str().unwrap_or("")
                )
            } else if rate == GRAPH_RATE && vol == 100 {
                format!(
                    "{} → PipeWire {} kHz float (unchanged)",
                    audio,
                    GRAPH_RATE / 1000
                )
            } else if rate == GRAPH_RATE {
                format!(
                    "{} → PipeWire {} kHz float (player volume {vol}%)",
                    audio,
                    GRAPH_RATE / 1000
                )
            } else {
                format!(
                    "{} → resampled to {} kHz by the player (soxr), the synth's rate",
                    audio,
                    GRAPH_RATE / 1000
                )
            };
            let snap = json!({
                "connected": true, "version": version, "state": s.state, "volume": vol,
                "repeat": s.repeat, "random": s.random, "single": s.single,
                "pos": s.song.map(|v| v as i64).unwrap_or(-1), "length": s.playlist_len,
                "elapsed": s.elapsed, "duration": s.duration, "error": s.error,
                "bitrate": field(&st, "bitrate").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0),
                "audio": audio, "output_path": path, "current": current,
                "bit_perfect": bp,
            });
            *m.last_player.lock().unwrap() = Some((std::time::Instant::now(), snap.clone()));
            snap
        }
        Err(e) => {
            // A brief stall (EAGAIN while MPD is not accepting, a timed-out command) is not
            // "the player is gone": keep the last good snapshot so the console does not flash
            // an error while music is still playing.
            if let Some((t, snap)) = m.last_player.lock().unwrap().clone() {
                if t.elapsed() < std::time::Duration::from_secs(8) {
                    return snap;
                }
            }
            let down = e.contains("not reachable") && !e.contains("busy");
            json!({ "connected": false, "error": if down { e } else { "player is busy".into() }, "state": "stop", "volume": -1 })
        }
    }
}

async fn status() -> R {
    blk(|m| {
        let stats = m.ix.lock().unwrap().stats()?;
        let sc = m.scan.lock().unwrap();
        let now = tbase_music::now_unix();
        let files = sc.ctl.as_ref().map(|c| c.files_seen.load(Ordering::Relaxed)).unwrap_or(0);
        let files_total = sc.ctl.as_ref().map(|c| c.files_total.load(Ordering::Relaxed)).unwrap_or(0);
        let last_progress = sc
            .ctl
            .as_ref()
            .map(|c| c.last_progress.load(Ordering::Relaxed) as i64)
            .unwrap_or(0);
        let elapsed = if sc.running && sc.started > 0 { (now - sc.started).max(1) } else { 0 };
        let rate = if elapsed > 0 { ((files as f64 / elapsed as f64) * 10.0).round() / 10.0 } else { 0.0 };
        let stalled_for = if sc.running && last_progress > 0 { now - last_progress } else { 0 };
        let phase = sc.ctl.as_ref().and_then(|c| c.phase.lock().ok().map(|p| p.clone())).unwrap_or_default();
        // Rebuild can take a minute or two with no file-count change; do not flash STALLED then.
        let stall_after = if phase.contains("building") { 180 } else { 30 };
        let scan = json!({
            "running": sc.running, "started": sc.started, "finished": sc.finished, "error": sc.error,
            "files": files,
            "files_total": files_total,
            "albums_found": sc.ctl.as_ref().map(|c| c.albums_found.load(Ordering::Relaxed)).unwrap_or(0),
            "errors": sc.ctl.as_ref().map(|c| c.errors.load(Ordering::Relaxed)).unwrap_or(0),
            "phase": phase,
            "folder": sc.ctl.as_ref().and_then(|c| c.folder.lock().ok().map(|p| p.clone())).unwrap_or_default(),
            "source_id": sc.ctl.as_ref().and_then(|c| c.source_id.lock().ok().map(|p| p.clone())).unwrap_or_default(),
            "last_progress": last_progress,
            "rate": rate,
            "stalled": stalled_for >= stall_after,
            "stalled_for": stalled_for.max(0),
            "queued": m.pending_rescan.load(Ordering::Relaxed),
            "last": sc.last.as_ref().map(js),
        });
        drop(sc);
        Ok(json!({
            "library": js(stats), "scan": scan, "player": player_json(m),
            "outputs": crate::music_out::get().map(|o| o.json()).unwrap_or(Value::Null),
            "recovered": m.recovered.lock().unwrap().clone(),
            "volume_default": DEFAULT_VOLUME, "volume_max": MAX_VOLUME, "graph_rate": GRAPH_RATE,
        }))
    })
    .await
}

async fn sources_get() -> R {
    blk(|m| {
        let s = m.sources()?;
        let st = m.ix.lock().unwrap().sources_state()?;
        let sc = m.scan.lock().unwrap();
        let scan_running = sc.running;
        let scan_id = sc
            .ctl
            .as_ref()
            .and_then(|c| c.source_id.lock().ok().map(|p| p.clone()))
            .unwrap_or_default();
        let scan_files = sc.ctl.as_ref().map(|c| c.files_seen.load(Ordering::Relaxed) as i64).unwrap_or(0);
        drop(sc);
        let list: Vec<Value> = s
            .source
            .iter()
            .map(|c| {
                let state = st.iter().find(|x| x["id"] == c.id.as_str()).cloned().unwrap_or(json!({}));
                let scanning = scan_running && scan_id == c.id;
                json!({
                    "id": c.id, "kind": c.kind, "path": c.path, "collection": c.collection, "name": c.name,
                    "optional": c.optional, "enabled": c.enabled, "read_only": c.read_only,
                    "format": c.format, "host": c.host, "share": c.share, "subpath": c.subpath, "address_hint": c.address_hint,
                    "library_id": if c.library_id.is_empty() { state["library_id"].as_str().unwrap_or("").to_string() } else { c.library_id.clone() },
                    "role": if c.role.is_empty() { state["role"].as_str().unwrap_or("").to_string() } else { c.role.clone() },
                    "credentials": if c.kind == "smb" { json!(smb::credentials_exist(&c.id)) } else { Value::Null },
                    "present": c.abs_path().exists(),
                    "state": if scanning { json!("scanning") } else { state["state"].clone() },
                    "files": if scanning { json!(scan_files) } else { state["files"].clone() },
                    "last_scan": state["last_scan"], "error": state["error"],
                })
            })
            .collect();
        Ok(json!({ "file": m.sources_path.display().to_string(), "sources": list }))
    })
    .await
}

async fn sources_put(Json(body): Json<Sources>) -> R {
    blk(move |m| {
        let mut ids = std::collections::HashSet::new();
        for s in &body.source {
            s.validate()?;
            if !ids.insert(s.id.clone()) {
                return Err(format!("duplicate source id {}", s.id));
            }
        }
        crate::paths::write_atomic(&m.sources_path, body.to_toml().as_bytes())
            .map_err(|e| e.to_string())?;
        let started = start_scan(m);
        Ok(json!({ "ok": true, "scan": started }))
    })
    .await
}

async fn scan() -> R {
    blk(|m| Ok(json!({ "ok": true, "started": start_scan(m), "queued": m.pending_rescan.load(Ordering::Relaxed) }))).await
}

/// Recovery soft reset: ask a running library scan to stop. `None` before Music has started;
/// otherwise whether a scan was running when asked.
pub fn cancel_scan() -> Option<bool> {
    let m = MUSIC.get()?;
    let s = m.scan.lock().unwrap();
    if let Some(ctl) = &s.ctl {
        ctl.cancel.store(true, Ordering::SeqCst);
    }
    Some(s.running)
}

async fn scan_cancel() -> R {
    blk(|m| {
        let s = m.scan.lock().unwrap();
        let running = s.running;
        if let Some(ctl) = &s.ctl {
            ctl.cancel.store(true, Ordering::SeqCst);
        }
        // Do not auto-start a follow-up scan after a manual cancel unless something else queued one earlier.
        Ok(json!({ "ok": true, "cancelling": running }))
    })
    .await
}

#[derive(Deserialize, Default)]
struct IssueQ {
    source: Option<String>,
    limit: Option<i64>,
}

async fn scan_issues(Query(q): Query<IssueQ>) -> R {
    blk(move |m| {
        let list =
            m.ix.lock()
                .unwrap()
                .scan_issues(q.source.as_deref(), q.limit.unwrap_or(40))?;
        Ok(json!({ "issues": list }))
    })
    .await
}

#[derive(Deserialize, Default)]
struct ListQ {
    sort: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    q: Option<String>,
    source: Option<String>,
}

fn pid(s: &str) -> Result<i64, String> {
    s.parse().map_err(|_| format!("not found: bad id {s:?}"))
}

fn etag_match(headers: &axum::http::HeaderMap, etag: &str) -> bool {
    headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|s| {
            s.split(',')
                .any(|t| t.trim().trim_start_matches("W/") == etag)
        })
        .unwrap_or(false)
}

/// JSON body with ETag (304 when unchanged) and gzip when the client asks for it.
fn json_cached(
    headers: &axum::http::HeaderMap,
    etag: String,
    body: Value,
) -> axum::response::Response {
    if etag_match(headers, &etag) {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag),
                (
                    header::CACHE_CONTROL,
                    "private, max-age=0, must-revalidate".into(),
                ),
                (header::VARY, "Accept-Encoding, Authorization".into()),
            ],
            "",
        )
            .into_response();
    }
    let raw = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let want_gzip = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').any(|t| t.trim().starts_with("gzip")))
        .unwrap_or(false);
    if want_gzip {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write;
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        if enc.write_all(&raw).is_ok() {
            if let Ok(z) = enc.finish() {
                return (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, "application/json".into()),
                        (header::CONTENT_ENCODING, "gzip".into()),
                        (header::ETAG, etag),
                        (
                            header::CACHE_CONTROL,
                            "private, max-age=0, must-revalidate".into(),
                        ),
                        (header::VARY, "Accept-Encoding, Authorization".into()),
                    ],
                    z,
                )
                    .into_response();
            }
        }
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/json".into()),
            (header::ETAG, etag),
            (
                header::CACHE_CONTROL,
                "private, max-age=0, must-revalidate".into(),
            ),
            (header::VARY, "Accept-Encoding, Authorization".into()),
        ],
        raw,
    )
        .into_response()
}

async fn albums(
    Query(q): Query<ListQ>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    let headers = headers.clone();
    let inm = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let work = tokio::task::spawn_blocking(move || -> Result<(String, Option<Value>), String> {
        let m = svc()?;
        let ix = m.ix.lock().map_err(|e| e.to_string())?;
        let sort = q.sort.as_deref().unwrap_or("artist");
        let src = q.source.as_deref();
        let rev = ix.revision()?;
        let etag = format!(
            "\"albums-{rev}-{sort}-{src}-{lim}-{off}\"",
            src = src.unwrap_or("all"),
            lim = q
                .limit
                .map(|n| n.to_string())
                .unwrap_or_else(|| "all".into()),
            off = q.offset.unwrap_or(0)
        );
        if inm.as_deref().is_some_and(|s| {
            s.split(',')
                .any(|t| t.trim().trim_start_matches("W/") == etag)
        }) {
            return Ok((etag, None));
        }
        let page = ix.albums_list(sort, src, q.limit, q.offset.unwrap_or(0))?;
        drop(ix);
        let mut body = json!({ "albums": page.albums, "total": page.total, "offset": page.offset });
        if let Some(lim) = page.limit {
            body["limit"] = json!(lim);
        }
        Ok((etag, Some(body)))
    });
    match work.await {
        Ok(Ok((etag, None))) => json_cached(&headers, etag, Value::Null), // 304 via etag_match
        Ok(Ok((etag, Some(body)))) => json_cached(&headers, etag, body),
        Ok(Err(e)) => {
            let status = if e.starts_with("not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            (status, Json(json!({ "error": e }))).into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn album(Path(id): Path<String>) -> R {
    // Take the index lock once. A `match m.ix.lock().unwrap().album(...)` keeps that
    // guard alive for the whole match, so a second lock() in the arm deadlocks the
    // process and every later Music API call (albums grid, Library panel, status).
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        match ix.album(pid(&id)?)? {
            Some((a, t)) => {
                let album = ix.with_availability(a.clone(), a.id)?;
                let mut tracks = vec![];
                for tr in t {
                    let mut v = serde_json::to_value(&tr).unwrap_or(Value::Null);
                    let av = ix.track_availability(tr.id)?;
                    if let Value::Object(ref mut m) = v {
                        if !av.is_empty() {
                            m.insert("availability".into(), json!(av));
                        }
                    }
                    tracks.push(v);
                }
                Ok(json!({ "album": album, "tracks": tracks }))
            }
            None => Err("not found: no such album".into()),
        }
    })
    .await
}

async fn album_unmerge(Path(id): Path<String>) -> R {
    blk(move |m| {
        let aid = pid(&id)?;
        let key = {
            let ix = m.ix.lock().unwrap();
            let Some((a, _)) = ix.album(aid)? else {
                return Err("not found: no such album".into());
            };
            if a.match_kind != "title" {
                return Err("this album was not matched by title".into());
            }
            let key = ix
                .title_key_for_release(aid)?
                .ok_or_else(|| "not found: no such album".to_string())?;
            ix.add_unmerge_key(&key)?;
            key
        };
        let _ = key;
        let running = m.scan.lock().unwrap().running;
        if running {
            m.pending_rescan.store(true, Ordering::SeqCst);
            return Ok(json!({ "ok": true, "queued": true }));
        }
        let started = start_reindex(m);
        Ok(json!({ "ok": true, "reindex": started }))
    })
    .await
}

async fn artists(Query(q): Query<ListQ>) -> R {
    blk(move |m| {
        Ok(json!({
            "artists": m.ix.lock().unwrap().artists_for_source(q.source.as_deref())?
        }))
    })
    .await
}

async fn artist(Path(id): Path<String>) -> R {
    blk(move |m| match m.ix.lock().unwrap().artist(pid(&id)?)? {
        Some((a, al, t)) => Ok(json!({ "artist": a, "albums": al, "tracks": t })),
        None => Err("not found: no such artist".into()),
    })
    .await
}

async fn tracks(Query(q): Query<ListQ>) -> R {
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        let (tracks, total) = ix.tracks_for_source(
            q.source.as_deref(),
            q.limit.unwrap_or(500).clamp(1, 5000),
            q.offset.unwrap_or(0).max(0),
        )?;
        let ids: Vec<i64> = tracks.iter().map(|tr| tr.id).collect();
        let hints = ix.track_availability_hints(&ids)?;
        let mut list = vec![];
        for tr in tracks {
            let mut v = serde_json::to_value(&tr).unwrap_or(Value::Null);
            if let Some(av) = hints.get(&tr.id) {
                if let Value::Object(ref mut m) = v {
                    if !av.is_empty() {
                        m.insert("availability".into(), json!(av));
                    }
                }
            }
            list.push(v);
        }
        Ok(json!({ "total": total, "tracks": list }))
    })
    .await
}

async fn search(Query(q): Query<ListQ>) -> R {
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        let mut r = ix.search(
            q.q.as_deref().unwrap_or(""),
            q.limit.unwrap_or(25).clamp(1, 200),
        )?;
        if let Some(sid) = q
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all")
        {
            let allowed: std::collections::HashSet<i64> = ix
                .albums_for_source("title", Some(sid))?
                .into_iter()
                .map(|a| a.id)
                .collect();
            r.albums.retain(|a| allowed.contains(&a.id));
            r.tracks.retain(|t| allowed.contains(&t.album_id));
            let artists: std::collections::HashSet<i64> = r
                .albums
                .iter()
                .map(|a| a.artist_id)
                .chain(r.tracks.iter().map(|t| t.artist_id))
                .collect();
            r.artists.retain(|a| artists.contains(&a.id));
        }
        Ok(js(r))
    })
    .await
}

async fn takes() -> R {
    blk(|m| Ok(json!({ "location": m.app.recordings_dir().display().to_string(), "takes": m.ix.lock().unwrap().takes()? }))).await
}

async fn streams() -> R {
    blk(|m| Ok(json!({ "file": m.streams_path.display().to_string(), "streams": m.ix.lock().unwrap().streams()? }))).await
}

#[derive(Deserialize)]
struct StreamBody {
    name: String,
    url: String,
}

fn read_streams(m: &Music) -> Vec<tbase_music::m3u::Entry> {
    std::fs::read_to_string(&m.streams_path)
        .map(|t| tbase_music::m3u::parse(&t))
        .unwrap_or_default()
}

/// Streams change rarely; rebuild synchronously so the list is current on return.
fn rescan_now(m: &Arc<Music>) -> Result<(), String> {
    let srcs = m.sources()?;
    let ix = m.ix.lock().unwrap();
    tbase_music::scan(&ix, &srcs.source, &m.art, &ScanCtl::default()).map(|_| ())
}

async fn stream_add(Json(b): Json<StreamBody>) -> R {
    blk(move |m| {
        let url = b.url.trim().to_string();
        if !tbase_music::m3u::valid_url(&url) {
            return Err("url must start with http:// or https://".into());
        }
        let name = b.name.trim();
        let name = if name.is_empty() {
            url.clone()
        } else {
            name.chars().take(120).collect()
        };
        let mut v = read_streams(m);
        if v.iter().any(|e| e.url == url) {
            return Err("that stream is already in the list".into());
        }
        v.push(tbase_music::m3u::Entry {
            name,
            url: url.clone(),
        });
        crate::paths::write_atomic(&m.streams_path, tbase_music::m3u::render(&v).as_bytes())
            .map_err(|e| e.to_string())?;
        // A stream is checked when it is first added (in the background, recorded in health).
        crate::radio_state::check_added(format!("u:{url}"), url);
        if m.scan.lock().unwrap().running {
            return Ok(json!({ "ok": true, "pending": true }));
        }
        rescan_now(m)?;
        Ok(json!({ "ok": true }))
    })
    .await
}

async fn stream_del(Path(id): Path<String>) -> R {
    blk(move |m| {
        let s =
            m.ix.lock()
                .unwrap()
                .stream(pid(&id)?)?
                .ok_or("not found: no such stream")?;
        let v: Vec<_> = read_streams(m)
            .into_iter()
            .filter(|e| e.url != s.url)
            .collect();
        crate::paths::write_atomic(&m.streams_path, tbase_music::m3u::render(&v).as_bytes())
            .map_err(|e| e.to_string())?;
        rescan_now(m)?;
        Ok(json!({ "ok": true }))
    })
    .await
}

#[derive(Deserialize)]
struct ArtQ {
    size: Option<u32>,
}

async fn art(
    Path(key): Path<String>,
    Query(q): Query<ArtQ>,
    headers: axum::http::HeaderMap,
) -> Response {
    let Ok(m) = svc() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some(p) = m.art.best(&key, q.size.unwrap_or(300)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let etag = match std::fs::metadata(&p) {
        Ok(md) => {
            let secs = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("\"{}-{secs}\"", md.len())
        }
        Err(_) => format!("\"{key}-{}\"", q.size.unwrap_or(300)),
    };
    if etag_match(&headers, &etag) {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag),
                (
                    header::CACHE_CONTROL,
                    "private, max-age=31536000, immutable".into(),
                ),
            ],
            "",
        )
            .into_response();
    }
    match tokio::task::spawn_blocking(move || std::fs::read(&p)).await {
        Ok(Ok(b)) => (
            [
                (header::CONTENT_TYPE, "image/jpeg".into()),
                (
                    header::CACHE_CONTROL,
                    "private, max-age=31536000, immutable".into(),
                ),
                (header::ETAG, etag),
            ],
            b,
        )
            .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

async fn playlists() -> R {
    blk(|m| Ok(json!({ "playlists": m.ix.lock().unwrap().playlists()? }))).await
}

async fn playlist_new(Json(b): Json<NameBody>) -> R {
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        let id = ix.playlist_create(&b.name)?;
        Ok(json!({ "ok": true, "id": id.to_string(), "playlist": ix.playlist(id)? }))
    })
    .await
}

async fn playlist_get(Path(id): Path<String>) -> R {
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        let id = pid(&id)?;
        let p = ix.playlist(id)?.ok_or("not found: no such playlist")?;
        Ok(json!({ "playlist": p, "items": ix.playlist_items(id)? }))
    })
    .await
}

async fn playlist_put(Path(id): Path<String>, Json(b): Json<NameBody>) -> R {
    blk(move |m| {
        if !m.ix.lock().unwrap().playlist_rename(pid(&id)?, &b.name)? {
            return Err("not found: no such playlist".into());
        }
        Ok(json!({ "ok": true }))
    })
    .await
}

async fn playlist_del(Path(id): Path<String>) -> R {
    blk(move |m| Ok(json!({ "ok": m.ix.lock().unwrap().playlist_delete(pid(&id)?)? }))).await
}

#[derive(Deserialize)]
struct ItemRef {
    kind: String,
    id: Value,
    #[serde(default)]
    title: String,
}
#[derive(Deserialize)]
struct ItemsBody {
    items: Vec<ItemRef>,
}

fn id_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

async fn playlist_add(Path(id): Path<String>, Json(b): Json<ItemsBody>) -> R {
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        let mut items = vec![];
        for it in &b.items {
            let rf = id_str(&it.id);
            if it.kind == "album" {
                let (_, tr) = ix.album(pid(&rf)?)?.ok_or("not found: no such album")?;
                items.extend(
                    tr.into_iter()
                        .map(|t| ("track".to_string(), t.id.to_string(), String::new())),
                );
            } else {
                items.push((it.kind.clone(), rf, it.title.clone()));
            }
        }
        let n = ix.playlist_add(pid(&id)?, &items)?;
        Ok(json!({ "ok": true, "added": n }))
    })
    .await
}

async fn playlist_rm(Path((id, pos)): Path<(String, i64)>) -> R {
    blk(move |m| Ok(json!({ "ok": m.ix.lock().unwrap().playlist_remove(pid(&id)?, pos)? }))).await
}

#[derive(Deserialize)]
struct MoveBody {
    from: i64,
    to: i64,
}

async fn playlist_move(Path(id): Path<String>, Json(b): Json<MoveBody>) -> R {
    blk(move |m| Ok(json!({ "ok": m.ix.lock().unwrap().playlist_move(pid(&id)?, b.from, b.to)? })))
        .await
}

#[derive(Deserialize)]
struct PlayBody {
    kind: String,
    #[serde(default)]
    id: Value,
    #[serde(default)]
    ids: Vec<Value>,
    #[serde(default)]
    start: usize,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    shuffle: bool,
    #[serde(default)]
    title: String,
}

fn playables(m: &Music, b: &PlayBody) -> Result<Vec<tbase_music::index::Playable>, String> {
    let ix = m.ix.lock().unwrap();
    let rf = id_str(&b.id);
    let v = match b.kind.as_str() {
        "album" => ix.album_playables(pid(&rf)?)?,
        "artist" => ix.artist_playables(pid(&rf)?)?,
        "playlist" => ix.playlist_playables(pid(&rf)?)?,
        "track" => ix.track_playable(pid(&rf)?)?.into_iter().collect(),
        "tracks" => {
            let mut v = vec![];
            for i in &b.ids {
                if let Some(p) = ix.track_playable(pid(&id_str(i))?)? {
                    v.push(p);
                }
            }
            v
        }
        "take" => ix.take_playable(&rf)?.into_iter().collect(),
        "takes" => {
            let mut v = vec![];
            for i in &b.ids {
                if let Some(p) = ix.take_playable(&id_str(i))? {
                    v.push(p);
                }
            }
            v
        }
        "stream" => ix.stream_playable(pid(&rf)?)?.into_iter().collect(),
        "url" => {
            if !tbase_music::m3u::valid_url(&rf) {
                return Err("url must start with http:// or https://".into());
            }
            vec![tbase_music::index::Playable {
                kind: "stream".into(),
                title: b.title.clone(),
                uri: rf.clone(),
                ..Default::default()
            }]
        }
        k => return Err(format!("unknown kind {k:?}")),
    };
    if v.is_empty() {
        return Err("not found: nothing to play".into());
    }
    Ok(v)
}

/// Volume before sound: never start a play above the cap.
fn guard_volume(c: &mut Client) -> zpod_mpd::Result<()> {
    let st = c.status()?;
    match st.volume {
        Some(v) if v <= MAX_VOLUME => Ok(()),
        _ => c.simple(&format!("setvol {DEFAULT_VOLUME}")).or(Ok(())),
    }
}

/// The player volume (0..100) as last read from MPD, or -1 if unknown. It is the one master
/// volume of every player source: Spoken follows it too (see `spoken.rs`).
static PLAYER_VOL: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);

pub fn note_player_volume(v: i64) {
    if (0..=100).contains(&v) {
        PLAYER_VOL.store(v, Ordering::Relaxed);
    }
}

/// The master volume of the player sources (0..100), from the last status read, else read now.
pub fn player_volume() -> Option<u32> {
    let v = PLAYER_VOL.load(Ordering::Relaxed);
    if v >= 0 {
        return Some(v as u32);
    }
    let v = player_brief().map(|b| b.1).unwrap_or(-1);
    note_player_volume(v);
    (v >= 0).then_some(v as u32)
}

/// Set the master volume of the player sources (MPD software volume) and tell Spoken.
pub fn set_player_volume(v: u32) -> Result<(), String> {
    let v = v.min(MAX_VOLUME as u32);
    let m = svc().map_err(|e| format!("{e:?}"))?;
    m.with_mpd(|c| c.simple(&format!("setvol {v}")))
        .map_err(|e| e.to_string())?;
    note_player_volume(v as i64);
    crate::spoken::follow_master();
    Ok(())
}

/// Bumped by every play or transport command, so a play check started earlier knows the user
/// has since done something (and gives no verdict).
static CTL_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn bump_ctl() -> u64 {
    CTL_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}

/// The verdict on a stream a few seconds after Play. None: no verdict (the user moved on,
/// paused, or it is still starting). `state`, the current file, elapsed seconds, MPD's error.
pub fn play_verdict(
    uri: &str,
    state: &str,
    cur: Option<&str>,
    elapsed: f64,
    error: &str,
    waited_s: u64,
) -> Option<Result<(), String>> {
    if cur.is_some_and(|c| c != uri) {
        return None;
    }
    if !error.is_empty() {
        return Some(Err(format!("the player could not play it: {error}")));
    }
    match state {
        "play" if elapsed >= 1.5 => Some(Ok(())),
        "play" if waited_s >= 15 => Some(Err("no audio arrived within 15 s".into())),
        "play" => None,
        "stop" => Some(Err("the player stopped by itself right after starting it (the stream sent no audio it could decode)".into())),
        _ => None,
    }
}

/// After Play on a stream: watch it for up to ~15 s and keep the outcome on the station, so a
/// station that does not play says so on its card at once.
fn verify_stream(m: Arc<Music>, uri: String, gen: u64) {
    std::thread::Builder::new()
        .name("play-check".into())
        .spawn(move || {
            for waited in [4u64, 8, 15] {
                std::thread::sleep(
                    // Checks at 4, 8 and 15 s after start: sleep the gap to the next one.
                    std::time::Duration::from_secs(if waited == 15 { 7 } else { 4 }),
                );
                if CTL_GEN.load(std::sync::atomic::Ordering::SeqCst) != gen {
                    return;
                }
                let Ok((st, cur)) = m.with_mpd(|c| Ok((c.cmd("status")?, c.cmd("currentsong")?)))
                else {
                    continue;
                };
                let state = field(&st, "state").unwrap_or("").to_string();
                let elapsed = field(&st, "elapsed")
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(0.0);
                let error = field(&st, "error").unwrap_or("").to_string();
                let file = field(&cur, "file").map(str::to_string);
                match play_verdict(&uri, &state, file.as_deref(), elapsed, &error, waited) {
                    None if state == "play" || state.is_empty() => continue,
                    None => return,
                    Some(Ok(())) => {
                        crate::radio_state::note_play(&uri, true, "");
                        return;
                    }
                    Some(Err(why)) => {
                        let url = crate::radio_state::strip_hint(&uri).to_string();
                        crate::radio_state::note_play(&url, false, &why);
                        m.app
                            .event("warn", format!("radio: {url} would not play: {why}"));
                        return;
                    }
                }
            }
        })
        .ok();
}

/// Whether a `/music/play` mode starts audible playback (a replace) rather than only
/// queueing (append, next), which never takes the speakers.
pub fn queue_mode_starts_playback(mode: &str) -> bool {
    !matches!(mode, "append" | "next")
}

async fn play(Json(b): Json<PlayBody>) -> R {
    blk(move |m| {
        if queue_mode_starts_playback(&b.mode) {
            crate::playback::claim(crate::playback::Kind::Music, "");
        }
        let gen = bump_ctl();
        let mut items = playables(m, &b)?;
        // A stream whose address suffix names another format gets a decoder hint.
        for p in items.iter_mut().filter(|p| p.kind == "stream") {
            p.uri = crate::radio_state::play_uri(&p.uri);
        }
        let uris: Vec<String> = items.iter().map(|p| p.uri.clone()).collect();
        let start = b.start.min(uris.len().saturating_sub(1));
        let mode = if b.mode.is_empty() {
            "replace"
        } else {
            b.mode.as_str()
        };
        m.with_mpd(|c| {
            guard_volume(c)?;
            match mode {
                "append" => c.add_uris(&uris),
                "next" => {
                    let st = c.status()?;
                    if st.song.is_none() {
                        return c.add_uris(&uris);
                    }
                    let mut batch = String::from("command_list_begin\n");
                    for (i, u) in uris.iter().enumerate() {
                        batch.push_str(&format!("add {} +{i}\n", zpod_mpd::quote(u)));
                    }
                    batch.push_str("command_list_end");
                    c.simple(&batch)
                }
                _ => {
                    c.simple(&format!("random {}", if b.shuffle { 1 } else { 0 }))?;
                    c.play_uris(&uris, if b.shuffle { 0 } else { start })?;
                    guard_volume(c)
                }
            }
        })?;
        let rf = if b.kind == "tracks" || b.kind == "takes" {
            format!("{} items", b.ids.len())
        } else {
            id_str(&b.id)
        };
        let _ = m.ix.lock().unwrap().log_play(&b.kind, &rf);
        if mode == "replace" && items.first().is_some_and(|p| p.kind == "stream") {
            if let Some(mm) = MUSIC.get() {
                verify_stream(mm.clone(), uris[start].clone(), gen);
            }
        }
        Ok(json!({ "ok": true, "queued": uris.len(), "mode": mode }))
    })
    .await
}

async fn queue() -> R {
    blk(|m| {
        let pairs = m.with_mpd(|c| c.cmd("playlistinfo"))?;
        let items: Vec<Value> = records(&pairs).iter().map(|r| entry_json(m, r)).collect();
        Ok(json!({ "queue": items }))
    })
    .await
}

async fn queue_clear() -> R {
    blk(|m| {
        m.with_mpd(|c| c.simple("clear"))
            .map(|_| json!({ "ok": true }))
    })
    .await
}

async fn queue_rm(Path(pos): Path<usize>) -> R {
    blk(move |m| {
        m.with_mpd(|c| c.simple(&format!("delete {pos}")))
            .map(|_| json!({ "ok": true }))
    })
    .await
}

async fn queue_play(Path(pos): Path<usize>) -> R {
    blk(move |m| {
        crate::playback::claim(crate::playback::Kind::Music, "");
        m.with_mpd(|c| {
            guard_volume(c)?;
            c.simple(&format!("play {pos}"))
        })
        .map(|_| json!({ "ok": true }))
    })
    .await
}

#[derive(Deserialize)]
struct MoveQ {
    from: usize,
    to: usize,
}

async fn queue_move(Json(b): Json<MoveQ>) -> R {
    blk(move |m| {
        m.with_mpd(|c| c.simple(&format!("move {} {}", b.from, b.to)))
            .map(|_| json!({ "ok": true }))
    })
    .await
}

#[derive(Deserialize)]
struct ControlBody {
    action: String,
    #[serde(default)]
    value: Option<f64>,
}

async fn control(State(_app): S, Json(b): Json<ControlBody>) -> R {
    blk(move |m| {
        let a = b.action.as_str();
        if !matches!(a, "volume" | "repeat" | "random") {
            bump_ctl();
        }
        // Starting or resuming the player takes the speakers (Spoken pauses); pausing does not.
        let resuming = match a {
            "play" => true,
            "toggle" => player_brief().is_none_or(|b| b.0 != "play"),
            _ => false,
        };
        if resuming {
            crate::playback::claim(crate::playback::Kind::Music, "");
        }
        let mut capped = false;
        m.with_mpd(|c| match a {
            "toggle" => {
                let st = c.status()?;
                guard_volume(c)?;
                match st.state.as_str() {
                    "play" => c.simple("pause 1"),
                    "pause" => c.simple("pause 0"),
                    _ => c.simple("play"),
                }
            }
            "play" => {
                guard_volume(c)?;
                c.simple("play")
            }
            "pause" => c.simple("pause 1"),
            "stop" => c.simple("stop"),
            "next" => c.simple("next"),
            "prev" => c.simple("previous"),
            "seek" => c.simple(&format!("seekcur {:.2}", b.value.unwrap_or(0.0).max(0.0))),
            "volume" => {
                let want = b.value.unwrap_or(DEFAULT_VOLUME as f64).round().clamp(0.0, 100.0) as u8;
                capped = want > MAX_VOLUME;
                let r = c.simple(&format!("setvol {}", want.min(MAX_VOLUME)));
                if r.is_ok() {
                    note_player_volume(want.min(MAX_VOLUME) as i64);
                    crate::spoken::follow_master();
                }
                r
            }
            "repeat" => c.simple(&format!("repeat {}", (b.value.unwrap_or(0.0) != 0.0) as u8)),
            "random" => c.simple(&format!("random {}", (b.value.unwrap_or(0.0) != 0.0) as u8)),
            _ => Err(zpod_mpd::Error::Ack(format!("ACK [2@0] {{{a}}} unknown action"))),
        })?;
        if matches!(a, "pause" | "stop") || (a == "toggle" && !resuming) {
            crate::playback::release(
                crate::playback::Kind::Music,
                if a == "stop" { "stopped" } else { "paused" },
            );
        }
        crate::bitperfect::kick();
        Ok(json!({ "ok": true, "capped": capped, "volume_max": MAX_VOLUME, "player": player_json(m) }))
    })
    .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_missing_player_unit_is_not_restarted() {
        assert!(super::unit_loaded("loaded\n"));
        assert!(!super::unit_loaded("not-found\n"));
        assert!(!super::unit_loaded(""));
    }
    use super::*;
    #[test]
    fn codec_labels() {
        assert_eq!(codec_label("FLAC", 900, "/a.flac"), "FLAC");
        assert_eq!(codec_label("AAC/ALAC", 256, "/a.m4a"), "AAC");
        assert_eq!(codec_label("AAC/ALAC", 1000, "/a.m4a"), "ALAC");
        assert_eq!(codec_label("", 0, "/x/Song.MP3"), "MP3");
        assert_eq!(codec_label("", 0, "/x/noext"), "");
    }
    #[test]
    fn mpd_records_and_ack_text() {
        let p: Vec<(String, String)> = [
            ("file", "/a.flac"),
            ("Pos", "0"),
            ("Id", "5"),
            ("file", "https://x/y"),
            ("Name", "Radio"),
            ("Pos", "1"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let r = records(&p);
        assert_eq!(r.len(), 2);
        assert_eq!(field(&r[1], "Name"), Some("Radio"));
        assert_eq!(
            ack_text("ACK [50@0] {add} No such directory"),
            "player add: No such directory"
        );
        const { assert!(DEFAULT_VOLUME < MAX_VOLUME && MAX_VOLUME == 100) };
    }
}

// ---- player watchdog --------------------------------------------------------------------------

/// MPD says "play" but the position has not moved: the PipeWire stream is stuck (seen on the
/// Pi after a long idle: the stream errored every cycle and nothing played). Restart the
/// player process and resume. At most one restart every two minutes.
///
/// Do not send `disableoutput` / `enableoutput` to recover: on this unit that deadlocked
/// MPD's main thread (`audio_output_disable_index` → `PlayerControl::LockUpdateAudio`)
/// against the PipeWire output thread (`PipeWireOutput::Play` waiting on
/// `pw_thread_loop_wait`). The command loop then stopped calling `accept()`, the UNIX
/// socket's listen backlog (5) filled, and every new client got EAGAIN ("mpd i/o: Resource
/// temporarily unavailable (os error 11)"). The earlier watchdog also reset its stuck
/// counter when status failed, so the restart path never ran and MPD stayed wedged.
fn spawn_watchdog(m: Arc<Music>) {
    std::thread::Builder::new()
        .name("music-dog".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            let mut last = (String::new(), -1.0f32, 0usize);
            let mut stuck = 0u32;
            let mut unreachable = 0u32;
            let mut last_restart = std::time::Instant::now() - std::time::Duration::from_secs(600);
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let st = match m.with_mpd(|c| c.status()) {
                    Ok(st) => {
                        unreachable = 0;
                        st
                    }
                    Err(_) => {
                        unreachable += 2;
                        // Status failed: do not clear the stuck counter (that used to
                        // prevent the restart after disableoutput had already wedged MPD).
                        if unreachable >= 10
                            && last_restart.elapsed() > std::time::Duration::from_secs(120)
                            && player_installed()
                        {
                            last_restart = std::time::Instant::now();
                            unreachable = 0;
                            restart_player(&m, None, 0.0, "the player was not responding");
                        }
                        continue;
                    }
                };
                let key = (st.state.clone(), st.elapsed, st.song.unwrap_or(usize::MAX));
                if st.state == "play" && key == last {
                    stuck += 2;
                } else {
                    stuck = 0;
                }
                last = key;
                if stuck >= 16 && last_restart.elapsed() > std::time::Duration::from_secs(120) {
                    last_restart = std::time::Instant::now();
                    stuck = 0;
                    restart_player(&m, st.song, st.elapsed, "playback was stuck");
                }
            }
        })
        .ok();
}

/// Whether `tbase-mpd.service` exists for this account. An image without the music player
/// has no unit, and restarting it would only fail (and log a warning) every two minutes.
fn player_installed() -> bool {
    std::process::Command::new("systemctl")
        .args([
            "--user",
            "show",
            "-p",
            "LoadState",
            "--value",
            "tbase-mpd.service",
        ])
        .output()
        .map(|o| unit_loaded(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or(false)
}

fn unit_loaded(load_state: &str) -> bool {
    load_state.trim() == "loaded"
}

fn restart_player(m: &Music, pos: Option<usize>, at: f32, why: &str) {
    let ok = std::process::Command::new("systemctl")
        .args(["--user", "restart", "tbase-mpd.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    std::thread::sleep(std::time::Duration::from_secs(2));
    *m.mpd.lock().unwrap() = None;
    if let Some(p) = pos {
        let _ = m.with_mpd(|c| c.simple(&format!("seek {p} {at:.1}")));
    }
    let _ = m.with_mpd(|c| c.simple("play"));
    m.app.event(
        "warn",
        format!(
            "music: {why}; restarted the player{}",
            if ok { "" } else { " (restart failed)" }
        ),
    );
    *m.recovered.lock().unwrap() =
        json!({ "at": tbase_music::now_unix(), "what": "restarted the player" });
}

// ---- outputs ----------------------------------------------------------------------------------

async fn outputs_get() -> R {
    let o = crate::music_out::get().ok_or_else(|| bad("outputs not started"))?;
    tokio::task::spawn_blocking(move || {
        o.apply();
        Json(o.json())
    })
    .await
    .map_err(bad)
    .map(Ok)?
}

#[derive(Deserialize)]
struct OutBody {
    /// Sink names; for a player's own list, null or "inherit" follows the default again.
    #[serde(default)]
    outputs: Value,
    /// "music" or "spoken" for that player's own speakers; absent for every player.
    #[serde(default)]
    source: Option<String>,
}

/// The output list of a PUT: None means follow the default (a player's own list only).
fn out_names(v: &Value) -> Result<Option<Vec<String>>, String> {
    match v {
        Value::Null => Ok(None),
        Value::String(s) if s == "inherit" => Ok(None),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or("outputs: names".to_string())
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Err("outputs: a list of output names, null or inherit".into()),
    }
}

async fn outputs_put(Json(b): Json<OutBody>) -> R {
    let o = crate::music_out::get().ok_or_else(|| bad("outputs not started"))?;
    let source = match b.source.as_deref() {
        None | Some("") | Some("all") | Some("default") => None,
        Some(s) => {
            Some(crate::music_out::Source::parse(s).ok_or_else(|| bad("source: music or spoken"))?)
        }
    };
    let names = out_names(&b.outputs).map_err(bad)?;
    let names = if source.is_none() {
        Some(names.unwrap_or_default())
    } else {
        names
    };
    match tokio::task::spawn_blocking(move || o.set_for(source, names)).await {
        Ok(Ok(v)) => Ok(Json(v)),
        Ok(Err(e)) => Err(bad(e)),
        Err(e) => Err(bad(e)),
    }
}

#[derive(Deserialize)]
struct OutVol {
    name: String,
    volume: f32,
}

/// One output's own level (AirPlay speakers and other sinks; not the DAC).
async fn outputs_volume(Json(b): Json<OutVol>) -> R {
    let o = crate::music_out::get().ok_or_else(|| bad("outputs not started"))?;
    match tokio::task::spawn_blocking(move || o.set_volume(&b.name, b.volume)).await {
        Ok(Ok(v)) => Ok(Json(v)),
        Ok(Err(e)) => Err(bad(e)),
        Err(e) => Err(bad(e)),
    }
}

#[derive(Deserialize)]
struct OutName {
    name: String,
}

/// Reopen one AirPlay speaker's session (see raop.rs). Never changes a volume.
async fn outputs_reconnect(Json(b): Json<OutName>) -> R {
    let s = crate::raop::get().ok_or_else(|| bad("AirPlay sessions not started"))?;
    match tokio::task::spawn_blocking(move || s.reconnect(&b.name)).await {
        Ok(Ok(v)) => Ok(Json(v)),
        Ok(Err(e)) => Err(bad(e)),
        Err(e) => Err(bad(e)),
    }
}

/// PipeWire nodes, AirPlay sessions and audio services (see raop.rs).
async fn audio_pipewire() -> R {
    tokio::task::spawn_blocking(crate::raop::snapshot)
        .await
        .map_err(bad)
        .map(|v| Ok(Json(v)))?
}

// ---- recordings trash -------------------------------------------------------------------------

/// Folders of the Recordings collection (the only places a delete may touch).
fn recording_roots(m: &Music) -> Result<Vec<(String, PathBuf)>, String> {
    Ok(m.sources()?
        .source
        .into_iter()
        .filter(|s| s.collection == "recordings" && s.kind == "folder")
        .map(|s| (s.id.clone(), tbase_music::expand(&s.path)))
        .collect())
}

async fn take_del(Path(id): Path<String>) -> R {
    blk(move |m| {
        if m.app.recorder.is_recording() {
            return Err("a recording is running; stop it first".into());
        }
        let take =
            m.ix.lock()
                .unwrap()
                .take(&id)?
                .ok_or_else(|| "not found: no such recording".to_string())?;
        let (file, source) =
            m.ix.lock()
                .unwrap()
                .take_file(&id)?
                .ok_or_else(|| "not found: no such recording".to_string())?;
        let roots = recording_roots(m)?;
        let Some((_, root)) = roots.iter().find(|(sid, _)| *sid == source) else {
            return Err(
                "only recordings can be deleted here (published music is never deleted)".into(),
            );
        };
        // Stop the player first if it is playing this take.
        let fu = tbase_music::index::file_uri(&file);
        let _ = m.with_mpd(|c| {
            let cur = c.cmd("currentsong")?;
            if field(&cur, "file") == Some(fu.as_str()) {
                c.simple("stop")?;
            }
            Ok(())
        });
        let e = crate::music_trash::trash(
            std::path::Path::new(&file),
            root,
            &take.id,
            &take.title,
            tbase_music::now_unix(),
        )?;
        m.app.event(
            "info",
            format!("recording \"{}\" moved to the trash ({})", take.title, e.id),
        );
        start_scan(m);
        Ok(json!({ "ok": true, "trash": e }))
    })
    .await
}

async fn trash_list() -> R {
    blk(|m| {
        let roots: Vec<PathBuf> = recording_roots(m)?.into_iter().map(|x| x.1).collect();
        let items = crate::music_trash::list(&roots);
        let bytes: u64 = items.iter().map(|e| e.bytes).sum();
        Ok(json!({ "items": items, "bytes": bytes }))
    })
    .await
}

async fn trash_restore(Path(id): Path<String>) -> R {
    blk(move |m| {
        let roots: Vec<PathBuf> = recording_roots(m)?.into_iter().map(|x| x.1).collect();
        let e = crate::music_trash::restore(&roots, &id)?;
        m.app.event(
            "info",
            format!("recording \"{}\" restored from the trash", e.title),
        );
        start_scan(m);
        Ok(json!({ "ok": true, "restored": e }))
    })
    .await
}

#[derive(Deserialize, Default)]
struct ConfirmBody {
    #[serde(default)]
    confirm: String,
}

fn purge_common(m: &Music, id: Option<String>, confirm: &str) -> Result<Value, String> {
    if confirm != crate::music_trash::PURGE_CONFIRM {
        return Err(format!(
            "permanent delete needs {{\"confirm\": \"{}\"}}",
            crate::music_trash::PURGE_CONFIRM
        ));
    }
    let roots: Vec<PathBuf> = recording_roots(m)?.into_iter().map(|x| x.1).collect();
    let (n, bytes) = crate::music_trash::purge(&roots, id.as_deref())?;
    m.app.event(
        "info",
        format!(
            "recordings trash: {n} item(s) deleted for good ({:.1} MB)",
            bytes as f64 / 1e6
        ),
    );
    Ok(json!({ "ok": true, "deleted": n, "bytes": bytes }))
}

async fn trash_purge(Path(id): Path<String>, body: Option<Json<ConfirmBody>>) -> R {
    let c = body.map(|b| b.0.confirm).unwrap_or_default();
    blk(move |m| purge_common(m, Some(id), &c)).await
}

async fn trash_empty(body: Option<Json<ConfirmBody>>) -> R {
    let c = body.map(|b| b.0.confirm).unwrap_or_default();
    blk(move |m| purge_common(m, None, &c)).await
}

fn cache_dir() -> PathBuf {
    cache::default_cache_dir()
}
fn outbox_dir() -> PathBuf {
    outbox::default_outbox_dir()
}
fn discovered_path(m: &Music) -> PathBuf {
    m.sources_path
        .parent()
        .unwrap_or(PathBuf::from(".").as_path())
        .join("discovered.json")
}

async fn discover_get() -> R {
    blk(|m| {
        let found = discover::browse_all()?;
        let mut cache = discover::HintCache::load(&discovered_path(m));
        cache.merge_and_save(&found, &discovered_path(m))?;
        let usb = discover::usb_mounts();
        Ok(json!({
            "found": found,
            "cached": cache.found,
            "usb": usb,
            "note": "Addresses are hints only. A library is identified by library.yaml id. SMB hosts are not probed until a credentials file exists. Nothing is added automatically; use POST /music/libraries. USB volumes are listed as folder paths.",
        }))
    })
    .await
}

async fn cache_get() -> R {
    blk(|m| {
        let st = cache::status(&m.ix.lock().unwrap(), &cache_dir(), &cache_dir())?;
        Ok(json!(st))
    })
    .await
}

#[derive(Deserialize, Default)]
struct CacheBody {
    budget_bytes: Option<u64>,
}

async fn cache_put(Json(b): Json<CacheBody>) -> R {
    blk(move |m| {
        let Some(n) = b.budget_bytes else {
            return Err("budget_bytes is required".into());
        };
        cache::set_budget(&m.ix.lock().unwrap(), n)?;
        let st = cache::status(&m.ix.lock().unwrap(), &cache_dir(), &cache_dir())?;
        Ok(json!(st))
    })
    .await
}

async fn cache_evict() -> R {
    blk(|m| {
        let st = cache::status(&m.ix.lock().unwrap(), &cache_dir(), &cache_dir())?;
        let ev = cache::evict(&m.ix.lock().unwrap(), st.budget_bytes)?;
        Ok(json!(ev))
    })
    .await
}

async fn album_copy(Path(id): Path<String>) -> R {
    blk(move |m| {
        let id = pid(&id)?;
        let ix = m.ix.lock().unwrap();
        let Some((_, tracks)) = ix.album(id)? else { return Err("not found: no such album".into()) };
        let mut copied = 0usize;
        let mut skipped = 0usize;
        let mut errors = vec![];
        for t in tracks {
            let Some((hid, path)) = ix.preferred_path_of_holding(t.id)? else { skipped += 1; continue };
            let p = std::path::Path::new(&path);
            if !p.is_file() {
                errors.push(format!("{} is not readable", path));
                continue;
            }
            // Already a local cache copy, or a local non-smb file: skip.
            let kind: String = ix
                .db
                .query_row("SELECT s.kind FROM holding h JOIN source s ON s.id = h.source_id WHERE h.id = ?1", [hid], |r| r.get(0))
                .unwrap_or_default();
            let cached: i64 = ix.db.query_row("SELECT COALESCE(cached,0) FROM holding WHERE id = ?1", [hid], |r| r.get(0)).unwrap_or(0);
            if cached != 0 || kind != "smb" {
                skipped += 1;
                continue;
            }
            let sha: String = ix.db.query_row("SELECT COALESCE(sha256,'') FROM holding WHERE id = ?1", [hid], |r| r.get(0)).unwrap_or_default();
            let album_id: String = ix.db.query_row("SELECT COALESCE(album_id,'') FROM holding WHERE id = ?1", [hid], |r| r.get(0)).unwrap_or_default();
            drop_in_place();
            match cache::copy_verified(p, &cache_dir(), &sha) {
                Ok(dest) => {
                    let size = std::fs::metadata(&dest).map(|m| m.len() as i64).unwrap_or(0);
                    cache::record_cached_holding(&ix, &dest, size, &sha, &album_id, hid)?;
                    copied += 1;
                }
                Err(e) => errors.push(e),
            }
        }
        fn drop_in_place() {}
        Ok(json!({ "ok": errors.is_empty(), "copied": copied, "skipped": skipped, "errors": errors }))
    })
    .await
}

async fn album_pin(Path(id): Path<String>) -> R {
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        let mut n = 0usize;
        for rid in ix.release_ids_for(pid(&id)?)? {
            n += cache::pin_release(&ix, rid, true)?;
        }
        if n == 0 {
            return Err("not found: no such album".into());
        }
        Ok(json!({ "ok": true, "pinned": n }))
    })
    .await
}

async fn album_unpin(Path(id): Path<String>) -> R {
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        let mut n = 0usize;
        for rid in ix.release_ids_for(pid(&id)?)? {
            n += cache::pin_release(&ix, rid, false)?;
        }
        Ok(json!({ "ok": true, "pinned": n }))
    })
    .await
}

async fn outbox_get() -> R {
    blk(|_| {
        let dir = outbox_dir();
        Ok(json!({ "dir": dir.display().to_string(), "bundles": outbox::list_bundles(&dir)? }))
    })
    .await
}

#[derive(Deserialize, Default)]
struct OutboxBody {
    notes: Option<String>,
    playlist_id: Option<i64>,
}

async fn outbox_new(Json(b): Json<OutboxBody>) -> R {
    blk(move |m| {
        let dir = outbox::next_bundle_dir(&outbox_dir(), tbase_music::now_unix())?;
        let ix = m.ix.lock().unwrap();
        let reports = outbox::issues_from_index(&ix)?;
        let mut playlists = vec![];
        if let Some(pid) = b.playlist_id {
            let (name, created, updated, entries) = outbox::playlist_entries(&ix, pid)?;
            let uuid = outbox::playlist_uuid(pid);
            let yaml = outbox::playlist_yaml(&uuid, &name, "shared", created, updated, &entries);
            let m3u = outbox::playlist_m3u8(&name, &entries);
            playlists.push((uuid, yaml, Some(m3u)));
        }
        // Optional stats from play_event, if any.
        let mut stats = vec![];
        if let Ok(mut st) = ix.db.prepare(
            "SELECT kind, ref, COUNT(*), MAX(at) FROM play_event GROUP BY kind, ref LIMIT 500",
        ) {
            if let Ok(rows) = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            }) {
                for row in rows.flatten() {
                    stats.push(outbox::StatRow {
                        kind: row.0,
                        album_id: String::new(),
                        sha256: String::new(),
                        path: row.1,
                        count: row.2,
                        last_played: outbox::rfc3339_at(row.3),
                    });
                }
            }
        }
        let info = outbox::write_bundle(
            &dir,
            &outbox::Proposal {
                source: "tbased".into(),
                device: "trillium-base".into(),
                created: outbox::now_rfc3339(),
                base_commit: String::new(),
                notes: b.notes.unwrap_or_default(),
            },
            &[],
            &[],
            &reports,
            &stats,
            &playlists,
        )?;
        Ok(json!(info))
    })
    .await
}

// ------------------------------------------------------------------ drive manager hooks

/// Before a drive is ejected: stop the player if the current song is a file on it.
/// Returns true when it stopped.
pub fn release_path(mount: &str) -> bool {
    let Ok(m) = svc() else { return false };
    m.with_mpd(|c| {
        let cur = c.cmd("currentsong")?;
        let on = field(&cur, "file")
            .and_then(tbase_music::index::path_from_uri)
            .is_some_and(|p| tbase_core::storage::under(&p, mount));
        if on {
            c.simple("stop")?;
        }
        Ok(on)
    })
    .unwrap_or(false)
}

/// A drive went away (`online` false) or came back. Sources on it are marked offline at
/// once (their albums stay in the library, shown Offline) or rescanned (incremental: only
/// new or changed files are read).
pub fn storage_changed(mount: &str, online: bool, drive: &str) {
    let Ok(m) = svc() else { return };
    let Ok(src) = m.sources() else { return };
    let ids: Vec<String> = src
        .source
        .iter()
        .filter(|s| {
            s.kind != "smb"
                && s.kind != "urls"
                && tbase_core::storage::under(&s.abs_path().display().to_string(), mount)
        })
        .map(|s| s.id.clone())
        .collect();
    if ids.is_empty() {
        return;
    }
    if online {
        start_scan(&m);
    } else {
        let ix = m.ix.lock().unwrap();
        for id in &ids {
            let _ = ix.set_source_state(id, "offline", &format!("drive {drive} is not attached"));
        }
    }
}

#[cfg(test)]
mod play_check_tests {
    use super::*;

    #[test]
    fn stream_play_verdicts() {
        let u = "https://x.org/voi.mp3#tbase.aac";
        assert_eq!(play_verdict(u, "play", Some(u), 3.0, "", 4), Some(Ok(())));
        assert!(play_verdict(u, "stop", Some(u), 0.0, "", 4)
            .unwrap()
            .is_err());
        assert!(play_verdict(u, "stop", None, 0.0, "", 4).unwrap().is_err());
        assert!(play_verdict(u, "play", Some(u), 0.0, "Failed to decode", 4)
            .unwrap()
            .is_err());
        assert_eq!(play_verdict(u, "play", Some(u), 0.2, "", 8), None);
        assert!(play_verdict(u, "play", Some(u), 0.2, "", 15)
            .unwrap()
            .is_err());
        // The user started something else, or paused: no verdict.
        assert_eq!(
            play_verdict(u, "stop", Some("https://other/x"), 0.0, "", 4),
            None
        );
        assert_eq!(play_verdict(u, "pause", Some(u), 0.5, "", 4), None);
    }
}
