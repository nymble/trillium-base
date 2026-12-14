// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Hybrid logical clock for listening-state records.
//!
//! Text form `<wall_ms>:<counter>:<node>`, e.g. `1796177000000:0:zpod-3f2a` (the form the ZPOD
//! writes in `state.log.jsonl`). Order is wall time, then counter, then node id (compared as
//! text), so two writers never produce equal clocks and any two records order the same way on
//! every unit, even with unsynchronised wall clocks.
//!
//! A unit keeps one [`Hlc`] of its own: call [`Hlc::tick`] when it records a change, and
//! [`Hlc::observe`] with every remote clock it merges, so its next change sorts after anything
//! it has seen.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Hlc {
    /// Unix milliseconds, never decreasing on one node.
    pub wall_ms: u64,
    pub counter: u32,
    /// Writer id: `tbase-<xxxx>`, `zpod-<xxxx>`, `console`. May not be empty for a real writer.
    pub node: String,
}

impl Hlc {
    pub fn new(node: &str) -> Hlc {
        Hlc {
            wall_ms: 0,
            counter: 0,
            node: node.to_string(),
        }
    }

    /// Advance for a local event at `now_ms` and return the new clock.
    pub fn tick(&mut self, now_ms: u64) -> Hlc {
        if now_ms > self.wall_ms {
            self.wall_ms = now_ms;
            self.counter = 0;
        } else {
            self.counter = self.counter.saturating_add(1);
        }
        self.clone()
    }

    /// Advance past a clock received from another unit (and `now_ms`).
    pub fn observe(&mut self, remote: &Hlc, now_ms: u64) -> Hlc {
        let wall = self.wall_ms.max(remote.wall_ms).max(now_ms);
        let counter = if wall == self.wall_ms && wall == remote.wall_ms {
            self.counter.max(remote.counter).saturating_add(1)
        } else if wall == self.wall_ms {
            self.counter.saturating_add(1)
        } else if wall == remote.wall_ms {
            remote.counter.saturating_add(1)
        } else {
            0
        };
        self.wall_ms = wall;
        self.counter = counter;
        self.clone()
    }
}

impl Ord for Hlc {
    fn cmp(&self, o: &Hlc) -> Ordering {
        (self.wall_ms, self.counter, &self.node).cmp(&(o.wall_ms, o.counter, &o.node))
    }
}

impl PartialOrd for Hlc {
    fn partial_cmp(&self, o: &Hlc) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.wall_ms, self.counter, self.node)
    }
}

impl FromStr for Hlc {
    type Err = String;
    fn from_str(s: &str) -> Result<Hlc, String> {
        let mut p = s.splitn(3, ':');
        let (w, c, n) = match (p.next(), p.next(), p.next()) {
            (Some(w), Some(c), Some(n)) => (w, c, n),
            _ => return Err(format!("hlc `{s}`: want <wall_ms>:<counter>:<node>")),
        };
        Ok(Hlc {
            wall_ms: w.parse().map_err(|_| format!("hlc `{s}`: bad wall_ms"))?,
            counter: c.parse().map_err(|_| format!("hlc `{s}`: bad counter"))?,
            node: n.to_string(),
        })
    }
}

impl TryFrom<String> for Hlc {
    type Error = String;
    fn try_from(s: String) -> Result<Hlc, String> {
        s.parse()
    }
}

impl From<Hlc> for String {
    fn from(h: Hlc) -> String {
        h.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_form_round_trips_and_orders() {
        let h: Hlc = "1796177000000:0:zpod-3f2a".parse().unwrap();
        assert_eq!(
            (h.wall_ms, h.counter, h.node.as_str()),
            (1796177000000, 0, "zpod-3f2a")
        );
        assert_eq!(h.to_string(), "1796177000000:0:zpod-3f2a");
        let j = serde_json::to_string(&h).unwrap();
        assert_eq!(j, "\"1796177000000:0:zpod-3f2a\"");
        assert_eq!(serde_json::from_str::<Hlc>(&j).unwrap(), h);
        let a: Hlc = "5:9:a".parse().unwrap();
        let b: Hlc = "6:0:a".parse().unwrap();
        let c: Hlc = "6:0:b".parse().unwrap();
        assert!(a < b && b < c);
        // Counter compares as a number, not as text.
        assert!("6:10:a".parse::<Hlc>().unwrap() > "6:9:a".parse::<Hlc>().unwrap());
        assert!(
            "x".parse::<Hlc>().is_err()
                && "1:2".parse::<Hlc>().is_err()
                && "a:1:n".parse::<Hlc>().is_err()
        );
        // A node id may itself contain a colon.
        assert_eq!("1:2:a:b".parse::<Hlc>().unwrap().node, "a:b");
    }

    #[test]
    fn tick_and_observe_never_go_back() {
        let mut me = Hlc::new("tbase-1");
        let a = me.tick(1000);
        let b = me.tick(1000); // same millisecond
        let c = me.tick(900); // wall clock stepped back
        assert!(a < b && b < c);
        let remote: Hlc = "5000:3:zpod-1".parse().unwrap();
        let d = me.observe(&remote, 1100);
        assert!(d > remote && d > c);
        assert_eq!((d.wall_ms, d.counter), (5000, 4));
        let e = me.tick(1200);
        assert!(e > d);
    }
}
