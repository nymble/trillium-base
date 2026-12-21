// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Tests of the lean v0.4 reader on a sanitized fixture archive modelled on the live
//! trilogy pod under `Movies/`.

use std::path::{Path, PathBuf};

use super::copies::CopyLedger;
use super::library::{cold_status, ColdStatus, LibraryRecord};
use super::pod::{Keep, View};
use super::v04::{inspect_folder, scan_archive, schema_of, Movie04, Pod04};

fn media() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/pods/v04/Media")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(media().join(rel)).unwrap()
}

const TRI: &str = "Movies/Harbour Watch trilogy";

#[test]
fn v04_pod_reads_display_fields() {
    let (p, unknown) = Pod04::parse(&read(&format!("{TRI}/pod.yaml"))).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(p.id, "harbour-watch-trilogy");
    assert_eq!(p.kind, "trilogy");
    assert!(p.summary.starts_with("Three harbour action comedies"));
    assert_eq!(p.cover.as_deref(), Some("cover.jpg"));
    let pres = p.presentation.clone().unwrap();
    assert_eq!(pres.view.as_deref(), Some("poster-wall"));
    assert_eq!(pres.sort.as_deref(), Some("release"));
    assert_eq!(pres.caption, vec!["title", "year"]);
    let parent = p.parent.clone().unwrap();
    assert_eq!(
        (parent.id.as_str(), parent.path.as_str()),
        ("movies", "Movies")
    );
    assert_eq!(p.items.len(), 3);
    let first = &p.items[0];
    assert_eq!(first.kind, "film");
    assert_eq!(first.runtime_min, Some(100));
    assert!(first.image.as_deref().unwrap().ends_with("/thumb.jpg"));
    assert!(first.video.as_deref().unwrap().ends_with(".mp4"));
    assert_eq!(first.subtitles.len(), 1);
    assert_eq!(first.ids.imdb.as_deref(), Some("tt0000001"));
    assert_eq!(first.ids.tmdb.as_deref(), Some("1001"));
    assert_eq!(first.state.as_deref(), Some("verified"));
    assert_eq!(first.derived_held(), Some("yes"));
    assert_eq!(first.keep, Some(Keep::Pinned));
    assert_eq!(p.years.as_ref().and_then(|y| y.last), Some(1992));
}

#[test]
fn v04_movie_reads_display_fields_and_files() {
    let rel = format!("{TRI}/Harbour Watch 2 (1988) [imdbid-tt0000002]/item.yaml");
    let (m, unknown) = Movie04::parse(&read(&rel)).unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert_eq!(m.title, "Harbour Watch 2");
    assert_eq!(m.runtime_min, Some(121));
    assert_eq!(m.director, vec!["A. Director"]);
    assert_eq!(m.status.as_deref(), Some("review"));
    let img = m.image.clone().unwrap();
    assert_eq!(
        (img.file.as_str(), img.kind.as_str()),
        ("thumb.jpg", "frame")
    );
    assert_eq!(m.files.len(), 4);
    assert!(m.files.iter().all(|f| f.sha256.len() == 64));
    assert_eq!(m.extras.len(), 1);
    assert_eq!(m.extras[0].kind.as_deref(), Some("trailer"));
    assert_eq!(m.part_of.as_ref().and_then(|p| p.seq), Some(2));
    assert!(m.streams.is_some());
    assert!(m.total_bytes() > 4096);
    let single = Movie04::parse(&read(
        "Movies/Quiet Harbour (1979) [imdbid-tt0000004]/item.yaml",
    ))
    .unwrap()
    .0;
    assert_eq!(single.image.unwrap().kind, "poster");
}

#[test]
fn v04_maps_to_shared_model() {
    let (p, _) = Pod04::parse(&read(&format!("{TRI}/pod.yaml"))).unwrap();
    let pod = p.to_pod();
    assert_eq!(pod.schema, "media-archive.pod/v0.4");
    assert_eq!(pod.components.len(), 3);
    assert_eq!(pod.presentation().view, View::PosterWall);
    assert_eq!(pod.presentation().sort.as_deref(), Some("year"));
    assert_eq!(
        pod.cover.as_ref().map(|c| c.path.as_str()),
        Some("cover.jpg")
    );
    let c = &pod.components[0];
    assert_eq!(c.record.schema, "media-archive.movie/v0.4");
    assert!(c.record.path.as_deref().unwrap().ends_with("/item.yaml"));
    assert_eq!(c.held.as_deref(), Some("yes"));
    assert_eq!(pod.effective_keep(c, None).0, Keep::Pinned);

    let (mv, _) = Pod04::parse(&read("Movies/pod.yaml")).unwrap();
    let movies = mv.to_pod();
    assert_eq!(movies.kind, "library");
    let nested = movies.component("harbour-watch-trilogy").unwrap();
    assert_eq!(nested.record.schema, "media-archive.pod/v0.4");
    let linked = movies.component("night-ferry-1951").unwrap();
    assert_eq!(linked.state.as_deref(), Some("linked"));
    assert_eq!(linked.held.as_deref(), Some("no"));
}

#[test]
fn v04_unknown_keys_are_reported_not_fatal() {
    let text = read(&format!("{TRI}/pod.yaml")) + "narrative: []\n";
    let text = text.replace("  seq: 1\n", "  seq: 1\n  held: yes\n");
    let (p, unknown) = Pod04::parse(&text).unwrap();
    assert_eq!(p.items.len(), 3);
    assert_eq!(unknown, vec!["narrative", "items[0].held"]);
    assert!(Pod04::parse(&read("Movies/pod.yaml").replace("/v0.4", "/v0.3.1")).is_err());
}

#[test]
fn v04_folder_allows_nfo_and_ignores_dropped_files() {
    let (p, _) = Pod04::parse(&read(&format!("{TRI}/pod.yaml"))).unwrap();
    let dir = media().join(TRI);
    let f = inspect_folder(&dir, &p);
    assert!(f.cover_present);
    assert!(!f.manifest_present);
    assert_eq!(f.nfo_sidecars.len(), 1, "{:?}", f.nfo_sidecars);
    assert!(f.nfo_sidecars[0].ends_with("/movie.nfo"));
    assert_eq!(f.extras_dirs.len(), 1);
    assert!(f.missing.is_empty(), "{:?}", f.missing);

    // A copy with dropped v0.3.1 files, a manifest and a missing image.
    let tmp = std::env::temp_dir().join(format!("tbase-v04-folder-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_dir(&dir, &tmp);
    let film = tmp.join("Harbour Watch (1985) [imdbid-tt0000001]");
    for n in ["probe.tsv", "origin.tsv", "files.tsv", "fileinfo.tsv"] {
        std::fs::write(film.join(n), "x\n").unwrap();
    }
    std::fs::create_dir_all(film.join("metadata")).unwrap();
    std::fs::write(film.join("metadata/wikidata.json"), "{}").unwrap();
    std::fs::remove_file(tmp.join("Harbour Watch 3 (1992) [imdbid-tt0000003]/thumb.jpg")).unwrap();
    let manifest =
        "#path\tbytes\tsha256\tmd5\tsha1\tsource\tcomponent\ncover.jpg\t1\t00\t-\t-\toriginal\t-\n";
    std::fs::write(tmp.join("manifest.tsv"), manifest).unwrap();
    let f = inspect_folder(&tmp, &p);
    assert_eq!(f.dropped_present.len(), 5, "{:?}", f.dropped_present);
    assert!(f.manifest_present);
    assert_eq!(f.manifest_files, Some(1));
    assert_eq!(f.missing.len(), 1, "{:?}", f.missing);
    assert!(f.missing[0].starts_with("harbour-watch-3-1992: image"));
    let _ = std::fs::remove_dir_all(&tmp);
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

#[test]
fn v04_scan_finds_movies_nested_and_mixed_pods() {
    let s = scan_archive(&media());
    assert!(s.root_present);
    assert!(s.problems.is_empty(), "{:?}", s.problems);
    let mut ids: Vec<&str> = s.pods.iter().map(|p| p.pod.id.as_str()).collect();
    ids.sort();
    assert_eq!(
        ids,
        vec!["harbour-stories", "harbour-watch-trilogy", "movies"]
    );
    let movies = s.pods.iter().find(|p| p.pod.id == "movies").unwrap();
    assert_eq!(movies.dir, media().join("Movies"));
    assert!(movies
        .pod
        .components
        .iter()
        .any(|c| c.kind.as_deref() == Some("pod")));
}

#[test]
fn v04_scan_when_movies_has_no_pod_and_missing_base() {
    let tmp = std::env::temp_dir().join(format!("tbase-v04-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_dir(&media(), &tmp);
    std::fs::remove_file(tmp.join("Movies/pod.yaml")).unwrap();
    let s = scan_archive(&tmp);
    let mut ids: Vec<&str> = s.pods.iter().map(|p| p.pod.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, vec!["harbour-stories", "harbour-watch-trilogy"]);
    // Scanning from Movies/ itself works too.
    let s = scan_archive(&tmp.join("Movies"));
    assert_eq!(s.pods.len(), 1);
    let missing = scan_archive(&tmp.join("nope"));
    assert!(!missing.root_present && missing.pods.is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v04_scan_keeps_v031_pods() {
    let tmp = std::env::temp_dir().join(format!("tbase-v04-mixed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_dir(&media(), &tmp);
    let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/pods/samurai.pod.yaml");
    std::fs::create_dir_all(tmp.join("Pods/Samurai")).unwrap();
    std::fs::copy(old, tmp.join("Pods/Samurai/pod.yaml")).unwrap();
    let s = scan_archive(&tmp);
    assert!(s
        .pods
        .iter()
        .any(|p| p.pod.id == "samurai" && p.pod.schema.ends_with("v0.3.1")));
    assert_eq!(s.pods.len(), 4);
    assert_eq!(
        schema_of(&read("Movies/pod.yaml")).as_deref(),
        Some("media-archive.pod/v0.4")
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn ledger_and_cold_rules_still_apply() {
    let ledger = CopyLedger::parse(&read("_meta/catalog/copies/copies.jsonl"));
    assert!(ledger.problems.is_empty(), "{:?}", ledger.problems);
    assert!(!ledger.current().is_empty());
    let cold = LibraryRecord::parse(&read("_meta/catalog/libraries/cold-vid-01.yaml")).unwrap();
    assert!(cold.is_cold());
    assert_eq!(
        cold_status(Some("2026-12-15T11:30:00-08:00"), "2026-12-19", Some(&cold)),
        ColdStatus::Counts
    );
    assert!(matches!(
        cold_status(Some("2026-12-15T11:30:00-08:00"), "2028-01-01", Some(&cold)),
        ColdStatus::VerifyDue { .. }
    ));
}
