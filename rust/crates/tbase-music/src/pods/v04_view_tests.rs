// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Tests of the read-only pods view on the sanitized v0.4 archive fixture
//! (`testdata/pods/v04/Media`): the top-level `Movies` pod, a nested trilogy, a
//! mixed-media pod beside `Movies`, and display images.

use std::path::{Path, PathBuf};

use super::view::{detail, image, list, Roots};

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        let dst = to.join(e.file_name());
        if p.is_dir() {
            copy_tree(&p, &dst);
        } else {
            std::fs::copy(&p, &dst).unwrap();
        }
    }
}

/// A writable copy of the v0.4 fixture archive.
fn build(tag: &str) -> (PathBuf, Roots) {
    let base =
        std::env::temp_dir().join(format!("tbase-pods-v04view-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/pods/v04/Media");
    let media = base.join("Media");
    copy_tree(&src, &media);
    let roots = Roots {
        pods: media.clone(),
        catalog: Some(media.join("_meta/catalog")),
    };
    (base, roots)
}

#[test]
fn v04_list_shows_movies_nested_pods_and_mixed_pods() {
    let (base, roots) = build("list");
    let l = list(&roots, "2026-12-21");
    assert_eq!(l.status, "ok");
    let ids: Vec<&str> = l.pods.iter().map(|p| p.id.as_str()).collect();
    assert!(ids.contains(&"movies"), "{ids:?}");
    assert!(ids.contains(&"harbour-watch-trilogy"), "{ids:?}");
    assert!(ids.contains(&"harbour-stories"), "{ids:?}");
    let movies = l.pods.iter().find(|p| p.id == "movies").unwrap();
    assert_eq!(movies.schema_version, "v0.4");
    assert_eq!(movies.kind, "library");
    assert_eq!(movies.nested_pods, 1);
    assert_eq!(movies.cover.as_deref(), Some("cover.jpg"));
    let tri = l
        .pods
        .iter()
        .find(|p| p.id == "harbour-watch-trilogy")
        .unwrap();
    assert_eq!(tri.parent.as_ref().map(|p| p.id.as_str()), Some("movies"));
    assert_eq!(tri.components, 3);
    assert_eq!(tri.view, "poster-wall");
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn v04_detail_reads_display_fields_and_allows_nfo() {
    let (base, roots) = build("detail");
    let d = detail(&roots, "harbour-watch-trilogy", "2026-12-21").unwrap();
    assert!(d.read_only);
    assert_eq!(d.summary.schema_version, "v0.4");
    let f = d.folder.as_ref().expect("v0.4 folder info");
    assert!(f.cover_present);
    assert!(!f.manifest_present);
    assert_eq!(f.nfo_sidecars.len(), 1, "{:?}", f.nfo_sidecars);
    assert!(f.missing.is_empty(), "{:?}", f.missing);
    let c = d
        .components
        .iter()
        .find(|c| c.key == "harbour-watch-1985")
        .unwrap();
    let disp = c.display.as_ref().expect("v0.4 display");
    assert_eq!(disp.item_type, "film");
    assert_eq!(disp.runtime_min, Some(100));
    assert!(disp.image.as_deref().unwrap_or("").ends_with("thumb.jpg"));
    assert_eq!(disp.video_present, Some(true));
    let two = d
        .components
        .iter()
        .find(|c| c.key.starts_with("harbour-watch-2"))
        .unwrap();
    let disp2 = two.display.as_ref().unwrap();
    assert_eq!(disp2.extras.len(), 1);
    assert_eq!(two.record_status.as_deref(), Some("review"));

    let m = detail(&roots, "movies", "2026-12-21").unwrap();
    let nested = m
        .components
        .iter()
        .find(|c| c.key == "harbour-watch-trilogy")
        .unwrap();
    let nd = nested.display.as_ref().unwrap();
    assert_eq!(nd.item_type, "pod");
    assert_eq!(nd.nested_pod_id.as_deref(), Some("harbour-watch-trilogy"));
    assert_eq!(nd.image.as_deref(), Some("Harbour Watch trilogy/cover.jpg"));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn v04_images_are_served_only_when_the_pod_names_them() {
    let (base, roots) = build("image");
    let img = image(&roots, "harbour-watch-trilogy", "cover.jpg").unwrap();
    assert_eq!(img.mime, "image/jpeg");
    let thumb = "Harbour Watch (1985) [imdbid-tt0000001]/thumb.jpg";
    assert!(image(&roots, "harbour-watch-trilogy", thumb).is_some());
    assert!(image(&roots, "movies", "Harbour Watch trilogy/cover.jpg").is_some());
    // Not named by the pod, traversal, wrong extension, missing file.
    assert!(image(
        &roots,
        "harbour-watch-trilogy",
        "Harbour Watch (1985) [imdbid-tt0000001]/item.yaml"
    )
    .is_none());
    assert!(image(&roots, "harbour-watch-trilogy", "../Movies/cover.jpg").is_none());
    assert!(image(&roots, "harbour-watch-trilogy", "/etc/passwd").is_none());
    assert!(image(&roots, "harbour-watch-trilogy", "pod.yaml").is_none());
    assert!(image(&roots, "no-such-pod", "cover.jpg").is_none());
    let _ = std::fs::remove_dir_all(base);
}

#[cfg(unix)]
#[test]
fn v04_image_symlink_out_of_the_pod_is_refused() {
    let (base, roots) = build("symlink");
    let pod = roots.pods.join("Movies/Harbour Watch trilogy");
    let outside = base.join("outside.jpg");
    std::fs::write(&outside, b"x").unwrap();
    std::fs::remove_file(pod.join("cover.jpg")).unwrap();
    std::os::unix::fs::symlink(&outside, pod.join("cover.jpg")).unwrap();
    assert!(image(&roots, "harbour-watch-trilogy", "cover.jpg").is_none());
    let _ = std::fs::remove_dir_all(base);
}
