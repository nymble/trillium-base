// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Read-only CIFS mounts for an SMB library source.
//!
//! Credentials live in `/etc/trillium-base/credentials/<source-id>-ro` (a standard
//! `username=` / `password=` / optional `domain=` file). They are never written to
//! `sources.toml` or to the index, never placed on a command line, and never
//! returned by the API. The privileged helper
//! `/usr/local/sbin/tbase-library-helper` writes the file (mode 0600, root only)
//! and mounts at `/mnt/net/<source-id>` with a systemd automount.

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const CREDENTIALS_DIR: &str = "/etc/trillium-base/credentials";
pub const CIFS_VERS: &str = "3.0";
pub const MNT_ROOT: &str = "/mnt/net";
pub const HELPER: &str = "/usr/local/sbin/tbase-library-helper";

pub fn credentials_path(source_id: &str) -> PathBuf {
    PathBuf::from(CREDENTIALS_DIR).join(format!("{source_id}-ro"))
}

pub fn credentials_exist(source_id: &str) -> bool {
    credentials_path(source_id).is_file()
}

/// Mount point for this source: `/mnt/net/<source-id>`. Identity is still
/// `library.yaml` id, never this path or the host.
pub fn mount_point(source_id: &str) -> PathBuf {
    PathBuf::from(MNT_ROOT).join(source_id)
}

pub fn valid_source_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'-' | b'_' | b'.'))
        && id != "."
        && id != ".."
}

pub fn valid_host(host: &str) -> bool {
    let b = host.as_bytes();
    !b.is_empty()
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'-' | b'_' | b'.'))
}

pub fn valid_share(share: &str) -> bool {
    !share.is_empty()
        && share
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '$' | ' '))
        && !share.contains(['&', ';', '|', '`', '<', '>', '(', ')'])
}

pub fn valid_subpath(p: &str) -> bool {
    p.is_empty()
        || (!p.starts_with('/')
            && !p.split('/').any(|c| c == ".." || c.is_empty())
            && !p.contains(['&', ';', '|', '`', '<', '>', '(', ')']))
}

/// Classify mount(cifs) stderr into a stable class for the console.
pub fn classify_mount_error(stderr: &str) -> &'static str {
    let s = stderr.to_ascii_lowercase();
    let has = |xs: &[&str]| xs.iter().any(|x| s.contains(x));
    if has(&[
        "permission denied",
        "logon_failure",
        "logon failure",
        "access denied",
        "mount error(13)",
        "nt_status_logon_failure",
        "nt_status_access_denied",
        "nt_status_wrong_password",
        "nt_status_logon_type_not_granted",
    ]) {
        "auth"
    } else if has(&[
        "nt_status_bad_network_name",
        "mount error(2)",
        "no such file or directory",
        "unknown error 2",
        "nt_status_object_name_not_found",
        "bad network name",
    ]) {
        "share"
    } else if has(&[
        "network is unreachable",
        "no route to host",
        "name or service not known",
        "host is down",
        "timed out",
        "connection timed out",
        "connection refused",
        "nt_status_host_unreachable",
        "nt_status_network_unreachable",
        "nt_status_io_timeout",
        "could not resolve",
    ]) {
        "host"
    } else if (s.contains("smb")
        || s.contains("cifs")
        || s.contains("dialect")
        || s.contains("vers"))
        && (s.contains("dialect")
            || s.contains("protocol")
            || s.contains("vers=")
            || s.contains("mount error(95)"))
    {
        "smbver"
    } else {
        "other"
    }
}

pub fn class_message(class: &str, fallback: &str) -> String {
    match class {
        "auth" => "Authentication failed. Check the username and password.".into(),
        "share" => "Share not found. Check the share name and path on the server.".into(),
        "host" => {
            "Host unreachable. Check that the server is on and visible on the network.".into()
        }
        "smbver" => "The server did not accept SMB 3.0. Trillium Base only mounts SMB 3.".into(),
        _ if fallback.is_empty() => "Connection failed.".into(),
        _ => fallback.chars().take(240).collect(),
    }
}

/// CIFS share path `//host/share` from address hints (not identity).
pub fn unc(host: &str, share: &str) -> String {
    let host = host.trim().trim_end_matches('/');
    let share = share.trim().trim_start_matches('/');
    format!("//{host}/{share}")
}

/// Mount options. The credentials file is referenced by path; its contents are
/// never put on the command line or in logs.
pub fn mount_options(source_id: &str) -> String {
    mount_options_ex(source_id, "")
}

pub fn mount_options_ex(source_id: &str, subpath: &str) -> String {
    let mut opts = format!(
        "credentials={},vers={},ro,noserverino,nounix,iocharset=utf8,file_mode=0444,dir_mode=0555",
        credentials_path(source_id).display(),
        CIFS_VERS
    );
    let sub = subpath.trim().trim_matches('/');
    if !sub.is_empty() {
        opts.push_str(&format!(",prefixpath={sub}"));
    }
    opts
}

/// argv after `mount` for a dry-run or a real mount. Does not include secrets.
pub fn mount_command(source_id: &str, host: &str, share: &str, dest: &Path) -> Vec<String> {
    mount_command_ex(source_id, host, share, "", dest)
}

pub fn mount_command_ex(
    source_id: &str,
    host: &str,
    share: &str,
    subpath: &str,
    dest: &Path,
) -> Vec<String> {
    vec![
        "mount".into(),
        "-t".into(),
        "cifs".into(),
        unc(host, share),
        dest.to_string_lossy().into_owned(),
        "-o".into(),
        mount_options_ex(source_id, subpath),
    ]
}

pub fn is_mounted(dest: &Path) -> bool {
    if !dest.exists() {
        return false;
    }
    let Ok(text) = std::fs::read_to_string("/proc/mounts") else {
        // Non-Linux tests: treat an existing dest as not mounted.
        return false;
    };
    text.lines().any(|l| {
        l.split_whitespace()
            .nth(1)
            .is_some_and(|p| p == dest.to_string_lossy().as_ref())
    })
}

pub fn helper_available() -> bool {
    Path::new(HELPER).is_file()
}

/// Run the privileged helper via `sudo -n`. `stdin_text` is used only for
/// `write-cred` / `test-mount` (username + password). It is never logged or
/// placed on argv. On failure the helper's JSON `{class, error}` is returned.
pub fn run_helper(args: &[&str], stdin_text: Option<&str>) -> Result<Value, String> {
    let mut cmd = Command::new("sudo");
    cmd.arg("-n")
        .arg(HELPER)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("library helper: {e}"))?;
    if let Some(input) = stdin_text {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
    } else if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"");
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("library helper: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let parsed = serde_json::from_str::<Value>(stdout.trim());
    if out.status.success() {
        return parsed.map_err(|e| format!("library helper: bad status JSON: {e}"));
    }
    if let Ok(v) = parsed {
        let class = v["class"].as_str().unwrap_or("other");
        let err = v["error"].as_str().unwrap_or("Connection failed.");
        let msg = class_message(class, err);
        // Surface the class for the console without leaking stderr secrets.
        if !msg.is_empty() {
            return Err(format!("{class}:{msg}"));
        }
        let _ = msg;
    }
    let class = classify_mount_error(&stderr);
    Err(format!("{class}:{}", class_message(class, stderr.trim())))
}

/// Parse a helper error of the form `class:message` into JSON the console can show.
pub fn error_json(err: &str) -> Value {
    let (class, message) = if let Some((c, m)) = err.split_once(':') {
        if matches!(c, "auth" | "share" | "host" | "smbver" | "other") {
            (c, m.to_string())
        } else {
            ("other", err.to_string())
        }
    } else {
        ("other", err.to_string())
    };
    serde_json::json!({ "ok": false, "class": class, "error": message })
}

/// Mount read-only if a credentials file exists and the path is not already mounted.
/// Prefers the privileged helper. Never prompts for a password (`sudo -n`).
pub fn try_mount(source_id: &str, host: &str, share: &str) -> Result<PathBuf, String> {
    try_mount_ex(source_id, host, share, "")
}

pub fn try_mount_ex(
    source_id: &str,
    host: &str,
    share: &str,
    subpath: &str,
) -> Result<PathBuf, String> {
    if host.trim().is_empty() || share.trim().is_empty() {
        return Err(
            "smb source needs a host and share (address hints; identity is library.yaml id)".into(),
        );
    }
    if !credentials_exist(source_id) && !helper_available() {
        return Err(format!(
            "no credentials file {} (add the library in the console; credentials are never stored in sources.toml)",
            credentials_path(source_id).display()
        ));
    }
    let dest = mount_point(source_id);
    if is_mounted(&dest) {
        // A previous mount of the whole share (no prefixpath) must be remounted
        // so the scanner does not walk recycle bins and other share folders.
        if crate::sources::library_root_at(&dest, subpath) != dest {
            let _ = try_unmount(source_id);
            if is_mounted(&dest) {
                // Busy (a scan or the player still has files open). The scanner
                // falls back to dest/subpath and does not write to the share.
                return Ok(dest);
            }
        } else {
            return Ok(dest);
        }
    }
    if helper_available() {
        run_helper(&["mount-now", source_id, host, share, subpath], None)?;
        return Ok(dest);
    }
    if !credentials_exist(source_id) {
        return Err(format!(
            "no credentials file {} (add the library in the console; credentials are never stored in sources.toml)",
            credentials_path(source_id).display()
        ));
    }
    std::fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let args = mount_command_ex(source_id, host, share, subpath, &dest);
    let out = Command::new("sudo")
        .arg("-n")
        .args(&args)
        .output()
        .or_else(|_| Command::new(&args[0]).args(&args[1..]).output())
        .map_err(|e| format!("mount cifs: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let class = classify_mount_error(&stderr);
        return Err(format!("{class}:{}", class_message(class, stderr.trim())));
    }
    Ok(dest)
}

pub fn try_unmount(source_id: &str) -> Result<(), String> {
    if helper_available() {
        let _ = run_helper(&["unmount", source_id], None);
        return Ok(());
    }
    let dest = mount_point(source_id);
    if !is_mounted(&dest) {
        return Ok(());
    }
    let out = Command::new("sudo")
        .args(["-n", "umount", &dest.to_string_lossy()])
        .output()
        .or_else(|_| Command::new("umount").arg(&dest).output())
        .map_err(|e| format!("umount: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "umount {}: {}",
            dest.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_never_use_the_source_path() {
        let p = credentials_path("nas-music");
        assert_eq!(
            p,
            PathBuf::from("/etc/trillium-base/credentials/nas-music-ro")
        );
        let opts = mount_options("nas-music");
        assert!(opts.contains("vers=3.0"));
        assert!(opts.contains("ro,"));
        assert!(opts.contains("/etc/trillium-base/credentials/nas-music-ro"));
        assert!(!opts.to_lowercase().contains("password="));
        assert_eq!(
            mount_point("nas-music"),
            PathBuf::from("/mnt/net/nas-music")
        );
        let with = mount_options_ex("nas-music", "Music");
        assert!(with.contains("prefixpath=Music"));
        assert!(!with.to_lowercase().contains("password="));
    }

    #[test]
    fn mount_command_has_no_secret_and_uses_cifs_3() {
        let dest = Path::new("/mnt/net/lib1");
        let cmd = mount_command("lib1", "fileserver.local", "Media", dest);
        assert_eq!(cmd[0], "mount");
        assert_eq!(cmd[2], "cifs");
        assert_eq!(cmd[3], "//fileserver.local/Media");
        assert!(cmd[6].contains("vers=3.0"));
        assert!(cmd.iter().all(|a| !a.to_lowercase().contains("password")));
    }

    #[test]
    fn try_mount_without_credentials_is_offline_not_a_prompt() {
        let err = try_mount("no-such-source-xyz", "example.local", "Share").unwrap_err();
        assert!(
            err.contains("no credentials file") || err.contains("auth:"),
            "{err}"
        );
    }

    #[test]
    fn classify_auth_share_host_and_smb_version() {
        assert_eq!(
            classify_mount_error("mount error(13): Permission denied\nNT_STATUS_LOGON_FAILURE"),
            "auth"
        );
        assert_eq!(
            classify_mount_error(
                "mount error(2): No such file or directory\nNT_STATUS_BAD_NETWORK_NAME"
            ),
            "share"
        );
        assert_eq!(
            classify_mount_error(
                "could not resolve address for fileserver.local: Name or service not known"
            ),
            "host"
        );
        assert_eq!(classify_mount_error("Host is down"), "host");
        assert_eq!(
            classify_mount_error("CIFS: protocol dialect not supported (vers=3.0)"),
            "smbver"
        );
        assert_eq!(
            class_message("auth", "raw"),
            "Authentication failed. Check the username and password."
        );
    }

    #[test]
    fn source_id_and_host_validation_reject_shell_metacharacters() {
        assert!(valid_source_id("media"));
        assert!(valid_source_id("nas-media-music"));
        assert!(!valid_source_id("../etc"));
        assert!(!valid_source_id("id;rm"));
        assert!(!valid_source_id(""));
        assert!(valid_host("fileserver.local"));
        assert!(valid_host("NAS-4x12"));
        assert!(!valid_host("host;id"));
        assert!(!valid_host("10.10.1.190;rm"));
        assert!(valid_share("Media"));
        assert!(valid_subpath("Music"));
        assert!(!valid_subpath("../etc"));
        assert!(!valid_subpath("/Music"));
    }
}
