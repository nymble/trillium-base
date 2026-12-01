// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Trillium Base music library.
//!
//! One index over many sources: folders, Librarian library roots (`library.yaml`),
//! read-only SMB mounts, and URL lists (M3U). Two collections that never mix by default:
//! `music` (published, read-only) and `recordings` (takes made on this unit). Files are
//! never modified; the index is rebuilt from the files. A library is identified by
//! `library.yaml` `id`, never by a host or mount path. Schema v2 adds holdings
//! availability, a local cache (LRU, pinned exempt) and an edits-back outbox.
//!
//! Playback is not here: tbased drives MPD as a separate process over its socket protocol.

pub mod art;
pub mod cache;
pub mod compare;
pub mod discover;
pub mod identity;
pub mod index;
pub mod librarian;
pub mod m3u;
pub mod outbox;
pub mod scan;
pub mod schema;
pub mod smb;
pub mod spoken;
pub mod sources;
pub mod tags;
pub mod title;

pub use art::ArtCache;
pub use index::Index;
pub use scan::{reindex, scan, ScanReport};
pub use sources::{SourceCfg, Sources};
pub use title::{fold_key, split_edition, title_key, years_compatible};

/// FNV-1a 64-bit, kept to 53 bits: stable ids for artists, releases and streams (exact as
/// JSON numbers in a browser), and keys for the art cache.
pub fn stable_id(parts: &[&str]) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            h ^= 0x1f;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        for &b in p.as_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    ((h ^ (h >> 53)) & ((1u64 << 53) - 1)) as i64
}

/// The one sort key for names and titles in Trillium Base (music and spoken): case-insensitive,
/// ignores a leading "The " (same rule as the ZPOD player), and folds accented Latin letters
/// with the same table the title matcher uses (`title::strip_diacritic`), so "Ånne" sorts with "A".
pub fn sort_key(s: &str) -> String {
    let l: String = s.trim().to_lowercase().chars().map(title::strip_diacritic).collect();
    l.strip_prefix("the ").map(str::to_string).unwrap_or(l)
}

/// Natural order for file and folder names: "2" before "10", case-insensitive.
pub fn natural_key(s: &str) -> Vec<(u64, String)> {
    spoken::scan::natural_key(s)
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Expand a leading `~/` against `$HOME`.
pub fn expand(p: &str) -> std::path::PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Ok(h) = std::env::var("HOME") {
            return std::path::PathBuf::from(h).join(rest);
        }
    }
    std::path::PathBuf::from(p)
}

#[cfg(test)]
mod tests;
