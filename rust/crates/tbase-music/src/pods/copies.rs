// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Copy ledger (`copies/copies.jsonl`, `media-archive.copy/v0.1`) and its derived
//! view `holdings.tsv`.
//!
//! The ledger is append-only. A copy is identified by `(item_id, version_id, library,
//! profile)`; its current state is the last line for that key. Film events carry
//! `version_id`; pod-level events use `item_id = pod_id`. Since pod schema v0.3 a line
//! may also carry `remote_ref`, `verified_by` and `op_id`. The schema has
//! `additionalProperties: false`, so a line with an unknown field is rejected.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::tables::{is_absent, split_tsv, TableError};

pub const COPY_SCHEMA: &str = "media-archive.copy/v0.1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CopyState {
    Present,
    Stale,
    Removed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyEvent {
    pub schema: String,
    pub event_id: String,
    pub item_id: String,
    pub sha256_of_files_tsv: String,
    pub library: String,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub pod_id: Option<String>,
    /// `ia:<identifier>`, a URL, or `pod:<pod_id>`.
    #[serde(default)]
    pub remote_ref: Option<String>,
    #[serde(default)]
    pub verified_by: Vec<String>,
    #[serde(default)]
    pub op_id: Option<String>,
    pub profile: String,
    #[serde(default)]
    pub source: Option<String>,
    pub copied_at: String,
    #[serde(default)]
    pub verified_at: Option<String>,
    pub state: CopyState,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Key of one copy in the ledger.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CopyKey {
    pub item_id: String,
    pub version_id: Option<String>,
    pub library: String,
    pub profile: String,
}

impl CopyEvent {
    pub fn key(&self) -> CopyKey {
        CopyKey {
            item_id: self.item_id.clone(),
            version_id: self.version_id.clone(),
            library: self.library.clone(),
            profile: self.profile.clone(),
        }
    }

    /// A pod-level event: the item is the pod itself.
    pub fn is_pod_event(&self) -> bool {
        self.pod_id.as_deref() == Some(self.item_id.as_str()) && self.version_id.is_none()
    }

    /// An event on a remote library such as `archive-org`.
    pub fn is_remote_event(&self) -> bool {
        self.library == "archive-org" || self.remote_ref.is_some() && self.pod_id.is_none()
    }
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn is_uuid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&parts)
            .all(|(n, p)| is_hex(p, *n))
}

fn is_library_id(s: &str) -> bool {
    let mut b = s.bytes();
    matches!(b.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && b.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn is_ia_identifier(s: &str) -> bool {
    let mut b = s.bytes();
    s.len() <= 100
        && matches!(b.next(), Some(c) if c.is_ascii_alphanumeric())
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b'.')
}

fn valid_remote_ref(s: &str) -> bool {
    if let Some(id) = s.strip_prefix("ia:") {
        return is_ia_identifier(id);
    }
    if let Some(id) = s.strip_prefix("pod:") {
        return id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    }
    s.starts_with("http://") && s.len() > 7 || s.starts_with("https://") && s.len() > 8
}

/// Checks one event against the schema's required fields, patterns and enumerations.
pub fn validate_event(e: &CopyEvent) -> Result<(), String> {
    if e.schema != COPY_SCHEMA {
        return Err(format!("schema {:?} is not {COPY_SCHEMA}", e.schema));
    }
    for (name, v) in [("event_id", &e.event_id), ("item_id", &e.item_id)] {
        if !is_uuid(v) {
            return Err(format!("{name} {v:?} is not a UUID"));
        }
    }
    for (name, v) in [
        ("version_id", &e.version_id),
        ("pod_id", &e.pod_id),
        ("op_id", &e.op_id),
    ] {
        if let Some(v) = v {
            if !is_uuid(v) {
                return Err(format!("{name} {v:?} is not a UUID"));
            }
        }
    }
    if !is_hex(&e.sha256_of_files_tsv, 64) {
        return Err("sha256_of_files_tsv is not a lowercase sha256".into());
    }
    if !is_library_id(&e.library) {
        return Err(format!("library {:?} is not a library id", e.library));
    }
    if let Some(s) = &e.source {
        if !is_library_id(s) {
            return Err(format!("source {s:?} is not a library id"));
        }
    }
    if e.profile != "original" && e.profile != "zpod-spoken-v1" {
        return Err(format!(
            "profile {:?} is not original or zpod-spoken-v1",
            e.profile
        ));
    }
    if let Some(r) = &e.remote_ref {
        if !valid_remote_ref(r) {
            return Err(format!(
                "remote_ref {r:?} is not ia:<identifier>, a URL or pod:<pod_id>"
            ));
        }
    }
    for v in &e.verified_by {
        if !matches!(v.as_str(), "sha256" | "md5" | "sha1" | "crc32" | "size") {
            return Err(format!("verified_by {v:?} is unknown"));
        }
    }
    if super::time::unix_seconds(&e.copied_at).is_none() {
        return Err(format!("copied_at {:?} is not a timestamp", e.copied_at));
    }
    if let Some(v) = &e.verified_at {
        if super::time::unix_seconds(v).is_none() {
            return Err(format!("verified_at {v:?} is not a timestamp"));
        }
    }
    Ok(())
}

/// A ledger line that could not be read, with its 1-based line number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerProblem {
    pub line: usize,
    pub message: String,
}

/// The copy ledger: every valid event in file order, and the lines rejected.
#[derive(Clone, Debug, Default)]
pub struct CopyLedger {
    pub events: Vec<CopyEvent>,
    pub problems: Vec<LedgerProblem>,
}

impl CopyLedger {
    /// Parses JSON lines. Bad lines are reported in `problems` and skipped, so one
    /// damaged line never hides the rest of the ledger.
    pub fn parse(text: &str) -> CopyLedger {
        let mut out = CopyLedger::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            match serde_json::from_str::<CopyEvent>(line) {
                Ok(e) => match validate_event(&e) {
                    Ok(()) => out.events.push(e),
                    Err(message) => out.problems.push(LedgerProblem {
                        line: i + 1,
                        message,
                    }),
                },
                Err(err) => out.problems.push(LedgerProblem {
                    line: i + 1,
                    message: err.to_string(),
                }),
            }
        }
        out
    }

    /// Current state of every copy: the last event for each key, in file order.
    pub fn current(&self) -> BTreeMap<CopyKey, &CopyEvent> {
        let mut m = BTreeMap::new();
        for e in &self.events {
            m.insert(e.key(), e);
        }
        m
    }

    /// Current copies of one item (or pod) id, across versions and libraries.
    pub fn current_for_item(&self, item_id: &str) -> Vec<&CopyEvent> {
        self.current()
            .into_iter()
            .filter(|(k, _)| k.item_id == item_id)
            .map(|(_, e)| e)
            .collect()
    }

    /// Current copies recorded on one library.
    pub fn current_on_library(&self, library: &str) -> Vec<&CopyEvent> {
        self.current()
            .into_iter()
            .filter(|(k, _)| k.library == library)
            .map(|(_, e)| e)
            .collect()
    }
}

/// One row of `copies/holdings.tsv`, read by column name. The older spoken/books
/// layout has 15 columns; the film and pod layout adds `version_id` and `pod_id`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoldingRow {
    pub item_id: String,
    pub title: String,
    pub master_sha256: String,
    pub library: String,
    pub role: String,
    pub profile: String,
    pub sha256_of_files_tsv: String,
    pub state: String,
    pub copied_at: String,
    pub verified_at: Option<String>,
    pub source: String,
    pub matches_master: String,
    pub counts_for_redundancy: String,
    pub item_redundancy: String,
    pub notes: String,
    /// Present only in the film and pod layout.
    pub version_id: Option<String>,
    /// Present only in the film and pod layout.
    pub pod_id: Option<String>,
}

/// Parses `holdings.tsv` by header name, so column order and extra columns do not
/// matter. `item_id` and `library` must be present.
pub fn parse_holdings_tsv(text: &str) -> Result<Vec<HoldingRow>, TableError> {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header = lines.next().ok_or(TableError::Empty)?;
    let cols: Vec<String> = split_tsv(header)
        .into_iter()
        .map(|c| c.trim_start_matches('#').trim().to_string())
        .collect();
    let idx = |name: &str| cols.iter().position(|c| c == name);
    let (Some(i_item), Some(i_lib)) = (idx("item_id"), idx("library")) else {
        return Err(TableError::MissingColumn("item_id, library".into()));
    };
    let mut out = Vec::new();
    for (n, line) in lines.enumerate() {
        let f = split_tsv(line);
        let get = |name: &str| -> String {
            idx(name)
                .and_then(|i| f.get(i))
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };
        let opt = |name: &str| -> Option<String> {
            let v = get(name);
            if is_absent(&v) {
                None
            } else {
                Some(v)
            }
        };
        let item_id = f
            .get(i_item)
            .map(|s| s.trim())
            .unwrap_or_default()
            .to_string();
        let library = f
            .get(i_lib)
            .map(|s| s.trim())
            .unwrap_or_default()
            .to_string();
        if item_id.is_empty() || library.is_empty() {
            return Err(TableError::BadRow {
                line: n + 2,
                message: "empty item_id or library".into(),
            });
        }
        out.push(HoldingRow {
            item_id,
            library,
            title: get("title"),
            master_sha256: get("master_sha256"),
            role: get("role"),
            profile: get("profile"),
            sha256_of_files_tsv: get("sha256_of_files_tsv"),
            state: get("state"),
            copied_at: get("copied_at"),
            verified_at: opt("verified_at"),
            source: get("source"),
            matches_master: get("matches_master"),
            counts_for_redundancy: get("counts_for_redundancy"),
            item_redundancy: get("item_redundancy"),
            notes: get("notes"),
            version_id: opt("version_id"),
            pod_id: opt("pod_id"),
        });
    }
    Ok(out)
}
