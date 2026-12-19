// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Record readiness: which armed input stems are attached to this unit right now, the
//! pre-record meter lease (armed inputs stay linked into the metering slots while someone
//! looks at Record, never into the DAC unless Monitor is on), and the clip hold.

use std::time::{Duration, Instant};

use serde::Serialize;
use tbase_core::input::{slot_map, source_matches, InputSource, INPUT_SLOTS};

use crate::input_graph::LiveSource;

/// How long one Record-page keepalive keeps the armed inputs linked for metering.
pub const PREVIEW_LEASE: Duration = Duration::from_secs(15);
/// A peak (after gain) at or above -0.1 dBFS counts as a clip: the stem is clamped there.
pub const CLIP_LIN: f32 = 0.988_553;
/// How long a clip stays lit.
pub const CLIP_HOLD: Duration = Duration::from_secs(2);
/// Input gain bounds (the same as POST /input/sources/{id}).
pub const GAIN_MIN_DB: f32 = -60.0;
pub const GAIN_MAX_DB: f32 = 24.0;

/// Is an input linked into its slot: monitored, or armed while a take records, is about to
/// start, or the Record page shows its meter. Linking for the meter never reaches the DAC:
/// the slot is mixed into the output only when its monitor flag is on.
pub fn input_in_use(monitor: bool, record: bool, taking: bool, previewing: bool) -> bool {
    monitor || (record && (taking || previewing))
}

/// One armed input and whether it is attached now.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ArmedStem {
    pub id: String,
    pub slot: usize,
    /// A capture node for it exists in the graph (the hardware is attached and set up).
    pub present: bool,
    pub label: String,
    pub kind: String,
    pub client: String,
    pub gain_db: f32,
}

/// Armed (enabled, record) inputs with a slot, cross-referenced against the live sources.
pub fn armed_stems(sources: &[InputSource], live: &[LiveSource]) -> Vec<ArmedStem> {
    slot_map(sources)
        .into_iter()
        .filter(|(_, s)| s.record)
        .map(|(slot, s)| {
            let hit = live
                .iter()
                .find(|l| source_matches(s, &l.info.id, &l.info.match_glob, &l.ports));
            ArmedStem {
                id: s.id.clone(),
                slot,
                present: hit.is_some(),
                label: hit
                    .map(|l| l.info.label.clone())
                    .unwrap_or_else(|| s.id.clone()),
                kind: hit
                    .map(|l| l.info.kind.as_str().to_string())
                    .unwrap_or_default(),
                client: hit.map(|l| l.client.clone()).unwrap_or_default(),
                gain_db: s.gain_db,
            }
        })
        .collect()
}

/// Labels of armed inputs that are not attached.
pub fn missing(stems: &[ArmedStem]) -> Vec<String> {
    stems
        .iter()
        .filter(|s| !s.present)
        .map(|s| s.label.clone())
        .collect()
}

/// Why a synth take with missing armed inputs is refused unless the caller overrides.
/// Refusal when a take would only hold the idle synth: the player is stopped and no input is
/// armed. A take started that way on the first hardware run recorded silence until stopped.
pub const NOTHING_TO_RECORD: &str = "nothing to record: the player is stopped and no input is armed for recording. Start playback, arm an input on Signals, or record the synth anyway (allow_missing)";

/// True when an automatic take would record only the synth with nothing chosen to record.
/// An explicit `from = "synth"` is the owner's choice and always allowed.
pub fn nothing_to_record(from: &str, player_now: bool, armed_stems: usize) -> bool {
    from == "auto" && !player_now && armed_stems == 0
}

pub fn missing_message(missing: &[String], host: &str) -> String {
    format!(
        "armed input{} not attached to {host}: {}. Its stem would be silent. Plug it into {host} (or restart audio devices in Settings), disarm it, or start anyway (allow_missing)",
        if missing.len() == 1 { "" } else { "s" },
        missing.join(", ")
    )
}

/// The pre-record meter lease.
#[derive(Clone, Debug, Default)]
pub struct PreviewLease {
    until: Option<Instant>,
}

impl PreviewLease {
    /// Extends the lease; true when it was not active before (links need to be made).
    pub fn touch(&mut self, now: Instant) -> bool {
        let was = self.active(now);
        self.until = Some(now + PREVIEW_LEASE);
        !was
    }
    pub fn active(&self, now: Instant) -> bool {
        self.until.is_some_and(|t| now < t)
    }
}

/// Clip hold per input slot.
#[derive(Clone, Debug, Default)]
pub struct ClipHold {
    at: [Option<Instant>; INPUT_SLOTS],
}

impl ClipHold {
    /// Feeds a slot's peak (linear, after gain); true while a clip is held.
    pub fn update(&mut self, slot: usize, peak: f32, now: Instant) -> bool {
        if slot >= INPUT_SLOTS {
            return false;
        }
        if peak.is_finite() && peak >= CLIP_LIN {
            self.at[slot] = Some(now);
        }
        self.at[slot].is_some_and(|t| now.duration_since(t) < CLIP_HOLD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::GraphPort;

    fn src(id: &str, glob: &str, record: bool) -> InputSource {
        InputSource {
            id: id.into(),
            match_glob: glob.into(),
            record,
            gain_db: 6.0,
            ..Default::default()
        }
    }

    fn port(name: &str) -> GraphPort {
        let (client, short) = name.split_once(':').unwrap();
        GraphPort {
            name: name.into(),
            client: client.into(),
            short: short.into(),
            kind: "audio".into(),
            dir: "out",
            physical: true,
            connections: vec![],
        }
    }

    #[test]
    fn armed_inputs_are_linked_for_the_meter_only_while_needed() {
        assert!(!input_in_use(false, true, false, false));
        assert!(input_in_use(false, true, false, true));
        assert!(input_in_use(false, true, true, false));
        assert!(!input_in_use(false, false, true, true));
        assert!(input_in_use(true, false, false, false));
    }

    #[test]
    fn armed_stems_report_present_and_missing() {
        let live = crate::input_graph::group_sources(&[
            port("Yeti Nano Analog Stereo:capture_FL"),
            port("Yeti Nano Analog Stereo:capture_FR"),
        ]);
        let sources = vec![
            src("yeti-nano", "Yeti Nano*", true),
            src("umik-1", "*UMIK*", true),
            src("not-armed", "*Other*", false),
        ];
        let s = armed_stems(&sources, &live);
        assert_eq!(s.len(), 2);
        assert!(s[0].present && s[0].label == "Yeti Nano" && s[0].slot == 0);
        assert!(!s[1].present && s[1].label == "umik-1" && s[1].slot == 1);
        assert_eq!(missing(&s), vec!["umik-1".to_string()]);
        let m = missing_message(&missing(&s), "pilab");
        assert!(m.contains("not attached to pilab: umik-1") && m.contains("allow_missing"));
    }

    #[test]
    fn an_automatic_take_with_nothing_chosen_is_refused() {
        assert!(nothing_to_record("auto", false, 0));
        assert!(!nothing_to_record("auto", true, 0));
        assert!(!nothing_to_record("auto", false, 1));
        assert!(!nothing_to_record("synth", false, 0));
    }

    #[test]
    fn preview_lease_expires() {
        let t = Instant::now();
        let mut l = PreviewLease::default();
        assert!(!l.active(t));
        assert!(l.touch(t));
        assert!(!l.touch(t + Duration::from_secs(5)));
        assert!(l.active(t + Duration::from_secs(19)));
        assert!(!l.active(t + Duration::from_secs(21)));
    }

    #[test]
    fn clip_is_held_briefly() {
        let t = Instant::now();
        let mut c = ClipHold::default();
        assert!(!c.update(0, 0.5, t));
        assert!(c.update(0, 1.2, t));
        assert!(c.update(0, 0.1, t + Duration::from_millis(1500)));
        assert!(!c.update(0, 0.1, t + Duration::from_millis(2500)));
        assert!(!c.update(1, 0.98, t));
        assert!(!c.update(99, 2.0, t));
    }
}
