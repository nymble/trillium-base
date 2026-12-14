// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Compatibility with the pre-rename names ("pilab", before 2026-11-28), kept for one release.
//!
//! * Directories: `~/.config|.local/share|.local/state|.cache/pilab` become
//!   `.../trillium-base`. [`migrate_dirs`] moves an old directory across (same filesystem,
//!   so nothing is copied) and leaves a symlink under the old name.
//! * Environment variables: `PILAB_*` is still read when `TBASE_*` is not set.
//! * Recording ids: new takes are `tbase-rec-…`; `pilab-rec-…` ids and folders stay valid.
//! * File formats: `pilab-scene` scene files and `pilab.*` manifest ids are still accepted.

use std::path::{Path, PathBuf};

pub const DIR: &str = "trillium-base";
pub const OLD_DIR: &str = "pilab";
pub const REC_PREFIX: &str = "tbase-rec-";
pub const OLD_REC_PREFIX: &str = "pilab-rec-";
pub const OLD_SCENE_FORMAT: &str = "pilab-scene";

/// `TBASE_x`, else the old `PILAB_x`.
pub fn env(name: &str) -> Option<String> {
    env_os(name).and_then(|v| v.into_string().ok())
}

pub fn env_os(name: &str) -> Option<std::ffi::OsString> {
    // `name` is the new name, e.g. "TBASE_PORT".
    if let Some(v) = std::env::var_os(name) {
        return Some(v);
    }
    name.strip_prefix("TBASE_")
        .and_then(|rest| std::env::var_os(format!("PILAB_{rest}")))
}

/// True for a take id made by this or the previous release.
pub fn is_rec_id(id: &str) -> bool {
    id.starts_with(REC_PREFIX) || id.starts_with(OLD_REC_PREFIX)
}

/// The part after the prefix of a take id (`tbase-rec-2026…` or `pilab-rec-2026…`).
pub fn rec_stamp(id: &str) -> Option<&str> {
    id.strip_prefix(REC_PREFIX)
        .or_else(|| id.strip_prefix(OLD_REC_PREFIX))
}

/// Move `base/pilab` to `base/trillium-base` and leave `base/pilab` as a symlink to it.
/// Does nothing when there is no old directory, when the old name is already a symlink,
/// or when the new one exists. Returns true if it moved something.
pub fn migrate_dir(base: &Path) -> bool {
    let old = base.join(OLD_DIR);
    let new = base.join(DIR);
    let Ok(meta) = std::fs::symlink_metadata(&old) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() || std::fs::symlink_metadata(&new).is_ok() {
        return false;
    }
    if std::fs::rename(&old, &new).is_err() {
        return false;
    }
    let _ = std::os::unix::fs::symlink(DIR, &old);
    true
}

/// [`migrate_dir`] for the four XDG base directories of a user.
pub fn migrate_dirs(home: &Path) -> Vec<PathBuf> {
    let pick = |var: &str, rel: &str| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(rel))
    };
    let bases = [
        pick("XDG_CONFIG_HOME", ".config"),
        pick("XDG_DATA_HOME", ".local/share"),
        pick("XDG_STATE_HOME", ".local/state"),
        pick("XDG_CACHE_HOME", ".cache"),
    ];
    bases.into_iter().filter(|b| migrate_dir(b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_and_links() {
        let t = std::env::temp_dir().join(format!("tbase-legacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("pilab/music")).unwrap();
        std::fs::write(t.join("pilab/music/library.sqlite"), b"db").unwrap();
        assert!(migrate_dir(&t));
        assert_eq!(
            std::fs::read(t.join("trillium-base/music/library.sqlite")).unwrap(),
            b"db"
        );
        // The old path still works through the symlink.
        assert_eq!(
            std::fs::read(t.join("pilab/music/library.sqlite")).unwrap(),
            b"db"
        );
        assert!(!migrate_dir(&t), "second run does nothing");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn keeps_both_when_new_exists() {
        let t = std::env::temp_dir().join(format!("tbase-legacy2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("pilab")).unwrap();
        std::fs::create_dir_all(t.join("trillium-base")).unwrap();
        assert!(!migrate_dir(&t));
        assert!(t.join("pilab").is_dir());
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn rec_ids() {
        assert!(is_rec_id("pilab-rec-20261124-213005") && is_rec_id("tbase-rec-20261124-213005"));
        assert!(!is_rec_id("rec-1"));
        assert_eq!(rec_stamp("tbase-rec-1"), Some("1"));
        assert_eq!(rec_stamp("pilab-rec-1"), Some("1"));
    }
}
