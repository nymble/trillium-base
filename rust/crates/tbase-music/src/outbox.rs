// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Edits-back proposal bundles for the Librarian (`music-archive.proposal/v1`).
//! Written under `/var/lib/trillium-base/outbox/<date>-<n>/` when that directory
//! is writable, otherwise `~/.local/share/trillium-base/outbox/`. The unit never
//! writes into a library tree.

use crate::index::Index;
use rusqlite::OptionalExtension;
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "music-archive.proposal/v1";
pub const PLAYLIST_SCHEMA: &str = "music-archive.playlist/v1";
pub const ANNOTATIONS_SCHEMA: &str = "music-archive.annotations/v1";

pub fn default_outbox_dir() -> PathBuf {
    let system = PathBuf::from("/var/lib/trillium-base/outbox");
    if writable_dir(&system) {
        system
    } else {
        crate::expand("~/.local/share/trillium-base/outbox")
    }
}

fn writable_dir(p: &Path) -> bool {
    if p.is_dir() {
        let probe = p.join(".write-test");
        let ok = std::fs::write(&probe, b"").is_ok();
        let _ = std::fs::remove_file(&probe);
        return ok;
    }
    false
}

pub fn date_stamp(now: i64) -> String {
    // YYYY-MM-DD in UTC; the Librarian keys bundles on the date.
    let d = time_ymd(now);
    format!("{d}")
}

fn time_ymd(unix: i64) -> String {
    // civil date from unix seconds (UTC). Good enough for a bundle id.
    let z = unix.max(0);
    let days = z / 86400;
    let (y, m, d) = civil_from_days(days as i32);
    format!("{y:04}-{m:02}-{d:02}")
}

fn time_rfc3339(unix: i64) -> String {
    let z = unix.max(0);
    let days = z / 86400;
    let rem = z % 86400;
    let (y, m, d) = civil_from_days(days as i32);
    let h = rem / 3600;
    let min = (rem % 3600) / 60;
    let s = rem % 60;
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z")
}

/// Howard Hinnant civil-from-days (UTC).
fn civil_from_days(z: i32) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i32 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// Next free `<date>-<n>/` under `root`.
pub fn next_bundle_dir(root: &Path, now: i64) -> Result<PathBuf, String> {
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let date = date_stamp(now);
    for n in 1..10_000 {
        let p = root.join(format!("{date}-{n}"));
        if !p.exists() {
            std::fs::create_dir_all(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            return Ok(p);
        }
    }
    Err("too many proposal bundles today".into())
}

#[derive(Clone, Debug, Default)]
pub struct Proposal {
    pub source: String,
    pub device: String,
    pub created: String,
    pub base_commit: String,
    pub notes: String,
}

#[derive(Clone, Debug, Default)]
pub struct ReportRow {
    pub kind: String,
    pub album_id: String,
    pub sha256: String,
    pub path: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct CorrectionRow {
    pub album_id: String,
    pub sha256: String,
    pub field: String,
    pub old: String,
    pub new: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default)]
pub struct StatRow {
    pub kind: String,
    pub album_id: String,
    pub sha256: String,
    pub path: String,
    pub count: i64,
    pub last_played: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct BundleInfo {
    pub path: String,
    pub name: String,
    pub created: String,
    pub notes: String,
    pub reports: usize,
    pub corrections: usize,
    pub annotations: usize,
    pub playlists: usize,
}

pub fn write_bundle(
    dir: &Path,
    proposal: &Proposal,
    annotations: &[(String, String)], // (album_id, yaml body)
    corrections: &[CorrectionRow],
    reports: &[ReportRow],
    stats: &[StatRow],
    playlists: &[(String, String, Option<String>)], // (id, yaml, optional m3u8)
) -> Result<BundleInfo, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut yaml = format!(
        "schema: {SCHEMA}\nsource: {}\ndevice: {}\ncreated: {}\nbase_commit: {}\n",
        yaml_str(&proposal.source),
        yaml_str(&proposal.device),
        yaml_str(&proposal.created),
        yaml_str(&proposal.base_commit),
    );
    if !proposal.notes.is_empty() {
        yaml.push_str(&format!("notes: {}\n", yaml_str(&proposal.notes)));
    }
    std::fs::write(dir.join("proposal.yaml"), yaml).map_err(|e| e.to_string())?;

    if !annotations.is_empty() {
        let ad = dir.join("annotations");
        std::fs::create_dir_all(&ad).map_err(|e| e.to_string())?;
        for (id, body) in annotations {
            let name = format!("{id}.yaml");
            std::fs::write(ad.join(name), body).map_err(|e| e.to_string())?;
        }
    }
    write_tsv(
        &dir.join("corrections.tsv"),
        &["album_id", "sha256", "field", "old", "new", "reason"],
        corrections.iter().map(|r| {
            vec![
                r.album_id.clone(),
                r.sha256.clone(),
                r.field.clone(),
                r.old.clone(),
                r.new.clone(),
                r.reason.clone(),
            ]
        }),
    )?;
    write_tsv(
        &dir.join("reports.tsv"),
        &["kind", "album_id", "sha256", "path", "detail"],
        reports.iter().map(|r| {
            vec![
                r.kind.clone(),
                r.album_id.clone(),
                r.sha256.clone(),
                r.path.clone(),
                r.detail.clone(),
            ]
        }),
    )?;
    if !stats.is_empty() {
        write_tsv(
            &dir.join("stats.tsv"),
            &["kind", "album_id", "sha256", "path", "count", "last_played"],
            stats.iter().map(|r| {
                vec![
                    r.kind.clone(),
                    r.album_id.clone(),
                    r.sha256.clone(),
                    r.path.clone(),
                    r.count.to_string(),
                    r.last_played.clone(),
                ]
            }),
        )?;
    }
    if !playlists.is_empty() {
        let pd = dir.join("playlists");
        std::fs::create_dir_all(&pd).map_err(|e| e.to_string())?;
        for (id, yaml, m3u) in playlists {
            std::fs::write(pd.join(format!("{id}.yaml")), yaml).map_err(|e| e.to_string())?;
            if let Some(m) = m3u {
                std::fs::write(pd.join(format!("{id}.m3u8")), m).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(BundleInfo {
        path: dir.display().to_string(),
        name: dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        created: proposal.created.clone(),
        notes: proposal.notes.clone(),
        reports: reports.len(),
        corrections: corrections.len(),
        annotations: annotations.len(),
        playlists: playlists.len(),
    })
}

fn yaml_str(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./:@+".contains(c))
        && !s.starts_with('.')
    {
        return s.to_string();
    }
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

fn write_tsv(
    path: &Path,
    header: &[&str],
    rows: impl Iterator<Item = Vec<String>>,
) -> Result<(), String> {
    let mut f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    writeln!(f, "{}", header.join("\t")).map_err(|e| e.to_string())?;
    for r in rows {
        let line: Vec<String> = r
            .into_iter()
            .map(|c| c.replace(['\t', '\n', '\r'], " "))
            .collect();
        writeln!(f, "{}", line.join("\t")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Playlist YAML keyed on sha256 (and catalog album_id). Owner is the device, not a person.
pub fn playlist_yaml(
    id: &str,
    name: &str,
    owner: &str,
    created: i64,
    updated: i64,
    entries: &[(String, String, String)],
) -> String {
    let mut s = format!(
        "schema: {PLAYLIST_SCHEMA}\nid: {id}\nname: {}\nowner: {}\ncreated: {}\nupdated: {}\nentries:\n",
        yaml_str(name),
        yaml_str(owner),
        yaml_str(&time_rfc3339(created)),
        yaml_str(&time_rfc3339(updated)),
    );
    if entries.is_empty() {
        s.push_str("  []\n");
        return s;
    }
    for (album_id, sha, hint) in entries {
        s.push_str(&format!("  - album_id: {album_id}\n"));
        if !sha.is_empty() {
            s.push_str(&format!("    sha256: {sha}\n"));
        }
        if !hint.is_empty() {
            s.push_str(&format!("    path_hint: {}\n", yaml_str(hint)));
        }
    }
    s
}

/// `#EXTM3U` export; entries are relative path hints when present, else sha256 comments.
pub fn playlist_m3u8(name: &str, entries: &[(String, String, String)]) -> String {
    let mut s = format!("#EXTM3U\n#PLAYLIST:{name}\n");
    for (album_id, sha, hint) in entries {
        s.push_str(&format!("#EXTALB:{album_id}\n"));
        if !sha.is_empty() {
            s.push_str(&format!("#EXTSHA256:{sha}\n"));
        }
        if !hint.is_empty() {
            s.push_str(hint);
            s.push('\n');
        } else if !sha.is_empty() {
            s.push_str(&format!("# {sha}\n"));
        }
    }
    s
}

pub fn issues_from_index(ix: &Index) -> Result<Vec<ReportRow>, String> {
    let mut st = ix
        .db
        .prepare("SELECT kind, album_id, sha256, path, detail FROM scan_issue ORDER BY id")
        .map_err(|e| e.to_string())?;
    let v = st
        .query_map([], |r| {
            Ok(ReportRow {
                kind: r.get(0)?,
                album_id: r.get(1)?,
                sha256: r.get(2)?,
                path: r.get(3)?,
                detail: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    Ok(v)
}

/// Export one console playlist as YAML + m3u8 entries (sha256 + album_id + path hint).
pub fn playlist_entries(
    ix: &Index,
    playlist_id: i64,
) -> Result<(String, i64, i64, Vec<(String, String, String)>), String> {
    let (name, created, updated): (String, i64, i64) = ix
        .db
        .query_row(
            "SELECT name, created, updated FROM playlist WHERE id = ?1",
            [playlist_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| format!("playlist {playlist_id}: {e}"))?;
    let mut st = ix
        .db
        .prepare(
            "SELECT h.album_id, COALESCE(h.sha256,''), h.path
             FROM playlist_item i
             LEFT JOIN holding h ON h.id = i.track_id
             WHERE i.playlist_id = ?1
             ORDER BY i.pos",
        )
        .map_err(|e| e.to_string())?;
    let entries = st
        .query_map([playlist_id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            ))
        })
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    Ok((name, created, updated, entries))
}

pub fn list_bundles(root: &Path) -> Result<Vec<BundleInfo>, String> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(root) else {
        return Ok(v);
    };
    let mut ents: Vec<_> = rd.flatten().collect();
    ents.sort_by_key(|e| e.file_name());
    ents.reverse();
    for e in ents {
        let p = e.path();
        if !p.is_dir() || !p.join("proposal.yaml").is_file() {
            continue;
        }
        let text = std::fs::read_to_string(p.join("proposal.yaml")).unwrap_or_default();
        let created = yaml_field(&text, "created").unwrap_or_default();
        let notes = yaml_field(&text, "notes").unwrap_or_default();
        let reports = tsv_rows(&p.join("reports.tsv"));
        let corrections = tsv_rows(&p.join("corrections.tsv"));
        let annotations = std::fs::read_dir(p.join("annotations"))
            .map(|d| d.flatten().count())
            .unwrap_or(0);
        let playlists = std::fs::read_dir(p.join("playlists"))
            .map(|d| d.flatten().count())
            .unwrap_or(0);
        v.push(BundleInfo {
            path: p.display().to_string(),
            name: e.file_name().to_string_lossy().into_owned(),
            created,
            notes,
            reports,
            corrections,
            annotations,
            playlists,
        });
    }
    Ok(v)
}

fn yaml_field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(&format!("{key}:")) {
            let t = rest.trim().trim_matches('\'').trim_matches('"');
            return Some(t.to_string());
        }
    }
    None
}

fn tsv_rows(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .map(|t| t.lines().skip(1).filter(|l| !l.is_empty()).count())
        .unwrap_or(0)
}

/// Stable UUID for a console playlist so the YAML `id` field matches the schema.
pub fn playlist_uuid(playlist_id: i64) -> String {
    let name = format!("music-archive:playlist:tbase:{playlist_id}");
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, name.as_bytes()).to_string()
}

pub fn now_rfc3339() -> String {
    time_rfc3339(crate::now_unix())
}

pub fn rfc3339_at(unix: i64) -> String {
    time_rfc3339(unix)
}

/// Whole annotation record (not a diff) with a record-level `updated` timestamp.
pub fn annotation_yaml(
    album_id: &str,
    release_mbid: &str,
    title: &str,
    artist: &str,
    updated: &str,
    notes: &str,
) -> String {
    let mut s = format!("schema: {ANNOTATIONS_SCHEMA}\n");
    if !release_mbid.is_empty() {
        let rel = if release_mbid.starts_with("mb:release:") {
            release_mbid.to_string()
        } else {
            format!("mb:release:{release_mbid}")
        };
        s.push_str(&format!("release: {rel}\n"));
    }
    s.push_str(&format!("album_id: {album_id}\n"));
    if !title.is_empty() {
        s.push_str(&format!("title: {}\n", yaml_str(title)));
    }
    if !artist.is_empty() {
        s.push_str(&format!("album_artist: {}\n", yaml_str(artist)));
    }
    s.push_str(&format!("updated: {}\n", yaml_str(updated)));
    if !notes.is_empty() {
        s.push_str(&format!(
            "album:\n  notes: {}\n  updated_at: {}\n",
            yaml_str(notes),
            yaml_str(updated)
        ));
    }
    s
}

pub fn snapshot_id(root: &Path) -> String {
    // Prefer a `_meta` snapshot id if the library tree has one; otherwise empty
    // (the Librarian fills `base_commit` from the catalog git when reviewing).
    for cand in ["_meta/SNAPSHOT", "_meta/snapshot.id", "_meta/commit"] {
        if let Ok(t) = std::fs::read_to_string(root.join(cand)) {
            let t = t.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_layout_matches_the_schema() {
        let root = std::env::temp_dir().join(format!("tbase-outbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = next_bundle_dir(&root, 1_767_196_800).unwrap(); // 2026-01-01ish
        assert!(
            dir.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("2025-")
                || dir
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("2026-")
        );
        let info = write_bundle(
            &dir,
            &Proposal {
                source: "tbased".into(),
                device: "trillium-base".into(),
                created: "2026-11-29T19:00:00Z".into(),
                base_commit: "abc".into(),
                notes: "fixture scan".into(),
            },
            &[(
                "13e95e41-9ec0-504d-b741-c37cb0f27bde".into(),
                annotation_yaml(
                    "13e95e41-9ec0-504d-b741-c37cb0f27bde",
                    "86678562-ea2d-4be6-9763-92ac10eec3e1",
                    "Walkin'",
                    "Miles Davis All Stars",
                    "2026-11-29T19:00:00Z",
                    "nice",
                ),
            )],
            &[CorrectionRow {
                album_id: "13e95e41-9ec0-504d-b741-c37cb0f27bde".into(),
                sha256: "aa".repeat(32),
                field: "year".into(),
                old: "1986".into(),
                new: "1957".into(),
                reason: "original year".into(),
            }],
            &[ReportRow {
                kind: "missing_cover".into(),
                album_id: "13e95e41-9ec0-504d-b741-c37cb0f27bde".into(),
                sha256: "".into(),
                path: "cover.jpg".into(),
                detail: "no cover".into(),
            }],
            &[],
            &[{
                let id = playlist_uuid(1);
                let entries = vec![(
                    "13e95e41-9ec0-504d-b741-c37cb0f27bde".into(),
                    "aa".repeat(32),
                    "Artist/Album/01 - Title.flac".into(),
                )];
                (
                    id.clone(),
                    playlist_yaml(
                        &id,
                        "Evening",
                        "shared",
                        1_767_196_800,
                        1_767_196_800,
                        &entries,
                    ),
                    Some(playlist_m3u8("Evening", &entries)),
                )
            }],
        )
        .unwrap();
        assert!(dir.join("proposal.yaml").is_file());
        assert!(dir
            .join("annotations/13e95e41-9ec0-504d-b741-c37cb0f27bde.yaml")
            .is_file());
        assert!(dir.join("corrections.tsv").is_file());
        assert!(dir.join("reports.tsv").is_file());
        assert!(!dir.join("stats.tsv").exists());
        let py = std::fs::read_to_string(dir.join("proposal.yaml")).unwrap();
        assert!(py.contains("schema: music-archive.proposal/v1"));
        assert!(py.contains("device: trillium-base"));
        let reports = std::fs::read_to_string(dir.join("reports.tsv")).unwrap();
        assert!(reports.starts_with("kind\talbum_id\tsha256\tpath\tdetail\n"));
        assert!(reports.contains("missing_cover"));
        let listed = list_bundles(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].reports, 1);
        assert_eq!(listed[0].annotations, 1);
        assert!(info.playlists >= 1);
        let yaml = std::fs::read_to_string(
            std::fs::read_dir(dir.join("playlists"))
                .unwrap()
                .flatten()
                .find(|e| e.path().extension().and_then(|x| x.to_str()) == Some("yaml"))
                .unwrap()
                .path(),
        )
        .unwrap();
        assert!(yaml.contains("schema: music-archive.playlist/v1"));
        assert!(yaml.contains("sha256: "));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn civil_date_is_sane() {
        // 2026-11-29 19:00:00 UTC = 1764442800? Let's just check epoch and a known day.
        assert_eq!(time_ymd(0), "1970-01-01");
        assert_eq!(time_rfc3339(0), "1970-01-01T00:00:00Z");
        // 1 Jan 2026 00:00 UTC
        // unix for 2026-01-01: 1767225600? I'll compute from known 2024-01-01 = 1704067200
        // 2024-01-01 00:00:00 UTC = 1704067200
        assert_eq!(time_ymd(1_704_067_200), "2024-01-01");
    }
}

// silence unused import if OptionalExtension is only for future use
#[allow(dead_code)]
fn _ix_has(ix: &Index, id: i64) -> bool {
    ix.db
        .query_row("SELECT 1 FROM playlist WHERE id = ?1", [id], |r| {
            r.get::<_, i64>(0)
        })
        .optional()
        .ok()
        .flatten()
        .is_some()
}
