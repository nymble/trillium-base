// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Library sources: `~/.config/trillium-base/music/sources.toml`.
//!
//! ```toml
//! [[source]]
//! id = "drive"
//! kind = "folder"            # folder | urls | library | smb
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
    pub fn abs_path(&self) -> PathBuf {
        if self.kind == "smb" && self.path.is_empty() {
            return crate::smb::mount_point(&self.id);
        }
        crate::expand(&self.path)
    }
    pub fn is_remote(&self) -> bool {
        self.kind == "smb"
    }
    pub fn is_library_kind(&self) -> bool {
        self.kind == "library" || self.kind == "smb"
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
        if !matches!(self.kind.as_str(), "folder" | "urls" | "library" | "smb") {
            return Err(format!(
                "source {}: kind must be folder, urls, library or smb",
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
