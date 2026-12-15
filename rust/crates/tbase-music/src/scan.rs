// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The scanner: walk folder sources, read tags for new or changed files only (size + mtime),
//! drop vanished files, then rebuild releases, artists, takes, streams, art and search.
//! Files are only read. Runs on a low-priority thread in tbased; `ScanCtl::pause` lets the
//! caller hold the scan (for example while a recording is running).

use crate::art::{self, ArtCache};
use crate::index::Index;
use crate::librarian::{self, AlbumYaml, FileRow};
use crate::smb;
use crate::sources::SourceCfg;
use crate::tags::{self, Meta};
use crate::title::{self, split_edition, title_key, years_compatible};
use crate::{sort_key, stable_id};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Default)]
pub struct ScanCtl {
    pub pause: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    pub cancel: AtomicBool,
    pub files_seen: AtomicUsize,
    pub files_total: AtomicUsize,
    pub albums_found: AtomicUsize,
    pub errors: AtomicUsize,
    pub last_progress: AtomicU64,
    pub started: AtomicU64,
    pub phase: Mutex<String>,
    pub folder: Mutex<String>,
    pub source_id: Mutex<String>,
}

impl ScanCtl {
    fn wait(&self) {
        if let Some(p) = &self.pause {
            while p() && !self.cancel.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
    }
    fn touch(&self) {
        self.last_progress
            .store(crate::now_unix() as u64, Ordering::Relaxed);
    }
    fn set_phase(&self, s: &str) {
        if let Ok(mut p) = self.phase.lock() {
            *p = s.to_string();
        }
        self.touch();
    }
    fn set_source(&self, id: &str) {
        if let Ok(mut g) = self.source_id.lock() {
            *g = id.to_string();
        }
    }
    fn set_folder(&self, path: &Path, root: &Path) {
        let rel = path.strip_prefix(root).unwrap_or(path);
        let folder = rel
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(rel)
            .to_string_lossy()
            .into_owned();
        if let Ok(mut g) = self.folder.lock() {
            *g = folder;
        }
        self.touch();
    }
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct SourceReport {
    pub id: String,
    pub state: String, // ok | offline | error | disabled
    pub error: String,
    pub files: usize,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub unreadable: usize,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ScanReport {
    pub sources: Vec<SourceReport>,
    pub albums: i64,
    pub tracks: i64,
    pub takes: i64,
    pub streams: i64,
    pub art_made: usize,
    pub seconds: f64,
    #[serde(default)]
    pub title_merges: usize,
    #[serde(default)]
    pub title_skipped: Vec<String>,
}

const MAX_DEPTH: usize = 12;
const BATCH: usize = 100;

fn walk(
    dir: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    ctl: &ScanCtl,
    filter: &str,
    root: &Path,
) {
    if depth > MAX_DEPTH || ctl.cancel.load(Ordering::Relaxed) {
        return;
    }
    // Intake lives at share-root `_Staging` (and under Music if it appears there).
    // Never walk it, even when the configured root already sits inside it.
    if librarian::path_has_staging(dir) {
        return;
    }
    ctl.set_folder(dir, root);
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut ents: Vec<_> = rd.flatten().collect();
    ents.sort_by_key(|e| e.file_name());
    for e in ents {
        let name = e.file_name();
        let n = name.to_string_lossy();
        if librarian::skip_dir(&n) {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        // Do not follow symlinks (Music_in and other staging compat links, and
        // symlink loops). file_type() already reports the link itself, not the
        // target; this still matters when a filesystem presents a directory link
        // as both a symlink and a directory.
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            walk(&p, depth + 1, out, ctl, filter, root);
        } else if ft.is_file() && tags::is_audio(&p) && librarian::format_matches(&p, filter) {
            out.push(p);
            ctl.files_total.fetch_add(1, Ordering::Relaxed);
            ctl.touch();
        }
    }
}

fn mtime_of(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn record_issue(
    db: &rusqlite::Connection,
    ctl: &ScanCtl,
    kind: &str,
    album_id: &str,
    sha256: &str,
    path: &str,
    detail: &str,
) -> Result<(), String> {
    ctl.errors.fetch_add(1, Ordering::Relaxed);
    db.execute(
        "INSERT INTO temp.scan_issue_new(kind, album_id, sha256, path, detail, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![kind, album_id, sha256, path, detail, crate::now_unix()],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Replace the stored scan issues with this scan's, only when the set changed.
fn replace_issues_if_changed(db: &rusqlite::Connection) -> Result<(), String> {
    let es = |x: rusqlite::Error| x.to_string();
    let cols = "kind, album_id, sha256, path, detail";
    let differ: i64 = db
        .query_row(
            &format!(
                "SELECT EXISTS(SELECT {cols} FROM scan_issue EXCEPT SELECT {cols} FROM temp.scan_issue_new)
                     OR EXISTS(SELECT {cols} FROM temp.scan_issue_new EXCEPT SELECT {cols} FROM scan_issue)"
            ),
            [],
            |r| r.get(0),
        )
        .map_err(es)?;
    if differ != 0 {
        let tx = db.unchecked_transaction().map_err(es)?;
        tx.execute_batch(&format!(
            "DELETE FROM scan_issue;
             INSERT INTO scan_issue({cols}, at) SELECT {cols}, at FROM temp.scan_issue_new;"
        ))
        .map_err(es)?;
        tx.commit().map_err(es)?;
    }
    db.execute_batch("DROP TABLE IF EXISTS temp.scan_issue_new;")
        .map_err(es)
}

fn fp_add(h: &mut Sha256, s: &str) {
    h.update(s.as_bytes());
    h.update([0u8]);
}

/// Bump when the derived tables change shape, so the next scan rewrites them once.
const REBUILD_FP_VERSION: &str = "rebuild-fp-1";

/// Scan every source and rebuild the derived tables.
pub fn scan(
    ix: &Index,
    sources: &[SourceCfg],
    cache: &ArtCache,
    ctl: &ScanCtl,
) -> Result<ScanReport, String> {
    let t0 = std::time::Instant::now();
    if ctl.started.load(Ordering::Relaxed) == 0 {
        ctl.started
            .store(crate::now_unix() as u64, Ordering::Relaxed);
    }
    ctl.touch();
    let mut rep = ScanReport::default();
    let db = &ix.db;
    let es = |x: rusqlite::Error| x.to_string();
    // Issues found by this scan collect in a memory table and replace the stored list only
    // when they differ, so an unchanged library is not rewritten (SD card wear).
    db.execute_batch(
        "PRAGMA temp_store = MEMORY;
         DROP TABLE IF EXISTS temp.scan_issue_new;
         CREATE TEMP TABLE scan_issue_new(kind TEXT NOT NULL, album_id TEXT NOT NULL DEFAULT '',
           sha256 TEXT NOT NULL DEFAULT '', path TEXT NOT NULL DEFAULT '',
           detail TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL);",
    )
    .map_err(es)?;

    // Forget sources that were removed from the config.
    let ids: HashSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
    let known: Vec<String> = {
        let mut st = db.prepare("SELECT id FROM source").map_err(es)?;
        let v = st
            .query_map([], |r| r.get(0))
            .map_err(es)?
            .flatten()
            .collect();
        v
    };
    for k in known.iter().filter(|k| !ids.contains(k.as_str())) {
        db.execute("DELETE FROM holding WHERE source_id = ?1", [k])
            .map_err(es)?;
        db.execute("DELETE FROM source WHERE id = ?1", [k])
            .map_err(es)?;
    }

    for src in sources {
        let mut sr = SourceReport {
            id: src.id.clone(),
            ..Default::default()
        };
        db.execute(
            "INSERT INTO source(id, kind, path, collection, read_only, name) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET kind = ?2, path = ?3, collection = ?4, read_only = ?5, name = ?6
             WHERE kind IS NOT ?2 OR path IS NOT ?3 OR collection IS NOT ?4 OR read_only IS NOT ?5 OR name IS NOT ?6",
            params![src.id, src.kind, src.path, src.collection, src.read_only as i64, src.name],
        )
        .map_err(es)?;
        ctl.set_source(&src.id);
        // Walk the library folder, not the whole share, when prefixpath was not applied.
        let mut root = src.library_root();
        let mut skip_walk = false;
        if src.enabled && src.kind == "smb" {
            if !smb::credentials_exist(&src.id) {
                sr.state = "offline".into();
                sr.error = format!(
                    "no credentials file {} (waiting for the read-only account; credentials are never stored in sources.toml)",
                    smb::credentials_path(&src.id).display()
                );
                skip_walk = true;
            } else {
                match smb::try_mount_ex(&src.id, &src.host, &src.share, &src.subpath) {
                    Ok(p) => root = crate::sources::library_root_at(&p, &src.subpath),
                    Err(e) => {
                        sr.state = if src.optional {
                            "offline".into()
                        } else {
                            "error".into()
                        };
                        sr.error = e;
                        skip_walk = true;
                    }
                }
            }
        }
        if !src.enabled {
            sr.state = "disabled".into();
        } else if skip_walk {
            // Keep holdings from the last successful index (remote-offline).
        } else if src.kind == "urls" {
            sr.state = if root.exists() {
                "ok".into()
            } else {
                "offline".into()
            };
            sr.files = std::fs::read_to_string(&root)
                .map(|t| crate::m3u::parse(&t).len())
                .unwrap_or(0);
        } else if !root.is_dir() {
            // Offline drive: keep what we knew, so the library survives an unplugged SSD
            // until the next scan with it attached. Holdings stay; they are marked offline.
            sr.state = if src.optional {
                "offline".into()
            } else {
                "error".into()
            };
            if !src.optional {
                sr.error = format!("{} is not a folder", root.display());
            }
        } else {
            let lib = librarian::detect_library_root(&root);
            let catalog = librarian::find_albums_tsv(&root)
                .and_then(|p| librarian::load_albums_tsv(&p).ok())
                .map(librarian::AlbumCatalog::from_rows)
                .unwrap_or_default();
            if src.kind == "library" && lib.is_none() {
                sr.state = if src.optional {
                    "offline".into()
                } else {
                    "error".into()
                };
                sr.error = format!("{} has no library.yaml", root.display());
            } else {
                if let Some(ref lib) = lib {
                    db.execute(
                        "UPDATE source SET library_id = ?2, role = ?3, name = CASE WHEN name = '' OR name = id THEN ?4 ELSE name END
                         WHERE id = ?1 AND (library_id IS NOT ?2 OR role IS NOT ?3 OR ((name = '' OR name = id) AND name IS NOT ?4))",
                        params![src.id, lib.id, lib.role, lib.title],
                    )
                    .map_err(es)?;
                }
                ctl.set_phase(&format!("listing {}", src.id));
                let mut files = vec![];
                walk(&root, 0, &mut files, ctl, &src.format, &root);
                sr.files = files.len();
                ctl.set_phase(&format!("reading {}", src.id));
                let prev: HashMap<String, (i64, i64, i64, String)> = {
                    let mut st = db.prepare("SELECT path, size, mtime, id, COALESCE(sha256,'') FROM holding WHERE source_id = ?1").map_err(es)?;
                    let v = st
                        .query_map([&src.id], |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                (r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, String>(4)?),
                            ))
                        })
                        .map_err(es)?
                        .flatten()
                        .collect();
                    v
                };
                // album.yaml / files.tsv, loaded once per album folder.
                let mut sidecars: HashMap<PathBuf, (Option<AlbumYaml>, HashMap<String, FileRow>)> =
                    HashMap::new();
                let mut cover_checked: HashSet<PathBuf> = HashSet::new();
                let mut albums_seen: HashSet<PathBuf> = HashSet::new();
                let load_side = |dir: &Path,
                                 sidecars: &mut HashMap<
                    PathBuf,
                    (Option<AlbumYaml>, HashMap<String, FileRow>),
                >| {
                    if !sidecars.contains_key(dir) {
                        let album = librarian::load_album_yaml(&dir.join("album.yaml")).ok();
                        let mut map = HashMap::new();
                        let tsv = dir.join("files.tsv");
                        if tsv.is_file() {
                            if let Ok(rows) = librarian::load_files_tsv(&tsv) {
                                for r in rows {
                                    map.insert(r.name.clone(), r);
                                }
                            }
                        }
                        sidecars.insert(dir.to_path_buf(), (album, map));
                    }
                };
                let mut seen = HashSet::new();
                let _ = db.execute(
                    "UPDATE source SET state = 'scanning' WHERE id = ?1 AND state IS NOT 'scanning'",
                    params![src.id],
                );
                for chunk in files.chunks(BATCH) {
                    ctl.wait();
                    if ctl.cancel.load(Ordering::Relaxed) {
                        return Err("scan cancelled".into());
                    }
                    // Read tags outside the write transaction.
                    let mut work = vec![];
                    for p in chunk {
                        let ps = p.to_string_lossy().to_string();
                        seen.insert(ps.clone());
                        ctl.files_seen.fetch_add(1, Ordering::Relaxed);
                        ctl.set_folder(p, &root);
                        let Ok(md) = std::fs::metadata(p) else {
                            continue;
                        };
                        let (size, mtime) = (md.len() as i64, mtime_of(&md));
                        let adir = librarian::album_dir_of(p, &root);
                        if albums_seen.insert(adir.clone()) {
                            ctl.albums_found.fetch_add(1, Ordering::Relaxed);
                        }
                        load_side(&adir, &mut sidecars);
                        let (album, tsv) = sidecars
                            .get(&adir)
                            .cloned()
                            .unwrap_or((None, HashMap::new()));
                        let fname = p
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let row = tsv.get(&fname);
                        let tsv_sha = row.map(|r| r.sha256.clone()).unwrap_or_default();
                        let tsv_bytes = row.map(|r| r.bytes as i64);
                        let library_id = album
                            .as_ref()
                            .map(|a| a.root.clone())
                            .filter(|s| !s.is_empty())
                            .or_else(|| lib.as_ref().map(|l| l.id.clone()))
                            .unwrap_or_default();
                        let mut album_id = album
                            .as_ref()
                            .map(|a| librarian::resolve_album_id(a, &library_id))
                            .unwrap_or_default();
                        if !album_id.is_empty() {
                            album_id = ix.identity.resolve_album_id(&album_id).to_string();
                        }
                        if album_id.is_empty() {
                            if let Some(id) =
                                ix.identity.lookup_path(&ps, Some(&root)).or_else(|| {
                                    ix.identity
                                        .lookup_path(&adir.to_string_lossy(), Some(&root))
                                })
                            {
                                album_id = id;
                            }
                        }
                        if let (Some(want), true) = (tsv_bytes, tsv_bytes != Some(size)) {
                            record_issue(
                                db,
                                ctl,
                                "checksum_mismatch",
                                &album_id,
                                &tsv_sha,
                                &ps,
                                &format!("files.tsv bytes {want}, file is {size}"),
                            )?;
                        }
                        if !cover_checked.contains(&adir) {
                            cover_checked.insert(adir.clone());
                            if let Some(ref a) = album {
                                let cover = adir.join(if a.music.cover.file.is_empty() {
                                    "cover.jpg".into()
                                } else {
                                    a.music.cover.file.clone()
                                });
                                if !cover.is_file() && art::folder_image(&adir).is_none() {
                                    record_issue(
                                        db,
                                        ctl,
                                        "missing_cover",
                                        &album_id,
                                        "",
                                        &adir.join("cover.jpg").display().to_string(),
                                        "no cover file",
                                    )?;
                                } else if let Some(px) =
                                    a.music.cover.source_px.iter().copied().min()
                                {
                                    if px < 1000 {
                                        record_issue(
                                            db,
                                            ctl,
                                            "lowres_cover",
                                            &album_id,
                                            "",
                                            &cover.display().to_string(),
                                            &format!("{px} px"),
                                        )?;
                                    }
                                }
                            }
                        }
                        let sha_same = !tsv_sha.is_empty()
                            && prev.get(&ps).map(|v| v.3.as_str()) == Some(tsv_sha.as_str())
                            && prev.get(&ps).map(|v| v.0) == Some(size);
                        let mtime_same = prev.get(&ps).map(|v| (v.0, v.1)) == Some((size, mtime));
                        if sha_same || (tsv_sha.is_empty() && mtime_same) {
                            // Incremental: sha256 from files.tsv (or size+mtime) matches. Keep meta.
                            if !album_id.is_empty() || !tsv_sha.is_empty() {
                                db.execute(
                                "UPDATE holding SET album_id = CASE WHEN ?2 != '' THEN ?2 ELSE album_id END, sha256 = CASE WHEN ?3 != '' THEN ?3 ELSE sha256 END
                                 WHERE path = ?1 AND ((?2 != '' AND album_id IS NOT ?2) OR (?3 != '' AND sha256 IS NOT ?3))",
                                params![ps, album_id, tsv_sha],
                            )
                            .map_err(es)?;
                            }
                            continue;
                        }
                        match prev.get(&ps) {
                            Some(_) => sr.changed += 1,
                            None => sr.added += 1,
                        }
                        let (mut meta, err) = match tags::read(p) {
                            Ok(m) => (m, String::new()),
                            Err(x) => (Meta::default(), x),
                        };
                        if !err.is_empty() {
                            sr.unreadable += 1;
                            record_issue(db, ctl, "undecodable", &album_id, &tsv_sha, &ps, &err)?;
                        }
                        tags::apply_fallbacks(&mut meta, p);
                        if let Some(ref a) = album {
                            meta.catalog_album_id = album_id.clone();
                            if meta.album.is_empty() {
                                meta.album = crate::display::tag(&a.title);
                            }
                            if meta.album_artist.is_empty() {
                                meta.album_artist = crate::display::tag(&a.music.album_artist);
                            }
                            if meta.year == 0 {
                                meta.year = if a.music.original_year > 0 {
                                    a.music.original_year
                                } else {
                                    a.music.year
                                };
                            }
                            if meta.mb_release.is_empty() {
                                meta.mb_release = a.music.ids.mb_release.clone();
                            }
                            if meta.mb_release_group.is_empty() {
                                meta.mb_release_group = a.music.ids.mb_release_group.clone();
                            }
                            if meta.album_group.is_empty() {
                                meta.album_group = a.music.ids.album_group.clone();
                            }
                            if meta.catalog_edition.is_empty() {
                                meta.catalog_edition = a.music.edition.clone();
                            }
                            if let Some(tr) = a.music.tracks.iter().find(|tr| tr.path == fname) {
                                if meta.disc == 0 {
                                    meta.disc = tr.disc;
                                }
                                if meta.track == 0 {
                                    meta.track = tr.no;
                                }
                                if meta.title.is_empty() {
                                    meta.title = crate::display::tag(&tr.title);
                                }
                                if meta.artist.is_empty() {
                                    meta.artist = crate::display::tag(&tr.artist);
                                }
                                if meta.mb_recording.is_empty() {
                                    meta.mb_recording = tr.mb_recording.clone();
                                }
                                if meta.mb_track.is_empty() {
                                    meta.mb_track = tr.mb_release_track.clone();
                                }
                                if meta.isrc.is_empty() {
                                    meta.isrc = tr.isrc.clone();
                                }
                            }
                            let yaml_title = a.title.replace(['’', 'ʻ'], "'");
                            let tag_title = meta.album.replace(['’', 'ʻ'], "'");
                            if !yaml_title.is_empty()
                                && !tag_title.is_empty()
                                && yaml_title.to_lowercase() != tag_title.to_lowercase()
                            {
                                record_issue(
                                    db,
                                    ctl,
                                    "tag_mismatch",
                                    &album_id,
                                    &tsv_sha,
                                    &ps,
                                    &format!(
                                        "album.yaml title {yaml_title:?} vs tag {tag_title:?}"
                                    ),
                                )?;
                            }
                        }
                        fill_album_group(
                            &mut meta,
                            &mut album_id,
                            &ps,
                            &adir,
                            &root,
                            &ix.identity,
                            &catalog,
                        );
                        work.push((ps, size, mtime, meta, err, tsv_sha, album_id));
                    }
                    if !work.is_empty() {
                        let tx = db.unchecked_transaction().map_err(es)?;
                        for (ps, size, mtime, m, err, sha, album_id) in work {
                            let js = serde_json::to_string(&m).unwrap_or_else(|_| "{}".into());
                            tx.execute(
                        "INSERT INTO holding(source_id, collection, path, size, mtime, codec, sample_rate, bit_depth, channels, bitrate, duration, meta, error, sha256, album_id)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                         ON CONFLICT(path) DO UPDATE SET source_id = ?1, collection = ?2, size = ?4, mtime = ?5, codec = ?6, sample_rate = ?7,
                           bit_depth = ?8, channels = ?9, bitrate = ?10, duration = ?11, meta = ?12, error = ?13,
                           sha256 = CASE WHEN ?14 != '' THEN ?14 ELSE holding.sha256 END,
                           album_id = CASE WHEN ?15 != '' THEN ?15 ELSE holding.album_id END",
                        params![src.id, src.collection, ps, size, mtime, m.codec, m.sample_rate, m.bit_depth, m.channels, m.bitrate, m.duration, js, err, sha, album_id],
                    )
                    .map_err(es)?;
                        }
                        tx.commit().map_err(es)?;
                    }
                }
                let gone: Vec<i64> = prev
                    .iter()
                    .filter(|(p, _)| !seen.contains(*p))
                    .map(|(_, v)| v.2)
                    .collect();
                sr.removed = gone.len();
                let tx = db.unchecked_transaction().map_err(es)?;
                for id in gone {
                    tx.execute("DELETE FROM holding WHERE id = ?1", [id])
                        .map_err(es)?;
                }
                tx.execute(
                    "UPDATE holding SET collection = ?2 WHERE source_id = ?1 AND collection IS NOT ?2",
                    params![src.id, src.collection],
                )
                .map_err(es)?;
                tx.commit().map_err(es)?;
                sr.state = "ok".into();
            } // library.yaml present, or folder / detected library
        }
        db.execute(
            "UPDATE source SET state = ?2, error = ?3, last_scan = ?4, files = ?5 WHERE id = ?1",
            params![
                src.id,
                sr.state,
                sr.error,
                crate::now_unix(),
                sr.files as i64
            ],
        )
        .map_err(es)?;
        rep.sources.push(sr);
    }

    ctl.set_phase("building library");
    let rb = rebuild(ix, sources, cache, ctl)?;
    rep.art_made = rb.art_made;
    rep.title_merges = rb.title_merges;
    rep.title_skipped = rb.title_skipped;
    {
        let mut st = db
            .prepare("SELECT sha256 FROM holding WHERE sha256 IS NOT NULL AND sha256 != '' GROUP BY sha256 HAVING COUNT(DISTINCT CASE WHEN album_id = '' THEN path ELSE album_id END) > 1")
            .map_err(es)?;
        let dups: Vec<String> = st
            .query_map([], |r| r.get(0))
            .map_err(es)?
            .flatten()
            .collect();
        drop(st);
        for sha in dups {
            record_issue(
                db,
                ctl,
                "duplicate_sha256",
                "",
                &sha,
                "",
                "same sha256 in more than one album",
            )?;
        }
    }
    replace_issues_if_changed(db)?;
    let st = ix.stats()?;
    rep.albums = st.albums;
    rep.tracks = st.tracks;
    rep.takes = st.takes;
    rep.streams = st.streams;
    rep.seconds = t0.elapsed().as_secs_f64();
    ctl.set_phase("idle");
    Ok(rep)
}

struct H {
    id: i64,
    source_id: String,
    collection: String,
    path: String,
    size: i64,
    mtime: i64,
    meta: Meta,
    sha256: String,
    album_id: String,
    cached: i64,
}

#[derive(Clone, Default)]
struct Rel {
    title: String,
    artists: Vec<String>,
    album_artist: String,
    mbid: String,
    rg_mbid: String,
    mb_artist: String,
    dir: String,
    source_id: String,
    collection: String,
    tracks: Vec<usize>,
    catalog_album_id: String,
    match_kind: String,
    edition: String,
    album_group: String,
    group_id: i64,
}

fn art_key(parts: &[&str]) -> String {
    format!("{:016x}", stable_id(parts) as u64)
}

/// The take card written by the recorder next to each take.
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Card {
    id: String,
    created: String,
    created_unix: i64,
    duration_s: f64,
    source: String,
    scene: String,
    role: String,
    filed: bool,
    rights: String,
}

/// When the same track exists as more than one holding (local cache + remote, or two libraries),
/// keep one track row: a local existing file first, then a playable remote, then any.
fn preferred_track_indexes(hs: &[H], idxs: &[usize], sources: &[SourceCfg]) -> Vec<usize> {
    let kind_of = |source_id: &str| -> String {
        sources
            .iter()
            .find(|s| s.id == source_id)
            .map(|s| s.kind.clone())
            .unwrap_or_default()
    };
    let score = |i: usize| -> i32 {
        let h = &hs[i];
        let exists = Path::new(&h.path).is_file();
        let kind = kind_of(&h.source_id);
        let remote = kind == "smb" && h.cached == 0;
        let mut s = 0;
        if exists {
            s += 100;
        }
        if !remote {
            s += 20;
        }
        if h.cached != 0 {
            s += 10;
        }
        s
    };
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for &i in idxs {
        let h = &hs[i];
        // Track identity is the position on this edition (disc+no+title), not the
        // file hash and not a MusicBrainz recording id on its own. Catalog copies
        // often carry a recording id; local rips of the same edition often do not.
        // Keying on the id first left those copies as duplicate tracks.
        // A missing disc tag (0) is treated as disc 1. Track 0 (untagged) falls
        // through to title so unnumbered files are not collapsed together.
        let disc = if h.meta.disc == 0 { 1 } else { h.meta.disc };
        let title = crate::title::fold_key(&h.meta.title);
        let key = if h.meta.track != 0 {
            format!("tn:{}:{}:{}", disc, h.meta.track, title)
        } else if !h.meta.mb_recording.is_empty() {
            format!("mb:{}", h.meta.mb_recording)
        } else if !title.is_empty() {
            format!("title:{}:{}", disc, title)
        } else if !h.sha256.is_empty() {
            format!("sha:{}", h.sha256)
        } else {
            format!("path:{}", h.path)
        };
        groups.entry(key).or_default().push(i);
    }
    let mut out = vec![];
    for mut g in groups.into_values() {
        g.sort_by_key(|&i| std::cmp::Reverse(score(i)));
        out.push(g[0]);
    }
    out.sort_by_key(|&i| (hs[i].meta.disc, hs[i].meta.track, hs[i].path.clone()));
    out
}

struct Rebuild {
    art_made: usize,
    title_merges: usize,
    title_skipped: Vec<String>,
}

fn rebuild(
    ix: &Index,
    sources: &[SourceCfg],
    cache: &ArtCache,
    ctl: &ScanCtl,
) -> Result<Rebuild, String> {
    let db = &ix.db;
    let es = |x: rusqlite::Error| x.to_string();
    let hs: Vec<H> = {
        let catalog = load_source_catalogs(sources);
        let mut st = db.prepare("SELECT id, source_id, collection, path, size, mtime, meta, COALESCE(sha256,''), COALESCE(album_id,''), COALESCE(cached,0) FROM holding ORDER BY path").map_err(es)?;
        let v = st
            .query_map([], |r| {
                let js: String = r.get(6)?;
                let mut meta: Meta = serde_json::from_str(&js).unwrap_or_default();
                // Names stored by an earlier build are cleaned here too, so an ordinary scan
                // re-cleans them without re-reading unchanged files (tbase_music::display).
                let source_id: String = r.get(1)?;
                let path: String = r.get(3)?;
                for v in [
                    &mut meta.title,
                    &mut meta.artist,
                    &mut meta.album,
                    &mut meta.album_artist,
                    &mut meta.genre,
                ] {
                    *v = crate::display::tag(v);
                }
                // A dropped name gets the usual folder or file-name fallback, as on a fresh read.
                if meta.title.is_empty() || meta.album.is_empty() {
                    tags::apply_fallbacks(&mut meta, Path::new(&path));
                }
                let mut album_id: String = r.get(8)?;
                if meta.catalog_album_id.is_empty() {
                    meta.catalog_album_id = album_id.clone();
                }
                let src_root = sources
                    .iter()
                    .find(|s| s.id == source_id)
                    .map(|s| s.library_root());
                let root_ref = src_root.as_deref();
                let adir = Path::new(&path)
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| Path::new(&path).to_path_buf());
                fill_album_group(
                    &mut meta,
                    &mut album_id,
                    &path,
                    &adir,
                    root_ref.unwrap_or(Path::new("")),
                    &ix.identity,
                    &catalog,
                );
                Ok(H {
                    id: r.get(0)?,
                    source_id,
                    collection: r.get(2)?,
                    path,
                    size: r.get(4)?,
                    mtime: r.get(5)?,
                    meta,
                    sha256: r.get(7)?,
                    album_id,
                    cached: r.get(9)?,
                })
            })
            .map_err(es)?
            .collect::<Result<_, _>>()
            .map_err(es)?;
        v
    };
    let added: HashMap<i64, i64> = {
        let mut st = db.prepare("SELECT id, added FROM release").map_err(es)?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(es)?
            .flatten()
            .collect();
        v
    };

    // Group music holdings into releases.
    let mut rels: BTreeMap<String, Rel> = BTreeMap::new();
    let mut takes = vec![];
    for (i, h) in hs.iter().enumerate() {
        if h.collection == "recordings" {
            takes.push(i);
            continue;
        }
        let m = &h.meta;
        let dir = Path::new(&h.path)
            .parent()
            .map(|d| d.to_string_lossy().to_string())
            .unwrap_or_default();
        let catalog = if !m.catalog_album_id.is_empty() {
            m.catalog_album_id.clone()
        } else {
            h.album_id.clone()
        };
        let key = if !catalog.is_empty() {
            format!("id:{catalog}")
        } else if !m.mb_release.is_empty() {
            format!("mb:{}", m.mb_release)
        } else if !m.album_artist.is_empty() {
            format!(
                "aa:{}\u{1f}{}",
                m.album.to_lowercase(),
                m.album_artist.to_lowercase()
            )
        } else {
            format!("dir:{}\u{1f}{}", m.album.to_lowercase(), dir)
        };
        let kind0 = if !catalog.is_empty() {
            "catalog"
        } else if !m.mb_release.is_empty() {
            "mbid"
        } else {
            ""
        };
        let r = rels.entry(key).or_insert_with(|| Rel {
            title: m.album.clone(),
            dir: dir.clone(),
            source_id: h.source_id.clone(),
            collection: h.collection.clone(),
            catalog_album_id: catalog.clone(),
            match_kind: kind0.into(),
            album_group: m.album_group.clone(),
            edition: if !m.catalog_edition.is_empty() {
                m.catalog_edition.clone()
            } else {
                split_edition(&m.album).1
            },
            ..Default::default()
        });
        if r.catalog_album_id.is_empty() && !catalog.is_empty() {
            r.catalog_album_id = catalog;
        }
        if r.album_group.is_empty() && !m.album_group.is_empty() {
            r.album_group = m.album_group.clone();
        }
        if r.edition.is_empty() && !m.catalog_edition.is_empty() {
            r.edition = m.catalog_edition.clone();
        }
        if r.album_artist.is_empty() && !m.album_artist.is_empty() {
            r.album_artist = m.album_artist.clone();
        }
        if r.mbid.is_empty() {
            r.mbid = m.mb_release.clone();
            r.rg_mbid = m.mb_release_group.clone();
        }
        if r.mb_artist.is_empty() {
            r.mb_artist = if m.mb_album_artist.is_empty() {
                m.mb_artist.clone()
            } else {
                m.mb_album_artist.clone()
            };
        }
        r.artists.push(if m.artist.is_empty() {
            m.album_artist.clone()
        } else {
            m.artist.clone()
        });
        r.tracks.push(i);
    }

    // Artists, by case-folded name.
    let mut artists: HashMap<i64, (String, String)> = HashMap::new();
    let artist_id = |name: &str, mbid: &str, artists: &mut HashMap<i64, (String, String)>| -> i64 {
        let id = stable_id(&["artist", &name.to_lowercase()]);
        let e = artists
            .entry(id)
            .or_insert_with(|| (name.to_string(), String::new()));
        if e.1.is_empty() && !mbid.is_empty() {
            e.1 = mbid.to_string();
        }
        id
    };

    let mut art_made = 0;
    struct RelRow {
        id: i64,
        r: Rel,
        artist_id: i64,
        year: i64,
        genre: String,
        art: String,
        art_source: String,
        duration: f64,
        format: String,
    }
    let rel_artist_of = |r: &Rel| -> String {
        let uniq: HashSet<&String> = r.artists.iter().collect();
        if !r.album_artist.is_empty() {
            r.album_artist.clone()
        } else if uniq.len() == 1 {
            r.artists[0].clone()
        } else {
            "Various Artists".into()
        }
    };
    // Groups that end up with the same release id (same title and artist in two folders,
    // e.g. "Disc 1" and "Disc 2" without an album-artist tag) are one release.
    let mut merged: BTreeMap<i64, Rel> = BTreeMap::new();
    for (_, r) in rels {
        let ra = rel_artist_of(&r);
        let id = if !r.catalog_album_id.is_empty() {
            stable_id(&["release-id", &r.catalog_album_id])
        } else if r.mbid.is_empty() {
            // Directory is part of the id so two folders are not silently fused here.
            // merge_by_title then joins the same album (disc folders, or a local + NAS copy)
            // after folding editions and applying the year rule.
            stable_id(&[
                "release-dir",
                &r.collection,
                &r.dir,
                &r.title.to_lowercase(),
                &ra.to_lowercase(),
            ])
        } else {
            stable_id(&["release-mb", &r.mbid])
        };
        match merged.get_mut(&id) {
            Some(m) => {
                m.tracks.extend(r.tracks);
                m.artists.extend(r.artists);
                if m.album_artist.is_empty() {
                    m.album_artist = r.album_artist;
                }
            }
            None => {
                merged.insert(id, r);
            }
        }
    }
    let unmerged = ix.unmerge_keys().unwrap_or_default();
    let mut title_skipped = Vec::new();
    let (merged, title_merges) =
        merge_by_title(merged, &hs, &unmerged, &mut title_skipped, &rel_artist_of);
    let merged = assign_group_ids(merged);
    ctl.touch();

    let mut rows = vec![];
    for (id, r) in merged {
        ctl.wait();
        ctl.touch();
        let rel_artist = rel_artist_of(&r);
        let aid = artist_id(&rel_artist, &r.mb_artist, &mut artists);
        let year = r
            .tracks
            .iter()
            .map(|&i| hs[i].meta.year as i64)
            .filter(|y| *y > 0)
            .min()
            .unwrap_or(0);
        let mut gc: HashMap<&str, usize> = HashMap::new();
        for &i in &r.tracks {
            if !hs[i].meta.genre.is_empty() {
                *gc.entry(hs[i].meta.genre.as_str()).or_default() += 1;
            }
        }
        let genre = gc
            .into_iter()
            .max_by_key(|(g, n)| (*n, std::cmp::Reverse(*g)))
            .map(|(g, _)| g.to_string())
            .unwrap_or_default();
        let duration: f64 = r.tracks.iter().map(|&i| hs[i].meta.duration).sum();
        let format = release_format(r.tracks.iter().map(|&i| &hs[i].meta));
        // Art: folder image first, then the first embedded picture.
        let (mut art, mut art_source) = (String::new(), String::new());
        if let Some(img) = art::folder_image(Path::new(&r.dir)) {
            if let Ok(md) = std::fs::metadata(&img) {
                let k = art_key(&[
                    &img.to_string_lossy(),
                    &md.len().to_string(),
                    &mtime_of(&md).to_string(),
                ]);
                let ok = cache.has(&k) || {
                    let made = std::fs::read(&img)
                        .map(|b| cache.ensure(&k, &b))
                        .unwrap_or(false);
                    art_made += made as usize;
                    made
                };
                if ok {
                    art = k;
                    art_source = "folder".into();
                }
            }
        }
        if art.is_empty() {
            if let Some(&i) = r.tracks.iter().find(|&&i| hs[i].meta.has_picture) {
                let h = &hs[i];
                let k = art_key(&[
                    &h.path,
                    &h.size.to_string(),
                    &h.mtime.to_string(),
                    "embedded",
                ]);
                let ok = cache.has(&k) || {
                    let made = tags::embedded_picture(Path::new(&h.path))
                        .map(|b| cache.ensure(&k, &b))
                        .unwrap_or(false);
                    art_made += made as usize;
                    made
                };
                if ok {
                    art = k;
                    art_source = "embedded".into();
                }
            }
        }
        rows.push(RelRow {
            id,
            r,
            artist_id: aid,
            year,
            genre,
            art,
            art_source,
            duration,
            format,
        });
    }

    // Track artists.
    let mut track_artist = HashMap::new();
    for row in &rows {
        for &i in &row.r.tracks {
            let m = &hs[i].meta;
            let n = if m.artist.is_empty() {
                m.album_artist.clone()
            } else {
                m.artist.clone()
            };
            let a = artist_id(&n, &m.mb_artist, &mut artists);
            track_artist.insert(i, a);
        }
    }

    // Streams from URL sources.
    let mut streams = vec![];
    for s in sources.iter().filter(|s| s.enabled && s.kind == "urls") {
        if let Ok(t) = std::fs::read_to_string(s.abs_path()) {
            for (pos, en) in crate::m3u::parse(&t).into_iter().enumerate() {
                streams.push((
                    stable_id(&["stream", &en.url]),
                    s.id.clone(),
                    en.name,
                    en.url,
                    pos as i64,
                ));
            }
        }
    }

    // Takes, resolved before the write so the whole result can be fingerprinted.
    let mut take_rows = vec![];
    let mut take_ids: HashSet<String> = HashSet::new();
    for &i in &takes {
        let h = &hs[i];
        let p = Path::new(&h.path);
        let card: Card = p
            .parent()
            .map(|d| d.join("record.toml"))
            .and_then(|c| std::fs::read_to_string(c).ok())
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default();
        let id = if !card.id.is_empty() {
            card.id.clone()
        } else {
            p.file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| h.id.to_string())
        };
        let id = if take_ids.contains(&id) {
            format!("{id}-{}", h.id)
        } else {
            id
        };
        take_ids.insert(id.clone());
        let (session, title) = take_titles(&id, &card.created, &h.meta, p);
        let dur = if card.duration_s > 0.0 {
            card.duration_s
        } else {
            h.meta.duration
        };
        take_rows.push((id, h.id, title, session, dur, card));
    }

    // Fingerprint everything the write below would store. A restart or a rescan of an
    // unchanged library then leaves library.sqlite untouched (SD card wear).
    let fingerprint = {
        let mut fp = Sha256::new();
        fp_add(&mut fp, REBUILD_FP_VERSION);
        let mut av: Vec<_> = artists.iter().collect();
        av.sort();
        fp_add(&mut fp, &format!("{av:?}"));
        for row in &rows {
            let r = &row.r;
            fp_add(
                &mut fp,
                &format!(
                    "{:?}",
                    (
                        (
                            row.id,
                            &r.collection,
                            &r.title,
                            row.artist_id,
                            row.year,
                            &row.genre
                        ),
                        (
                            &r.mbid,
                            &r.rg_mbid,
                            &row.art,
                            &row.art_source,
                            &r.dir,
                            &r.source_id
                        ),
                        (
                            row.duration,
                            &row.format,
                            &r.catalog_album_id,
                            &r.match_kind
                        ),
                        (&r.edition, &r.album_group, r.group_id),
                    )
                ),
            );
            let preferred = preferred_track_indexes(&hs, &r.tracks, sources);
            let all: Vec<i64> = r.tracks.iter().map(|&i| hs[i].id).collect();
            fp_add(&mut fp, &format!("{all:?}"));
            for &i in &preferred {
                let (h, m) = (&hs[i], &hs[i].meta);
                fp_add(
                    &mut fp,
                    &format!(
                        "{:?}",
                        (
                            h.id,
                            track_artist[&i],
                            &m.title,
                            m.disc,
                            m.track,
                            m.duration,
                            &m.genre,
                            m.year,
                            &m.mb_recording,
                            &m.mb_track,
                            &m.isrc
                        )
                    ),
                );
            }
        }
        for (id, hid, title, session, dur, c) in &take_rows {
            fp_add(
                &mut fp,
                &format!(
                    "{:?}",
                    (
                        id,
                        hid,
                        title,
                        session,
                        dur,
                        &c.created,
                        c.created_unix,
                        &c.scene,
                        &c.source,
                        &c.role,
                        c.filed,
                        &c.rights
                    )
                ),
            );
        }
        fp_add(&mut fp, &format!("{streams:?}"));
        format!("{:x}", fp.finalize())
    };
    let stored: Option<String> = db
        .query_row(
            "SELECT value FROM kv WHERE key = 'rebuild_fingerprint'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(es)?;
    if stored.as_deref() == Some(fingerprint.as_str()) {
        return Ok(Rebuild {
            art_made,
            title_merges,
            title_skipped,
        });
    }

    // Write everything in one short transaction.
    let tx = db.unchecked_transaction().map_err(es)?;
    tx.execute_batch("DELETE FROM track; DELETE FROM release; DELETE FROM artist; DELETE FROM take; DELETE FROM stream; DELETE FROM fts; DELETE FROM release_holding;").map_err(es)?;
    for (id, (name, mbid)) in &artists {
        tx.execute(
            "INSERT INTO artist(id, name, sort_name, mbid) VALUES (?1, ?2, ?3, ?4)",
            params![id, name, sort_key(name), mbid],
        )
        .map_err(es)?;
    }
    let now = crate::now_unix();
    for row in &rows {
        let artist_name = &artists[&row.artist_id].0;
        tx.execute(
            "INSERT INTO release(id, collection, title, sort_title, artist_id, year, genre, mbid, rg_mbid, art, art_source, dir, source_id, tracks, duration, added, format, album_id, match_kind, edition, album_group, group_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
            params![row.id, row.r.collection, row.r.title, sort_key(&row.r.title), row.artist_id, row.year, row.genre, row.r.mbid, row.r.rg_mbid,
                row.art, row.art_source, row.r.dir, row.r.source_id, row.r.tracks.len() as i64, row.duration, added.get(&row.id).copied().unwrap_or(now), row.format, row.r.catalog_album_id, row.r.match_kind, row.r.edition, row.r.album_group, row.r.group_id],
        )
        .map_err(es)?;
        tx.execute("INSERT INTO fts(kind, ref, title, artist, album, extra) VALUES ('album', ?1, ?2, ?3, '', ?4)", params![row.id.to_string(), row.r.title, artist_name, row.genre]).map_err(es)?;
        let preferred = preferred_track_indexes(&hs, &row.r.tracks, sources);
        let ntracks = preferred.len() as i64;
        let duration: f64 = preferred.iter().map(|&i| hs[i].meta.duration).sum();
        if ntracks != row.r.tracks.len() as i64 || (duration - row.duration).abs() > 0.01 {
            tx.execute(
                "UPDATE release SET tracks = ?2, duration = ?3 WHERE id = ?1",
                params![row.id, ntracks, duration],
            )
            .map_err(es)?;
        }
        for &i in &preferred {
            let h = &hs[i];
            let m = &h.meta;
            let ta = track_artist[&i];
            tx.execute(
                "INSERT INTO track(id, release_id, artist_id, title, disc, no, duration, genre, year, mb_recording, mb_track, isrc)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![h.id, row.id, ta, m.title, m.disc, m.track, m.duration, m.genre, m.year, m.mb_recording, m.mb_track, m.isrc],
            )
            .map_err(es)?;
            tx.execute("INSERT INTO fts(kind, ref, title, artist, album, extra) VALUES ('track', ?1, ?2, ?3, ?4, '')", params![h.id.to_string(), m.title, artists[&ta].0, row.r.title]).map_err(es)?;
        }
        for &i in &row.r.tracks {
            tx.execute(
                "INSERT OR IGNORE INTO release_holding(release_id, holding_id) VALUES (?1, ?2)",
                params![row.id, hs[i].id],
            )
            .map_err(es)?;
        }
    }
    let release_artists: HashSet<i64> = rows.iter().map(|r| r.artist_id).collect();
    for id in &release_artists {
        tx.execute("INSERT INTO fts(kind, ref, title, artist, album, extra) VALUES ('artist', ?1, '', ?2, '', '')", params![id.to_string(), artists[id].0]).map_err(es)?;
    }
    for (id, hid, title, session, dur, card) in &take_rows {
        tx.execute(
            "INSERT INTO take(id, holding_id, title, session, created, created_unix, duration, scene, source, role, filed, rights)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![id, hid, title, session, card.created, card.created_unix, dur, card.scene, card.source, card.role, card.filed as i64, card.rights],
        )
        .map_err(es)?;
        tx.execute("INSERT INTO fts(kind, ref, title, artist, album, extra) VALUES ('take', ?1, ?2, '', ?3, ?4)", params![id, title, session, format!("{} {}", card.scene, card.source)]).map_err(es)?;
    }
    for (id, sid, name, url, pos) in &streams {
        tx.execute("INSERT OR IGNORE INTO stream(id, source_id, name, url, pos) VALUES (?1, ?2, ?3, ?4, ?5)", params![id, sid, name, url, pos]).map_err(es)?;
        tx.execute("INSERT INTO fts(kind, ref, title, artist, album, extra) VALUES ('stream', ?1, ?2, '', '', ?3)", params![id.to_string(), name, url]).map_err(es)?;
    }

    tx.execute(
        "INSERT INTO kv(key, value) VALUES ('rebuild_fingerprint', ?1)
         ON CONFLICT(key) DO UPDATE SET value = ?1",
        [&fingerprint],
    )
    .map_err(es)?;
    tx.commit().map_err(es)?;
    Ok(Rebuild {
        art_made,
        title_merges,
        title_skipped,
    })
}

/// Rebuild the album/artist/track index from holdings already in the database (no file walk).
pub fn reindex(
    ix: &Index,
    sources: &[SourceCfg],
    cache: &ArtCache,
    ctl: &ScanCtl,
) -> Result<ScanReport, String> {
    let t0 = std::time::Instant::now();
    if ctl.started.load(Ordering::Relaxed) == 0 {
        ctl.started
            .store(crate::now_unix() as u64, Ordering::Relaxed);
    }
    ctl.set_phase("building library");
    let rb = rebuild(ix, sources, cache, ctl)?;
    let st = ix.stats()?;
    Ok(ScanReport {
        albums: st.albums,
        tracks: st.tracks,
        takes: st.takes,
        streams: st.streams,
        art_made: rb.art_made,
        seconds: t0.elapsed().as_secs_f64(),
        title_merges: rb.title_merges,
        title_skipped: rb.title_skipped,
        ..Default::default()
    })
}

fn year_of(r: &Rel, hs: &[H]) -> i64 {
    r.tracks
        .iter()
        .map(|&i| hs[i].meta.year as i64)
        .filter(|y| *y > 0)
        .min()
        .unwrap_or(0)
}

fn merge_by_title(
    merged: BTreeMap<i64, Rel>,
    hs: &[H],
    unmerged: &HashSet<String>,
    skipped: &mut Vec<String>,
    rel_artist_of: &impl Fn(&Rel) -> String,
) -> (BTreeMap<i64, Rel>, usize) {
    let mut artists_for_title: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for r in merged.values() {
        if !r.album_group.is_empty() || !r.catalog_album_id.is_empty() {
            continue;
        }
        let (base, _) = split_edition(&r.title);
        let nt = title::fold_key(&base);
        let na = title::fold_key(&rel_artist_of(r));
        if nt.is_empty() {
            continue;
        }
        *artists_for_title
            .entry(nt)
            .or_default()
            .entry(na)
            .or_default() += 1;
    }
    for (title, artists) in &artists_for_title {
        if artists.len() > 1 {
            let names: Vec<&str> = artists.keys().map(|s| s.as_str()).collect();
            skipped.push(format!(
                "same title {title:?} under different artists ({})",
                names.join(", ")
            ));
        }
    }

    let mut buckets: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (id, r) in &merged {
        // Catalog identity (album_group or a mapped/catalog album_id) is the Librarian's
        // call; title+artist is only a fallback for holdings with neither.
        if !r.album_group.is_empty() || !r.catalog_album_id.is_empty() {
            continue;
        }
        let key = title_key(&rel_artist_of(r), &r.title);
        if key.ends_with('\x1f') {
            continue;
        }
        buckets.entry(key).or_default().push(*id);
    }

    let mut used = HashSet::new();
    let mut out: BTreeMap<i64, Rel> = BTreeMap::new();
    let mut merges = 0usize;
    for (key, ids) in buckets {
        if ids.len() == 1 {
            let id = ids[0];
            if used.insert(id) {
                out.insert(id, merged[&id].clone());
            }
            continue;
        }
        if unmerged.contains(&key) {
            for id in ids {
                if used.insert(id) {
                    out.insert(id, merged[&id].clone());
                }
            }
            continue;
        }
        let mut remaining = ids;
        remaining.sort();
        let mut year_conflict_noted = false;
        while !remaining.is_empty() {
            let seed = remaining.remove(0);
            let mut cluster = vec![seed];
            let mut y = year_of(&merged[&seed], hs);
            let mut i = 0;
            while i < remaining.len() {
                let yi = year_of(&merged[&remaining[i]], hs);
                if years_compatible(y, yi) {
                    if y <= 0 {
                        y = yi;
                    }
                    cluster.push(remaining.remove(i));
                } else {
                    i += 1;
                }
            }
            if !year_conflict_noted && !remaining.is_empty() {
                let years: Vec<i64> = cluster
                    .iter()
                    .chain(remaining.iter())
                    .map(|id| year_of(&merged[id], hs))
                    .filter(|y| *y > 0)
                    .collect();
                if years
                    .iter()
                    .any(|&a| years.iter().any(|&b| !years_compatible(a, b)))
                {
                    let (base, _) = split_edition(&merged[&seed].title);
                    skipped.push(format!(
                        "same title {:?} — years differ by more than 1, not merged",
                        title::fold_key(&base)
                    ));
                    year_conflict_noted = true;
                }
            }
            if cluster.len() == 1 {
                let id = cluster[0];
                if used.insert(id) {
                    out.insert(id, merged[&id].clone());
                }
                continue;
            }
            let keep_id = *cluster
                .iter()
                .find(|id| !merged[id].catalog_album_id.is_empty())
                .or_else(|| cluster.iter().find(|id| !merged[id].mbid.is_empty()))
                .unwrap_or(&cluster[0]);
            let mut acc = merged[&cluster[0]].clone();
            let mut editions: Vec<String> = Vec::new();
            for &id in &cluster {
                let r = merged[&id].clone();
                if id != cluster[0] {
                    acc.tracks.extend(r.tracks.iter().copied());
                    acc.artists.extend(r.artists.iter().cloned());
                    if acc.album_artist.is_empty() {
                        acc.album_artist = r.album_artist.clone();
                    }
                    if acc.catalog_album_id.is_empty() {
                        acc.catalog_album_id = r.catalog_album_id.clone();
                    }
                    if acc.mbid.is_empty() {
                        acc.mbid = r.mbid.clone();
                        acc.rg_mbid = r.rg_mbid.clone();
                    }
                    if acc.mb_artist.is_empty() {
                        acc.mb_artist = r.mb_artist.clone();
                    }
                }
                let (base, ed) = split_edition(&r.title);
                if acc.title.len() > base.len() || acc.title.contains('(') {
                    acc.title = base;
                }
                if !ed.is_empty() && !editions.contains(&ed) {
                    editions.push(ed);
                }
            }
            acc.edition = editions.join(", ");
            acc.match_kind = "title".into();
            for &id in &cluster {
                used.insert(id);
            }
            out.insert(keep_id, acc);
            merges += cluster.len() - 1;
        }
    }
    for (id, r) in merged {
        if used.insert(id) {
            out.insert(id, r);
        }
    }
    skipped.sort();
    skipped.dedup();
    (out, merges)
}

/// "tbase-rec-20261124-213005" (or the older "pilab-rec-…") → session "2026-11-24", title "Take 21:30:05".
fn take_titles(id: &str, created: &str, meta: &Meta, path: &Path) -> (String, String) {
    let digits: String = id.chars().filter(|c| c.is_ascii_digit()).collect();
    if !meta.title.is_empty()
        && !(meta.title.starts_with("tbase-rec-") || meta.title.starts_with("pilab-rec-"))
        && meta.title != id
    {
        let session = if created.len() >= 10 {
            created[..10].to_string()
        } else {
            "Recordings".into()
        };
        return (session, meta.title.clone());
    }
    if digits.len() >= 14 {
        let d = &digits[digits.len() - 14..];
        return (
            format!("{}-{}-{}", &d[0..4], &d[4..6], &d[6..8]),
            format!("Take {}:{}:{}", &d[8..10], &d[10..12], &d[12..14]),
        );
    }
    let session = if created.len() >= 10 {
        created[..10].to_string()
    } else {
        "Recordings".into()
    };
    (
        session,
        path.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
    )
}

/// "FLAC 24/96", "MP3", "Vorbis 96 kHz", "Mixed".
fn release_format<'a>(ms: impl Iterator<Item = &'a Meta>) -> String {
    let v: Vec<&Meta> = ms.collect();
    let Some(f) = v.first() else {
        return String::new();
    };
    if v.iter().any(|m| m.codec != f.codec) {
        return "Mixed".into();
    }
    let sr = v.iter().map(|m| m.sample_rate).max().unwrap_or(0);
    let bd = v.iter().map(|m| m.bit_depth).max().unwrap_or(0);
    let khz = |sr: u32| {
        if sr % 1000 == 0 {
            format!("{}", sr / 1000)
        } else {
            format!("{:.1}", sr as f64 / 1000.0)
        }
    };
    match f.codec.as_str() {
        "FLAC" | "WAV" | "AIFF" | "WavPack" | "APE" | "AAC/ALAC" if bd > 0 && sr > 0 => {
            format!("{} {}/{}", f.codec, bd, khz(sr))
        }
        c if sr > 48000 => format!("{c} {} kHz", khz(sr)),
        c => c.to_string(),
    }
}

fn load_source_catalogs(sources: &[SourceCfg]) -> librarian::AlbumCatalog {
    let mut acc = librarian::AlbumCatalog::default();
    for src in sources {
        let root = src.library_root();
        if let Some(p) = librarian::find_albums_tsv(&root) {
            if let Ok(rows) = librarian::load_albums_tsv(&p) {
                let c = librarian::AlbumCatalog::from_rows(rows);
                acc.by_album_id.extend(c.by_album_id);
                acc.by_path.extend(c.by_path);
            }
        }
    }
    acc
}

/// A path relative to the library root, which is how `_meta/albums.tsv` writes its paths
/// ("Music/Artist/Title"). A holding's stored path is absolute, so an absolute path never
/// matched a catalog row and only albums whose tags carry the catalog id were joined.
fn under_root(path: &str, root: &Path) -> String {
    let p = Path::new(path);
    if let Ok(rel) = p.strip_prefix(root) {
        if !rel.as_os_str().is_empty() {
            return rel.to_string_lossy().into_owned();
        }
    }
    // A root that is the Music folder: the catalog paths start with its name.
    if let (Some(parent), Some(name)) = (root.parent(), root.file_name()) {
        if let Ok(rel) = p.strip_prefix(parent) {
            if rel.starts_with(name) {
                return rel.to_string_lossy().into_owned();
            }
        }
    }
    path.to_string()
}

fn fill_album_group(
    meta: &mut Meta,
    album_id: &mut String,
    path: &str,
    album_dir: &Path,
    root: &Path,
    identity: &crate::identity::IdentityMap,
    catalog: &librarian::AlbumCatalog,
) {
    if !album_id.is_empty() {
        *album_id = identity.resolve_album_id(album_id).to_string();
    }
    if !meta.catalog_album_id.is_empty() {
        meta.catalog_album_id = identity
            .resolve_album_id(&meta.catalog_album_id)
            .to_string();
        if album_id.is_empty() {
            *album_id = meta.catalog_album_id.clone();
        }
    }
    if album_id.is_empty() {
        if let Some(id) = identity
            .lookup_path(path, Some(root))
            .or_else(|| identity.lookup_path(&album_dir.to_string_lossy(), Some(root)))
        {
            *album_id = id;
        }
    }
    if !album_id.is_empty() {
        *album_id = identity.resolve_album_id(album_id).to_string();
        meta.catalog_album_id = album_id.clone();
    }
    if meta.album_group.is_empty() {
        let row = if !album_id.is_empty() {
            catalog.get_by_album_id(album_id)
        } else {
            None
        }
        .or_else(|| catalog.get_by_path(&under_root(path, root)))
        .or_else(|| catalog.get_by_path(&under_root(&album_dir.to_string_lossy(), root)));
        if let Some(row) = row {
            meta.album_group = row.album_group.clone();
            if meta.catalog_edition.is_empty() {
                meta.catalog_edition = row.edition.clone();
            }
            if album_id.is_empty() && !row.album_id.is_empty() {
                *album_id = identity.resolve_album_id(&row.album_id).to_string();
                meta.catalog_album_id = album_id.clone();
            }
        }
    }
}

fn assign_group_ids(mut merged: BTreeMap<i64, Rel>) -> BTreeMap<i64, Rel> {
    let ids: Vec<i64> = merged.keys().copied().collect();
    for id in ids {
        if let Some(r) = merged.get_mut(&id) {
            if !r.album_group.is_empty() {
                r.group_id = stable_id(&["album-group", &r.album_group]);
            } else {
                r.group_id = id;
            }
        }
    }
    merged
}

#[cfg(test)]
mod catalog_join_tests {
    use super::*;

    #[test]
    fn absolute_holding_paths_join_the_catalog_by_path() {
        let rows = librarian::parse_albums_tsv(
            "album_id\talbum_group\tpath\nabc\tgroup-1\tMusic/Some Artist/Some Title (1999)\n",
        )
        .unwrap();
        let catalog = librarian::AlbumCatalog::from_rows(rows);
        let root = Path::new("/mnt/net/share/Music");
        let file = "/mnt/net/share/Music/Some Artist/Some Title (1999)/01 - One.mp3";
        let dir = Path::new("/mnt/net/share/Music/Some Artist/Some Title (1999)");
        let mut meta = Meta::default();
        let mut album_id = String::new();
        let identity = crate::identity::IdentityMap::builtin();
        fill_album_group(
            &mut meta,
            &mut album_id,
            file,
            dir,
            root,
            &identity,
            &catalog,
        );
        assert_eq!(meta.album_group, "group-1");
        assert_eq!(album_id, "abc");
        assert_eq!(meta.catalog_album_id, "abc");
    }

    #[test]
    fn under_root_handles_share_and_music_roots() {
        let share = Path::new("/mnt/n/Media");
        assert_eq!(under_root("/mnt/n/Media/Music/A/B", share), "Music/A/B");
        let music = Path::new("/mnt/n/Media/Music");
        assert_eq!(under_root("/mnt/n/Media/Music/A/B", music), "A/B");
        assert_eq!(under_root("/elsewhere/A/B", music), "/elsewhere/A/B");
    }
}
