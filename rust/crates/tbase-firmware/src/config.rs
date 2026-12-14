// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Board allow-list (`boards.toml`) and where a front end keeps images and backups.
//! Nothing here assumes Trillium Base paths: the front end passes [`Paths`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::uf2;

/// The allow-list shipped with the crate.
pub const DEFAULT_BOARDS: &str = include_str!("../boards.toml");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub repo: String,
    pub branch: String,
    pub workflow: String,
    pub artifact: String,
    pub file: String,
    pub version_file: String,
    pub image_prefix: String,
}

impl Default for Source {
    fn default() -> Self {
        Source {
            repo: String::new(),
            branch: "main".into(),
            workflow: "CI".into(),
            artifact: String::new(),
            file: String::new(),
            version_file: "Cargo.toml".into(),
            image_prefix: "fw-".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Board {
    pub id: String,
    pub label: String,
    pub flashable: bool,
    pub app_usb_ids: Vec<String>,
    pub bootloader_usb_ids: Vec<String>,
    /// "sysex-action6" or "manual".
    pub enter_bootloader: String,
    pub manual_bootloader: String,
    pub config_cable: u8,
    pub note: String,
    pub uf2: Option<uf2::Profile>,
    pub source: Option<Source>,
}

impl Board {
    pub fn matches_app(&self, usb_id: &str) -> bool {
        self.app_usb_ids
            .iter()
            .any(|u| u.eq_ignore_ascii_case(usb_id))
    }
    pub fn matches_bootloader(&self, usb_id: &str) -> bool {
        self.bootloader_usb_ids
            .iter()
            .any(|u| u.eq_ignore_ascii_case(usb_id))
    }
    /// Why this board may not be written, or None when it may.
    pub fn not_flashable(&self) -> Option<String> {
        if !self.flashable {
            return Some(format!(
                "{} is read-only here (flashable = false)",
                self.label
            ));
        }
        match &self.uf2 {
            None => Some(format!("{} has no UF2 profile", self.label)),
            Some(p) => p.sane().err().map(|e| format!("{}: {e}", self.label)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    #[serde(rename = "board")]
    pub boards: Vec<Board>,
    /// Optional second opinion: `python3 <path> inspect IMAGE` must pass before a write
    /// (the Trillium repository's tools/xiao_uf2.py). Ignored when the file is missing.
    pub crosscheck: Option<String>,
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let c: Config = toml::from_str(text).map_err(|e| format!("boards.toml: {e}"))?;
        let mut ids = std::collections::HashSet::new();
        for b in &c.boards {
            if b.id.is_empty() || !ids.insert(b.id.clone()) {
                return Err(format!(
                    "boards.toml: board id {:?} is empty or repeated",
                    b.id
                ));
            }
        }
        Ok(c)
    }

    /// `path` if it exists, else the built-in allow-list.
    pub fn load(path: Option<&Path>) -> Result<Config, String> {
        match path {
            Some(p) if p.exists() => Config::parse(
                &std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
            ),
            _ => Config::parse(DEFAULT_BOARDS),
        }
    }

    pub fn board(&self, id: &str) -> Option<&Board> {
        self.boards.iter().find(|b| b.id == id)
    }
}

/// Where images, backups and private mount points live. Chosen by the front end.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Paths {
    pub images: PathBuf,
    pub backups: PathBuf,
    /// Parent of private mount points (created 0700).
    pub runtime: PathBuf,
}

impl Paths {
    /// Everything under one directory: `<root>/` images, `<root>/backups`, `<root>/mnt`.
    pub fn under(root: &Path) -> Paths {
        Paths {
            images: root.to_path_buf(),
            backups: root.join("backups"),
            runtime: root.join("mnt"),
        }
    }

    /// XDG defaults for a stand-alone install: `$XDG_DATA_HOME/<app>/firmware`.
    pub fn xdg(app: &str) -> Paths {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let mut p = Paths::under(&data.join(app).join("firmware"));
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") {
            p.runtime = PathBuf::from(rt).join(format!("{app}-firmware"));
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_allow_list() {
        let c = Config::load(None).unwrap();
        let x = c.board("trillium-xiao-sense").unwrap();
        assert!(x.not_flashable().is_none());
        assert!(x.matches_app("1209:0003") && x.matches_bootloader("2886:0045"));
        assert_eq!(x.uf2.as_ref().unwrap(), &uf2::Profile::default());
        let z = c.board("trillium-zero-nordic").unwrap();
        assert!(z.matches_app("1915:1025"));
        assert!(
            z.not_flashable().is_some(),
            "the Zero must be read-only by default"
        );
        assert!(c.boards.iter().all(|b| !b.matches_app("2886:0045")));
    }

    #[test]
    fn repeated_ids_are_refused() {
        assert!(Config::parse("[[board]]\nid='a'\n[[board]]\nid='a'\n").is_err());
    }
}
