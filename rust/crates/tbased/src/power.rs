// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Restart and shut down the unit from the console (Settings > Unit and /recovery).
//!
//! These act on the unit itself. They are not the per-feature soft resets
//! (/api/v1/recovery/reset/{feature}) and not "Restart console service"
//! (/api/v1/recovery/restart), which only restarts tbased.
//!
//! - Every request needs the pairing token and passes the Host/Origin guard, like the rest
//!   of the API, and a POST must carry {"confirm": true}.
//! - The privileged step goes only through tbase-privd (Power { action }), whose allow-list
//!   is exactly reboot and poweroff. tbased never calls sudo or systemctl itself.
//! - A request is refused while an update, firmware flash, drive check, repair, drive test
//!   or library copy runs, and a second request is refused while one is pending.
//! - The reply is sent first; then audio is stopped gracefully (fade-out, recording closed),
//!   the disks are synced and the helper is asked.
//! - tbase-privd is root-owned and comes from the OS image, not from an app-only release.
//!   An older helper answers Ping without the "power" feature; the API and the console then
//!   say that the installed helper does not support these controls.

use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tbase_priv::{PowerAction, Request};

use crate::state::App;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/api/v1/system/power", "Restart and shut down the unit: whether the installed privileged helper supports it, any pending action, and operations that would refuse it"),
    ("POST", "/api/v1/system/power/restart", "{confirm: true} restart the unit. Refused without confirm, while an update, firmware flash, drive check, repair, drive test or library copy runs, or while another power action is pending"),
    ("POST", "/api/v1/system/power/shutdown", "{confirm: true} shut down the unit (it must be powered on physically afterwards). Same refusals as restart"),
];

/// What the unit is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Restart,
    Shutdown,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Action::Restart => "restart",
            Action::Shutdown => "shutdown",
        }
    }

    fn helper(self) -> PowerAction {
        match self {
            Action::Restart => PowerAction::Reboot,
            Action::Shutdown => PowerAction::Poweroff,
        }
    }
}

/// Whether the installed privileged helper can restart or shut down the unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Support {
    Supported { version: String },
    Unsupported { reason: String },
}

/// The privileged side, behind a trait so tests use a mock and never touch the unit.
pub trait Executor: Send + Sync {
    fn support(&self) -> Support;
    /// Ask for the action. Ok means the helper queued it.
    fn execute(&self, action: Action) -> Result<(), String>;
    /// Flush cached writes to disk.
    fn sync(&self);
}

/// The real executor: tbase-privd only.
pub struct PrivdExecutor;

/// Set by the tbased binary at start: power actions stay off unless the process runs as a
/// systemd service on a Trillium Base image. A copy started by hand (development, tests,
/// a preview on another computer) can never restart or shut down its host.
static GUARD_MANUAL_START: AtomicBool = AtomicBool::new(false);

pub fn guard_manual_starts() {
    GUARD_MANUAL_START.store(true, Ordering::SeqCst);
}

/// Why a hand-started console may not act on its host, if it may not.
pub fn manual_start_block() -> Option<String> {
    if !GUARD_MANUAL_START.load(Ordering::SeqCst) {
        return None;
    }
    if !crate::sdnotify::under_systemd() {
        return Some(
            "this console was started by hand, not by systemd, so restart and shut down are disabled here"
                .into(),
        );
    }
    if !std::path::Path::new("/etc/trillium-release").exists() {
        return Some(
            "this computer is not a Trillium Base image, so restart and shut down are disabled here"
                .into(),
        );
    }
    None
}

impl Executor for PrivdExecutor {
    fn support(&self) -> Support {
        if let Some(reason) = manual_start_block() {
            return Support::Unsupported { reason };
        }
        if !tbase_priv::client::available() {
            return Support::Unsupported {
                reason: "The privileged helper (tbase-privd) is not installed on this unit. Restart and shut down from the console need the helper, which comes with the OS image or the privilege-separation setup, not with an app update.".into(),
            };
        }
        match crate::privops::call(
            tbase_core::authz::Capability::Update,
            Request::Ping,
            None,
            Duration::from_secs(10),
        ) {
            Ok(v) => {
                let has = v["features"]
                    .as_array()
                    .is_some_and(|f| f.iter().any(|x| x == tbase_priv::FEATURE_POWER));
                if has {
                    Support::Supported {
                        version: v["version"].as_str().unwrap_or("").to_string(),
                    }
                } else {
                    Support::Unsupported {
                        reason: format!(
                            "The installed privileged helper (tbase-privd {}) does not support restart and shut down from the console. It is updated with the OS image or the privilege-separation setup, not by an app update.",
                            v["version"].as_str().unwrap_or("of unknown version")
                        ),
                    }
                }
            }
            Err(e) => Support::Unsupported {
                reason: format!("The privileged helper (tbase-privd) did not answer: {e}"),
            },
        }
    }

    fn execute(&self, action: Action) -> Result<(), String> {
        if let Some(reason) = manual_start_block() {
            return Err(reason);
        }
        crate::privops::call(
            tbase_core::authz::Capability::Update,
            Request::Power {
                action: action.helper(),
            },
            None,
            Duration::from_secs(30),
        )
        .map(|_| ())
    }

    fn sync(&self) {
        // SAFETY: sync(2) takes no arguments and cannot fail.
        unsafe { libc::sync() };
    }
}

fn executor() -> &'static dyn Executor {
    static E: PrivdExecutor = PrivdExecutor;
    &E
}

// ------------------------------------------------------------------------------ pending

struct Pending {
    action: Action,
    /// Held until the action runs, so an update cannot start in between.
    _update_lock: Option<std::fs::File>,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);

fn pending_action() -> Option<Action> {
    PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|p| p.action)
}

fn clear_pending() {
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

// ------------------------------------------------------------------------------ blockers

/// The updater's state directory (same rule as `trillium-base update`).
fn update_state_dir() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                .join(".local/share")
        });
    base.join("trillium-base/updates")
}

/// Try to take the updater's lock (the timer, the console and the CLI share it).
/// Ok(Some(file)): held by us. Err: an update runs.
fn take_update_lock() -> Result<Option<std::fs::File>, ()> {
    let dir = update_state_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return Ok(None);
    }
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("lock"))
    {
        Ok(f) => f,
        Err(_) => return Ok(None),
    };
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(());
    }
    Ok(Some(f))
}

/// Operations that must not be interrupted. Empty when none runs.
pub fn blockers() -> Vec<String> {
    let mut out = Vec::new();
    if take_update_lock().is_err() {
        out.push("a software update is running".to_string());
    }
    if crate::firmware::job_is_running() {
        out.push("a firmware update is running".to_string());
    }
    out.extend(crate::storage::busy_drives());
    if crate::storage::drivetest::is_running() {
        out.push("a drive test is running".to_string());
    }
    if crate::music::library_jobs_running() {
        out.push("a library copy or check is running".to_string());
    }
    out
}

// ------------------------------------------------------------------------------ handlers

type Err = (StatusCode, Json<Value>);

fn refuse(code: StatusCode, msg: impl Into<String>) -> Err {
    (code, Json(json!({ "ok": false, "error": msg.into() })))
}

#[derive(Deserialize, Default)]
pub struct Confirm {
    #[serde(default)]
    pub confirm: bool,
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/system/power", get(status))
        .route("/system/power/restart", post(restart))
        .route("/system/power/shutdown", post(shutdown))
}

fn status_json(support: Support, pending: Option<Action>, blockers: Vec<String>) -> Value {
    let (supported, reason, version) = match support {
        Support::Supported { version } => (true, None, Some(version)),
        Support::Unsupported { reason } => (false, Some(reason), None),
    };
    json!({
        "ok": true,
        "supported": supported,
        "reason": reason,
        "helper_version": version,
        "pending": pending.map(Action::name),
        "blockers": blockers,
    })
}

async fn status() -> Json<Value> {
    let v = tokio::task::spawn_blocking(|| {
        status_json(executor().support(), pending_action(), blockers())
    })
    .await
    .unwrap_or_else(|e| json!({ "ok": false, "error": e.to_string() }));
    Json(v)
}

async fn restart(
    State(app): State<Arc<App>>,
    body: Option<Json<Confirm>>,
) -> Result<Json<Value>, Err> {
    request(app, Action::Restart, body, executor()).await
}

async fn shutdown(
    State(app): State<Arc<App>>,
    body: Option<Json<Confirm>>,
) -> Result<Json<Value>, Err> {
    request(app, Action::Shutdown, body, executor()).await
}

/// Check everything, answer, then act after a short delay so the reply reaches the browser.
pub async fn request(
    app: Arc<App>,
    action: Action,
    body: Option<Json<Confirm>>,
    exec: &'static dyn Executor,
) -> Result<Json<Value>, Err> {
    if !body.map(|Json(b)| b.confirm).unwrap_or(false) {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            format!(
                "{} needs an explicit confirmation ({{\"confirm\": true}}); nothing was done",
                action.name()
            ),
        ));
    }
    // Claim the pending slot first, so two requests at once cannot both pass.
    {
        let mut p = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = p.as_ref() {
            return Err(refuse(
                StatusCode::CONFLICT,
                format!(
                    "a {} of the unit is already pending; this request was ignored",
                    p.action.name()
                ),
            ));
        }
        *p = Some(Pending {
            action,
            _update_lock: None,
        });
    }
    let checked = tokio::task::spawn_blocking(move || {
        if let Support::Unsupported { reason } = exec.support() {
            return Err(refuse(StatusCode::CONFLICT, reason));
        }
        let b = blockers();
        if !b.is_empty() {
            return Err(refuse(
                StatusCode::CONFLICT,
                format!(
                    "{} refused: {}. Try again when it finishes.",
                    action.name(),
                    b.join("; ")
                ),
            ));
        }
        // Hold the updater lock from here until the action runs.
        match take_update_lock() {
            Ok(l) => Ok(l),
            Err(()) => Err(refuse(
                StatusCode::CONFLICT,
                format!(
                    "{} refused: a software update is running. Try again when it finishes.",
                    action.name()
                ),
            )),
        }
    })
    .await
    .unwrap_or_else(|e| {
        Err(refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("check failed: {e}"),
        ))
    });
    let lock = match checked {
        Ok(l) => l,
        Err(e) => {
            clear_pending();
            return Err(e);
        }
    };
    if let Some(p) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        p._update_lock = lock;
    }
    app.event(
        "warn",
        format!("unit {}: requested from the console", action.name()),
    );
    let a = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let _ = tokio::task::spawn_blocking(move || perform(&a, action, exec)).await;
    });
    Ok(Json(json!({
        "ok": true,
        "action": action.name(),
        "pending": true,
        "message": match action {
            Action::Restart => "The unit is restarting. The console reconnects when it is back.",
            Action::Shutdown => "The unit is shutting down. Wait until its activity light stops, then it is safe to unplug. To use it again, switch its power on.",
        },
    })))
}

/// Stop audio gracefully, sync, then ask the helper. Runs after the reply was sent.
pub fn perform(app: &Arc<App>, action: Action, exec: &dyn Executor) {
    app.event("info", "stopping: fading out");
    crate::bitperfect::shutdown();
    let _ = app.send(tbase_synth::Cmd::Run(false));
    if app.recorder.is_recording() {
        let _ = app.record(false);
    }
    std::thread::sleep(Duration::from_millis(300));
    exec.sync();
    match exec.execute(action) {
        Ok(()) => app.event(
            "warn",
            format!("unit {}: the helper accepted it", action.name()),
        ),
        Err(e) => {
            app.event(
                "error",
                format!("unit {} failed: {e}; the unit stays on", action.name()),
            );
            clear_pending();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mock {
        supported: bool,
        calls: Mutex<Vec<&'static str>>,
    }

    impl Executor for Mock {
        fn support(&self) -> Support {
            if self.supported {
                Support::Supported {
                    version: "test".into(),
                }
            } else {
                Support::Unsupported {
                    reason: "mock helper too old".into(),
                }
            }
        }
        fn execute(&self, action: Action) -> Result<(), String> {
            self.calls.lock().unwrap().push(action.name());
            Ok(())
        }
        fn sync(&self) {
            self.calls.lock().unwrap().push("sync");
        }
    }

    #[test]
    fn action_names_and_helper_mapping() {
        assert_eq!(Action::Restart.name(), "restart");
        assert_eq!(Action::Shutdown.name(), "shutdown");
        assert_eq!(Action::Restart.helper(), PowerAction::Reboot);
        assert_eq!(Action::Shutdown.helper(), PowerAction::Poweroff);
    }

    #[test]
    fn status_reports_unsupported_reason() {
        let v = status_json(
            Support::Unsupported {
                reason: "old helper".into(),
            },
            None,
            vec![],
        );
        assert_eq!(v["supported"], false);
        assert_eq!(v["reason"], "old helper");
        let v = status_json(
            Support::Supported {
                version: "1".into(),
            },
            Some(Action::Restart),
            vec!["a software update is running".into()],
        );
        assert_eq!(v["supported"], true);
        assert_eq!(v["pending"], "restart");
        assert_eq!(v["blockers"][0], "a software update is running");
    }

    #[test]
    fn mock_records_sync_before_action() {
        let m = Mock {
            supported: true,
            calls: Mutex::new(Vec::new()),
        };
        m.sync();
        m.execute(Action::Shutdown).unwrap();
        assert_eq!(*m.calls.lock().unwrap(), vec!["sync", "shutdown"]);
    }

    #[test]
    fn manual_start_guard_is_off_until_the_binary_sets_it() {
        assert!(manual_start_block().is_none());
        guard_manual_starts();
        // Tests never run under systemd as a service on an image.
        assert!(manual_start_block().is_some());
    }

    // ---- request flow, with a mock executor: nothing here can power off the test host.

    static MOCK_OK: Mock = Mock {
        supported: true,
        calls: Mutex::new(Vec::new()),
    };
    static MOCK_OLD: Mock = Mock {
        supported: false,
        calls: Mutex::new(Vec::new()),
    };
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn test_app(tag: &str) -> Arc<App> {
        let root = std::env::temp_dir().join(format!("tb-power-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("config")).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        let paths = crate::paths::Paths {
            config: root.join("config"),
            data: root.join("data"),
        };
        let shared = Arc::new(crate::audio::RtShared::default());
        let (b, l, s) = crate::audio::NullBackend::start(shared.clone(), 48_000.0);
        App::new(paths, 0, Arc::new(b), l, s, shared).unwrap()
    }

    fn confirm(v: bool) -> Option<Json<Confirm>> {
        Some(Json(Confirm { confirm: v }))
    }

    fn reset() {
        clear_pending();
        MOCK_OK.calls.lock().unwrap().clear();
        MOCK_OLD.calls.lock().unwrap().clear();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_confirmation_is_refused() {
        let _g = SERIAL.lock().await;
        reset();
        let app = test_app("confirm");
        for body in [None, confirm(false)] {
            let e = request(app.clone(), Action::Shutdown, body, &MOCK_OK)
                .await
                .unwrap_err();
            assert_eq!(e.0, StatusCode::BAD_REQUEST);
        }
        assert!(pending_action().is_none());
        assert!(MOCK_OK.calls.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn old_helper_is_reported_and_nothing_runs() {
        let _g = SERIAL.lock().await;
        reset();
        let app = test_app("old");
        let e = request(app, Action::Restart, confirm(true), &MOCK_OLD)
            .await
            .unwrap_err();
        assert_eq!(e.0, StatusCode::CONFLICT);
        assert_eq!(e.1 .0["error"], "mock helper too old");
        assert!(pending_action().is_none());
        tokio::time::sleep(Duration::from_millis(2200)).await;
        assert!(MOCK_OLD.calls.lock().unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn confirmed_restart_answers_first_then_syncs_and_acts_once() {
        let _g = SERIAL.lock().await;
        reset();
        let app = test_app("restart");
        let r = request(app.clone(), Action::Restart, confirm(true), &MOCK_OK)
            .await
            .unwrap();
        assert_eq!(r.0["action"], "restart");
        assert_eq!(r.0["pending"], true);
        // The reply comes before the action.
        assert!(MOCK_OK.calls.lock().unwrap().is_empty());
        // A duplicate is refused while it is pending.
        let e = request(app, Action::Shutdown, confirm(true), &MOCK_OK)
            .await
            .unwrap_err();
        assert_eq!(e.0, StatusCode::CONFLICT);
        assert!(e.1 .0["error"]
            .as_str()
            .unwrap()
            .contains("already pending"));
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert_eq!(*MOCK_OK.calls.lock().unwrap(), vec!["sync", "restart"]);
        reset();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn running_update_refuses_power_actions() {
        let _g = SERIAL.lock().await;
        reset();
        // Hold the updater lock the way a running update does.
        let dir = update_state_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("lock"))
            .unwrap();
        assert_eq!(
            unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
        let app = test_app("update");
        let e = request(app, Action::Shutdown, confirm(true), &MOCK_OK)
            .await
            .unwrap_err();
        assert_eq!(e.0, StatusCode::CONFLICT);
        assert!(e.1 .0["error"]
            .as_str()
            .unwrap()
            .contains("a software update is running"));
        assert!(pending_action().is_none());
        drop(f);
        tokio::time::sleep(Duration::from_millis(2200)).await;
        assert!(MOCK_OK.calls.lock().unwrap().is_empty());
    }
}
