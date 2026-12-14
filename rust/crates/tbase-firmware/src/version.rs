// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Firmware versions and how a board's firmware relates to the newest image available.
//! Mirrors `FirmwareVersion` and `FirmwareStatus` in the Trillium app
//! (`TrillKit/FirmwareInstall.swift`): exactly three numbers, compared numerically.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// "0.6.0": exactly three non-negative numbers (a leading "v" is accepted).
    pub fn parse(text: &str) -> Option<Version> {
        let t = text.trim().trim_start_matches('v');
        let p: Vec<&str> = t.split('.').collect();
        if p.len() != 3
            || p.iter()
                .any(|x| x.is_empty() || !x.chars().all(|c| c.is_ascii_digit()))
        {
            return None;
        }
        Some(Version(
            p[0].parse().ok()?,
            p[1].parse().ok()?,
            p[2].parse().ok()?,
        ))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Same cases as the app's `FirmwareStatus`, with "available" in place of "bundled".
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Current {
        installed: String,
    },
    UpdateAvailable {
        installed: String,
        available: String,
    },
    /// The board runs something newer than any image on this machine.
    NewerThanAvailable {
        installed: String,
        available: String,
    },
    /// No image for this board is stored yet.
    NoImage {
        installed: Option<String>,
    },
    /// The board did not report a version (no HELLO, or in its bootloader).
    Unknown {
        available: Option<String>,
    },
}

impl Status {
    pub fn compare(installed: Option<Version>, available: Option<Version>) -> Status {
        match (installed, available) {
            (Some(i), None) => Status::NoImage {
                installed: Some(i.to_string()),
            },
            (None, a) => Status::Unknown {
                available: a.map(|v| v.to_string()),
            },
            (Some(i), Some(a)) if i == a => Status::Current {
                installed: i.to_string(),
            },
            (Some(i), Some(a)) if i < a => Status::UpdateAvailable {
                installed: i.to_string(),
                available: a.to_string(),
            },
            (Some(i), Some(a)) => Status::NewerThanAvailable {
                installed: i.to_string(),
                available: a.to_string(),
            },
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Status::Current { installed } => format!("up to date ({installed})"),
            Status::UpdateAvailable {
                installed,
                available,
            } => format!("update available: {installed} → {available}"),
            Status::NewerThanAvailable {
                installed,
                available,
            } => format!("running {installed}, newer than the newest image here ({available})"),
            Status::NoImage { installed } => format!(
                "running {}; no image fetched yet",
                installed.as_deref().unwrap_or("?")
            ),
            Status::Unknown { available } => format!(
                "version unknown{}",
                available
                    .as_ref()
                    .map(|a| format!("; newest image {a}"))
                    .unwrap_or_default()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_compares_like_the_app() {
        assert_eq!(Version::parse("0.6.0"), Some(Version(0, 6, 0)));
        assert_eq!(Version::parse("v0.10.2"), Some(Version(0, 10, 2)));
        for bad in ["0.6", "0.6.0.1", "a.b.c", "", "0..1", "-1.0.0"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version(0, 10, 0) > Version(0, 9, 9));
        let v = Version::parse;
        assert!(matches!(
            Status::compare(v("0.8.0"), v("0.8.0")),
            Status::Current { .. }
        ));
        assert!(matches!(
            Status::compare(v("0.7.0"), v("0.8.0")),
            Status::UpdateAvailable { .. }
        ));
        assert!(matches!(
            Status::compare(v("0.8.0"), v("0.7.0")),
            Status::NewerThanAvailable { .. }
        ));
        assert!(matches!(
            Status::compare(v("0.8.0"), None),
            Status::NoImage { .. }
        ));
        assert!(matches!(
            Status::compare(None, v("0.8.0")),
            Status::Unknown { .. }
        ));
    }
}
