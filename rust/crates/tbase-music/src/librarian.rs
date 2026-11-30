// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Librarian music-archive schema v1.1: `library.yaml`, `album.yaml`, `files.tsv`.
//! Identity is `library.yaml` `id` and `album.yaml` `album_id`, never a host or mount path.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

/// Directories the scanner must not walk: snapshot, inbox, recycle bins, and common junk.
pub fn skip_dir(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() {
        return false;
    }
    let lower = n.to_ascii_lowercase();
    matches!(n, "_meta" | "_inbox" | "_work")
        || n.starts_with('.')
        || n.starts_with("._")
        || matches!(
            lower.as_str(),
            "@recycle" | "#recycle" | "recycle.bin" | "$recycle.bin" | "recycled" | "recycler"
        )
}

/// `all` (default), `flac` (lossless), or `lossy`.
pub fn format_matches(path: &Path, filter: &str) -> bool {
    let f = filter.trim().to_ascii_lowercase();
    if f.is_empty() || f == "all" {
        return true;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let flac = ext == "flac";
    let lossless = matches!(
        ext.as_str(),
        "flac" | "wav" | "aiff" | "aif" | "wv" | "ape" | "alac"
    );
    let lossy = matches!(ext.as_str(), "mp3" | "m4a" | "aac" | "ogg" | "opus" | "wma");
    match f.as_str() {
        "flac" => flac,
        "lossless" => lossless,
        "lossy" => lossy,
        other => ext == other,
    }
}

/// Parse a flat Librarian filename: `1-01 - Title.flac` (disc-track) or `01 - Title.flac`.
pub fn disc_track_from_name(name: &str) -> (Option<u32>, Option<u32>) {
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    let lead = stem.split(" - ").next().unwrap_or(stem).trim();
    if let Some((d, n)) = lead.split_once('-') {
        if let (Ok(disc), Ok(no)) = (d.parse::<u32>(), n.parse::<u32>()) {
            if disc >= 1 && disc <= 99 && no >= 1 && no <= 999 {
                return (Some(disc), Some(no));
            }
        }
    }
    if let Ok(no) = lead.parse::<u32>() {
        if (1..=999).contains(&no) {
            return (None, Some(no));
        }
    }
    (None, None)
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LibraryYaml {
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
    pub layout: String,
    #[serde(default)]
    pub catalog: String,
    #[serde(default)]
    pub created: String,
}

impl LibraryYaml {
    pub fn is_valid(&self) -> bool {
        self.schema.starts_with("music-archive.library/") && !self.id.is_empty()
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AlbumYaml {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub album_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub files: String,
    #[serde(default)]
    pub music: AlbumMusic,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AlbumMusic {
    #[serde(default)]
    pub album_artist: String,
    #[serde(default)]
    pub year: u32,
    #[serde(default)]
    pub original_year: u32,
    #[serde(default)]
    pub edition: String,
    #[serde(default)]
    pub genre: Vec<String>,
    #[serde(default)]
    pub tracks: Vec<AlbumTrack>,
    #[serde(default)]
    pub ids: AlbumIds,
    #[serde(default)]
    pub cover: AlbumCover,
    #[serde(default)]
    pub format: AlbumFormat,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AlbumIds {
    #[serde(default)]
    pub mb_release: String,
    #[serde(default)]
    pub mb_release_group: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AlbumCover {
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub source_px: Vec<u32>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AlbumFormat {
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub lossless: bool,
    #[serde(default)]
    pub label: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AlbumTrack {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub disc: u32,
    #[serde(rename = "no", default)]
    pub no: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub mb_recording: String,
    #[serde(default)]
    pub mb_release_track: String,
    #[serde(default)]
    pub isrc: String,
}

/// One row of `files.tsv`: name, bytes, sha256, mime (no header in v1.1).
#[derive(Clone, Debug, PartialEq)]
pub struct FileRow {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    pub mime: String,
}

pub fn load_library_yaml(path: &Path) -> Result<LibraryYaml, String> {
    let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let y: LibraryYaml =
        serde_yaml::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))?;
    if y.id.is_empty() {
        return Err(format!("{}: library.yaml is missing id", path.display()));
    }
    Ok(y)
}

pub fn detect_library_root(dir: &Path) -> Option<LibraryYaml> {
    let p = dir.join("library.yaml");
    p.is_file().then(|| load_library_yaml(&p).ok()).flatten()
}

pub fn load_album_yaml(path: &Path) -> Result<AlbumYaml, String> {
    let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_yaml::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))
}

/// UUID5 of `music-archive:{library}:{slug}` (URL namespace), used when `album.yaml` has no `album_id`.
pub fn album_id_for(library_id: &str, slug: &str) -> String {
    let name = format!("music-archive:{library_id}:{slug}");
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, name.as_bytes()).to_string()
}

pub fn resolve_album_id(album: &AlbumYaml, library_id: &str) -> String {
    if !album.album_id.is_empty() {
        return album.album_id.clone();
    }
    let slug = if album.id.is_empty() {
        slug_from_title(&album.title)
    } else {
        album.id.clone()
    };
    album_id_for(library_id, &slug)
}

fn slug_from_title(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "album".into()
    } else {
        s
    }
}

pub fn load_files_tsv(path: &Path) -> Result<Vec<FileRow>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = vec![];
    for (i, line) in BufReader::new(f).lines().enumerate() {
        let line = line.map_err(|e| format!("{}: {e}", path.display()))?;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if i == 0
            && cols
                .first()
                .is_some_and(|c| *c == "name" || *c == "file" || *c == "path" || *c == "filename")
        {
            continue;
        }
        if cols.len() < 3 {
            continue;
        }
        let name = cols[0].trim().to_string();
        if name.is_empty() {
            continue;
        }
        let bytes = cols[1].trim().parse().unwrap_or(0);
        let sha256 = cols[2].trim().to_ascii_lowercase();
        let mime = cols.get(3).unwrap_or(&"").trim().to_string();
        out.push(FileRow {
            name,
            bytes,
            sha256,
            mime,
        });
    }
    Ok(out)
}

pub fn files_tsv_map(rows: &[FileRow]) -> BTreeMap<String, FileRow> {
    rows.iter().map(|r| (r.name.clone(), r.clone())).collect()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("{:x}", h.finalize()))
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    format!("{:x}", h.finalize())
}

/// Closest ancestor (at or under `root`) that contains `album.yaml`.
pub fn album_dir_of(file: &Path, root: &Path) -> PathBuf {
    let mut dir = file.parent().unwrap_or(file);
    loop {
        if dir.join("album.yaml").is_file() || dir == root {
            return dir.to_path_buf();
        }
        match dir.parent() {
            Some(p) if p.starts_with(root) => dir = p,
            _ => return file.parent().unwrap_or(file).to_path_buf(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip_meta_and_inbox() {
        assert!(skip_dir("_meta"));
        assert!(skip_dir("_inbox"));
        assert!(skip_dir("_work"));
        assert!(skip_dir(".git"));
        assert!(skip_dir("@Recycle"));
        assert!(skip_dir("#recycle"));
        assert!(skip_dir("$RECYCLE.BIN"));
        assert!(skip_dir("Recycled"));
        assert!(!skip_dir("Brian Eno"));
        assert!(!skip_dir("Music"));
    }

    #[test]
    fn format_filter() {
        assert!(format_matches(Path::new("a.flac"), "all"));
        assert!(format_matches(Path::new("a.flac"), "flac"));
        assert!(!format_matches(Path::new("a.mp3"), "flac"));
        assert!(format_matches(Path::new("a.mp3"), "lossy"));
        assert!(!format_matches(Path::new("a.flac"), "lossy"));
    }

    #[test]
    fn multi_disc_flat_names() {
        assert_eq!(
            disc_track_from_name("1-01 - Immigrant Song.flac"),
            (Some(1), Some(1))
        );
        assert_eq!(
            disc_track_from_name("2-01 - Kashmir.flac"),
            (Some(2), Some(1))
        );
        assert_eq!(disc_track_from_name("01 - Title.mp3"), (None, Some(1)));
        assert_eq!(disc_track_from_name("Walkin'.flac"), (None, None));
    }

    #[test]
    fn album_id_is_stable_uuid5() {
        let a = album_id_for("nas-media-music", "miles-davis-all-stars-walkin-1957");
        let b = album_id_for("nas-media-music", "miles-davis-all-stars-walkin-1957");
        assert_eq!(a, b);
        assert_eq!(a.len(), 36);
        // Different library or slug → different id.
        assert_ne!(
            a,
            album_id_for("other-lib", "miles-davis-all-stars-walkin-1957")
        );
    }
}
