// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Spoken: review the libraries and pull items to the Pi-local library.
//!
//! `/spoken/local` reports the drive, the cap and the copy queue. `plan` says what a pull would
//! do and whether it fits; `pull` queues it (one worker, one item at a time, files copied under
//! `taskset -c 0-2 nice -n 19 ionice -c3`); `tier` pins or unpins; `remove` deletes local copies.
//! The archive is only ever read. Logic and tests live in `tbase_music::spoken::local`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tbase_music::spoken::local::{self as lc, Manifest, Progress};

use super::{bad, blk, Spoken, R};
use crate::state::App;

#[derive(Clone)]
pub struct Task {
    pub id: String,
    pub title: String,
    /// `temp` or `pinned`.
    pub tier: String,
}

#[derive(Clone)]
pub struct Done {
    pub id: String,
    pub title: String,
    pub tier: String,
    pub ok: bool,
    pub msg: String,
    pub at: u64,
}

#[derive(Default)]
pub struct Inner {
    pub queue: VecDeque<Task>,
    pub current: Option<(Task, Progress)>,
    pub done: VecDeque<Done>,
    pub running: bool,
}

#[derive(Default)]
pub struct Jobs {
    pub inner: Mutex<Inner>,
    pub cancel: AtomicBool,
    /// Serialises manifest read-modify-write.
    pub manifest: Mutex<()>,
}

/// The drive's manifest, refreshing the SD-card copy (`<dir>/manifest-cache.json`) while
/// the drive is attached and falling back to that copy while it is not.
pub fn load_manifest(dir: &std::path::Path, l: &tbase_music::spoken::config::Local) -> Manifest {
    let cache = dir.join("manifest-cache.json");
    if l.available() {
        let m = Manifest::load(&l.manifest_path());
        if let Ok(b) = std::fs::read(l.manifest_path()) {
            if std::fs::read(&cache).ok().as_deref() != Some(b.as_slice()) {
                let _ = crate::paths::write_atomic_cache(&cache, &b);
            }
        }
        m
    } else if cache.exists() {
        Manifest::load(&cache)
    } else {
        Manifest::default()
    }
}

impl Spoken {
    /// The drive's manifest. A copy is kept on the SD card so that, while the drive is not
    /// attached, its items stay in the library (marked offline) instead of vanishing.
    pub fn manifest(&self) -> Manifest {
        let l = self.cfg.read().unwrap().local.clone();
        load_manifest(&self.dir, &l)
    }

    /// Read-modify-write the manifest; `f` returns whether to save.
    pub fn with_manifest<T>(
        &self,
        f: impl FnOnce(&mut Manifest) -> (T, bool),
    ) -> Result<T, String> {
        let _g = self.jobs.manifest.lock().unwrap();
        let l = self.cfg.read().unwrap().local.clone();
        if !l.available() {
            return Err(format!(
                "{} is not there (the drive is not mounted)",
                l.dir_path().display()
            ));
        }
        let mut m = Manifest::load(&l.manifest_path());
        let (v, save) = f(&mut m);
        if save {
            m.save(&l.manifest_path())?;
        }
        Ok(v)
    }

    /// Re-derive each item's local copies from the manifest and the drive, without a rescan.
    pub fn refresh_local(&self) {
        let cfg = self.cfg.read().unwrap().clone();
        let mf = self.manifest();
        let mut ix = (*self.index()).clone();
        tbase_music::spoken::local::sync_index(&mut ix, &cfg, &mf);
        *self.index.write().unwrap() = Arc::new(ix.clone());
        self.covers.lock().unwrap().clear();
        let _ = crate::paths::write_atomic_cache(
            &self.dir.join("index.json"),
            &serde_json::to_vec(&ix).unwrap_or_default(),
        );
    }

    /// The item playing now (never evicted or removed while it plays).
    fn playing_id(&self) -> Option<String> {
        let n = self.now.lock().unwrap();
        (n.playing && !n.test).then(|| n.item_id.clone())
    }

    /// Note a play of a local temporary copy so eviction goes oldest-use first.
    pub fn touch_local(&self, id: &str) {
        let _ = self.with_manifest(|m| match m.items.get_mut(id) {
            Some(e) => {
                e.last_used = lc::now();
                ((), true)
            }
            None => ((), false),
        });
    }

    pub fn kick(self: &Arc<Self>) {
        {
            let mut g = self.jobs.inner.lock().unwrap();
            if g.running || g.queue.is_empty() {
                return;
            }
            g.running = true;
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("spoken-pull".into())
            .spawn(move || me.work())
            .ok();
    }

    fn work(self: Arc<Self>) {
        loop {
            let task = {
                let mut g = self.jobs.inner.lock().unwrap();
                match g.queue.pop_front() {
                    Some(t) => {
                        g.current = Some((
                            t.clone(),
                            Progress {
                                item_id: t.id.clone(),
                                title: t.title.clone(),
                                phase: "starting".into(),
                                ..Default::default()
                            },
                        ));
                        t
                    }
                    None => {
                        g.running = false;
                        g.current = None;
                        return;
                    }
                }
            };
            let res = self.do_task(&task);
            let cancelled = self.jobs.cancel.swap(false, Ordering::Relaxed);
            let (ok, msg) = match res {
                Ok(m) => (true, m),
                Err(e) => (false, if cancelled { "cancelled".into() } else { e }),
            };
            self.app.event(
                if ok { "info" } else { "warn" },
                format!(
                    "spoken: {} {}: {}",
                    if task.tier == "pinned" {
                        "pin"
                    } else {
                        "keep offline"
                    },
                    task.title,
                    msg
                ),
            );
            let mut g = self.jobs.inner.lock().unwrap();
            g.done.push_front(Done {
                id: task.id,
                title: task.title,
                tier: task.tier,
                ok,
                msg,
                at: lc::now(),
            });
            g.done.truncate(40);
            g.current = None;
        }
    }

    fn do_task(self: &Arc<Self>, t: &Task) -> Result<String, String> {
        let cfg = self.cfg.read().unwrap().clone();
        let existing = self.manifest().items.get(&t.id).cloned();
        if let Some(e) = existing {
            if e.tier == t.tier || e.tier == "pinned" {
                return Ok(format!("already {}", e.tier));
            }
            self.with_manifest(|m| {
                if let Some(x) = m.items.get_mut(&t.id) {
                    x.tier = "pinned".into();
                }
                ((), true)
            })?;
            self.refresh_local();
            return Ok("pinned (the temporary copy became the archive copy)".into());
        }
        let ix = self.index();
        let me = self.clone();
        let tid = t.id.clone();
        let mut on = |p: &Progress| {
            if let Some((_, cur)) = me.jobs.inner.lock().unwrap().current.as_mut() {
                *cur = p.clone();
            }
        };
        let entry = lc::pull_item(&cfg, &ix, &t.id, &t.tier, &self.jobs.cancel, &mut on)?;
        let bytes = entry.bytes;
        let keep = [tid.clone(), self.playing_id().unwrap_or_default()];
        let evicted = self.with_manifest(|m| {
            m.items.insert(tid.clone(), entry);
            let gone = if t.tier == "temp" {
                lc::evict(&cfg.local, m, &keep)
            } else {
                vec![]
            };
            (gone, true)
        })?;
        self.refresh_local();
        Ok(format!(
            "{} copied and verified{}",
            lc::human(bytes),
            if evicted.is_empty() {
                String::new()
            } else {
                format!(
                    "; evicted {} older temporary cop{}",
                    evicted.len(),
                    if evicted.len() == 1 { "y" } else { "ies" }
                )
            }
        ))
    }
}

fn ids_of(v: &Value) -> Vec<String> {
    v.get("item_ids")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn mode_of(v: &Value) -> Result<String, (axum::http::StatusCode, Json<Value>)> {
    match v.get("mode").and_then(|m| m.as_str()).unwrap_or("temp") {
        m @ ("temp" | "pinned") => Ok(m.to_string()),
        _ => Err(bad("mode: temp or pinned")),
    }
}

fn jobs_json(s: &Spoken) -> Value {
    let g = s.jobs.inner.lock().unwrap();
    json!({
        "running": g.running,
        "current": g.current.as_ref().map(|(t, p)| json!({ "item_id": t.id, "title": t.title, "tier": t.tier, "phase": p.phase, "file": p.file, "files_done": p.files_done, "files_total": p.files_total, "bytes_done": p.bytes_done, "bytes_total": p.bytes_total })),
        "queue": g.queue.iter().map(|t| json!({ "item_id": t.id, "title": t.title, "tier": t.tier })).collect::<Vec<_>>(),
        "done": g.done.iter().map(|d| json!({ "item_id": d.id, "title": d.title, "tier": d.tier, "ok": d.ok, "message": d.msg, "at": d.at })).collect::<Vec<_>>(),
    })
}

pub fn status_value(s: &Spoken) -> Value {
    let cfg = s.cfg.read().unwrap().clone();
    let mf = s.manifest();
    let st = lc::status(&cfg.local, &mf);
    // Which registered drive to attach when the local library is offline.
    let drive = crate::storage::drive_for_path(&cfg.local.dir_path().display().to_string());
    json!({ "local": st, "jobs": jobs_json(s), "drive": drive })
}

async fn local_status() -> R {
    blk(|s| Ok(Json(status_value(&s)))).await
}

async fn plan(Json(b): Json<Value>) -> R {
    blk(move |s| {
        let mode = mode_of(&b)?;
        let cfg = s.cfg.read().unwrap().clone();
        let p = lc::plan(&cfg, &s.index(), &ids_of(&b), &mode, &s.manifest());
        Ok(Json(serde_json::to_value(p).map_err(bad)?))
    })
    .await
}

async fn pull(Json(b): Json<Value>) -> R {
    blk(move |s| {
        let mode = mode_of(&b)?;
        let cfg = s.cfg.read().unwrap().clone();
        let ix = s.index();
        let p = lc::plan(&cfg, &ix, &ids_of(&b), &mode, &s.manifest());
        if !p.available {
            return Err(bad(p.message));
        }
        if !p.fits && p.copy_bytes > 0 {
            return Err(bad(p.message));
        }
        let mut queued = 0;
        {
            let mut g = s.jobs.inner.lock().unwrap();
            for it in p
                .items
                .iter()
                .filter(|i| i.action == "copy" || i.action == "promote")
            {
                let busy = g.queue.iter().any(|t| t.id == it.id)
                    || g.current.as_ref().is_some_and(|(t, _)| t.id == it.id);
                if !busy {
                    g.queue.push_back(Task {
                        id: it.id.clone(),
                        title: it.title.clone(),
                        tier: mode.clone(),
                    });
                    queued += 1;
                }
            }
        }
        s.jobs.cancel.store(false, Ordering::Relaxed);
        s.kick();
        Ok(Json(
            json!({ "queued": queued, "plan": p, "jobs": jobs_json(&s) }),
        ))
    })
    .await
}

async fn cancel() -> R {
    blk(|s| {
        s.jobs.inner.lock().unwrap().queue.clear();
        if s.jobs.inner.lock().unwrap().running {
            s.jobs.cancel.store(true, Ordering::Relaxed);
        }
        Ok(Json(jobs_json(&s)))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RemoveBody {
    item_ids: Vec<String>,
    /// A pinned (archive) copy is only removed when this is set.
    pinned_ok: bool,
}

async fn remove(Json(b): Json<RemoveBody>) -> R {
    blk(move |s| {
        let cfg = s.cfg.read().unwrap().clone();
        let lroot = cfg.local.root();
        let playing = s.playing_id();
        let mut results = vec![];
        for id in &b.item_ids {
            let r = s.with_manifest(|m| {
                let Some(e) = m.items.get(id).cloned() else {
                    return (Err("no managed local copy".to_string()), false);
                };
                if playing.as_deref() == Some(id.as_str()) {
                    return (Err("playing now".to_string()), false);
                }
                if e.tier == "pinned" && !b.pinned_ok {
                    return (
                        Err("pinned (archive) copy: confirm to remove it".to_string()),
                        false,
                    );
                }
                match lc::remove_entry(&lroot, &e, &m.items) {
                    Ok(freed) => {
                        m.items.remove(id);
                        (Ok(freed), true)
                    }
                    Err(er) => (Err(er), false),
                }
            });
            match r.and_then(|x| x) {
                Ok(freed) => {
                    results.push(json!({ "item_id": id, "ok": true, "freed_bytes": freed }))
                }
                Err(e) => results.push(json!({ "item_id": id, "ok": false, "error": e })),
            }
        }
        s.refresh_local();
        Ok(Json(json!({ "results": results })))
    })
    .await
}

/// Pin (`pinned`) or unpin (`temp`) existing local copies without copying anything.
async fn tier(Json(b): Json<Value>) -> R {
    blk(move |s| {
        let t = mode_of(&b)?;
        let cfg = s.cfg.read().unwrap().clone();
        let ids = ids_of(&b);
        let keep: Vec<String> = ids.iter().cloned().chain(s.playing_id()).collect();
        let n = s
            .with_manifest(|m| {
                let mut n = 0;
                for id in &ids {
                    if let Some(e) = m.items.get_mut(id) {
                        if e.tier != t {
                            e.tier = t.clone();
                            n += 1;
                        }
                    }
                }
                if t == "temp" {
                    lc::evict(&cfg.local, m, &keep);
                }
                (n, true)
            })
            .map_err(bad)?;
        s.refresh_local();
        Ok(Json(json!({ "changed": n })))
    })
    .await
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/spoken/local", get(local_status))
        .route("/spoken/local/plan", post(plan))
        .route("/spoken/local/pull", post(pull))
        .route("/spoken/local/cancel", post(cancel))
        .route("/spoken/local/remove", post(remove))
        .route("/spoken/local/tier", post(tier))
}
