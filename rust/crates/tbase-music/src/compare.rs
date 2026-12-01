// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Compare two library sources: only in A, only in B, in both, or the same
//! album identity with different file checksums. Identity is `album_id`, then
//! MusicBrainz release id, then the set of sha256 values — never a path or host.

use crate::index::Index;
use rusqlite::params;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct CompareItem {
    /// `a`, `b`, `both`, or `differ`.
    pub side: String,
    pub title: String,
    pub artist: String,
    pub album_id: String,
    pub mbid: String,
    pub tracks_a: i64,
    pub tracks_b: i64,
    pub sha_a: String,
    pub sha_b: String,
    pub release_a: i64,
    pub release_b: i64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct CompareReport {
    pub a: String,
    pub b: String,
    pub only_a: Vec<CompareItem>,
    pub only_b: Vec<CompareItem>,
    pub both: Vec<CompareItem>,
    pub differ: Vec<CompareItem>,
}

#[derive(Clone, Default)]
struct Side {
    title: String,
    artist: String,
    album_id: String,
    mbid: String,
    tracks: i64,
    shas: BTreeSet<String>,
    release_id: i64,
}

fn sha_sig(s: &BTreeSet<String>) -> String {
    s.iter().cloned().collect::<Vec<_>>().join(",")
}

/// Load albums for a source, keyed by catalog album_id, then MBID, then sha set, then title+artist.
fn load_side(ix: &Index, source_id: &str) -> Result<Vec<Side>, String> {
    let albums = ix.albums_for_source("title", Some(source_id))?;
    let mut out = vec![];
    for a in albums {
        let shas: BTreeSet<String> = {
            let mut st = ix
                .db
                .prepare(
                    "SELECT DISTINCT h.sha256 FROM holding h
                     JOIN track t ON t.id = h.id
                     WHERE t.release_id = ?1 AND h.sha256 IS NOT NULL AND h.sha256 != ''
                     UNION
                     SELECT DISTINCT h.sha256 FROM holding h
                     WHERE h.source_id = ?2 AND h.album_id != '' AND h.album_id = (SELECT album_id FROM release WHERE id = ?1)
                       AND h.sha256 IS NOT NULL AND h.sha256 != ''",
                )
                .map_err(|e| e.to_string())?;
            let shas = st
                .query_map(params![a.id, source_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();
            shas
        };
        let album_id: String = ix
            .db
            .query_row(
                "SELECT COALESCE(album_id,'') FROM release WHERE id = ?1",
                [a.id],
                |r| r.get(0),
            )
            .unwrap_or_default();
        out.push(Side {
            title: a.title,
            artist: a.artist,
            album_id,
            mbid: a.mbid,
            tracks: a.tracks,
            shas,
            release_id: a.id,
        });
    }
    Ok(out)
}

fn key_of(s: &Side) -> String {
    if !s.album_id.is_empty() {
        format!("id:{}", s.album_id)
    } else if !s.mbid.is_empty() {
        format!("mb:{}", s.mbid)
    } else if !s.shas.is_empty() {
        format!("sha:{}", sha_sig(&s.shas))
    } else {
        format!("t:{}|{}", s.title.to_lowercase(), s.artist.to_lowercase())
    }
}

pub fn compare(ix: &Index, a_id: &str, b_id: &str) -> Result<CompareReport, String> {
    if a_id == b_id {
        return Err("pick two different libraries to compare".into());
    }
    let a = load_side(ix, a_id)?;
    let b = load_side(ix, b_id)?;
    let mut am: BTreeMap<String, Side> = BTreeMap::new();
    for s in a {
        am.insert(key_of(&s), s);
    }
    let mut bm: BTreeMap<String, Side> = BTreeMap::new();
    for s in b {
        bm.insert(key_of(&s), s);
    }
    let mut rep = CompareReport {
        a: a_id.into(),
        b: b_id.into(),
        ..Default::default()
    };
    let mut keys: BTreeSet<String> = am.keys().cloned().collect();
    keys.extend(bm.keys().cloned());
    for k in keys {
        match (am.get(&k), bm.get(&k)) {
            (Some(x), None) => rep.only_a.push(item("a", x, None)),
            (None, Some(y)) => rep.only_b.push(item("b", y, None)),
            (Some(x), Some(y)) => {
                let same = !x.shas.is_empty() && x.shas == y.shas;
                // No checksums: treat as both if titles match (identity already matched).
                let both = same || (x.shas.is_empty() && y.shas.is_empty());
                if both {
                    rep.both.push(item("both", x, Some(y)));
                } else {
                    rep.differ.push(item("differ", x, Some(y)));
                }
            }
            _ => {}
        }
    }
    Ok(rep)
}

fn item(side: &str, a: &Side, b: Option<&Side>) -> CompareItem {
    let b = b.unwrap_or(a);
    CompareItem {
        side: side.into(),
        title: if a.title.is_empty() {
            b.title.clone()
        } else {
            a.title.clone()
        },
        artist: if a.artist.is_empty() {
            b.artist.clone()
        } else {
            a.artist.clone()
        },
        album_id: if a.album_id.is_empty() {
            b.album_id.clone()
        } else {
            a.album_id.clone()
        },
        mbid: if a.mbid.is_empty() {
            b.mbid.clone()
        } else {
            a.mbid.clone()
        },
        tracks_a: if side == "b" { 0 } else { a.tracks },
        tracks_b: if side == "a" { 0 } else { b.tracks },
        sha_a: if side == "b" {
            String::new()
        } else {
            sha_sig(&a.shas)
        },
        sha_b: if side == "a" {
            String::new()
        } else {
            sha_sig(&b.shas)
        },
        release_a: if side == "b" { 0 } else { a.release_id },
        release_b: if side == "a" { 0 } else { b.release_id },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Index;

    #[test]
    fn empty_sources_compare_cleanly() {
        let ix = Index::open_memory().unwrap();
        let r = compare(&ix, "a", "b").unwrap();
        assert!(
            r.only_a.is_empty() && r.only_b.is_empty() && r.both.is_empty() && r.differ.is_empty()
        );
        assert!(compare(&ix, "a", "a").is_err());
    }
}
