// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The repeatable provisioning routine for privilege separation (run as root):
//!
//!   tbase-privd provision            show what would change (dry run)
//!   tbase-privd provision --apply    make the changes (idempotent)
//!   tbase-privd provision --rollback put the console back as the old account's user service
//!   tbase-privd provision --status   one JSON object: account, units, socket, console
//!
//! Apply: creates the unprivileged service account, installs tbase-privd and its socket,
//! copies the console's state, binaries and user units from the account that ran it before
//! (default "lab"; nothing in that home is changed or deleted), moves the audio session
//! (PipeWire, WirePlumber, MPD, AirPlay, engines) to the service account, and runs the
//! console as a hardened system unit. Rollback keeps the service account and its copy, stops
//! the new units, and restores the old account's units exactly as they were recorded.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::server::lookup_user;
use crate::{PRIVD_BIN, SERVICE_HOME, SERVICE_USER, SOCKET};

/// Present while the console runs as the service account; rollback renames it.
pub const STATE: &str = "/var/lib/tbase-priv/provision.json";
const UNIT_DIR: &str = "/etc/systemd/system";
const CONSOLE_PORT: u16 = 8410;

/// Groups the service account joins when they exist: sound devices, the Trillium Zero and
/// UF2 serial ports, removable-media and Bluetooth queries. Never sudo, adm or wheel.
pub const SERVICE_GROUPS: &[&str] = &["audio", "dialout", "plugdev", "bluetooth"];

/// The audio session that moves to the service account (in start order).
pub const SESSION_UNITS: &[&str] = &[
    "pipewire.socket",
    "pipewire.service",
    "wireplumber.service",
    "pipewire-pulse.socket",
    "pipewire-pulse.service",
    "filter-chain.service",
    "tbase-mpd.service",
    "tbase-airplay-sender.service",
    "tbase-airplay-lladdr.service",
    "shairport-sync.service",
    "tbase-zynaddsubfx.service",
    "tbase-fluidsynth.service",
    "tbase-aes67.service",
    "tbase-update.timer",
];

/// Engines the console starts on demand. Their units are ordered After=tbased.service, so
/// starting them in the same transaction as the old account's console deadlocks its start
/// (the console waits for them, they wait for it). Apply leaves them to the console; rollback
/// starts them in a transaction of their own, just before the console.
/// Seconds PipeWire gets to publish its devices before the console connects.
pub const AUDIO_SETTLE_SECS: u64 = 4;

pub const ON_DEMAND: &[&str] = &["tbase-zynaddsubfx.service", "tbase-fluidsynth.service"];

/// The console's own user unit under the old account.
const OLD_CONSOLE_UNIT: &str = "tbased.service";

/// Paths copied from the old home (relative), when present.
pub const COPY_PATHS: &[&str] = &[
    ".config/trillium-base",
    ".config/pipewire",
    ".config/wireplumber",
    ".local/state/trillium-base",
    ".local/share/trillium-base",
    ".local/lib/tbase-pw-modules",
    ".cache/trillium-base/music-art",
];

/// Shared directories the console writes to or lists (library credentials are listed, never
/// read; proposal bundles); their group moves to the service account.
pub const SHARED_DIRS: &[&str] = &[
    "/etc/trillium-base",
    "/etc/trillium-base/credentials",
    "/var/lib/trillium-base",
    "/var/lib/trillium-base/outbox",
];

/// Binaries the console installs and updates in ~/.local/bin.
pub const BINARIES: &[&str] = &["tbased", "tbasectl", "tbase-fw", "trillium-base"];

/// User unit files copied from the old account.
pub const USER_UNIT_FILES: &[&str] = &[
    "shairport-sync.service",
    "tbase-aes67.service",
    "tbase-airplay-lladdr.service",
    "tbase-airplay-sender.service",
    "tbase-eq@.service",
    "tbase-fluidsynth.service",
    "tbase-mpd.service",
    "tbase-update.service",
    "tbase-update.timer",
    "tbase-zynaddsubfx.service",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub from_user: String,
    pub from_home: String,
    /// Old account's units that were enabled / active before apply (restored on rollback).
    pub enabled: Vec<String>,
    pub active: Vec<String>,
    pub console_enabled: bool,
    pub console_active: bool,
    pub masked: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub from_user: String,
    /// Where the new binaries are (default: the old account's ~/.local/bin).
    pub bin_dir: Option<PathBuf>,
    pub apply: bool,
}

// ------------------------------------------------------------------------------ unit files

/// The hardened system unit for the console. uid is the service account's.
pub fn console_unit(uid: u32) -> String {
    let home = SERVICE_HOME;
    let rt = format!("/run/user/{uid}");
    format!(
        r#"# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Written by: tbase-privd provision (docs/assurance/privilege-separation.md). Do not edit:
# run the provisioning routine again instead.
#
# Trillium Base console and Waveform synth, as the unprivileged account {SERVICE_USER}.
# No sudo, no capabilities, read-only system, no access to other homes. Privileged steps go
# through tbase-privd ({SOCKET}). The audio session (PipeWire, MPD, AirPlay) is the user
# session of {SERVICE_USER} (linger), reached through {rt}.
[Unit]
Description=Trillium Base console and Waveform synth (unprivileged)
# No network-online wait: the console listens on every address and must come up without a
# network (docs/boot-and-network.md).
Wants=user@{uid}.service tbase-privd.socket
After=user@{uid}.service tbase-privd.socket
StartLimitIntervalSec=60
StartLimitBurst=10

[Service]
Type=notify
NotifyAccess=main
User={SERVICE_USER}
Group={SERVICE_USER}
Environment=HOME={home}
Environment=XDG_RUNTIME_DIR={rt}
Environment=DBUS_SESSION_BUS_ADDRESS=unix:path={rt}/bus
Environment=PIPEWIRE_LATENCY=64/48000
Environment=MPD_HOST={home}/.local/state/trillium-base/mpd/socket
# Wait (up to 30 s) for the service account's PipeWire after boot.
ExecStartPre=/bin/sh -c 'for i in $(seq 60); do test -S {rt}/pipewire-0 && exit 0; sleep 0.5; done; exit 0'
ExecStart=/usr/bin/pw-jack {home}/.local/bin/tbased serve
TimeoutStartSec=90s
WatchdogSec=30s
CPUAffinity=0-2
LimitRTPRIO=95
LimitMEMLOCK=infinity
Restart=on-failure
RestartSec=2s
SuccessExitStatus=75
RestartForceExitStatus=75
KillSignal=SIGTERM
TimeoutStopSec=5

# --- sandbox
NoNewPrivileges=yes
CapabilityBoundingSet=
AmbientCapabilities=
ProtectSystem=strict
ProtectHome=tmpfs
BindPaths={rt}
ReadWritePaths={home}
ReadWritePaths=-/media/tbase
ReadWritePaths=-/data/tbase
ReadWritePaths=-/var/lib/trillium-base
PrivateTmp=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
RestrictNamespaces=yes
RestrictSUIDSGID=yes
LockPersonality=yes
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM
UMask=0027

[Install]
WantedBy=multi-user.target
"#
    )
}

pub fn privd_socket_unit() -> String {
    format!(
        r#"# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Written by: tbase-privd provision. The privileged helper's socket: only root and the
# console's account ({SERVICE_USER}) can connect; tbase-privd checks the peer again.
[Unit]
Description=Trillium Base privileged helper socket

[Socket]
ListenStream={SOCKET}
SocketUser=root
SocketGroup={SERVICE_USER}
SocketMode=0660
DirectoryMode=0755
Accept=no

[Install]
WantedBy=sockets.target
"#
    )
}

pub fn privd_service_unit() -> String {
    format!(
        r#"# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Written by: tbase-privd provision. The privileged helper: a fixed list of typed, validated
# operations (drive mounts, library shares, a few system units, EEE on eth0, UF2 drives).
# It must mount in the host's mount namespace, so it does not use ProtectSystem/PrivateTmp;
# it is limited by capabilities and the syscall filter instead.
[Unit]
Description=Trillium Base privileged helper
Requires=tbase-privd.socket
After=tbase-privd.socket

[Service]
Type=simple
ExecStart={PRIVD_BIN} serve
Restart=on-failure
RestartSec=1s
NoNewPrivileges=yes
CapabilityBoundingSet=CAP_SYS_ADMIN CAP_DAC_OVERRIDE CAP_DAC_READ_SEARCH CAP_CHOWN CAP_FOWNER CAP_FSETID CAP_NET_ADMIN CAP_SYS_RAWIO CAP_KILL CAP_SETUID CAP_SETGID
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
RestrictRealtime=yes
RestrictNamespaces=yes
LockPersonality=yes
ProtectHostname=yes
ProtectClock=yes
SystemCallArchitectures=native
SystemCallFilter=@system-service @mount
SystemCallErrorNumber=EPERM
"#
    )
}

// ------------------------------------------------------------------------------ helpers

fn run(prog: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(prog)
        .args(args)
        .output()
        .map_err(|e| format!("{prog}: {e}"))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(format!(
            "{prog} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

fn user_ctl(user: &str, args: &[&str]) -> Result<String, String> {
    let m = format!("{user}@");
    let mut a = vec!["--user", "-M", m.as_str()];
    a.extend_from_slice(args);
    run("/usr/bin/systemctl", &a)
}

fn user_state(user: &str, verb: &str, unit: &str) -> String {
    let m = format!("{user}@");
    Command::new("/usr/bin/systemctl")
        .args(["--user", "-M", &m, verb, unit])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn home_of(user: &str) -> Option<String> {
    let c = std::ffi::CString::new(user).ok()?;
    // SAFETY: getpwnam returns static storage or null; we copy the string out.
    let p = unsafe { libc::getpwnam(c.as_ptr()) };
    if p.is_null() {
        return None;
    }
    // SAFETY: pw_dir is a valid C string in the record.
    Some(
        unsafe { std::ffi::CStr::from_ptr((*p).pw_dir) }
            .to_string_lossy()
            .into_owned(),
    )
}

fn group_exists(g: &str) -> bool {
    std::fs::read_to_string("/etc/group")
        .map(|s| s.lines().any(|l| l.split(':').next() == Some(g)))
        .unwrap_or(false)
}

fn write_if_changed(
    path: &str,
    text: &str,
    mode: u32,
    steps: &mut Vec<String>,
    apply: bool,
) -> Result<bool, String> {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::read_to_string(path).ok().as_deref() == Some(text) {
        return Ok(false);
    }
    steps.push(format!("write {path}"));
    if apply {
        if let Some(d) = Path::new(path).parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let tmp = format!("{path}.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("{tmp}: {e}"))?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(true)
}

/// Replace the old home's absolute path with the new one in small text files (configs,
/// playlists, MPD's config and state). Binary files (the library database) are skipped;
/// the library's sources are rewritten here and a rescan picks up moved paths.
pub fn rewrite_home(root: &Path, from: &str, to: &str) -> Vec<PathBuf> {
    let mut changed = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let from_slash = format!("{from}/");
    let to_slash = format!("{to}/");
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                let small = e
                    .metadata()
                    .map(|m| m.len() < 4 * 1024 * 1024)
                    .unwrap_or(false);
                if !small {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                if text.contains(&from_slash) {
                    let t = text.replace(&from_slash, &to_slash);
                    if std::fs::write(&p, t).is_ok() {
                        changed.push(p);
                    }
                }
            }
        }
    }
    changed
}

fn console_answers() -> bool {
    use std::io::{Read, Write};
    let Ok(mut s) = std::net::TcpStream::connect_timeout(
        &([127, 0, 0, 1], CONSOLE_PORT).into(),
        Duration::from_secs(2),
    ) else {
        return false;
    };
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let _ = s.write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n");
    let mut b = [0u8; 16];
    s.read(&mut b)
        .map(|n| n >= 12 && b.starts_with(b"HTTP/1."))
        .unwrap_or(false)
}

fn wait_for(what: impl Fn() -> bool, secs: u64) -> bool {
    for _ in 0..secs * 4 {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

fn load_record() -> Option<Record> {
    serde_json::from_str(&std::fs::read_to_string(STATE).ok()?).ok()
}

// ------------------------------------------------------------------------------ apply

pub fn apply(o: &Options) -> Result<Vec<String>, String> {
    let mut steps = Vec::new();
    // SAFETY: getuid has no preconditions.
    if o.apply && unsafe { libc::getuid() } != 0 {
        return Err("run as root: sudo tbase-privd provision --apply".into());
    }
    let from_home = home_of(&o.from_user).ok_or_else(|| format!("no account {}", o.from_user))?;
    // New binaries: --bin-dir, else the old account's ~/.local/bin, else /usr/local/bin (image).
    let bin_dir = o
        .bin_dir
        .clone()
        .unwrap_or_else(|| Path::new(&from_home).join(".local/bin"));
    let bin_of = |b: &str| -> Option<PathBuf> {
        [bin_dir.join(b), Path::new("/usr/local/bin").join(b)]
            .into_iter()
            .find(|p| p.is_file())
    };
    if bin_of("tbased").is_none() {
        return Err(format!(
            "no tbased in {} or /usr/local/bin",
            bin_dir.display()
        ));
    }

    // 1. account
    if lookup_user(SERVICE_USER).is_none() {
        steps.push(format!(
            "create system account {SERVICE_USER} (home {SERVICE_HOME}, no login shell)"
        ));
        if o.apply {
            run(
                "/usr/sbin/useradd",
                &[
                    "--system",
                    "--user-group",
                    "--home-dir",
                    SERVICE_HOME,
                    "--create-home",
                    "--shell",
                    "/usr/sbin/nologin",
                    "--comment",
                    "Trillium Base console",
                    SERVICE_USER,
                ],
            )?;
        }
    }
    let groups: Vec<&str> = SERVICE_GROUPS
        .iter()
        .copied()
        .filter(|g| group_exists(g))
        .collect();
    let current = run("/usr/bin/id", &["-nG", SERVICE_USER]).unwrap_or_default();
    let missing: Vec<&str> = groups
        .iter()
        .copied()
        .filter(|g| !current.split_whitespace().any(|c| c == *g))
        .collect();
    if !missing.is_empty() {
        steps.push(format!(
            "add {SERVICE_USER} to groups {}",
            missing.join(",")
        ));
        if o.apply {
            run(
                "/usr/sbin/usermod",
                &["-a", "-G", &missing.join(","), SERVICE_USER],
            )?;
        }
    }
    if current
        .split_whitespace()
        .any(|g| matches!(g, "sudo" | "adm" | "wheel" | "root"))
    {
        return Err(format!(
            "{SERVICE_USER} is in an administrative group ({current}); refusing"
        ));
    }

    // 2. privileged helper binary and its socket
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let same = std::fs::read(&me).ok() == std::fs::read(PRIVD_BIN).ok();
    if !same {
        steps.push(format!(
            "install {} -> {PRIVD_BIN} (root:root 0755)",
            me.display()
        ));
        if o.apply {
            std::fs::create_dir_all(Path::new(PRIVD_BIN).parent().unwrap())
                .map_err(|e| e.to_string())?;
            let tmp = format!("{PRIVD_BIN}.new");
            std::fs::copy(&me, &tmp).map_err(|e| format!("{tmp}: {e}"))?;
            run("/usr/bin/chown", &["root:root", &tmp])?;
            run("/usr/bin/chmod", &["0755", &tmp])?;
            std::fs::rename(&tmp, PRIVD_BIN).map_err(|e| e.to_string())?;
        }
    }
    let mut units_changed = write_if_changed(
        &format!("{UNIT_DIR}/tbase-privd.socket"),
        &privd_socket_unit(),
        0o644,
        &mut steps,
        o.apply,
    )?;
    units_changed |= write_if_changed(
        &format!("{UNIT_DIR}/tbase-privd.service"),
        &privd_service_unit(),
        0o644,
        &mut steps,
        o.apply,
    )?;

    // 3. record the old account's session before touching it (first apply only)
    let record = match load_record() {
        Some(r) => r,
        None => {
            let mut r = Record {
                from_user: o.from_user.clone(),
                from_home: from_home.clone(),
                ..Default::default()
            };
            for u in SESSION_UNITS {
                if user_state(&o.from_user, "is-enabled", u) == "enabled" {
                    r.enabled.push(u.to_string());
                }
                if user_state(&o.from_user, "is-active", u) == "active" {
                    r.active.push(u.to_string());
                }
            }
            r.console_enabled =
                user_state(&o.from_user, "is-enabled", OLD_CONSOLE_UNIT) == "enabled";
            r.console_active = user_state(&o.from_user, "is-active", OLD_CONSOLE_UNIT) == "active";
            steps.push(format!(
                "record {}'s session in {STATE}: enabled {:?}, active {:?}",
                o.from_user, r.enabled, r.active
            ));
            if o.apply {
                std::fs::create_dir_all(Path::new(STATE).parent().unwrap())
                    .map_err(|e| e.to_string())?;
                std::fs::write(STATE, serde_json::to_string_pretty(&r).unwrap())
                    .map_err(|e| e.to_string())?;
            }
            r
        }
    };

    // 4. copy state, binaries and user units (only what is not there yet; binaries always)
    let home = Path::new(SERVICE_HOME);
    for rel in COPY_PATHS {
        let src = Path::new(&from_home).join(rel);
        let dst = home.join(rel);
        if src.exists() && !dst.exists() {
            steps.push(format!("copy {} -> {}", src.display(), dst.display()));
            if o.apply {
                std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
                run(
                    "/usr/bin/cp",
                    &[
                        "-a",
                        "--no-preserve=ownership",
                        &src.to_string_lossy(),
                        &dst.to_string_lossy(),
                    ],
                )?;
            }
        }
    }
    for b in BINARIES {
        let Some(src) = bin_of(b) else { continue };
        let dst = home.join(".local/bin").join(b);
        if std::fs::read(&src).ok() != std::fs::read(&dst).ok() {
            steps.push(format!("install {} -> {}", src.display(), dst.display()));
            if o.apply {
                std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
                let tmp = dst.with_extension("new");
                std::fs::copy(&src, &tmp).map_err(|e| e.to_string())?;
                std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
            }
        }
    }
    let uu = home.join(".config/systemd/user");
    for f in USER_UNIT_FILES {
        let src = Path::new(&from_home).join(".config/systemd/user").join(f);
        let dst = uu.join(f);
        if src.is_file() && std::fs::read(&src).ok() != std::fs::read(&dst).ok() {
            steps.push(format!("copy user unit {f}"));
            if o.apply {
                std::fs::create_dir_all(&uu).map_err(|e| e.to_string())?;
                std::fs::copy(&src, &dst).map_err(|e| e.to_string())?;
            }
        }
    }
    if o.apply {
        let n = rewrite_home(home, &from_home, SERVICE_HOME).len();
        if n > 0 {
            steps.push(format!(
                "rewrote {from_home}/ -> {SERVICE_HOME}/ in {n} text files"
            ));
        }
        run(
            "/usr/bin/chown",
            &[
                "-R",
                &format!("{SERVICE_USER}:{SERVICE_USER}"),
                SERVICE_HOME,
            ],
        )?;
        run("/usr/bin/chmod", &["0750", SERVICE_HOME])?;
        for d in SHARED_DIRS.iter().filter(|d| Path::new(d).is_dir()) {
            run("/usr/bin/chgrp", &[SERVICE_USER, d])?;
        }
    }

    // 5. console unit (needs the uid)
    let (uid, _) = match lookup_user(SERVICE_USER) {
        Some(x) => x,
        None if !o.apply => {
            steps.push("write /etc/systemd/system/tbased.service (hardened, User=tbase)".into());
            return Ok(steps);
        }
        None => return Err(format!("account {SERVICE_USER} missing after useradd")),
    };
    units_changed |= write_if_changed(
        &format!("{UNIT_DIR}/tbased.service"),
        &console_unit(uid),
        0o644,
        &mut steps,
        o.apply,
    )?;
    if units_changed && o.apply {
        run("/usr/bin/systemctl", &["daemon-reload"])?;
    }
    if !o.apply {
        steps.push(format!(
            "stop and disable {}'s console and audio session units; mask its PipeWire",
            o.from_user
        ));
        steps.push(format!(
            "enable linger for {SERVICE_USER}; start its session units: {:?}",
            record.enabled
        ));
        steps.push(
            "enable --now tbase-privd.socket tbased.service; check the console on :8410".into(),
        );
        return Ok(steps);
    }

    // 6. move the audio session: stop and disable the old account's console (its unit file is
    // in that home, so it cannot be masked there) and session; mask its PipeWire
    let from = &record.from_user;
    let _ = user_ctl(from, &["stop", OLD_CONSOLE_UNIT]);
    let _ = user_ctl(from, &["disable", OLD_CONSOLE_UNIT]);
    let mut stop: Vec<&str> = SESSION_UNITS.iter().rev().copied().collect();
    stop.push("tbase-eq@*.service");
    let mut a = vec!["stop"];
    a.extend(stop.iter().copied());
    let _ = user_ctl(from, &a);
    let tbase_units: Vec<&str> = SESSION_UNITS
        .iter()
        .copied()
        .filter(|u| u.starts_with("tbase-") || *u == "shairport-sync.service")
        .collect();
    let mut a = vec!["disable"];
    a.extend(tbase_units.iter().copied());
    let _ = user_ctl(from, &a);
    let to_mask = [
        "pipewire.socket",
        "pipewire.service",
        "pipewire-pulse.socket",
        "pipewire-pulse.service",
        "wireplumber.service",
        "filter-chain.service",
    ];
    let mut a = vec!["mask"];
    a.extend(to_mask.iter().copied());
    user_ctl(from, &a)?;
    steps.push(format!(
        "stopped {from}'s console and audio session; masked {}",
        to_mask.join(" ")
    ));
    if record.masked.is_empty() {
        let mut r = record.clone();
        r.masked = to_mask.iter().map(|s| s.to_string()).collect();
        std::fs::write(STATE, serde_json::to_string_pretty(&r).unwrap())
            .map_err(|e| e.to_string())?;
    }

    // 7. the service account's session
    run("/usr/bin/loginctl", &["enable-linger", SERVICE_USER])?;
    let bus = format!("/run/user/{uid}/bus");
    if !wait_for(|| Path::new(&bus).exists(), 30) {
        return Err(format!(
            "{SERVICE_USER}'s user manager did not start ({bus} missing)"
        ));
    }
    user_ctl(SERVICE_USER, &["daemon-reload"])?;
    let mut en = vec!["enable"];
    en.extend(record.enabled.iter().map(|s| s.as_str()));
    if record.enabled.iter().any(|u| u.starts_with("pipewire")) || record.enabled.is_empty() {
        en.extend([
            "pipewire.socket",
            "pipewire-pulse.socket",
            "wireplumber.service",
        ]);
    }
    let _ = user_ctl(SERVICE_USER, &en);
    let mut st = vec![
        "start",
        "pipewire.socket",
        "pipewire.service",
        "wireplumber.service",
        "pipewire-pulse.socket",
    ];
    st.extend(record.active.iter().map(|s| s.as_str()).filter(|u| {
        !u.starts_with("pipewire") && *u != "wireplumber.service" && !ON_DEMAND.contains(u)
    }));
    if let Err(e) = user_ctl(SERVICE_USER, &st) {
        steps.push(format!("note: some session units did not start: {e}"));
    }
    steps.push(format!(
        "{SERVICE_USER}'s session: enabled {:?}, started {:?}",
        &en[1..],
        &st[1..]
    ));

    // 8. privileged helper and console
    run(
        "/usr/bin/systemctl",
        &["enable", "--now", "tbase-privd.socket"],
    )?;
    run("/usr/bin/systemctl", &["enable", "tbased.service"])?;
    run("/usr/bin/systemctl", &["restart", "tbased.service"])?;
    if wait_for(console_answers, 60) {
        steps.push(format!(
            "console answers on :{CONSOLE_PORT} as {SERVICE_USER}"
        ));
    } else {
        return Err(format!("the console did not answer on :{CONSOLE_PORT}; roll back with: sudo {PRIVD_BIN} provision --rollback"));
    }
    Ok(steps)
}

// ------------------------------------------------------------------------------ rollback

pub fn rollback() -> Result<Vec<String>, String> {
    let mut steps = Vec::new();
    let r = load_record().ok_or_else(|| format!("nothing to roll back ({STATE} missing)"))?;
    let _ = run(
        "/usr/bin/systemctl",
        &["disable", "--now", "tbased.service"],
    );
    steps.push("stopped and disabled tbased.service (system)".into());
    if lookup_user(SERVICE_USER).is_some() {
        let mut a = vec!["stop"];
        a.extend(SESSION_UNITS.iter().rev().copied());
        a.push("tbase-eq@*.service");
        let _ = user_ctl(SERVICE_USER, &a);
        let mut a = vec!["disable"];
        a.extend(SESSION_UNITS.iter().copied());
        let _ = user_ctl(SERVICE_USER, &a);
        let _ = run("/usr/bin/loginctl", &["disable-linger", SERVICE_USER]);
        steps.push(format!(
            "stopped {SERVICE_USER}'s session and its linger (account and files kept)"
        ));
    }
    let from = r.from_user.as_str();
    if !r.masked.is_empty() {
        let mut a = vec!["unmask"];
        a.extend(r.masked.iter().map(|s| s.as_str()));
        user_ctl(from, &a)?;
    }
    if !r.enabled.is_empty() {
        let mut a = vec!["enable"];
        a.extend(r.enabled.iter().map(|s| s.as_str()));
        let _ = user_ctl(from, &a);
    }
    if r.console_enabled {
        let _ = user_ctl(from, &["enable", OLD_CONSOLE_UNIT]);
    }
    // Audio first, console second: a console that connects while PipeWire is still coming up
    // blocks in its JACK client until the start timeout (observed: 90 s, then a clean retry).
    let mut a = vec!["start"];
    a.extend(
        r.active
            .iter()
            .map(|s| s.as_str())
            .filter(|u| !ON_DEMAND.contains(u)),
    );
    if a.len() > 1 {
        user_ctl(from, &a)?;
    }
    if let Some((uid, _)) = lookup_user(from) {
        let sock = format!("/run/user/{uid}/pipewire-0");
        wait_for(|| Path::new(&sock).exists(), 30);
        wait_for(
            || user_ctl(from, &["is-active", "wireplumber.service"]).is_ok(),
            30,
        );
        std::thread::sleep(Duration::from_secs(AUDIO_SETTLE_SECS));
    }
    // The engines are ordered After=tbased.service, and the old console starts them itself when
    // they are not running and waits for the job. Started in their own transaction, before the
    // console, they are already active when it looks. Started in the console's transaction they
    // wait for it while it waits for them: a 90 s deadlock.
    let engines: Vec<&str> = r
        .active
        .iter()
        .map(|s| s.as_str())
        .filter(|u| ON_DEMAND.contains(u))
        .collect();
    if !engines.is_empty() {
        let mut e = vec!["start"];
        e.extend(engines);
        let _ = user_ctl(from, &e);
    }
    if r.console_active || r.console_enabled {
        user_ctl(from, &["start", OLD_CONSOLE_UNIT])?;
    }
    steps.push(format!(
        "restored {from}'s session: enabled {:?}, started {:?}",
        r.enabled,
        &a[1..]
    ));
    let _ = std::fs::rename(STATE, format!("{STATE}.rolled-back"));
    if wait_for(console_answers, 60) {
        steps.push(format!("console answers on :{CONSOLE_PORT} as {from}"));
    } else {
        steps.push(format!(
            "warning: the console did not answer on :{CONSOLE_PORT}"
        ));
    }
    Ok(steps)
}

pub fn status() -> serde_json::Value {
    let acct = lookup_user(SERVICE_USER);
    let sys = |verb: &str, u: &str| {
        Command::new("/usr/bin/systemctl")
            .args([verb, u])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    let console_user = Command::new("/usr/bin/systemctl")
        .args(["show", "-p", "User", "--value", "tbased.service"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    serde_json::json!({
        "account": acct.map(|(u, g)| serde_json::json!({ "name": SERVICE_USER, "uid": u, "gid": g })),
        "groups": run("/usr/bin/id", &["-nG", SERVICE_USER]).unwrap_or_default().trim(),
        "privd_socket": sys("is-active", "tbase-privd.socket"),
        "console_unit": sys("is-active", "tbased.service"),
        "console_user": console_user,
        "console_answers": console_answers(),
        "record": load_record(),
    })
}
