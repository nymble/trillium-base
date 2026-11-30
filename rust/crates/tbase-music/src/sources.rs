// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Library sources: `~/.config/trillium-base/music/sources.toml`.
//!
//! ```toml
//! [[source]]
//! id = "drive"
//! kind = "folder"            # folder | urls | library | smb | usb
//! path = "/srv/library/music"
//! collection = "music"       # music | recordings
//! optional = true            # missing path is "offline", not an error
//! format = "all"             # all | flac | lossy
//! # kind = "library" detects library.yaml at path (Librarian schema v1.1).
//! # kind = "smb" is a read-only CIFS mount (vers=3.0). Credentials live in
//! # /etc/trillium-base/credentials/<source-id>-ro, never in this file.
//! # host / share / address_hint are cached hints; identity is library.yaml id.
//! ```

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct SourceCfg {
    pub id: String,
    #[serde(default = "folder")]
    pub kind: String,
    pub path: String,
    #[serde(default = "music")]
    pub collection: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub read_only: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub optional: bool,
    /// `all` (default), `flac`, or `lossy`.
    #[serde(default = "all_fmt")]
    pub format: String,
    /// SMB / discovered host (hint, not identity).
    #[serde(default)]
    pub host: String,
    /// SMB share name (hint).
    #[serde(default)]
    pub share: String,
    /// Last known address (hint only).
    #[serde(default)]
    pub address_hint: String,
    /// Optional path inside the SMB share (CIFS prefixpath). Not identity.
    #[serde(default)]
    pub subpath: String,
    /// `library.yaml` `id`. This is the identity of the library.
    #[serde(default)]
    pub library_id: String,
    /// `master` | `mirror` | `staging` | `cache` | `branch` (from library.yaml or set by the unit).
    #[serde(default)]
    pub role: String,
}

fn folder() -> String {
    "folder".into()
}
fn music() -> String {
    "music".into()
}
fn yes() -> bool {
    true
}
fn all_fmt() -> String {
    "all".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Sources {
    #[serde(default)]
    pub source: Vec<SourceCfg>,
}

impl SourceCfg {
    /// Mount point or configured folder. For SMB this may be the whole share when
    /// CIFS `prefixpath` was not applied; use [`Self::library_root`] to walk the archive.
    pub fn abs_path(&self) -> PathBuf {
        if self.kind == "smb" && self.path.is_empty() {
            return crate::smb::mount_point(&self.id);
        }
        crate::expand(&self.path)
    }

    /// Directory that contains `library.yaml` (or the configured folder) and should be walked.
    ///
    /// When an SMB share is mounted at the share root instead of `subpath`, this falls back
    /// to `{mount}/{subpath}` if that directory exists and `library.yaml` is not at the mount
    /// root. Never writes to the share.
    pub fn library_root(&self) -> PathBuf {
        library_root_at(&self.abs_path(), &self.subpath)
    }
    pub fn is_remote(&self) -> bool {
        self.kind == "smb"
    }
    pub fn is_library_kind(&self) -> bool {
        self.kind == "library" || self.kind == "smb"
    }

    /// Human label for the source kind (never a bare id).
    pub fn kind_label(&self) -> &'static str {
        match self.kind.as_str() {
            "library" => "Librarian root",
            "smb" => "SMB share",
            "folder" => "Local folder",
            "usb" => "USB drive",
            "urls" => "URL list",
            _ => "Source",
        }
    }

    /// Human label for the library role; empty folder sources are "Local".
    pub fn role_label(&self) -> String {
        match self.role.as_str() {
            "master" => "Master".into(),
            "mirror" => "Mirror".into(),
            "staging" => "Staging".into(),
            "cache" => "Cache".into(),
            "branch" => "Branch".into(),
            "" if self.kind == "folder" || self.kind == "usb" => "Local".into(),
            "" => "—".into(),
            other => {
                let mut c = other.chars();
                match c.next() {
                    Some(f) => format!("{}{}", f.to_uppercase(), c.as_str()),
                    None => "—".into(),
                }
            }
        }
    }

    /// Friendly name: configured name or library.yaml title, never a bare source id when a better name exists.
    pub fn display_name(&self, db_name: &str, yaml_title: &str) -> String {
        for cand in [&self.name, db_name, yaml_title] {
            let t = cand.trim();
            if !t.is_empty() && t != self.id && t != self.library_id {
                return t.to_string();
            }
        }
        if !yaml_title.trim().is_empty() {
            return yaml_title.trim().to_string();
        }
        if !self.name.trim().is_empty() {
            return self.name.clone();
        }
        if !self.library_id.is_empty() {
            return self.library_id.clone();
        }
        self.id.clone()
    }

    /// One-line description under the name.
    pub fn description(&self, albums: i64) -> String {
        let n = if albums == 1 {
            "1 album".into()
        } else {
            format!("{albums} albums")
        };
        let sample = self.id.contains("fixture")
            || self.path.contains("fixtures/librarian")
            || self.library_id.contains("fixture");
        match self.kind.as_str() {
            "library" if sample => format!("Librarian format sample · {n}"),
            "library" => format!("Librarian library · {n}"),
            "smb" => format!("Read-only SMB share · {n}"),
            "usb" => format!("USB drive · {n}"),
            "folder" => format!("Folder on this unit · {n}"),
            _ => n,
        }
    }

    pub fn state_label(state: &str, present: bool, optional: bool) -> String {
        match state {
            "ok" => "Online".into(),
            "offline" | "" if !present => {
                if optional {
                    "Offline".into()
                } else {
                    "Missing".into()
                }
            }
            "disabled" => "Disconnected".into(),
            "error" => "Error".into(),
            "new" => "Not scanned".into(),
            s if s.is_empty() => "Unknown".into(),
            s => s.to_string(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty()
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(format!(
                "source id {:?}: use letters, digits, - or _",
                self.id
            ));
        }
        if !matches!(
            self.kind.as_str(),
            "folder" | "urls" | "library" | "smb" | "usb"
        ) {
            return Err(format!(
                "source {}: kind must be folder, urls, library, smb or usb",
                self.id
            ));
        }
        if !matches!(self.collection.as_str(), "music" | "recordings") {
            return Err(format!(
                "source {}: collection must be music or recordings",
                self.id
            ));
        }
        if !matches!(
            self.format.as_str(),
            "" | "all" | "flac" | "lossless" | "lossy"
        ) && !self.format.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return Err(format!(
                "source {}: format must be all, flac or lossy",
                self.id
            ));
        }
        if self.kind == "smb" {
            if self.host.is_empty() || self.share.is_empty() {
                return Err(format!("source {}: smb needs host and share (address hints; identity is library.yaml id)", self.id));
            }
        } else if self.path.is_empty() {
            return Err(format!("source {}: path is empty", self.id));
        }
        Ok(())
    }
}

impl Sources {
    /// Defaults for a Trillium Base unit. `recordings` is the recorder's own folder.
    pub fn defaults(recordings_dir: &str) -> Sources {
        let s =
            |id: &str, kind: &str, path: &str, coll: &str, name: &str, optional: bool| SourceCfg {
                id: id.into(),
                kind: kind.into(),
                path: path.into(),
                collection: coll.into(),
                name: name.into(),
                read_only: true,
                enabled: true,
                optional,
                format: "all".into(),
                host: String::new(),
                share: String::new(),
                address_hint: String::new(),
                library_id: String::new(),
                role: String::new(),
                subpath: String::new(),
            };
        Sources {
            source: vec![
                s(
                    "demo",
                    "folder",
                    "~/.local/share/trillium-base/music/demo",
                    "music",
                    "Demo albums (CC0)",
                    true,
                ),
                s("local", "folder", "~/Music", "music", "Local music", true),
                s(
                    "drive",
                    "folder",
                    "/srv/library/music",
                    "music",
                    "Library drive",
                    true,
                ),
                s(
                    "recordings",
                    "folder",
                    recordings_dir,
                    "recordings",
                    "Recordings on this unit",
                    true,
                ),
                s(
                    "drive-recordings",
                    "folder",
                    "/srv/library/recordings",
                    "recordings",
                    "Recordings on the drive",
                    true,
                ),
                s(
                    "radio",
                    "urls",
                    "~/.config/trillium-base/music/streams.m3u",
                    "music",
                    "Internet radio",
                    true,
                ),
            ],
        }
    }

    pub fn load_or_default(path: &Path, recordings_dir: &str) -> Result<Sources, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => {
                let s: Sources =
                    toml::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))?;
                for c in &s.source {
                    c.validate()?;
                }
                Ok(s)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(Sources::defaults(recordings_dir))
            }
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn to_toml(&self) -> String {
        format!(
            "# Trillium Base music sources. Edited by the console (Music > Sources) or by hand.\n{}",
            toml::to_string_pretty(self).unwrap_or_default()
        )
    }

    pub fn get(&self, id: &str) -> Option<&SourceCfg> {
        self.source.iter().find(|s| s.id == id)
    }
}

/// Walk root for a source whose mount or folder is `dest` and whose optional share
/// subfolder is `subpath`. Used by the scanner and by tests; does not create directories.
pub fn library_root_at(dest: &Path, subpath: &str) -> PathBuf {
    let dest = dest.to_path_buf();
    let sub = subpath.trim().trim_matches('/');
    if sub.is_empty() || dest.join("library.yaml").is_file() {
        return dest;
    }
    let nested = dest.join(sub);
    if nested.is_dir() {
        nested
    } else {
        dest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn library_root_uses_subpath_when_yaml_is_nested() {
        let tmp = std::env::temp_dir().join(format!("tbase-libroot-{}", std::process::id()));
        let music = tmp.join("Music");
        fs::create_dir_all(&music).unwrap();
        fs::write(music.join("library.yaml"), "id: test\n").unwrap();
        assert_eq!(library_root_at(&tmp, "Music"), music);
        assert_eq!(library_root_at(&tmp, "/Music/"), music);
        // prefixpath already applied (yaml at dest): stay at dest
        assert_eq!(library_root_at(&music, "Music"), music);
        // no subpath
        assert_eq!(library_root_at(&tmp, ""), tmp);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn library_root_stays_at_dest_if_subpath_missing() {
        let tmp = std::env::temp_dir().join(format!("tbase-libroot-miss-{}", std::process::id()));
        fs::create_dir_all(&tmp).unwrap();
        assert_eq!(library_root_at(&tmp, "Music"), tmp);
        let _ = fs::remove_dir_all(&tmp);
    }
}
