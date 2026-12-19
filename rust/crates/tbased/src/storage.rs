// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The drive manager (docs/storage.md): registered drives by filesystem UUID, mounted on
//! plug at a stable path after a filesystem check, safe eject, surprise-removal
//! detection, and the hooks that keep library items in place (offline) while a drive is
//! away. Privileged steps go through tbase-privd, which runs `tbase-storage-helper` (no sudo). The
//! state machine is `tbase_core::storage::step`; this module polls `lsblk` every two
//! seconds on its own thread (CPUs 0-2, never in a request path) and runs operations on
//! worker threads.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::Path as UrlPath;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tbase_core::storage::{self as model, Action, DriveCfg, Obs, Registry, Seen, State};

use crate::state::App;

pub(crate) mod drivetest;

pub const HELPER: &str = "/usr/local/sbin/tbase-storage-helper";
const POLL: Duration = Duration::from_secs(2);
const BUSY_WAIT: Duration = Duration::from_secs(15);

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/storage/drives", "Drives: registered (state, role, access, space, health, last check), new drives, ignored"),
    ("POST", "/api/v1/storage/drives", "Register a new drive {uuid, name, role, access, mount?}"),
    ("POST", "/api/v1/storage/drives/{id}/eject", "Safe eject {power_off?}: stop playback from it, wait for open files, unmount"),
    ("POST", "/api/v1/storage/drives/{id}/attach", "Check and mount a connected drive"),
    ("POST", "/api/v1/storage/drives/{id}/check", "Read-only filesystem check"),
    ("POST", "/api/v1/storage/drives/{id}/repair", "Repair the filesystem {confirm: true} (unmounts it while repairing)"),
    ("POST", "/api/v1/storage/drives/{id}/edit", "Rename or change role, access, auto-mount {name?, role?, access?, auto?}"),
    ("POST", "/api/v1/storage/drives/{id}/forget", "Unregister {confirm: true} (ejects first if mounted; files are not touched)"),
    ("POST", "/api/v1/storage/ignore", "Ignore a new drive {uuid} (or {uuid, undo: true})"),
    ("GET", "/api/v1/storage/drivetest", "Drive tests with human prompts: the cases, the running or last test (prompt, steps, outcome), recent reports (docs/drivetest.md)"),
    ("POST", "/api/v1/storage/drivetest", "Start a drive test {case, drive, confirm}: confirm repeats the drive name; never formats, never touches a protected drive"),
    ("POST", "/api/v1/storage/drivetest/confirm", "Answer a confirmation step {text}: the drive name, to go ahead with a repair"),
    ("POST", "/api/v1/storage/drivetest/abort", "Stop the running drive test"),
    ("GET", "/api/v1/storage/drivetest/reports/{id}", "A finished test's report: {json, text}"),
];

#[derive(Clone, Debug, Serialize)]
struct Rt {
    state: State,
    message: String,
    since: u64,
    busy: Option<String>,
    check: Option<Value>,
    health: String,
    #[serde(skip)]
    initialized: bool,
}

impl Default for Rt {
    fn default() -> Self {
        Rt {
            state: State::Offline,
            message: String::new(),
            since: now(),
            busy: None,
            check: None,
            health: "unknown".into(),
            initialized: false,
        }
    }
}

pub struct Mgr {
    app: Arc<App>,
    path: PathBuf,
    reg: Mutex<Registry>,
    rt: Mutex<BTreeMap<String, Rt>>,
    seen: Mutex<Vec<Seen>>,
    ro: Mutex<BTreeMap<String, bool>>,
}

static MGR: OnceLock<Arc<Mgr>> = OnceLock::new();

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ------------------------------------------------------------------ helper + system reads

fn helper(args: &[&str]) -> Result<Value, String> {
    use tbase_priv::{MountMode, StorageCmd as C};
    let a = |i: usize| args.get(i).map(|x| x.to_string()).unwrap_or_default();
    let cmd = match args.first().copied() {
        Some("check") => C::Check { uuid: a(1) },
        Some("repair") => C::Repair { uuid: a(1) },
        Some("mount") => C::Mount {
            uuid: a(1),
            path: a(2),
            mode: if a(3) == "rw" {
                MountMode::Rw
            } else {
                MountMode::Ro
            },
        },
        Some("unmount") => C::Unmount { uuid: a(1) },
        Some("unmount-stale") => C::UnmountStale { path: a(1) },
        Some("power-off") => C::PowerOff { uuid: a(1) },
        Some("busy") => C::Busy { path: a(1) },
        Some("smart") => C::Smart { uuid: a(1) },
        Some("udisks-rules") => C::UdisksRules {
            uuids: args[1..].iter().map(|x| x.to_string()).collect(),
        },
        Some("fstab-release") => C::FstabRelease { uuid: a(1) },
        _ => return Err("unknown drive operation".into()),
    };
    crate::privops::storage(cmd)
}

fn lsblk() -> Vec<Seen> {
    let o = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,PATH,UUID,LABEL,FSTYPE,SIZE,FSAVAIL,FSSIZE,MOUNTPOINT,TRAN,MODEL",
        ])
        .output();
    match o {
        Ok(o) if o.status.success() => model::parse_lsblk(&String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    }
}

/// Size and free bytes of the filesystem at `path`.
fn fs_space(path: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `s` a writable statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let f = s.f_frsize as u64;
    Some((s.f_blocks as u64 * f, s.f_bavail as u64 * f))
}

/// The system drive's data partition, when the unit runs the A/B layout: built-in storage
/// that needs no registering (it is never listed as a new drive).
fn system_data(ro: &BTreeMap<String, bool>) -> Value {
    if !ro.contains_key("/data") {
        return Value::Null;
    }
    let (size, avail) = fs_space("/data").unwrap_or((0, 0));
    json!({ "mount": "/data", "size": size, "avail": avail, "read_only": ro.get("/data").copied().unwrap_or(false) })
}

/// Mount point -> mounted read-only, from /proc/mounts.
fn mounts_ro() -> BTreeMap<String, bool> {
    std::fs::read_to_string("/proc/mounts")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 4).then(|| {
                (
                    f[1].replace("\\040", " "),
                    f[3].split(',').next() == Some("ro"),
                )
            })
        })
        .collect()
}

/// Drives ejected but still plugged in. Kept in the runtime directory (cleared at boot) so a
/// tbased restart, for example after an update, does not mount a drive the owner just ejected.
fn ejected_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("trillium-base-ejected")
}

fn ejected() -> Vec<String> {
    std::fs::read_to_string(ejected_path())
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn mark_ejected(uuid: &str, on: bool) {
    let mut v = ejected();
    let had = v.iter().any(|u| u == uuid);
    if on == had {
        return;
    }
    if on {
        v.push(uuid.to_string());
    } else {
        v.retain(|u| u != uuid);
    }
    let _ = std::fs::write(ejected_path(), v.join("\n"));
}

// ------------------------------------------------------------------ manager

impl Mgr {
    fn save(&self) -> Result<(), String> {
        let r = self.reg.lock().unwrap().clone();
        crate::paths::write_atomic(&self.path, r.to_toml().as_bytes())
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        // Keep the desktop automounter away from registered drives (background; may take a moment).
        let uuids: Vec<String> = r.drive.iter().map(|d| d.uuid.clone()).collect();
        std::thread::spawn(move || {
            let a: Vec<&str> = std::iter::once("udisks-rules")
                .chain(uuids.iter().map(|s| s.as_str()))
                .collect();
            let _ = helper(&a);
        });
        Ok(())
    }

    fn cfg(&self, id: &str) -> Result<DriveCfg, String> {
        let r = self.reg.lock().unwrap();
        r.get(id)
            .or_else(|| r.by_name(id))
            .cloned()
            .ok_or_else(|| format!("no registered drive {id:?}"))
    }

    fn seen(&self, uuid: &str) -> Option<Seen> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .find(|s| s.uuid.eq_ignore_ascii_case(uuid))
            .cloned()
    }

    fn set(&self, uuid: &str, st: State, msg: impl Into<String>) {
        let msg = msg.into();
        let mut rt = self.rt.lock().unwrap();
        let r = rt.entry(uuid.to_string()).or_default();
        if r.state != st {
            r.since = now();
        }
        r.state = st;
        r.message = msg;
    }

    /// Mark busy; refuses a second operation on the same drive.
    fn begin(&self, uuid: &str, op: &str, st: State) -> Result<(), String> {
        let mut rt = self.rt.lock().unwrap();
        let r = rt.entry(uuid.to_string()).or_default();
        if let Some(b) = &r.busy {
            return Err(format!(
                "the drive is busy ({b}); try again when it finishes"
            ));
        }
        r.busy = Some(op.to_string());
        r.state = st;
        r.since = now();
        r.message.clear();
        r.initialized = true;
        Ok(())
    }

    fn end(&self, uuid: &str) {
        if let Some(r) = self.rt.lock().unwrap().get_mut(uuid) {
            r.busy = None;
        }
    }

    fn notify(&self, cfg: &DriveCfg, online: bool) {
        let mount = cfg.mount_path();
        crate::music::storage_changed(&mount, online, &cfg.name);
        crate::spoken::storage_changed();
        self.app.event(
            "info",
            format!(
                "drive {}: {}",
                cfg.name,
                if online {
                    "attached; its library items are back"
                } else {
                    "not attached; its library items are shown offline"
                }
            ),
        );
    }

    fn poll(self: &Arc<Self>) {
        let seen = lsblk();
        let ro = mounts_ro();
        *self.seen.lock().unwrap() = seen.clone();
        *self.ro.lock().unwrap() = ro.clone();
        let reg = self.reg.lock().unwrap().clone();
        for cfg in reg.drive {
            let s = seen.iter().find(|s| s.uuid.eq_ignore_ascii_case(&cfg.uuid));
            let obs = Obs {
                present: s.is_some(),
                mounted_at: s.map(|s| s.mountpoint.clone()).unwrap_or_default(),
                mounted_ro: s
                    .and_then(|s| ro.get(&s.mountpoint).copied())
                    .unwrap_or(false),
            };
            let (prev, first) = {
                let mut rt = self.rt.lock().unwrap();
                let r = rt.entry(cfg.uuid.clone()).or_default();
                if r.busy.is_some() {
                    continue;
                }
                (r.state.clone(), !r.initialized)
            };
            if !obs.present {
                mark_ejected(&cfg.uuid, false);
            }
            let (st, act) = model::step(&prev, &obs, &cfg);
            {
                let mut rt = self.rt.lock().unwrap();
                let r = rt.get_mut(&cfg.uuid).unwrap();
                r.initialized = true;
                if r.state != st {
                    r.since = now();
                    if st == State::Foreign {
                        r.message = format!(
                            "Mounted by the system at {}. Attach moves it to {}.",
                            obs.mounted_at,
                            cfg.mount_path()
                        );
                    } else if st == State::ReadOnlyFallback && r.message.is_empty() {
                        r.message = "Mounted read-only (the system switched it after errors). Check, then Repair.".into();
                    } else if st == State::Online || st == State::Offline {
                        r.message.clear();
                    }
                    r.state = st.clone();
                }
            }
            if !first && prev != st {
                self.app.event(
                    if st == State::Removed { "warn" } else { "info" },
                    format!("drive {}: {}", cfg.name, model::label(&st)),
                );
            }
            if first && obs.present {
                // Health for drives that were already attached when tbased started.
                let (m, c) = (self.clone(), cfg.clone());
                std::thread::spawn(move || m.health(&c));
            }
            match act {
                Action::Attach => self.spawn_op(&cfg.uuid, "attach", |m, c| m.attach(c)),
                Action::CleanupStale => {
                    self.set(&cfg.uuid, State::Removed, "Unplugged without Eject. Plug it back in; it is checked before it is used. Next time, use Eject first.");
                    let _ = helper(&["unmount-stale", &cfg.mount_path()]);
                    if !first {
                        self.notify(&cfg, false);
                    }
                }
                Action::NotifyOffline if !first => self.notify(&cfg, false),
                _ => {}
            }
        }
    }

    fn spawn_op(
        self: &Arc<Self>,
        uuid: &str,
        op: &'static str,
        f: fn(&Arc<Mgr>, &DriveCfg) -> Result<(), String>,
    ) {
        let cfg = match self.cfg(uuid) {
            Ok(c) => c,
            Err(_) => return,
        };
        let st = match op {
            "eject" | "forget" => State::Ejecting,
            _ => State::Checking,
        };
        if self.begin(&cfg.uuid, op, st).is_err() {
            return;
        }
        let m = self.clone();
        std::thread::Builder::new()
            .name(format!("storage-{op}"))
            .spawn(move || {
                if let Err(e) = f(&m, &cfg) {
                    let cur = m.rt.lock().unwrap().get(&cfg.uuid).map(|r| r.state.clone());
                    // A failed eject leaves the drive as it was; anything else is an error.
                    if !matches!(cur, Some(State::Online) | Some(State::ReadOnlyFallback)) {
                        m.set(&cfg.uuid, State::Error, e.clone());
                    } else {
                        m.set(&cfg.uuid, cur.unwrap(), e.clone());
                    }
                    m.app
                        .event("warn", format!("drive {}: {op} failed: {e}", cfg.name));
                }
                m.end(&cfg.uuid);
            })
            .ok();
    }

    // -------------------------------------------------------------- operations

    fn attach(self: &Arc<Self>, cfg: &DriveCfg) -> Result<(), String> {
        mark_ejected(&cfg.uuid, false);
        let mount = cfg.mount_path();
        let s = self.seen(&cfg.uuid).ok_or("The drive is not connected.")?;
        if !s.mountpoint.is_empty() && s.mountpoint != mount {
            helper(&["unmount", &cfg.uuid]).map_err(|e| {
                format!(
                    "It is mounted at {} and could not be unmounted: {e}",
                    s.mountpoint
                )
            })?;
        }
        if s.mountpoint == mount {
            let ro = self
                .ro
                .lock()
                .unwrap()
                .get(&mount)
                .copied()
                .unwrap_or(false);
            let st = if cfg.writable() && ro {
                State::ReadOnlyFallback
            } else {
                State::Online
            };
            self.set(&cfg.uuid, st, "");
            return Ok(());
        }
        self.set(&cfg.uuid, State::Checking, "Checking the filesystem…");
        let (clean, note) = match helper(&["check", &cfg.uuid]) {
            Ok(v) => {
                let clean = v["clean"] == true;
                if let Some(r) = self.rt.lock().unwrap().get_mut(&cfg.uuid) {
                    r.check = Some(
                        json!({ "at": now(), "clean": clean, "output": v["output"], "fstype": v["fstype"] }),
                    );
                }
                (
                    clean,
                    if clean {
                        String::new()
                    } else {
                        "The check found problems, so it is mounted read-only. Use Repair to fix them.".to_string()
                    },
                )
            }
            Err(e) => (
                false,
                format!("The check could not run ({e}), so it is mounted read-only."),
            ),
        };
        let (mode, fallback) = model::mount_mode(cfg, clean);
        helper(&["mount", &cfg.uuid, &mount, mode]).map_err(|e| format!("Mount failed: {e}"))?;
        let st = if fallback {
            State::ReadOnlyFallback
        } else {
            State::Online
        };
        self.set(&cfg.uuid, st, note);
        self.health(cfg);
        self.notify(cfg, true);
        Ok(())
    }

    fn health(&self, cfg: &DriveCfg) {
        let h = helper(&["smart", &cfg.uuid])
            .ok()
            .and_then(|v| v["health"].as_str().map(String::from))
            .unwrap_or_else(|| "unknown".into());
        if let Some(r) = self.rt.lock().unwrap().get_mut(&cfg.uuid) {
            r.health = h;
        }
    }

    /// Stop playback from the drive and wait for open files to close.
    fn quiesce(&self, cfg: &DriveCfg) -> Result<(), String> {
        let mount = cfg.mount_path();
        if crate::music::release_path(&mount) {
            self.app.event(
                "info",
                format!(
                    "drive {}: stopped the player (it was playing from this drive)",
                    cfg.name
                ),
            );
        }
        if crate::spoken::release_path(&mount) {
            self.app.event(
                "info",
                format!(
                    "drive {}: paused Spoken (it was playing from this drive)",
                    cfg.name
                ),
            );
        }
        let end = Instant::now() + BUSY_WAIT;
        let me = std::process::id() as u64;
        loop {
            let v = helper(&["busy", &mount])?;
            let procs: Vec<String> = v["procs"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    if p["pid"].as_u64() == Some(me) {
                        "the console (a copy job)".to_string()
                    } else {
                        format!("{} (pid {})", p["name"].as_str().unwrap_or("?"), p["pid"])
                    }
                })
                .collect();
            if procs.is_empty() {
                return Ok(());
            }
            if Instant::now() > end {
                return Err(format!("The drive is still in use by {}. Stop that and try again; nothing was unmounted.", procs.join(", ")));
            }
            std::thread::sleep(Duration::from_millis(700));
        }
    }

    fn eject_inner(self: &Arc<Self>, cfg: &DriveCfg, power_off: bool) -> Result<String, String> {
        let s = self.seen(&cfg.uuid);
        let mounted = s.as_ref().is_some_and(|s| !s.mountpoint.is_empty());
        if s.is_none() {
            return Err("The drive is not connected.".into());
        }
        if mounted {
            if let Err(e) = self.quiesce(cfg) {
                let ro = self
                    .ro
                    .lock()
                    .unwrap()
                    .get(&cfg.mount_path())
                    .copied()
                    .unwrap_or(false);
                self.set(
                    &cfg.uuid,
                    if cfg.writable() && ro {
                        State::ReadOnlyFallback
                    } else {
                        State::Online
                    },
                    "",
                );
                return Err(e);
            }
            helper(&["unmount", &cfg.uuid]).map_err(|e| format!("Unmount failed: {e}"))?;
            self.notify(cfg, false);
        }
        let mut msg = "Safe to unplug.".to_string();
        if power_off {
            match helper(&["power-off", &cfg.uuid]) {
                Ok(v) if v["powered_off"] == true => msg = "Safe to unplug (the drive is powered off; unplug and plug it back in to use it again).".into(),
                _ => msg = "Safe to unplug (this drive's port could not be powered off).".into(),
            }
        }
        Ok(msg)
    }

    fn eject(self: &Arc<Self>, cfg: &DriveCfg, power_off: bool) -> Result<(), String> {
        let msg = self.eject_inner(cfg, power_off)?;
        mark_ejected(&cfg.uuid, true);
        self.set(&cfg.uuid, State::Ejected, msg);
        Ok(())
    }

    /// The state the drive is in when no operation runs (after a check).
    fn observed(&self, cfg: &DriveCfg) -> State {
        match self.seen(&cfg.uuid) {
            None => State::Offline,
            Some(s) if s.mountpoint == cfg.mount_path() => {
                let ro = self
                    .ro
                    .lock()
                    .unwrap()
                    .get(&s.mountpoint)
                    .copied()
                    .unwrap_or(false);
                if cfg.writable() && ro {
                    State::ReadOnlyFallback
                } else {
                    State::Online
                }
            }
            Some(s) if !s.mountpoint.is_empty() => State::Foreign,
            Some(_) => State::Idle,
        }
    }

    fn check(self: &Arc<Self>, cfg: &DriveCfg) -> Result<(), String> {
        let mounted = self
            .seen(&cfg.uuid)
            .is_some_and(|s| !s.mountpoint.is_empty());
        let msg = match helper(&["check", &cfg.uuid]) {
            Ok(v) => {
                let clean = v["clean"] == true;
                if let Some(x) = self.rt.lock().unwrap().get_mut(&cfg.uuid) {
                    x.check = Some(
                        json!({ "at": now(), "clean": clean, "output": v["output"], "fstype": v["fstype"], "while_mounted": mounted }),
                    );
                }
                if clean {
                    "Check: no problems found.".to_string()
                } else {
                    "Check: problems found. Repair fixes them (the drive is unmounted while it is repaired).".to_string()
                }
            }
            Err(e) => format!("Check failed: {e}"),
        };
        self.set(&cfg.uuid, self.observed(cfg), msg);
        self.health(cfg);
        Ok(())
    }

    fn repair(self: &Arc<Self>, cfg: &DriveCfg) -> Result<(), String> {
        let s = self.seen(&cfg.uuid).ok_or("The drive is not connected.")?;
        if !s.mountpoint.is_empty() {
            self.quiesce(cfg)?;
            helper(&["unmount", &cfg.uuid]).map_err(|e| format!("Unmount failed: {e}"))?;
            self.notify(cfg, false);
        }
        self.set(&cfg.uuid, State::Checking, "Repairing…");
        let v = helper(&["repair", &cfg.uuid]).map_err(|e| format!("Repair failed: {e}"))?;
        let fixed = v["clean"] == true;
        if let Some(x) = self.rt.lock().unwrap().get_mut(&cfg.uuid) {
            x.check = Some(
                json!({ "at": now(), "clean": fixed, "output": v["output"], "fstype": v["fstype"], "repair": true }),
            );
        }
        // Refresh what is mounted before attaching again.
        *self.seen.lock().unwrap() = lsblk();
        self.attach(cfg)?;
        if !fixed {
            return Err("Repair could not fix everything; the drive stays read-only. Copy what you need off it.".into());
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ setup

fn config_path(app: &App) -> PathBuf {
    app.paths.config.join("storage.toml")
}

/// First start: register drives that /etc/fstab mounts at the managed paths, so a unit
/// set up by hand moves to the manager without losing its mount point.
fn seed_from_fstab(seen: &[Seen]) -> Registry {
    let mut r = Registry::default();
    for l in std::fs::read_to_string("/etc/fstab")
        .unwrap_or_default()
        .lines()
    {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 4 || f[0].starts_with('#') {
            continue;
        }
        let Some(uuid) = f[0].strip_prefix("UUID=") else {
            continue;
        };
        let path = f[1];
        if path != model::LEGACY_MOUNT && !path.starts_with(&format!("{}/", model::MOUNT_ROOT)) {
            continue;
        }
        let label = seen
            .iter()
            .find(|s| s.uuid.eq_ignore_ascii_case(uuid))
            .map(|s| s.label.clone())
            .unwrap_or_default();
        let base = path.rsplit('/').next().unwrap_or("drive");
        let name = if model::valid_name(&label) {
            label
        } else {
            base.to_string()
        };
        let d = DriveCfg {
            uuid: uuid.to_string(),
            name,
            role: "library".into(),
            access: if f[3].split(',').any(|o| o == "ro") {
                "ro"
            } else {
                "rw"
            }
            .into(),
            mount: if path == model::LEGACY_MOUNT {
                path.to_string()
            } else {
                String::new()
            },
            auto: true,
        };
        let _ = r.upsert(d);
    }
    r
}

pub fn init(app: Arc<App>) {
    let path = config_path(&app);
    let m = Arc::new(Mgr {
        app: app.clone(),
        path: path.clone(),
        reg: Mutex::new(Registry::default()),
        rt: Mutex::new(BTreeMap::new()),
        seen: Mutex::new(Vec::new()),
        ro: Mutex::new(BTreeMap::new()),
    });
    let _ = MGR.set(m.clone());
    std::thread::Builder::new()
        .name("storage".into())
        .spawn(move || {
            let seen = lsblk();
            let reg = match std::fs::read_to_string(&path) {
                Ok(t) => Registry::parse(&t).unwrap_or_else(|e| {
                    m.app.event(
                        "warn",
                        format!(
                            "storage: {}: {e}; no drives are managed until it is fixed",
                            path.display()
                        ),
                    );
                    Registry::default()
                }),
                Err(_) => {
                    let r = seed_from_fstab(&seen);
                    *m.reg.lock().unwrap() = r.clone();
                    if m.save().is_ok() && !r.drive.is_empty() {
                        m.app.event(
                            "info",
                            format!(
                                "storage: registered {} drive(s) from /etc/fstab",
                                r.drive.len()
                            ),
                        );
                    }
                    r
                }
            };
            *m.reg.lock().unwrap() = reg.clone();
            // Drives the manager owns are not mounted by /etc/fstab any more (backup kept).
            for d in &reg.drive {
                if let Ok(v) = helper(&["fstab-release", &d.uuid]) {
                    if v["changed"] == true {
                        m.app.event(
                            "info",
                            format!(
                                "storage: {} moved out of /etc/fstab (backup {})",
                                d.name,
                                v["backup"].as_str().unwrap_or("")
                            ),
                        );
                    }
                }
            }
            // Still plugged in after an Eject before this restart: stay ejected.
            let ej = ejected();
            for d in &reg.drive {
                if ej.contains(&d.uuid)
                    && seen
                        .iter()
                        .any(|s| s.uuid.eq_ignore_ascii_case(&d.uuid) && s.mountpoint.is_empty())
                {
                    let mut rt = m.rt.lock().unwrap();
                    let r = rt.entry(d.uuid.clone()).or_default();
                    r.state = State::Ejected;
                    r.initialized = true;
                    r.since = now();
                    r.message = "Safe to unplug. Attach to use it again.".into();
                }
            }
            loop {
                m.poll();
                std::thread::sleep(POLL);
            }
        })
        .ok();
}

/// The registered drive whose mount point holds `path` (for "attach drive X" hints).
pub fn drive_for_path(path: &str) -> Option<Value> {
    let m = MGR.get()?;
    let reg = m.reg.lock().unwrap();
    let d = reg
        .drive
        .iter()
        .find(|d| model::under(path, &d.mount_path()))?;
    let st =
        m.rt.lock()
            .unwrap()
            .get(&d.uuid)
            .map(|r| r.state.clone())
            .unwrap_or(State::Offline);
    Some(json!({ "uuid": d.uuid, "name": d.name, "state": st, "label": model::label(&st) }))
}

// ------------------------------------------------------------------ API

type R = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn bad(e: impl ToString) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": e.to_string() })),
    )
}

fn mgr() -> Result<Arc<Mgr>, (StatusCode, Json<Value>)> {
    MGR.get()
        .cloned()
        .ok_or_else(|| bad("drive manager not started"))
}

fn status_json(m: &Mgr) -> Value {
    let reg = m.reg.lock().unwrap().clone();
    let seen = m.seen.lock().unwrap().clone();
    let ro = m.ro.lock().unwrap().clone();
    let rt = m.rt.lock().unwrap().clone();
    let drives: Vec<Value> = reg
        .drive
        .iter()
        .map(|d| {
            let s = seen.iter().find(|s| s.uuid.eq_ignore_ascii_case(&d.uuid));
            let r = rt.get(&d.uuid).cloned().unwrap_or_default();
            json!({
                "uuid": d.uuid, "name": d.name, "role": d.role, "access": d.access, "auto": d.auto,
                "mount": d.mount_path(), "state": r.state, "label": model::label(&r.state), "message": r.message,
                "since": r.since, "busy": r.busy, "check": r.check, "health": r.health,
                "connected": s.is_some(), "mounted_at": s.map(|s| s.mountpoint.clone()).unwrap_or_default(),
                "read_only": s.and_then(|s| ro.get(&s.mountpoint).copied()),
                "fstype": s.map(|s| s.fstype.clone()), "label_fs": s.map(|s| s.label.clone()), "model": s.map(|s| s.model.clone()),
                "size": s.map(|s| s.size), "avail": s.and_then(|s| s.fsavail), "fssize": s.and_then(|s| s.fssize),
            })
        })
        .collect();
    let new: Vec<Value> = seen
        .iter()
        .filter(|s| reg.get(&s.uuid).is_none() && !reg.ignored.iter().any(|u| u.eq_ignore_ascii_case(&s.uuid)))
        .map(|s| json!({ "uuid": s.uuid, "label": s.label, "fstype": s.fstype, "size": s.size, "model": s.model, "mounted_at": s.mountpoint, "read_only": ro.get(&s.mountpoint).copied(), "avail": s.fsavail }))
        .collect();
    let ignored: Vec<Value> = reg
        .ignored
        .iter()
        .map(|u| {
            let s = seen.iter().find(|s| s.uuid.eq_ignore_ascii_case(u));
            json!({ "uuid": u, "connected": s.is_some(), "label": s.map(|s| s.label.clone()) })
        })
        .collect();
    json!({ "drives": drives, "new": new, "ignored": ignored, "system_data": system_data(&ro), "helper": Path::new(HELPER).exists() && tbase_priv::client::available(), "roles": model::ROLES })
}

async fn get_all() -> R {
    let m = mgr()?;
    Ok(Json(status_json(&m)))
}

#[derive(Deserialize)]
struct AddBody {
    uuid: String,
    name: String,
    #[serde(default = "lib")]
    role: String,
    #[serde(default = "ro")]
    access: String,
    #[serde(default)]
    mount: String,
}
fn lib() -> String {
    "library".into()
}
fn ro() -> String {
    "ro".into()
}

async fn add(Json(b): Json<AddBody>) -> R {
    let m = mgr()?;
    let s = m
        .seen(&b.uuid)
        .ok_or_else(|| bad("That drive is not connected."))?;
    let d = DriveCfg {
        uuid: s.uuid.clone(),
        name: b.name.trim().to_string(),
        role: b.role,
        access: b.access,
        mount: b.mount,
        auto: true,
    };
    m.reg.lock().unwrap().upsert(d.clone()).map_err(bad)?;
    m.save().map_err(bad)?;
    m.app.event(
        "info",
        format!("drive {} registered ({}, {})", d.name, d.role, d.access),
    );
    if s.mountpoint.is_empty() {
        m.spawn_op(&d.uuid, "attach", |m, c| m.attach(c));
    } else {
        m.set(
            &d.uuid,
            State::Foreign,
            format!(
                "Mounted by the system at {}. Attach moves it to {}.",
                s.mountpoint,
                d.mount_path()
            ),
        );
    }
    Ok(Json(status_json(&m)))
}

#[derive(Deserialize, Default)]
struct OpBody {
    #[serde(default)]
    power_off: Option<bool>,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    access: Option<String>,
    #[serde(default)]
    auto: Option<bool>,
}

async fn op(UrlPath((id, action)): UrlPath<(String, String)>, body: Option<Json<OpBody>>) -> R {
    let m = mgr()?;
    let b = body.map(|Json(b)| b).unwrap_or_default();
    let cfg = m.cfg(&id).map_err(bad)?;
    match action.as_str() {
        "eject" => {
            let po = b.power_off.unwrap_or(true);
            if po {
                start(&m, &cfg, "eject", |m, c| m.eject(c, true))?;
            } else {
                start(&m, &cfg, "eject", |m, c| m.eject(c, false))?;
            }
        }
        "attach" => {
            if m.seen(&cfg.uuid).is_none() {
                return Err(bad("The drive is not connected. If you ejected it with power-off, unplug it and plug it back in."));
            }
            start(&m, &cfg, "attach", |m, c| m.attach(c))?;
        }
        "check" => start(&m, &cfg, "check", |m, c| m.check(c))?,
        "repair" => {
            if !b.confirm {
                return Err(bad(
                    "Repair changes the filesystem. Send confirm: true to go ahead.",
                ));
            }
            start(&m, &cfg, "repair", |m, c| m.repair(c))?;
        }
        "edit" => {
            let mut d = cfg.clone();
            if let Some(n) = b.name {
                let n = n.trim().to_string();
                if n != d.name && d.mount.is_empty() {
                    // Keep the mount point stable: library sources refer to it.
                    d.mount = d.mount_path();
                }
                d.name = n;
            }
            if let Some(r) = b.role {
                d.role = r;
            }
            if let Some(a) = b.access {
                d.access = a;
            }
            if let Some(a) = b.auto {
                d.auto = a;
            }
            m.reg.lock().unwrap().upsert(d.clone()).map_err(bad)?;
            m.save().map_err(bad)?;
            if d.access != cfg.access {
                m.set(&d.uuid, m.rt.lock().unwrap().get(&d.uuid).map(|r| r.state.clone()).unwrap_or(State::Offline), "Access changes apply the next time the drive is attached (Eject, then Attach).");
            }
        }
        "forget" => {
            if !b.confirm {
                return Err(bad("Forget unregisters the drive (its files are not touched). Send confirm: true to go ahead."));
            }
            start(&m, &cfg, "forget", forget_op)?;
        }
        _ => return Err(bad("unknown action")),
    }
    Ok(Json(status_json(&m)))
}

/// Unregister a drive (ejecting it first if it is mounted at its own mount point). Files are
/// not touched.
fn forget_op(m: &Arc<Mgr>, c: &DriveCfg) -> Result<(), String> {
    let mounted_ours = m
        .seen(&c.uuid)
        .is_some_and(|s| s.mountpoint == c.mount_path());
    if mounted_ours {
        m.eject_inner(c, false)?;
    }
    m.reg.lock().unwrap().drive.retain(|d| d.uuid != c.uuid);
    m.save()?;
    m.rt.lock().unwrap().remove(&c.uuid);
    m.app.event("info", format!("drive {} forgotten", c.name));
    Ok(())
}

fn start(
    m: &Arc<Mgr>,
    cfg: &DriveCfg,
    op: &'static str,
    f: fn(&Arc<Mgr>, &DriveCfg) -> Result<(), String>,
) -> Result<(), (StatusCode, Json<Value>)> {
    if let Some(b) =
        m.rt.lock()
            .unwrap()
            .get(&cfg.uuid)
            .and_then(|r| r.busy.clone())
    {
        return Err((
            StatusCode::CONFLICT,
            Json(
                json!({ "error": format!("The drive is busy ({b}). Try again when it finishes.") }),
            ),
        ));
    }
    m.spawn_op(&cfg.uuid, op, f);
    Ok(())
}

#[derive(Deserialize)]
struct IgnoreBody {
    uuid: String,
    #[serde(default)]
    undo: bool,
}

async fn ignore(Json(b): Json<IgnoreBody>) -> R {
    let m = mgr()?;
    if !model::valid_uuid(&b.uuid) {
        return Err(bad("bad filesystem id"));
    }
    {
        let mut r = m.reg.lock().unwrap();
        r.ignored.retain(|u| !u.eq_ignore_ascii_case(&b.uuid));
        if !b.undo {
            r.ignored.push(b.uuid.clone());
        }
    }
    m.save().map_err(bad)?;
    Ok(Json(status_json(&m)))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/storage/drives", get(get_all).post(add))
        .route("/storage/drives/{id}/{action}", post(op))
        .route("/storage/ignore", post(ignore))
        .merge(drivetest::routes())
}
