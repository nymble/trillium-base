// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The Spoken console app (audiobooks and other spoken word): its API under
//! `/api/v1/spoken/...`, glue between the shared index (`tbase_music::spoken`), the listening
//! state store and the player (`tbase_spoken`). Switched on and off as a console app
//! (`console_apps`); while off, every route answers 404 and nothing plays.
//!
//! Files (unit-local; nothing is written to the media or the NAS):
//! - `~/.config/trillium-base/spoken/libraries.toml`  libraries, sample items, collections
//! - `~/.local/share/trillium-base/spoken/index.json`  the built index (rebuildable)
//! - `~/.local/share/trillium-base/spoken/probe-cache.json`  tag/duration cache (rebuildable)
//! - `~/.local/share/trillium-base/spoken/state.json`  resume, finished, bookmarks, settings
//!
//! Playback is a PipeWire client stream routed by the Music page's output picker. Starting it
//! claims those speakers through the playback arbiter (`playback.rs`), which pauses the music
//! player (MPD) there; the DAC level and the synth master are never touched; the Spoken volume
//! is a gain on its own samples.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tbase_music::spoken::config::{self, Config};
use tbase_music::spoken::model::{Index, Item};
use tbase_music::spoken::scan::{self, ProbeCache};
use tbase_music::spoken::store::{self, JsonFile, ListenState, Store};
use tbase_spoken::engine::{Ended, Engine, PlayFile, PlayRequest, Sleep};

use crate::state::App;

/// How often a playing item's resume point is written (SD card wear).
const SAVE_EVERY: Duration = Duration::from_secs(60);

mod local;

const DEFAULT_CONFIG: &str = r#"# Spoken libraries (unit-local). See docs/spoken-player.md.
# Read-only: nothing is written under a library root.
[[library]]
id = "nas-media-spoken"
name = "Spoken"
root = "/mnt/net/nas-music"
# Sub-folders of these folders are items. _Staging and the other skipped folders are never entered.
scan = ["Spoken"]
"#;

struct Now {
    item_id: String,
    playing: bool,
    test: bool,
    speed: f64,
    paused_at: Option<Instant>,
    last_save: Instant,
    /// Position written by the last periodic save (seconds), so an unchanged one is skipped.
    saved_pos: u64,
    sleep_label: String,
    sleep_until: Option<Instant>,
    note: String,
    /// Where playback stopped (pause, stop, end, sleep) for the item in the player.
    last_pos: Option<u64>,
}

pub struct Spoken {
    app: Arc<App>,
    cfg_path: PathBuf,
    dir: PathBuf,
    cfg: RwLock<Config>,
    index: RwLock<Arc<Index>>,
    state: Mutex<ListenState>,
    store: StateWriter,
    engine: Engine,
    now: Mutex<Now>,
    scanning: Mutex<Option<String>>,
    covers: Mutex<HashMap<String, (String, Arc<Vec<u8>>)>>,
    jobs: local::Jobs,
}

/// Listening state is written by one background thread, newest state wins. Writing replaces
/// the file with an fsync, and on a busy SD card one fsync can wait many seconds behind other
/// writes; no request handler, the tick thread or the playback arbiter's pause may wait on it
/// (they did, and the whole console stopped answering). One writer also means two saves never
/// race on the same temp file.
pub(crate) struct StateWriter {
    tx: Mutex<mpsc::Sender<ListenState>>,
}

impl StateWriter {
    pub(crate) fn spawn(store: Box<dyn Store>) -> StateWriter {
        let (tx, rx) = mpsc::channel::<ListenState>();
        let _ = std::thread::Builder::new()
            .name("spoken-save".into())
            .spawn(move || {
                while let Ok(mut s) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        s = newer;
                    }
                    if let Err(e) = store.save(&s) {
                        eprintln!("[warn] spoken: saving state: {e}");
                    }
                }
            });
        StateWriter { tx: Mutex::new(tx) }
    }

    /// Queue a state to write; returns at once.
    pub(crate) fn queue(&self, s: ListenState) {
        let _ = self.tx.lock().unwrap().send(s);
    }
}

static SP: OnceLock<Arc<Spoken>> = OnceLock::new();

/// Recovery status: the folder a Spoken scan is reading now, if one is running. Spoken scans
/// are short and not cancellable; recovery reports them rather than killing them.
pub fn scanning_now() -> Option<String> {
    SP.get()?.scanning.lock().unwrap().clone()
}

fn svc() -> Result<Arc<Spoken>, (StatusCode, Json<Value>)> {
    if !crate::console_apps::enabled("spoken") {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "the Spoken app is turned off (Settings > Apps)" })),
        ));
    }
    SP.get().cloned().ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({ "error": "Spoken is starting" })),
    ))
}

/// The Spoken stream is playing (bit-perfect music mode stays off meanwhile).
pub fn is_playing() -> bool {
    SP.get().is_some_and(|s| s.engine.is_running())
}

/// Another player took the speakers (playback arbiter), or the console's Stop: pause Spoken
/// (the position is kept).
pub fn suspend(why: &str) {
    if let Some(s) = SP.get() {
        if s.engine.is_running() {
            s.pause(why);
        }
    }
}

/// True while the Spoken engine runs (its stream exists), for the fabric.
pub fn engine_running() -> bool {
    SP.get().is_some_and(|s| s.engine.is_running())
}

/// The title Spoken is playing aloud now (None when stopped, paused or in a silent test).
pub fn audible_title() -> Option<String> {
    let s = SP.get()?;
    if !s.engine.is_running() {
        return None;
    }
    let id = {
        let n = s.now.lock().unwrap();
        if !n.playing || n.test {
            return None;
        }
        n.item_id.clone()
    };
    s.index().item(&id).map(|it| it.title.clone())
}

/// The app was switched off: stop playback (the position is kept).
pub fn on_disabled() {
    if let Some(s) = SP.get() {
        s.pause("app turned off");
    }
}

/// Linear gain for a master volume 0..100, the curve MPD's software mixer applies to the
/// player volume: (e^(p/25) - 1) / (e^4 - 1). Spoken has no volume of its own: it follows the
/// one master volume (the player volume), so the same slider position sounds the same.
fn gain_of(volume: u32) -> f32 {
    let p = volume.min(100) as f32;
    if p >= 100.0 {
        return 1.0;
    }
    ((p / 25.0).exp() - 1.0) / (54.598_15 - 1.0)
}

/// The master volume Spoken plays at: the player volume, or 100 if the player is unknown.
fn master_volume() -> u32 {
    crate::music::player_volume().unwrap_or(100)
}

/// The master volume changed (or may have): put it on Spoken's samples.
pub fn follow_master() {
    if let Some(s) = SP.get() {
        s.engine.set_gain(gain_of(master_volume()));
    }
}

fn chapter_at(it: &Item, pos: u64) -> usize {
    it.chapters
        .iter()
        .rposition(|c| c.start_ms <= pos)
        .unwrap_or(0)
}

impl Spoken {
    fn index(&self) -> Arc<Index> {
        self.index.read().unwrap().clone()
    }

    fn save_state(&self) {
        let s = self.state.lock().unwrap().clone();
        self.store.queue(s);
    }

    fn record(&self, it: &Item, pos: u64) {
        if !it.resume {
            return;
        }
        let c = chapter_at(it, pos);
        let start = it.chapters.get(c).map(|c| c.start_ms).unwrap_or(0);
        self.state.lock().unwrap().record(
            &it.id,
            pos,
            it.duration_ms,
            (c as u32, start, it.chapters.len() as u32),
        );
    }

    fn root_of(&self, lib: &str) -> Option<PathBuf> {
        self.cfg
            .read()
            .unwrap()
            .libraries()
            .iter()
            .find(|l| l.id == lib)
            .map(|l| scan::expand(&l.root))
    }

    fn rescan(self: &Arc<Self>) {
        {
            let mut g = self.scanning.lock().unwrap();
            if g.is_some() {
                return;
            }
            *g = Some(String::new());
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("spoken-scan".into())
            .spawn(move || {
                let cfg = match std::fs::read_to_string(&me.cfg_path).map_err(|e| e.to_string()).and_then(|t| config::parse(&t)) {
                    Ok(c) => c,
                    Err(e) => {
                        me.app.event("warn", format!("spoken: {}: {e}", me.cfg_path.display()));
                        me.cfg.read().unwrap().clone()
                    }
                };
                *me.cfg.write().unwrap() = cfg.clone();
                let cpath = me.dir.join("probe-cache.json");
                let mut cache = ProbeCache::load(&cpath);
                let t0 = Instant::now();
                let mut ix = scan::build(&cfg, &mut cache, &|rel| *me.scanning.lock().unwrap() = Some(rel.to_string()));
                tbase_music::spoken::local::sync_index(&mut ix, &cfg, &me.manifest());
                let _ = crate::paths::write_atomic_cache(&cpath, &cache.to_json());
                let _ = crate::paths::write_atomic_cache(&me.dir.join("index.json"), &serde_json::to_vec(&ix).unwrap_or_default());
                me.app.event(
                    "info",
                    format!("spoken: {} items, {} collections indexed in {:.1} s ({} files read, {} cached){}", ix.items.len(), ix.collections.len(), t0.elapsed().as_secs_f32(), cache.probed, cache.hits,
                        if ix.problems.is_empty() { String::new() } else { format!("; {} problem(s)", ix.problems.len()) }),
                );
                me.covers.lock().unwrap().clear();
                *me.index.write().unwrap() = Arc::new(ix);
                *me.scanning.lock().unwrap() = None;
            })
            .ok();
    }

    fn pause(&self, why: &str) {
        let pos = self.engine.stop();
        let ix = self.index();
        let mut n = self.now.lock().unwrap();
        if n.playing {
            n.playing = false;
            n.last_pos = Some(pos);
            n.paused_at = Some(Instant::now());
            n.note = why.to_string();
            if let Some(it) = ix.item(&n.item_id) {
                if !n.test {
                    self.record(it, pos);
                }
            }
        }
        drop(n);
        self.save_state();
        crate::playback::release(crate::playback::Kind::Spoken, why);
    }

    fn start(&self, it: &Item, pos: u64, test: bool) -> Result<(), String> {
        // The complete local copy plays when there is one; the archive otherwise.
        let cfg = self.cfg.read().unwrap().clone();
        let mut any_local = false;
        let mut files: Vec<PlayFile> = vec![];
        for f in &it.files {
            let (lib, rel) = tbase_music::spoken::local::locate(&cfg, it, &f.rel);
            let root = self.root_of(&lib).ok_or("library not configured")?;
            any_local |= it.copy_in(&lib).is_some_and(|c| c.kind == "local");
            files.push(PlayFile {
                path: root.join(rel),
                start_ms: f.start_ms,
                duration_ms: f.duration_ms,
            });
        }
        if any_local && !test {
            self.touch_local(&it.id);
        }
        let (speed, volume) = {
            let st = self.state.lock().unwrap();
            let sp = st
                .items
                .get(&it.id)
                .and_then(|s| s.speed)
                .or(it.default_speed)
                .unwrap_or(st.settings.default_speed);
            (sp.clamp(0.5, 3.0), master_volume())
        };
        if !test {
            // Take the speakers: the arbiter pauses any other player on them (Music).
            crate::playback::claim(crate::playback::Kind::Spoken, &it.title);
        }
        let ends: Vec<u64> = it
            .chapters
            .iter()
            .map(|c| c.start_ms + c.duration_ms)
            .collect();
        self.engine.play(PlayRequest {
            files,
            pos_ms: pos.min(it.duration_ms.saturating_sub(500)),
            speed,
            gain: if test { 0.0 } else { gain_of(volume) },
            chapter_ends: ends,
        });
        let mut n = self.now.lock().unwrap();
        n.item_id = it.id.clone();
        n.playing = true;
        n.test = test;
        n.speed = speed;
        n.paused_at = None;
        n.last_pos = None;
        n.last_save = Instant::now();
        n.note = if test {
            "test: silent, music not paused".into()
        } else {
            String::new()
        };
        drop(n);
        let mut st = self.state.lock().unwrap();
        st.current = it.id.clone();
        if !test && it.resume {
            let s = st.item(&it.id);
            s.finished = false;
            s.last_played = store::now();
        }
        Ok(())
    }

    fn pos_now(&self) -> u64 {
        let n = self.now.lock().unwrap();
        if n.playing {
            return self
                .engine
                .sh
                .pos_ms
                .load(std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(p) = n.last_pos {
            return p;
        }
        let id = n.item_id.clone();
        drop(n);
        let ix = self.index();
        let st = self.state.lock().unwrap();
        match (ix.item(&id), st.items.get(&id)) {
            (Some(it), Some(s)) if s.updated > 0 => store::resume_ms(
                s,
                &it.chapters.iter().map(|c| c.start_ms).collect::<Vec<_>>(),
                it.duration_ms,
            ),
            _ => self
                .engine
                .sh
                .pos_ms
                .load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// Once a second: keep the resume point fresh, notice the end of an item or a sleep stop.
    fn tick(&self) {
        let ix = self.index();
        let mut n = self.now.lock().unwrap();
        if !n.playing {
            return;
        }
        if !n.test {
            // Another MPD client may have moved the master volume: follow it (cached value).
            if let Some(v) = crate::music::player_volume() {
                let g = gain_of(v);
                if (self.engine.sh.gain() - g).abs() > 1e-4 {
                    self.engine.set_gain(g);
                }
            }
        }
        let Some(it) = ix.item(&n.item_id) else {
            return;
        };
        let pos = self
            .engine
            .sh
            .pos_ms
            .load(std::sync::atomic::Ordering::Relaxed);
        let ended = self.engine.sh.ended.lock().unwrap().clone();
        if ended != Ended::Running {
            n.playing = false;
            n.last_pos = Some(pos);
            n.paused_at = Some(Instant::now());
            n.sleep_label.clear();
            n.sleep_until = None;
            n.note = match &ended {
                Ended::EndOfItem => "finished".into(),
                Ended::Sleep => "sleep timer".into(),
                Ended::Error(e) => format!("error: {e}"),
                _ => String::new(),
            };
            let test = n.test;
            let why = if n.note.is_empty() {
                "stopped".to_string()
            } else {
                n.note.clone()
            };
            drop(n);
            crate::playback::release(crate::playback::Kind::Spoken, &why);
            if !test {
                self.record(it, pos);
                if ended == Ended::EndOfItem && it.resume {
                    self.state.lock().unwrap().item(&it.id).finished = true;
                }
                self.save_state();
            }
            if let Ended::Error(e) = ended {
                self.app.event("warn", format!("spoken: {}: {e}", it.title));
            }
            return;
        }
        // Periodic resume point: once a minute and only if it moved. Pause, stop and the end
        // of an item save at once (above), so at most a minute is lost on a power cut.
        if !n.test && n.last_save.elapsed() >= SAVE_EVERY && n.saved_pos != pos {
            n.last_save = Instant::now();
            n.saved_pos = pos;
            drop(n);
            self.record(it, pos);
            self.save_state();
        }
    }
}

pub fn init(app: Arc<App>) {
    let cfg_dir = app.paths.config.join("spoken");
    let dir = app.paths.data.join("spoken");
    let _ = std::fs::create_dir_all(&cfg_dir);
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::create_dir_all(dir.join("art"));
    let cfg_path = cfg_dir.join("libraries.toml");
    if !cfg_path.exists() {
        let _ = crate::paths::write_atomic(&cfg_path, DEFAULT_CONFIG.as_bytes());
    }
    let cfg = std::fs::read_to_string(&cfg_path)
        .ok()
        .and_then(|t| config::parse(&t).ok())
        .unwrap_or_default();
    let index: Option<Index> = std::fs::read(dir.join("index.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let have_index = index.is_some();
    let index = index.map(|mut ix| {
        let mf = local::load_manifest(&dir, &cfg.local);
        tbase_music::spoken::local::sync_index(&mut ix, &cfg, &mf);
        // Descriptions saved by an earlier build are cleaned the same way as on a scan.
        for it in ix.items.iter_mut() {
            it.description = tbase_music::display::description(&it.description);
        }
        ix
    });
    let store = JsonFile(dir.join("state.json"));
    let state = store.load().unwrap_or_else(|e| {
        app.event(
            "warn",
            format!("spoken: state.json unreadable ({e}); starting fresh"),
        );
        if let Some(c) = crate::paths::keep_bad_copy(&store.0) {
            app.event("warn", format!("spoken: kept a copy at {}", c.display()));
        }
        ListenState::default()
    });
    let current = state.current.clone();
    let sp = Arc::new(Spoken {
        app: app.clone(),
        cfg_path,
        dir,
        cfg: RwLock::new(cfg),
        index: RwLock::new(Arc::new(index.unwrap_or_default())),
        state: Mutex::new(state),
        store: StateWriter::spawn(Box::new(store)),
        engine: Engine::new(),
        now: Mutex::new(Now {
            item_id: current,
            playing: false,
            test: false,
            speed: 1.0,
            paused_at: None,
            last_save: Instant::now(),
            saved_pos: 0,
            sleep_label: String::new(),
            sleep_until: None,
            note: String::new(),
            last_pos: None,
        }),
        scanning: Mutex::new(None),
        covers: Mutex::new(HashMap::new()),
        jobs: local::Jobs::default(),
    });
    let _ = SP.set(sp.clone());
    if !have_index && crate::console_apps::enabled("spoken") {
        sp.rescan();
    }
    std::thread::Builder::new()
        .name("spoken-tick".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            sp.tick();
        })
        .ok();
}

// ---- HTTP -------------------------------------------------------------------------------------

type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn bad(e: impl ToString) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": e.to_string() })),
    )
}

fn art_file(dir: &std::path::Path, key: &str) -> Option<PathBuf> {
    for ext in ["jpg", "jpeg", "png"] {
        let p = dir.join(format!("{key}.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn series_art_key(name: &str) -> String {
    format!("series-{}", tbase_music::spoken::scan::slug(name))
}

impl Spoken {
    fn art_dir(&self) -> PathBuf {
        self.dir.join("art")
    }

    /// Whether a picture exists for this item (folder, embedded, or a Pi-local cache of a filed cover).
    fn item_cover(&self, it: &Item) -> (bool, String) {
        if !it.cover.is_empty() {
            let src = if it.cover_source.is_empty() {
                "folder".into()
            } else {
                it.cover_source.clone()
            };
            (true, src)
        } else if art_file(&self.art_dir(), &it.id).is_some() {
            (true, "cache".into())
        } else {
            (false, String::new())
        }
    }

    fn collection_cover(&self, c: &tbase_music::spoken::model::Collection) -> (bool, String) {
        if !c.cover.is_empty() {
            (
                true,
                if c.cover_source.is_empty() {
                    "folder".into()
                } else {
                    c.cover_source.clone()
                },
            )
        } else if art_file(&self.art_dir(), &format!("collection-{}", c.id)).is_some() {
            (true, "cache".into())
        } else {
            (false, String::new())
        }
    }

    fn series_entry(&self, name: &str) -> Option<tbase_music::spoken::model::Series> {
        let slug = tbase_music::spoken::scan::slug(name);
        self.index()
            .series
            .iter()
            .find(|s| s.title.eq_ignore_ascii_case(name) || s.slug == slug)
            .cloned()
    }

    fn series_cover(&self, name: &str) -> bool {
        self.series_entry(name).is_some_and(|s| !s.cover.is_empty())
            || art_file(&self.art_dir(), &series_art_key(name)).is_some()
    }

    fn series_cover_source(&self, name: &str) -> String {
        if let Some(s) = self.series_entry(name) {
            if !s.cover.is_empty() {
                return s.cover_source;
            }
        }
        if art_file(&self.art_dir(), &series_art_key(name)).is_some() {
            "cache".into()
        } else {
            String::new()
        }
    }

    fn archive_art(&self, library: &str, rel: &str) -> Option<PathBuf> {
        if rel.is_empty() {
            return None;
        }
        let p = self.root_of(library)?.join(rel);
        p.is_file().then_some(p)
    }

    fn read_art_bytes(
        &self,
        path: PathBuf,
    ) -> Result<(String, Arc<Vec<u8>>), (StatusCode, Json<Value>)> {
        let bytes = std::fs::read(&path).map_err(|_| nf())?;
        if bytes.is_empty() {
            return Err(nf());
        }
        Ok((sniff(&bytes).to_string(), Arc::new(bytes)))
    }
}

fn nf() -> (StatusCode, Json<Value>) {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" })))
}

async fn blk<T: Send + 'static>(
    f: impl FnOnce(Arc<Spoken>) -> Result<T, (StatusCode, Json<Value>)> + Send + 'static,
) -> Result<T, (StatusCode, Json<Value>)> {
    let s = svc()?;
    tokio::task::spawn_blocking(move || f(s))
        .await
        .map_err(bad)?
}

fn item_state(st: &ListenState, it: &Item) -> Value {
    let s = st.items.get(&it.id).cloned().unwrap_or_default();
    let starts: Vec<u64> = it.chapters.iter().map(|c| c.start_ms).collect();
    let pos = if s.updated > 0 {
        store::resume_ms(&s, &starts, it.duration_ms)
    } else {
        0
    };
    json!({ "pos_ms": pos, "finished": s.finished, "speed": s.speed, "last_played": s.last_played, "started": s.updated > 0 })
}

/// One copy of an item, with the full path on that library (root + relative folder).
fn copy_json(cfg: &Config, c: &tbase_music::spoken::model::Copy) -> Value {
    let libs = cfg.libraries();
    let lib = libs.iter().find(|l| l.id == c.library);
    let root = lib
        .map(|l| scan::expand(&l.root).display().to_string())
        .unwrap_or_default();
    let rel = c.path.trim_start_matches('/');
    let full = if root.is_empty() {
        rel.to_string()
    } else if rel.is_empty() {
        root.clone()
    } else {
        format!("{}/{}", root.trim_end_matches('/'), rel)
    };
    json!({
        "id": c.library,
        "name": lib.map(|l| l.name.clone()).unwrap_or_default(),
        "kind": c.kind, "tier": c.tier, "path": c.path, "root": lib.map(|l| l.root.clone()).unwrap_or_default(),
        "full": full, "bytes": c.bytes, "offline": c.offline,
    })
}

fn summary(s: &Spoken, it: &Item, st: &ListenState) -> Value {
    let cfg = s.cfg.read().unwrap().clone();
    let parts = {
        let mut p: Vec<&str> = it.chapters.iter().map(|c| c.part.as_str()).collect();
        p.dedup();
        p.len()
    };
    json!({
        "id": it.id, "title": it.title, "sort": tbase_music::sort_key(&it.title), "kind": it.kind, "authors": it.authors,
        "author_sort": it.authors.first().map(|a| tbase_music::sort_key(&surname_first(a))).unwrap_or_default(),
        "narrators": it.narrators, "narrators_unknown": it.narrators_unknown, "series": it.series, "series_index": it.series_index, "categories": it.categories, "year": it.year,
        "duration_ms": it.duration_ms, "chapters": it.chapters.len(), "parts": parts, "files": it.files.len(),
        "added": it.added, "collections": it.collections, "resume": it.resume, "location": it.path.split('/').next().unwrap_or(""),
        "bytes": it.bytes, "libraries": it.copies.iter().map(|c| c.library.clone()).collect::<Vec<_>>(),
        "copies": it.copies.iter().map(|c| copy_json(&cfg, c)).collect::<Vec<_>>(),
        "availability": it.availability(), "remote": it.copies.iter().any(|c| c.kind == "remote"), "local": it.copies.iter().any(|c| c.kind == "local"),
        "local_tier": it.copies.iter().find(|c| c.kind == "local").map(|c| c.tier.clone()).unwrap_or_default(),
        "gaps": it.gaps.len(), "state": item_state(st, it), "unsupported": it.unsupported, "cover": s.item_cover(it).0, "cover_source": s.item_cover(it).1,
    })
}

/// "Ursula K. Le Guin" -> "Le Guin, Ursula K." is out of reach without data; use the last word.
fn surname_first(name: &str) -> String {
    let w: Vec<&str> = name.split_whitespace().collect();
    if w.len() < 2 || name.contains(',') {
        return name.to_string();
    }
    format!("{} {}", w[w.len() - 1], w[..w.len() - 1].join(" "))
}

async fn library() -> R {
    blk(|s| {
        let ix = s.index();
        let st = s.state.lock().unwrap().clone();
        let cfg = s.cfg.read().unwrap().clone();
        let items: Vec<Value> = ix.items.iter().map(|i| summary(&s, i, &st)).collect();
        let libs: Vec<Value> = cfg.libraries().iter().map(|l| {
            let root = scan::expand(&l.root);
            let reachable = if l.is_local() { cfg.local.available() && root.is_dir() } else { root.is_dir() };
            json!({ "id": l.id, "name": l.name, "kind": if l.is_local() { "local" } else { "remote" }, "root": l.root, "scan": l.scan, "mirror_of": l.mirror_of,
                "available": reachable, "items": ix.items.iter().filter(|i| i.copies.iter().any(|c| c.library == l.id)).count() })
        }).collect();
        let collections: Vec<Value> = ix.collections.iter().map(|c| {
            let mut v = serde_json::to_value(c).unwrap_or_else(|_| json!({}));
            let (has, src) = s.collection_cover(c);
            v["cover"] = json!(has);
            v["cover_source"] = json!(src);
            v
        }).collect();
        Ok(Json(json!({
            "built": ix.built, "items": items, "collections": collections,
            "series": ix.series.iter().map(|g| json!({ "id": g.id, "slug": g.slug, "title": g.title, "cover": !g.cover.is_empty() || art_file(&s.art_dir(), &format!("series-{}", g.slug)).is_some(), "cover_source": if !g.cover.is_empty() { g.cover_source.clone() } else if art_file(&s.art_dir(), &format!("series-{}", g.slug)).is_some() { "cache".into() } else { String::new() }, "count": g.members.len() })).collect::<Vec<_>>(),
            "libraries": libs, "problems": ix.problems,
            "scanning": s.scanning.lock().unwrap().clone(), "config": s.cfg_path.display().to_string(), "settings": st.settings,
            "local": local::status_value(&s),
        })))
    })
    .await
}

#[derive(Deserialize)]
struct ByQ {
    #[serde(default)]
    by: String,
}

/// Groups for browsing: authors, narrators, series, categories, kinds.
async fn browse(Query(q): Query<ByQ>) -> R {
    blk(move |s| {
        let ix = s.index();
        let mut g: BTreeMap<String, (String, Vec<&Item>)> = BTreeMap::new();
        for it in &ix.items {
            let keys: Vec<String> = match q.by.as_str() {
                "authors" => it.authors.clone(),
                "narrators" => it.narrators.clone(),
                "series" => (!it.series.is_empty()).then(|| it.series.clone()).into_iter().collect(),
                "categories" => it.categories.clone(),
                "kinds" => vec![it.kind.clone()],
                _ => return Err(bad("by: authors, narrators, series, categories or kinds")),
            };
            for k in keys {
                let sk = tbase_music::sort_key(&if q.by == "authors" || q.by == "narrators" { surname_first(&k) } else { k.clone() });
                g.entry(sk).or_insert_with(|| (k.clone(), vec![])).1.push(it);
            }
        }
        let groups: Vec<Value> = g
            .into_values()
            .map(|(name, mut its)| {
                its.sort_by(|a, b| a.series_index.partial_cmp(&b.series_index).unwrap_or(std::cmp::Ordering::Equal).then(tbase_music::sort_key(&a.title).cmp(&tbase_music::sort_key(&b.title))));
                json!({ "name": name, "count": its.len(), "duration_ms": its.iter().map(|i| i.duration_ms).sum::<u64>(), "items": its.iter().map(|i| &i.id).collect::<Vec<_>>(), "cover": q.by == "series" && s.series_cover(&name), "cover_source": if q.by == "series" { s.series_cover_source(&name) } else { String::new() } })
            })
            .collect();
        Ok(Json(json!({ "by": q.by, "groups": groups })))
    })
    .await
}

async fn item(Path(id): Path<String>) -> R {
    blk(move |s| {
        let ix = s.index();
        let it = ix.item(&id).ok_or_else(nf)?;
        let st = s.state.lock().unwrap().clone();
        let bms: Vec<_> = st
            .bookmarks
            .iter()
            .filter(|b| b.item_id == id)
            .cloned()
            .collect();
        let cols: Vec<Value> = ix
            .collections
            .iter()
            .filter(|c| it.collections.contains(&c.id))
            .map(|c| json!({ "id": c.id, "title": c.title }))
            .collect();
        let mut v = serde_json::to_value(it).map_err(bad)?;
        v["state"] = item_state(&st, it);
        v["bookmarks"] = json!(bms);
        v["collection_refs"] = json!(cols);
        let cfg = s.cfg.read().unwrap().clone();
        v["libraries"] = json!(it
            .copies
            .iter()
            .map(|c| copy_json(&cfg, c))
            .collect::<Vec<_>>());
        v["copies"] = v["libraries"].clone();
        v["availability"] = json!(it.availability());
        v["remote"] = json!(it.copies.iter().any(|c| c.kind == "remote"));
        v["local"] = json!(it.copies.iter().any(|c| c.kind == "local"));
        v["local_tier"] = json!(it
            .copies
            .iter()
            .find(|c| c.kind == "local")
            .map(|c| c.tier.clone())
            .unwrap_or_default());
        v["summary"] = summary(&s, it, &st);
        let (has, src) = s.item_cover(it);
        v["cover_present"] = json!(has);
        if src != it.cover_source {
            v["cover_source"] = json!(src);
        }
        Ok(Json(v))
    })
    .await
}

fn sniff(b: &[u8]) -> &'static str {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else {
        "image/jpeg"
    }
}

fn cover_response(r: Result<(String, Arc<Vec<u8>>), (StatusCode, Json<Value>)>) -> Response {
    match r {
        Ok((mime, b)) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "private, max-age=86400".to_string()),
            ],
            Body::from(b.as_ref().clone()),
        )
            .into_response(),
        Err((c, j)) => (c, j).into_response(),
    }
}

fn load_item_cover(
    s: &Spoken,
    id: &str,
) -> Result<(String, Arc<Vec<u8>>), (StatusCode, Json<Value>)> {
    if let Some(c) = s.covers.lock().unwrap().get(id).cloned() {
        return Ok(c);
    }
    let ix = s.index();
    let it = ix.item(id).ok_or_else(nf)?;
    // The local copy's picture when the item is on the drive, else the archive's.
    let cfg = s.cfg.read().unwrap().clone();
    let at = |rel: &str| {
        let (lib, r) = tbase_music::spoken::local::locate(&cfg, it, rel);
        s.root_of(&lib).map(|root| root.join(r))
    };
    let bytes = if let Some(rel) = it.cover.strip_prefix("embedded:") {
        at(rel).and_then(|p| tbase_music::tags::embedded_picture(&p))
    } else if !it.cover.is_empty() {
        at(&it.cover).and_then(|p| std::fs::read(p).ok())
    } else {
        None
    };
    let bytes = match bytes {
        Some(b) if !b.is_empty() => b,
        _ => {
            let p = art_file(&s.art_dir(), id).ok_or_else(nf)?;
            std::fs::read(p).map_err(|_| nf())?
        }
    };
    let c = (sniff(&bytes).to_string(), Arc::new(bytes));
    s.covers.lock().unwrap().insert(id.to_string(), c.clone());
    Ok(c)
}

async fn cover(Path(id): Path<String>) -> Response {
    cover_response(blk(move |s| load_item_cover(&s, &id)).await)
}

async fn collection_cover(Path(id): Path<String>) -> Response {
    cover_response(
        blk(move |s| {
            let key = format!("collection-{id}");
            if let Some(c) = s.covers.lock().unwrap().get(&key).cloned() {
                return Ok(c);
            }
            let ix = s.index();
            let col = ix.collections.iter().find(|c| c.id == id);
            let p = col
                .and_then(|c| s.archive_art(&c.library, &c.cover))
                .or_else(|| art_file(&s.art_dir(), &key))
                .ok_or_else(nf)?;
            let c = s.read_art_bytes(p)?;
            s.covers.lock().unwrap().insert(key, c.clone());
            Ok(c)
        })
        .await,
    )
}

async fn series_cover(Path(name): Path<String>) -> Response {
    cover_response(
        blk(move |s| {
            let key = series_art_key(&name);
            if let Some(c) = s.covers.lock().unwrap().get(&key).cloned() {
                return Ok(c);
            }
            let p = s
                .series_entry(&name)
                .and_then(|g| s.archive_art(&g.library, &g.cover))
                .or_else(|| art_file(&s.art_dir(), &key))
                .ok_or_else(nf)?;
            let c = s.read_art_bytes(p)?;
            s.covers.lock().unwrap().insert(key, c.clone());
            Ok(c)
        })
        .await,
    )
}

fn status_json(s: &Spoken) -> Value {
    let ix = s.index();
    let n = s.now.lock().unwrap();
    let (id, playing, test, speed, note, sleep_label, sleep_until) = (
        n.item_id.clone(),
        n.playing,
        n.test,
        n.speed,
        n.note.clone(),
        n.sleep_label.clone(),
        n.sleep_until,
    );
    drop(n);
    let pos = s.pos_now();
    let st = s.state.lock().unwrap().clone();
    let it = ix.item(&id);
    let ch = it.map(|it| {
        let i = chapter_at(it, pos);
        let c = &it.chapters[i.min(it.chapters.len().saturating_sub(1))];
        json!({ "index": i, "count": it.chapters.len(), "title": c.title, "part": c.part, "start_ms": c.start_ms, "duration_ms": c.duration_ms })
    });
    let speed = if playing {
        speed
    } else {
        it.and_then(|it| {
            st.items
                .get(&it.id)
                .and_then(|x| x.speed)
                .or(it.default_speed)
        })
        .unwrap_or(st.settings.default_speed)
    };
    let rate = s.engine.sh.rate.load(std::sync::atomic::Ordering::Relaxed);
    json!({
        "item": it.map(|i| summary(s, i, &st)), "playing": playing, "test": test, "pos_ms": pos, "duration_ms": it.map(|i| i.duration_ms).unwrap_or(0),
        "chapter": ch, "speed": speed, "volume": master_volume(), "note": note,
        "sleep": { "label": sleep_label, "remaining_s": sleep_until.map(|t| t.saturating_duration_since(Instant::now()).as_secs()) },
        "settings": st.settings, "scanning": s.scanning.lock().unwrap().clone(),
        "signal": if playing && rate > 0 { format!("{} Hz source → PipeWire (resampled to the output){}", rate, if (speed - 1.0).abs() > 0.01 { format!(", time-stretched ×{speed:.2} (pitch kept)") } else { String::new() }) } else { String::new() },
    })
}

async fn status() -> R {
    blk(|s| Ok(Json(status_json(&s)))).await
}

#[derive(Deserialize, Default)]
struct PlayBody {
    item_id: String,
    pos_ms: Option<u64>,
    chapter: Option<usize>,
    /// Silent stream (gain 0) that leaves the music player alone: for tests.
    #[serde(default)]
    test: bool,
}

async fn play(Json(b): Json<PlayBody>) -> R {
    blk(move |s| {
        let ix = s.index();
        let it = ix.item(&b.item_id).ok_or_else(nf)?;
        if !it.unsupported.is_empty() {
            return Err(bad(format!("Not playable in the alpha: {}", it.unsupported)));
        }
        if !it.copies.is_empty() && it.copies.iter().all(|c| c.offline) {
            let cfg = s.cfg.read().unwrap().clone();
            let d = crate::storage::drive_for_path(&cfg.local.dir_path().display().to_string()).map(|d| d["name"].as_str().unwrap_or("").to_string()).unwrap_or_default();
            return Err(bad(if d.is_empty() { "This title is on a drive that is not attached.".to_string() } else { format!("This title is on drive {d}, which is not attached. Plug it in (Settings > Drives) to play it.") }));
        }
        let pos = if let Some(c) = b.chapter {
            it.chapters.get(c).ok_or_else(|| bad("no such chapter"))?.start_ms
        } else if let Some(p) = b.pos_ms {
            p
        } else {
            // Resume (from the start if finished), with smart rewind after a pause.
            let paused_here = {
                let n = s.now.lock().unwrap();
                if n.item_id == it.id { n.paused_at.map(|t| t.elapsed().as_secs()) } else { None }
            };
            let st = s.state.lock().unwrap();
            match st.items.get(&it.id) {
                Some(x) if x.finished => 0,
                Some(x) => {
                    let p = store::resume_ms(x, &it.chapters.iter().map(|c| c.start_ms).collect::<Vec<_>>(), it.duration_ms);
                    let away = paused_here.unwrap_or_else(|| store::now().saturating_sub(x.last_played));
                    if st.settings.smart_rewind { p.saturating_sub(store::smart_rewind_ms(away)) } else { p }
                }
                None => 0,
            }
        };
        s.start(it, pos, b.test).map_err(bad)?;
        if !b.test {
            s.save_state();
        }
        Ok(Json(status_json(&s)))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Control {
    action: String,
    pos_ms: Option<u64>,
    delta_s: Option<f64>,
    speed: Option<f64>,
    volume: Option<u32>,
    minutes: Option<u32>,
}

async fn control(Json(b): Json<Control>) -> R {
    blk(move |s| {
        let ix = s.index();
        let (id, playing, test) = {
            let n = s.now.lock().unwrap();
            (n.item_id.clone(), n.playing, n.test)
        };
        let it = ix.item(&id);
        let reposition = |pos: u64| -> Result<(), (StatusCode, Json<Value>)> {
            let it = it.ok_or_else(|| bad("nothing in the player"))?;
            let pos = pos.min(it.duration_ms.saturating_sub(1000));
            if playing {
                s.start(it, pos, test).map_err(bad)?;
            } else {
                s.engine.sh.pos_ms.store(pos, std::sync::atomic::Ordering::Relaxed);
                {
                    let mut n = s.now.lock().unwrap();
                    n.last_pos = Some(pos);
                    n.paused_at = None; // a deliberate seek: no smart rewind
                }
                if !test {
                    s.record(it, pos);
                    s.save_state();
                }
            }
            Ok(())
        };
        match b.action.as_str() {
            "pause" => s.pause("paused"),
            "resume" | "toggle" => {
                if playing {
                    s.pause("paused");
                } else if b.action == "toggle" || b.action == "resume" {
                    let it = it.ok_or_else(|| bad("nothing in the player"))?;
                    let pos = s.pos_now();
                    let away = s.now.lock().unwrap().paused_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
                    let rw = if s.state.lock().unwrap().settings.smart_rewind { store::smart_rewind_ms(away) } else { 0 };
                    s.start(it, pos.saturating_sub(rw), false).map_err(bad)?;
                }
            }
            "stop" => s.pause("stopped"),
            "seek" => reposition(b.pos_ms.ok_or_else(|| bad("pos_ms"))?)?,
            "skip" => {
                let d = b.delta_s.ok_or_else(|| bad("delta_s"))?;
                let p = s.pos_now() as i64 + (d * 1000.0) as i64;
                reposition(p.max(0) as u64)?
            }
            "next-chapter" | "prev-chapter" => {
                let it2 = it.ok_or_else(|| bad("nothing in the player"))?;
                let pos = s.pos_now();
                let c = chapter_at(it2, pos);
                let target = if b.action == "next-chapter" {
                    it2.chapters.get(c + 1).map(|c| c.start_ms).ok_or_else(|| bad("last chapter"))?
                } else if pos.saturating_sub(it2.chapters[c].start_ms) > 3000 || c == 0 {
                    it2.chapters[c].start_ms
                } else {
                    it2.chapters[c - 1].start_ms
                };
                reposition(target)?
            }
            "speed" => {
                let sp = (b.speed.ok_or_else(|| bad("speed"))? * 100.0).round() / 100.0;
                let sp = sp.clamp(0.5, 3.0);
                let it = it.ok_or_else(|| bad("nothing in the player"))?;
                s.state.lock().unwrap().item(&it.id).speed = Some(sp);
                s.save_state();
                if playing {
                    let pos = s.pos_now();
                    s.start(it, pos, test).map_err(bad)?;
                }
            }
            // No separate Spoken volume: this sets the one master volume (the player volume).
            "volume" => {
                let v = b.volume.ok_or_else(|| bad("volume"))?.min(100);
                crate::music::set_player_volume(v).map_err(bad)?;
            }
            "sleep" => {
                let mut n = s.now.lock().unwrap();
                match b.minutes.filter(|m| *m > 0) {
                    Some(m) => {
                        let t = Instant::now() + Duration::from_secs(m as u64 * 60);
                        s.engine.set_sleep(Sleep::At(t));
                        n.sleep_label = format!("{m} min");
                        n.sleep_until = Some(t);
                    }
                    None => {
                        s.engine.set_sleep(Sleep::Off);
                        n.sleep_label.clear();
                        n.sleep_until = None;
                    }
                }
            }
            "sleep-chapter" => {
                s.engine.set_sleep(Sleep::EndOfChapter);
                let mut n = s.now.lock().unwrap();
                n.sleep_label = "End of chapter".into();
                n.sleep_until = None;
            }
            _ => return Err(bad("action: pause, resume, toggle, stop, seek, skip, next-chapter, prev-chapter, speed, volume, sleep, sleep-chapter")),
        }
        Ok(Json(status_json(&s)))
    })
    .await
}

#[derive(Deserialize)]
struct Finished {
    finished: bool,
}

async fn finished(Path(id): Path<String>, Json(b): Json<Finished>) -> R {
    blk(move |s| {
        let ix = s.index();
        let it = ix.item(&id).ok_or_else(nf)?;
        {
            let mut st = s.state.lock().unwrap();
            let x = st.item(&it.id);
            x.finished = b.finished;
            x.updated = store::now();
            if !b.finished {
                // "Mark as unplayed": back to the start.
                x.pos_ms = 0;
                x.chapter = 0;
                x.chapter_offset_ms = 0;
            }
        }
        s.save_state();
        Ok(Json(json!({ "ok": true })))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct BmBody {
    pos_ms: Option<u64>,
    note: String,
}

async fn bookmark_add(Path(id): Path<String>, Json(b): Json<BmBody>) -> R {
    blk(move |s| {
        let ix = s.index();
        let it = ix.item(&id).ok_or_else(nf)?;
        let pos = b.pos_ms.unwrap_or_else(|| {
            if s.now.lock().unwrap().item_id == id {
                s.pos_now()
            } else {
                0
            }
        });
        let ch = it
            .chapters
            .get(chapter_at(it, pos))
            .map(|c| {
                if c.part.is_empty() {
                    c.title.clone()
                } else {
                    format!("{} · {}", c.part, c.title)
                }
            })
            .unwrap_or_default();
        let bm = s.state.lock().unwrap().add_bookmark(&id, pos, &ch, &b.note);
        s.save_state();
        Ok(Json(json!(bm)))
    })
    .await
}

async fn bookmark_edit(Path(bid): Path<String>, Json(b): Json<BmBody>) -> R {
    blk(move |s| {
        let mut st = s.state.lock().unwrap();
        let bm = st
            .bookmarks
            .iter_mut()
            .find(|x| x.id == bid)
            .ok_or_else(nf)?;
        bm.note = b.note.trim().to_string();
        let v = json!(bm);
        drop(st);
        s.save_state();
        Ok(Json(v))
    })
    .await
}

async fn bookmark_del(Path(bid): Path<String>) -> R {
    blk(move |s| {
        s.state.lock().unwrap().bookmarks.retain(|b| b.id != bid);
        s.save_state();
        Ok(Json(json!({ "ok": true })))
    })
    .await
}

/// The drive manager: a drive went away or came back. Re-sync the library (the offline
/// copies stay, marked offline; nothing is rescanned that has not changed).
pub fn storage_changed() {
    if let Some(s) = SP.get() {
        s.rescan();
    }
}

/// Before a drive is ejected: pause Spoken if it is playing from the unit's local library
/// on that drive. Returns true when it paused.
pub fn release_path(mount: &str) -> bool {
    let Some(s) = SP.get() else { return false };
    let local = s.cfg.read().unwrap().local.dir_path().display().to_string();
    if !tbase_core::storage::under(&local, mount) || !is_playing() {
        return false;
    }
    let ix = s.index();
    let id = s.now.lock().unwrap().item_id.clone();
    let on_drive = ix
        .item(&id)
        .map(|it| it.copies.iter().any(|c| c.kind == "local" && !c.offline))
        .unwrap_or(false);
    if on_drive {
        s.pause("the drive was ejected");
    }
    on_drive
}

async fn rescan() -> R {
    let s = svc()?;
    s.rescan();
    Ok(Json(json!({ "scanning": true })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SettingsBody {
    skip_back_s: Option<u32>,
    skip_fwd_s: Option<u32>,
    smart_rewind: Option<bool>,
    default_speed: Option<f64>,
}

async fn settings_put(Json(b): Json<SettingsBody>) -> R {
    blk(move |s| {
        {
            let mut st = s.state.lock().unwrap();
            let x = &mut st.settings;
            if let Some(v) = b.skip_back_s {
                x.skip_back_s = v.clamp(5, 120);
            }
            if let Some(v) = b.skip_fwd_s {
                x.skip_fwd_s = v.clamp(5, 300);
            }
            if let Some(v) = b.smart_rewind {
                x.smart_rewind = v;
            }
            if let Some(v) = b.default_speed {
                x.default_speed = v.clamp(0.5, 3.0);
            }
        }
        s.save_state();
        Ok(Json(json!(s.state.lock().unwrap().settings)))
    })
    .await
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/spoken/library", get(library))
        .route("/spoken/browse", get(browse))
        .route("/spoken/items/{id}", get(item))
        .route("/spoken/items/{id}/cover", get(cover))
        .route("/spoken/collections/{id}/cover", get(collection_cover))
        .route("/spoken/series/{name}/cover", get(series_cover))
        .route("/spoken/items/{id}/finished", post(finished))
        .route("/spoken/items/{id}/bookmarks", post(bookmark_add))
        .route(
            "/spoken/bookmarks/{bid}",
            delete(bookmark_del).put(bookmark_edit),
        )
        .route("/spoken/status", get(status))
        .route("/spoken/play", post(play))
        .route("/spoken/control", post(control))
        .route("/spoken/scan", post(rescan))
        .route("/spoken/settings", axum::routing::put(settings_put))
        .merge(local::routes())
}

#[cfg(test)]
mod master_tests {
    use super::gain_of;

    #[test]
    fn spoken_gain_is_the_player_volume_curve() {
        // MPD's software mixer: (e^(p/25) - 1) / (e^4 - 1).
        assert_eq!(gain_of(100), 1.0);
        assert_eq!(gain_of(0), 0.0);
        let mpd = |p: f32| ((p / 25.0).exp() - 1.0) / ((4.0f32).exp() - 1.0);
        for p in [20u32, 40, 63, 88] {
            assert!((gain_of(p) - mpd(p as f32)).abs() < 1e-6, "{p}");
        }
        assert!(gain_of(63) < gain_of(88));
    }

    use super::StateWriter;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use tbase_music::spoken::store::{ListenState, Store};

    struct SlowStore {
        saved: Arc<Mutex<Vec<Vec<u8>>>>,
        busy: Arc<Mutex<u32>>,
        overlap: Arc<Mutex<bool>>,
    }

    impl Store for SlowStore {
        fn load(&self) -> Result<ListenState, String> {
            Ok(ListenState::default())
        }
        fn save(&self, s: &ListenState) -> Result<(), String> {
            {
                let mut b = self.busy.lock().unwrap();
                *b += 1;
                if *b > 1 {
                    *self.overlap.lock().unwrap() = true;
                }
            }
            // A busy SD card: the fsync waits behind other writes.
            std::thread::sleep(Duration::from_millis(400));
            self.saved.lock().unwrap().push(s.to_json());
            *self.busy.lock().unwrap() -= 1;
            Ok(())
        }
    }

    #[test]
    fn switching_players_never_waits_on_a_slow_state_write() {
        // Music <-> Spoken switching pauses Spoken (save on every pause) from request threads
        // and the arbiter's pause thread. A slow disk must not hold any of them.
        let saved = Arc::new(Mutex::new(vec![]));
        let busy = Arc::new(Mutex::new(0));
        let overlap = Arc::new(Mutex::new(false));
        let w = StateWriter::spawn(Box::new(SlowStore {
            saved: saved.clone(),
            busy,
            overlap: overlap.clone(),
        }));
        let mut last = ListenState::default();
        let t0 = Instant::now();
        for i in 0..6u64 {
            let mut s = ListenState::default();
            s.record("book", 1_000 * (i + 1), 100_000, (0, 0, 1));
            last = s.clone();
            w.queue(s);
        }
        assert!(
            t0.elapsed() < Duration::from_millis(100),
            "queueing waited on the disk: {:?}",
            t0.elapsed()
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if saved.lock().unwrap().last() == Some(&last.to_json()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let saved = saved.lock().unwrap();
        assert_eq!(
            saved.last(),
            Some(&last.to_json()),
            "the newest state is written last"
        );
        assert!(
            saved.len() < 6,
            "pending states coalesce ({} writes)",
            saved.len()
        );
        assert!(!*overlap.lock().unwrap(), "one writer at a time");
    }
}
