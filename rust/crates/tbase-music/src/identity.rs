// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Catalog album identity: `album_group` from the Librarian, retired `album_id`
//! aliases, and local-only holdings linked to a catalog edition.
//!
//! Album identity belongs to the Librarian catalog. This unit groups on
//! `album_group` and keeps `album_id` per edition. A title-and-artist merge is
//! only a fallback for holdings that have neither an `album_group` nor a mapping.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Built-in aliases for retired catalog album_ids (collapsed pressings).
pub const RETIRED_ALBUM_IDS: &[(&str, &str)] = &[
    // Exodus standard / Island 258 128 pressing pair: keep 8e618925…
    (
        "f42d6c26-830e-5007-9a5d-3cb2dd5a5b66",
        "8e618925-7e57-59c0-8836-9b63708b86f3",
    ),
    // Natty Dread standard / Island 260 848 pressing pair: keep ee1d8ff8…
    (
        "1686df40-26de-50a8-a083-c1e01b403a2b",
        "ee1d8ff8-fafb-59e6-9980-cab18b3f532a",
    ),
];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct IdentityFile {
    #[serde(default)]
    pub version: i32,
    #[serde(default)]
    pub retired_album_ids: BTreeMap<String, String>,
    #[serde(default)]
    pub local_holdings: Vec<LocalHolding>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct LocalHolding {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub album_id: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IdentityMap {
    pub retired: BTreeMap<String, String>,
    /// Normalized relative path (no leading slash, no trailing slash) → album_id.
    pub holdings: BTreeMap<String, String>,
}

impl IdentityMap {
    pub fn builtin() -> IdentityMap {
        let mut m = IdentityMap::default();
        for (from, to) in RETIRED_ALBUM_IDS {
            m.retired.insert((*from).to_string(), (*to).to_string());
        }
        m
    }

    pub fn from_file(path: &Path) -> Result<IdentityMap, String> {
        let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_json(&t)
    }

    pub fn from_json(t: &str) -> Result<IdentityMap, String> {
        let f: IdentityFile =
            serde_json::from_str(t).map_err(|e| format!("album-identity: {e}"))?;
        let mut m = IdentityMap::builtin();
        m.merge_file(f);
        Ok(m)
    }

    pub fn merge_file(&mut self, f: IdentityFile) {
        for (k, v) in f.retired_album_ids {
            if !k.is_empty() && !v.is_empty() {
                self.retired.insert(k, v);
            }
        }
        for h in f.local_holdings {
            let p = normalize_rel(&h.path);
            if !p.is_empty() && !h.album_id.is_empty() {
                self.holdings.insert(p, h.album_id);
            }
        }
    }

    pub fn merge(&mut self, other: IdentityMap) {
        self.retired.extend(other.retired);
        self.holdings.extend(other.holdings);
    }

    /// Resolve a catalog album_id, following retired aliases.
    pub fn resolve_album_id<'a>(&'a self, id: &'a str) -> &'a str {
        let id = id.trim();
        if id.is_empty() {
            return id;
        }
        self.retired.get(id).map(String::as_str).unwrap_or(id)
    }

    /// Look up a local-only holding by its path relative to the library root,
    /// or by a full path under `root`. Also tries parent directories so a file
    /// inside a mapped album folder still matches.
    pub fn lookup_path(&self, path: &str, root: Option<&Path>) -> Option<String> {
        if self.holdings.is_empty() {
            return None;
        }
        let mut rel = path.to_string();
        if let Some(root) = root {
            if let Ok(p) = Path::new(path).strip_prefix(root) {
                rel = p.to_string_lossy().to_string();
            }
        }
        let mut cur = normalize_rel(&rel);
        while !cur.is_empty() {
            if let Some(id) = self.holdings.get(&cur) {
                return Some(self.resolve_album_id(id).to_string());
            }
            // suffix match: map keys are relative, `path` may still include a prefix
            if let Some((_, id)) = self
                .holdings
                .iter()
                .find(|(k, _)| cur == **k || cur.ends_with(&format!("/{k}")))
            {
                return Some(self.resolve_album_id(id).to_string());
            }
            match cur.rsplit_once('/') {
                Some((parent, _)) => cur = parent.to_string(),
                None => break,
            }
        }
        None
    }
}

/// Load identity from the unit state file, overlaying any packaged default, plus
/// built-in retired aliases. Missing files are fine.
pub fn load_default() -> IdentityMap {
    let mut m = IdentityMap::builtin();
    for p in packaged_paths() {
        if p.is_file() {
            if let Ok(extra) = IdentityMap::from_file(&p) {
                m.merge(extra);
            }
        }
    }
    if let Some(p) = state_identity_path() {
        if p.is_file() {
            if let Ok(extra) = IdentityMap::from_file(&p) {
                m.merge(extra);
            }
        }
    }
    m
}

pub fn state_identity_path() -> Option<PathBuf> {
    Some(state_home().join("trillium-base/album-identity.json"))
}

pub fn state_home() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs_next_home()
                .map(|h| h.join(".local/state"))
                .unwrap_or_else(|| PathBuf::from("/tmp"))
        })
}

fn dirs_next_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn packaged_paths() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(home) = dirs_next_home() {
        v.push(home.join(".local/share/trillium-base/album-identity.json"));
    }
    v
}

pub fn normalize_rel(path: &str) -> String {
    let s = path.replace('\\', "/");
    s.trim()
        .trim_start_matches("./")
        .trim_start_matches('/')
        .trim_end_matches('/')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_and_path_lookup() {
        let mut m = IdentityMap::builtin();
        assert_eq!(
            m.resolve_album_id("f42d6c26-830e-5007-9a5d-3cb2dd5a5b66"),
            "8e618925-7e57-59c0-8836-9b63708b86f3"
        );
        assert_eq!(
            m.resolve_album_id("8e618925-7e57-59c0-8836-9b63708b86f3"),
            "8e618925-7e57-59c0-8836-9b63708b86f3"
        );
        m.holdings.insert(
            "Brian Eno/Ambient 1".into(),
            "7874c81c-b14e-5d84-8235-60b755ade402".into(),
        );
        let root = Path::new("/home/lab/Music");
        assert_eq!(
            m.lookup_path("/home/lab/Music/Brian Eno/Ambient 1/01.mp3", Some(root))
                .as_deref(),
            Some("7874c81c-b14e-5d84-8235-60b755ade402")
        );
        assert_eq!(
            m.lookup_path("Brian Eno/Ambient 1", None).as_deref(),
            Some("7874c81c-b14e-5d84-8235-60b755ade402")
        );
    }
}
