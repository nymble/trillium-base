// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! What the Spoken index holds: items (audiobooks, lectures, oral histories, courses ...),
//! their files and chapters, and collections. Moved here unchanged from
//! `tbase-music::spoken::model` (which re-exports it).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative to the library root.
    pub rel: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub codec: String,
    pub rate: u32,
    pub channels: u32,
    pub kbps: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    /// Group heading (a disc, a lecture, a part); empty when the item has one group.
    pub part: String,
    pub start_ms: u64,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    /// `item.yaml` (catalog id) or `derived` (provisional, from the path).
    pub id_source: String,
    pub library: String,
    pub path: String,
    pub kind: String,
    pub title: String,
    pub authors: Vec<String>,
    pub narrators: Vec<String>,
    /// The catalog says the narrator is not known (`spoken.narrators_unknown: true`); shown as
    /// "Narrator unknown" rather than left blank.
    #[serde(default)]
    pub narrators_unknown: bool,
    pub series: String,
    /// Catalog `part_of.series_id` when the sidecar has one.
    #[serde(default)]
    pub series_id: String,
    pub series_index: Option<f64>,
    pub categories: Vec<String>,
    pub year: Option<u32>,
    pub description: String,
    pub duration_ms: u64,
    pub files: Vec<FileEntry>,
    pub chapters: Vec<Chapter>,
    /// Where chapters came from: chapters.tsv | files
    pub chapter_source: String,
    /// Cover: a picture file in the folder (relative to the root) or `embedded:<rel>`.
    pub cover: String,
    /// How the cover was found: "folder:<name>", "embedded:<rel>", "cache", or empty.
    #[serde(default)]
    pub cover_source: String,
    pub resume: bool,
    pub default_speed: Option<f64>,
    /// Newest file modification time (seconds since 1970), for "recently added".
    pub added: u64,
    /// Where each shown field came from (field -> source), and what is missing.
    pub provenance: Vec<(String, String)>,
    pub gaps: Vec<String>,
    /// Collections this item belongs to (ids).
    pub collections: Vec<String>,
    /// Why the alpha player cannot play this item (empty when it can).
    #[serde(default)]
    pub unsupported: String,
    /// Size of the item's files in bytes (the sidecar's `bytes`, else the audio files' sizes).
    #[serde(default)]
    pub bytes: u64,
    /// Every library that holds this item (same `id`). `library` and `path` above are the
    /// first of them; the player prefers a complete local one.
    #[serde(default)]
    pub copies: Vec<Copy>,
}

/// One library's copy of an item. The item keeps a single identity (`Item.id`) across
/// libraries; copies are never merged by guesswork, only by the same catalog id.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Copy {
    pub library: String,
    /// `remote` (read-only archive) or `local` (on this unit's drive).
    pub kind: String,
    /// The item folder (or file) relative to that library's root.
    pub path: String,
    /// Local copies only: `temp` (cache, evictable), `pinned` (archive copy) or empty
    /// (found on the drive but not in the manifest).
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub last_used: u64,
    /// Local copies only: the drive holding it is not attached right now. The copy is
    /// kept in the library (it comes back with the drive) but cannot be played.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offline: bool,
}

impl Item {
    /// The copy in library `lib`, if any.
    pub fn copy_in(&self, lib: &str) -> Option<&Copy> {
        self.copies.iter().find(|c| c.library == lib)
    }

    /// Path of `file` inside `copy` (relative to that copy's library root).
    pub fn rel_in(&self, copy: &Copy, rel: &str) -> String {
        match rel.strip_prefix(self.path.as_str()) {
            Some(rest) => format!("{}{}", copy.path, rest),
            None => rel.to_string(),
        }
    }

    /// Where the item is: `remote` (only in a read-only archive), `temp`, `pinned`, or
    /// `local` (on the drive, outside the manifest).
    pub fn availability(&self) -> &'static str {
        // Where it plays from now: a copy on a drive that is not attached does not count.
        let local: Vec<&Copy> = self
            .copies
            .iter()
            .filter(|c| c.kind == "local" && !c.offline)
            .collect();
        if local.is_empty() {
            if !self.copies.is_empty() && self.copies.iter().all(|c| c.offline) {
                "offline"
            } else {
                "remote"
            }
        } else if local.iter().any(|c| c.tier == "pinned") {
            "pinned"
        } else if local.iter().any(|c| c.tier == "temp") {
            "temp"
        } else {
            "local"
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MemberFile {
    pub name: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Member {
    pub role: String,
    pub title: String,
    pub note: String,
    pub item_id: String,
    pub start_ms: Option<u64>,
    pub path: String,
    pub present: bool,
    pub files: Vec<MemberFile>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Collection {
    pub id: String,
    pub library: String,
    pub title: String,
    pub summary: String,
    pub categories: Vec<String>,
    pub members: Vec<Member>,
    /// Relative path, "cache", or empty (the page then uses a mosaic or a generated cover).
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub cover_source: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Series {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub library: String,
    /// Relative path to `cover.jpg` in the archive, or empty.
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub cover_source: String,
    pub members: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Index {
    pub built: u64,
    pub items: Vec<Item>,
    pub collections: Vec<Collection>,
    #[serde(default)]
    pub series: Vec<Series>,
    pub problems: Vec<String>,
}

impl Index {
    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }
}
