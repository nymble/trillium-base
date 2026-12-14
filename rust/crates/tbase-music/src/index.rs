// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The SQLite index and its read API (albums, artists, songs, search, takes, streams,
//! playlists). One connection per thread; WAL lets the console read during a scan.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;
use std::path::Path;

pub struct Index {
    pub db: Connection,
    pub identity: crate::identity::IdentityMap,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Album {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub artist_id: i64,
    pub year: i64,
    pub genre: String,
    pub tracks: i64,
    pub duration: f64,
    pub art: String,
    pub format: String,
    pub collection: String,
    pub source_id: String,
    pub mbid: String,
    #[serde(default)]
    pub catalog_id: String,
    #[serde(default)]
    pub match_kind: String,
    #[serde(default)]
    pub edition: String,
    #[serde(default)]
    pub album_group: String,
    #[serde(default)]
    pub group_id: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub editions: Vec<AlbumEdition>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct AlbumEdition {
    pub id: i64,
    #[serde(default)]
    pub catalog_id: String,
    pub year: i64,
    #[serde(default)]
    pub edition: String,
    #[serde(default)]
    pub format: String,
    pub tracks: i64,
    pub duration: f64,
    #[serde(default)]
    pub source_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Track {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub artist_id: i64,
    pub album: String,
    pub album_id: i64,
    pub disc: i64,
    pub no: i64,
    pub duration: f64,
    pub art: String,
    pub codec: String,
    pub sample_rate: i64,
    pub bit_depth: i64,
    pub mb_recording: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Artist {
    pub id: i64,
    pub name: String,
    pub albums: i64,
    pub tracks: i64,
    pub art: String,
    pub mbid: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Take {
    pub id: String,
    pub title: String,
    pub session: String,
    pub created: String,
    pub created_unix: i64,
    pub duration: f64,
    pub scene: String,
    pub source: String,
    pub role: String,
    pub filed: bool,
    pub rights: String,
    pub sample_rate: i64,
    pub channels: i64,
    pub codec: String,
    pub source_id: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Stream {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub source_id: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub count: i64,
    pub duration: f64,
    pub art: String,
    pub updated: i64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PlaylistItem {
    pub pos: i64,
    pub kind: String,
    pub title: String,
    pub subtitle: String,
    pub duration: f64,
    pub art: String,
    pub track_id: Option<i64>,
    pub take_id: Option<String>,
    pub url: Option<String>,
    pub missing: bool,
}

/// Something that can be queued: what the queue shows for a URI MPD reports back.
#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct Playable {
    pub kind: String, // track | take | stream
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub album_id: i64,
    pub art: String,
    pub duration: f64,
    pub uri: String,
    /// Codec as indexed (FLAC, MP3, AAC/ALAC, ...); empty when unknown. Set by lookup_uri.
    pub codec: String,
    /// Average bitrate in kbit/s as indexed; 0 when unknown. Set by lookup_uri.
    pub bitrate: i64,
    /// Release year from the catalog or tags; 0 when unknown. Set by lookup_uri.
    pub year: i64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Stats {
    pub albums: i64,
    pub artists: i64,
    pub tracks: i64,
    pub takes: i64,
    pub streams: i64,
    pub playlists: i64,
    pub holdings: i64,
    pub errors: i64,
    pub duration: f64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct SearchResult {
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub tracks: Vec<Track>,
    pub takes: Vec<Take>,
    pub streams: Vec<Stream>,
}

/// Lean album-grid payload: metadata plus holding badges, no per-track rows.
#[derive(Debug, Clone)]
pub struct AlbumList {
    pub albums: Vec<serde_json::Value>,
    pub total: i64,
    pub offset: i64,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct LocationRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub state: String,
    pub format: String,
    pub cached: i64,
}

/// True when this release belongs to `source_id` (?1).
const SOURCE_PRED: &str = "r.source_id = ?1
               OR EXISTS (SELECT 1 FROM track t JOIN holding h ON h.id = t.id WHERE t.release_id = r.id AND h.source_id = ?1)
               OR EXISTS (SELECT 1 FROM release_holding rh JOIN holding h ON h.id = rh.holding_id WHERE rh.release_id = r.id AND h.source_id = ?1)
               OR (r.album_id != '' AND EXISTS (SELECT 1 FROM holding h WHERE h.album_id = r.album_id AND h.source_id = ?1))";

const ALBUM_SQL: &str = "SELECT r.id, r.title, a.name, r.artist_id, r.year, r.genre, r.tracks, r.duration, r.art, r.format, r.collection, r.source_id, r.mbid, COALESCE(r.album_id,''), COALESCE(r.match_kind,''), COALESCE(r.edition,''), COALESCE(r.album_group,''), COALESCE(r.group_id,0) FROM release r JOIN artist a ON a.id = r.artist_id";
const TRACK_SQL: &str = "SELECT t.id, t.title, a.name, t.artist_id, r.title, t.release_id, t.disc, t.no, t.duration, r.art, h.codec, h.sample_rate, h.bit_depth, t.mb_recording FROM track t JOIN artist a ON a.id = t.artist_id JOIN release r ON r.id = t.release_id JOIN holding h ON h.id = t.id";
const TAKE_SQL: &str = "SELECT k.id, k.title, k.session, k.created, k.created_unix, k.duration, k.scene, k.source, k.role, k.filed, k.rights, h.sample_rate, h.channels, h.codec, h.source_id FROM take k JOIN holding h ON h.id = k.holding_id";
const ARTIST_SQL: &str = "SELECT a.id, a.name, (SELECT COUNT(DISTINCT CASE WHEN r.group_id != 0 THEN r.group_id ELSE r.id END) FROM release r WHERE r.artist_id = a.id), (SELECT COUNT(*) FROM track t WHERE t.artist_id = a.id), COALESCE((SELECT r.art FROM release r WHERE r.artist_id = a.id AND r.art != '' ORDER BY r.year, r.sort_title LIMIT 1), ''), a.mbid FROM artist a";

fn album_row(r: &Row) -> rusqlite::Result<Album> {
    Ok(Album {
        id: r.get(0)?,
        title: r.get(1)?,
        artist: r.get(2)?,
        artist_id: r.get(3)?,
        year: r.get(4)?,
        genre: r.get(5)?,
        tracks: r.get(6)?,
        duration: r.get(7)?,
        art: r.get(8)?,
        format: r.get(9)?,
        collection: r.get(10)?,
        source_id: r.get(11)?,
        mbid: r.get(12)?,
        catalog_id: r.get(13).unwrap_or_default(),
        match_kind: r.get(14).unwrap_or_default(),
        edition: r.get(15).unwrap_or_default(),
        album_group: r.get(16).unwrap_or_default(),
        group_id: r.get(17).unwrap_or_default(),
        editions: vec![],
    })
}

fn location_json(l: &LocationRow) -> serde_json::Value {
    serde_json::json!({
        "id": l.id,
        "name": l.name,
        "kind": l.kind,
        "state": l.state,
        "format": l.format,
    })
}

/// Compact album-grid JSON: the fields the tile (and `tbasectl music albums`) needs,
/// without MusicBrainz ids, catalog ids, or a full copy of every edition.
fn album_grid_json(a: &Album, av: &str, locs: &[LocationRow]) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), serde_json::json!(a.id));
    m.insert("title".into(), serde_json::json!(a.title));
    m.insert("artist".into(), serde_json::json!(a.artist));
    if a.year != 0 {
        m.insert("year".into(), serde_json::json!(a.year));
    }
    if a.tracks != 0 {
        m.insert("tracks".into(), serde_json::json!(a.tracks));
    }
    if a.duration > 0.0 {
        m.insert(
            "duration".into(),
            serde_json::json!((a.duration * 1000.0).round() / 1000.0),
        );
    }
    if !a.art.is_empty() {
        m.insert("art".into(), serde_json::json!(a.art));
    }
    if !a.format.is_empty() {
        m.insert("format".into(), serde_json::json!(a.format));
    }
    if !av.is_empty() {
        m.insert("availability".into(), serde_json::json!(av));
    }
    if a.match_kind == "title" {
        m.insert("match_kind".into(), serde_json::json!("title"));
    }
    if !locs.is_empty() {
        m.insert(
            "locations".into(),
            serde_json::json!(locs
                .iter()
                .map(|l| serde_json::json!({
                    "id": l.id,
                    "name": l.name,
                    "format": l.format,
                }))
                .collect::<Vec<_>>()),
        );
    }
    if a.editions.len() > 1 {
        m.insert(
            "editions".into(),
            serde_json::json!(a
                .editions
                .iter()
                .map(|e| {
                    let mut em = serde_json::Map::new();
                    em.insert("id".into(), serde_json::json!(e.id));
                    if e.year != 0 {
                        em.insert("year".into(), serde_json::json!(e.year));
                    }
                    if !e.edition.is_empty() {
                        em.insert("edition".into(), serde_json::json!(e.edition));
                    }
                    if !e.format.is_empty() {
                        em.insert("format".into(), serde_json::json!(e.format));
                    }
                    serde_json::Value::Object(em)
                })
                .collect::<Vec<_>>()),
        );
    } else {
        let label = if !a.edition.is_empty() {
            a.edition.clone()
        } else if let Some(e) = a.editions.first() {
            [
                if e.year != 0 {
                    e.year.to_string()
                } else {
                    String::new()
                },
                e.edition.clone(),
                e.format.clone(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
        } else {
            String::new()
        };
        if !label.is_empty() {
            m.insert("edition".into(), serde_json::json!(label));
        }
    }
    serde_json::Value::Object(m)
}

fn edition_of(a: &Album) -> AlbumEdition {
    AlbumEdition {
        id: a.id,
        catalog_id: a.catalog_id.clone(),
        year: a.year,
        edition: a.edition.clone(),
        format: a.format.clone(),
        tracks: a.tracks,
        duration: a.duration,
        source_id: a.source_id.clone(),
        locations: vec![],
    }
}

fn pick_primary(editions: &[Album]) -> &Album {
    editions
        .iter()
        .min_by_key(|a| {
            let lossless = if format_is_lossless(&a.format) { 0 } else { 1 };
            let tracks = -a.tracks;
            let year = if a.year > 0 { a.year } else { i64::MAX };
            (lossless, tracks, year, a.id)
        })
        .unwrap_or(&editions[0])
}

fn format_is_lossless(fmt: &str) -> bool {
    let u = fmt.to_ascii_uppercase();
    u.contains("FLAC") || u.contains("ALAC") || u.contains("WAV") || u.contains("AIFF")
}

/// Collapse Librarian `album_group` editions into one album, keeping each album_id
/// as an edition. Title-matched albums (no album_group) are left as they are.
fn present_albums(albums: Vec<Album>) -> Vec<Album> {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<i64, Vec<Album>> = BTreeMap::new();
    let mut order: Vec<i64> = Vec::new();
    for a in albums {
        let gid = if a.group_id != 0 { a.group_id } else { a.id };
        if !groups.contains_key(&gid) {
            order.push(gid);
        }
        groups.entry(gid).or_default().push(a);
    }
    let mut out = Vec::with_capacity(order.len());
    for gid in order {
        let mut eds = groups.remove(&gid).unwrap_or_default();
        if eds.len() == 1 && eds[0].album_group.is_empty() {
            out.push(eds.pop().unwrap());
            continue;
        }
        eds.sort_by_key(|a| {
            (
                if a.year > 0 { a.year } else { i64::MAX },
                a.edition.clone(),
                a.id,
            )
        });
        let primary = pick_primary(&eds).clone();
        let mut album = primary.clone();
        album.id = if primary.group_id != 0 {
            primary.group_id
        } else {
            gid
        };
        album.group_id = album.id;
        if let Some(y) = eds.iter().map(|a| a.year).filter(|y| *y > 0).min() {
            album.year = y;
        }
        if let Some(base) = eds
            .iter()
            .map(|a| crate::title::split_edition(&a.title).0)
            .min_by_key(|s| s.len())
        {
            if !base.is_empty() {
                album.title = base;
            }
        }
        if eds.iter().any(|a| !a.album_group.is_empty()) {
            album.match_kind = "album_group".into();
            if album.album_group.is_empty() {
                if let Some(g) = eds
                    .iter()
                    .map(|a| a.album_group.clone())
                    .find(|g| !g.is_empty())
                {
                    album.album_group = g;
                }
            }
        }
        album.edition = String::new();
        album.editions = eds.iter().map(edition_of).collect();
        // Prefer a compact format summary when editions differ.
        let fmts: Vec<String> = {
            let mut v: Vec<String> = eds
                .iter()
                .map(|a| a.format.clone())
                .filter(|s| !s.is_empty())
                .collect();
            v.sort();
            v.dedup();
            v
        };
        if fmts.len() > 1 {
            album.format = fmts.join(" / ");
        }
        out.push(album);
    }
    out
}

fn track_row(r: &Row) -> rusqlite::Result<Track> {
    Ok(Track {
        id: r.get(0)?,
        title: r.get(1)?,
        artist: r.get(2)?,
        artist_id: r.get(3)?,
        album: r.get(4)?,
        album_id: r.get(5)?,
        disc: r.get(6)?,
        no: r.get(7)?,
        duration: r.get(8)?,
        art: r.get(9)?,
        codec: r.get(10)?,
        sample_rate: r.get(11)?,
        bit_depth: r.get(12)?,
        mb_recording: r.get(13)?,
    })
}
fn take_row(r: &Row) -> rusqlite::Result<Take> {
    Ok(Take {
        id: r.get(0)?,
        title: r.get(1)?,
        session: r.get(2)?,
        created: r.get(3)?,
        created_unix: r.get(4)?,
        duration: r.get(5)?,
        scene: r.get(6)?,
        source: r.get(7)?,
        role: r.get(8)?,
        filed: r.get::<_, i64>(9)? != 0,
        rights: r.get(10)?,
        sample_rate: r.get(11)?,
        channels: r.get(12)?,
        codec: r.get(13)?,
        source_id: r.get(14)?,
    })
}
fn artist_row(r: &Row) -> rusqlite::Result<Artist> {
    Ok(Artist {
        id: r.get(0)?,
        name: r.get(1)?,
        albums: r.get(2)?,
        tracks: r.get(3)?,
        art: r.get(4)?,
        mbid: r.get(5)?,
    })
}
fn stream_row(r: &Row) -> rusqlite::Result<Stream> {
    Ok(Stream {
        id: r.get(0)?,
        name: r.get(1)?,
        url: r.get(2)?,
        source_id: r.get(3)?,
    })
}

type R<T> = Result<T, String>;
fn e(x: rusqlite::Error) -> String {
    x.to_string()
}

/// FTS5 prefix query from free text: every word must match the start of a token.
pub fn fts_query(q: &str) -> Option<String> {
    let toks: Vec<String> = q
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .take(8)
        .map(|t| format!("\"{}\"*", t.to_lowercase()))
        .collect();
    if toks.is_empty() {
        None
    } else {
        Some(toks.join(" "))
    }
}

fn migrate_v2(db: &Connection) -> R<()> {
    // Existing v1 databases: CREATE TABLE IF NOT EXISTS left the old columns in place.
    for sql in [
        "ALTER TABLE holding ADD COLUMN album_id TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE holding ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE holding ADD COLUMN last_used INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE holding ADD COLUMN cached INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE release ADD COLUMN album_id TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE source ADD COLUMN library_id TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE source ADD COLUMN role TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE source ADD COLUMN address_hint TEXT NOT NULL DEFAULT ''",
    ] {
        if let Err(err) = db.execute(sql, []) {
            let m = err.to_string();
            if !m.contains("duplicate column") {
                return Err(m);
            }
        }
    }
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS holding_sha256 ON holding(sha256);
         CREATE INDEX IF NOT EXISTS holding_album ON holding(album_id);
         CREATE INDEX IF NOT EXISTS release_album ON release(album_id);
         CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS scan_issue (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           kind TEXT NOT NULL, album_id TEXT NOT NULL DEFAULT '',
           sha256 TEXT NOT NULL DEFAULT '', path TEXT NOT NULL DEFAULT '',
           detail TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL
         );",
    )
    .map_err(e)?;
    Ok(())
}

fn migrate_v3(db: &Connection) -> R<()> {
    for sql in [
        "ALTER TABLE release ADD COLUMN match_kind TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE release ADD COLUMN edition TEXT NOT NULL DEFAULT ''",
    ] {
        if let Err(err) = db.execute(sql, []) {
            let m = err.to_string();
            if !m.contains("duplicate column") {
                return Err(m);
            }
        }
    }
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS album_unmerge (
           key TEXT PRIMARY KEY,
           at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS release_holding (
           release_id INTEGER NOT NULL,
           holding_id INTEGER NOT NULL,
           PRIMARY KEY (release_id, holding_id)
         );",
    )
    .map_err(e)?;
    Ok(())
}

fn migrate_v4(db: &Connection) -> R<()> {
    for sql in [
        "ALTER TABLE release ADD COLUMN album_group TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE release ADD COLUMN group_id INTEGER NOT NULL DEFAULT 0",
    ] {
        if let Err(err) = db.execute(sql, []) {
            let m = err.to_string();
            if !m.contains("duplicate column") {
                return Err(m);
            }
        }
    }
    Ok(())
}

impl Index {
    pub fn open(path: &Path) -> R<Index> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|x| x.to_string())?;
        }
        let db = Connection::open(path).map_err(e)?;
        Self::init(db)
    }

    pub fn open_memory() -> R<Index> {
        Self::init(Connection::open_in_memory().map_err(e)?)
    }

    fn init(db: Connection) -> R<Index> {
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(e)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=OFF;",
        )
        .map_err(e)?;
        let from: i32 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap_or(0);
        db.execute_batch(crate::schema::SQL).map_err(e)?;
        if from > 0 && from < 2 {
            migrate_v2(&db)?;
        }
        if from < 3 {
            migrate_v3(&db)?;
        }
        if from < 4 {
            migrate_v4(&db)?;
        }
        // Indexes on columns added in v2. Must run after migrate_v2 on an existing
        // v1 file: CREATE TABLE IF NOT EXISTS leaves the old tables in place, so
        // putting these indexes in schema::SQL would fail before ALTER ran.
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS holding_sha256 ON holding(sha256);
             CREATE INDEX IF NOT EXISTS holding_album ON holding(album_id);
             CREATE INDEX IF NOT EXISTS release_album ON release(album_id);
             CREATE INDEX IF NOT EXISTS release_group ON release(group_id);
             CREATE INDEX IF NOT EXISTS release_album_group ON release(album_group);",
        )
        .map_err(e)?;
        if from != crate::schema::VERSION {
            db.pragma_update(None, "user_version", crate::schema::VERSION)
                .map_err(e)?;
        }
        Ok(Index {
            db,
            identity: crate::identity::load_default(),
        })
    }

    pub fn tables(&self) -> R<Vec<String>> {
        let mut st = self
            .db
            .prepare("SELECT name FROM sqlite_master WHERE type IN ('table') ORDER BY name")
            .map_err(e)?;
        let v = st
            .query_map([], |r| r.get(0))
            .map_err(e)?
            .flatten()
            .collect();
        Ok(v)
    }

    pub fn stats(&self) -> R<Stats> {
        let c = |sql: &str| -> R<i64> { self.db.query_row(sql, [], |r| r.get(0)).map_err(e) };
        Ok(Stats {
            albums: c("SELECT COUNT(DISTINCT CASE WHEN group_id != 0 THEN group_id ELSE id END) FROM release")?,
            artists: c("SELECT COUNT(DISTINCT artist_id) FROM release")?,
            tracks: c("SELECT COUNT(*) FROM track")?,
            takes: c("SELECT COUNT(*) FROM take")?,
            streams: c("SELECT COUNT(*) FROM stream")?,
            playlists: c("SELECT COUNT(*) FROM playlist")?,
            holdings: c("SELECT COUNT(*) FROM holding")?,
            errors: c("SELECT COUNT(*) FROM holding WHERE error != ''")?,
            duration: self
                .db
                .query_row("SELECT COALESCE(SUM(duration),0) FROM track", [], |r| {
                    r.get(0)
                })
                .map_err(e)?,
        })
    }

    pub fn albums(&self, sort: &str) -> R<Vec<Album>> {
        Ok(present_albums(self.albums_releases(sort)?))
    }

    fn albums_releases(&self, sort: &str) -> R<Vec<Album>> {
        let order = match sort {
            "title" => "r.sort_title, r.year",
            "year" => "r.year DESC, r.sort_title",
            "added" => "r.added DESC, r.sort_title",
            _ => "a.sort_name, r.year, r.sort_title",
        };
        let mut st = self
            .db
            .prepare(&format!("{ALBUM_SQL} ORDER BY {order}"))
            .map_err(e)?;
        let v = st
            .query_map([], album_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    /// Albums that have at least one holding (or the release row) in `source_id`.
    /// `None` or `"all"` returns the full catalog.
    pub fn albums_for_source(&self, sort: &str, source_id: Option<&str>) -> R<Vec<Album>> {
        let Some(sid) = source_id
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all")
        else {
            return self.albums_releases(sort);
        };
        let order = match sort {
            "title" => "r.sort_title, r.year",
            "year" => "r.year DESC, r.sort_title",
            "added" => "r.added DESC, r.sort_title",
            _ => "a.sort_name, r.year, r.sort_title",
        };
        let sql = format!("{ALBUM_SQL} WHERE {SOURCE_PRED} ORDER BY {order}");
        let mut st = self.db.prepare(&sql).map_err(e)?;
        let v = st
            .query_map(params![sid], album_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    /// One-shot album grid: holdings and availability in a handful of queries, no
    /// per-file `stat`. Availability is taken from source kind, `cached`, and source
    /// state (`ok` means a remote share is mounted). Paging is optional; `limit = None`
    /// returns the whole list. Editions of the same Librarian `album_group` appear as
    /// one album with year / edition / format badges.
    pub fn albums_list(
        &self,
        sort: &str,
        source_id: Option<&str>,
        limit: Option<i64>,
        offset: i64,
    ) -> R<AlbumList> {
        let all = present_albums(self.albums_for_source(sort, source_id)?);
        let total = all.len() as i64;
        let start = offset.max(0) as usize;
        let albums = if let Some(lim) = limit {
            let lim = lim.clamp(1, 10_000) as usize;
            if start >= all.len() {
                vec![]
            } else {
                all[start..(start + lim).min(all.len())].to_vec()
            }
        } else if start == 0 {
            all
        } else if start >= all.len() {
            vec![]
        } else {
            all[start..].to_vec()
        };
        let mut ids: Vec<i64> = Vec::new();
        for a in &albums {
            if a.editions.is_empty() {
                ids.push(a.id);
            } else {
                ids.extend(a.editions.iter().map(|e| e.id));
            }
        }
        let locmap = self.locations_for_releases(&ids)?;
        let mut list = Vec::with_capacity(albums.len());
        for mut a in albums {
            let mut all_locs: Vec<LocationRow> = Vec::new();
            if !a.editions.is_empty() {
                for ed in &mut a.editions {
                    let locs = locmap.get(&ed.id).cloned().unwrap_or_default();
                    ed.locations = locs.iter().map(location_json).collect();
                    for l in locs {
                        if !all_locs
                            .iter()
                            .any(|x| x.id == l.id && x.format == l.format)
                        {
                            all_locs.push(l);
                        }
                    }
                }
            } else if let Some(locs) = locmap.get(&a.id) {
                all_locs = locs.clone();
            }
            let av = availability_from_locs(&all_locs);
            list.push(album_grid_json(&a, &av, &all_locs));
        }
        Ok(AlbumList {
            albums: list,
            total,
            offset: start as i64,
            limit,
        })
    }

    /// Stable tag for the current index contents (counts and latest added row).
    pub fn revision(&self) -> R<String> {
        let (releases, holdings, added): (i64, i64, i64) = self
            .db
            .query_row(
                "SELECT (SELECT COUNT(*) FROM release),
                        (SELECT COUNT(*) FROM holding),
                        (SELECT COALESCE(MAX(added),0) FROM release)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(e)?;
        Ok(format!("{releases}-{holdings}-{added}"))
    }

    pub fn album_count_for_source(&self, source_id: &str) -> R<i64> {
        self.db
            .query_row(
                &format!("SELECT COUNT(DISTINCT CASE WHEN r.group_id != 0 THEN r.group_id ELSE r.id END) FROM release r WHERE {SOURCE_PRED}"),
                rusqlite::params![source_id],
                |r| r.get(0),
            )
            .map_err(e)
    }

    pub fn track_count_for_source(&self, source_id: &str) -> R<i64> {
        self.db
            .query_row(
                "SELECT COUNT(*) FROM track t JOIN holding h ON h.id = t.id WHERE h.source_id = ?1
                 OR (h.album_id != '' AND h.album_id IN (SELECT album_id FROM holding WHERE source_id = ?1 AND album_id != ''))",
                [source_id],
                |r| r.get(0),
            )
            .map_err(e)
    }

    pub fn album(&self, id: i64) -> R<Option<(Album, Vec<Track>)>> {
        let editions = self.editions_for_id(id)?;
        if editions.is_empty() {
            return Ok(None);
        }
        let selected = editions
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .unwrap_or_else(|| pick_primary(&editions).clone());
        let mut presented = present_albums(editions)
            .into_iter()
            .next()
            .ok_or_else(|| "internal: empty album group".to_string())?;
        presented.tracks = selected.tracks;
        presented.duration = selected.duration;
        presented.format = selected.format.clone();
        presented.year = selected.year;
        presented.edition = selected.edition.clone();
        presented.catalog_id = selected.catalog_id.clone();
        if !selected.art.is_empty() {
            presented.art = selected.art.clone();
        }
        let mut st = self
            .db
            .prepare(&format!(
                "{TRACK_SQL} WHERE t.release_id = ?1 ORDER BY t.disc, t.no, t.title"
            ))
            .map_err(e)?;
        let t = st
            .query_map([selected.id], track_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(Some((presented, t)))
    }

    pub fn release_ids_for(&self, id: i64) -> R<Vec<i64>> {
        Ok(self
            .editions_for_id(id)?
            .into_iter()
            .map(|a| a.id)
            .collect())
    }

    fn editions_for_id(&self, id: i64) -> R<Vec<Album>> {
        let seed = self
            .db
            .query_row(&format!("{ALBUM_SQL} WHERE r.id = ?1"), [id], album_row)
            .optional()
            .map_err(e)?;
        let gid = seed
            .as_ref()
            .map(|a| if a.group_id != 0 { a.group_id } else { a.id })
            .unwrap_or(id);
        let mut st = self
            .db
            .prepare(&format!(
                "{ALBUM_SQL} WHERE r.id = ?1 OR r.group_id = ?2 ORDER BY r.year, r.sort_title"
            ))
            .map_err(e)?;
        let v: Vec<Album> = st
            .query_map(params![id, gid], album_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        if !v.is_empty() {
            return Ok(v);
        }
        Ok(seed.into_iter().collect())
    }

    /// Album artists (Apple Music style: an artist appears once they have an album).
    pub fn artists(&self) -> R<Vec<Artist>> {
        let mut st = self
            .db
            .prepare(&format!("{ARTIST_SQL} WHERE EXISTS (SELECT 1 FROM release r WHERE r.artist_id = a.id) ORDER BY a.sort_name"))
            .map_err(e)?;
        let v = st
            .query_map([], artist_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    /// Album artists, optionally limited to those with an album in `source_id`.
    pub fn artists_for_source(&self, source_id: Option<&str>) -> R<Vec<Artist>> {
        let Some(sid) = source_id
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all")
        else {
            return self.artists();
        };
        let mut st = self
            .db
            .prepare(&format!(
                "{ARTIST_SQL} WHERE EXISTS (SELECT 1 FROM release r WHERE r.artist_id = a.id AND ({SOURCE_PRED})) ORDER BY a.sort_name"
            ))
            .map_err(e)?;
        let v = st
            .query_map(params![sid], artist_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    pub fn artist(&self, id: i64) -> R<Option<(Artist, Vec<Album>, Vec<Track>)>> {
        let a = self
            .db
            .query_row(&format!("{ARTIST_SQL} WHERE a.id = ?1"), [id], artist_row)
            .optional()
            .map_err(e)?;
        let Some(a) = a else { return Ok(None) };
        let mut st = self
            .db
            .prepare(&format!(
                "{ALBUM_SQL} WHERE r.artist_id = ?1 ORDER BY r.year, r.sort_title"
            ))
            .map_err(e)?;
        let albums = st
            .query_map([id], album_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        let mut st = self
            .db
            .prepare(&format!("{TRACK_SQL} WHERE t.artist_id = ?1 AND r.artist_id != ?1 ORDER BY r.sort_title, t.disc, t.no"))
            .map_err(e)?;
        let tracks = st
            .query_map([id], track_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(Some((a, present_albums(albums), tracks)))
    }

    pub fn tracks(&self, limit: i64, offset: i64) -> R<Vec<Track>> {
        let mut st = self
            .db
            .prepare(&format!(
                "{TRACK_SQL} ORDER BY t.title COLLATE NOCASE, a.sort_name LIMIT ?1 OFFSET ?2"
            ))
            .map_err(e)?;
        let v = st
            .query_map(params![limit, offset], track_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    /// Songs, optionally limited to holdings in `source_id`. `total` is the un-paged count.
    pub fn tracks_for_source(
        &self,
        source_id: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> R<(Vec<Track>, i64)> {
        let limit = limit.clamp(1, 5000);
        let offset = offset.max(0);
        let Some(sid) = source_id
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all")
        else {
            let total: i64 = self
                .db
                .query_row("SELECT COUNT(*) FROM track", [], |r| r.get(0))
                .map_err(e)?;
            return Ok((self.tracks(limit, offset)?, total));
        };
        let pred = "h.source_id = ?1 OR (h.album_id != '' AND h.album_id IN (SELECT album_id FROM holding WHERE source_id = ?1 AND album_id != ''))";
        let total: i64 = self
            .db
            .query_row(
                &format!("SELECT COUNT(*) FROM track t JOIN holding h ON h.id = t.id WHERE {pred}"),
                rusqlite::params![sid],
                |r| r.get(0),
            )
            .map_err(e)?;
        let mut st = self
            .db
            .prepare(&format!(
                "{TRACK_SQL} WHERE {pred} ORDER BY t.title COLLATE NOCASE, a.sort_name LIMIT ?2 OFFSET ?3"
            ))
            .map_err(e)?;
        let v = st
            .query_map(rusqlite::params![sid, limit, offset], track_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok((v, total))
    }

    pub fn track(&self, id: i64) -> R<Option<Track>> {
        self.db
            .query_row(&format!("{TRACK_SQL} WHERE t.id = ?1"), [id], track_row)
            .optional()
            .map_err(e)
    }

    pub fn takes(&self) -> R<Vec<Take>> {
        let mut st = self
            .db
            .prepare(&format!(
                "{TAKE_SQL} ORDER BY k.created_unix DESC, k.id DESC"
            ))
            .map_err(e)?;
        let v = st
            .query_map([], take_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    /// A take's file and the source it was found in (for moving it to the trash).
    pub fn take_file(&self, id: &str) -> R<Option<(String, String)>> {
        self.db
            .query_row("SELECT h.path, h.source_id FROM take k JOIN holding h ON h.id = k.holding_id WHERE k.id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(e)
    }

    pub fn take(&self, id: &str) -> R<Option<Take>> {
        self.db
            .query_row(&format!("{TAKE_SQL} WHERE k.id = ?1"), [id], take_row)
            .optional()
            .map_err(e)
    }

    pub fn streams(&self) -> R<Vec<Stream>> {
        let mut st = self
            .db
            .prepare("SELECT id, name, url, source_id FROM stream ORDER BY source_id, pos")
            .map_err(e)?;
        let v = st
            .query_map([], stream_row)
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    pub fn stream(&self, id: i64) -> R<Option<Stream>> {
        self.db
            .query_row(
                "SELECT id, name, url, source_id FROM stream WHERE id = ?1",
                [id],
                stream_row,
            )
            .optional()
            .map_err(e)
    }

    pub fn search(&self, q: &str, limit: i64) -> R<SearchResult> {
        let mut out = SearchResult::default();
        let Some(fq) = fts_query(q) else {
            return Ok(out);
        };
        let mut st = self
            .db
            .prepare("SELECT kind, ref FROM fts WHERE fts MATCH ?1 ORDER BY bm25(fts, 0, 0, 4.0, 2.0, 1.0, 0.5) LIMIT 400")
            .map_err(e)?;
        let hits: Vec<(String, String)> = st
            .query_map([fq], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(e)?
            .flatten()
            .collect();
        for (kind, rf) in hits {
            match kind.as_str() {
                "album" if (out.albums.len() as i64) < limit => {
                    if let Some((a, _)) = self.album(rf.parse().unwrap_or(0))? {
                        out.albums.push(a);
                    }
                }
                "artist" if (out.artists.len() as i64) < limit => {
                    if let Some((a, _, _)) = self.artist(rf.parse().unwrap_or(0))? {
                        out.artists.push(a);
                    }
                }
                "track" if (out.tracks.len() as i64) < limit => {
                    if let Some(t) = self.track(rf.parse().unwrap_or(0))? {
                        out.tracks.push(t);
                    }
                }
                "take" if (out.takes.len() as i64) < limit => {
                    if let Some(t) = self.take(&rf)? {
                        out.takes.push(t);
                    }
                }
                "stream" if (out.streams.len() as i64) < limit => {
                    if let Some(s) = self.stream(rf.parse().unwrap_or(0))? {
                        out.streams.push(s);
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    // ---- playable items (URIs handed to MPD) ------------------------------------------------

    pub fn path_of_holding(&self, id: i64) -> R<Option<String>> {
        self.db
            .query_row("SELECT path FROM holding WHERE id = ?1", [id], |r| r.get(0))
            .optional()
            .map_err(e)
    }

    /// Prefer a local (or cached) copy of the same sha256 / catalog album track that exists
    /// on disk; otherwise a mounted remote path; otherwise the original holding path.
    pub fn preferred_path_of_holding(&self, id: i64) -> R<Option<(i64, String)>> {
        let row: Option<(String, String, i64, i64)> = self
            .db
            .query_row(
                "SELECT COALESCE(sha256,''), COALESCE(album_id,''),
                        COALESCE((SELECT disc FROM track WHERE id = ?1), 0),
                        COALESCE((SELECT no FROM track WHERE id = ?1), 0)
                 FROM holding WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(e)?;
        let Some((sha, album_id, disc, no)) = row else {
            return Ok(None);
        };
        let mut cands: Vec<(i64, String, i64, String, i64)> = vec![];
        if !sha.is_empty() {
            let mut st = self
                .db
                .prepare(
                    "SELECT h.id, h.path, h.cached, s.kind, h.pinned
                     FROM holding h JOIN source s ON s.id = h.source_id
                     WHERE h.sha256 = ?1",
                )
                .map_err(e)?;
            cands = st
                .query_map([&sha], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .map_err(e)?
                .flatten()
                .collect();
        }
        if cands.is_empty() && !album_id.is_empty() {
            let mut st = self
                .db
                .prepare(
                    "SELECT h.id, h.path, h.cached, s.kind, h.pinned
                     FROM holding h JOIN source s ON s.id = h.source_id
                     JOIN track t ON t.id = h.id
                     WHERE h.album_id = ?1 AND t.disc = ?2 AND t.no = ?3",
                )
                .map_err(e)?;
            cands = st
                .query_map(params![album_id, disc, no], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .map_err(e)?
                .flatten()
                .collect();
        }
        let orig = self.path_of_holding(id)?;
        if cands.is_empty() {
            return Ok(orig.map(|p| (id, p)));
        }
        let score = |path: &str, cached: i64, kind: &str, pinned: i64| -> i32 {
            let exists = std::path::Path::new(path).is_file();
            let local = kind != "smb" || cached != 0;
            let mut s = 0;
            if exists {
                s += 100;
            }
            if local {
                s += 20;
            }
            if cached != 0 {
                s += 10;
            }
            if pinned != 0 {
                s += 1;
            }
            s
        };
        cands.sort_by_key(|c| std::cmp::Reverse(score(&c.1, c.2, &c.3, c.4)));
        if let Some((hid, path, _, _, _)) = cands.into_iter().next() {
            if std::path::Path::new(&path).is_file() || orig.as_deref() == Some(path.as_str()) {
                return Ok(Some((hid, path)));
            }
        }
        Ok(orig.map(|p| (id, p)))
    }

    pub fn track_playable(&self, id: i64) -> R<Option<Playable>> {
        let Some(t) = self.track(id)? else {
            return Ok(None);
        };
        let Some((hid, p)) = self.preferred_path_of_holding(id)? else {
            return Ok(None);
        };
        let _ = hid;
        Ok(Some(Playable {
            kind: "track".into(),
            id: t.id.to_string(),
            title: t.title,
            subtitle: format!("{} — {}", t.artist, t.album),
            album_id: t.album_id,
            art: t.art,
            duration: t.duration,
            uri: file_uri(&p),
            ..Default::default()
        }))
    }

    /// Fills codec, bitrate and release year for the holding behind `p` (Now Playing).
    fn with_format(&self, mut p: Playable, hid: i64) -> R<Playable> {
        let row: Option<(String, i64, i64)> = self
            .db
            .query_row(
                "SELECT h.codec, h.bitrate, COALESCE((SELECT r.year FROM track t JOIN release r ON r.id = t.release_id WHERE t.id = h.id), 0) FROM holding h WHERE h.id = ?1",
                [hid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(e)?;
        if let Some((codec, bitrate, year)) = row {
            p.codec = codec;
            p.bitrate = bitrate;
            p.year = year;
        }
        Ok(p)
    }

    pub fn take_playable(&self, id: &str) -> R<Option<Playable>> {
        let row: Option<(String, i64)> = self
            .db
            .query_row(
                "SELECT k.id, k.holding_id FROM take k WHERE k.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(e)?;
        let Some((_, hid)) = row else { return Ok(None) };
        let Some(t) = self.take(id)? else {
            return Ok(None);
        };
        let Some(p) = self.path_of_holding(hid)? else {
            return Ok(None);
        };
        Ok(Some(Playable {
            kind: "take".into(),
            id: t.id.clone(),
            title: t.title,
            subtitle: format!("Recording · {}", t.session),
            album_id: 0,
            art: String::new(),
            duration: t.duration,
            uri: file_uri(&p),
            ..Default::default()
        }))
    }

    pub fn stream_playable(&self, id: i64) -> R<Option<Playable>> {
        Ok(self.stream(id)?.map(|s| Playable {
            kind: "stream".into(),
            id: s.id.to_string(),
            title: s.name,
            subtitle: "Internet radio".into(),
            uri: s.url,
            ..Default::default()
        }))
    }

    pub fn album_playables(&self, id: i64) -> R<Vec<Playable>> {
        let Some((_, tracks)) = self.album(id)? else {
            return Ok(vec![]);
        };
        let mut v = vec![];
        for t in tracks {
            if let Some(p) = self.track_playable(t.id)? {
                v.push(p);
            }
        }
        Ok(v)
    }

    pub fn artist_playables(&self, id: i64) -> R<Vec<Playable>> {
        let Some((_, albums, tracks)) = self.artist(id)? else {
            return Ok(vec![]);
        };
        let mut v = vec![];
        for a in albums {
            v.extend(self.album_playables(a.id)?);
        }
        for t in tracks {
            if let Some(p) = self.track_playable(t.id)? {
                v.push(p);
            }
        }
        Ok(v)
    }

    pub fn playlist_playables(&self, id: i64) -> R<Vec<Playable>> {
        let mut v = vec![];
        for it in self.playlist_items(id)? {
            let p = match (&it.track_id, &it.take_id, &it.url) {
                (Some(t), _, _) => self.track_playable(*t)?,
                (_, Some(k), _) => self.take_playable(k)?,
                (_, _, Some(u)) => Some(Playable {
                    kind: "stream".into(),
                    title: it.title.clone(),
                    uri: u.clone(),
                    ..Default::default()
                }),
                _ => None,
            };
            if let Some(p) = p {
                v.push(p);
            }
        }
        Ok(v)
    }

    /// What the queue shows for a URI MPD reports (file:// path or stream URL).
    pub fn lookup_uri(&self, uri: &str) -> R<Option<Playable>> {
        if let Some(path) = path_from_uri(uri) {
            let row: Option<(i64, String)> = self
                .db
                .query_row(
                    "SELECT id, collection FROM holding WHERE path = ?1",
                    [&path],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(e)?;
            if let Some((hid, coll)) = row {
                let p = if coll == "recordings" {
                    let tid: Option<String> = self
                        .db
                        .query_row("SELECT id FROM take WHERE holding_id = ?1", [hid], |r| {
                            r.get(0)
                        })
                        .optional()
                        .map_err(e)?;
                    match tid {
                        Some(t) => self.take_playable(&t)?,
                        None => None,
                    }
                } else {
                    self.track_playable(hid)?
                };
                return p.map(|p| self.with_format(p, hid)).transpose();
            }
            return Ok(None);
        }
        let s: Option<Stream> = self
            .db
            .query_row(
                "SELECT id, name, url, source_id FROM stream WHERE url = ?1 LIMIT 1",
                [uri],
                stream_row,
            )
            .optional()
            .map_err(e)?;
        Ok(s.map(|s| Playable {
            kind: "stream".into(),
            id: s.id.to_string(),
            title: s.name,
            subtitle: "Internet radio".into(),
            uri: s.url,
            ..Default::default()
        }))
    }

    pub fn log_play(&self, kind: &str, rf: &str) -> R<()> {
        self.db
            .execute(
                "INSERT INTO play_event(at, kind, ref) VALUES (?1, ?2, ?3)",
                params![crate::now_unix(), kind, rf],
            )
            .map_err(e)?;
        if kind == "track" {
            if let Ok(id) = rf.parse::<i64>() {
                let _ = crate::cache::touch(self, id);
                if let Ok(Some((hid, _))) = self.preferred_path_of_holding(id) {
                    let _ = crate::cache::touch(self, hid);
                }
            }
        }
        Ok(())
    }

    // ---- playlists ----------------------------------------------------------------------------

    pub fn playlists(&self) -> R<Vec<Playlist>> {
        let mut st = self
            .db
            .prepare(
                "SELECT p.id, p.name, (SELECT COUNT(*) FROM playlist_item i WHERE i.playlist_id = p.id),
                        COALESCE((SELECT SUM(t.duration) FROM playlist_item i JOIN track t ON t.id = i.track_id WHERE i.playlist_id = p.id), 0),
                        COALESCE((SELECT r.art FROM playlist_item i JOIN track t ON t.id = i.track_id JOIN release r ON r.id = t.release_id
                                  WHERE i.playlist_id = p.id AND r.art != '' ORDER BY i.pos LIMIT 1), ''),
                        p.updated
                 FROM playlist p ORDER BY p.name COLLATE NOCASE",
            )
            .map_err(e)?;
        let v = st
            .query_map([], |r| {
                Ok(Playlist {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    count: r.get(2)?,
                    duration: r.get(3)?,
                    art: r.get(4)?,
                    updated: r.get(5)?,
                })
            })
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        Ok(v)
    }

    pub fn playlist(&self, id: i64) -> R<Option<Playlist>> {
        Ok(self.playlists()?.into_iter().find(|p| p.id == id))
    }

    pub fn playlist_create(&self, name: &str) -> R<i64> {
        let n = clean_name(name)?;
        let now = crate::now_unix();
        self.db
            .execute(
                "INSERT INTO playlist(name, created, updated) VALUES (?1, ?2, ?2)",
                params![n, now],
            )
            .map_err(e)?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn playlist_rename(&self, id: i64, name: &str) -> R<bool> {
        let n = clean_name(name)?;
        Ok(self
            .db
            .execute(
                "UPDATE playlist SET name = ?2, updated = ?3 WHERE id = ?1",
                params![id, n, crate::now_unix()],
            )
            .map_err(e)?
            > 0)
    }

    pub fn playlist_delete(&self, id: i64) -> R<bool> {
        self.db
            .execute("DELETE FROM playlist_item WHERE playlist_id = ?1", [id])
            .map_err(e)?;
        Ok(self
            .db
            .execute("DELETE FROM playlist WHERE id = ?1", [id])
            .map_err(e)?
            > 0)
    }

    pub fn playlist_items(&self, id: i64) -> R<Vec<PlaylistItem>> {
        let mut st = self
            .db
            .prepare("SELECT pos, track_id, take_id, url, title FROM playlist_item WHERE playlist_id = ?1 ORDER BY pos")
            .map_err(e)?;
        let raw: Vec<(i64, Option<i64>, Option<String>, Option<String>, String)> = st
            .query_map([id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        let mut out = vec![];
        for (pos, tr, tk, url, title) in raw {
            let mut it = PlaylistItem {
                pos,
                kind: String::new(),
                title: title.clone(),
                subtitle: String::new(),
                duration: 0.0,
                art: String::new(),
                track_id: tr,
                take_id: tk.clone(),
                url: url.clone(),
                missing: false,
            };
            if let Some(t) = tr {
                it.kind = "track".into();
                match self.track(t)? {
                    Some(t) => {
                        it.title = t.title;
                        it.subtitle = format!("{} — {}", t.artist, t.album);
                        it.duration = t.duration;
                        it.art = t.art;
                    }
                    None => it.missing = true,
                }
            } else if let Some(k) = tk {
                it.kind = "take".into();
                match self.take(&k)? {
                    Some(t) => {
                        it.title = t.title;
                        it.subtitle = format!("Recording · {}", t.session);
                        it.duration = t.duration;
                    }
                    None => it.missing = true,
                }
            } else {
                it.kind = "stream".into();
                it.subtitle = url.clone().unwrap_or_default();
            }
            out.push(it);
        }
        Ok(out)
    }

    /// Append items: `("track", "12")`, `("take", "pilab-rec-…")`, `("url", "https://…")`.
    pub fn playlist_add(&self, id: i64, items: &[(String, String, String)]) -> R<usize> {
        if self.playlist(id)?.is_none() {
            return Err("no such playlist".into());
        }
        let mut pos: i64 = self
            .db
            .query_row(
                "SELECT COALESCE(MAX(pos)+1, 0) FROM playlist_item WHERE playlist_id = ?1",
                [id],
                |r| r.get(0),
            )
            .map_err(e)?;
        let mut n = 0;
        for (kind, rf, title) in items {
            match kind.as_str() {
                "track" => {
                    let t: i64 = rf.parse().map_err(|_| "bad track id")?;
                    if self.track(t)?.is_none() {
                        return Err(format!("no track {t}"));
                    }
                    self.db.execute("INSERT INTO playlist_item(playlist_id, pos, track_id) VALUES (?1, ?2, ?3)", params![id, pos, t]).map_err(e)?;
                }
                "take" => {
                    if self.take(rf)?.is_none() {
                        return Err(format!("no take {rf}"));
                    }
                    self.db.execute("INSERT INTO playlist_item(playlist_id, pos, take_id) VALUES (?1, ?2, ?3)", params![id, pos, rf]).map_err(e)?;
                }
                "url" => {
                    if !crate::m3u::valid_url(rf) {
                        return Err("url must be http(s)".into());
                    }
                    self.db.execute("INSERT INTO playlist_item(playlist_id, pos, url, title) VALUES (?1, ?2, ?3, ?4)", params![id, pos, rf, title]).map_err(e)?;
                }
                _ => return Err(format!("unknown item kind {kind}")),
            }
            pos += 1;
            n += 1;
        }
        self.touch(id)?;
        Ok(n)
    }

    pub fn playlist_remove(&self, id: i64, pos: i64) -> R<bool> {
        let n = self
            .db
            .execute(
                "DELETE FROM playlist_item WHERE playlist_id = ?1 AND pos = ?2",
                params![id, pos],
            )
            .map_err(e)?;
        self.renumber(id)?;
        self.touch(id)?;
        Ok(n > 0)
    }

    pub fn playlist_move(&self, id: i64, from: i64, to: i64) -> R<bool> {
        let items = self.playlist_items(id)?;
        if from < 0 || to < 0 || from as usize >= items.len() || to as usize >= items.len() {
            return Ok(false);
        }
        let tx = self.db.unchecked_transaction().map_err(e)?;
        tx.execute(
            "UPDATE playlist_item SET pos = -1 WHERE playlist_id = ?1 AND pos = ?2",
            params![id, from],
        )
        .map_err(e)?;
        if from < to {
            tx.execute("UPDATE playlist_item SET pos = pos - 1 WHERE playlist_id = ?1 AND pos > ?2 AND pos <= ?3", params![id, from, to]).map_err(e)?;
        } else {
            tx.execute("UPDATE playlist_item SET pos = pos + 1 WHERE playlist_id = ?1 AND pos >= ?3 AND pos < ?2", params![id, from, to]).map_err(e)?;
        }
        tx.execute(
            "UPDATE playlist_item SET pos = ?2 WHERE playlist_id = ?1 AND pos = -1",
            params![id, to],
        )
        .map_err(e)?;
        tx.commit().map_err(e)?;
        self.touch(id)?;
        Ok(true)
    }

    fn renumber(&self, id: i64) -> R<()> {
        let tx = self.db.unchecked_transaction().map_err(e)?;
        let rows: Vec<i64> = {
            let mut st = tx
                .prepare("SELECT rowid FROM playlist_item WHERE playlist_id = ?1 ORDER BY pos")
                .map_err(e)?;
            let v = st
                .query_map([id], |r| r.get(0))
                .map_err(e)?
                .flatten()
                .collect();
            v
        };
        for (i, rid) in rows.iter().enumerate() {
            tx.execute(
                "UPDATE playlist_item SET pos = ?1 WHERE rowid = ?2",
                params![i as i64, rid],
            )
            .map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    fn touch(&self, id: i64) -> R<()> {
        self.db
            .execute(
                "UPDATE playlist SET updated = ?2 WHERE id = ?1",
                params![id, crate::now_unix()],
            )
            .map_err(e)?;
        Ok(())
    }

    /// Catalog album_id (UUID) and availability: `local`, `remote-playable`, `remote-offline`, or empty
    /// when the album has no library/SMB holdings (a plain local folder).
    pub fn album_availability(&self, release_id: i64) -> R<(String, String)> {
        let catalog: String = self
            .db
            .query_row(
                "SELECT COALESCE(album_id,'') FROM release WHERE id = ?1",
                [release_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(e)?
            .unwrap_or_default();
        let mut st = self
            .db
            .prepare(
                "SELECT h.path, h.cached, s.kind, h.sha256
                 FROM track t
                 JOIN holding h ON h.id = t.id
                 JOIN source s ON s.id = h.source_id
                 WHERE t.release_id = ?1
                 UNION
                 SELECT h.path, h.cached, s.kind, h.sha256
                 FROM holding h JOIN source s ON s.id = h.source_id
                 WHERE h.album_id != '' AND h.album_id = (SELECT album_id FROM release WHERE id = ?1)",
            )
            .map_err(e)?;
        let rows: Vec<(String, i64, String, String)> = st
            .query_map([release_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(e)?
            .flatten()
            .collect();
        if rows.is_empty() {
            return Ok((String::new(), catalog));
        }
        let mut has_remote_src = false;
        let mut local_ok = false;
        let mut remote_ok = false;
        for (path, cached, kind, _) in &rows {
            let exists = std::path::Path::new(path).is_file();
            let remote = kind == "smb" && *cached == 0;
            if remote {
                has_remote_src = true;
            }
            if exists && !remote {
                local_ok = true;
            } else if exists && remote {
                remote_ok = true;
            } else if remote {
                has_remote_src = true;
            }
        }
        let av = if local_ok {
            "local"
        } else if remote_ok {
            "remote-playable"
        } else if has_remote_src
            || (!catalog.is_empty()
                && !rows
                    .iter()
                    .any(|(p, _, _, _)| std::path::Path::new(p).is_file()))
        {
            "remote-offline"
        } else if !catalog.is_empty() {
            "local"
        } else {
            ""
        };
        Ok((av.to_string(), catalog))
    }

    pub fn track_availability(&self, track_id: i64) -> R<String> {
        let Some((hid, path)) = self.preferred_path_of_holding(track_id)? else {
            return Ok(String::new());
        };
        let _ = hid;
        if std::path::Path::new(&path).is_file() {
            let kind: String = self
                .db
                .query_row(
                    "SELECT s.kind, h.cached FROM holding h JOIN source s ON s.id = h.source_id WHERE h.path = ?1",
                    [&path],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                )
                .optional()
                .map_err(e)?
                .map(|(k, c)| if k == "smb" && c == 0 { "remote-playable".into() } else { "local".into() })
                .unwrap_or_else(|| "local".into());
            return Ok(kind);
        }
        Ok("remote-offline".into())
    }

    /// Availability for a page of songs from source kind / cached / state, without `stat`.
    pub fn track_availability_hints(
        &self,
        track_ids: &[i64],
    ) -> R<std::collections::HashMap<i64, String>> {
        let mut out = std::collections::HashMap::new();
        if track_ids.is_empty() {
            return Ok(out);
        }
        let ph = track_ids
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", i + 1))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT h.id, COALESCE(s.kind,''), COALESCE(h.cached,0), COALESCE(s.state,'')
             FROM holding h
             LEFT JOIN source s ON s.id = h.source_id
             WHERE h.id IN ({ph})"
        );
        let mut st = self.db.prepare(&sql).map_err(e)?;
        let rows = st
            .query_map(rusqlite::params_from_iter(track_ids.iter().copied()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(e)?
            .flatten();
        for (id, kind, cached, state) in rows {
            let is_remote = kind == "smb" && cached == 0;
            let gone = matches!(state.as_str(), "offline" | "disabled" | "error" | "missing");
            let av = if !is_remote
                && !(gone && cached == 0 && (kind == "folder" || kind == "library"))
            {
                "local"
            } else if gone {
                "remote-offline"
            } else {
                "remote-playable"
            };
            out.insert(id, av.to_string());
        }
        Ok(out)
    }

    pub fn with_availability<T: serde::Serialize>(
        &self,
        value: T,
        release_id: i64,
    ) -> R<serde_json::Value> {
        let mut v = serde_json::to_value(value).unwrap_or(serde_json::Value::Null);
        let (av, catalog) = self.album_availability(release_id)?;
        if let serde_json::Value::Object(ref mut m) = v {
            if !av.is_empty() {
                m.insert("availability".into(), serde_json::Value::String(av));
            }
            if !catalog.is_empty() {
                m.insert("catalog_id".into(), serde_json::Value::String(catalog));
            }
            let locs = self.album_locations(release_id)?;
            if !locs.is_empty() {
                m.insert("locations".into(), serde_json::Value::Array(locs));
            }
        }
        Ok(v)
    }

    /// Holdings for many releases in two queries (not one prepare per album).
    pub fn locations_for_releases(
        &self,
        release_ids: &[i64],
    ) -> R<std::collections::HashMap<i64, Vec<LocationRow>>> {
        let mut out: std::collections::HashMap<i64, Vec<LocationRow>> =
            std::collections::HashMap::new();
        if release_ids.is_empty() {
            return Ok(out);
        }
        // Anonymous `?` placeholders (numbered `?1` would be reused in both IN clauses,
        // so a doubled bind list would be the wrong length).
        let ph = std::iter::repeat_n("?", release_ids.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT rh.release_id,
                    h.source_id,
                    COALESCE(NULLIF(s.name,''), h.source_id),
                    COALESCE(s.kind,''),
                    COALESCE(s.state,''),
                    COALESCE(h.codec,''),
                    COALESCE(h.bit_depth,0),
                    COALESCE(h.sample_rate,0),
                    COALESCE(h.bitrate,0),
                    COALESCE(h.cached,0)
             FROM release_holding rh
             JOIN holding h ON h.id = rh.holding_id
             LEFT JOIN source s ON s.id = h.source_id
             WHERE rh.release_id IN ({ph})
             UNION ALL
             SELECT t.release_id,
                    h.source_id,
                    COALESCE(NULLIF(s.name,''), h.source_id),
                    COALESCE(s.kind,''),
                    COALESCE(s.state,''),
                    COALESCE(h.codec,''),
                    COALESCE(h.bit_depth,0),
                    COALESCE(h.sample_rate,0),
                    COALESCE(h.bitrate,0),
                    COALESCE(h.cached,0)
             FROM track t
             JOIN holding h ON h.id = t.id
             LEFT JOIN source s ON s.id = h.source_id
             WHERE t.release_id IN ({ph})
               AND NOT EXISTS (SELECT 1 FROM release_holding rh WHERE rh.release_id = t.release_id)"
        );
        // Bind the id list twice, once for each IN clause.
        let mut bind: Vec<i64> = release_ids.to_vec();
        bind.extend_from_slice(release_ids);
        let mut st = self.db.prepare(&sql).map_err(e)?;
        let rows = st
            .query_map(rusqlite::params_from_iter(bind.iter().copied()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                ))
            })
            .map_err(e)?
            .flatten();
        // Group by release, then by source, preserving first-seen order.
        let mut order: std::collections::HashMap<i64, Vec<String>> =
            std::collections::HashMap::new();
        let mut groups: std::collections::HashMap<
            (i64, String),
            (String, String, String, i64, Vec<(String, i64, i64, i64)>),
        > = std::collections::HashMap::new();
        for (rid, sid, name, kind, state, codec, bit, rate, br, cached) in rows {
            let key = (rid, sid.clone());
            let e = groups.entry(key).or_insert_with(|| {
                order.entry(rid).or_default().push(sid);
                (name, kind, state, cached, Vec::new())
            });
            e.3 = e.3.max(cached);
            e.4.push((codec, bit, rate, br));
        }
        for (rid, sids) in order {
            let mut locs = Vec::new();
            for sid in sids {
                if let Some((name, kind, state, cached, fmts)) = groups.remove(&(rid, sid.clone()))
                {
                    locs.push(LocationRow {
                        id: sid,
                        name,
                        kind,
                        state,
                        format: format_labels(&fmts),
                        cached,
                    });
                }
            }
            out.insert(rid, locs);
        }
        Ok(out)
    }

    /// Libraries that hold this album, with a format summary per library.
    pub fn album_locations(&self, release_id: i64) -> R<Vec<serde_json::Value>> {
        let mut st = self
            .db
            .prepare(
                "SELECT h.source_id,
                        COALESCE(NULLIF(s.name,''), h.source_id),
                        COALESCE(s.kind,''),
                        COALESCE(s.state,''),
                        COALESCE(h.codec,''),
                        COALESCE(h.bit_depth,0),
                        COALESCE(h.sample_rate,0),
                        COALESCE(h.bitrate,0)
                 FROM release_holding rh
                 JOIN holding h ON h.id = rh.holding_id
                 LEFT JOIN source s ON s.id = h.source_id
                 WHERE rh.release_id = ?1
                 UNION ALL
                 SELECT h.source_id,
                        COALESCE(NULLIF(s.name,''), h.source_id),
                        COALESCE(s.kind,''),
                        COALESCE(s.state,''),
                        COALESCE(h.codec,''),
                        COALESCE(h.bit_depth,0),
                        COALESCE(h.sample_rate,0),
                        COALESCE(h.bitrate,0)
                 FROM track t
                 JOIN holding h ON h.id = t.id
                 LEFT JOIN source s ON s.id = h.source_id
                 WHERE t.release_id = ?1
                   AND NOT EXISTS (SELECT 1 FROM release_holding rh WHERE rh.release_id = t.release_id)
                 ",
            )
            .map_err(e)?;
        let rows = st
            .query_map(rusqlite::params![release_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                ))
            })
            .map_err(e)?
            .flatten()
            .collect::<Vec<_>>();
        // Group rows by source and build a format label.
        let mut order: Vec<String> = Vec::new();
        let mut groups: std::collections::BTreeMap<
            String,
            (String, String, String, Vec<(String, i64, i64, i64)>),
        > = std::collections::BTreeMap::new();
        for (id, name, kind, state, codec, bit, rate, br) in rows {
            let e = groups.entry(id.clone()).or_insert_with(|| {
                order.push(id.clone());
                (name, kind, state, Vec::new())
            });
            e.3.push((codec, bit, rate, br));
        }
        let mut out = Vec::new();
        for id in order {
            let (name, kind, state, fmts) = groups.remove(&id).unwrap();
            let format = format_labels(&fmts);
            out.push(serde_json::json!({
                "id": id,
                "name": name,
                "kind": kind,
                "state": state,
                "format": format,
            }));
        }
        Ok(out)
    }

    pub fn unmerge_keys(&self) -> R<std::collections::HashSet<String>> {
        let mut st = self
            .db
            .prepare("SELECT key FROM album_unmerge")
            .map_err(e)?;
        let v = st
            .query_map([], |r| r.get(0))
            .map_err(e)?
            .flatten()
            .collect();
        Ok(v)
    }

    pub fn add_unmerge_key(&self, key: &str) -> R<()> {
        self.db
            .execute(
                "INSERT INTO album_unmerge(key, at) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET at = excluded.at",
                rusqlite::params![key, crate::now_unix()],
            )
            .map_err(e)?;
        Ok(())
    }

    pub fn title_key_for_release(&self, id: i64) -> R<Option<String>> {
        let row: Option<(String, String)> = self
            .db
            .query_row(
                "SELECT a.name, r.title FROM release r JOIN artist a ON a.id = r.artist_id WHERE r.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(e)?;
        Ok(row.map(|(artist, title)| crate::title::title_key(&artist, &title)))
    }

    pub fn scan_issues(&self, source: Option<&str>, limit: i64) -> R<Vec<serde_json::Value>> {
        let limit = limit.clamp(1, 200);
        if let Some(src) = source.map(str::trim).filter(|s| !s.is_empty()) {
            let safe: String = src
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if safe.is_empty() {
                return Ok(vec![]);
            }
            let like = format!("%/{}/%", safe);
            let like_mnt = format!("/mnt/net/{}/%", safe);
            let mut st = self
                .db
                .prepare(
                    "SELECT kind, album_id, path, detail, at FROM scan_issue
                     WHERE path LIKE ?1 OR path LIKE ?2
                     ORDER BY id DESC LIMIT ?3",
                )
                .map_err(e)?;
            let v = st
                .query_map(rusqlite::params![like, like_mnt, limit], |r| {
                    Ok(serde_json::json!({
                        "kind": r.get::<_, String>(0)?,
                        "album_id": r.get::<_, String>(1)?,
                        "path": r.get::<_, String>(2)?,
                        "detail": r.get::<_, String>(3)?,
                        "at": r.get::<_, i64>(4)?,
                    }))
                })
                .map_err(e)?
                .flatten()
                .collect();
            Ok(v)
        } else {
            let mut st = self
                .db
                .prepare(
                    "SELECT kind, album_id, path, detail, at FROM scan_issue
                     ORDER BY id DESC LIMIT ?1",
                )
                .map_err(e)?;
            let v = st
                .query_map(rusqlite::params![limit], |r| {
                    Ok(serde_json::json!({
                        "kind": r.get::<_, String>(0)?,
                        "album_id": r.get::<_, String>(1)?,
                        "path": r.get::<_, String>(2)?,
                        "detail": r.get::<_, String>(3)?,
                        "at": r.get::<_, i64>(4)?,
                    }))
                })
                .map_err(e)?
                .flatten()
                .collect();
            Ok(v)
        }
    }

    pub fn sources_state(&self) -> R<Vec<serde_json::Value>> {
        let mut st = self.db.prepare("SELECT id, state, error, last_scan, files, COALESCE(library_id,''), COALESCE(role,''), COALESCE(address_hint,'') FROM source ORDER BY id").map_err(e)?;
        let v = st
            .query_map([], |r| {
                Ok(serde_json::json!({"id": r.get::<_, String>(0)?, "state": r.get::<_, String>(1)?, "error": r.get::<_, String>(2)?,
                    "last_scan": r.get::<_, i64>(3)?, "files": r.get::<_, i64>(4)?,
                    "library_id": r.get::<_, String>(5)?, "role": r.get::<_, String>(6)?, "address_hint": r.get::<_, String>(7)?}))
            })
            .map_err(e)?
            .flatten()
            .collect();
        Ok(v)
    }
}

impl Index {
    /// Mark a source offline or back (the drive manager calls this when a drive goes away
    /// or returns, so the library does not wait for the next scan). Holdings are kept.
    pub fn set_source_state(&self, id: &str, state: &str, error: &str) -> Result<(), String> {
        self.db
            .execute(
                "UPDATE source SET state = ?2, error = ?3 WHERE id = ?1",
                rusqlite::params![id, state, error],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

fn availability_from_locs(locs: &[LocationRow]) -> String {
    let mut local = false;
    let mut remote_ok = false;
    let mut remote = false;
    for l in locs {
        let gone = matches!(
            l.state.as_str(),
            "offline" | "disabled" | "error" | "missing"
        );
        // A folder source on a drive that is not attached is offline, like a NAS share.
        let is_remote = (l.kind == "smb" || ((l.kind == "folder" || l.kind == "library") && gone))
            && l.cached == 0;
        if !is_remote {
            local = true;
        } else if gone {
            remote = true;
        } else {
            // ok, new, scanning, or empty: the share has been indexed; do not stat files.
            remote_ok = true;
            remote = true;
        }
    }
    if local {
        "local".into()
    } else if remote_ok {
        "remote-playable".into()
    } else if remote {
        "remote-offline".into()
    } else {
        String::new()
    }
}

fn format_labels(fmts: &[(String, i64, i64, i64)]) -> String {
    let mut labels: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (codec, bit, rate, br) in fmts {
        let lab = holding_format_label(codec, *bit, *rate, *br);
        if !lab.is_empty() && seen.insert(lab.clone()) {
            labels.push(lab);
        }
    }
    labels.join(" · ")
}

fn holding_format_label(codec: &str, bit: i64, rate: i64, bitrate: i64) -> String {
    let c = codec.trim();
    if c.is_empty() {
        return String::new();
    }
    let lower = c.to_ascii_lowercase();
    let lossless = matches!(
        lower.as_str(),
        "flac" | "wav" | "aiff" | "aif" | "alac" | "wv" | "ape"
    );
    let name = if lossless && lower == "flac" {
        "FLAC".into()
    } else if lossless {
        c.to_uppercase()
    } else if lower == "mpeg" || lower == "mp3" || lower == "mpga" {
        "MP3".into()
    } else if lower == "aac" || lower == "m4a" || lower == "mp4" {
        "AAC".into()
    } else if lower == "ogg" || lower == "vorbis" || lower == "opus" {
        c.to_uppercase()
    } else {
        c.to_string()
    };
    if lossless && bit > 0 && rate > 0 {
        format!("{name} {bit}/{}", (rate as f64 / 1000.0).round() as i64)
    } else if !lossless && bitrate > 0 {
        format!("{name} {bitrate} kbps")
    } else if rate > 0 {
        format!("{name} {} kHz", (rate as f64 / 1000.0).round() as i64)
    } else {
        if lossless {
            name
        } else {
            format!("lossy {name}")
        }
    }
}

fn clean_name(n: &str) -> R<String> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > 120 {
        return Err("playlist name must be 1-120 characters".into());
    }
    Ok(n.replace(['\n', '\r', '\t'], " "))
}

/// `file://` + the absolute path, as MPD expects it from a local (socket) client: MPD does
/// not percent-decode file URIs, so the path goes in verbatim (the protocol layer quotes it).
pub fn file_uri(path: &str) -> String {
    format!("file://{path}")
}

/// MPD reports local files back as plain absolute paths (or the file:// URI we sent).
pub fn path_from_uri(uri: &str) -> Option<String> {
    if uri.starts_with('/') {
        return Some(uri.to_string());
    }
    uri.strip_prefix("file://")
        .filter(|p| p.starts_with('/'))
        .map(str::to_string)
}

#[cfg(test)]
mod availability_tests {
    use super::*;

    fn row(kind: &str, state: &str) -> LocationRow {
        LocationRow {
            id: "s".into(),
            name: "s".into(),
            kind: kind.into(),
            state: state.into(),
            format: String::new(),
            cached: 0,
        }
    }

    #[test]
    fn folder_on_a_detached_drive_is_offline() {
        assert_eq!(availability_from_locs(&[row("folder", "ok")]), "local");
        assert_eq!(
            availability_from_locs(&[row("folder", "offline")]),
            "remote-offline"
        );
        assert_eq!(
            availability_from_locs(&[row("library", "offline")]),
            "remote-offline"
        );
        // another copy that is online wins
        assert_eq!(
            availability_from_locs(&[row("folder", "offline"), row("folder", "ok")]),
            "local"
        );
        assert_eq!(
            availability_from_locs(&[row("folder", "offline"), row("smb", "ok")]),
            "remote-playable"
        );
        // a cached copy of a detached drive's album still plays
        let mut c = row("folder", "offline");
        c.cached = 1;
        assert_eq!(availability_from_locs(&[c]), "local");
    }
}
