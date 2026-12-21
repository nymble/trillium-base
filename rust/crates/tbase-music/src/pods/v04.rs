// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Lean pods (pod schema v0.4, `media-archive.pod/v0.4`) and lean film records
//! (`media-archive.movie/v0.4`), read-only.
//!
//! Layout (POD-SCHEMA §0): video pods nest under `Movies/`, and `Movies/` itself may be
//! the top-level video pod. A pod folder holds `pod.yaml` (the one file a reader opens to
//! render the collection: overview, cover, presentation and ordered `items[]` with
//! display fields), `cover.jpg`, an optional `manifest.tsv` (cold-storage export or
//! verification pass), and one folder per film or nested pod. A film folder holds the
//! video, subtitles, `poster.jpg` or `thumb.jpg`, `item.yaml`, and `extras/` when extras
//! exist. `movie.nfo` is an allowed Jellyfin/Kodi sidecar. Schemas live once at the
//! archive base (`_schemas/`).
//!
//! Both records are `additionalProperties: false` in the schema, so unknown keys are
//! reported. They are not fatal for display: the reader keeps the known fields and lists
//! the unknown keys.
//!
//! For the console, a v0.4 pod is mapped to the shared [`Pod`] model (`to_pod`), so the
//! copy ledger, holdings and backup rules apply unchanged. v0.4 has no `held`, narrative,
//! topics, sections, holdings or archive.org remote data; `held` is derived from `state`.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::pod::{Component, Cover, Keep, Pod, RecordRef};
use super::scan::{FoundPod, PodProblem, PodScan};
use super::tables::{normalize_path, parse_manifest_tsv};

pub const POD_SCHEMA_V04: &str = "media-archive.pod/v0.4";
pub const MOVIE_SCHEMA_V04: &str = "media-archive.movie/v0.4";

/// Files a v0.4 pod no longer publishes. Their presence is not an error: they are simply
/// not read.
pub const DROPPED_FILES: &[&str] = &[
    "probe.tsv",
    "origin.tsv",
    "files.tsv",
    "fileinfo.tsv",
    "wikidata.json",
];

/// Sidecars other players write; always allowed.
pub const ALLOWED_SIDECARS: &[&str] = &["movie.nfo"];

fn de_ids<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Ids, D::Error> {
    // tmdb may be written as a number or a string.
    #[derive(Deserialize, Default)]
    struct Raw {
        #[serde(default)]
        wikidata: Option<String>,
        #[serde(default)]
        imdb: Option<String>,
        #[serde(default)]
        tmdb: Option<serde_yaml::Value>,
        #[serde(default)]
        archive_org: Option<String>,
    }
    let r = Raw::deserialize(d)?;
    let tmdb = r.tmdb.and_then(|v| match v {
        serde_yaml::Value::String(s) => Some(s),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    Ok(Ids {
        wikidata: r.wikidata,
        imdb: r.imdb,
        tmdb,
        archive_org: r.archive_org,
    })
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Ids {
    #[serde(default)]
    pub wikidata: Option<String>,
    #[serde(default)]
    pub imdb: Option<String>,
    #[serde(default)]
    pub tmdb: Option<String>,
    #[serde(default)]
    pub archive_org: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Presentation04 {
    #[serde(default)]
    pub view: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub caption: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Parent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub pod_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// Archive-relative path of the parent pod folder.
    #[serde(default)]
    pub path: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Extra {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Years {
    #[serde(default)]
    pub first: Option<i64>,
    #[serde(default)]
    pub last: Option<i64>,
}

/// One entry of `pod.yaml` `items[]`: a film, a nested pod or another item.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Item04 {
    #[serde(default)]
    pub key: String,
    /// `film`, `pod`, `video`, `book`, `spoken`, `album` or `other`.
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub runtime_min: Option<i64>,
    #[serde(default)]
    pub summary: Option<String>,
    /// Display image, relative to the pod folder.
    #[serde(default)]
    pub image: Option<String>,
    /// Item folder, relative to the pod folder.
    #[serde(default)]
    pub path: String,
    /// Record file, relative to the pod folder.
    #[serde(default)]
    pub record: Option<String>,
    #[serde(default)]
    pub video: Option<String>,
    #[serde(default)]
    pub subtitles: Vec<String>,
    #[serde(default)]
    pub extras: Vec<Extra>,
    #[serde(default, deserialize_with = "de_ids")]
    pub ids: Ids,
    #[serde(default)]
    pub mediatype: String,
    #[serde(default)]
    pub seq: Option<i64>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub keep: Option<Keep>,
    /// `home` or `ref`.
    #[serde(default)]
    pub placement: Option<String>,
    #[serde(default)]
    pub home_pod: Option<String>,
    #[serde(default)]
    pub card: Option<String>,
}

impl Item04 {
    pub fn is_pod(&self) -> bool {
        self.kind == "pod"
    }

    pub fn is_reference(&self) -> bool {
        self.placement.as_deref() == Some("ref")
    }

    /// `held` derived from `state`: v0.4 records `state` only.
    pub fn derived_held(&self) -> Option<&'static str> {
        match self.state.as_deref()? {
            "verified" | "present" | "partial" => Some("yes"),
            "linked" | "wanted" => Some("no"),
            _ => None,
        }
    }
}

/// A lean v0.4 pod (`pod.yaml`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Pod04 {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub pod_id: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub mediatypes: Vec<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub presentation: Option<Presentation04>,
    #[serde(default, deserialize_with = "de_ids")]
    pub ids: Ids,
    #[serde(default)]
    pub parent: Option<Parent>,
    #[serde(default)]
    pub items: Vec<Item04>,
    #[serde(default)]
    pub years: Option<Years>,
    #[serde(default)]
    pub keep: Option<Keep>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

/// The `schema` value of a YAML record, without a full parse.
pub fn schema_of(text: &str) -> Option<String> {
    let v: serde_yaml::Value = serde_yaml::from_str(text).ok()?;
    v.get("schema")?.as_str().map(str::to_string)
}

/// Unknown keys: keys present in `v` that `known` does not list, as `prefix.key`.
fn unknown_keys(v: &serde_yaml::Value, known: &[&str], prefix: &str, out: &mut Vec<String>) {
    let Some(m) = v.as_mapping() else { return };
    for k in m.keys().filter_map(|k| k.as_str()) {
        if !known.contains(&k) {
            out.push(format!("{prefix}{k}"));
        }
    }
}

const POD_KEYS: &[&str] = &[
    "schema",
    "pod_id",
    "id",
    "title",
    "kind",
    "mediatypes",
    "summary",
    "cover",
    "presentation",
    "ids",
    "parent",
    "items",
    "years",
    "keep",
    "status",
    "notes",
];
const ITEM_KEYS: &[&str] = &[
    "key",
    "type",
    "title",
    "year",
    "runtime_min",
    "summary",
    "image",
    "path",
    "record",
    "video",
    "subtitles",
    "extras",
    "ids",
    "mediatype",
    "seq",
    "state",
    "keep",
    "placement",
    "home_pod",
    "card",
];

impl Pod04 {
    /// Parses a v0.4 `pod.yaml`. Returns the pod and any unknown keys.
    pub fn parse(text: &str) -> Result<(Pod04, Vec<String>), String> {
        let v: serde_yaml::Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let schema = v.get("schema").and_then(|s| s.as_str()).unwrap_or("");
        if schema != POD_SCHEMA_V04 {
            return Err(format!("unsupported pod schema {schema:?}"));
        }
        let pod: Pod04 = serde_yaml::from_value(v.clone()).map_err(|e| e.to_string())?;
        if pod.pod_id.is_empty() {
            return Err("pod.yaml: missing pod_id".into());
        }
        if pod.id.is_empty() {
            return Err("pod.yaml: missing id".into());
        }
        let mut unknown = Vec::new();
        unknown_keys(&v, POD_KEYS, "", &mut unknown);
        if let Some(items) = v.get("items").and_then(|i| i.as_sequence()) {
            for (n, it) in items.iter().enumerate() {
                unknown_keys(it, ITEM_KEYS, &format!("items[{n}]."), &mut unknown);
            }
        }
        Ok((pod, unknown))
    }

    pub fn item(&self, key: &str) -> Option<&Item04> {
        self.items.iter().find(|i| i.key == key)
    }

    /// Maps the lean pod to the shared model used by the console view.
    pub fn to_pod(&self) -> Pod {
        let mut presentation = serde_yaml::Mapping::new();
        if let Some(p) = &self.presentation {
            let mut put = |k: &str, v: serde_yaml::Value| {
                presentation.insert(serde_yaml::Value::String(k.into()), v);
            };
            if let Some(v) = &p.view {
                put("view", v.clone().into());
            }
            if let Some(s) = &p.sort {
                // `release` orders by year.
                let s = if s == "release" {
                    "year".to_string()
                } else {
                    s.clone()
                };
                put("sort", s.into());
            }
            if !p.caption.is_empty() {
                let mut pw = serde_yaml::Mapping::new();
                pw.insert(
                    serde_yaml::Value::String("caption".into()),
                    serde_yaml::Value::Sequence(
                        p.caption
                            .iter()
                            .map(|c| serde_yaml::Value::String(c.clone()))
                            .collect(),
                    ),
                );
                put("poster_wall", serde_yaml::Value::Mapping(pw));
            }
        }
        let components = self
            .items
            .iter()
            .map(|it| {
                let record_schema = match it.kind.as_str() {
                    "film" => MOVIE_SCHEMA_V04,
                    "pod" => POD_SCHEMA_V04,
                    "album" => "music-archive.album/v1",
                    _ => "",
                };
                let record = it.record.clone().or_else(|| {
                    if it.path.is_empty() || it.is_reference() {
                        return None;
                    }
                    let file = if it.is_pod() {
                        "pod.yaml"
                    } else if it.kind == "album" {
                        "album.yaml"
                    } else {
                        "item.yaml"
                    };
                    Some(format!("{}/{file}", normalize_path(&it.path)))
                });
                Component {
                    key: it.key.clone(),
                    title: it.title.clone(),
                    year: it.year,
                    mediatype: it.mediatype.clone(),
                    kind: Some(it.kind.clone()),
                    record: RecordRef {
                        schema: record_schema.into(),
                        record_id: None,
                        path: record,
                    },
                    placement: it.placement.clone(),
                    card: it.card.as_deref().map(normalize_path),
                    state: it.state.clone(),
                    held: it.derived_held().map(str::to_string),
                    keep: it.keep,
                    seq: it.seq.map(|s| serde_yaml::Value::Number(s.into())),
                    ..Component::default()
                }
            })
            .collect();
        Pod {
            schema: self.schema.clone(),
            pod_id: self.pod_id.clone(),
            id: self.id.clone(),
            title: self.title.clone(),
            kind: self.kind.clone(),
            mediatypes: self.mediatypes.clone(),
            keep: self.keep,
            summary: Some(self.summary.clone()).filter(|s| !s.is_empty()),
            components,
            presentation: if presentation.is_empty() {
                None
            } else {
                Some(serde_yaml::Value::Mapping(presentation))
            },
            cover: self.cover.clone().map(|path| Cover { path }),
            status: self.status.clone().unwrap_or_default(),
            ..Pod::default()
        }
    }
}

// ------------------------------------------------------------------ movie v0.4

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Image04 {
    /// `poster.jpg` (poster art) or `thumb.jpg` (a frame from the video).
    #[serde(default)]
    pub file: String,
    /// `poster` or `frame`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub width: Option<i64>,
    #[serde(default)]
    pub height: Option<i64>,
    #[serde(default)]
    pub bytes: Option<u64>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub at_s: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct File04 {
    #[serde(default)]
    pub path: String,
    /// `video`, `subtitle`, `audio`, `image`, `extra` or `other`.
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PartOf {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub pod_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub seq: Option<i64>,
}

/// A lean film record (`item.yaml`, `media-archive.movie/v0.4`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Movie04 {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub item_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub runtime_min: Option<i64>,
    #[serde(default)]
    pub director: Vec<String>,
    #[serde(default)]
    pub cast: Vec<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub countries: Vec<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub image: Option<Image04>,
    #[serde(default, deserialize_with = "de_ids")]
    pub ids: Ids,
    #[serde(default)]
    pub video: Option<String>,
    #[serde(default)]
    pub subtitles: Vec<String>,
    #[serde(default)]
    pub version: Option<String>,
    /// Stream details as written (replaces `probe.tsv`).
    #[serde(default)]
    pub streams: Option<serde_yaml::Value>,
    #[serde(default)]
    pub files: Vec<File04>,
    #[serde(default)]
    pub extras: Vec<Extra>,
    #[serde(default)]
    pub part_of: Option<PartOf>,
    #[serde(default)]
    pub keep: Option<Keep>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

const MOVIE_KEYS: &[&str] = &[
    "schema",
    "id",
    "item_id",
    "title",
    "original_title",
    "year",
    "runtime_min",
    "director",
    "cast",
    "genres",
    "languages",
    "countries",
    "summary",
    "image",
    "ids",
    "video",
    "subtitles",
    "version",
    "streams",
    "files",
    "extras",
    "part_of",
    "keep",
    "state",
    "status",
    "notes",
];

impl Movie04 {
    /// Parses a v0.4 film `item.yaml`. Returns the record and any unknown keys.
    pub fn parse(text: &str) -> Result<(Movie04, Vec<String>), String> {
        let v: serde_yaml::Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
        let schema = v.get("schema").and_then(|s| s.as_str()).unwrap_or("");
        if schema != MOVIE_SCHEMA_V04 {
            return Err(format!("unsupported movie schema {schema:?}"));
        }
        let m: Movie04 = serde_yaml::from_value(v.clone()).map_err(|e| e.to_string())?;
        let mut unknown = Vec::new();
        unknown_keys(&v, MOVIE_KEYS, "", &mut unknown);
        Ok((m, unknown))
    }

    /// Bytes of the content files listed in `files[]`.
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
}

// ------------------------------------------------------------------ folder checks

/// What a v0.4 pod folder holds besides its records.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderInfo {
    /// The pod's cover file exists.
    pub cover_present: bool,
    /// `manifest.tsv` is present (optional in v0.4).
    pub manifest_present: bool,
    /// Files listed in `manifest.tsv`, when it parses.
    pub manifest_files: Option<usize>,
    /// `movie.nfo` sidecars found in the pod or film folders (allowed).
    pub nfo_sidecars: Vec<String>,
    /// Dropped v0.3.1 files still present (ignored, not an error).
    pub dropped_present: Vec<String>,
    /// `extras/` folders present.
    pub extras_dirs: Vec<String>,
    /// Item paths, records, images, videos and subtitles named in `pod.yaml` but missing.
    pub missing: Vec<String>,
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Joins a record-relative path, refusing absolute paths and `..`.
pub fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let rel = normalize_path(rel);
    if rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|s| s == ".." || s.is_empty()) {
        return None;
    }
    Some(base.join(rel))
}

/// Looks at a pod folder without judging allowed sidecars. Never fails on extra files.
pub fn inspect_folder(dir: &Path, pod: &Pod04) -> FolderInfo {
    let mut f = FolderInfo::default();
    let cover = pod.cover.clone().unwrap_or_else(|| "cover.jpg".into());
    f.cover_present = safe_join(dir, &cover).map(|p| p.is_file()).unwrap_or(false);
    let man = dir.join("manifest.tsv");
    if man.is_file() {
        f.manifest_present = true;
        f.manifest_files = std::fs::read_to_string(&man)
            .ok()
            .and_then(|t| parse_manifest_tsv(&t).ok())
            .map(|m| m.rows.len());
    }
    let mut folders = vec![(dir.to_path_buf(), String::new())];
    for it in &pod.items {
        if it.is_reference() || it.path.is_empty() {
            continue;
        }
        if let Some(p) = safe_join(dir, &it.path) {
            folders.push((p, format!("{}/", normalize_path(&it.path))));
        }
        // `linked` and `wanted` items are not held locally, so their paths may be absent.
        if matches!(it.state.as_deref(), Some("linked") | Some("wanted")) {
            continue;
        }
        for (k, rel) in [
            ("path", Some(&it.path)),
            ("record", it.record.as_ref()),
            ("image", it.image.as_ref()),
            ("video", it.video.as_ref()),
        ] {
            if let Some(rel) = rel {
                let ok = safe_join(dir, rel).map(|p| p.exists()).unwrap_or(false);
                if !ok {
                    f.missing.push(format!("{}: {k} {rel}", it.key));
                }
            }
        }
        for s in &it.subtitles {
            if !safe_join(dir, s).map(|p| p.is_file()).unwrap_or(false) {
                f.missing.push(format!("{}: subtitles {s}", it.key));
            }
        }
    }
    for (d, prefix) in folders {
        for n in names(&d) {
            if ALLOWED_SIDECARS.contains(&n.as_str()) {
                f.nfo_sidecars.push(format!("{prefix}{n}"));
            } else if DROPPED_FILES.contains(&n.as_str()) || n == "_pod" {
                f.dropped_present.push(format!("{prefix}{n}"));
            } else if n == "extras" && d.join(&n).is_dir() {
                f.extras_dirs.push(format!("{prefix}{n}"));
            }
        }
        if d.join("metadata/wikidata.json").is_file() {
            f.dropped_present
                .push(format!("{prefix}metadata/wikidata.json"));
        }
    }
    f
}

// ------------------------------------------------------------------ scanning

fn skipped(name: &str) -> bool {
    name.starts_with('_') || name.starts_with('@') || name.starts_with('.')
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .filter(|p| {
                    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    !skipped(n) && n != "extras"
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn read_any(dir: &Path, cold_only: bool, out: &mut PodScan) -> Option<Pod> {
    let p = dir.join("pod.yaml");
    if !p.is_file() {
        return None;
    }
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) => {
            out.problems.push(PodProblem {
                path: p,
                error: e.to_string(),
            });
            return None;
        }
    };
    let parsed = if schema_of(&text).as_deref() == Some(POD_SCHEMA_V04) {
        Pod04::parse(&text).map(|(p, _)| p.to_pod())
    } else {
        Pod::parse(&text).map_err(|e| e.to_string())
    };
    match parsed {
        Ok(pod) => {
            out.pods.push(FoundPod {
                pod: pod.clone(),
                dir: dir.to_path_buf(),
                cold_only,
            });
            Some(pod)
        }
        Err(error) => {
            out.problems.push(PodProblem { path: p, error });
            None
        }
    }
}

fn walk(dir: &Path, depth: usize, out: &mut PodScan) {
    if depth > 4 {
        return;
    }
    for d in subdirs(dir) {
        read_any(&d, false, out);
        // Nested pods, and plain folders that group pods (a Movies folder without its own
        // pod.yaml). Film folders have no pod.yaml and are not entered further.
        walk(&d, depth + 1, out);
    }
}

/// Finds pods under an archive base (for example `Media/`) in the v0.4 layout:
/// - the base itself when it has a `pod.yaml`;
/// - `Movies/`, which may be the top-level video pod, and pods nested under it;
/// - pod folders directly under the base (mixed-media pods), and `Pods/` when present;
/// - cold-only pods under `Pods/_meta/<pod_id>/` or `_meta/<pod_id>/`.
///
/// A missing base is an empty result, not an error.
pub fn scan_archive(base: &Path) -> PodScan {
    let mut out = PodScan::default();
    if !base.is_dir() {
        return out;
    }
    out.root_present = true;
    read_any(base, false, &mut out);
    walk(base, 0, &mut out);
    for meta in [base.join("Pods/_meta"), base.join("_meta")] {
        if meta.is_dir() {
            for d in subdirs(&meta) {
                read_any(&d, true, &mut out);
            }
        }
    }
    // A pod reached twice is reported once; a folder copy wins over a cold-only copy.
    out.pods.sort_by_key(|f| f.cold_only);
    let mut seen = std::collections::BTreeSet::new();
    out.pods.retain(|f| seen.insert(f.pod.pod_id.clone()));
    out
}
