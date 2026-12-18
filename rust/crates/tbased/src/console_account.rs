// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Command-line side of privilege separation (docs/assurance/privilege-separation.md).
//!
//! After `tbase-privd provision --apply` the console runs as the service account and keeps its
//! pairing code, token and binaries in that account's home. `trillium-base` is normally run by
//! the login account, so `pair` and `update` would act on files the console never reads. This
//! module runs those commands again as the service account, and reads the live token from it.
//!
//! The service account's own binary is only ever run as the service account, never as root.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use tbase_priv::{SERVICE_HOME, SERVICE_USER};

/// Commands that work on the console's files directly instead of through its HTTP API.
const OWN_FILES: &[&str] = &["pair", "update"];

/// Whether the console has been moved to the service account (rollback renames the record).
fn moved() -> bool {
    Path::new(tbase_priv::provision::STATE).exists()
}

fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

/// True when this process runs as someone other than the account that owns the console's files.
fn is_outsider(moved: bool, euid: u32, service_uid: Option<u32>) -> bool {
    moved && service_uid.is_some_and(|u| u != euid)
}

fn outsider() -> bool {
    moved()
        && is_outsider(
            true,
            euid(),
            tbase_priv::server::lookup_user(SERVICE_USER).map(|(u, _)| u),
        )
}

/// The command line that runs `argv` as the service account: sudo for a login account,
/// runuser for root. `ask` lets sudo prompt for a password.
fn as_service(euid: u32, ask: bool, argv: &[String]) -> Vec<String> {
    let mut v: Vec<String> = match (euid, ask) {
        (0, _) => vec!["/usr/sbin/runuser", "-u", SERVICE_USER, "--"],
        (_, true) => vec!["/usr/bin/sudo", "-u", SERVICE_USER, "--"],
        (_, false) => vec!["/usr/bin/sudo", "-n", "-u", SERVICE_USER, "--"],
    }
    .into_iter()
    .map(String::from)
    .collect();
    v.extend_from_slice(argv);
    v
}

/// `tbasectl args...` with the service account's home. Its own copy of the binary is used: it is
/// the version the console runs, which `update` compares with.
fn ctl_argv(args: &[String], port: Option<&str>) -> Vec<String> {
    let mut v: Vec<String> = [
        "/usr/bin/env",
        "-u",
        "XDG_CONFIG_HOME",
        "-u",
        "XDG_DATA_HOME",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    v.push(format!("HOME={SERVICE_HOME}"));
    if let Some(p) = port {
        v.push(format!("TBASE_PORT={p}"));
    }
    v.push(format!("{SERVICE_HOME}/.local/bin/tbasectl"));
    v.extend_from_slice(args);
    v
}

/// Replace this process with the same command under the service account when the command works on
/// the console's files. Returns only when nothing has to change; exits when that cannot be done.
pub fn run_there_if_needed(args: &[String]) {
    let wanted = args
        .first()
        .is_some_and(|a| OWN_FILES.contains(&a.as_str()));
    if !wanted || !outsider() {
        return;
    }
    let port = tbase_core::legacy::env("TBASE_PORT");
    let argv = as_service(euid(), true, &ctl_argv(args, port.as_deref()));
    // The caller's directory may be closed to the service account.
    let e = Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir("/")
        .exec();
    eprintln!("cannot run this as {SERVICE_USER}, the account the console uses: {e}");
    std::process::exit(1);
}

/// The console's token when it lives with the service account. None when the console was not
/// moved, or when this account may not read it without a password.
pub fn token() -> Option<String> {
    if !outsider() {
        return None;
    }
    let file = format!("{SERVICE_HOME}/.config/trillium-base/console-token");
    let argv = as_service(euid(), false, &["/usr/bin/cat".into(), file]);
    let o = Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir("/")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let t = String::from_utf8(o.stdout).ok()?.trim().to_string();
    (o.status.success() && !t.is_empty()).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn only_another_account_on_a_moved_console_is_an_outsider() {
        assert!(is_outsider(true, 1000, Some(999)));
        assert!(is_outsider(true, 0, Some(999)));
        assert!(!is_outsider(true, 999, Some(999)), "would loop");
        assert!(
            !is_outsider(false, 1000, Some(999)),
            "not moved or rolled back"
        );
        assert!(!is_outsider(true, 1000, None), "no such account");
    }

    #[test]
    fn login_account_uses_sudo_and_root_drops_to_the_service_account() {
        let c = ctl_argv(&s(&["pair", "--qr"]), None);
        assert_eq!(
            as_service(1000, true, &c).join(" "),
            "/usr/bin/sudo -u tbase -- /usr/bin/env -u XDG_CONFIG_HOME -u XDG_DATA_HOME \
             HOME=/var/lib/tbase /var/lib/tbase/.local/bin/tbasectl pair --qr"
        );
        assert!(as_service(0, true, &c)
            .join(" ")
            .starts_with("/usr/sbin/runuser -u tbase -- "));
        assert_eq!(as_service(1000, false, &c)[1], "-n");
    }

    #[test]
    fn arguments_stay_separate_and_the_port_is_kept() {
        let c = ctl_argv(
            &s(&["update", "apply", "--source", "http://x/a b;c"]),
            Some("9000"),
        );
        assert_eq!(c.last().unwrap(), "http://x/a b;c");
        assert!(c.contains(&"TBASE_PORT=9000".to_string()));
    }
}
