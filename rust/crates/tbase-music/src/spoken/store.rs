// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Listening state, kept on the unit and never in the media or on the NAS: resume position,
//! finished flag and speed per item (keyed by `item_id`), bookmarks, and player settings.
//! Resume is keyed by `item_id` and stored as chapter + offset (plus the item-timeline
//! position as a fallback), so a re-chaptered item still resumes at the same words.
//!
//! `Store` is the persistence trait: `JsonFile` (one file, atomic replace) on the Trillium
//! Base; a SQLite store or the ZPOD's append-only log can implement it without changing
//! callers.

pub use tbase_spoken_model::listen::{
    now, resume_ms, smart_rewind_ms, Bookmark, ItemState, ListenState, Settings, LISTEN_SCHEMA,
};

/// Where listening state lives. Implementations must never write into media folders or the NAS.
pub trait Store: Send + Sync {
    fn load(&self) -> Result<ListenState, String>;
    fn save(&self, s: &ListenState) -> Result<(), String>;
}

/// One JSON file, replaced atomically (temp file, fsync, rename).
pub struct JsonFile(pub std::path::PathBuf);

impl Store for JsonFile {
    fn load(&self) -> Result<ListenState, String> {
        match std::fs::read(&self.0) {
            Ok(b) => ListenState::parse(&b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ListenState::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    fn save(&self, s: &ListenState) -> Result<(), String> {
        use std::io::Write;
        if let Some(d) = self.0.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let tmp = self.0.with_extension("tmp");
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(&s.to_json()).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.0).map_err(|e| e.to_string())
    }
}
