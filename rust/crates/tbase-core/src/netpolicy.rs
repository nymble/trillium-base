// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Offline-first network policy (docs/ARCHITECTURE.md, "Offline-first and network policy";
//! the list of every outbound call is in docs/NETWORK.md).
//!
//! Trillium Base works with no internet. Local libraries (folders, USB drives, NAS and SMB
//! shares, other units on the LAN) are never gated here. Everything that reaches the
//! internet goes through [`Network::allows`]: one master switch (`offline`) and one switch
//! per feature. A feature that fetches on its own (logos, artwork, background checks) is
//! off until the owner turns it on; a feature the owner starts by pressing a button
//! (Play on a station, Search directory, Check for firmware) is on, and `offline` stops
//! all of them except Play.

use serde::{Deserialize, Serialize};

/// Everything on this unit that may reach the internet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// Playing a station the owner pressed Play on (and the check just before it).
    RadioPlay,
    /// The one check of a station the owner just added. Stopped by offline mode.
    StationAdded,
    /// Background re-check of stations on a schedule: `radio.background_check` (off, daily,
    /// weekly; off by default).
    RadioCheck,
    /// Radio cover art: a station's logo and the cover a stream announces for what is playing,
    /// fetched once and kept on the unit. Approved by the owner (2026-12-07); on by default.
    RadioArt,
    /// Look up album art or metadata on the internet. Nothing uses this yet; reserved so
    /// a future lookup is off unless the owner turns it on.
    ArtworkLookup,
    /// Search the public radio-browser.info directory from the Radio page.
    RadioDirectory,
    /// Read the latest Trillium firmware release from GitHub (Check for firmware).
    FirmwareRelease,
    /// Application updates. `updates.mode` (off by default) decides whether the unit checks
    /// on a timer; Check now in Settings is the owner's own request.
    Updates,
    /// Download a measurement microphone's calibration file from its maker (miniDSP, by the
    /// serial number the owner types) when the owner presses Fetch. Stopped by offline mode;
    /// importing the file by hand always works.
    MicCalibration,
}

impl Feature {
    pub const ALL: [Feature; 9] = [
        Feature::RadioPlay,
        Feature::StationAdded,
        Feature::RadioCheck,
        Feature::RadioArt,
        Feature::ArtworkLookup,
        Feature::RadioDirectory,
        Feature::FirmwareRelease,
        Feature::Updates,
        Feature::MicCalibration,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Feature::RadioPlay => "radio",
            Feature::StationAdded => "the check of a new station",
            Feature::RadioCheck => "background station checks",
            Feature::RadioArt => "radio cover art",
            Feature::ArtworkLookup => "online artwork",
            Feature::RadioDirectory => "station directory",
            Feature::FirmwareRelease => "firmware release check",
            Feature::Updates => "updates",
            Feature::MicCalibration => "microphone calibration download",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    /// Master switch. On: the unit makes no internet requests of its own; only a station
    /// the owner presses Play on is opened. Local libraries keep working.
    pub offline: bool,
    /// Radio cover art (station logos and the cover a stream announces), fetched with short
    /// timeouts and kept on the unit. Off: art already on the unit still shows, the rest
    /// shows a placeholder. (`station_logos` is the older name.)
    #[serde(alias = "station_logos")]
    pub radio_art: bool,
    /// Online album art and metadata lookup. Off; album art comes from the files'
    /// embedded pictures, folder images (cover.jpg, folder.jpg, ...) and the local cache.
    pub artwork_lookup: bool,
    /// The Radio page's Search directory button (radio-browser.info).
    pub radio_directory: bool,
    /// Check for firmware reads the latest release from GitHub.
    pub firmware_release: bool,
    /// Show optional links to websites (MusicBrainz, station sites, project pages).
    /// Links never load anything by themselves; this only hides them.
    pub web_links: bool,
}

impl Default for Network {
    fn default() -> Self {
        Network {
            offline: false,
            radio_art: true,
            artwork_lookup: false,
            radio_directory: true,
            firmware_release: true,
            web_links: true,
        }
    }
}

impl Network {
    /// Whether `f` may reach the internet. `radio_checks` is the station re-check switch
    /// (`radio.background_check` is not off).
    pub fn allows(&self, f: Feature, radio_checks: bool) -> Result<(), String> {
        let own = match f {
            Feature::RadioPlay => true,
            Feature::StationAdded => true,
            Feature::RadioCheck => radio_checks,
            Feature::RadioArt => self.radio_art,
            Feature::ArtworkLookup => self.artwork_lookup,
            Feature::RadioDirectory => self.radio_directory,
            Feature::FirmwareRelease => self.firmware_release,
            Feature::Updates => true,
            Feature::MicCalibration => true,
        };
        if self.offline && f != Feature::RadioPlay {
            return Err(format!(
                "Offline mode is on: {} is not used (Settings, Internet use)",
                f.name()
            ));
        }
        if !own {
            return Err(format!(
                "{} is off (Settings, Internet use)",
                capitalise(f.name())
            ));
        }
        Ok(())
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_fetch_nothing_on_their_own() {
        let n = Network::default();
        assert!(!n.offline);
        for f in [Feature::ArtworkLookup, Feature::RadioCheck] {
            assert!(n.allows(f, false).is_err(), "{f:?} must be off by default");
        }
        for f in [
            Feature::RadioArt,
            Feature::RadioPlay,
            Feature::StationAdded,
            Feature::RadioDirectory,
            Feature::FirmwareRelease,
            Feature::Updates,
            Feature::MicCalibration,
        ] {
            assert!(n.allows(f, false).is_ok(), "{f:?} is started by the owner");
        }
    }

    #[test]
    fn offline_stops_everything_but_play() {
        let n = Network {
            offline: true,
            radio_art: true,
            artwork_lookup: true,
            radio_directory: true,
            firmware_release: true,
            web_links: true,
        };
        for f in Feature::ALL {
            let r = n.allows(f, true);
            if f == Feature::RadioPlay {
                assert!(r.is_ok());
            } else {
                assert!(r.unwrap_err().starts_with("Offline mode is on"), "{f:?}");
            }
        }
    }

    #[test]
    fn per_feature_switches() {
        let mut n = Network::default();
        assert!(n.allows(Feature::RadioArt, false).is_ok());
        n.radio_art = false;
        assert_eq!(
            n.allows(Feature::RadioArt, false).unwrap_err(),
            "Radio cover art is off (Settings, Internet use)"
        );
        n.radio_directory = false;
        assert_eq!(
            n.allows(Feature::RadioDirectory, false).unwrap_err(),
            "Station directory is off (Settings, Internet use)"
        );
        assert!(n.allows(Feature::RadioCheck, true).is_ok());
    }

    #[test]
    fn older_settings_files_get_the_defaults() {
        let n: Network = toml::from_str("offline = true").unwrap();
        assert!(n.offline && n.radio_art && n.radio_directory && n.web_links && !n.artwork_lookup);
        let old: Network = toml::from_str("station_logos = false").unwrap();
        assert!(!old.radio_art, "the older name still reads");
    }
}
