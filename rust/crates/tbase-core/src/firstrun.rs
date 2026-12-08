// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! First start: a new unit asks before it uses the internet for the station directory and
//! for software and firmware update checks (docs/first-run.md).
//!
//! Until the two questions are answered the unit does neither: `Settings::net_allows` refuses
//! `RadioDirectory`, `FirmwareRelease` and `Updates` while `firstrun.done` is false, and a
//! brand-new `settings.toml` starts with both network switches off and `updates.mode = off`.
//! A unit that already has a `settings.toml` without a `[firstrun]` table (set up by an earlier
//! build) is *migrated*: it counts as answered, keeps every value it has, and is never asked.

use serde::{Deserialize, Serialize};

use crate::settings::Settings;

/// Stored under `[firstrun]` in `settings.toml`. Changed only through the first-start
/// answer (`POST /api/v1/firstrun`); an ordinary settings save cannot touch it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FirstRun {
    /// The questions have been answered (or the unit was already set up).
    pub done: bool,
    /// "" (not yet), "answered" or "migrated".
    pub how: String,
    /// When they were answered, UTC RFC 3339; empty for a migrated unit.
    pub at: String,
}

impl Default for FirstRun {
    /// "Already set up": what code that builds `Settings::default()` (tests, tools) expects.
    fn default() -> Self {
        FirstRun { done: true, how: "migrated".into(), at: String::new() }
    }
}

impl FirstRun {
    /// A brand-new unit that has not been asked yet.
    pub fn fresh() -> Self {
        FirstRun { done: false, how: String::new(), at: String::new() }
    }
    pub fn migrated() -> Self {
        FirstRun::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allow,
    NotNow,
}

impl Answer {
    /// "allow" or "not_now" (also "not-now" and "notnow"); anything else is an error.
    pub fn parse(field: &str, v: &str) -> Result<Answer, String> {
        match v.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "allow" => Ok(Answer::Allow),
            "not_now" | "notnow" => Ok(Answer::NotNow),
            _ => Err(format!("{field} must be \"allow\" or \"not_now\"")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Answer::Allow => "allow",
            Answer::NotNow => "not_now",
        }
    }
}

impl Settings {
    /// Settings for a unit with no `settings.toml` yet: nothing reaches the internet for the
    /// two first-start questions until they are answered.
    pub fn fresh() -> Settings {
        let mut s = Settings::default();
        s.firstrun = FirstRun::fresh();
        s.network.radio_directory = false;
        s.network.firmware_release = false;
        s.updates.mode = "off".into();
        s
    }
}

/// Record the two answers in `s`. Allow turns the feature on; Not now leaves it off.
/// "Updates" covers the firmware release check (`network.firmware_release`) and the Trillium
/// Base update check (`updates.mode`: notify, which looks and shows but installs nothing).
/// Fails when the questions were already answered (change the switches in Settings).
pub fn apply(s: &mut Settings, directory: Answer, updates: Answer, now: &str) -> Result<(), String> {
    if s.firstrun.done {
        return Err("The first-start questions are already answered. Change them in Settings.".into());
    }
    s.network.radio_directory = directory == Answer::Allow;
    s.network.firmware_release = updates == Answer::Allow;
    s.updates.mode = if updates == Answer::Allow { "notify".into() } else { "off".into() };
    s.firstrun = FirstRun { done: true, how: "answered".into(), at: now.into() };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netpolicy::Feature;

    const GATED: [Feature; 3] = [Feature::RadioDirectory, Feature::FirmwareRelease, Feature::Updates];

    #[test]
    fn fresh_unit_is_off_and_gated_until_answered() {
        let s = Settings::fresh();
        assert!(!s.firstrun.done);
        assert!(!s.network.radio_directory && !s.network.firmware_release);
        assert_eq!(s.updates.mode, "off");
        for f in GATED {
            let e = s.net_allows(f).unwrap_err();
            assert!(e.contains("welcome"), "{f:?}: {e}");
        }
        // what the owner presses Play on, and local features, are not part of the questions
        assert!(s.net_allows(Feature::RadioPlay).is_ok());
    }

    #[test]
    fn gate_holds_even_if_the_switches_say_on() {
        let mut s = Settings::fresh();
        s.network.radio_directory = true;
        s.network.firmware_release = true;
        for f in GATED {
            assert!(s.net_allows(f).is_err(), "{f:?}");
        }
    }

    #[test]
    fn allow_both() {
        let mut s = Settings::fresh();
        apply(&mut s, Answer::Allow, Answer::Allow, "2026-12-08T22:00:00Z").unwrap();
        assert!(s.firstrun.done && s.firstrun.how == "answered" && s.firstrun.at.starts_with("2026"));
        assert!(s.network.radio_directory && s.network.firmware_release);
        assert_eq!(s.updates.mode, "notify");
        for f in GATED {
            assert!(s.net_allows(f).is_ok(), "{f:?}");
        }
    }

    #[test]
    fn not_now_keeps_things_off_but_is_an_answer() {
        let mut s = Settings::fresh();
        apply(&mut s, Answer::NotNow, Answer::NotNow, "t").unwrap();
        assert!(s.firstrun.done);
        assert!(s.net_allows(Feature::RadioDirectory).is_err(), "switch is off");
        assert!(s.net_allows(Feature::FirmwareRelease).is_err(), "switch is off");
        assert_eq!(s.updates.mode, "off");
        assert!(s.net_allows(Feature::Updates).is_ok(), "an update check the owner starts by hand is not blocked");
    }

    #[test]
    fn answers_are_independent() {
        let mut s = Settings::fresh();
        apply(&mut s, Answer::Allow, Answer::NotNow, "t").unwrap();
        assert!(s.network.radio_directory && !s.network.firmware_release);
        let mut s = Settings::fresh();
        apply(&mut s, Answer::NotNow, Answer::Allow, "t").unwrap();
        assert!(!s.network.radio_directory && s.network.firmware_release);
        assert_eq!(s.updates.mode, "notify");
    }

    #[test]
    fn answering_twice_is_refused() {
        let mut s = Settings::fresh();
        apply(&mut s, Answer::Allow, Answer::Allow, "t").unwrap();
        assert!(apply(&mut s, Answer::NotNow, Answer::NotNow, "t").unwrap_err().contains("already answered"));
        assert!(s.network.radio_directory, "unchanged");
    }

    #[test]
    fn parse_rejects_bad_input() {
        assert_eq!(Answer::parse("x", "Allow").unwrap(), Answer::Allow);
        assert_eq!(Answer::parse("x", "not-now").unwrap(), Answer::NotNow);
        assert_eq!(Answer::parse("x", " NOT_NOW ").unwrap(), Answer::NotNow);
        for bad in ["", "yes", "true", "maybe", "allow all"] {
            let e = Answer::parse("radio_directory", bad).unwrap_err();
            assert!(e.contains("radio_directory"), "{e}");
        }
    }

    #[test]
    fn existing_settings_file_is_migrated_with_its_values() {
        // a settings.toml written by 0.4.0-beta.3: no [firstrun] table
        let old = "[network]\nradio_directory = false\nfirmware_release = true\n\n[updates]\nmode = \"notify\"\n";
        let s = Settings::from_toml(old).unwrap();
        assert!(s.firstrun.done && s.firstrun.how == "migrated");
        assert!(!s.network.radio_directory && s.network.firmware_release);
        assert_eq!(s.updates.mode, "notify");
        for f in [Feature::FirmwareRelease, Feature::Updates] {
            assert!(s.net_allows(f).is_ok(), "{f:?}");
        }
        assert!(s.net_allows(Feature::RadioDirectory).is_err(), "its own switch stays off");
    }

    #[test]
    fn an_empty_old_file_keeps_the_old_defaults() {
        let s = Settings::from_toml("").unwrap();
        assert!(s.firstrun.done);
        assert!(s.net_allows(Feature::RadioDirectory).is_ok());
    }

    #[test]
    fn fresh_file_round_trips_unanswered() {
        let t = Settings::fresh().to_toml().unwrap();
        let s = Settings::from_toml(&t).unwrap();
        assert!(!s.firstrun.done, "a file that has a [firstrun] table is not migrated");
        let mut a = s.clone();
        apply(&mut a, Answer::Allow, Answer::NotNow, "t").unwrap();
        let b = Settings::from_toml(&a.to_toml().unwrap()).unwrap();
        assert!(b.firstrun.done && b.firstrun.how == "answered");
        assert!(b.network.radio_directory && !b.network.firmware_release);
    }
}
