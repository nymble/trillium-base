// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Tests of the read-only pods view on a pods root built from the sanitized examples.

use std::path::{Path, PathBuf};

use super::view::{detail, list, today_utc, Roots};

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/pods")
}

/// Builds `<tmp>/Media/Pods` with the example pods laid out as on the share, plus
/// `<tmp>/Media/_meta/catalog`.
fn build(tag: &str) -> (PathBuf, Roots) {
    let base = std::env::temp_dir().join(format!("tbase-pods-view-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let pods = base.join("Media/Pods");
    let cat = base.join("Media/_meta/catalog");
    std::fs::create_dir_all(cat.join("libraries")).unwrap();
    std::fs::create_dir_all(cat.join("copies")).unwrap();
    let d = data();
    let cp = |from: &str, to: PathBuf| {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(d.join(from), to).unwrap();
    };
    for (folder, name) in [
        ("Samurai", "samurai"),
        ("Classics of Strategy", "strategy-classics"),
        ("Public-domain Noir", "public-domain-noir"),
        ("Three Colours trilogy", "three-colours-trilogy"),
    ] {
        let p = pods.join(folder);
        cp(&format!("{name}.pod.yaml"), p.join("pod.yaml"));
        for t in ["components", "manifest", "remote"] {
            let f = format!("{name}.{t}.tsv");
            if d.join(&f).exists() {
                cp(&f, p.join("_pod").join(format!("{t}.tsv")));
            }
        }
    }
    let sam = pods.join("Samurai");
    cp(
        "records/seven-samurai.item.yaml",
        sam.join("films/Seven Samurai (1954) [imdbid-tt0047478]/item.yaml"),
    );
    cp(
        "samurai-book-of-five-rings.item.yaml",
        sam.join("books/The Book of Five Rings (1642)/item.yaml"),
    );
    cp(
        "samurai-book-of-five-rings-audiobook.item.yaml",
        sam.join("spoken/The Book of Five Rings (audiobook)/item.yaml"),
    );
    let noir = pods.join("Public-domain Noir");
    cp(
        "noir-detour-1945.item.yaml",
        noir.join("films/Detour (1945) [imdbid-tt0037638]/item.yaml"),
    );
    cp(
        "noir-scarlet-street-1945.item.yaml",
        noir.join("films/Scarlet Street (1945) [imdbid-tt0038057]/item.yaml"),
    );
    cp(
        "noir-the-stranger-1946.item.yaml",
        noir.join("films/The Stranger (1946) [imdbid-tt0038991]/item.yaml"),
    );
    let sc = pods.join("Classics of Strategy");
    cp(
        "strategy-classics-art-of-war.item.yaml",
        sc.join("books/The Art of War (1910)/item.yaml"),
    );
    cp(
        "strategy-classics-bushido.item.yaml",
        sc.join("books/Bushido, the Soul of Japan (1905)/item.yaml"),
    );
    cp(
        "records/three-colours-red.item.yaml",
        pods.join(
            "Three Colours trilogy/films/Three Colours Red (1994) [imdbid-tt0111495]/item.yaml",
        ),
    );
    // A cold-only pod: display data under _meta/<pod_id>/.
    let mifune = super::pod::Pod::parse(
        &std::fs::read_to_string(d.join("toshiro-mifune.pod.yaml")).unwrap(),
    )
    .unwrap();
    cp(
        "toshiro-mifune.pod.yaml",
        pods.join("_meta").join(&mifune.pod_id).join("pod.yaml"),
    );

    for l in [
        "archive-org",
        "cold-vid-01",
        "cold-vid-02",
        "nas-media-pods",
        "nas-media-video",
        "pilab-ssd-pods",
    ] {
        cp(
            &format!("{l}.library.yaml"),
            cat.join("libraries").join(format!("{l}.yaml")),
        );
    }
    let mut ledger = String::new();
    for f in [
        "public-domain-noir.fill.copies.jsonl",
        "public-domain-noir.evict.copies.jsonl",
        "three-colours.copies.jsonl",
    ] {
        ledger.push_str(&std::fs::read_to_string(d.join(f)).unwrap());
    }
    std::fs::write(cat.join("copies/copies.jsonl"), ledger).unwrap();
    let roots = Roots {
        pods,
        catalog: Some(cat),
    };
    (base, roots)
}

const TODAY: &str = "2026-12-19";

#[test]
fn list_shows_active_and_cold_pods() {
    let (base, roots) = build("list");
    let l = list(&roots, TODAY);
    assert!(l.root_present);
    assert_eq!(l.status, "ok");
    assert!(l.catalog_present);
    assert_eq!(l.pods.len(), 5, "{:?}", l.problems);
    let mifune = l.pods.iter().find(|p| p.id == "toshiro-mifune").unwrap();
    assert!(mifune.cold_only);
    let noir = l
        .pods
        .iter()
        .find(|p| p.id == "public-domain-noir")
        .unwrap();
    assert!(!noir.cold_only);
    assert_eq!(noir.archive_backed_up, 3);
    assert_eq!(noir.view, "poster-wall");
    assert_eq!(noir.states.get("linked"), Some(&3));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn missing_root_is_an_empty_list() {
    let roots = Roots {
        pods: PathBuf::from("/nonexistent/Media/Pods"),
        catalog: None,
    };
    let l = list(&roots, TODAY);
    assert!(!l.root_present);
    assert_eq!(l.status, "missing");
    assert!(l.pods.is_empty());
    assert!(detail(&roots, "samurai", TODAY).is_none());
}

#[test]
fn noir_detail_archive_badges_keep_and_fill_plan() {
    let (base, roots) = build("noir");
    let d = detail(&roots, "public-domain-noir", TODAY).unwrap();
    assert!(d.read_only);
    assert_eq!(d.presentation.view, "poster-wall");
    assert_eq!(d.narrative.len(), 1);
    assert!(!d.narrative[0].is_fact);
    assert!(d.narrative[0].preferred);
    assert!(d.narrative[0].attribution.starts_with("From Grokipedia"));
    let detour = d
        .components
        .iter()
        .find(|c| c.key == "detour-1945")
        .unwrap();
    assert_eq!(detour.state.as_deref(), Some("linked"));
    assert_eq!(
        detour.availability.as_deref(),
        Some("available from archive.org")
    );
    assert_eq!(detour.archive.status, "backed_up");
    assert_eq!(detour.archive.label, "Backed up (archive.org)");
    assert_eq!(
        detour.archive.checked_at.as_deref(),
        Some("2026-12-15T11:00:00-08:00")
    );
    assert_eq!(detour.keep, "cache");
    assert_eq!(detour.record_kind, "movie");
    assert_eq!(detour.record_status.as_deref(), Some("linked"));
    assert_eq!(detour.narrative.len(), 1);
    let plan = detour.fill_plan.as_ref().unwrap();
    assert_eq!(plan.fill_policy.as_deref(), Some("auto"));
    assert_eq!(plan.default_bytes, 1783076042);
    assert!(plan.files[0].best_quality);
    assert_eq!(plan.files.last().unwrap().select, "optional");
    // Holdings: links-only on the pods library, 3 archive.org copies counted.
    assert_eq!(d.holdings[0].coverage, "links-only");
    assert_eq!(d.holdings[0].remote_counted, Some(3));
    assert_eq!(d.tables.remote_files, Some(9));
    assert_eq!(d.tables.manifest_hash_matches, Some(true));
    // Ledger: Detour filled then evicted on the pods library; archive.org copy present.
    let detour_id = detour.record_id.clone().unwrap();
    let nas = d
        .ledger
        .iter()
        .find(|e| e.item_id == detour_id && e.library == "nas-media-pods")
        .unwrap();
    assert_eq!(nas.state, "removed");
    assert!(d
        .ledger
        .iter()
        .any(|e| e.library == "archive-org" && e.remote_ref.as_deref() == Some("ia:Detour")));
    // Lookup by pod_id works too.
    assert!(detail(&roots, &d.summary.pod_id, TODAY).is_some());
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn archive_recheck_windows() {
    let (base, roots) = build("window");
    let later = detail(&roots, "public-domain-noir", "2027-04-01").unwrap();
    let detour = later
        .components
        .iter()
        .find(|c| c.key == "detour-1945")
        .unwrap();
    assert_eq!(detour.archive.status, "recheck_due");
    assert!(!detour.archive.counts_as_backup);

    // Samurai's linked book has no remote_check: not yet re-checked.
    let sam = detail(&roots, "samurai", TODAY).unwrap();
    let book = sam
        .components
        .iter()
        .find(|c| c.key == "book-of-five-rings")
        .unwrap();
    assert_eq!(book.archive.status, "not_yet_rechecked");
    assert_eq!(book.keep, "pinned");
    assert_eq!(book.record_kind, "item");
    assert_eq!(book.narrative[0].source, "grokipedia");
    let film = sam
        .components
        .iter()
        .find(|c| c.key == "seven-samurai-1954")
        .unwrap();
    assert_eq!(film.archive.status, "not_linked");
    assert_eq!(film.keep, "pinned");
    assert_eq!(film.keep_source, "record");
    let audio = sam
        .components
        .iter()
        .find(|c| c.key == "book-of-five-rings-audiobook")
        .unwrap();
    assert_eq!(
        audio.fill_plan.as_ref().unwrap().fill_policy.as_deref(),
        Some("hold-until-rights-checked")
    );

    // Copy changed: rewrite the recorded re-check result.
    let p = roots.pods.join("Public-domain Noir/pod.yaml");
    let text = std::fs::read_to_string(&p)
        .unwrap()
        .replace("checksums_match: true", "checksums_match: false");
    std::fs::write(&p, text).unwrap();
    let changed = detail(&roots, "public-domain-noir", TODAY).unwrap();
    assert!(changed
        .components
        .iter()
        .all(|c| c.archive.status == "copy_changed"));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn cold_holdings_offline_and_verify_cue() {
    let (base, roots) = build("cold");
    let tc = detail(&roots, "three-colours-trilogy", TODAY).unwrap();
    let cold = tc.holdings.iter().find(|h| h.cold).unwrap();
    assert!(cold.offline);
    assert_eq!(cold.drive_label.as_deref(), Some("COLD-VID-01"));
    assert!(cold.shelf_location.is_some());
    assert_eq!(cold.verify_cue, None);
    let old = detail(&roots, "three-colours-trilogy", "2028-01-01").unwrap();
    let cold = old.holdings.iter().find(|h| h.cold).unwrap();
    assert_eq!(cold.verify_cue.as_deref(), Some("verify drive COLD-VID-01"));
    assert_eq!(cold.state, "present");
    let white = tc
        .components
        .iter()
        .find(|c| c.key == "three-colours-white-1994")
        .unwrap();
    assert_eq!(white.held.as_deref(), Some("cold-only"));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn sections_topics_references_and_presentation() {
    let (base, roots) = build("sections");
    let sam = detail(&roots, "samurai", TODAY).unwrap();
    assert_eq!(sam.presentation.view, "series-browser");
    let musashi = sam.sections.iter().find(|s| s.id == "musashi").unwrap();
    assert_eq!(musashi.view.as_deref(), Some("shelf"));
    assert!(sam
        .summary
        .topics
        .iter()
        .any(|t| t.local && t.label.starts_with("Niten")));
    let sc = detail(&roots, "strategy-classics", TODAY).unwrap();
    assert_eq!(sc.presentation.view, "shelf");
    let r = sc
        .components
        .iter()
        .find(|c| c.key == "book-of-five-rings")
        .unwrap();
    assert!(r.reference);
    assert!(!r.card.as_deref().unwrap().ends_with('/'));
    let bushido = sc
        .components
        .iter()
        .find(|c| c.key == "bushido-1905")
        .unwrap();
    assert_eq!(bushido.narrative[0].source, "wikipedia");
    let mifune = detail(&roots, "toshiro-mifune", TODAY).unwrap();
    assert!(mifune.summary.cold_only);
    assert_eq!(mifune.presentation.view, "stills-gallery");
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn today_is_a_date() {
    let t = today_utc();
    assert_eq!(t.len(), 10);
    assert!(super::time::utc_day(&t).is_some());
    assert!(t.as_str() >= "2026-12-19");
}

#[test]
fn keep_none_with_counting_archive_copy_is_normal() {
    let (base, roots) = build("keepnone");
    let p = roots
        .pods
        .join("Public-domain Noir/films/Detour (1945) [imdbid-tt0037638]/item.yaml");
    let text = std::fs::read_to_string(&p)
        .unwrap()
        .replace("\nkeep: cache", "\nkeep: none");
    std::fs::write(&p, text).unwrap();
    let d = detail(&roots, "public-domain-noir", TODAY).unwrap();
    let detour = d
        .components
        .iter()
        .find(|c| c.key == "detour-1945")
        .unwrap();
    assert_eq!(detour.keep, "none");
    assert!(detour.normal_without_local_copy);
    // Once the archive.org re-check is overdue the copy no longer counts, so it is not normal.
    let later = detail(&roots, "public-domain-noir", "2027-04-01").unwrap();
    let detour = later
        .components
        .iter()
        .find(|c| c.key == "detour-1945")
        .unwrap();
    assert!(!detour.normal_without_local_copy);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn unknown_presentation_falls_back_to_list() {
    let (base, roots) = build("fallback");
    let p = roots.pods.join("Public-domain Noir/pod.yaml");
    let text =
        std::fs::read_to_string(&p)
            .unwrap()
            .replacen("view: poster-wall", "view: hologram", 1);
    std::fs::write(&p, text).unwrap();
    let d = detail(&roots, "public-domain-noir", TODAY).unwrap();
    assert_eq!(d.presentation.view, "list");
    assert_eq!(d.presentation.unknown_view.as_deref(), Some("hologram"));
    let _ = std::fs::remove_dir_all(base);
}
