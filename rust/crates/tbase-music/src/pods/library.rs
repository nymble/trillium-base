// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Library records (`libraries/*.yaml`, `media-archive.library/v0.1`) and the
//! backup rules for remote (archive.org) and cold copies.

use serde::Deserialize;

use super::time::days_between;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryRole {
    Master,
    Mirror,
    Staging,
    Cache,
    Copy,
    Cold,
    Remote,
    #[default]
    Unknown,
}

impl LibraryRole {
    pub fn parse(s: &str) -> LibraryRole {
        match s {
            "master" => LibraryRole::Master,
            "mirror" => LibraryRole::Mirror,
            "staging" => LibraryRole::Staging,
            "cache" => LibraryRole::Cache,
            "copy" => LibraryRole::Copy,
            "cold" => LibraryRole::Cold,
            "remote" => LibraryRole::Remote,
            _ => LibraryRole::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Medium {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub capacity_bytes: Option<u64>,
    #[serde(default)]
    pub filesystem: Option<String>,
    /// Where the drive is kept, shown when it is offline.
    #[serde(default)]
    pub shelf_location: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RemoteSpec {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub metadata_api: Option<String>,
    #[serde(default)]
    pub checksums: Vec<String>,
    #[serde(default)]
    pub reverify_days: Option<u32>,
    #[serde(default)]
    pub counts_when: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LibraryRecord {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub online: Option<bool>,
    #[serde(default)]
    pub reverify_days: Option<u32>,
    #[serde(default)]
    pub counts_for_redundancy: Option<bool>,
    #[serde(default)]
    pub pod_max_bytes: Option<u64>,
    #[serde(default)]
    pub medium: Option<Medium>,
    #[serde(default)]
    pub remote: Option<RemoteSpec>,
    #[serde(default)]
    pub source_library: Option<String>,
    #[serde(default)]
    pub copy_libraries: Vec<String>,
}

pub const ARCHIVE_ORG_REVERIFY_DAYS: u32 = 90;
pub const COLD_REVERIFY_DAYS: u32 = 365;

impl LibraryRecord {
    pub fn parse(text: &str) -> Result<LibraryRecord, String> {
        let l: LibraryRecord = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        if l.id.is_empty() {
            return Err("library record without id".into());
        }
        Ok(l)
    }

    pub fn library_role(&self) -> LibraryRole {
        LibraryRole::parse(&self.role)
    }

    pub fn is_cold(&self) -> bool {
        self.library_role() == LibraryRole::Cold || self.location.starts_with("offline://")
    }

    pub fn is_remote(&self) -> bool {
        self.library_role() == LibraryRole::Remote
    }

    /// Days after which a copy on this library should be verified again.
    pub fn reverify_days(&self) -> u32 {
        if let Some(d) = self.reverify_days {
            return d;
        }
        if let Some(d) = self.remote.as_ref().and_then(|r| r.reverify_days) {
            return d;
        }
        if self.is_remote() {
            ARCHIVE_ORG_REVERIFY_DAYS
        } else {
            COLD_REVERIFY_DAYS
        }
    }

    /// Drive label of a cold library, for "on drive X" text.
    pub fn drive_label(&self) -> Option<String> {
        self.medium
            .as_ref()
            .and_then(|m| m.label.clone())
            .or_else(|| self.location.strip_prefix("offline://").map(str::to_string))
    }

    pub fn shelf_location(&self) -> Option<String> {
        self.medium.as_ref().and_then(|m| m.shelf_location.clone())
    }
}

/// Whether a copy on a cold library still counts, and the cue to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColdStatus {
    /// Verified within `reverify_days`: counts as a backup.
    Counts,
    /// Older than `reverify_days`, or never verified: show "verify drive X". The
    /// copy's state does not change.
    VerifyDue { drive: String },
}

/// Cold copy rule: counts while `verified_at` is within `reverify_days`. Being
/// offline is normal and never changes the result.
pub fn cold_status(
    verified_at: Option<&str>,
    now: &str,
    lib: Option<&LibraryRecord>,
) -> ColdStatus {
    let days = lib.map(|l| l.reverify_days()).unwrap_or(COLD_REVERIFY_DAYS) as i64;
    let drive = lib.and_then(|l| l.drive_label()).unwrap_or_default();
    match verified_at.and_then(|v| days_between(v, now)) {
        Some(age) if age <= days => ColdStatus::Counts,
        _ => ColdStatus::VerifyDue { drive },
    }
}

/// One `remote_check[]` entry: the result of the last archive.org re-check.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RemoteCheck {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub identifier: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub pod_id: Option<String>,
    #[serde(default)]
    pub checked_at: String,
    #[serde(default)]
    pub checksums_match: Option<bool>,
}

/// Status of the archive.org copy of a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveStatus {
    /// The component has no archive.org source.
    NotLinked,
    /// An archive.org source exists but no re-check is recorded.
    NotYetRechecked,
    /// Published checksums match and the metadata was re-read within the window.
    BackedUp,
    /// The last re-check is older than the window.
    RecheckDue,
    /// The published checksums no longer match, or the item is gone.
    CopyChanged,
}

impl ArchiveStatus {
    /// Counts as a backup only while backed up.
    pub fn counts(self) -> bool {
        self == ArchiveStatus::BackedUp
    }
}

/// Archive.org backup rule for one component. `has_ia_source`: the component (or its
/// record) names an archive.org source. `checks`: its `remote_check[]`.
pub fn archive_status(
    has_ia_source: bool,
    checks: &[RemoteCheck],
    now: &str,
    reverify_days: u32,
) -> ArchiveStatus {
    let ia: Vec<&RemoteCheck> = checks
        .iter()
        .filter(|c| c.kind.as_deref().unwrap_or("ia") == "ia")
        .collect();
    if ia.is_empty() {
        return if has_ia_source || !checks.is_empty() {
            ArchiveStatus::NotYetRechecked
        } else {
            ArchiveStatus::NotLinked
        };
    }
    if ia.iter().any(|c| c.checksums_match == Some(false)) {
        return ArchiveStatus::CopyChanged;
    }
    let mut oldest: Option<i64> = None;
    for c in &ia {
        match days_between(&c.checked_at, now) {
            Some(age) => oldest = Some(oldest.map_or(age, |o| o.max(age))),
            None => return ArchiveStatus::NotYetRechecked,
        }
    }
    if ia.iter().any(|c| c.checksums_match.is_none()) {
        return ArchiveStatus::NotYetRechecked;
    }
    match oldest {
        Some(age) if age > reverify_days as i64 => ArchiveStatus::RecheckDue,
        Some(_) => ArchiveStatus::BackedUp,
        None => ArchiveStatus::NotYetRechecked,
    }
}
