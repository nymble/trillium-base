// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Tests against sanitized copies of the pod schema v0.3.1 examples.

use std::path::{Path, PathBuf};

use super::copies::{parse_holdings_tsv, CopyLedger, CopyState};
use super::library::{
    archive_status, cold_status, ArchiveStatus, ColdStatus, LibraryRecord, LibraryRole,
};
use super::pod::{Keep, KeepSource, Pod, PodError, RecordSchema, View};
use super::record::ComponentRecord;
use super::scan::scan_pods;
use super::tables::*;

fn fx(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/pods")
        .join(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn pod(name: &str) -> Pod {
    Pod::parse(&fx(&format!("{name}.pod.yaml"))).unwrap_or_else(|e| panic!("{name}: {e}"))
}

const PODS: [&str; 5] = [
    "samurai",
    "strategy-classics",
    "public-domain-noir",
    "three-colours-trilogy",
    "toshiro-mifune",
];

#[test]
fn all_example_pods_parse() {
    let expect = [
        ("samurai", 6, "mixed"),
        ("strategy-classics", 3, "mixed"),
        ("public-domain-noir", 3, "link-only"),
        ("three-colours-trilogy", 3, "full"),
        ("toshiro-mifune", 2, "full"),
    ];
    for (name, n, mode) in expect {
        let p = pod(name);
        assert_eq!(p.components.len(), n, "{name}");
        assert_eq!(p.content_mode.as_deref(), Some(mode), "{name}");
        assert_eq!(p.pod_id.len(), 36, "{name}");
        assert!(p.is_physical(), "{name}");
    }
}

#[test]
fn rejects_other_schema_ids() {
    let text = fx("samurai.pod.yaml")
        .replace("media-archive.pod/v0.3.1", "media-archive.movie-group/v0.2");
    assert!(matches!(
        Pod::parse(&text),
        Err(PodError::UnsupportedSchema(_))
    ));
}

#[test]
fn component_dispatch_by_record_schema() {
    let p = pod("samurai");
    assert_eq!(
        p.component("seven-samurai-1954").unwrap().record_schema(),
        RecordSchema::Movie("0.3.1".into())
    );
    assert_eq!(
        p.component("book-of-five-rings").unwrap().record_schema(),
        RecordSchema::Item("0.2".into())
    );
    assert_eq!(
        p.component("book-of-five-rings-audiobook")
            .unwrap()
            .record_schema(),
        RecordSchema::Item("0.2".into())
    );
    assert_eq!(
        RecordSchema::parse("music-archive.album/v1"),
        RecordSchema::Album("1".into())
    );
    assert_eq!(
        RecordSchema::parse("media-archive.pod/v0.3.1"),
        RecordSchema::Pod("0.3.1".into())
    );
    // A wanted component has no record path and no record id.
    let sanjuro = p.component("sanjuro-1962").unwrap();
    assert_eq!(sanjuro.state.as_deref(), Some("wanted"));
    assert!(sanjuro.record.record_id.is_none());
}

#[test]
fn states_held_and_references() {
    let p = pod("samurai");
    let h = p.component("harakiri-1962").unwrap();
    assert_eq!(
        (h.state.as_deref(), h.held.as_deref()),
        (Some("verified"), Some("cold-only"))
    );
    let m = pod("toshiro-mifune");
    for c in &m.components {
        assert!(c.is_reference());
        assert!(c.home_pod_id.is_some());
        let card = c.card.clone().unwrap();
        assert!(!card.ends_with('/'), "{card}");
        assert_eq!(c.record_path().as_deref(), Some(card.as_str()));
    }
    // Trailing slash on the card and record path is removed.
    let s = pod("strategy-classics");
    let r = s.component("book-of-five-rings").unwrap();
    assert!(r.is_reference());
    assert_eq!(
        r.card.as_deref(),
        Some("_pod/cards/39c35305-21bb-58c8-9440-1ffa1336334c")
    );
    assert_eq!(r.record_path(), r.card);
    // A wanted component may omit placement.
    let t = pod("three-colours-trilogy");
    assert!(t
        .component("three-colours-blue-1993")
        .unwrap()
        .placement
        .is_none());
}

#[test]
fn keep_precedence_and_defaults() {
    let sam = pod("samurai");
    assert_eq!(sam.keep, Some(Keep::Pinned));
    let book = sam.component("book-of-five-rings").unwrap();
    assert_eq!(
        sam.effective_keep(book, None),
        (Keep::Pinned, KeepSource::Component)
    );
    let audio = sam.component("book-of-five-rings-audiobook").unwrap();
    assert_eq!(
        sam.effective_keep(audio, None),
        (Keep::Cache, KeepSource::Component)
    );
    // Record keep wins over component and pod.
    assert_eq!(
        sam.effective_keep(audio, Some(Keep::None)),
        (Keep::None, KeepSource::Record)
    );
    let film = sam.component("seven-samurai-1954").unwrap();
    assert_eq!(
        sam.effective_keep(film, None),
        (Keep::Pinned, KeepSource::Pod)
    );

    let noir = pod("public-domain-noir");
    let detour = noir.component("detour-1945").unwrap();
    assert_eq!(noir.effective_keep(detour, None).0, Keep::Cache);

    let sc = pod("strategy-classics");
    assert_eq!(
        sc.effective_keep(sc.component("bushido-1905").unwrap(), None),
        (Keep::Pinned, KeepSource::Component)
    );
    assert_eq!(
        sc.effective_keep(sc.component("art-of-war-1910").unwrap(), None)
            .0,
        Keep::Cache
    );

    // No keep anywhere: cache for archive.org-linked content, pinned otherwise.
    let tc = pod("three-colours-trilogy");
    assert_eq!(tc.keep, None);
    assert_eq!(
        tc.effective_keep(tc.component("three-colours-red-1994").unwrap(), None),
        (Keep::Pinned, KeepSource::Default)
    );
    let mut linked = noir.clone();
    linked.keep = None;
    let mut d = linked.component("detour-1945").unwrap().clone();
    d.keep = None;
    assert_eq!(
        linked.effective_keep(&d, None),
        (Keep::Cache, KeepSource::Default)
    );
}

#[test]
fn archive_status_rules() {
    let now = "2026-12-18T12:00:00-08:00";
    let noir = pod("public-domain-noir");
    let detour = noir.component("detour-1945").unwrap();
    assert!(detour.archive_linked());
    assert_eq!(
        archive_status(true, &detour.remote_check, now, 90),
        ArchiveStatus::BackedUp
    );
    assert!(archive_status(true, &detour.remote_check, now, 90).counts());
    // Exactly 90 days is still fresh; 91 is due.
    assert_eq!(
        archive_status(true, &detour.remote_check, "2027-03-15", 90),
        ArchiveStatus::BackedUp
    );
    assert_eq!(
        archive_status(true, &detour.remote_check, "2027-03-16", 90),
        ArchiveStatus::RecheckDue
    );
    let mut changed = detour.remote_check.clone();
    changed[0].checksums_match = Some(false);
    assert_eq!(
        archive_status(true, &changed, now, 90),
        ArchiveStatus::CopyChanged
    );
    assert!(!ArchiveStatus::CopyChanged.counts());

    // Samurai's linked book has no remote_check: not yet re-checked.
    let sam = pod("samurai");
    let book = sam.component("book-of-five-rings").unwrap();
    assert!(book.remote_check.is_empty());
    assert_eq!(
        archive_status(book.archive_linked(), &book.remote_check, now, 90),
        ArchiveStatus::NotYetRechecked
    );
    let film = sam.component("seven-samurai-1954").unwrap();
    assert_eq!(
        archive_status(film.archive_linked(), &film.remote_check, now, 90),
        ArchiveStatus::NotLinked
    );

    // keep none with a counting archive.org copy is a normal backed-up state.
    let mut none = detour.clone();
    none.keep = Some(Keep::None);
    let (k, _) = noir.effective_keep(&none, None);
    assert_eq!(k, Keep::None);
    assert!(archive_status(true, &none.remote_check, now, 90).counts());
}

#[test]
fn remote_fill_plan_default_files_first() {
    let noir = pod("public-domain-noir");
    let r = noir
        .component("detour-1945")
        .unwrap()
        .remote
        .clone()
        .unwrap();
    assert_eq!(r.fill_policy.as_deref(), Some("auto"));
    let files = r.default_fill_files();
    assert_eq!(files.len(), 2);
    assert!(files
        .iter()
        .all(|f| f.ia_source.as_deref() == Some("original")));
    assert_eq!(
        files.iter().map(|f| f.size.unwrap_or(0)).sum::<u64>(),
        1783076042
    );
    let sam = pod("samurai");
    let audio = sam
        .component("book-of-five-rings-audiobook")
        .unwrap()
        .remote
        .clone()
        .unwrap();
    assert_eq!(
        audio.fill_policy.as_deref(),
        Some("hold-until-rights-checked")
    );
    assert_eq!(
        audio.sources[0].rights.as_ref().unwrap().status.as_deref(),
        Some("unknown")
    );
}

#[test]
fn narrative_keeps_attribution() {
    let noir = pod("public-domain-noir");
    assert_eq!(noir.narrative.len(), 1);
    let n = &noir.narrative[0];
    assert_eq!(n.source, "grokipedia");
    assert!(n.attribution.starts_with("From Grokipedia"));
    assert!(!n.excerpt.is_empty());
    let bushido = ComponentRecord::parse(&fx("strategy-classics-bushido.item.yaml")).unwrap();
    assert_eq!(bushido.narrative[0].source, "wikipedia");
    assert!(bushido.narrative[0].attribution.contains("CC BY-SA 4.0"));
}

#[test]
fn presentation_hints_and_fallback() {
    assert_eq!(
        pod("public-domain-noir").presentation().view,
        View::PosterWall
    );
    let noir = pod("public-domain-noir").presentation();
    assert_eq!(noir.poster_aspect.as_deref(), Some("2:3"));
    assert_eq!(noir.show_unheld, Some(true));
    assert!(noir.landing_blocks.contains(&"fill".to_string()));
    let sam = pod("samurai");
    assert_eq!(sam.presentation().view, View::SeriesBrowser);
    let musashi = &sam.sections.iter().find(|s| s.id == "musashi").unwrap();
    assert_eq!(musashi.view(), Some(View::Shelf));
    assert_eq!(pod("strategy-classics").presentation().view, View::Shelf);
    assert_eq!(
        pod("toshiro-mifune").presentation().view,
        View::StillsGallery
    );
    assert_eq!(
        pod("toshiro-mifune")
            .presentation()
            .gallery_layout
            .as_deref(),
        Some("strip")
    );
    // No presentation: list. Unknown view or keys: list, no error.
    assert_eq!(
        pod("three-colours-trilogy").presentation().view,
        View::PosterWall
    );
    let mut p = pod("samurai");
    p.presentation = None;
    assert_eq!(p.presentation().view, View::List);
    let text =
        fx("samurai.pod.yaml").replace("view: series-browser", "view: hologram\n  future_key: 1");
    let p = Pod::parse(&text).unwrap();
    assert_eq!(p.presentation().view, View::List);
    assert_eq!(p.presentation().unknown_view.as_deref(), Some("hologram"));
}

#[test]
fn extensions_are_kept_not_rejected() {
    let sam = pod("samurai");
    let film = sam.component("seven-samurai-1954").unwrap();
    assert!(film
        .extensions
        .contains_key(serde_yaml::Value::String("samurai".into())));
    let text =
        fx("samurai.pod.yaml").replacen("kind: topic", "kind: topic\nfuture_top_level: {a: 1}", 1);
    assert!(Pod::parse(&text).is_ok());
}

#[test]
fn sections_and_topics() {
    let sam = pod("samurai");
    assert_eq!(sam.sections.len(), 3);
    let by_dir = &sam.sections[0];
    assert_eq!(by_dir.children.len(), 2);
    assert!(sam.topics.iter().any(
        |t| t.id == "local:samurai/niten-ichi-ryu" && t.promote.as_deref() == Some("proposed")
    ));
}

#[test]
fn holdings_in_storage() {
    let noir = pod("public-domain-noir");
    let h = &noir.storage.as_ref().unwrap().holdings;
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].coverage, "links-only");
    assert_eq!(h[0].remote_counted, Some(3));
    let sam = pod("samurai");
    let cold = sam
        .storage
        .as_ref()
        .unwrap()
        .holdings
        .iter()
        .find(|h| h.tier == "cold")
        .unwrap();
    assert_eq!(cold.drive_label.as_deref(), Some("COLD-VID-02"));
}

#[test]
fn component_records_dispatch() {
    let cases = [
        (
            "records/seven-samurai.item.yaml",
            RecordSchema::Movie("0.3.1".into()),
        ),
        (
            "records/stalker.item.yaml",
            RecordSchema::Movie("0.3.1".into()),
        ),
        (
            "records/three-colours-red.item.yaml",
            RecordSchema::Movie("0.3.1".into()),
        ),
        (
            "noir-detour-1945.item.yaml",
            RecordSchema::Movie("0.3.1".into()),
        ),
        (
            "samurai-book-of-five-rings.item.yaml",
            RecordSchema::Item("0.2".into()),
        ),
        (
            "strategy-classics-bushido.item.yaml",
            RecordSchema::Item("0.2".into()),
        ),
    ];
    for (f, schema) in cases {
        let r = ComponentRecord::parse(&fx(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
        assert_eq!(r.record_schema(), schema, "{f}");
        assert_eq!(r.record_id.as_deref().map(str::len), Some(36), "{f}");
    }
    let red = ComponentRecord::parse(&fx("records/three-colours-red.item.yaml")).unwrap();
    assert_eq!(red.versions.len(), 2);
    assert_eq!(
        red.placement.as_ref().unwrap().pod.as_deref(),
        Some("three-colours-trilogy")
    );
    let detour = ComponentRecord::parse(&fx("noir-detour-1945.item.yaml")).unwrap();
    assert!(detour.is_linked());
    assert_eq!(detour.keep, Some(Keep::Cache));
    assert_eq!(detour.canonical.as_deref(), Some("ia://Detour"));
    // A linked film keeps remote on its version.
    let remote = detour.remote.clone().unwrap();
    assert_eq!(remote.sources[0].identifier.as_deref(), Some("Detour"));
    let seven = ComponentRecord::parse(&fx("records/seven-samurai.item.yaml")).unwrap();
    assert_eq!(seven.keep, Some(Keep::Pinned));
}

#[test]
fn pod_tables_by_header_name() {
    let comps = parse_components_tsv(&fx("samurai.components.tsv")).unwrap();
    assert_eq!(comps.len(), 6);
    let sanjuro = comps.iter().find(|c| c.key == "sanjuro-1962").unwrap();
    assert_eq!(sanjuro.record_path, None);
    assert_eq!(sanjuro.state.as_deref(), Some("wanted"));
    let tc = parse_components_tsv(&fx("three-colours-trilogy.components.tsv")).unwrap();
    let blue = tc
        .iter()
        .find(|c| c.key == "three-colours-blue-1993")
        .unwrap();
    assert_eq!(
        (blue.record_path.clone(), blue.placement.clone()),
        (None, None)
    );

    for name in [
        "samurai",
        "public-domain-noir",
        "strategy-classics",
        "three-colours-trilogy",
    ] {
        let p = pod(name);
        let m = parse_manifest_tsv(&fx(&format!("{name}.manifest.tsv"))).unwrap();
        let want = p
            .storage
            .as_ref()
            .unwrap()
            .manifest
            .as_ref()
            .unwrap()
            .sha256
            .clone()
            .unwrap();
        assert_eq!(m.original_lines_sha256, want, "{name} original-lines hash");
        // components.tsv agrees with the pod's components.
        let cf = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("testdata/pods/{name}.components.tsv"));
        if cf.exists() {
            let rows = parse_components_tsv(&std::fs::read_to_string(cf).unwrap()).unwrap();
            assert_eq!(rows.len(), p.components.len(), "{name}");
            for r in rows {
                let c = p.component(&r.key).unwrap();
                assert_eq!(c.record.schema, r.schema);
                assert_eq!(c.state, r.state);
            }
        }
    }

    let remote = parse_remote_tsv(&fx("public-domain-noir.remote.tsv")).unwrap();
    assert_eq!(remote.len(), 9);
    assert_eq!(
        remote
            .iter()
            .filter(|r| r.select.as_deref() == Some("default"))
            .count(),
        6
    );
    assert!(remote.iter().all(|r| r.sha256.is_none() && r.md5.is_some()));
    let sr = parse_remote_tsv(&fx("samurai.remote.tsv")).unwrap();
    assert!(sr.iter().any(|r| r.select.as_deref() == Some("skip")));

    let (fill, keep_col) = parse_state_tsv(&fx("public-domain-noir.state-after-fill.tsv")).unwrap();
    assert!(!keep_col);
    assert_eq!(fill[0].state, "verified");
    assert_eq!(
        fill[0].verified_at.as_deref(),
        Some("2026-12-16T09:06:00-08:00")
    );
    assert!(fill[1].verified_at.is_none());
    let (evict, keep_col) =
        parse_state_tsv(&fx("public-domain-noir.state-after-evict.tsv")).unwrap();
    assert!(keep_col);
    assert!(evict
        .iter()
        .all(|r| r.state == "linked" && r.keep.as_deref() == Some("cache")));

    // Column order does not matter; a missing required column is an error.
    let rows =
        parse_components_tsv("state\tkey\tschema\nlinked\ta\tmedia-archive.item/v0.2\n").unwrap();
    assert_eq!(rows[0].key, "a");
    assert!(parse_components_tsv("schema\n x\n").is_err());
}

#[test]
fn copy_ledger_examples() {
    let mut all = CopyLedger::default();
    let mut count = 0;
    for f in [
        "public-domain-noir.fill.copies.jsonl",
        "public-domain-noir.evict.copies.jsonl",
        "three-colours.copies.jsonl",
    ] {
        let l = CopyLedger::parse(&fx(f));
        assert!(l.problems.is_empty(), "{f}: {:?}", l.problems);
        count += l.events.len();
        all.events.extend(l.events);
    }
    assert_eq!(count, 13);
    assert!(all
        .events
        .iter()
        .any(|e| e.remote_ref.as_deref() == Some("ia:Detour")
            && e.verified_by == ["size", "md5", "sha1"]
            && e.op_id.is_some()));
    assert!(all.events.iter().any(|e| e.is_pod_event()));

    // Detour on the pods library: filled, then evicted -> removed.
    let detour = "7c2a1c0c-17fa-5592-ab78-c59f1febc14c";
    let cur = all.current();
    let on_nas = cur
        .iter()
        .find(|(k, _)| k.item_id == detour && k.library == "nas-media-pods")
        .map(|(_, e)| *e)
        .unwrap();
    assert_eq!(on_nas.state, CopyState::Removed);
    let on_ia = cur
        .iter()
        .find(|(k, _)| k.item_id == detour && k.library == "archive-org")
        .map(|(_, e)| *e)
        .unwrap();
    assert_eq!(on_ia.state, CopyState::Present);
    // Two versions of one film are separate copies.
    let red = all.current_for_item("ffe20f28-df7a-5bc8-a3a8-3179c582f0f3");
    let mut versions: Vec<_> = red.iter().filter_map(|e| e.version_id.clone()).collect();
    versions.sort();
    versions.dedup();
    assert_eq!(versions.len(), 2);
}

#[test]
fn copy_ledger_rejects_bad_lines() {
    let good = fx("three-colours.copies.jsonl");
    let first = good.lines().next().unwrap().to_string();
    let unknown = first.replacen('{', "{\"checkout_id\": 1,", 1);
    let bad_ref = first.replacen('{', "{\"remote_ref\": \"ftp://x\",", 1);
    let text = format!("{first}\n{unknown}\nnot json\n{bad_ref}\n");
    let l = CopyLedger::parse(&text);
    assert_eq!(l.events.len(), 1);
    assert_eq!(
        l.problems.iter().map(|p| p.line).collect::<Vec<_>>(),
        vec![2, 3, 4]
    );
}

#[test]
fn holdings_tsv_old_and_new_layouts() {
    let old = "item_id\ttitle\tmaster_sha256\tlibrary\trole\tprofile\tsha256_of_files_tsv\tstate\tcopied_at\tverified_at\tsource\tmatches_master\tcounts_for_redundancy\titem_redundancy\tnotes\n\
               a1\tBook\tm\tnas-media-books\tmaster\toriginal\ts\tpresent\t2026-12-01T00:00:00Z\t\t\tyes\tyes\t1\t\n";
    let rows = parse_holdings_tsv(old).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].library, "nas-media-books");
    assert_eq!(rows[0].verified_at, None);
    assert_eq!(
        (rows[0].version_id.clone(), rows[0].pod_id.clone()),
        (None, None)
    );

    let new = "library\titem_id\tversion_id\tpod_id\tstate\n\
               cold-vid-01\tf1\tv1\tp1\tpresent\n\
               nas-media-pods\tpod1\t-\tp1\tpresent\n";
    let rows = parse_holdings_tsv(new).unwrap();
    assert_eq!(rows[0].version_id.as_deref(), Some("v1"));
    assert_eq!(rows[0].pod_id.as_deref(), Some("p1"));
    assert_eq!(rows[1].version_id, None);
    assert!(parse_holdings_tsv("title\tx\n").is_err());
}

#[test]
fn library_records() {
    let ia = LibraryRecord::parse(&fx("archive-org.library.yaml")).unwrap();
    assert_eq!(ia.library_role(), LibraryRole::Remote);
    assert!(ia.is_remote());
    assert_eq!(ia.reverify_days(), 90);
    assert_eq!(ia.counts_for_redundancy, Some(true));
    let cold = LibraryRecord::parse(&fx("cold-vid-01.library.yaml")).unwrap();
    assert!(cold.is_cold());
    assert_eq!(cold.reverify_days(), 365);
    assert_eq!(cold.drive_label().as_deref(), Some("COLD-VID-01"));
    assert!(cold.shelf_location().is_some());
    assert_eq!(cold.online, Some(false));
    let pods = LibraryRecord::parse(&fx("nas-media-pods.library.yaml")).unwrap();
    assert_eq!(pods.library_role(), LibraryRole::Master);
    assert_eq!(pods.copy_libraries, vec!["pilab-ssd-pods"]);
    for f in ["cold-vid-02", "nas-media-video", "pilab-ssd-pods"] {
        LibraryRecord::parse(&fx(&format!("{f}.library.yaml"))).unwrap();
    }

    // Cold rule: offline is normal; older than 365 days asks to verify the drive.
    assert_eq!(
        cold_status(Some("2026-12-15T11:30:00-08:00"), "2026-12-18", Some(&cold)),
        ColdStatus::Counts
    );
    assert_eq!(
        cold_status(Some("2025-12-01T00:00:00Z"), "2026-12-18", Some(&cold)),
        ColdStatus::VerifyDue {
            drive: "COLD-VID-01".into()
        }
    );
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
fn scan_finds_pods_and_cold_pods() {
    let base: PathBuf =
        std::env::temp_dir().join(format!("tbase-pods-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("Pods");
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/pods");
    for name in PODS {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::copy(data.join(format!("{name}.pod.yaml")), d.join("pod.yaml")).unwrap();
    }
    // A cold-only pod under _meta/<pod_id>/, plus a duplicate of a present pod.
    let noir = pod("public-domain-noir");
    let cold = root.join("_meta").join(&noir.pod_id);
    std::fs::create_dir_all(&cold).unwrap();
    std::fs::copy(
        data.join("public-domain-noir.pod.yaml"),
        cold.join("pod.yaml"),
    )
    .unwrap();
    let mifune = pod("toshiro-mifune");
    std::fs::remove_dir_all(root.join("toshiro-mifune")).unwrap();
    let cold2 = root.join("_meta").join(&mifune.pod_id);
    std::fs::create_dir_all(&cold2).unwrap();
    std::fs::copy(data.join("toshiro-mifune.pod.yaml"), cold2.join("pod.yaml")).unwrap();
    // A broken pod is reported, not fatal.
    std::fs::create_dir_all(root.join("broken")).unwrap();
    std::fs::write(
        root.join("broken/pod.yaml"),
        "schema: media-archive.pod/v9\n",
    )
    .unwrap();
    let _ = copy_dir as fn(&Path, &Path);

    let s = scan_pods(&root);
    assert!(s.root_present);
    assert_eq!(s.pods.len(), 5);
    assert_eq!(s.pods.iter().filter(|p| p.cold_only).count(), 1);
    assert!(s
        .pods
        .iter()
        .any(|p| p.cold_only && p.pod.id == "toshiro-mifune"));
    assert_eq!(s.problems.len(), 1);

    let missing = scan_pods(&base.join("nope"));
    assert!(!missing.root_present);
    assert!(missing.pods.is_empty());
    let _ = std::fs::remove_dir_all(&base);
}
