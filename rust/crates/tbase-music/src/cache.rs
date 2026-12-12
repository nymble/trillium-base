// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Local cache of remote library files: a settable budget, an initial estimate
//! from free space, LRU eviction, and pinned copies that are never evicted.

use crate::index::Index;
use crate::librarian;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 10 % of free space on the library drive; otherwise 10 % of the system volume,
/// capped at 2 GiB (a conservative SD-card default).
pub const ESTIMATE_FRAC: f64 = 0.10;
pub const ESTIMATE_CAP_NO_DRIVE: u64 = 2 * 1024 * 1024 * 1024;
/// Stop writing when free space falls below this floor (docs/library.md).
pub const FLOOR_FRAC: f64 = 0.10;
pub const FLOOR_CAP: u64 = 20 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Space {
    pub path: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub estimate_bytes: u64,
    pub floor_bytes: u64,
    /// True when the estimate was taken from `/srv/library` (or another drive root).
    pub on_library_drive: bool,
}

pub fn disk_space(path: &Path) -> Result<(u64, u64), String> {
    let out = Command::new("df")
        .args(["-B1", "-P", &path.to_string_lossy()])
        .output()
        .map_err(|e| format!("df: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "df {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .nth(1)
        .ok_or_else(|| format!("df {}: no data", path.display()))?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 4 {
        return Err(format!("df {}: unreadable", path.display()));
    }
    let total: u64 = cols[1].parse().unwrap_or(0);
    let avail: u64 = cols[3].parse().unwrap_or(0);
    Ok((avail, total))
}

fn first_existing(paths: &[&str]) -> Option<PathBuf> {
    paths.iter().map(PathBuf::from).find(|p| p.exists())
}

/// Prefer the USB library drive if `/srv/library` is present; otherwise the
/// filesystem that holds `fallback` (usually the home / SD volume).
pub fn estimate(fallback: &Path) -> Space {
    let drive = first_existing(&["/srv/library", "/srv/library/music"]);
    let on_drive = drive.is_some();
    let path = drive.unwrap_or_else(|| fallback.to_path_buf());
    let path = if path.exists() {
        path
    } else {
        PathBuf::from("/")
    };
    let (free, total) = disk_space(&path).unwrap_or((0, 0));
    let raw = (free as f64 * ESTIMATE_FRAC) as u64;
    let estimate_bytes = if on_drive {
        raw
    } else {
        raw.min(ESTIMATE_CAP_NO_DRIVE)
    };
    let floor_bytes = ((total as f64 * FLOOR_FRAC) as u64).min(FLOOR_CAP);
    Space {
        path: path.display().to_string(),
        free_bytes: free,
        total_bytes: total,
        estimate_bytes,
        floor_bytes,
        on_library_drive: on_drive,
    }
}

pub fn default_cache_dir() -> PathBuf {
    crate::expand("~/.local/share/trillium-base/cache/music")
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct CacheStatus {
    pub path: String,
    pub budget_bytes: u64,
    pub used_bytes: u64,
    pub estimate_bytes: u64,
    pub free_bytes: u64,
    pub floor_bytes: u64,
    pub on_library_drive: bool,
    pub items: i64,
    pub pinned: i64,
    /// True when the budget has been set in the console (not just the estimate).
    pub budget_set: bool,
}

pub fn kv_get(ix: &Index, key: &str) -> Result<Option<String>, String> {
    ix.db
        .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())
}

pub fn kv_set(ix: &Index, key: &str, value: &str) -> Result<(), String> {
    ix.db
        .execute(
            "INSERT INTO kv(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, value],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn status(ix: &Index, cache_dir: &Path, fallback: &Path) -> Result<CacheStatus, String> {
    let space = estimate(fallback);
    let budget = kv_get(ix, "cache.budget_bytes")?;
    let budget_set = budget.is_some();
    let budget_bytes = budget
        .and_then(|s| s.parse().ok())
        .unwrap_or(space.estimate_bytes);
    let (used_bytes, items, pinned): (u64, i64, i64) = ix
        .db
        .query_row(
            "SELECT COALESCE(SUM(size),0), COUNT(*), COALESCE(SUM(CASE WHEN pinned != 0 THEN 1 ELSE 0 END),0)
             FROM holding WHERE cached != 0",
            [],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| e.to_string())?;
    Ok(CacheStatus {
        path: cache_dir.display().to_string(),
        budget_bytes,
        used_bytes,
        estimate_bytes: space.estimate_bytes,
        free_bytes: space.free_bytes,
        floor_bytes: space.floor_bytes,
        on_library_drive: space.on_library_drive,
        items,
        pinned,
        budget_set,
    })
}

pub fn set_budget(ix: &Index, budget_bytes: u64) -> Result<u64, String> {
    kv_set(ix, "cache.budget_bytes", &budget_bytes.to_string())?;
    Ok(budget_bytes)
}

/// Copy `src` to the cache tree, verify sha256, insert or update a cached holding.
/// Destination: `{cache_dir}/{sha256[0..2]}/{sha256}{ext}` so names stay unique.
pub fn copy_verified(src: &Path, cache_dir: &Path, expected_sha: &str) -> Result<PathBuf, String> {
    if !src.is_file() {
        return Err(format!("{} is not a readable file", src.display()));
    }
    let sha = librarian::sha256_file(src)?;
    if !expected_sha.is_empty() && sha != expected_sha.to_ascii_lowercase() {
        return Err(format!(
            "sha256 mismatch: expected {expected_sha}, got {sha}"
        ));
    }
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("");
    let dest_dir = cache_dir.join(&sha[..2.min(sha.len())]);
    std::fs::create_dir_all(&dest_dir).map_err(|e| format!("{}: {e}", dest_dir.display()))?;
    let dest = if ext.is_empty() {
        dest_dir.join(&sha)
    } else {
        dest_dir.join(format!("{sha}.{ext}"))
    };
    if dest.exists() {
        let have = librarian::sha256_file(&dest)?;
        if have == sha {
            return Ok(dest);
        }
    }
    let tmp = dest.with_extension("part");
    std::fs::copy(src, &tmp).map_err(|e| format!("copy {}: {e}", src.display()))?;
    let got = librarian::sha256_file(&tmp)?;
    if got != sha {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "sha256 mismatch after copy: expected {sha}, got {got}"
        ));
    }
    std::fs::rename(&tmp, &dest).map_err(|e| format!("rename {}: {e}", dest.display()))?;
    Ok(dest)
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct EvictReport {
    pub evicted: usize,
    pub bytes: u64,
    pub used_bytes: u64,
}

/// Evict unpinned cached holdings, oldest `last_used` first, until `used` is at
/// or under `budget`. Holdings that are not cache copies are never touched.
pub fn evict(ix: &Index, budget_bytes: u64) -> Result<EvictReport, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let mut rows: Vec<(i64, String, i64, i64)> = {
        let mut st = ix
            .db
            .prepare("SELECT id, path, size, last_used FROM holding WHERE cached != 0 AND pinned = 0 ORDER BY last_used ASC, id ASC")
            .map_err(e)?;
        let v = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(e)?
            .flatten()
            .collect();
        v
    };
    let used: u64 = ix
        .db
        .query_row(
            "SELECT COALESCE(SUM(size),0) FROM holding WHERE cached != 0",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(e)? as u64;
    let mut rep = EvictReport {
        used_bytes: used,
        ..Default::default()
    };
    if used <= budget_bytes {
        return Ok(rep);
    }
    let mut remain = used;
    for (id, path, size, _) in rows.drain(..) {
        if remain <= budget_bytes {
            break;
        }
        let _ = std::fs::remove_file(&path);
        ix.db
            .execute("DELETE FROM holding WHERE id = ?1", [id])
            .map_err(e)?;
        remain = remain.saturating_sub(size as u64);
        rep.evicted += 1;
        rep.bytes += size as u64;
    }
    rep.used_bytes = remain;
    Ok(rep)
}

pub fn set_pinned(ix: &Index, holding_id: i64, pinned: bool) -> Result<bool, String> {
    let n = ix
        .db
        .execute(
            "UPDATE holding SET pinned = ?1 WHERE id = ?2",
            params![pinned as i64, holding_id],
        )
        .map_err(|e| e.to_string())?;
    Ok(n > 0)
}

/// Pin every cached (or local) holding of a release, so LRU will not evict them.
pub fn pin_release(ix: &Index, release_id: i64, pinned: bool) -> Result<usize, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let n = ix
        .db
        .execute(
            "UPDATE holding SET pinned = ?1 WHERE id IN (SELECT id FROM track WHERE release_id = ?2)
             OR (album_id != '' AND album_id = (SELECT album_id FROM release WHERE id = ?2))",
            params![pinned as i64, release_id],
        )
        .map_err(e)?;
    Ok(n)
}

pub fn touch(ix: &Index, holding_id: i64) -> Result<(), String> {
    ix.db
        .execute(
            "UPDATE holding SET last_used = ?1 WHERE id = ?2",
            params![crate::now_unix(), holding_id],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn record_cached_holding(
    ix: &Index,
    path: &Path,
    size: i64,
    sha256: &str,
    album_id: &str,
    template_id: i64,
) -> Result<i64, String> {
    let e = |x: rusqlite::Error| x.to_string();
    let ps = path.to_string_lossy().to_string();
    // Copy tags from the template holding (the remote file we just copied).
    let (collection, meta, codec, sr, bd, ch, br, dur): (String, String, String, i64, i64, i64, i64, f64) = ix
        .db
        .query_row(
            "SELECT collection, meta, codec, sample_rate, bit_depth, channels, bitrate, duration FROM holding WHERE id = ?1",
            [template_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
        )
        .map_err(e)?;
    ix.db
        .execute(
            "INSERT INTO holding(source_id, collection, path, size, mtime, sha256, album_id, codec, sample_rate, bit_depth, channels, bitrate, duration, meta, error, cached, last_used)
             VALUES ('local-cache', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, '', 1, ?4)
             ON CONFLICT(path) DO UPDATE SET size = ?3, sha256 = ?5, album_id = ?6, cached = 1, last_used = ?4",
            params![collection, ps, size, crate::now_unix(), sha256, album_id, codec, sr, bd, ch, br, dur, meta],
        )
        .map_err(e)?;
    let id: i64 = ix
        .db
        .query_row("SELECT id FROM holding WHERE path = ?1", [ps], |r| r.get(0))
        .map_err(e)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_is_positive_and_capped_without_a_library_drive() {
        let s = estimate(Path::new("/"));
        // On this machine /srv/library is usually absent, so the cap applies.
        if !s.on_library_drive {
            assert!(
                s.estimate_bytes <= ESTIMATE_CAP_NO_DRIVE,
                "{}",
                s.estimate_bytes
            );
        }
        assert!(s.free_bytes > 0 || s.total_bytes > 0 || s.estimate_bytes == 0);
        assert!(s.floor_bytes <= FLOOR_CAP);
    }

    #[test]
    fn copy_verifies_sha256_and_rejects_a_mismatch() {
        let dir = std::env::temp_dir().join(format!("tbase-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.bin");
        std::fs::write(&src, b"hello-cache").unwrap();
        let sha = librarian::sha256_file(&src).unwrap();
        let dest = copy_verified(&src, &dir.join("c"), &sha).unwrap();
        assert!(dest.exists());
        assert_eq!(librarian::sha256_file(&dest).unwrap(), sha);
        let err = copy_verified(&src, &dir.join("c"), "deadbeef").unwrap_err();
        assert!(err.contains("sha256 mismatch"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Remove cached copies of a release. Original (non-cache) holdings are left alone.
pub fn uncache_release(ix: &Index, release_id: i64) -> Result<(usize, u64), String> {
    let e = |x: rusqlite::Error| x.to_string();
    let rows: Vec<(i64, String, i64)> = {
        let mut st = ix
            .db
            .prepare(
                "SELECT h.id, h.path, h.size FROM holding h
                 WHERE h.cached != 0 AND (
                    h.id IN (SELECT id FROM track WHERE release_id = ?1)
                    OR (h.album_id != '' AND h.album_id = (SELECT album_id FROM release WHERE id = ?1))
                 )",
            )
            .map_err(e)?;
        let rows = st
            .query_map([release_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(e)?
            .flatten()
            .collect();
        rows
    };
    let mut n = 0usize;
    let mut bytes = 0u64;
    for (id, path, size) in rows {
        let _ = std::fs::remove_file(&path);
        ix.db
            .execute("DELETE FROM holding WHERE id = ?1", [id])
            .map_err(e)?;
        n += 1;
        bytes += size as u64;
    }
    Ok((n, bytes))
}

/// Verify sha256 of each preferred holding of a release against the stored digest.
pub fn verify_release(ix: &Index, release_id: i64) -> Result<VerifyReport, String> {
    Ok(verify_run(&verify_plan(ix, release_id)?))
}

/// One file to verify: its path (None when no file is known) and the catalog's sha256
/// (empty when the catalog has none).
#[derive(Clone, Debug)]
pub struct VerifyItem {
    pub track_id: i64,
    pub path: Option<String>,
    pub expected: String,
}

/// What to check for a release, read from the catalog (quick; hold the catalog lock only
/// for this, not while files are read).
pub fn verify_plan(ix: &Index, release_id: i64) -> Result<Vec<VerifyItem>, String> {
    let tracks = ix.album(release_id)?.map(|(_, t)| t).unwrap_or_default();
    let mut out = vec![];
    for t in tracks {
        let Some((hid, path)) = ix.preferred_path_of_holding(t.id)? else {
            out.push(VerifyItem {
                track_id: t.id,
                path: None,
                expected: String::new(),
            });
            continue;
        };
        let expected: String = ix
            .db
            .query_row(
                "SELECT COALESCE(sha256,'') FROM holding WHERE id = ?1",
                [hid],
                |r| r.get(0),
            )
            .unwrap_or_default();
        out.push(VerifyItem {
            track_id: t.id,
            path: Some(path),
            expected,
        });
    }
    Ok(out)
}

/// Check the files of a plan. A file whose catalog entry has no checksum cannot be
/// verified: it is counted as `no_checksum` (when present) and not read.
pub fn verify_run(items: &[VerifyItem]) -> VerifyReport {
    let mut rep = VerifyReport::default();
    for it in items {
        let Some(path) = &it.path else {
            rep.missing += 1;
            rep.errors.push(format!("track {}: no file", it.track_id));
            continue;
        };
        if it.expected.is_empty() {
            if Path::new(path).is_file() {
                rep.no_checksum += 1;
            } else {
                rep.missing += 1;
                rep.errors.push(format!("{path}: missing"));
            }
            continue;
        }
        match crate::librarian::sha256_file(Path::new(path)) {
            Ok(got) => {
                rep.checked += 1;
                if got == it.expected.to_ascii_lowercase() {
                    rep.ok += 1;
                } else {
                    rep.mismatch += 1;
                    rep.errors.push(format!("{path}: checksum does not match"));
                }
            }
            Err(e) => {
                rep.missing += 1;
                rep.errors.push(e);
            }
        }
    }
    rep
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct VerifyReport {
    pub checked: usize,
    pub ok: usize,
    pub missing: usize,
    pub mismatch: usize,
    /// Files present whose catalog entry has no checksum (not verified).
    pub no_checksum: usize,
    pub errors: Vec<String>,
}
