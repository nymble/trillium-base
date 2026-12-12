// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! First start: a new unit asks before it uses the internet, one network feature at a time:
//! radio cover art, online artwork lookup, the radio station directory, the update checks
//! (firmware release and software) and links to websites (docs/first-run.md).
//!
//! Until all five questions are answered the unit uses none of them: `Settings::net_allows`
//! refuses `RadioArt`, `ArtworkLookup`, `RadioDirectory`, `FirmwareRelease` and `Updates` while
//! `firstrun.done` is false, and a brand-new `settings.toml` starts with all five switches off
//! and `updates.mode = off`. The welcome card pre-checks each answer with today's default
//! (`Network::default()`), so the owner can accept them as they are or change any of them.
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
        FirstRun {
            done: true,
            how: "migrated".into(),
            at: String::new(),
        }
    }
}

impl FirstRun {
    /// A brand-new unit that has not been asked yet.
    pub fn fresh() -> Self {
        FirstRun {
            done: false,
            how: String::new(),
            at: String::new(),
        }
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
    /// five first-start questions until they are answered.
    pub fn fresh() -> Settings {
        let mut s = Settings {
            firstrun: FirstRun::fresh(),
            ..Default::default()
        };
        s.network.radio_art = false;
        s.network.artwork_lookup = false;
        s.network.radio_directory = false;
        s.network.firmware_release = false;
        s.network.web_links = false;
        s.updates.mode = "off".into();
        s
    }
}

/// One first-start question: a network feature the owner approves or declines.
#[derive(Clone, Copy, Debug)]
pub struct Question {
    /// The field name in `[network]` and in the API (`radio_art` ... `web_links`).
    pub id: &'static str,
    pub text: &'static str,
    /// What turning it on does, in plain words.
    pub why: &'static str,
}

/// The questions, in the order they are asked.
pub const QUESTIONS: [Question; 5] = [
    Question {
        id: "radio_art",
        text: "Fetch radio cover art from the internet?",
        why: "Shows station logos and the cover a stream announces for what is playing. Each picture is fetched once and kept on this unit. Off: stations show a placeholder.",
    },
    Question {
        id: "artwork_lookup",
        text: "Look up album art and track details online?",
        why: "Fills in missing album covers and details for your own music from online databases. Off: covers come only from your files and folders.",
    },
    Question {
        id: "radio_directory",
        text: "Search the public radio station directory?",
        why: "Lets Radio search radio-browser.info so you can find and add stations. Nothing is sent until you press Search.",
    },
    Question {
        id: "firmware_release",
        text: "Check for Trillium Base software and firmware updates?",
        why: "Looks on GitHub for new software and firmware releases and shows them in Settings. It only looks: nothing is installed without your say-so.",
    },
    Question {
        id: "web_links",
        text: "Show links to websites?",
        why: "Shows optional links (MusicBrainz, station sites, project pages). A link loads nothing until you click it. Off: the links are hidden.",
    },
];

/// The ids, in order.
pub fn question_ids() -> [&'static str; 5] {
    [
        QUESTIONS[0].id,
        QUESTIONS[1].id,
        QUESTIONS[2].id,
        QUESTIONS[3].id,
        QUESTIONS[4].id,
    ]
}

/// An answer to every question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answers {
    pub radio_art: Answer,
    pub artwork_lookup: Answer,
    pub radio_directory: Answer,
    pub firmware_release: Answer,
    pub web_links: Answer,
}

impl Answers {
    /// Today's defaults (`Network::default()`): the answers the welcome card starts with.
    pub fn defaults() -> Answers {
        let n = crate::netpolicy::Network::default();
        let a = |on: bool| if on { Answer::Allow } else { Answer::NotNow };
        Answers {
            radio_art: a(n.radio_art),
            artwork_lookup: a(n.artwork_lookup),
            radio_directory: a(n.radio_directory),
            firmware_release: a(n.firmware_release),
            web_links: a(n.web_links),
        }
    }
    /// The answer for a question id.
    pub fn get(&self, id: &str) -> Option<Answer> {
        Some(match id {
            "radio_art" => self.radio_art,
            "artwork_lookup" => self.artwork_lookup,
            "radio_directory" => self.radio_directory,
            "firmware_release" => self.firmware_release,
            "web_links" => self.web_links,
            _ => return None,
        })
    }
    pub fn set(&mut self, id: &str, a: Answer) -> bool {
        match id {
            "radio_art" => self.radio_art = a,
            "artwork_lookup" => self.artwork_lookup = a,
            "radio_directory" => self.radio_directory = a,
            "firmware_release" => self.firmware_release = a,
            "web_links" => self.web_links = a,
            _ => return false,
        }
        true
    }
}

/// Record the answers in `s`. Allow turns the feature on; Not now leaves it off.
/// The update question covers both the firmware release check (`network.firmware_release`)
/// and the Trillium Base update check (`updates.mode`: notify, which looks and shows but
/// installs nothing). Fails when the questions were already answered (change the switches in
/// Settings).
pub fn apply(s: &mut Settings, a: &Answers, now: &str) -> Result<(), String> {
    if s.firstrun.done {
        return Err(
            "The first-start questions are already answered. Change them in Settings.".into(),
        );
    }
    let on = |x: Answer| x == Answer::Allow;
    s.network.radio_art = on(a.radio_art);
    s.network.artwork_lookup = on(a.artwork_lookup);
    s.network.radio_directory = on(a.radio_directory);
    s.network.firmware_release = on(a.firmware_release);
    s.network.web_links = on(a.web_links);
    s.updates.mode = if on(a.firmware_release) {
        "notify".into()
    } else {
        "off".into()
    };
    s.firstrun = FirstRun {
        done: true,
        how: "answered".into(),
        at: now.into(),
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netpolicy::Feature;

    const GATED: [Feature; 5] = [
        Feature::RadioArt,
        Feature::ArtworkLookup,
        Feature::RadioDirectory,
        Feature::FirmwareRelease,
        Feature::Updates,
    ];

    fn all(a: Answer) -> Answers {
        Answers {
            radio_art: a,
            artwork_lookup: a,
            radio_directory: a,
            firmware_release: a,
            web_links: a,
        }
    }

    #[test]
    fn five_questions_in_order_with_unique_ids() {
        assert_eq!(
            question_ids(),
            [
                "radio_art",
                "artwork_lookup",
                "radio_directory",
                "firmware_release",
                "web_links"
            ]
        );
        for q in QUESTIONS {
            assert!(q.text.ends_with('?') && q.why.len() > 40, "{}", q.id);
            assert!(Answers::defaults().get(q.id).is_some());
        }
        assert!(Answers::defaults().get("updates").is_none());
    }

    #[test]
    fn defaults_are_todays_network_defaults() {
        let d = Answers::defaults();
        assert_eq!(
            d,
            Answers {
                radio_art: Answer::Allow,
                artwork_lookup: Answer::NotNow,
                radio_directory: Answer::Allow,
                firmware_release: Answer::Allow,
                web_links: Answer::Allow
            }
        );
        let n = crate::netpolicy::Network::default();
        assert!(
            n.radio_art
                && !n.artwork_lookup
                && n.radio_directory
                && n.firmware_release
                && n.web_links
        );
    }

    #[test]
    fn fresh_unit_is_off_and_gated_until_answered() {
        let s = Settings::fresh();
        assert!(!s.firstrun.done);
        let n = &s.network;
        assert!(
            !n.radio_art
                && !n.artwork_lookup
                && !n.radio_directory
                && !n.firmware_release
                && !n.web_links
        );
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
        s.network.radio_art = true;
        s.network.artwork_lookup = true;
        s.network.radio_directory = true;
        s.network.firmware_release = true;
        for f in GATED {
            assert!(s.net_allows(f).is_err(), "{f:?}");
        }
    }

    #[test]
    fn accepting_the_defaults_turns_on_what_is_on_today() {
        let mut s = Settings::fresh();
        apply(&mut s, &Answers::defaults(), "2026-12-08T22:00:00Z").unwrap();
        assert!(
            s.firstrun.done && s.firstrun.how == "answered" && s.firstrun.at.starts_with("2026")
        );
        assert_eq!(s.network, crate::netpolicy::Network::default());
        assert!(
            s.network.radio_directory && s.network.firmware_release,
            "pre-checked on"
        );
        assert_eq!(s.updates.mode, "notify");
        for f in [
            Feature::RadioArt,
            Feature::RadioDirectory,
            Feature::FirmwareRelease,
            Feature::Updates,
        ] {
            assert!(s.net_allows(f).is_ok(), "{f:?}");
        }
        assert!(
            s.net_allows(Feature::ArtworkLookup).is_err(),
            "artwork lookup stays off"
        );
    }

    #[test]
    fn allow_all() {
        let mut s = Settings::fresh();
        apply(&mut s, &all(Answer::Allow), "t").unwrap();
        for f in GATED {
            assert!(s.net_allows(f).is_ok(), "{f:?}");
        }
        assert!(s.network.web_links);
    }

    #[test]
    fn not_now_keeps_things_off_but_is_an_answer() {
        let mut s = Settings::fresh();
        apply(&mut s, &all(Answer::NotNow), "t").unwrap();
        assert!(s.firstrun.done);
        for f in [
            Feature::RadioArt,
            Feature::ArtworkLookup,
            Feature::RadioDirectory,
            Feature::FirmwareRelease,
        ] {
            assert!(s.net_allows(f).is_err(), "{f:?}: switch is off");
        }
        assert!(!s.network.web_links);
        assert_eq!(s.updates.mode, "off");
        assert!(
            s.net_allows(Feature::Updates).is_ok(),
            "an update check the owner starts by hand is not blocked"
        );
    }

    #[test]
    fn each_answer_is_independent() {
        for id in question_ids() {
            let mut a = all(Answer::NotNow);
            assert!(a.set(id, Answer::Allow));
            let mut s = Settings::fresh();
            apply(&mut s, &a, "t").unwrap();
            let n = &s.network;
            let on: Vec<&str> = [
                ("radio_art", n.radio_art),
                ("artwork_lookup", n.artwork_lookup),
                ("radio_directory", n.radio_directory),
                ("firmware_release", n.firmware_release),
                ("web_links", n.web_links),
            ]
            .into_iter()
            .filter(|(_, v)| *v)
            .map(|(k, _)| k)
            .collect();
            assert_eq!(on, vec![id], "only {id} was allowed");
            assert_eq!(
                s.updates.mode,
                if id == "firmware_release" {
                    "notify"
                } else {
                    "off"
                }
            );
        }
        assert!(!all(Answer::Allow).clone().set("updates", Answer::NotNow));
    }

    #[test]
    fn answering_twice_is_refused() {
        let mut s = Settings::fresh();
        apply(&mut s, &all(Answer::Allow), "t").unwrap();
        assert!(apply(&mut s, &all(Answer::NotNow), "t")
            .unwrap_err()
            .contains("already answered"));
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
    fn existing_settings_file_is_migrated_with_its_values_and_never_asked() {
        // a settings.toml written by 0.4.0-beta.3: no [firstrun] table
        let old = "[network]\nradio_directory = false\nfirmware_release = true\nradio_art = false\n\n[updates]\nmode = \"notify\"\n";
        let s = Settings::from_toml(old).unwrap();
        assert!(s.firstrun.done && s.firstrun.how == "migrated");
        assert!(!s.network.radio_directory && s.network.firmware_release && !s.network.radio_art);
        assert_eq!(s.updates.mode, "notify");
        for f in [Feature::FirmwareRelease, Feature::Updates] {
            assert!(s.net_allows(f).is_ok(), "{f:?}");
        }
        assert!(
            s.net_allows(Feature::RadioDirectory).is_err(),
            "its own switch stays off"
        );
        assert!(
            s.net_allows(Feature::RadioArt).is_err(),
            "its own switch stays off"
        );
    }

    #[test]
    fn a_unit_that_answered_the_two_beta4_questions_is_not_asked_again() {
        let t = "[firstrun]\ndone = true\nhow = \"answered\"\nat = \"2026-12-08T22:00:00Z\"\n\n[network]\nradio_directory = true\nfirmware_release = false\n";
        let s = Settings::from_toml(t).unwrap();
        assert!(s.firstrun.done && s.firstrun.how == "answered");
        assert!(
            s.net_allows(Feature::RadioArt).is_ok(),
            "radio art keeps today's default for a unit that already answered"
        );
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
        assert!(
            !s.firstrun.done,
            "a file that has a [firstrun] table is not migrated"
        );
        let mut a = s.clone();
        let mut ans = Answers::defaults();
        ans.set("firmware_release", Answer::NotNow);
        apply(&mut a, &ans, "t").unwrap();
        let b = Settings::from_toml(&a.to_toml().unwrap()).unwrap();
        assert!(b.firstrun.done && b.firstrun.how == "answered");
        assert!(
            b.network.radio_directory
                && !b.network.firmware_release
                && b.network.radio_art
                && !b.network.artwork_lookup
        );
    }
}
