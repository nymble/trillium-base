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
    /// Optional git catalog (the folder that holds `collections/*.yaml` and
    /// `collections/series/*.yaml`). Used when that tree is readable on this unit;
    /// it is not copied onto the NAS by the player.
    #[serde(default)]
    pub catalog: String,
    #[serde(default)]
    pub library: Vec<Library>,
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
