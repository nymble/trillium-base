// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The console side of signed application updates (Settings > Updates). The work is
//! done by `tbasectl update ...` (src/update_cli.rs); this module reports its state and
//! starts it off the request path. Apply and rollback run in their own transient user
//! unit so that restarting tbased does not kill the updater mid-swap.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use tbase_core::settings::Updates;
use tbase_core::update::State;

use crate::brand::{COMMIT, VERSION};

pub const ENDPOINTS: &[(&str, &str, &str)] = &[
    (
        "GET",
        "/api/v1/updates",
        "Update settings, installed and available version, last result, log tail",
    ),
    (
        "POST",
        "/api/v1/updates/check",
        "Check the update source now (signed manifest; installs nothing)",
    ),
    (
        "POST",
        "/api/v1/updates/apply",
        "Install the available update (health check, automatic rollback)",
    ),
    (
        "POST",
        "/api/v1/updates/rollback",
        "Go back to the previous build",
    ),
];

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
}

fn state_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"))
        .join("trillium-base/updates")
}

fn image_version() -> Option<String> {
    let s = std::fs::read_to_string("/etc/trillium-release").ok()?;
    s.lines()
        .find_map(|l| l.strip_prefix("VERSION_ID="))
        .map(|v| v.trim().trim_matches('"').to_string())
        .filter(|v| !v.is_empty())
}

/// The CLI next to this binary, preferring an updated one in ~/.local/bin.
fn ctl() -> PathBuf {
    let user = home().join(".local/bin/tbasectl");
    if user.exists() {
        return user;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("tbasectl")))
        .unwrap_or(user)
}

fn running() -> bool {
    use std::os::unix::io::AsRawFd;
    let Ok(f) = std::fs::OpenOptions::new()
        .write(true)
        .open(state_dir().join("lock"))
    else {
        return false;
    };
    let busy = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0;
    if !busy {
        unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_UN) };
    }
    busy
}

fn timer_unit() -> Option<PathBuf> {
    [
        home().join(".config/systemd/user/tbase-update.timer"),
        PathBuf::from("/etc/systemd/user/tbase-update.timer"),
        PathBuf::from("/usr/lib/systemd/user/tbase-update.timer"),
    ]
    .into_iter()
    .find(|p| p.exists())
}

pub fn status_json(u: &Updates) -> Value {
    let dir = state_dir();
    let log: Vec<String> = std::fs::read_to_string(dir.join("update.log"))
        .map(|s| {
            s.lines()
                .rev()
                .take(20)
                .map(String::from)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        })
        .unwrap_or_default();
    let timer = match timer_unit() {
        None => "not installed",
        Some(_)
            if home()
                .join(".config/systemd/user/timers.target.wants/tbase-update.timer")
                .exists() =>
        {
            "enabled"
        }
        Some(_) => "disabled",
    };
    json!({
        "settings": u,
        "version": VERSION,
        "commit": COMMIT,
        "image": image_version(),
        "state": State::load(&dir),
        "running": running(),
        "timer": timer,
        "log": log,
    })
}

/// Start `tbasectl update <action>` without blocking the request. `check` runs as a
/// child (no restart involved); `apply`/`rollback` go through systemd-run.
pub fn start(action: &'static str) -> Result<(), String> {
    if running() {
        return Err("an update is already running".into());
    }
    let ctl = ctl();
    std::thread::spawn(move || {
        let r = if action == "check" {
            Command::new(&ctl)
                .args(["update", "check"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
        } else {
            let unit = format!(
                "tbase-update-{action}-{}",
                std::process::id() as u64 * 1000
                    + (std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs() % 1000)
                        .unwrap_or(0))
            );
            Command::new("systemd-run")
                .args([
                    "--user",
                    "--collect",
                    "--quiet",
                    "--unit",
                    &unit,
                    "-p",
                    "CPUAffinity=0-2",
                    "-p",
                    "Nice=10",
                ])
                .arg(&ctl)
                .args(["update", action])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
        };
        if let Err(e) = r {
            eprintln!("updates: could not start {action}: {e}");
        }
    });
    Ok(())
}

/// Keep the timer in step with the mode (off: disabled). Background thread only.
pub fn sync_timer(mode: String) {
    if timer_unit().is_none() {
        return;
    }
    std::thread::spawn(move || {
        let verb = if mode == "off" { "disable" } else { "enable" };
        let _ = Command::new("systemctl")
            .args(["--user", verb, "--now", "tbase-update.timer"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}
