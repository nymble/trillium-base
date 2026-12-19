// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Component records: film `item.yaml` (`media-archive.movie/v0.3.1`), book and
//! spoken `item.yaml` (`media-archive.item/v0.2`) and `album.yaml`
//! (`music-archive.album/v1`). The reader dispatches on the `schema` field, never on
//! the folder. Only fields used for display and status are modelled; the rest is ignored.

use serde::Deserialize;

use super::library::RemoteCheck;
use super::pod::{Keep, Narrative, RecordSchema, Remote};

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Placement {
    /// `pod` or `bucket`.
    #[serde(default)]
    pub home: Option<String>,
    #[serde(default)]
    pub pod_id: Option<String>,
    #[serde(default)]
    pub pod: Option<String>,
    #[serde(default)]
    pub bucket: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Version {
    #[serde(default)]
    pub version_id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub default: Option<bool>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub sha256_of_files_tsv: Option<String>,
    #[serde(default)]
    pub files: Vec<serde_yaml::Value>,
    #[serde(default)]
    pub remote: Option<Remote>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Raw {
    #[serde(default)]
    schema: String,
    #[serde(default)]
    item_id: Option<String>,
    #[serde(default)]
    album_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    mediatype: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    year: Option<i64>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    keep: Option<Keep>,
    #[serde(default)]
    canonical: Option<String>,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    placement: Option<Placement>,
    #[serde(default)]
    topics: Vec<String>,
    #[serde(default)]
    narrative: Vec<Narrative>,
    #[serde(default)]
    remote: Option<Remote>,
    #[serde(default)]
    remote_check: Vec<RemoteCheck>,
    #[serde(default)]
    versions: Vec<Version>,
}

/// A component record, reduced to display and status fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComponentRecord {
    pub schema: String,
    /// `item_id` or `album_id`, from the record itself.
    pub record_id: Option<String>,
    pub title: Option<String>,
    pub mediatype: Option<String>,
    pub kind: Option<String>,
    pub year: Option<i64>,
    /// `filed`, `draft`, `review`, `superseded` or `linked`.
    pub status: Option<String>,
    pub keep: Option<Keep>,
    pub canonical: Option<String>,
    pub bytes: Option<u64>,
    pub placement: Option<Placement>,
    pub topics: Vec<String>,
    pub narrative: Vec<Narrative>,
    /// Record-level remote (books, spoken), else the default version's remote (films).
    pub remote: Option<Remote>,
    pub remote_check: Vec<RemoteCheck>,
    pub versions: Vec<Version>,
}

impl ComponentRecord {
    pub fn parse(text: &str) -> Result<ComponentRecord, String> {
        let r: Raw = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        if r.schema.is_empty() {
            return Err("record without schema".into());
        }
        let remote = r.remote.clone().or_else(|| {
            let v = r
                .versions
                .iter()
                .find(|v| v.default == Some(true))
                .or_else(|| r.versions.first())?;
            v.remote.clone()
        });
        Ok(ComponentRecord {
            record_id: r.item_id.clone().or_else(|| r.album_id.clone()),
            schema: r.schema,
            title: r.title,
            mediatype: r.mediatype,
            kind: r.kind,
            year: r.year,
            status: r.status,
            keep: r.keep,
            canonical: r.canonical,
            bytes: r.bytes,
            placement: r.placement,
            topics: r.topics,
            narrative: r.narrative,
            remote,
            remote_check: r.remote_check,
            versions: r.versions,
        })
    }

    pub fn record_schema(&self) -> RecordSchema {
        RecordSchema::parse(&self.schema)
    }

    /// Linked: no bytes held yet, remote says where to fetch them.
    pub fn is_linked(&self) -> bool {
        self.status.as_deref() == Some("linked")
    }
}

/// Narrative order: the first entry is preferred (Grokipedia, then Wikipedia).
pub fn preferred_narrative(n: &[Narrative]) -> Option<&Narrative> {
    n.first()
}
