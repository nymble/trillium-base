// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The pod export `pod.yaml` (`media-archive.pod/v0.3.1`).
//!
//! Only the fields the console needs are modelled. Unknown keys are ignored, so a
//! newer or older pod copy still reads. Enumerations are kept as text where an
//! unknown value should not fail the pod; `presentation.view` is mapped to a known
//! view with `list` as the fallback.

use serde::Deserialize;

use super::library::RemoteCheck;
use super::tables::normalize_path;

pub const POD_SCHEMA: &str = "media-archive.pod/v0.3.1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PodError {
    Yaml(String),
    /// `schema` is not a pod schema this reader knows.
    UnsupportedSchema(String),
    MissingField(&'static str),
}

impl std::fmt::Display for PodError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PodError::Yaml(e) => write!(f, "pod.yaml: {e}"),
            PodError::UnsupportedSchema(s) => write!(f, "unsupported pod schema {s:?}"),
            PodError::MissingField(k) => write!(f, "pod.yaml: missing {k}"),
        }
    }
}

impl std::error::Error for PodError {}

/// Local retention chosen by the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    Pinned,
    Cache,
    None,
}

/// Where `keep` was decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepSource {
    Record,
    Component,
    Pod,
    Default,
}

/// Schema id and version of a component's own record, from `record.schema`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordSchema {
    Movie(String),
    Item(String),
    Series(String),
    Pod(String),
    Album(String),
    Other(String),
}

impl RecordSchema {
    /// Splits `<id>/v<version>`. Dispatch is on this value, never on the folder.
    pub fn parse(s: &str) -> RecordSchema {
        let (id, ver) = match s.rsplit_once("/v") {
            Some((id, v)) => (id, v.to_string()),
            None => (s, String::new()),
        };
        match id {
            "media-archive.movie" => RecordSchema::Movie(ver),
            "media-archive.item" => RecordSchema::Item(ver),
            "media-archive.series" => RecordSchema::Series(ver),
            "media-archive.pod" => RecordSchema::Pod(ver),
            "music-archive.album" => RecordSchema::Album(ver),
            _ => RecordSchema::Other(s.to_string()),
        }
    }

    /// Record file name implied by the schema, for display.
    pub fn record_file(&self) -> &'static str {
        match self {
            RecordSchema::Album(_) => "album.yaml",
            _ => "item.yaml",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RecordRef {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub record_id: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Rights {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub licenseurl: Option<String>,
    #[serde(default)]
    pub possible_copyright_status: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RemoteFile {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub md5: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub ia_source: Option<String>,
    #[serde(default)]
    pub original: Option<String>,
    /// `default`, `optional` or `skip`.
    #[serde(default)]
    pub select: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub maps_to: Option<String>,
    #[serde(default)]
    pub best_quality: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RemoteSource {
    /// `ia`, `url` or `pod`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub identifier: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub pod_id: Option<String>,
    #[serde(default)]
    pub checksums_retrieved: Option<String>,
    #[serde(default)]
    pub priority: Option<i64>,
    #[serde(default)]
    pub rights: Option<Rights>,
    #[serde(default)]
    pub files: Vec<RemoteFile>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Remote {
    /// `auto`, `ask` or `hold-until-rights-checked`.
    #[serde(default)]
    pub fill_policy: Option<String>,
    #[serde(default)]
    pub sources: Vec<RemoteSource>,
    #[serde(default)]
    pub notes: Option<String>,
}

impl Remote {
    pub fn has_ia_source(&self) -> bool {
        self.sources.iter().any(|s| s.kind == "ia")
    }

    /// Files a plain fill would fetch, best quality first.
    pub fn default_fill_files(&self) -> Vec<&RemoteFile> {
        let mut src: Vec<&RemoteSource> = self.sources.iter().collect();
        src.sort_by_key(|s| s.priority.unwrap_or(0));
        let mut files: Vec<&RemoteFile> = src
            .into_iter()
            .flat_map(|s| s.files.iter())
            .filter(|f| f.select.as_deref().unwrap_or("default") == "default")
            .collect();
        files.sort_by_key(|f| !f.best_quality.unwrap_or(false));
        files
    }
}

/// A narrative excerpt, always shown with its attribution and never as a fact.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Narrative {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub excerpt: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub retrieved: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub licence: Option<String>,
    #[serde(default)]
    pub attribution: String,
    #[serde(default)]
    pub file: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Topic {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub scheme: Option<String>,
    #[serde(default)]
    pub broader: Vec<String>,
    #[serde(default)]
    pub promote: Option<String>,
    #[serde(default)]
    pub close_match: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Component {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default)]
    pub mediatype: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub record: RecordRef,
    /// `home` or `ref`; absent on some wanted components.
    #[serde(default)]
    pub placement: Option<String>,
    #[serde(default)]
    pub home_pod_id: Option<String>,
    /// Card folder of a reference, trailing slash removed.
    #[serde(default)]
    pub card: Option<String>,
    /// `full`, `link`, `mixed` or `none`.
    #[serde(default)]
    pub content: Option<String>,
    /// `wanted`, `linked`, `partial`, `present` or `verified`.
    #[serde(default)]
    pub state: Option<String>,
    /// `yes`, `cold-only` or `no`.
    #[serde(default)]
    pub held: Option<String>,
    #[serde(default)]
    pub keep: Option<Keep>,
    #[serde(default)]
    pub remote: Option<Remote>,
    #[serde(default)]
    pub remote_check: Vec<RemoteCheck>,
    #[serde(default)]
    pub seq: Option<serde_yaml::Value>,
    #[serde(default)]
    pub topics: Vec<String>,
    /// Namespaced extension blocks, kept for key/value display.
    #[serde(default)]
    pub extensions: serde_yaml::Mapping,
}

impl Component {
    pub fn record_schema(&self) -> RecordSchema {
        RecordSchema::parse(&self.record.schema)
    }

    pub fn is_reference(&self) -> bool {
        self.placement.as_deref() == Some("ref")
    }

    /// Linked to archive.org: content `link`/`mixed`, or any archive.org source.
    pub fn archive_linked(&self) -> bool {
        matches!(self.content.as_deref(), Some("link") | Some("mixed"))
            || self
                .remote
                .as_ref()
                .map(|r| r.has_ia_source())
                .unwrap_or(false)
    }

    /// Record path or card path, trailing slash removed.
    pub fn record_path(&self) -> Option<String> {
        self.record.path.as_deref().map(normalize_path)
    }
}

/// Known presentation views. Anything else is shown as `list`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    List,
    PosterWall,
    StillsGallery,
    SeriesBrowser,
    LandingPage,
    Shelf,
}

impl View {
    pub fn parse(s: &str) -> View {
        match s {
            "poster-wall" => View::PosterWall,
            "stills-gallery" => View::StillsGallery,
            "series-browser" => View::SeriesBrowser,
            "landing-page" => View::LandingPage,
            "shelf" => View::Shelf,
            _ => View::List,
        }
    }
}

/// Display hints. Unknown keys are ignored.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presentation {
    pub view: View,
    /// The view as written, when it was not recognised.
    pub unknown_view: Option<String>,
    pub sort: Option<String>,
    pub sort_dir: Option<String>,
    pub fields: Vec<String>,
    pub poster_size: Option<String>,
    pub poster_aspect: Option<String>,
    pub poster_caption: Vec<String>,
    pub show_unheld: Option<bool>,
    pub gallery_source: Option<String>,
    pub gallery_layout: Option<String>,
    pub landing_blocks: Vec<String>,
}

fn str_list(v: Option<&serde_yaml::Value>) -> Vec<String> {
    v.and_then(|v| v.as_sequence())
        .map(|s| {
            s.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

impl Presentation {
    pub fn from_value(v: &serde_yaml::Value) -> Presentation {
        let mut p = Presentation::default();
        let Some(m) = v.as_mapping() else {
            return p;
        };
        let get = |k: &str| m.get(serde_yaml::Value::String(k.to_string()));
        if let Some(view) = get("view").and_then(|x| x.as_str()) {
            p.view = View::parse(view);
            if p.view == View::List && view != "list" {
                p.unknown_view = Some(view.to_string());
            }
        }
        p.sort = get("sort").and_then(|x| x.as_str()).map(str::to_string);
        p.sort_dir = get("sort_dir").and_then(|x| x.as_str()).map(str::to_string);
        p.fields = str_list(get("fields"));
        if let Some(pw) = get("poster_wall").and_then(|x| x.as_mapping()) {
            let g = |k: &str| pw.get(serde_yaml::Value::String(k.to_string()));
            p.poster_size = g("size").and_then(|x| x.as_str()).map(str::to_string);
            p.poster_aspect = g("aspect").and_then(|x| x.as_str()).map(str::to_string);
            p.poster_caption = str_list(g("caption"));
            p.show_unheld = g("show_unheld").and_then(|x| x.as_bool());
        }
        if let Some(gl) = get("gallery").and_then(|x| x.as_mapping()) {
            let g = |k: &str| gl.get(serde_yaml::Value::String(k.to_string()));
            p.gallery_source = g("source").and_then(|x| x.as_str()).map(str::to_string);
            p.gallery_layout = g("layout").and_then(|x| x.as_str()).map(str::to_string);
        }
        if let Some(l) = get("landing").and_then(|x| x.as_mapping()) {
            p.landing_blocks = str_list(l.get(serde_yaml::Value::String("blocks".to_string())));
        }
        p
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Section {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub children: Vec<Section>,
    #[serde(default)]
    pub presentation: Option<serde_yaml::Value>,
}

impl Section {
    /// Section view; absent means inherit the pod's view.
    pub fn view(&self) -> Option<View> {
        self.presentation
            .as_ref()
            .map(|v| Presentation::from_value(v).view)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Holding {
    #[serde(default)]
    pub library: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub coverage: String,
    #[serde(default)]
    pub drive_label: Option<String>,
    #[serde(default)]
    pub components_state: std::collections::BTreeMap<String, i64>,
    #[serde(default)]
    pub filled_from: Vec<String>,
    #[serde(default)]
    pub manifest_sha256: Option<String>,
    #[serde(default)]
    pub copied_at: Option<String>,
    #[serde(default)]
    pub verified_at: Option<String>,
    #[serde(default)]
    pub remote_counted: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Size {
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub original_bytes: Option<u64>,
    #[serde(default)]
    pub linked_bytes: Option<u64>,
    #[serde(default)]
    pub components: Option<u64>,
    #[serde(default)]
    pub refs: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ManifestRef {
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub files: Option<u64>,
    #[serde(default)]
    pub bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct SchemaUsed {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub sha256: String,
}

/// Present on a physical pod; absent on a plain group.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Storage {
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub folder: Option<String>,
    /// `open`, `sealed` or `retired`.
    #[serde(default)]
    pub lifecycle: String,
    #[serde(default)]
    pub max_bytes: Option<u64>,
    #[serde(default)]
    pub size: Option<Size>,
    #[serde(default)]
    pub manifest: Option<ManifestRef>,
    #[serde(default)]
    pub schemas_used: Vec<SchemaUsed>,
    #[serde(default)]
    pub holdings: Vec<Holding>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Cover {
    #[serde(default)]
    pub path: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Pod {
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
    pub content_mode: Option<String>,
    #[serde(default)]
    pub keep: Option<Keep>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub narrative: Vec<Narrative>,
    #[serde(default)]
    pub topics: Vec<Topic>,
    #[serde(default)]
    pub components: Vec<Component>,
    #[serde(default)]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub presentation: Option<serde_yaml::Value>,
    #[serde(default)]
    pub cover: Option<Cover>,
    #[serde(default)]
    pub notes_files: Vec<String>,
    #[serde(default)]
    pub storage: Option<Storage>,
    #[serde(default)]
    pub extensions: serde_yaml::Mapping,
    #[serde(default)]
    pub status: String,
}

impl Pod {
    /// Parses a pod export. Only `media-archive.pod/v0.3.1` is accepted.
    pub fn parse(text: &str) -> Result<Pod, PodError> {
        let mut pod: Pod = serde_yaml::from_str(text).map_err(|e| PodError::Yaml(e.to_string()))?;
        if pod.schema != POD_SCHEMA {
            return Err(PodError::UnsupportedSchema(pod.schema));
        }
        if pod.pod_id.is_empty() {
            return Err(PodError::MissingField("pod_id"));
        }
        if pod.id.is_empty() {
            return Err(PodError::MissingField("id"));
        }
        for c in &mut pod.components {
            if let Some(card) = &c.card {
                c.card = Some(normalize_path(card));
            }
        }
        Ok(pod)
    }

    /// A record with `storage` is a physical pod; without it, a plain group.
    pub fn is_physical(&self) -> bool {
        self.storage.is_some()
    }

    pub fn presentation(&self) -> Presentation {
        self.presentation
            .as_ref()
            .map(Presentation::from_value)
            .unwrap_or_default()
    }

    pub fn component(&self, key: &str) -> Option<&Component> {
        self.components.iter().find(|c| c.key == key)
    }

    /// Effective `keep` of a component. `record_keep` is the `keep` of the
    /// component's own record, when it was read.
    pub fn effective_keep(&self, c: &Component, record_keep: Option<Keep>) -> (Keep, KeepSource) {
        if let Some(k) = record_keep {
            return (k, KeepSource::Record);
        }
        if let Some(k) = c.keep {
            return (k, KeepSource::Component);
        }
        if let Some(k) = self.keep {
            return (k, KeepSource::Pod);
        }
        let linked = c.archive_linked()
            || matches!(
                self.content_mode.as_deref(),
                Some("link-only") | Some("mixed")
            ) && c.remote.is_some();
        if linked {
            (Keep::Cache, KeepSource::Default)
        } else {
            (Keep::Pinned, KeepSource::Default)
        }
    }
}
