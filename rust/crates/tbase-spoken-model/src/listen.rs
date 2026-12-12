// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Listening state on one unit: resume position, finished flag and speed per item (keyed by
//! `item_id`), bookmarks and player settings; resume is stored as chapter + offset, with the
//! item-timeline position as a fallback, so a re-chaptered item still resumes at the same
//! words. Moved here unchanged from `tbase-music::spoken::store` (which keeps the `Store`
//! trait and the `JsonFile` store and re-exports these). The records that travel between units
//! are in [`crate::sync`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// `ListenState.schema` as written by [`ListenState::to_json`].
pub const LISTEN_SCHEMA: u32 = 1;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemState {
    /// Chapter index and offset into it (the resume key, with the item id).
    pub chapter: u32,
    pub chapter_offset_ms: u64,
    /// Item-timeline position (fallback when the chapter list changed shape).
    pub pos_ms: u64,
    pub chapters: u32,
    pub duration_ms: u64,
    pub finished: bool,
    pub speed: Option<f64>,
    /// Unix seconds.
    pub last_played: u64,
    pub updated: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Bookmark {
    pub id: String,
    pub item_id: String,
    pub pos_ms: u64,
    pub chapter: String,
    pub note: String,
    pub created: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub skip_back_s: u32,
    pub skip_fwd_s: u32,
    /// Go back a little when resuming after a pause (3 s after 30 s, 10 s after 5 min, 30 s after an hour).
    pub smart_rewind: bool,
    /// Spoken player volume 0-100 (its own gain; device levels are not touched).
    pub volume: u32,
    pub default_speed: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            skip_back_s: 15,
            skip_fwd_s: 30,
            smart_rewind: true,
            volume: 50,
            default_speed: 1.0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ListenState {
    pub schema: u32,
    pub items: BTreeMap<String, ItemState>,
    pub bookmarks: Vec<Bookmark>,
    pub settings: Settings,
    /// The item in the player (kept across restarts).
    pub current: String,
}

/// Unix seconds.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl ListenState {
    pub fn parse(bytes: &[u8]) -> Result<ListenState, String> {
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    }
    pub fn to_json(&self) -> Vec<u8> {
        let mut s = self.clone();
        s.schema = LISTEN_SCHEMA;
        serde_json::to_vec_pretty(&s).unwrap_or_default()
    }
    pub fn item(&mut self, id: &str) -> &mut ItemState {
        self.items.entry(id.to_string()).or_default()
    }
    /// Record a position (item timeline) with its chapter (index, chapter start, chapter
    /// count); within 30 s of the end counts as finished.
    pub fn record(&mut self, id: &str, pos_ms: u64, duration_ms: u64, chapter: (u32, u64, u32)) {
        let t = now();
        let s = self.item(id);
        s.pos_ms = pos_ms.min(duration_ms.max(pos_ms));
        s.chapter = chapter.0;
        s.chapter_offset_ms = pos_ms.saturating_sub(chapter.1);
        s.chapters = chapter.2;
        s.duration_ms = duration_ms;
        s.last_played = t;
        s.updated = t;
        if duration_ms > 0 && pos_ms + 30_000 >= duration_ms {
            s.finished = true;
        }
    }
    pub fn add_bookmark(
        &mut self,
        item_id: &str,
        pos_ms: u64,
        chapter: &str,
        note: &str,
    ) -> Bookmark {
        let t = now();
        let id = format!("b{}{:03}", t, self.bookmarks.len() % 1000);
        let b = Bookmark {
            id,
            item_id: item_id.into(),
            pos_ms,
            chapter: chapter.into(),
            note: note.trim().into(),
            created: t,
        };
        self.bookmarks.push(b.clone());
        b
    }
}

/// Resume point on the item timeline from the stored chapter + offset; `starts` are the
/// item's chapter starts now. Falls back to the stored position if the chapter list changed.
pub fn resume_ms(s: &ItemState, starts: &[u64], duration_ms: u64) -> u64 {
    let p = if s.chapters as usize == starts.len() && (s.chapter as usize) < starts.len() {
        starts[s.chapter as usize] + s.chapter_offset_ms
    } else {
        s.pos_ms
    };
    p.min(duration_ms)
}

/// How far to go back when resuming after `paused_s` seconds.
pub fn smart_rewind_ms(paused_s: u64) -> u64 {
    match paused_s {
        0..=29 => 0,
        30..=299 => 3_000,
        300..=3599 => 10_000,
        _ => 30_000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_near_the_end_and_round_trip() {
        let mut s = ListenState::default();
        s.record("a", 10_000, 100_000, (1, 8_000, 3));
        assert!(!s.items["a"].finished);
        assert_eq!(
            resume_ms(&s.items["a"], &[0, 8_000, 50_000], 100_000),
            10_000
        );
        // Re-chaptered with the same count: chapter 1 moved, the offset follows it.
        assert_eq!(
            resume_ms(&s.items["a"], &[0, 9_000, 50_000], 100_000),
            11_000
        );
        // Different shape: the timeline position is used.
        assert_eq!(resume_ms(&s.items["a"], &[0, 9_000], 100_000), 10_000);
        s.record("a", 75_000, 100_000, (2, 50_000, 3));
        assert!(s.items["a"].finished);
        s.add_bookmark("a", 5_000, "Ch 1", " note ");
        let t = ListenState::parse(&s.to_json()).unwrap();
        assert_eq!(t.bookmarks[0].note, "note");
        assert_eq!(t.settings.skip_back_s, 15);
        assert_eq!(smart_rewind_ms(400), 10_000);
    }
}
