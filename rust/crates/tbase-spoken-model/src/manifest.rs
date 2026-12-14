// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The local-library manifest, version 1 (`<dir>/manifest.json`, `/data/tbase/manifest.json` on
//! the Trillium Base and on a ZPOD that T-Base feeds). One entry per item copy held on a unit's
//! own drive. Moved from `tbase-music::spoken::local` with its JSON shape unchanged; the
//! additions below are all optional and are left out of the file when unset, so a manifest
//! written by an older build reads, and re-writes byte-for-byte the same.
//!
//! Added in 1: `Manifest.root`, `Entry.profile`, `Entry.checkout_id`.
//!
//! Readers ignore keys they do not know; a reader that rewrites the file should keep to its own
//! writer's fields (see the single-writer rule in `docs/spoken-shared-model.md`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The manifest version this crate reads and writes.
pub const MANIFEST_VERSION: u32 = 1;

/// One file of a copied item folder.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct FileRec {
    /// Relative to the local library root (exFAT-safe).
    pub rel: String,
    /// The archive path of this file, relative to the local library root, when it differs from
    /// `rel` (a character exFAT does not allow was replaced).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub src: String,
    pub size: u64,
    pub sha256: String,
}

/// One item copy on a unit's drive.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Entry {
    /// Catalog item id (UUID5), the key everywhere.
    pub item_id: String,
    pub title: String,
    /// `temp` or `pinned`.
    pub tier: String,
    pub source_library: String,
    pub source_path: String,
    pub local_library: String,
    /// The item folder, relative to the local library root: `<Creator>/<Title (Year)>`. The root
    /// is `Manifest.root` when set, else the reader's own (on the Trillium Base,
    /// `<dir>/library/spoken`; on a ZPOD, `/data/media/spoken`). Never absolute.
    pub local_path: String,
    pub bytes: u64,
    /// Files of the item folder (audio, sidecars, cover).
    pub files: Vec<FileRec>,
    /// Series art copied with the item; shared with the other items of that series.
    #[serde(default)]
    pub shared: Vec<FileRec>,
    pub pulled_at: u64,
    pub verified_at: u64,
    pub last_used: u64,
    /// Where each file's expected sha256 came from: `files.tsv` (the Librarian's) or `source`
    /// (computed from the archive file during the pull).
    #[serde(default)]
    pub sha_from: String,
    /// True when a file or folder name was changed to one exFAT accepts (the original is
    /// `source_path`; the on-disk name is `local_path` / `files[].rel`).
    #[serde(default)]
    pub path_mapped: bool,
    /// Device profile the copy was prepared for, e.g. `zpod-spoken-v1` (MP3 mono 64 kbps, see
    /// `derived/zpod-spoken-v1/`). Absent for a plain byte-for-byte copy of the archive item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The checkout this copy belongs to (circulation record id); absent for a pin or a cache copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_id: Option<String>,
}

/// Why a manifest could not be read.
#[derive(Clone, Debug, PartialEq)]
pub enum ManifestError {
    /// Not valid JSON for a manifest.
    Parse(String),
    /// Written by a newer version than this reader understands.
    UnsupportedVersion(u32),
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManifestError::Parse(e) => write!(f, "manifest: {e}"),
            ManifestError::UnsupportedVersion(v) => {
                write!(f, "manifest version {v} is newer than {MANIFEST_VERSION}")
            }
        }
    }
}

impl std::error::Error for ManifestError {}

/// `manifest.json`: every item copy a unit holds, by item id.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    /// Where `Entry.local_path` is relative to, when the file says (a ZPOD manifest sets
    /// `/data/media/spoken`). Absent on the Trillium Base, whose root comes from its config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    pub items: BTreeMap<String, Entry>,
}

impl Default for Manifest {
    fn default() -> Self {
        Manifest {
            version: MANIFEST_VERSION,
            root: None,
            items: BTreeMap::new(),
        }
    }
}

impl Manifest {
    /// Strict read: bad JSON and a version newer than [`MANIFEST_VERSION`] are errors. Version 0
    /// (a hand-made file) is accepted as 1.
    pub fn parse(bytes: &[u8]) -> Result<Manifest, ManifestError> {
        let m: Manifest =
            serde_json::from_slice(bytes).map_err(|e| ManifestError::Parse(e.to_string()))?;
        if m.version > MANIFEST_VERSION {
            return Err(ManifestError::UnsupportedVersion(m.version));
        }
        Ok(m)
    }

    /// Lenient read used by the Trillium Base: a missing or unreadable file is an empty manifest.
    pub fn load(path: &Path) -> Manifest {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Write atomically (temp file, then rename).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, data).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn tier_bytes(&self, tier: &str) -> (usize, u64) {
        self.items
            .values()
            .filter(|e| e.tier == tier)
            .fold((0, 0), |(n, b), e| (n + 1, b + e.bytes))
    }

    /// The library root for this manifest: its own `root`, else `default_root`.
    pub fn root_or<'a>(&'a self, default_root: &'a Path) -> &'a Path {
        self.root.as_deref().map(Path::new).unwrap_or(default_root)
    }

    /// The item folder of `e` on disk.
    pub fn item_dir(&self, e: &Entry, default_root: &Path) -> PathBuf {
        self.root_or(default_root).join(&e.local_path)
    }

    /// The file `f` of `e` on disk (`f.rel` is relative to the same root as `local_path`).
    pub fn file_path(&self, f: &FileRec, default_root: &Path) -> PathBuf {
        self.root_or(default_root).join(&f.rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Trillium Base manifest as written before the shared crate existed.
    const V1_PI: &str = r#"{
      "version": 1,
      "items": {
        "0818e77c-8ed4-50cb-8270-b0a6146ab75e": {
          "item_id": "0818e77c-8ed4-50cb-8270-b0a6146ab75e",
          "title": "Some Title",
          "tier": "pinned",
          "source_library": "nas-media-spoken",
          "source_path": "Spoken/Some Creator/Some Title (2001)",
          "local_library": "pi-spoken",
          "local_path": "Some Creator/Some Title (2001)",
          "bytes": 12,
          "files": [{"rel": "Some Creator/Some Title (2001)/a.mp3", "size": 12, "sha256": "ab"}],
          "pulled_at": 1, "verified_at": 2, "last_used": 3,
          "sha_from": "files.tsv", "path_mapped": false
        }
      }
    }"#;

    #[test]
    fn current_pi_manifest_reads_and_the_new_fields_are_absent() {
        let m = Manifest::parse(V1_PI.as_bytes()).unwrap();
        let e = &m.items["0818e77c-8ed4-50cb-8270-b0a6146ab75e"];
        assert_eq!(e.local_path, "Some Creator/Some Title (2001)");
        assert!(e.profile.is_none() && e.checkout_id.is_none() && m.root.is_none());
        // Written back, the optional keys do not appear.
        let out = String::from_utf8(serde_json::to_vec(&m).unwrap()).unwrap();
        assert!(
            !out.contains("profile") && !out.contains("checkout_id") && !out.contains("\"root\"")
        );
        // And the written form parses to the same thing.
        let again = Manifest::parse(out.as_bytes()).unwrap();
        assert_eq!(again.items.len(), 1);
    }

    #[test]
    fn zpod_entry_with_root_profile_and_checkout() {
        let mut m = Manifest::parse(V1_PI.as_bytes()).unwrap();
        m.root = Some("/data/media/spoken".into());
        let e = m.items.values_mut().next().unwrap();
        e.profile = Some("zpod-spoken-v1".into());
        e.checkout_id = Some("co-1".into());
        let m2 = Manifest::parse(&serde_json::to_vec(&m).unwrap()).unwrap();
        let e = m2.items.values().next().unwrap();
        assert_eq!(e.profile.as_deref(), Some("zpod-spoken-v1"));
        assert_eq!(e.checkout_id.as_deref(), Some("co-1"));
        let dflt = Path::new("/elsewhere");
        assert_eq!(
            m2.item_dir(e, dflt),
            Path::new("/data/media/spoken/Some Creator/Some Title (2001)")
        );
        assert_eq!(
            m2.file_path(&e.files[0], dflt),
            Path::new("/data/media/spoken/Some Creator/Some Title (2001)/a.mp3")
        );
        let m3 = Manifest::default();
        assert_eq!(m3.root_or(dflt), dflt);
    }

    #[test]
    fn unknown_keys_are_ignored_and_a_newer_version_is_refused() {
        let j = V1_PI.replace("\"version\": 1,", "\"version\": 1, \"future_key\": [1,2],");
        assert!(Manifest::parse(j.as_bytes()).is_ok());
        let j = V1_PI.replace("\"version\": 1,", "\"version\": 2,");
        assert_eq!(
            Manifest::parse(j.as_bytes()).unwrap_err(),
            ManifestError::UnsupportedVersion(2)
        );
        assert!(matches!(
            Manifest::parse(b"{"),
            Err(ManifestError::Parse(_))
        ));
        // The Trillium Base's lenient load is unchanged: unreadable means empty.
        assert!(Manifest::load(Path::new("/nonexistent/manifest.json"))
            .items
            .is_empty());
    }
}
