// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The one way out to the internet (docs/NETWORK.md).
//!
//! Every internet request this service makes starts here: [`curl`] checks the unit's network
//! policy (`tbase_core::netpolicy`) for the feature asking, and only then hands back a `curl`
//! command. Nothing else in this crate may start `curl`; a test below reads the sources to
//! keep it that way. Local traffic (MPD, PipeWire, SMB and NAS mounts, mDNS, AirPlay and AES67
//! on the LAN) does not come through here and is never gated.

use std::process::Command;

use tbase_core::netpolicy::Feature;
use tbase_core::settings::Settings;

/// `curl` for `f`, or why it may not run. `low` wraps it in `taskset -c 0-2 nice -n 19` so
/// network work never lands on the audio CPU.
pub fn curl(s: &Settings, f: Feature, low: bool) -> Result<Command, String> {
    s.net_allows(f)?;
    Ok(if low {
        let mut c = Command::new("taskset");
        c.args(["-c", "0-2", "nice", "-n", "19", "curl"]);
        c
    } else {
        Command::new("curl")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tbase_core::netpolicy::Network;

    #[test]
    fn offline_builds_no_request() {
        let mut s = Settings::default();
        s.network = Network {
            offline: true,
            radio_art: true,
            artwork_lookup: true,
            radio_directory: true,
            firmware_release: true,
            web_links: true,
        };
        for f in Feature::ALL {
            let r = curl(&s, f, true);
            if f == Feature::RadioPlay {
                assert!(r.is_ok(), "Play on a station is the owner's own request");
            } else {
                assert!(
                    r.is_err(),
                    "{f:?} must not reach the network in offline mode"
                );
            }
        }
    }

    #[test]
    fn defaults_build_no_background_request() {
        let s = Settings::default();
        for f in [Feature::ArtworkLookup, Feature::RadioCheck] {
            assert!(curl(&s, f, false).is_err(), "{f:?}");
        }
    }

    #[test]
    fn station_checks_follow_the_radio_setting_and_offline() {
        let mut s = Settings::default();
        assert_eq!(s.radio.background_check, "off");
        assert!(
            curl(&s, Feature::RadioCheck, true).is_err(),
            "background checks are opt-in"
        );
        assert!(
            curl(&s, Feature::StationAdded, true).is_ok(),
            "a new station is checked once"
        );
        for p in ["daily", "weekly"] {
            s.radio.background_check = p.into();
            assert!(curl(&s, Feature::RadioCheck, true).is_ok(), "{p}");
        }
        s.network.offline = true;
        assert!(curl(&s, Feature::RadioCheck, true).is_err());
        assert!(curl(&s, Feature::StationAdded, true).is_err());
        assert!(
            curl(&s, Feature::RadioPlay, true).is_ok(),
            "the check before Play stays"
        );
    }

    /// Every `curl` this crate starts goes through `net::curl`: no other source file may name
    /// it as a program, and none may talk to an AI or LLM service.
    #[test]
    fn no_other_way_out() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut bad = vec![];
        let mut stack = vec![dir];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().and_then(|x| x.to_str()) != Some("rs")
                    || p.file_name().and_then(|n| n.to_str()) == Some("net.rs")
                {
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap();
                let code = src.split("#[cfg(test)]").next().unwrap_or("");
                for needle in [
                    "\"curl\"",
                    "\"wget\"",
                    "reqwest",
                    "ureq::",
                    "api.openai.com",
                    "api.x.ai",
                    "anthropic.com",
                    "11434",
                    "generativelanguage",
                ] {
                    if code.contains(needle) {
                        bad.push(format!("{}: {needle}", p.display()));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "outbound calls outside net.rs: {bad:?}");
    }
}
