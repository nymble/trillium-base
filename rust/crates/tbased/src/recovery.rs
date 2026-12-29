// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Always-available recovery path: per-feature soft resets, a graceful console restart, a
//! rollback to the previous `tbased` build, and a zero-dependency `/recovery` page.
//!
//! Every mutating route lives under `/api/v1/recovery/`, behind the pairing token and the
//! Host/Origin guard like the rest of the API. Nothing here changes a volume, a level or the
//! Pi itself: a reset clears one feature's state, a restart exits `tbased` with
//! [`RESTART_EXIT_CODE`] so systemd starts it again (`RestartForceExitStatus=75`), and a
//! rollback swaps `tbased.prev` in atomically before that restart.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as UrlPath, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::state::App;

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    ("GET", "/recovery", "Safe-mode page (no token needed to load; every action asks for it). Works without app.js. Also offers Restart and Shut down for the whole unit (POST /api/v1/system/power/restart and /shutdown)"),
    ("POST", "/api/v1/recovery/reset/{feature}", "Soft reset one feature: enrollment | eq | scans | drivetest. No reboot, no volume change"),
    ("POST", "/api/v1/recovery/restart", "Exit tbased cleanly so systemd restarts it (refused when not run by systemd)"),
    ("POST", "/api/v1/recovery/rollback", "Swap tbased.prev in for tbased atomically, then restart (refused when .prev is missing or unusable)"),
];

pub const FEATURES: &[&str] = &["enrollment", "eq", "scans", "drivetest"];

/// Exit status of a requested restart. The unit lists it in `SuccessExitStatus` (logged as a
/// clean stop) and `RestartForceExitStatus` (always started again).
pub const RESTART_EXIT_CODE: i32 = 75;

static RESTART: Notify = Notify::const_new();

/// Resolves when a restart (or rollback) was requested; `main` folds it into shutdown.
pub async fn restart_requested() {
    RESTART.notified().await
}

/// Let the HTTP reply reach the browser, then begin the graceful shutdown.
fn schedule_restart() {
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        RESTART.notify_one();
    });
}

type Err = (StatusCode, Json<Value>);

fn refuse(code: StatusCode, msg: impl Into<String>) -> Err {
    (code, Json(json!({ "ok": false, "error": msg.into() })))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/recovery/reset/{feature}", post(reset))
        .route("/recovery/restart", post(restart))
        .route("/recovery/rollback", post(rollback))
}

/// `GET /recovery`: one inline HTML page, no external JS, CSS, fonts or images.
pub async fn page() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        PAGE,
    )
        .into_response()
}

pub const PAGE: &str = include_str!("recovery.html");

async fn reset(
    State(app): State<Arc<App>>,
    UrlPath(feature): UrlPath<String>,
) -> Result<Json<Value>, Err> {
    if !FEATURES.contains(&feature.as_str()) {
        return Err(refuse(
            StatusCode::NOT_FOUND,
            format!(
                "unknown feature {feature:?}; one of: {}",
                FEATURES.join(", ")
            ),
        ));
    }
    let a = app.clone();
    let f = feature.clone();
    let out = tokio::time::timeout(
        Duration::from_secs(20),
        tokio::task::spawn_blocking(move || match f.as_str() {
            "enrollment" => Ok(clear_enrollment(&a.paths.pair_code())),
            "eq" => bypass_eq(&a),
            "scans" => Ok(stop_scans()),
            _ => Ok(crate::storage::drivetest::abort_running(
                "stopped from recovery",
            )),
        }),
    )
    .await
    .map_err(|_| {
        refuse(
            StatusCode::GATEWAY_TIMEOUT,
            format!("{feature} reset did not finish in 20 s"),
        )
    })?
    .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| refuse(StatusCode::CONFLICT, e))?;
    if feature == "enrollment" {
        crate::api::reset_pair_failures(&app);
    }
    app.event("warn", format!("recovery: {feature} soft reset"));
    Ok(Json(
        json!({ "ok": true, "feature": feature, "result": out }),
    ))
}

/// Remove every pairing-code file (`pair-code`, `pair-code.tmp` and any `pair-code.*`
/// temporaries) next to the active code. The console token and paired browsers are untouched.
pub fn clear_enrollment(code: &Path) -> Value {
    let dir = code
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let stem = code
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "pair-code".into());
    let mut removed = Vec::new();
    let mut errors = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let ours = name == stem
                || name.starts_with(&format!("{stem}."))
                || name.starts_with(&format!(".{stem}"));
            if !ours || !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            match std::fs::remove_file(e.path()) {
                Ok(()) => removed.push(name),
                Err(err) => errors.push(format!("{name}: {err}")),
            }
        }
    }
    removed.sort();
    json!({ "removed": removed, "errors": errors, "token_kept": true })
}

/// Turn every enabled Output chain off (the signal passes straight through). Bands, delay
/// and trim stay saved, so switching a chain back on restores it; no volume is touched.
fn bypass_eq(app: &Arc<App>) -> Result<Value, String> {
    let mut bypassed = Vec::new();
    let mut errors = Vec::new();
    for c in crate::eq::config().chains.into_iter().filter(|c| c.enabled) {
        match crate::eq::set_enabled(app, &c.id, false) {
            Ok(_) => bypassed.push(c.id),
            Err(e) => errors.push(format!("{}: {e}", c.id)),
        }
    }
    let measurement = match crate::eqmeasure::cancel() {
        Ok(_) => "cancelled",
        Err(_) => "none running",
    };
    Ok(json!({ "bypassed": bypassed, "errors": errors, "measurement": measurement }))
}

fn stop_scans() -> Value {
    json!({
        "music": match crate::music::cancel_scan() {
            None => "not started",
            Some(true) => "cancelling",
            Some(false) => "idle",
        },
        "spoken": match crate::spoken::scanning_now() {
            Some(_) => "scanning (short, not cancellable; finishes on its own)",
            None => "idle",
        },
    })
}

async fn restart(State(app): State<Arc<App>>) -> Result<Json<Value>, Err> {
    if !crate::sdnotify::under_systemd() {
        return Err(refuse(
            StatusCode::CONFLICT,
            "tbased is not running under systemd, so nothing would start it again; restart refused",
        ));
    }
    app.event("warn", "recovery: console restart requested");
    schedule_restart();
    Ok(Json(
        json!({ "ok": true, "restarting": true, "exit_code": RESTART_EXIT_CODE }),
    ))
}

async fn rollback(State(app): State<Arc<App>>) -> Result<Json<Value>, Err> {
    if !crate::sdnotify::under_systemd() {
        return Err(refuse(
            StatusCode::CONFLICT,
            "tbased is not running under systemd; rollback refused",
        ));
    }
    let exe = std::env::current_exe()
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let need_notify = std::env::var_os("NOTIFY_SOCKET").is_some();
    let out = tokio::task::spawn_blocking(move || rollback_swap(&exe, need_notify))
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| refuse(StatusCode::CONFLICT, e))?;
    app.event(
        "warn",
        "recovery: rolled back to the previous build; restarting",
    );
    schedule_restart();
    Ok(Json(
        json!({ "ok": true, "restarting": true, "result": out }),
    ))
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let name = exe
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "tbased".into());
    exe.with_file_name(format!("{name}{suffix}"))
}

/// Check `<exe>.prev` and swap it in so `<exe>` exists at every instant:
/// copy the running build to `.next`, copy `.prev` to a temp file and rename it over `<exe>`,
/// then rename `.next` to `.prev` (so a second rollback rolls forward again).
/// `need_notify`: the unit is `Type=notify`, so a build without notify support would never
/// report ready; such a `.prev` is refused.
pub fn rollback_swap(exe: &Path, need_notify: bool) -> Result<Value, String> {
    use std::os::unix::fs::PermissionsExt;
    let prev = sibling(exe, ".prev");
    let meta = std::fs::metadata(&prev).map_err(|_| {
        format!(
            "no previous build at {}; nothing to roll back to",
            prev.display()
        )
    })?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(format!("{} is not a usable file", prev.display()));
    }
    if meta.permissions().mode() & 0o111 == 0 {
        return Err(format!("{} is not executable", prev.display()));
    }
    if need_notify {
        let bytes = std::fs::read(&prev).map_err(|e| format!("read {}: {e}", prev.display()))?;
        let marker = crate::sdnotify::WATCHDOG_MSG.as_bytes();
        if !bytes.windows(marker.len()).any(|w| w == marker) {
            return Err(format!(
                "{} predates systemd notify support; under Type=notify it would never report ready. Roll back with the SD rescue card or the update tool instead",
                prev.display()
            ));
        }
    }
    let next = sibling(exe, ".next");
    let tmp = sibling(exe, ".rollback.tmp");
    std::fs::copy(exe, &next).map_err(|e| format!("keep current build: {e}"))?;
    std::fs::copy(&prev, &tmp).map_err(|e| format!("stage previous build: {e}"))?;
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    if let Ok(f) = std::fs::File::open(&tmp) {
        let _ = f.sync_all();
    }
    std::fs::rename(&tmp, exe).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("swap in previous build: {e}")
    })?;
    std::fs::rename(&next, &prev).map_err(|e| format!("keep rolled-back build as .prev: {e}"))?;
    Ok(json!({ "active": exe.display().to_string(), "prev": prev.display().to_string() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tb-rec-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn exe(path: &Path, body: &str) {
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn enrollment_reset_clears_codes_but_keeps_the_token() {
        let d = tmpdir("enroll");
        for f in [
            "pair-code",
            "pair-code.tmp",
            "pair-code.4242.tmp",
            ".pair-code.lock",
            "token",
            "settings.toml",
            "pair-codes-note",
        ] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        std::fs::create_dir_all(d.join("pair-code.d")).unwrap();
        let v = clear_enrollment(&d.join("pair-code"));
        let removed: Vec<String> = serde_json::from_value(v["removed"].clone()).unwrap();
        assert_eq!(
            removed,
            [
                ".pair-code.lock",
                "pair-code",
                "pair-code.4242.tmp",
                "pair-code.tmp"
            ]
        );
        assert!(d.join("token").exists(), "the console token must survive");
        assert!(d.join("settings.toml").exists());
        assert!(
            d.join("pair-codes-note").exists(),
            "only pair-code and its dotted siblings"
        );
        assert!(d.join("pair-code.d").is_dir(), "directories are left alone");
        // idempotent
        let again = clear_enrollment(&d.join("pair-code"));
        assert_eq!(again["removed"].as_array().unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rollback_refuses_without_prev() {
        let d = tmpdir("noprev");
        let cur = d.join("tbased");
        exe(&cur, "current");
        let e = rollback_swap(&cur, false).unwrap_err();
        assert!(e.contains("no previous build"), "{e}");
        assert_eq!(std::fs::read_to_string(&cur).unwrap(), "current");
        std::fs::write(d.join("tbased.prev"), "old").unwrap(); // not executable
        assert!(rollback_swap(&cur, false)
            .unwrap_err()
            .contains("not executable"));
        std::fs::write(d.join("tbased.prev"), "").unwrap();
        std::fs::set_permissions(
            d.join("tbased.prev"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        assert!(rollback_swap(&cur, false)
            .unwrap_err()
            .contains("not a usable file"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rollback_refuses_a_prev_without_notify_under_type_notify() {
        let d = tmpdir("nonotify");
        let cur = d.join("tbased");
        exe(&cur, "current WATCHDOG=1");
        exe(&d.join("tbased.prev"), "old build");
        assert!(rollback_swap(&cur, true)
            .unwrap_err()
            .contains("predates systemd notify"));
        assert_eq!(std::fs::read_to_string(&cur).unwrap(), "current WATCHDOG=1");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rollback_swaps_and_can_roll_forward() {
        let d = tmpdir("swap");
        let cur = d.join("tbased");
        exe(&cur, "new WATCHDOG=1");
        exe(&d.join("tbased.prev"), "old WATCHDOG=1");
        rollback_swap(&cur, true).unwrap();
        assert_eq!(std::fs::read_to_string(&cur).unwrap(), "old WATCHDOG=1");
        assert_eq!(
            std::fs::read_to_string(d.join("tbased.prev")).unwrap(),
            "new WATCHDOG=1"
        );
        assert!(std::fs::metadata(&cur).unwrap().permissions().mode() & 0o111 != 0);
        assert!(!d.join("tbased.next").exists() && !d.join("tbased.rollback.tmp").exists());
        rollback_swap(&cur, true).unwrap();
        assert_eq!(std::fs::read_to_string(&cur).unwrap(), "new WATCHDOG=1");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn page_is_self_contained() {
        assert!(PAGE.starts_with("<!doctype html>"));
        let lower = PAGE.to_ascii_lowercase();
        assert!(
            !lower.contains("<script src")
                && !lower.contains("<link")
                && !lower.contains("@import")
        );
        assert!(
            !lower.contains("http://") && !lower.contains("https://"),
            "no external URLs"
        );
        for p in [
            "\"/api/v1\"",
            "\"/info\"",
            "\"/recovery/reset/",
            "\"/recovery/restart\"",
            "\"/recovery/rollback\"",
            "tbase.token",
            "confirm(",
        ] {
            assert!(PAGE.contains(p), "page should use {p}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn page_is_served_with_no_store() {
        let r = page().await;
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(
            r.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
    }
}
