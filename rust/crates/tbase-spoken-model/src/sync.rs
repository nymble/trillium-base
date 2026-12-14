// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Listening-state records that travel between units, and their merge.
//!
//! One [`StateRecord`] says where one user is in one item (position, chapter, file, speed,
//! finished) and when, by [`Hlc`]. Units append records to a log (`state.log.jsonl`, one JSON
//! object per line; a torn last line is ignored) and exchange them at sync time. The merge is
//! **last-write-wins per (user, item_id)** by hlc: [`StateSet::apply`] keeps the record with the
//! greater hlc. The result does not depend on the order or the number of times records are
//! applied (commutative, associative, idempotent), so two units that have exchanged everything
//! hold the same state.
//!
//! Records with the same hlc (not possible between honest writers, since the node id is part of
//! it) are ordered by the remaining fields so the merge stays deterministic.
//!
//! Bookmarks, settings and removals are not here (bookmarks are an add-wins set, handled
//! separately); this is the resume point only.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::hlc::Hlc;
use crate::listen::ItemState;

/// `HubState.version` written by this crate.
pub const STATE_VERSION: u32 = 1;

/// Where `user` is in `item_id`, as of `hlc`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StateRecord {
    pub hlc: Hlc,
    /// Who wrote it (`tbase-<xxxx>`, `zpod-<xxxx>`); informational, the hlc node is the authority.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// Wall-clock text of the write (RFC 3339), informational.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub t: String,
    pub user: String,
    pub item_id: String,
    /// Position on the item timeline.
    #[serde(default)]
    pub pos_ms: u64,
    /// Chapter index and offset into it (the resume key, as in `ItemState`).
    #[serde(default)]
    pub chapter: u32,
    #[serde(default)]
    pub chapter_offset_ms: u64,
    /// sha256 of the audio file playing, and the offset into that file: the most exact resume
    /// point, since it survives re-chaptering and re-ordering. Restore order: file + offset,
    /// then `pos_ms`, then chapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_sha256: Option<String>,
    #[serde(default, alias = "offset", skip_serializing_if = "Option::is_none")]
    pub file_off_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(default)]
    pub finished: bool,
}

impl StateRecord {
    /// The key a record merges under.
    pub fn key(&self) -> (&str, &str) {
        (&self.user, &self.item_id)
    }

    /// A record from the Trillium Base's own `ItemState`.
    pub fn from_item_state(user: &str, item_id: &str, st: &ItemState, hlc: Hlc) -> StateRecord {
        StateRecord {
            device: hlc.node.clone(),
            hlc,
            t: String::new(),
            user: user.into(),
            item_id: item_id.into(),
            pos_ms: st.pos_ms,
            chapter: st.chapter,
            chapter_offset_ms: st.chapter_offset_ms,
            file_sha256: None,
            file_off_ms: None,
            speed: st.speed,
            finished: st.finished,
        }
    }

    /// Put this record's resume point into `st` (chapter, offset, position, speed, finished and
    /// the update time); the item's duration and chapter count stay as the unit knows them.
    pub fn apply_to(&self, st: &mut ItemState) {
        st.pos_ms = self.pos_ms;
        st.chapter = self.chapter;
        st.chapter_offset_ms = self.chapter_offset_ms;
        st.speed = self.speed;
        st.finished = self.finished;
        let secs = self.hlc.wall_ms / 1000;
        st.updated = secs;
        st.last_played = st.last_played.max(secs);
    }

    /// Total order used by the merge: hlc first, then the content so ties are deterministic.
    fn order(&self, o: &StateRecord) -> Ordering {
        self.hlc
            .cmp(&o.hlc)
            .then_with(|| self.device.cmp(&o.device))
            .then_with(|| self.pos_ms.cmp(&o.pos_ms))
            .then_with(|| self.finished.cmp(&o.finished))
            .then_with(|| self.chapter.cmp(&o.chapter))
            .then_with(|| self.chapter_offset_ms.cmp(&o.chapter_offset_ms))
            .then_with(|| self.file_sha256.cmp(&o.file_sha256))
            .then_with(|| self.file_off_ms.cmp(&o.file_off_ms))
            .then_with(|| self.speed.map(f64::to_bits).cmp(&o.speed.map(f64::to_bits)))
    }
}

/// The newest record per (user, item_id).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateSet {
    map: BTreeMap<(String, String), StateRecord>,
}

impl StateSet {
    pub fn new() -> StateSet {
        StateSet::default()
    }

    pub fn from_records<I: IntoIterator<Item = StateRecord>>(records: I) -> StateSet {
        let mut s = StateSet::new();
        for r in records {
            s.apply(r);
        }
        s
    }

    /// Take `r` if it is newer than what is held for its (user, item_id). True when the set changed.
    pub fn apply(&mut self, r: StateRecord) -> bool {
        let k = (r.user.clone(), r.item_id.clone());
        match self.map.get(&k) {
            Some(cur) if r.order(cur) != Ordering::Greater => false,
            _ => {
                self.map.insert(k, r);
                true
            }
        }
    }

    /// Merge `other` into this set; returns how many records changed here.
    pub fn merge(&mut self, other: &StateSet) -> usize {
        other
            .map
            .values()
            .filter(|r| self.apply((*r).clone()))
            .count()
    }

    pub fn get(&self, user: &str, item_id: &str) -> Option<&StateRecord> {
        self.map.get(&(user.to_string(), item_id.to_string()))
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Records ordered by (user, item_id).
    pub fn records(&self) -> Vec<StateRecord> {
        self.map.values().cloned().collect()
    }

    /// Records in this set that `remote` lacks or holds an older version of: what to send.
    pub fn newer_than(&self, remote: &StateSet) -> Vec<StateRecord> {
        self.map
            .iter()
            .filter(|(k, r)| {
                remote
                    .map
                    .get(*k)
                    .map(|c| r.order(c) == Ordering::Greater)
                    .unwrap_or(true)
            })
            .map(|(_, r)| r.clone())
            .collect()
    }
}

/// Last-write-wins merge of two record lists by (user, item_id) and hlc. Output is ordered by
/// (user, item_id).
pub fn merge_lww(a: &[StateRecord], b: &[StateRecord]) -> Vec<StateRecord> {
    let mut s = StateSet::from_records(a.iter().cloned());
    for r in b {
        s.apply(r.clone());
    }
    s.records()
}

/// A log read: the records, and how many lines could not be read.
#[derive(Debug, Default)]
pub struct LogRead {
    pub records: Vec<StateRecord>,
    pub skipped: usize,
}

/// Read a JSON Lines record log. Blank lines are ignored; a line that does not parse (a torn
/// last line after power loss, or a record from a newer writer) is skipped and counted.
pub fn parse_log(text: &str) -> LogRead {
    let mut out = LogRead::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<StateRecord>(line) {
            Ok(r) => out.records.push(r),
            Err(_) => out.skipped += 1,
        }
    }
    out
}

/// One record as a log line (no trailing newline).
pub fn log_line(r: &StateRecord) -> String {
    serde_json::to_string(r).unwrap_or_default()
}

/// A merged snapshot of the state, e.g. `/data/tbase/hub-state.json`: versioned, one record per
/// (user, item_id).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HubState {
    pub version: u32,
    #[serde(default)]
    pub records: Vec<StateRecord>,
}

impl HubState {
    pub fn from_set(s: &StateSet) -> HubState {
        HubState {
            version: STATE_VERSION,
            records: s.records(),
        }
    }

    pub fn to_set(&self) -> StateSet {
        StateSet::from_records(self.records.iter().cloned())
    }

    pub fn parse(bytes: &[u8]) -> Result<HubState, String> {
        let h: HubState = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if h.version > STATE_VERSION {
            return Err(format!(
                "state version {} is newer than {STATE_VERSION}",
                h.version
            ));
        }
        Ok(h)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(user: &str, item: &str, hlc: &str, pos: u64, finished: bool) -> StateRecord {
        StateRecord {
            hlc: hlc.parse().unwrap(),
            device: String::new(),
            t: String::new(),
            user: user.into(),
            item_id: item.into(),
            pos_ms: pos,
            chapter: 0,
            chapter_offset_ms: 0,
            file_sha256: None,
            file_off_ms: None,
            speed: None,
            finished,
        }
    }

    #[test]
    fn newest_hlc_wins_per_user_and_item() {
        let a = vec![
            rec("p", "i1", "100:0:tbase-1", 10, false),
            rec("p", "i2", "100:0:tbase-1", 5, false),
        ];
        let b = vec![
            rec("p", "i1", "200:0:zpod-1", 99, false),
            rec("q", "i1", "50:0:zpod-1", 7, false),
        ];
        let m = merge_lww(&a, &b);
        assert_eq!(m.len(), 3);
        let s = StateSet::from_records(m);
        assert_eq!(s.get("p", "i1").unwrap().pos_ms, 99);
        assert_eq!(s.get("p", "i2").unwrap().pos_ms, 5);
        assert_eq!(s.get("q", "i1").unwrap().pos_ms, 7);
        // Same wall time: counter decides; then node.
        let s = StateSet::from_records(vec![
            rec("p", "i", "9:1:a", 1, false),
            rec("p", "i", "9:2:a", 2, false),
            rec("p", "i", "9:2:b", 3, false),
        ]);
        assert_eq!(s.get("p", "i").unwrap().pos_ms, 3);
    }

    #[test]
    fn merge_is_commutative_associative_and_idempotent() {
        let x = StateSet::from_records(vec![
            rec("p", "i1", "1:0:a", 1, false),
            rec("p", "i2", "5:0:a", 2, true),
        ]);
        let y = StateSet::from_records(vec![
            rec("p", "i1", "2:0:b", 3, false),
            rec("p", "i2", "4:0:b", 4, false),
        ]);
        let z = StateSet::from_records(vec![
            rec("p", "i1", "2:0:b", 9, false),
            rec("p", "i3", "1:0:c", 5, false),
        ]);
        let mut xy = x.clone();
        xy.merge(&y);
        let mut yx = y.clone();
        yx.merge(&x);
        assert_eq!(xy, yx);
        let mut xy_z = xy.clone();
        xy_z.merge(&z);
        let mut yz = y.clone();
        yz.merge(&z);
        let mut x_yz = x.clone();
        x_yz.merge(&yz);
        assert_eq!(xy_z, x_yz);
        let mut again = xy_z.clone();
        assert_eq!(again.merge(&xy_z), 0);
        assert_eq!(again, xy_z);
        // The finished record on i2 is the newer one and stays.
        assert!(xy_z.get("p", "i2").unwrap().finished);
    }

    #[test]
    fn what_to_send() {
        let mine = StateSet::from_records(vec![
            rec("p", "i1", "5:0:a", 1, false),
            rec("p", "i2", "5:0:a", 1, false),
        ]);
        let theirs = StateSet::from_records(vec![
            rec("p", "i1", "9:0:b", 1, false),
            rec("p", "i2", "1:0:b", 1, false),
        ]);
        let send = mine.newer_than(&theirs);
        assert_eq!(send.len(), 1);
        assert_eq!(send[0].item_id, "i2");
    }

    #[test]
    fn log_reads_zpod_lines_and_skips_a_torn_one() {
        let text = "{\"t\":\"2026-12-01T18:00:00-08:00\",\"hlc\":\"1796177000000:0:zpod-3f2a\",\"device\":\"zpod-3f2a\",\"user\":\"user-a\",\n\
\"item_id\":\"77f5c234-7a62-5e6b-80ef-24c916324b93\",\"pos_ms\":7381000,\"chapter\":3,\"chapter_offset_ms\":181000,\"file_sha256\":\"52ca\",\"file_off_ms\":181000,\"speed\":1.6,\"finished\":false}\n";
        // The ZPOD writes one object per line: join the wrapped example above.
        let one = text.replace(",\n\"item_id\"", ",\"item_id\"");
        let log = format!("{one}\n{{\"hlc\":\"1:0:x\",\"user\":\"user-a\",\"item_id\":\"a\",\"pos");
        let r = parse_log(&log);
        assert_eq!((r.records.len(), r.skipped), (1, 1));
        let rr = &r.records[0];
        assert_eq!(
            (rr.pos_ms, rr.chapter, rr.file_off_ms, rr.speed),
            (7381000, 3, Some(181000), Some(1.6))
        );
        assert_eq!(rr.hlc.node, "zpod-3f2a");
        // Round trip through a log line, and the `offset` spelling reads too.
        assert_eq!(parse_log(&log_line(rr)).records[0], *rr);
        let o = parse_log("{\"hlc\":\"1:0:x\",\"user\":\"u\",\"item_id\":\"i\",\"offset\":5}");
        assert_eq!(o.records[0].file_off_ms, Some(5));
    }

    #[test]
    fn item_state_conversion_and_hub_snapshot() {
        let mut st = ItemState {
            chapter: 2,
            chapter_offset_ms: 500,
            pos_ms: 9_500,
            speed: Some(1.25),
            finished: false,
            ..Default::default()
        };
        let r = StateRecord::from_item_state(
            "user-a",
            "i1",
            &st,
            "2000000:0:tbase-ab12".parse().unwrap(),
        );
        assert_eq!(r.device, "tbase-ab12");
        let mut other = ItemState::default();
        r.apply_to(&mut other);
        assert_eq!(
            (
                other.chapter,
                other.chapter_offset_ms,
                other.pos_ms,
                other.speed,
                other.updated
            ),
            (2, 500, 9_500, Some(1.25), 2000)
        );
        st.finished = true;
        let r2 = StateRecord::from_item_state(
            "user-a",
            "i1",
            &st,
            "2000001:0:tbase-ab12".parse().unwrap(),
        );
        let set = StateSet::from_records(vec![r, r2]);
        let hub = HubState::from_set(&set);
        let back = HubState::parse(&hub.to_json()).unwrap();
        assert_eq!(back.version, STATE_VERSION);
        assert_eq!(back.to_set(), set);
        assert!(HubState::parse(b"{\"version\":2,\"records\":[]}").is_err());
    }
}
