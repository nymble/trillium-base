// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Read-only CIFS mounts for an SMB library source.
//!
//! Credentials live in `/etc/trillium-base/credentials/<source-id>-ro` (a standard
//! `username=` / `password=` / optional `domain=` file). They are never written to
//! `sources.toml` or to the index. A missing file means the source stays offline;
//! nothing is mounted automatically.

use std::path::{Path, PathBuf};
use std::process::Command;

pub const CREDENTIALS_DIR: &str = "/etc/trillium-base/credentials";
pub const CIFS_VERS: &str = "3.0";

pub fn credentials_path(source_id: &str) -> PathBuf {
    PathBuf::from(CREDENTIALS_DIR).join(format!("{source_id}-ro"))
}

pub fn credentials_exist(source_id: &str) -> bool {
    credentials_path(source_id).is_file()
}

/// Mount point for this source. Under the unit's runtime state so it is not a
/// well-known host path. Created as needed, never used as the library identity.
pub fn mount_point(source_id: &str) -> PathBuf {
    crate::expand(&format!("~/.local/state/trillium-base/mnt/{source_id}"))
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
    format!(
        "credentials={},vers={},ro,noserverino,nounix,iocharset=utf8,file_mode=0444,dir_mode=0555",
        credentials_path(source_id).display(),
        CIFS_VERS
    )
}

/// argv after `mount` for a dry-run or a real mount. Does not include secrets.
pub fn mount_command(source_id: &str, host: &str, share: &str, dest: &Path) -> Vec<String> {
    vec![
        "mount".into(),
        "-t".into(),
        "cifs".into(),
        unc(host, share),
        dest.to_string_lossy().into_owned(),
        "-o".into(),
        mount_options(source_id),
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
    let needle = format!(" {}", dest.display());
    text.lines().any(|l| l.contains(&needle))
}

/// Mount read-only if a credentials file exists and the path is not already mounted.
/// Never prompts for a password (`sudo -n`). Returns a clear error if credentials
/// are missing — callers should leave the source offline.
pub fn try_mount(source_id: &str, host: &str, share: &str) -> Result<PathBuf, String> {
    if host.trim().is_empty() || share.trim().is_empty() {
        return Err(
            "smb source needs a host and share (address hints; identity is library.yaml id)".into(),
        );
    }
    if !credentials_exist(source_id) {
        return Err(format!(
            "no credentials file {} (IT must create the read-only account and this file; credentials are never stored in sources.toml)",
            credentials_path(source_id).display()
        ));
    }
    let dest = mount_point(source_id);
    if is_mounted(&dest) {
        return Ok(dest);
    }
    std::fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let args = mount_command(source_id, host, share, &dest);
    // Prefer sudo -n so this does not block a console thread on a password.
    let out = Command::new("sudo")
        .arg("-n")
        .args(&args)
        .output()
        .or_else(|_| Command::new(&args[0]).args(&args[1..]).output())
        .map_err(|e| format!("mount cifs: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        // Never echo credentials; the options only contain the file path.
        return Err(format!(
            "could not mount {} at {}: {}",
            unc(host, share),
            dest.display(),
            stderr.trim()
        ));
    }
    Ok(dest)
}

pub fn try_unmount(source_id: &str) -> Result<(), String> {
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
    }

    #[test]
    fn mount_command_has_no_secret_and_uses_cifs_3() {
        let dest = Path::new("/tmp/mnt-test");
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
        assert!(err.contains("no credentials file"), "{err}");
        assert!(
            err.contains("/etc/trillium-base/credentials/no-such-source-xyz-ro"),
            "{err}"
        );
    }
}
