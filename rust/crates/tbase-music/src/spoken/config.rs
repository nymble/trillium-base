// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Spoken libraries (`~/.config/trillium-base/spoken/libraries.toml`, unit-local).
//!
//! A library is a read-only root (e.g. the NAS `Media` share) plus where its items are:
//! `scan` folders whose sub-folders are items, and/or `item` entries listed one by one (a
//! sample set, or items that live outside `scan`). Optional per-item fields only fill what the
//! files and the Librarian's `item.yaml` do not carry; each one used is reported as a gap.
//! `collection` entries group items and non-audio members (ebooks, films) under one title.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Config {
    /// Optional catalog folder (holds `collections/*.yaml` and `collections/series/*.yaml`).
    /// Default (empty): `_meta/catalog` under each remote library root. Used when that tree is
    /// readable on this unit; never written by the player.
    #[serde(default)]
    pub catalog: String,
    #[serde(default)]
    pub library: Vec<Library>,
    /// The unit's own drive: where pulled copies live (the `[local]` table).
    #[serde(default)]
    pub local: Local,
}

/// The Pi-local library on the unit's drive. The drive may be absent; nothing here creates
/// `dir` itself (the drive's owner does), so an unmounted drive never fills the SD card.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Local {
    /// Data root on the drive. The library is `<dir>/library/spoken`, the manifest
    /// `<dir>/manifest.json`.
    pub dir: String,
    /// Spoken library folder under `dir`.
    pub library: String,
    /// Budget for temporary (evictable) copies, in GiB. Pinned copies are not counted.
    pub cap_gb: f64,
    /// Keep this much free on the drive (GiB, at most 10 % of the drive).
    pub floor_gb: f64,
}

impl Default for Local {
    fn default() -> Self {
        Local {
            dir: "/data/tbase".into(),
            library: "library/spoken".into(),
            cap_gb: 20.0,
            floor_gb: 20.0,
        }
    }
}

pub const LOCAL_ID: &str = "pi-spoken";

impl Local {
    pub fn dir_path(&self) -> std::path::PathBuf {
        crate::spoken::scan::expand(&self.dir)
    }
    pub fn root(&self) -> std::path::PathBuf {
        self.dir_path().join(&self.library)
    }
    pub fn manifest_path(&self) -> std::path::PathBuf {
        self.dir_path().join("manifest.json")
    }
    /// Pull staging (never scanned). On the drive, not a hidden folder under the library.
    pub fn staging(&self) -> std::path::PathBuf {
        self.dir_path().join("staging/from-nas")
    }
    /// The drive's data folder exists (it is never created here) and is not the empty
    /// mount point the drive manager leaves behind when the drive is unmounted (marked
    /// with `.tbase-not-mounted`; see docs/storage.md).
    pub fn available(&self) -> bool {
        let d = self.dir_path();
        d.is_dir() && !d.join(".tbase-not-mounted").exists()
    }
}

impl Config {
    /// The configured libraries plus the Pi-local one: if none is declared with
    /// `kind = "local"`, a default is added that mirrors the first remote library.
    pub fn libraries(&self) -> Vec<Library> {
        let mut v = self.library.clone();
        if !v.iter().any(|l| l.is_local()) {
            let mirror = v
                .iter()
                .find(|l| !l.is_local())
                .map(|l| l.id.clone())
                .unwrap_or_default();
            v.push(Library {
                id: LOCAL_ID.into(),
                name: "Pi library".into(),
                root: self.local.root().to_string_lossy().to_string(),
                scan: vec![String::new()],
                kind: "local".into(),
                mirror_of: mirror,
                ..Default::default()
            });
        }
        v
    }
    /// Where the catalog sidecars may be: the configured `catalog`, else `_meta/catalog` on each
    /// remote library (the Librarian's read-only mirror on the NAS).
    pub fn catalog_candidates(&self) -> Vec<std::path::PathBuf> {
        let p = self.catalog.trim();
        if !p.is_empty() {
            return vec![crate::spoken::scan::expand(p)];
        }
        self.library
            .iter()
            .filter(|l| !l.is_local())
            .map(|l| crate::spoken::scan::expand(&l.root).join("_meta/catalog"))
            .collect()
    }

    /// The Pi-local library (declared or default).
    pub fn local_library(&self) -> Option<Library> {
        self.libraries().into_iter().find(|l| l.is_local())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub root: String,
    #[serde(default)]
    pub scan: Vec<String>,
    #[serde(default)]
    pub item: Vec<ItemHint>,
    #[serde(default)]
    pub collection: Vec<CollectionDef>,
    /// `remote` (default: a read-only archive such as the NAS) or `local` (on this unit's drive).
    #[serde(default)]
    pub kind: String,
    /// For a local library: the remote library whose items it holds copies of.
    #[serde(default)]
    pub mirror_of: String,
}

impl Library {
    pub fn is_local(&self) -> bool {
        self.kind == "local"
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemHint {
    /// Item folder, relative to the library root.
    pub path: String,
    pub title: String,
    pub authors: Vec<String>,
    pub narrators: Vec<String>,
    pub series: String,
    pub series_index: Option<f64>,
    pub categories: Vec<String>,
    /// audiobook | lecture | oral-history | language-course | radio | music | spoken-word-album
    pub kind: String,
    pub year: Option<u32>,
    pub description: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectionDef {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub categories: Vec<String>,
    pub member: Vec<MemberDef>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MemberDef {
    /// listen | read | watch
    pub role: String,
    pub title: String,
    pub note: String,
    /// An item of this library (its folder, relative to the root): playable here.
    pub item: String,
    /// Start in that item at this part (1-based, as listed) ...
    pub start_part: Option<u32>,
    /// A folder or file under the root that is not a Spoken item (ebooks, a film): listed.
    pub path: String,
}

pub fn parse(text: &str) -> Result<Config, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// Folder names never entered when scanning: the music library's rules
/// (`librarian::skip_dir`: any folder whose name starts with `_`, plus `Music_in`, recycle and
/// snapshot folders, dot-folders) plus an item's `Extras/`, which is read only for
/// `chapters.tsv`. `_series` and `_collections` hold art, not items.
pub fn skip_dir(name: &str) -> bool {
    crate::librarian::skip_dir(name) || name.starts_with('@') || name == "Extras"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_catalog_is_the_nas_mirror_and_local_library_is_implied() {
        let c = parse("[[library]]\nid = \"nas\"\nname = \"Spoken\"\nroot = \"/mnt/net/nas-music\"\nscan = [\"Spoken\"]\n").unwrap();
        assert_eq!(
            c.catalog_candidates(),
            vec![std::path::PathBuf::from("/mnt/net/nas-music/_meta/catalog")]
        );
        let libs = c.libraries();
        assert_eq!(libs.len(), 2);
        let l = c.local_library().unwrap();
        assert!(l.is_local() && l.mirror_of == "nas" && l.root == "/data/tbase/library/spoken");
        assert_eq!(
            c.local.manifest_path(),
            std::path::PathBuf::from("/data/tbase/manifest.json")
        );
        let c2 = parse("catalog = \"/x/cat\"\n").unwrap();
        assert_eq!(
            c2.catalog_candidates(),
            vec![std::path::PathBuf::from("/x/cat")]
        );
    }

    #[test]
    fn local_table_sets_the_drive() {
        let c = parse("[local]\ndir = \"/media/lab/drive/tbase\"\ncap_gb = 5\n").unwrap();
        assert_eq!(
            c.local.root(),
            std::path::PathBuf::from("/media/lab/drive/tbase/library/spoken")
        );
        assert_eq!(c.local.cap_gb, 5.0);
    }
}
