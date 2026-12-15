// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Librarian music-archive schema v1.1: `library.yaml`, `album.yaml`, `files.tsv`.
//! Identity is `library.yaml` `id` and `album.yaml` `album_id`, never a host or mount path.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

/// Directories the scanner must not walk: snapshot, inbox, staging, recycle bins, and common junk.
pub fn skip_dir(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() {
        return false;
    }
    let lower = n.to_ascii_lowercase();
    // Folders whose name starts with '_' (_series, _collections, _Staging, …) are never items.
    // Their art is read through collection/series sidecars, not by walking them as albums.
    n.starts_with('_')
        || lower == "@recently-snapshot"
        || lower == "music_in"
        || n.starts_with('.')
        || matches!(
            lower.as_str(),
            "@recycle" | "#recycle" | "recycle.bin" | "$recycle.bin" | "recycled" | "recycler"
        )
}

/// True when a path has a `_Staging` component (intake next to the filed Music folder).
pub fn path_has_staging(path: &Path) -> bool {
    path.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("_staging"))
    })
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
            if (1..=99).contains(&disc) && (1..=999).contains(&no) {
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
    /// Librarian grouping key (CURIE): mb:release-group:, discogs:master:, discogs:release:, or identity:group:.
    #[serde(default)]
    pub album_group: String,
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
        let cols: Vec<&str> = line.split('\u{09}').collect();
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

/// One row of `_meta/albums.tsv`. Column order may grow; we key by header names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlbumTsvRow {
    pub mb_release: String,
    pub album_group: String,
    pub album_id: String,
    pub id: String,
    pub path: String,
    pub edition: String,
    pub format: String,
    pub album_artist: String,
    pub title: String,
    pub original_year: String,
}

pub fn load_albums_tsv(path: &Path) -> Result<Vec<AlbumTsvRow>, String> {
    let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_albums_tsv(&t).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn parse_albums_tsv(t: &str) -> Result<Vec<AlbumTsvRow>, String> {
    let mut lines = t.lines();
    let header = lines
        .next()
        .ok_or_else(|| "albums.tsv is empty".to_string())?;
    let cols: Vec<&str> = header.split('\u{09}').collect();
    let idx = |name: &str| cols.iter().position(|c| *c == name);
    let i_mb = idx("mb_release");
    let i_group = idx("album_group");
    let i_album = idx("album_id");
    let i_id = idx("id");
    let i_path = idx("path");
    let i_ed = idx("edition");
    let i_fmt = idx("format");
    let i_aa = idx("album_artist");
    let i_title = idx("title");
    let i_year = idx("original_year");
    if i_album.is_none() && i_group.is_none() {
        return Err("albums.tsv is missing album_id and album_group columns".into());
    }
    let cell = |cols: &[&str], i: Option<usize>| -> String {
        i.and_then(|i| cols.get(i).copied())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let mut rows = Vec::new();
    for line in lines {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let c: Vec<&str> = line.split('\u{09}').collect();
        rows.push(AlbumTsvRow {
            mb_release: cell(&c, i_mb),
            album_group: cell(&c, i_group),
            album_id: cell(&c, i_album),
            id: cell(&c, i_id),
            path: cell(&c, i_path),
            edition: cell(&c, i_ed),
            format: cell(&c, i_fmt),
            album_artist: cell(&c, i_aa),
            title: cell(&c, i_title),
            original_year: cell(&c, i_year),
        });
    }
    Ok(rows)
}

/// Locate `_meta/albums.tsv` under a library walk root (the Music folder) or its parent share.
pub fn find_albums_tsv(root: &Path) -> Option<std::path::PathBuf> {
    let cands = [
        root.join("_meta/albums.tsv"),
        root.join("Music/_meta/albums.tsv"),
        root.parent()
            .map(|p| p.join("_meta/albums.tsv"))
            .unwrap_or_default(),
        root.parent()
            .map(|p| p.join("Music/_meta/albums.tsv"))
            .unwrap_or_default(),
    ];
    cands
        .into_iter()
        .find(|p| !p.as_os_str().is_empty() && p.is_file())
}

/// Modification time (Unix seconds) of the library catalog (`_meta/albums.tsv`) under a
/// walk root, or 0 when there is none. The catalog is rewritten when the librarian publishes
/// a filing run, so a change means the shelf has new albums and the index is stale.
pub fn catalog_stamp(root: &Path) -> i64 {
    find_albums_tsv(root)
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|md| md.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Watches a catalog stamp and says when a rescan is due: once the stamp has changed from
/// the one last scanned and then held still for one more check, so a catalog that is still
/// being written does not start a scan mid-publish.
#[derive(Debug, Default)]
pub struct CatalogWatch {
    scanned: i64,
    seen: i64,
}

impl CatalogWatch {
    /// Record the stamp the running or finished scan used.
    pub fn mark_scanned(&mut self, stamp: i64) {
        self.scanned = stamp;
        self.seen = stamp;
    }
    /// Feed the current stamp; true when a rescan should start now.
    pub fn check(&mut self, stamp: i64) -> bool {
        if stamp == 0 || stamp == self.scanned {
            self.seen = stamp;
            return false;
        }
        if stamp == self.seen {
            self.scanned = stamp;
            return true;
        }
        self.seen = stamp;
        false
    }
}

/// Index catalog rows by album_id and by a few path shapes so a holding can find its group.
#[derive(Clone, Debug, Default)]
pub struct AlbumCatalog {
    pub by_album_id: BTreeMap<String, AlbumTsvRow>,
    pub by_path: BTreeMap<String, AlbumTsvRow>,
}

impl AlbumCatalog {
    pub fn from_rows(rows: Vec<AlbumTsvRow>) -> AlbumCatalog {
        let mut c = AlbumCatalog::default();
        for r in rows {
            if !r.path.is_empty() {
                let n = normalize_tsv_path(&r.path);
                c.by_path.insert(n.clone(), r.clone());
                if let Some(rest) = n.strip_prefix("music/") {
                    c.by_path
                        .entry(rest.to_string())
                        .or_insert_with(|| r.clone());
                }
            }
            if !r.album_id.is_empty() {
                c.by_album_id.insert(r.album_id.clone(), r);
            }
        }
        c
    }

    pub fn get_by_album_id(&self, id: &str) -> Option<&AlbumTsvRow> {
        self.by_album_id.get(id)
    }

    pub fn get_by_path(&self, path: &str) -> Option<&AlbumTsvRow> {
        let n = normalize_tsv_path(path);
        self.by_path.get(&n).or_else(|| {
            n.strip_prefix("music/")
                .and_then(|rest| self.by_path.get(rest))
        })
    }
}

fn normalize_tsv_path(path: &str) -> String {
    path.replace('\\', "/")
        .trim()
        .trim_start_matches("./")
        .trim_start_matches('/')
        .trim_end_matches('/')
        .to_string()
        .to_lowercase()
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
        assert!(skip_dir("_series"));
        assert!(skip_dir("_collections"));
        assert!(skip_dir("_Derived"));
        assert!(skip_dir("_inbox"));
        assert!(skip_dir("_work"));
        assert!(skip_dir("_Staging"));
        assert!(skip_dir("_staging"));
        assert!(skip_dir("Music_in"));
        assert!(skip_dir(".git"));
        assert!(skip_dir("@Recycle"));
        assert!(skip_dir("#recycle"));
        assert!(skip_dir("$RECYCLE.BIN"));
        assert!(skip_dir("Recycled"));
        assert!(!skip_dir("Brian Eno"));
        assert!(!skip_dir("Music"));
        assert!(path_has_staging(Path::new(
            "/mnt/net/nas-music/_Staging/Music"
        )));
        assert!(path_has_staging(Path::new("Music/_Staging/intake")));
        assert!(!path_has_staging(Path::new(
            "/mnt/net/nas-music/Music/Brian Eno"
        )));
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

    #[test]
    fn catalog_stamp_reads_albums_tsv_mtime() {
        let tmp = std::env::temp_dir().join(format!("tbase-catstamp-{}", std::process::id()));
        let meta = tmp.join("Music/_meta");
        std::fs::create_dir_all(&meta).unwrap();
        assert_eq!(catalog_stamp(&tmp.join("Music")), 0);
        std::fs::write(meta.join("albums.tsv"), "album_id\talbum_group\n").unwrap();
        assert!(catalog_stamp(&tmp.join("Music")) > 0);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn catalog_watch_waits_for_a_settled_change() {
        let mut w = CatalogWatch::default();
        w.mark_scanned(100);
        assert!(!w.check(100));
        assert!(!w.check(0));
        // New catalog appears: not yet, it may still be written.
        assert!(!w.check(200));
        assert!(!w.check(250));
        // Held still across two checks: rescan once, then quiet.
        assert!(w.check(250));
        assert!(!w.check(250));
    }
}
