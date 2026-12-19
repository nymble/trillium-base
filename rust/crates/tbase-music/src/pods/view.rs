// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Read-only view of the pods root for the console: the pod list and one pod's
//! detail, with the status rules applied (archive.org backup and re-check, effective
//! `keep`, cold copies and the verify cue, narrative with attribution, presentation
//! hints, and a fill-plan preview). Nothing here writes, downloads, fills or evicts.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::copies::CopyLedger;
use super::library::{
    archive_status, cold_status, ArchiveStatus, ColdStatus, LibraryRecord, RemoteCheck,
    ARCHIVE_ORG_REVERIFY_DAYS,
};
use super::pod::{
    Component, Keep, KeepSource, Narrative, Pod, Presentation, RecordSchema, Section, View,
};
use super::record::ComponentRecord;
use super::scan::scan_pods;
use super::tables::{
    normalize_path, parse_components_tsv, parse_manifest_tsv, parse_remote_tsv, parse_state_tsv,
};

/// Where the pods and the catalog are read from.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    /// `Media/Pods`.
    pub pods: PathBuf,
    /// `Media/_meta/catalog` (libraries, copies). Optional.
    pub catalog: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub libraries: BTreeMap<String, LibraryRecord>,
    pub ledger: CopyLedger,
    pub problems: Vec<String>,
}

/// Reads `libraries/*.yaml` and `copies/copies.jsonl` from the catalog, when present.
pub fn load_catalog(dir: Option<&Path>) -> Catalog {
    let mut c = Catalog::default();
    let Some(dir) = dir else { return c };
    if let Ok(rd) = std::fs::read_dir(dir.join("libraries")) {
        let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.extension().and_then(|e| e.to_str()) != Some("yaml") {
                continue;
            }
            match std::fs::read_to_string(&p)
                .map_err(|e| e.to_string())
                .and_then(|t| LibraryRecord::parse(&t))
            {
                Ok(l) => {
                    c.libraries.insert(l.id.clone(), l);
                }
                Err(e) => c.problems.push(format!("{}: {e}", p.display())),
            }
        }
    }
    let ledger = dir.join("copies/copies.jsonl");
    if let Ok(text) = std::fs::read_to_string(&ledger) {
        c.ledger = CopyLedger::parse(&text);
        for p in &c.ledger.problems {
            c.problems.push(format!(
                "{} line {}: {}",
                ledger.display(),
                p.line,
                p.message
            ));
        }
    }
    c
}

fn keep_str(k: Keep) -> &'static str {
    match k {
        Keep::Pinned => "pinned",
        Keep::Cache => "cache",
        Keep::None => "none",
    }
}

fn keep_source_str(k: KeepSource) -> &'static str {
    match k {
        KeepSource::Record => "record",
        KeepSource::Component => "component",
        KeepSource::Pod => "pod",
        KeepSource::Default => "default",
    }
}

fn view_str(v: View) -> &'static str {
    match v {
        View::List => "list",
        View::PosterWall => "poster-wall",
        View::StillsGallery => "stills-gallery",
        View::SeriesBrowser => "series-browser",
        View::LandingPage => "landing-page",
        View::Shelf => "shelf",
    }
}

fn schema_kind(s: &RecordSchema) -> &'static str {
    match s {
        RecordSchema::Movie(_) => "movie",
        RecordSchema::Item(_) => "item",
        RecordSchema::Series(_) => "series",
        RecordSchema::Pod(_) => "pod",
        RecordSchema::Album(_) => "album",
        RecordSchema::Other(_) => "other",
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PresentationView {
    pub view: String,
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

impl From<Presentation> for PresentationView {
    fn from(p: Presentation) -> Self {
        PresentationView {
            view: view_str(p.view).into(),
            unknown_view: p.unknown_view,
            sort: p.sort,
            sort_dir: p.sort_dir,
            fields: p.fields,
            poster_size: p.poster_size,
            poster_aspect: p.poster_aspect,
            poster_caption: p.poster_caption,
            show_unheld: p.show_unheld,
            gallery_source: p.gallery_source,
            gallery_layout: p.gallery_layout,
            landing_blocks: p.landing_blocks,
        }
    }
}

/// A narrative excerpt. It is a quotation, never a fact: `is_fact` is always false.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NarrativeView {
    pub source: String,
    pub title: Option<String>,
    pub url: Option<String>,
    pub excerpt: String,
    pub attribution: String,
    pub licence: Option<String>,
    pub retrieved: Option<String>,
    pub is_fact: bool,
    /// First entry: the preferred one.
    pub preferred: bool,
}

fn narratives(n: &[Narrative]) -> Vec<NarrativeView> {
    n.iter()
        .enumerate()
        .map(|(i, x)| NarrativeView {
            source: x.source.clone(),
            title: x.title.clone(),
            url: x.url.clone(),
            excerpt: x.excerpt.clone(),
            attribution: x.attribution.clone(),
            licence: x.licence.clone(),
            retrieved: x.retrieved.clone(),
            is_fact: false,
            preferred: i == 0,
        })
        .collect()
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ArchiveView {
    /// `backed_up`, `recheck_due`, `copy_changed`, `not_yet_rechecked` or `not_linked`.
    pub status: String,
    pub label: String,
    pub counts_as_backup: bool,
    pub checked_at: Option<String>,
    pub identifier: Option<String>,
    pub reverify_days: u32,
}

fn archive_view(
    status: ArchiveStatus,
    checks: &[RemoteCheck],
    days: u32,
    ident: Option<String>,
) -> ArchiveView {
    let (s, label) = match status {
        ArchiveStatus::BackedUp => ("backed_up", "Backed up (archive.org)"),
        ArchiveStatus::RecheckDue => ("recheck_due", "Re-check due"),
        ArchiveStatus::CopyChanged => ("copy_changed", "archive.org copy changed"),
        ArchiveStatus::NotYetRechecked => ("not_yet_rechecked", "Not yet re-checked"),
        ArchiveStatus::NotLinked => ("not_linked", ""),
    };
    ArchiveView {
        status: s.into(),
        label: label.into(),
        counts_as_backup: status.counts(),
        checked_at: checks
            .iter()
            .map(|c| c.checked_at.clone())
            .filter(|c| !c.is_empty())
            .max(),
        identifier: ident,
        reverify_days: days,
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FillFileView {
    pub name: String,
    pub size: Option<u64>,
    pub select: String,
    pub ia_source: Option<String>,
    pub best_quality: bool,
    pub role: Option<String>,
    pub maps_to: Option<String>,
    pub md5: Option<String>,
    pub sha1: Option<String>,
}

/// Read-only preview of what a fill would fetch. The console never fills.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct FillPlanView {
    pub fill_policy: Option<String>,
    pub sources: Vec<String>,
    pub rights: Option<String>,
    /// Default (best-quality) files first, then optional ones. `skip` files are left out.
    pub files: Vec<FillFileView>,
    pub default_bytes: u64,
    pub optional_bytes: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ComponentView {
    pub key: String,
    pub title: String,
    pub year: Option<i64>,
    pub mediatype: String,
    pub kind: Option<String>,
    pub role: Option<String>,
    pub record_schema: String,
    pub record_kind: String,
    pub record_id: Option<String>,
    pub record_path: Option<String>,
    pub record_status: Option<String>,
    pub placement: Option<String>,
    pub reference: bool,
    pub home_pod_id: Option<String>,
    pub card: Option<String>,
    pub content: Option<String>,
    pub state: Option<String>,
    pub held: Option<String>,
    /// "available from archive.org" for a linked component.
    pub availability: Option<String>,
    pub keep: String,
    pub keep_source: String,
    /// `keep: none` with a counting archive.org copy: a normal, backed-up state.
    pub normal_without_local_copy: bool,
    pub archive: ArchiveView,
    pub narrative: Vec<NarrativeView>,
    pub topics: Vec<String>,
    pub fill_plan: Option<FillPlanView>,
    pub extensions: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct SectionView {
    pub id: String,
    pub title: String,
    pub kind: Option<String>,
    pub members: Vec<String>,
    pub view: Option<String>,
    pub children: Vec<SectionView>,
}

fn sections(s: &[Section]) -> Vec<SectionView> {
    s.iter()
        .map(|x| SectionView {
            id: x.id.clone(),
            title: x.title.clone(),
            kind: x.kind.clone(),
            members: x.members.clone(),
            view: x.view().map(|v| view_str(v).to_string()),
            children: sections(&x.children),
        })
        .collect()
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct TopicView {
    pub id: String,
    pub label: String,
    pub scheme: Option<String>,
    /// `local:` topics are shown by label.
    pub local: bool,
    pub promote: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct HoldingView {
    pub library: String,
    pub tier: String,
    pub state: String,
    pub coverage: String,
    pub role: Option<String>,
    pub cold: bool,
    /// A cold library that is not online: normal, never an error.
    pub offline: bool,
    pub drive_label: Option<String>,
    pub shelf_location: Option<String>,
    pub verified_at: Option<String>,
    /// "verify drive X" when a cold copy was not verified within its reverify window.
    pub verify_cue: Option<String>,
    pub components_state: BTreeMap<String, i64>,
    pub remote_counted: Option<i64>,
    pub filled_from: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct LedgerCopyView {
    pub item_id: String,
    pub version_id: Option<String>,
    pub library: String,
    pub state: String,
    pub remote_ref: Option<String>,
    pub verified_at: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct TableSummary {
    pub components: Option<usize>,
    pub remote_files: Option<usize>,
    pub manifest_files: Option<usize>,
    /// The manifest's original-lines hash equals `storage.manifest.sha256`.
    pub manifest_hash_matches: Option<bool>,
    pub state_rows: Option<usize>,
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PodSummary {
    pub pod_id: String,
    pub id: String,
    pub title: String,
    pub kind: String,
    pub mediatypes: Vec<String>,
    pub content_mode: Option<String>,
    pub keep: Option<String>,
    pub status: String,
    pub lifecycle: Option<String>,
    pub physical: bool,
    pub cold_only: bool,
    pub components: usize,
    pub states: BTreeMap<String, usize>,
    pub held: BTreeMap<String, usize>,
    pub archive_backed_up: usize,
    pub view: String,
    pub topics: Vec<TopicView>,
    pub cover: Option<String>,
    pub size_bytes: Option<u64>,
    pub linked_bytes: Option<u64>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PodList {
    pub root: String,
    pub root_present: bool,
    /// `ok`, or `missing` when the pods root is absent or the share is offline.
    pub status: String,
    pub catalog_present: bool,
    pub today: String,
    pub pods: Vec<PodSummary>,
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PodDetail {
    pub summary: PodSummary,
    pub summary_text: Option<String>,
    pub narrative: Vec<NarrativeView>,
    pub presentation: PresentationView,
    pub sections: Vec<SectionView>,
    pub components: Vec<ComponentView>,
    pub holdings: Vec<HoldingView>,
    pub ledger: Vec<LedgerCopyView>,
    pub tables: TableSummary,
    pub notes_files: Vec<String>,
    pub extensions: serde_json::Value,
    pub read_only: bool,
}

fn yaml_to_json(m: &serde_yaml::Mapping) -> serde_json::Value {
    serde_json::to_value(m).unwrap_or(serde_json::Value::Null)
}

fn archive_days(cat: &Catalog) -> u32 {
    cat.libraries
        .get("archive-org")
        .map(|l| l.reverify_days())
        .unwrap_or(ARCHIVE_ORG_REVERIFY_DAYS)
}

/// Reads a component's own record when it is a home component with a record file.
fn read_record(dir: &Path, c: &Component) -> Option<ComponentRecord> {
    if c.is_reference() {
        return None;
    }
    let rel = c.record_path()?;
    if !(rel.ends_with(".yaml") || rel.ends_with(".yml")) {
        return None;
    }
    let p = dir.join(&rel);
    // Stay inside the pod folder.
    if rel.split('/').any(|s| s == "..") {
        return None;
    }
    let text = std::fs::read_to_string(p).ok()?;
    ComponentRecord::parse(&text).ok()
}

fn ia_identifier(c: &Component, rec: Option<&ComponentRecord>) -> Option<String> {
    c.remote
        .as_ref()
        .or(rec.and_then(|r| r.remote.as_ref()))
        .and_then(|r| {
            r.sources
                .iter()
                .find(|s| s.kind == "ia")
                .and_then(|s| s.identifier.clone())
        })
}

fn fill_plan(c: &Component, rec: Option<&ComponentRecord>) -> Option<FillPlanView> {
    let r = c.remote.as_ref().or(rec.and_then(|x| x.remote.as_ref()))?;
    let mut files = Vec::new();
    let mut default_bytes = 0;
    let mut optional_bytes = 0;
    let mut srcs: Vec<&super::pod::RemoteSource> = r.sources.iter().collect();
    srcs.sort_by_key(|s| s.priority.unwrap_or(0));
    for pass in ["default", "optional"] {
        for s in &srcs {
            for f in &s.files {
                let sel = f.select.clone().unwrap_or_else(|| "default".into());
                if sel != pass {
                    continue;
                }
                if pass == "default" {
                    default_bytes += f.size.unwrap_or(0);
                } else {
                    optional_bytes += f.size.unwrap_or(0);
                }
                files.push(FillFileView {
                    name: f.name.clone(),
                    size: f.size,
                    select: sel,
                    ia_source: f.ia_source.clone(),
                    best_quality: f.best_quality.unwrap_or(false),
                    role: f.role.clone(),
                    maps_to: f.maps_to.clone(),
                    md5: f.md5.clone(),
                    sha1: f.sha1.clone(),
                });
            }
        }
    }
    // Best-quality files first within the default group.
    let n_default = files.iter().filter(|f| f.select == "default").count();
    files[..n_default].sort_by_key(|f| !f.best_quality);
    let first = r.sources.first();
    Some(FillPlanView {
        fill_policy: r.fill_policy.clone(),
        sources: r
            .sources
            .iter()
            .map(|s| match s.kind.as_str() {
                "ia" => format!("ia:{}", s.identifier.clone().unwrap_or_default()),
                "pod" => format!("pod:{}", s.pod_id.clone().unwrap_or_default()),
                _ => s.url.clone().unwrap_or_default(),
            })
            .collect(),
        rights: first
            .and_then(|s| s.rights.as_ref())
            .and_then(|x| x.status.clone()),
        files,
        default_bytes,
        optional_bytes,
    })
}

fn component_view(pod: &Pod, dir: &Path, c: &Component, today: &str, days: u32) -> ComponentView {
    let rec = read_record(dir, c);
    let (keep, src) = pod.effective_keep(c, rec.as_ref().and_then(|r| r.keep));
    let remote = c
        .remote
        .as_ref()
        .or(rec.as_ref().and_then(|r| r.remote.as_ref()));
    let has_ia = remote.map(|r| r.has_ia_source()).unwrap_or(false);
    let checks: Vec<RemoteCheck> = if !c.remote_check.is_empty() {
        c.remote_check.clone()
    } else {
        rec.as_ref()
            .map(|r| r.remote_check.clone())
            .unwrap_or_default()
    };
    let status = archive_status(has_ia, &checks, today, days);
    let linked = c.state.as_deref() == Some("linked");
    let narrative = rec
        .as_ref()
        .map(|r| narratives(&r.narrative))
        .unwrap_or_default();
    ComponentView {
        key: c.key.clone(),
        title: c.title.clone(),
        year: c.year,
        mediatype: c.mediatype.clone(),
        kind: c.kind.clone(),
        role: c.role.clone(),
        record_schema: c.record.schema.clone(),
        record_kind: schema_kind(&c.record_schema()).into(),
        record_id: c.record.record_id.clone(),
        record_path: c.record_path(),
        record_status: rec.as_ref().and_then(|r| r.status.clone()),
        placement: c.placement.clone(),
        reference: c.is_reference(),
        home_pod_id: c.home_pod_id.clone(),
        card: c.card.as_deref().map(normalize_path),
        content: c.content.clone(),
        state: c.state.clone(),
        held: c.held.clone(),
        availability: if linked {
            Some("available from archive.org".into())
        } else {
            None
        },
        keep: keep_str(keep).into(),
        keep_source: keep_source_str(src).into(),
        normal_without_local_copy: keep == Keep::None && status.counts(),
        archive: archive_view(status, &checks, days, ia_identifier(c, rec.as_ref())),
        narrative,
        topics: c.topics.clone(),
        fill_plan: fill_plan(c, rec.as_ref()),
        extensions: yaml_to_json(&c.extensions),
    }
}

fn summary(
    pod: &Pod,
    dir: &Path,
    cold_only: bool,
    today: &str,
    days: u32,
) -> (PodSummary, Vec<ComponentView>) {
    let comps: Vec<ComponentView> = pod
        .components
        .iter()
        .map(|c| component_view(pod, dir, c, today, days))
        .collect();
    let mut states = BTreeMap::new();
    let mut held = BTreeMap::new();
    for c in &comps {
        if let Some(s) = &c.state {
            *states.entry(s.clone()).or_insert(0) += 1;
        }
        if let Some(h) = &c.held {
            *held.entry(h.clone()).or_insert(0) += 1;
        }
    }
    let st = pod.storage.as_ref();
    let s = PodSummary {
        pod_id: pod.pod_id.clone(),
        id: pod.id.clone(),
        title: pod.title.clone(),
        kind: pod.kind.clone(),
        mediatypes: pod.mediatypes.clone(),
        content_mode: pod.content_mode.clone(),
        keep: pod.keep.map(|k| keep_str(k).to_string()),
        status: pod.status.clone(),
        lifecycle: st.map(|s| s.lifecycle.clone()),
        physical: pod.is_physical(),
        cold_only,
        components: comps.len(),
        states,
        held,
        archive_backed_up: comps.iter().filter(|c| c.archive.counts_as_backup).count(),
        view: view_str(pod.presentation().view).into(),
        topics: pod
            .topics
            .iter()
            .map(|t| TopicView {
                id: t.id.clone(),
                label: t.label.clone(),
                scheme: t.scheme.clone(),
                local: t.id.starts_with("local:"),
                promote: t.promote.clone(),
            })
            .collect(),
        cover: pod.cover.as_ref().map(|c| c.path.clone()),
        size_bytes: st.and_then(|s| s.size.as_ref()).map(|s| s.bytes),
        linked_bytes: st
            .and_then(|s| s.size.as_ref())
            .and_then(|s| s.linked_bytes),
    };
    (s, comps)
}

/// Lists the pods under the pods root. A missing root, or an offline share, gives an
/// empty list with status `missing`.
pub fn list(roots: &Roots, today: &str) -> PodList {
    let cat = load_catalog(roots.catalog.as_deref());
    let days = archive_days(&cat);
    let scan = scan_pods(&roots.pods);
    let mut pods: Vec<PodSummary> = scan
        .pods
        .iter()
        .map(|f| summary(&f.pod, &f.dir, f.cold_only, today, days).0)
        .collect();
    pods.sort_by_key(|p| p.title.to_lowercase());
    let mut problems: Vec<String> = scan
        .problems
        .iter()
        .map(|p| format!("{}: {}", p.path.display(), p.error))
        .collect();
    problems.extend(cat.problems.iter().cloned());
    PodList {
        root: roots.pods.display().to_string(),
        root_present: scan.root_present,
        status: if scan.root_present { "ok" } else { "missing" }.into(),
        catalog_present: roots
            .catalog
            .as_deref()
            .map(|c| c.is_dir())
            .unwrap_or(false),
        today: today.into(),
        pods,
        problems,
    }
}

fn holdings(pod: &Pod, cat: &Catalog, today: &str) -> Vec<HoldingView> {
    let Some(st) = pod.storage.as_ref() else {
        return Vec::new();
    };
    st.holdings
        .iter()
        .map(|h| {
            let lib = cat.libraries.get(&h.library);
            let cold = h.tier == "cold" || lib.map(|l| l.is_cold()).unwrap_or(false);
            let offline = cold && !lib.and_then(|l| l.online).unwrap_or(false);
            let verify_cue = if cold {
                match cold_status(h.verified_at.as_deref(), today, lib) {
                    ColdStatus::Counts => None,
                    ColdStatus::VerifyDue { drive } => {
                        let d = h
                            .drive_label
                            .clone()
                            .or(if drive.is_empty() { None } else { Some(drive) })
                            .unwrap_or_else(|| h.library.clone());
                        Some(format!("verify drive {d}"))
                    }
                }
            } else {
                None
            };
            HoldingView {
                library: h.library.clone(),
                tier: h.tier.clone(),
                state: h.state.clone(),
                coverage: h.coverage.clone(),
                role: lib.map(|l| l.role.clone()),
                cold,
                offline,
                drive_label: h
                    .drive_label
                    .clone()
                    .or_else(|| lib.and_then(|l| l.drive_label())),
                shelf_location: lib.and_then(|l| l.shelf_location()),
                verified_at: h.verified_at.clone(),
                verify_cue,
                components_state: h.components_state.clone(),
                remote_counted: h.remote_counted,
                filled_from: h.filled_from.clone(),
            }
        })
        .collect()
}

fn tables(pod: &Pod, dir: &Path) -> TableSummary {
    let mut t = TableSummary {
        components: None,
        remote_files: None,
        manifest_files: None,
        manifest_hash_matches: None,
        state_rows: None,
        problems: Vec::new(),
    };
    let base = dir.join("_pod");
    if let Ok(s) = std::fs::read_to_string(base.join("components.tsv")) {
        match parse_components_tsv(&s) {
            Ok(r) => t.components = Some(r.len()),
            Err(e) => t.problems.push(format!("components.tsv: {e}")),
        }
    }
    if let Ok(s) = std::fs::read_to_string(base.join("remote.tsv")) {
        match parse_remote_tsv(&s) {
            Ok(r) => t.remote_files = Some(r.len()),
            Err(e) => t.problems.push(format!("remote.tsv: {e}")),
        }
    }
    if let Ok(s) = std::fs::read_to_string(base.join("manifest.tsv")) {
        match parse_manifest_tsv(&s) {
            Ok(m) => {
                t.manifest_files = Some(m.rows.len());
                t.manifest_hash_matches = pod
                    .storage
                    .as_ref()
                    .and_then(|s| s.manifest.as_ref())
                    .and_then(|m| m.sha256.as_ref())
                    .map(|want| *want == m.original_lines_sha256);
            }
            Err(e) => t.problems.push(format!("manifest.tsv: {e}")),
        }
    }
    if let Ok(s) = std::fs::read_to_string(base.join("state.tsv")) {
        match parse_state_tsv(&s) {
            Ok((r, _)) => t.state_rows = Some(r.len()),
            Err(e) => t.problems.push(format!("state.tsv: {e}")),
        }
    }
    t
}

/// One pod by `pod_id` or by its slug `id`. `None` when there is no such pod.
pub fn detail(roots: &Roots, id: &str, today: &str) -> Option<PodDetail> {
    let cat = load_catalog(roots.catalog.as_deref());
    let days = archive_days(&cat);
    let scan = scan_pods(&roots.pods);
    let f = scan
        .pods
        .iter()
        .find(|f| f.pod.pod_id == id || f.pod.id == id)?;
    let pod = &f.pod;
    let (sum, comps) = summary(pod, &f.dir, f.cold_only, today, days);
    let ids: Vec<String> = std::iter::once(pod.pod_id.clone())
        .chain(
            pod.components
                .iter()
                .filter_map(|c| c.record.record_id.clone()),
        )
        .collect();
    let ledger = cat
        .ledger
        .current()
        .into_iter()
        .filter(|(k, e)| {
            ids.contains(&k.item_id) || e.pod_id.as_deref() == Some(pod.pod_id.as_str())
        })
        .map(|(k, e)| LedgerCopyView {
            item_id: k.item_id,
            version_id: k.version_id,
            library: k.library,
            state: format!("{:?}", e.state).to_lowercase(),
            remote_ref: e.remote_ref.clone(),
            verified_at: e.verified_at.clone(),
        })
        .collect();
    Some(PodDetail {
        summary: sum,
        summary_text: pod.summary.clone(),
        narrative: narratives(&pod.narrative),
        presentation: pod.presentation().into(),
        sections: sections(&pod.sections),
        components: comps,
        holdings: holdings(pod, &cat, today),
        ledger,
        tables: tables(pod, &f.dir),
        notes_files: pod.notes_files.clone(),
        extensions: yaml_to_json(&pod.extensions),
        read_only: true,
    })
}

/// Today as `YYYY-MM-DD` in UTC.
pub fn today_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    civil_date(secs.div_euclid(86400))
}

fn civil_date(z: i64) -> String {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}
