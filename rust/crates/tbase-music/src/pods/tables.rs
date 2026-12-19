// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Pod tables under `<pod>/_pod/`, read by header name:
//!
//! - `components.tsv`: `key schema record_path placement content state held`
//! - `manifest.tsv`: `path bytes sha256 md5 sha1 source component`; the pod hash is the
//!   sha256 of the `original` lines only (same lines, LF-terminated, manifest order)
//! - `remote.tsv`: `component kind identifier name size md5 sha1 sha256 ia_source select maps_to`
//! - `state.tsv`: `component state verified_at source`, optionally followed by `keep`
//!
//! Headers start with `#`. A field that is `-` or empty means "absent".

use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TableError {
    Empty,
    MissingColumn(String),
    BadRow { line: usize, message: String },
}

impl std::fmt::Display for TableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TableError::Empty => write!(f, "empty table"),
            TableError::MissingColumn(c) => write!(f, "missing column {c}"),
            TableError::BadRow { line, message } => write!(f, "line {line}: {message}"),
        }
    }
}

impl std::error::Error for TableError {}

pub fn split_tsv(line: &str) -> Vec<&str> {
    line.trim_end_matches('\r').split('\t').collect()
}

/// `-` and the empty string mean absent.
pub fn is_absent(s: &str) -> bool {
    let s = s.trim();
    s.is_empty() || s == "-"
}

fn absent_to_none(s: &str) -> Option<String> {
    if is_absent(s) {
        None
    } else {
        Some(s.trim().to_string())
    }
}

/// Removes trailing slashes from a pod-relative path (`_pod/cards/<id>/`).
pub fn normalize_path(s: &str) -> String {
    let t = s.trim();
    let trimmed = t.trim_end_matches('/');
    if trimmed.is_empty() {
        t.to_string()
    } else {
        trimmed.to_string()
    }
}

struct Table<'a> {
    cols: Vec<String>,
    rows: Vec<(usize, Vec<&'a str>)>,
}

impl<'a> Table<'a> {
    fn parse(text: &'a str, required: &[&str]) -> Result<Table<'a>, TableError> {
        let mut lines = text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty());
        let (_, header) = lines.next().ok_or(TableError::Empty)?;
        let cols: Vec<String> = split_tsv(header)
            .into_iter()
            .map(|c| {
                c.trim_start_matches('\u{feff}')
                    .trim_start_matches('#')
                    .trim()
                    .to_string()
            })
            .collect();
        for r in required {
            if !cols.iter().any(|c| c == r) {
                return Err(TableError::MissingColumn((*r).to_string()));
            }
        }
        let rows = lines.map(|(i, l)| (i + 1, split_tsv(l))).collect();
        Ok(Table { cols, rows })
    }

    fn get<'r>(&self, row: &'r [&'r str], name: &str) -> &'r str {
        self.cols
            .iter()
            .position(|c| c == name)
            .and_then(|i| row.get(i))
            .map(|s| s.trim())
            .unwrap_or("")
    }

    fn has(&self, name: &str) -> bool {
        self.cols.iter().any(|c| c == name)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComponentRow {
    pub key: String,
    pub schema: String,
    pub record_path: Option<String>,
    pub placement: Option<String>,
    pub content: Option<String>,
    pub state: Option<String>,
    pub held: Option<String>,
}

pub fn parse_components_tsv(text: &str) -> Result<Vec<ComponentRow>, TableError> {
    let t = Table::parse(text, &["key", "schema"])?;
    let mut out = Vec::new();
    for (line, row) in &t.rows {
        let key = t.get(row, "key").to_string();
        if key.is_empty() {
            return Err(TableError::BadRow {
                line: *line,
                message: "empty key".into(),
            });
        }
        out.push(ComponentRow {
            key,
            schema: t.get(row, "schema").to_string(),
            record_path: absent_to_none(t.get(row, "record_path")).map(|p| normalize_path(&p)),
            placement: absent_to_none(t.get(row, "placement")),
            content: absent_to_none(t.get(row, "content")),
            state: absent_to_none(t.get(row, "state")),
            held: absent_to_none(t.get(row, "held")),
        });
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManifestRow {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub md5: Option<String>,
    pub sha1: Option<String>,
    /// `original`, `derivative` or `metadata`.
    pub source: String,
    pub component: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub rows: Vec<ManifestRow>,
    /// sha256 of the `original` lines only: the pod hash `storage.manifest.sha256`.
    pub original_lines_sha256: String,
    pub original_bytes: u64,
}

pub fn parse_manifest_tsv(text: &str) -> Result<Manifest, TableError> {
    let t = Table::parse(text, &["path", "bytes", "sha256", "source"])?;
    let mut m = Manifest::default();
    let mut original = Vec::new();
    for (line, row) in &t.rows {
        let bytes_s = t.get(row, "bytes");
        let bytes: u64 = bytes_s.parse().map_err(|_| TableError::BadRow {
            line: *line,
            message: format!("bytes {bytes_s:?} is not a number"),
        })?;
        let source = t.get(row, "source").to_string();
        if source == "original" {
            original.extend_from_slice(row.join("\t").trim_end_matches('\r').as_bytes());
            original.push(b'\n');
            m.original_bytes += bytes;
        }
        m.rows.push(ManifestRow {
            path: t.get(row, "path").to_string(),
            bytes,
            sha256: t.get(row, "sha256").to_string(),
            md5: absent_to_none(t.get(row, "md5")),
            sha1: absent_to_none(t.get(row, "sha1")),
            source,
            component: absent_to_none(t.get(row, "component")),
        });
    }
    m.original_lines_sha256 = hex(&Sha256::digest(&original));
    Ok(m)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteRow {
    pub component: String,
    pub kind: String,
    pub identifier: Option<String>,
    pub name: String,
    pub size: Option<u64>,
    pub md5: Option<String>,
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub ia_source: Option<String>,
    pub select: Option<String>,
    pub maps_to: Option<String>,
}

pub fn parse_remote_tsv(text: &str) -> Result<Vec<RemoteRow>, TableError> {
    let t = Table::parse(text, &["component", "kind", "name"])?;
    let mut out = Vec::new();
    for (line, row) in &t.rows {
        let size_s = t.get(row, "size");
        let size = if is_absent(size_s) {
            None
        } else {
            Some(size_s.parse().map_err(|_| TableError::BadRow {
                line: *line,
                message: format!("size {size_s:?} is not a number"),
            })?)
        };
        out.push(RemoteRow {
            component: t.get(row, "component").to_string(),
            kind: t.get(row, "kind").to_string(),
            identifier: absent_to_none(t.get(row, "identifier")),
            name: t.get(row, "name").to_string(),
            size,
            md5: absent_to_none(t.get(row, "md5")),
            sha1: absent_to_none(t.get(row, "sha1")),
            sha256: absent_to_none(t.get(row, "sha256")),
            ia_source: absent_to_none(t.get(row, "ia_source")),
            select: absent_to_none(t.get(row, "select")),
            maps_to: absent_to_none(t.get(row, "maps_to")),
        });
    }
    Ok(out)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateRow {
    pub component: String,
    pub state: String,
    pub verified_at: Option<String>,
    pub source: Option<String>,
    /// Optional fifth column.
    pub keep: Option<String>,
}

/// Parses `_pod/state.tsv`. Returns the rows and whether the file has a `keep` column.
pub fn parse_state_tsv(text: &str) -> Result<(Vec<StateRow>, bool), TableError> {
    let t = Table::parse(text, &["component", "state"])?;
    let mut out = Vec::new();
    for (_, row) in &t.rows {
        out.push(StateRow {
            component: t.get(row, "component").to_string(),
            state: t.get(row, "state").to_string(),
            verified_at: absent_to_none(t.get(row, "verified_at")),
            source: absent_to_none(t.get(row, "source")),
            keep: absent_to_none(t.get(row, "keep")),
        });
    }
    Ok((out, t.has("keep")))
}
