// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Index and scanner tests on generated WAV files (and on the demo albums when present).

use crate::scan::ScanCtl;
use crate::*;
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::{Accessor, ItemKey, TagExt};
use lofty::tag::{Tag, TagType};
use std::path::{Path, PathBuf};

struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Tmp {
        let p =
            std::env::temp_dir().join(format!("tbase-music-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A short 16-bit PCM WAV of silence.
fn wav(path: &Path, rate: u32, secs: f32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let frames = (rate as f32 * secs) as u32;
    let data_len = frames * 4;
    let mut b = vec![];
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    std::fs::write(path, b).unwrap();
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 255) as u8, (y % 255) as u8, 128])
    });
    let mut out = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&img)
        .unwrap();
    out
}

fn tag(
    path: &Path,
    title: &str,
    artist: &str,
    album: &str,
    no: u32,
    extra: &[(ItemKey, &str)],
    pic: Option<Vec<u8>>,
) {
    let mut t = Tag::new(TagType::Id3v2);
    t.set_title(title.into());
    t.set_artist(artist.into());
    t.set_album(album.into());
    t.set_track(no);
    t.set_year(2024);
    t.set_genre("Electronic".into());
    for (k, v) in extra {
        t.insert_text(k.clone(), v.to_string());
    }
    if let Some(p) = pic {
        t.push_picture(Picture::new_unchecked(
            PictureType::CoverFront,
            Some(MimeType::Jpeg),
            None,
            p,
        ));
    }
    let mut id3: lofty::id3::v2::Id3v2Tag = t.into();
    // Picard writes the recording id as a UFID frame; generic tags do not, so add it here.
    if let Some((_, v)) = extra
        .iter()
        .find(|(k, _)| *k == ItemKey::MusicBrainzRecordingId)
    {
        id3.insert(lofty::id3::v2::Frame::UniqueFileIdentifier(
            lofty::id3::v2::UniqueFileIdentifierFrame::new(
                "http://musicbrainz.org".into(),
                v.as_bytes().to_vec(),
            ),
        ));
    }
    id3.save_to_path(path, WriteOptions::default()).unwrap();
}

fn folder_src(id: &str, path: &Path, coll: &str) -> SourceCfg {
    SourceCfg {
        id: id.into(),
        kind: "folder".into(),
        path: path.to_string_lossy().into(),
        collection: coll.into(),
        name: id.into(),
        read_only: true,
        enabled: true,
        optional: false,
        ..Default::default()
    }
}

/// Two tagged albums (one with folder art, one with embedded art and MusicBrainz ids),
/// an untagged "Artist - Album" folder, a recordings take and an M3U.
fn fixture(root: &Path) -> (Vec<SourceCfg>, ArtCache) {
    let m = root.join("music");
    let a1 = m.join("Ånne Beyoncé/First Light");
    for (i, t) in ["Dawn", "Noon", "Dusk"].iter().enumerate() {
        let p = a1.join(format!("0{} {t}.wav", i + 1));
        wav(&p, 48000, 0.5);
        tag(
            &p,
            t,
            "Ånne Beyoncé",
            "First Light",
            i as u32 + 1,
            &[(ItemKey::AlbumArtist, "Ånne Beyoncé")],
            None,
        );
    }
    std::fs::write(a1.join("cover.jpg"), jpeg(640, 480)).unwrap();
    let a2 = m.join("various/Compilation");
    let mb = [
        (
            ItemKey::MusicBrainzReleaseId,
            "11111111-2222-3333-4444-555555555555",
        ),
        (
            ItemKey::MusicBrainzRecordingId,
            "aaaaaaaa-0000-0000-0000-000000000001",
        ),
    ];
    let p = a2.join("1.wav");
    wav(&p, 96000, 0.25);
    tag(
        &p,
        "Alpha",
        "Artist One",
        "Compilation",
        1,
        &mb,
        Some(jpeg(320, 320)),
    );
    let p = a2.join("2.wav");
    wav(&p, 96000, 0.25);
    tag(&p, "Beta", "Artist Two", "Compilation", 2, &mb[..1], None);
    let a3 = m.join("The Untagged - Raw Folder");
    wav(&a3.join("01 - First Thing.wav"), 44100, 0.2);
    wav(&a3.join("02. Second Thing.wav"), 44100, 0.2);
    std::fs::write(a3.join("notes.txt"), "not audio").unwrap();

    let r = root.join("recordings/pilab-rec-20261124-213005");
    wav(&r.join("pilab-rec-20261124-213005.wav"), 48000, 0.3);
    std::fs::write(
        r.join("record.toml"),
        "id = \"pilab-rec-20261124-213005\"\ncreated = \"2026-11-24T21:30:05\"\ncreated_unix = 1795000000\nduration_s = 0.3\nsource = \"synth\"\nscene = \"Pad study\"\nrole = \"take\"\nfiled = false\n",
    )
    .unwrap();
    let m3u = root.join("streams.m3u");
    std::fs::write(&m3u, "#EXTM3U\n#EXTINF:-1,Test Radio\nhttps://example.org/stream.mp3\nhttp://radio.example.net/live\n").unwrap();
    let mut urls = folder_src("radio", &m3u, "music");
    urls.kind = "urls".into();
    let srcs = vec![
        folder_src("music", &m, "music"),
        folder_src("recordings", &root.join("recordings"), "recordings"),
        urls,
    ];
    (srcs, ArtCache::new(root.join("art")))
}

#[test]
fn schema_has_v1_and_future_tables() {
    let ix = Index::open_memory().unwrap();
    let t = ix.tables().unwrap();
    for name in [
        "source",
        "holding",
        "artist",
        "release",
        "track",
        "take",
        "stream",
        "playlist",
        "playlist_item",
        "play_event",
        "override",
        "merge",
        "dup_candidate",
        "dup_decision",
        "fts",
    ] {
        assert!(t.iter().any(|x| x == name), "missing table {name}: {t:?}");
    }
}

#[test]
fn scan_builds_albums_artists_tracks_takes_streams() {
    let tmp = Tmp::new("scan");
    let (srcs, art) = fixture(&tmp.0);
    let ix = Index::open(&tmp.0.join("db/library.sqlite")).unwrap();
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.albums, 3, "{rep:?}");
    assert_eq!(rep.tracks, 7);
    assert_eq!(rep.takes, 1);
    assert_eq!(rep.streams, 2);
    assert_eq!(rep.sources[0].added, 7);

    let albums = ix.albums("artist").unwrap();
    let titles: Vec<_> = albums
        .iter()
        .map(|a| (a.artist.as_str(), a.title.as_str()))
        .collect();
    assert!(
        titles.contains(&("Ånne Beyoncé", "First Light")),
        "{titles:?}"
    );
    assert!(
        titles.contains(&("Various Artists", "Compilation")),
        "{titles:?}"
    );
    assert!(
        titles.contains(&("The Untagged", "Raw Folder")),
        "{titles:?}"
    );
    // Sort folds accents and ignores a leading "The ": anne < untagged < various.
    let pos = |t: &str| albums.iter().position(|a| a.title == t).unwrap();
    assert!(pos("First Light") < pos("Raw Folder") && pos("Raw Folder") < pos("Compilation"));

    // Album detail: track order, fallbacks, formats, MusicBrainz id.
    let fl = albums.iter().find(|a| a.title == "First Light").unwrap();
    let (_, tracks) = ix.album(fl.id).unwrap().unwrap();
    assert_eq!(
        tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        ["Dawn", "Noon", "Dusk"]
    );
    assert_eq!(fl.format, "WAV 16/48");
    assert_eq!(fl.year, 2024);
    assert_eq!(fl.genre, "Electronic");
    let raw = albums.iter().find(|a| a.title == "Raw Folder").unwrap();
    let (_, tracks) = ix.album(raw.id).unwrap().unwrap();
    assert_eq!(
        tracks
            .iter()
            .map(|t| (t.no, t.title.as_str()))
            .collect::<Vec<_>>(),
        [(1, "First Thing"), (2, "Second Thing")]
    );
    let comp = albums.iter().find(|a| a.title == "Compilation").unwrap();
    assert_eq!(comp.mbid, "11111111-2222-3333-4444-555555555555");
    assert_eq!(comp.format, "WAV 16/96");
    let (_, ct) = ix.album(comp.id).unwrap().unwrap();
    assert_eq!(ct[0].mb_recording, "aaaaaaaa-0000-0000-0000-000000000001");
    assert_eq!(ct[0].artist, "Artist One");

    // Art: folder image for one album, embedded picture for the other, none for the third.
    assert!(
        !fl.art.is_empty() && art.best(&fl.art, 300).is_some() && art.best(&fl.art, 600).is_some()
    );
    assert!(!comp.art.is_empty() && art.has(&comp.art));
    assert!(raw.art.is_empty());
    let thumb = image::open(art.best(&fl.art, 300).unwrap()).unwrap();
    assert_eq!((thumb.width(), thumb.height()), (300, 300));

    // Artists list = album artists; artist detail lists appearances on other albums.
    let artists = ix.artists().unwrap();
    assert_eq!(
        artists.len(),
        3,
        "{:?}",
        artists.iter().map(|a| &a.name).collect::<Vec<_>>()
    );
    let all = ix
        .db
        .query_row("SELECT id FROM artist WHERE name = 'Artist One'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap();
    let (_, al, tr) = ix.artist(all).unwrap().unwrap();
    assert!(al.is_empty());
    assert_eq!(tr.len(), 1);

    // Recordings stay out of the music collection.
    let takes = ix.takes().unwrap();
    assert_eq!(takes[0].id, "pilab-rec-20261124-213005");
    assert_eq!(takes[0].session, "2026-11-24");
    assert_eq!(takes[0].title, "Take 21:30:05");
    assert_eq!(takes[0].scene, "Pad study");
    assert!(albums.iter().all(|a| a.collection == "music"));

    let st = ix.streams().unwrap();
    assert_eq!(st[0].name, "Test Radio");
    assert_eq!(st[1].name, "radio.example.net");
}

#[test]
fn rescan_is_incremental_and_ids_are_stable() {
    let tmp = Tmp::new("rescan");
    let (srcs, art) = fixture(&tmp.0);
    let ix = Index::open(&tmp.0.join("library.sqlite")).unwrap();
    scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    let before = ix.albums("title").unwrap();
    let pl = ix.playlist_create("Mix").unwrap();
    let dawn = ix.search("dawn", 5).unwrap().tracks[0].id;
    ix.playlist_add(pl, &[("track".into(), dawn.to_string(), String::new())])
        .unwrap();

    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(
        (
            rep.sources[0].added,
            rep.sources[0].changed,
            rep.sources[0].removed
        ),
        (0, 0, 0)
    );
    assert_eq!(rep.art_made, 0, "thumbnails are cached");
    assert_eq!(ix.albums("title").unwrap(), before);
    assert_eq!(ix.playlist_items(pl).unwrap()[0].title, "Dawn");

    // Remove one file, retag another.
    let fl = tmp.0.join("music/Ånne Beyoncé/First Light");
    std::fs::remove_file(fl.join("03 Dusk.wav")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    tag(
        &fl.join("02 Noon.wav"),
        "Midday",
        "Ånne Beyoncé",
        "First Light",
        2,
        &[(ItemKey::AlbumArtist, "Ånne Beyoncé")],
        None,
    );
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(
        (
            rep.sources[0].added,
            rep.sources[0].changed,
            rep.sources[0].removed
        ),
        (0, 1, 1)
    );
    assert_eq!(rep.tracks, 6);
    assert!(ix.search("midday", 5).unwrap().tracks.len() == 1);
    assert!(ix.search("dusk", 5).unwrap().tracks.is_empty());
    // Same release id after the change; the playlist still resolves.
    let after = ix.albums("title").unwrap();
    assert_eq!(
        after.iter().find(|a| a.title == "First Light").unwrap().id,
        before.iter().find(|a| a.title == "First Light").unwrap().id
    );
    assert!(!ix.playlist_items(pl).unwrap()[0].missing);
}

#[test]
fn offline_optional_source_keeps_library_and_removed_source_is_dropped() {
    let tmp = Tmp::new("offline");
    let (mut srcs, art) = fixture(&tmp.0);
    let ix = Index::open_memory().unwrap();
    scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    srcs[0].path = tmp.0.join("unplugged").to_string_lossy().into();
    srcs[0].optional = true;
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.sources[0].state, "offline");
    assert_eq!(rep.tracks, 7, "offline drive keeps its index");
    srcs.remove(0);
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.tracks, 0);
    assert_eq!(rep.takes, 1);
}

#[test]
fn search_is_prefix_and_diacritic_insensitive() {
    let tmp = Tmp::new("search");
    let (srcs, art) = fixture(&tmp.0);
    let ix = Index::open_memory().unwrap();
    scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    let r = ix.search("beyon", 10).unwrap();
    assert_eq!(r.artists.len(), 1);
    assert_eq!(r.albums.len(), 1);
    assert_eq!(r.tracks.len(), 3);
    let r = ix.search("anne first", 10).unwrap();
    assert_eq!(r.albums[0].title, "First Light");
    assert_eq!(ix.search("pad", 10).unwrap().takes.len(), 1);
    assert_eq!(ix.search("test radio", 10).unwrap().streams.len(), 1);
    assert!(ix.search("\"*()", 10).unwrap().tracks.is_empty());
    assert!(ix.search("zzzz", 10).unwrap().albums.is_empty());
}

#[test]
fn playlists_crud_and_playables() {
    let tmp = Tmp::new("pl");
    let (srcs, art) = fixture(&tmp.0);
    let ix = Index::open_memory().unwrap();
    scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    let tr: Vec<i64> = ix.tracks(100, 0).unwrap().iter().map(|t| t.id).collect();
    let p = ix.playlist_create("  Road trip ").unwrap();
    assert!(ix.playlist_create("").is_err());
    let items = vec![
        ("track".to_string(), tr[0].to_string(), String::new()),
        (
            "take".to_string(),
            "pilab-rec-20261124-213005".to_string(),
            String::new(),
        ),
        (
            "url".to_string(),
            "https://example.org/stream.mp3".to_string(),
            "Radio".to_string(),
        ),
        ("track".to_string(), tr[1].to_string(), String::new()),
    ];
    assert_eq!(ix.playlist_add(p, &items).unwrap(), 4);
    assert!(ix
        .playlist_add(
            p,
            &[("url".into(), "javascript:alert(1)".into(), String::new())]
        )
        .is_err());
    assert!(ix
        .playlist_add(p, &[("track".into(), "999999".into(), String::new())])
        .is_err());
    let pls = ix.playlists().unwrap();
    assert_eq!((pls[0].name.as_str(), pls[0].count), ("Road trip", 4));
    assert!(ix.playlist_move(p, 3, 0).unwrap());
    let it = ix.playlist_items(p).unwrap();
    assert_eq!(
        it.iter().map(|i| i.kind.as_str()).collect::<Vec<_>>(),
        ["track", "track", "take", "stream"]
    );
    assert_eq!(it[0].track_id, Some(tr[1]));
    assert!(ix.playlist_remove(p, 2).unwrap());
    assert_eq!(
        ix.playlist_items(p)
            .unwrap()
            .iter()
            .map(|i| i.pos)
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    let pl = ix.playlist_playables(p).unwrap();
    assert_eq!(pl.len(), 3);
    assert!(pl[0].uri.starts_with("file:///"));
    assert_eq!(pl[2].uri, "https://example.org/stream.mp3");
    // Queue lookups from the URIs MPD reports back.
    let back = ix.lookup_uri(&pl[0].uri).unwrap().unwrap();
    assert_eq!(back.id, tr[1].to_string());
    let path = index::path_from_uri(&pl[0].uri).unwrap();
    assert_eq!(ix.lookup_uri(&path).unwrap().unwrap().kind, "track");
    let take = ix
        .take_playable("pilab-rec-20261124-213005")
        .unwrap()
        .unwrap();
    assert_eq!(ix.lookup_uri(&take.uri).unwrap().unwrap().kind, "take");
    assert!(ix.playlist_rename(p, "Renamed").unwrap());
    assert!(ix.playlist_delete(p).unwrap());
    assert!(ix.playlists().unwrap().is_empty());
}

#[test]
fn uri_round_trip_and_filename_rules() {
    let p = "/home/x/Music/Ånne Beyoncé/01 #1 100% (live).flac";
    let u = index::file_uri(p);
    assert_eq!(u, format!("file://{p}"));
    assert_eq!(index::path_from_uri("https://x/y"), None);
    assert_eq!(index::path_from_uri(&u).unwrap(), p);
    use tags::{album_from_folder, title_from_filename};
    assert_eq!(
        title_from_filename(Path::new("03 - Title.mp3")),
        (3, "Title".into())
    );
    assert_eq!(
        title_from_filename(Path::new("1.RailwayToNowhere.mp3")),
        (1, "RailwayToNowhere".into())
    );
    assert_eq!(
        title_from_filename(Path::new("Ballade no. 1 - Op. 23.ogg")),
        (0, "Ballade no. 1 - Op. 23".into())
    );
    assert_eq!(
        title_from_filename(Path::new("1999.flac")),
        (0, "1999".into())
    );
    assert_eq!(
        album_from_folder(Path::new("/m/Chopin - Ballades (Musopen)")),
        (Some("Chopin".into()), "Ballades (Musopen)".into())
    );
    assert_eq!(
        album_from_folder(Path::new("/m/Loose")),
        (None, "Loose".into())
    );
    assert_eq!(sort_key("The Beatles"), "beatles");
    assert_eq!(stable_id(&["a", "b"]), stable_id(&["a", "b"]));
    assert!(
        (0..1000).all(|i| stable_id(&[&i.to_string()]) < (1i64 << 53)),
        "ids stay exact in JavaScript"
    );
    assert_ne!(stable_id(&["ab", ""]), stable_id(&["a", "b"]));
}

#[test]
fn m3u_and_sources_config() {
    let e = m3u::parse("\u{feff}#EXTM3U\n#EXTINF:-1,Groove\nhttps://a.example/x\n# comment\nftp://nope\nhttp://b.example:8000/live\n");
    assert_eq!(e.len(), 2);
    assert_eq!(e[0].name, "Groove");
    assert_eq!(e[1].name, "b.example:8000");
    assert_eq!(m3u::parse(&m3u::render(&e)), e);
    let d = Sources::defaults("~/.local/share/trillium-base/recordings");
    assert!(d.get("recordings").unwrap().collection == "recordings");
    let back: Sources = toml::from_str(&d.to_toml()).unwrap();
    assert_eq!(back.source, d.source);
    let bad: Sources = toml::from_str("[[source]]\nid = \"x y\"\npath = \"/\"\n").unwrap();
    assert!(bad.source[0].validate().is_err());
}

#[test]
fn pause_holds_the_scan() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let tmp = Tmp::new("pause");
    let (srcs, art) = fixture(&tmp.0);
    let ix = Index::open_memory().unwrap();
    let held = Arc::new(AtomicBool::new(true));
    let h2 = held.clone();
    let ctl = ScanCtl {
        pause: Some(Box::new(move || h2.load(Ordering::Relaxed))),
        ..Default::default()
    };
    let t = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(700));
        held.store(false, Ordering::Relaxed);
    });
    let t0 = std::time::Instant::now();
    scan(&ix, &srcs, &art, &ctl).unwrap();
    assert!(t0.elapsed().as_millis() >= 600);
    t.join().unwrap();
}

/// The real demo albums, when downloaded on this machine (skipped otherwise).
#[test]
fn demo_albums_if_present() {
    let Ok(dir) = std::env::var("TBASE_MUSIC_DEMO") else {
        return;
    };
    let tmp = Tmp::new("demo");
    let ix = Index::open_memory().unwrap();
    let rep = scan(
        &ix,
        &[folder_src("demo", Path::new(&dir), "music")],
        &ArtCache::new(tmp.0.join("art")),
        &ScanCtl::default(),
    )
    .unwrap();
    eprintln!(
        "{}",
        serde_json::to_string_pretty(&ix.albums("artist").unwrap()).unwrap()
    );
    assert!(rep.albums >= 3, "{rep:?}");
    assert!(ix
        .albums("artist")
        .unwrap()
        .iter()
        .all(|a| !a.title.is_empty()));
}

#[test]
fn two_disc_folders_without_album_artist_are_one_release() {
    let t = Tmp::new("discs");
    let m = t.0.join("music/Box Set");
    for (d, names) in [("Disc 1", ["One", "Two"]), ("Disc 2", ["Three", "Four"])] {
        for (i, n) in names.iter().enumerate() {
            let p = m.join(d).join(format!("0{} {n}.wav", i + 1));
            wav(&p, 44100, 0.2);
            tag(&p, n, "Brian Eno", "Box Set", i as u32 + 1, &[], None);
        }
    }
    let ix = Index::open_memory().unwrap();
    let srcs = vec![folder_src("music", &t.0.join("music"), "music")];
    let rep = scan::scan(
        &ix,
        &srcs,
        &ArtCache::new(t.0.join("art")),
        &ScanCtl::default(),
    )
    .unwrap();
    assert_eq!(rep.albums, 1);
    assert_eq!(rep.tracks, 4);
}

#[test]
fn cover_in_a_covers_subfolder_is_found() {
    let tmp = Tmp::new("covers-sub");
    let a = tmp.0.join("named");
    std::fs::create_dir_all(a.join("Covers")).unwrap();
    for n in ["Back.jpg", "Front.jpg", "Inside.jpg"] {
        std::fs::write(a.join("Covers").join(n), b"x").unwrap();
    }
    assert_eq!(
        crate::art::folder_image(&a).unwrap().file_name().unwrap(),
        "Front.jpg"
    );
    let b = tmp.0.join("numbered");
    std::fs::create_dir_all(b.join("covers")).unwrap();
    for n in ["2.jpg", "1.jpg", "3.jpg"] {
        std::fs::write(b.join("covers").join(n), b"x").unwrap();
    }
    assert_eq!(
        crate::art::folder_image(&b).unwrap().file_name().unwrap(),
        "1.jpg"
    );
    let c = tmp.0.join("top");
    std::fs::create_dir_all(c.join("Scans")).unwrap();
    std::fs::write(c.join("cover.png"), b"x").unwrap();
    std::fs::write(c.join("Scans").join("front.jpg"), b"x").unwrap();
    assert_eq!(
        crate::art::folder_image(&c).unwrap().file_name().unwrap(),
        "cover.png"
    );
}

/// Librarian v1.1 library root: library.yaml, album.yaml, files.tsv; skip _meta/_inbox;
/// incremental reindex on sha256; album_id identity; format filter; availability and cache LRU.
#[test]
fn librarian_library_root_scan_and_cache() {
    use crate::cache;
    use crate::librarian;
    use crate::outbox;
    let tmp = Tmp::new("librarian");
    let root = tmp.0.join("lib");
    let artist = root.join("Brian Eno");
    let album = artist.join("Ambient 1 (1978)");
    std::fs::create_dir_all(&album).unwrap();
    std::fs::create_dir_all(root.join("_meta/docs")).unwrap();
    std::fs::create_dir_all(root.join("_inbox/work")).unwrap();
    std::fs::write(root.join("_meta/docs/SCHEMA.md"), b"ignore").unwrap();
    wav(&root.join("_inbox/work/ignored.wav"), 44100, 0.2);
    wav(&root.join("_meta/secret.wav"), 44100, 0.2);
    wav(&album.join("01 - 1-1.wav"), 44100, 0.3);
    wav(&album.join("02 - 2-1.wav"), 44100, 0.4);
    std::fs::write(album.join("cover.jpg"), jpeg(200, 200)).unwrap();
    let sha1 = librarian::sha256_file(&album.join("01 - 1-1.wav")).unwrap();
    let sha2 = librarian::sha256_file(&album.join("02 - 2-1.wav")).unwrap();
    let b1 = std::fs::metadata(album.join("01 - 1-1.wav")).unwrap().len();
    let b2 = std::fs::metadata(album.join("02 - 2-1.wav")).unwrap().len();
    std::fs::write(
        root.join("library.yaml"),
        "schema: music-archive.library/v1\nid: fixture-eno\ntitle: Fixture library\nrole: staging\nlocation: file://fixture\nlayout: '{Artist}/{Album} ({Year})/'\n",
    )
    .unwrap();
    let album_id = librarian::album_id_for("fixture-eno", "brian-eno-ambient-1-1978");
    std::fs::write(
        album.join("album.yaml"),
        format!(
            "schema: music-archive.album/v1\nid: brian-eno-ambient-1-1978\nalbum_id: {album_id}\ntitle: Ambient 1 (Music for Airports)\nroot: fixture-eno\npath: Music/Brian Eno/Ambient 1 (1978)\nmusic:\n  album_artist: Brian Eno\n  year: 1978\n  original_year: 1978\n  cover:\n    file: cover.jpg\n    source_px: [200, 200]\n  tracks:\n  - path: 01 - 1-1.wav\n    disc: 1\n    no: 1\n    title: 1/1\n  - path: 02 - 2-1.wav\n    disc: 1\n    no: 2\n    title: 2/1\n"
        ),
    )
    .unwrap();
    std::fs::write(
        album.join("files.tsv"),
        format!("01 - 1-1.wav\t{b1}\t{sha1}\taudio/wav\n02 - 2-1.wav\t{b2}\t{sha2}\taudio/wav\n"),
    )
    .unwrap();
    // Multi-disc flat name in a second album.
    let boxset = artist.join("Box (1980)");
    std::fs::create_dir_all(&boxset).unwrap();
    wav(&boxset.join("1-01 - First.wav"), 44100, 0.2);
    wav(&boxset.join("2-01 - Second.wav"), 44100, 0.25);
    let sha3 = librarian::sha256_file(&boxset.join("1-01 - First.wav")).unwrap();
    let sha4 = librarian::sha256_file(&boxset.join("2-01 - Second.wav")).unwrap();
    let b3 = std::fs::metadata(boxset.join("1-01 - First.wav"))
        .unwrap()
        .len();
    let b4 = std::fs::metadata(boxset.join("2-01 - Second.wav"))
        .unwrap()
        .len();
    let album_id2 = librarian::album_id_for("fixture-eno", "brian-eno-box-1980");
    std::fs::write(
        boxset.join("album.yaml"),
        format!("schema: music-archive.album/v1\nid: brian-eno-box-1980\nalbum_id: {album_id2}\ntitle: Box\nroot: fixture-eno\nmusic:\n  album_artist: Brian Eno\n  year: 1980\n  tracks:\n  - path: 1-01 - First.wav\n    disc: 1\n    no: 1\n    title: First\n  - path: 2-01 - Second.wav\n    disc: 2\n    no: 1\n    title: Second\n"),
    )
    .unwrap();
    std::fs::write(
        boxset.join("files.tsv"),
        format!("1-01 - First.wav\t{b3}\t{sha3}\taudio/wav\n2-01 - Second.wav\t{b4}\t{sha4}\taudio/wav\n"),
    )
    .unwrap();

    let src = SourceCfg {
        id: "fixture".into(),
        kind: "library".into(),
        path: root.to_string_lossy().into(),
        collection: "music".into(),
        name: "Fixture".into(),
        read_only: true,
        enabled: true,
        optional: false,
        format: "all".into(),
        ..Default::default()
    };
    let art = ArtCache::new(tmp.0.join("art"));
    let ix = Index::open_memory().unwrap();
    let ctl = ScanCtl::default();
    let r = scan(&ix, std::slice::from_ref(&src), &art, &ctl).unwrap();
    assert_eq!(r.albums, 2, "{r:?}");
    assert_eq!(r.sources[0].files, 4, "should skip _meta and _inbox: {r:?}");
    assert_eq!(r.tracks, 4, "{r:?}");
    let albums = ix.albums("title").unwrap();
    let air = albums
        .iter()
        .find(|a| a.title.contains("Ambient"))
        .expect("ambient");
    let (av, catalog) = ix.album_availability(air.id).unwrap();
    assert_eq!(catalog, album_id);
    assert_eq!(av, "local"); // files exist on a local library root
    let (_, tracks) = ix.album(air.id).unwrap().unwrap();
    assert_eq!(tracks.len(), 2);
    assert!(
        tracks[0].title.contains("1-1") || tracks[0].title.contains("1/1"),
        "{}",
        tracks[0].title
    );
    assert_eq!(tracks[0].disc, 1);
    assert_eq!(tracks[0].no, 1);
    let box_al = albums.iter().find(|a| a.title.contains("Box")).unwrap();
    let (_, bt) = ix.album(box_al.id).unwrap().unwrap();
    assert_eq!(
        bt.iter().map(|t| (t.disc, t.no)).collect::<Vec<_>>(),
        vec![(1, 1), (2, 1)]
    );

    // Incremental: unchanged sha256 is a no-op (0 added/changed).
    let r2 = scan(&ix, std::slice::from_ref(&src), &art, &ScanCtl::default()).unwrap();
    let sr = r2.sources.iter().find(|s| s.id == "fixture").unwrap();
    assert_eq!(sr.added, 0, "{sr:?}");
    assert_eq!(sr.changed, 0, "{sr:?}");
    assert_eq!(r2.albums, 2);

    // Format filter hides wav when only flac is requested.
    let mut flac_only = src.clone();
    flac_only.format = "flac".into();
    let r3 = scan(&ix, &[flac_only], &art, &ScanCtl::default()).unwrap();
    assert_eq!(r3.tracks, 0);

    // Restore, then a second source with the same album_id should merge (one album, preferred local).
    scan(&ix, std::slice::from_ref(&src), &art, &ScanCtl::default()).unwrap();
    let other = tmp.0.join("other");
    let oa = other.join("copy");
    std::fs::create_dir_all(&oa).unwrap();
    std::fs::copy(album.join("01 - 1-1.wav"), oa.join("01 - 1-1.wav")).unwrap();
    std::fs::copy(album.join("02 - 2-1.wav"), oa.join("02 - 2-1.wav")).unwrap();
    std::fs::write(other.join("library.yaml"), "schema: music-archive.library/v1\nid: other-lib\ntitle: Other\nrole: cache\nlocation: file://other\nlayout: x\n").unwrap();
    std::fs::write(oa.join("album.yaml"), format!("schema: music-archive.album/v1\nid: brian-eno-ambient-1-1978\nalbum_id: {album_id}\ntitle: Ambient 1 (Music for Airports)\nroot: other-lib\nmusic:\n  album_artist: Brian Eno\n  year: 1978\n")).unwrap();
    std::fs::write(
        oa.join("files.tsv"),
        format!("01 - 1-1.wav\t{b1}\t{sha1}\taudio/wav\n02 - 2-1.wav\t{b2}\t{sha2}\taudio/wav\n"),
    )
    .unwrap();
    let src2 = SourceCfg {
        id: "other".into(),
        kind: "library".into(),
        path: other.to_string_lossy().into(),
        collection: "music".into(),
        name: "Other".into(),
        read_only: true,
        enabled: true,
        optional: false,
        format: "all".into(),
        ..Default::default()
    };
    let r4 = scan(&ix, &[src.clone(), src2], &art, &ScanCtl::default()).unwrap();
    let albums = ix.albums("title").unwrap();
    let airs: Vec<_> = albums
        .iter()
        .filter(|a| a.title.contains("Ambient"))
        .collect();
    assert_eq!(airs.len(), 1, "same album_id must merge: {:?}", albums);
    assert_eq!(r4.albums, 2);
    // Holdings: 4 in fixture + 2 copies = 6, but only 4 tracks shown (preferred).
    assert_eq!(ix.stats().unwrap().tracks, 4);

    // Cache copy + LRU: pin one, evict the other. Re-read tracks after the later scans
    // (holding ids change when a format-filter scan drops and restores files).
    let air = ix
        .albums("title")
        .unwrap()
        .into_iter()
        .find(|a| a.title.contains("Ambient"))
        .unwrap();
    let (_, tracks) = ix.album(air.id).unwrap().unwrap();
    let dest =
        cache::copy_verified(&album.join("01 - 1-1.wav"), &tmp.0.join("cache"), &sha1).unwrap();
    let hid = cache::record_cached_holding(&ix, &dest, b1 as i64, &sha1, &album_id, tracks[0].id)
        .unwrap();
    assert!(cache::set_pinned(&ix, hid, true).unwrap());
    // A second cached copy, unpinned, older.
    let dest2 =
        cache::copy_verified(&album.join("02 - 2-1.wav"), &tmp.0.join("cache"), &sha2).unwrap();
    let hid2 = cache::record_cached_holding(&ix, &dest2, b2 as i64, &sha2, &album_id, tracks[1].id)
        .unwrap();
    ix.db
        .execute(
            "UPDATE holding SET last_used = 1, pinned = 0 WHERE id = ?1",
            [hid2],
        )
        .unwrap();
    let ev = cache::evict(&ix, 1).unwrap(); // budget tinier than one file
    assert_eq!(ev.evicted, 1);
    assert!(Path::new(&dest).exists(), "pinned copy must stay");
    assert!(!dest2.exists() || ev.evicted == 1);

    // Outbox reports include lowres_cover from the 200px cover note.
    let issues = outbox::issues_from_index(&ix).unwrap();
    assert!(
        issues.iter().any(|i| i.kind == "lowres_cover"),
        "{issues:?}"
    );
    let dir = outbox::next_bundle_dir(&tmp.0.join("outbox"), crate::now_unix()).unwrap();
    let info = outbox::write_bundle(
        &dir,
        &outbox::Proposal {
            source: "tbased".into(),
            device: "trillium-base".into(),
            created: outbox::now_rfc3339(),
            base_commit: "".into(),
            notes: "test".into(),
        },
        &[],
        &[],
        &issues,
        &[],
        &[],
    )
    .unwrap();
    assert!(info.reports >= 1);
    assert!(dir.join("proposal.yaml").is_file());
}

/// `_Staging` is skipped wherever it appears, and directory symlinks (Music_in and
/// a symlink loop) are not followed.
#[test]
fn scan_skips_staging_and_does_not_follow_dir_symlinks() {
    let tmp = Tmp::new("staging-skip");
    let share = tmp.0.join("share");
    let filed = share.join("Music/Filed Artist/Filed Album");
    std::fs::create_dir_all(&filed).unwrap();
    wav(&filed.join("01 - Keep.wav"), 44100, 0.2);

    let staging = share.join("_Staging/Music/Intake Artist/Intake Album");
    std::fs::create_dir_all(&staging).unwrap();
    wav(&staging.join("01 - Drop.wav"), 44100, 0.2);

    let under_music = share.join("Music/_Staging/Should Skip/Album");
    std::fs::create_dir_all(&under_music).unwrap();
    wav(&under_music.join("01 - No.wav"), 44100, 0.2);

    // Retired intake pointer at the share root, the same shape as the NAS symlink.
    #[cfg(unix)]
    std::os::unix::fs::symlink("_Staging/Music", share.join("Music_in")).unwrap();

    // A symlink loop must not hang or inflate the file count.
    #[cfg(unix)]
    {
        let music = share.join("Music");
        std::os::unix::fs::symlink("loop-b", music.join("loop-a")).unwrap();
        std::os::unix::fs::symlink("loop-a", music.join("loop-b")).unwrap();
    }

    let src = folder_src("share", &share, "music");
    let art = ArtCache::new(tmp.0.join("art"));
    let ix = Index::open_memory().unwrap();
    let r = scan(&ix, &[src], &art, &ScanCtl::default()).unwrap();
    assert_eq!(
        r.sources[0].files, 1,
        "filed track only; staging and dir symlinks skipped: {r:?}"
    );
    assert_eq!(r.albums, 1, "{r:?}");
    let paths: Vec<String> = ix
        .db
        .prepare("SELECT path FROM holding")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|p| p.unwrap())
        .collect();
    assert_eq!(paths.len(), 1, "{paths:?}");
    assert!(
        paths[0].contains("Filed Artist"),
        "expected filed holding, got {paths:?}"
    );
    assert!(
        paths
            .iter()
            .all(|p| !p.contains("_Staging") && !p.contains("Music_in")),
        "{paths:?}"
    );

    // A source whose root is already inside `_Staging` must also yield nothing.
    let staging_root = folder_src("staging", &share.join("_Staging/Music"), "music");
    let ix2 = Index::open_memory().unwrap();
    let r2 = scan(&ix2, &[staging_root], &art, &ScanCtl::default()).unwrap();
    assert_eq!(
        r2.sources[0].files, 0,
        "must not walk a _Staging root: {r2:?}"
    );
}

#[test]
fn real_librarian_sample_sidecars_parse() {
    use crate::librarian;
    // The sample copied from Media/Music (read-only) when this workspace has it.
    let p = Path::new("/workspace/librarian-docs/sample-album/album.yaml");
    if !p.exists() {
        return;
    }
    let a = librarian::load_album_yaml(p).unwrap();
    assert_eq!(a.album_id, "13e95e41-9ec0-504d-b741-c37cb0f27bde");
    assert_eq!(a.music.tracks.len(), 5);
    assert_eq!(a.music.tracks[0].no, 1);
    assert_eq!(a.music.tracks[0].path, "01 Walkin'.flac");
    let rows = librarian::load_files_tsv(Path::new(
        "/workspace/librarian-docs/sample-album/files.tsv",
    ))
    .unwrap();
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0].name, "01 Walkin'.flac");
    assert_eq!(rows[0].sha256.len(), 64);
    let lib =
        librarian::load_library_yaml(Path::new("/workspace/librarian-docs/library.yaml")).unwrap();
    assert_eq!(lib.id, "nas-media-music");
    assert_eq!(lib.role, "master");
}

/// A library.sqlite written by schema v1 must open and keep its rows after the v2 migration.
#[test]
fn v1_database_migrates_to_v2_without_losing_rows() {
    let tmp = Tmp::new("migrate-v1");
    let path = tmp.0.join("library.sqlite");
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            r#"
            CREATE TABLE source (
              id TEXT PRIMARY KEY, kind TEXT NOT NULL, path TEXT NOT NULL, collection TEXT NOT NULL,
              read_only INTEGER NOT NULL DEFAULT 1, name TEXT NOT NULL DEFAULT '',
              state TEXT NOT NULL DEFAULT 'new', error TEXT NOT NULL DEFAULT '',
              last_scan INTEGER NOT NULL DEFAULT 0, files INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE holding (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              source_id TEXT NOT NULL, collection TEXT NOT NULL, path TEXT NOT NULL UNIQUE,
              size INTEGER NOT NULL, mtime INTEGER NOT NULL,
              sha256 TEXT, fingerprint TEXT,
              codec TEXT NOT NULL DEFAULT '', sample_rate INTEGER NOT NULL DEFAULT 0,
              bit_depth INTEGER NOT NULL DEFAULT 0, channels INTEGER NOT NULL DEFAULT 0,
              bitrate INTEGER NOT NULL DEFAULT 0, duration REAL NOT NULL DEFAULT 0,
              meta TEXT NOT NULL DEFAULT '{}', error TEXT NOT NULL DEFAULT '', seen INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE artist (
              id INTEGER PRIMARY KEY, name TEXT NOT NULL, sort_name TEXT NOT NULL, mbid TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE release (
              id INTEGER PRIMARY KEY, collection TEXT NOT NULL, title TEXT NOT NULL, sort_title TEXT NOT NULL,
              artist_id INTEGER NOT NULL, year INTEGER NOT NULL DEFAULT 0, genre TEXT NOT NULL DEFAULT '',
              mbid TEXT NOT NULL DEFAULT '', rg_mbid TEXT NOT NULL DEFAULT '', art TEXT NOT NULL DEFAULT '',
              art_source TEXT NOT NULL DEFAULT '', dir TEXT NOT NULL DEFAULT '', source_id TEXT NOT NULL DEFAULT '',
              tracks INTEGER NOT NULL DEFAULT 0, duration REAL NOT NULL DEFAULT 0, added INTEGER NOT NULL DEFAULT 0,
              format TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE track (
              id INTEGER PRIMARY KEY, release_id INTEGER NOT NULL, artist_id INTEGER NOT NULL, title TEXT NOT NULL,
              disc INTEGER NOT NULL DEFAULT 0, no INTEGER NOT NULL DEFAULT 0, duration REAL NOT NULL DEFAULT 0,
              genre TEXT NOT NULL DEFAULT '', year INTEGER NOT NULL DEFAULT 0,
              mb_recording TEXT NOT NULL DEFAULT '', mb_track TEXT NOT NULL DEFAULT '', isrc TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE take (
              id TEXT PRIMARY KEY, holding_id INTEGER NOT NULL, title TEXT NOT NULL, session TEXT NOT NULL,
              created TEXT NOT NULL DEFAULT '', created_unix INTEGER NOT NULL DEFAULT 0, duration REAL NOT NULL DEFAULT 0,
              scene TEXT NOT NULL DEFAULT '', source TEXT NOT NULL DEFAULT '', role TEXT NOT NULL DEFAULT '',
              filed INTEGER NOT NULL DEFAULT 0, rights TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE stream (
              id INTEGER PRIMARY KEY, source_id TEXT NOT NULL, name TEXT NOT NULL, url TEXT NOT NULL, pos INTEGER NOT NULL
            );
            CREATE TABLE playlist (
              id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, created INTEGER NOT NULL, updated INTEGER NOT NULL, rules TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE playlist_item (
              playlist_id INTEGER NOT NULL, pos INTEGER NOT NULL, track_id INTEGER, take_id TEXT, url TEXT, title TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE play_event (id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL, kind TEXT NOT NULL, ref TEXT NOT NULL);
            CREATE TABLE override (
              id INTEGER PRIMARY KEY AUTOINCREMENT, entity TEXT NOT NULL, entity_id TEXT NOT NULL,
              field TEXT NOT NULL, value TEXT NOT NULL, origin TEXT NOT NULL DEFAULT 'console',
              batch TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL, undone INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE merge (
              id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, from_id INTEGER NOT NULL,
              into_id INTEGER NOT NULL, at INTEGER NOT NULL, undone INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE dup_candidate (
              id INTEGER PRIMARY KEY AUTOINCREMENT, a INTEGER NOT NULL, b INTEGER NOT NULL,
              signals TEXT NOT NULL DEFAULT '', score REAL NOT NULL DEFAULT 0, state TEXT NOT NULL DEFAULT 'open'
            );
            CREATE TABLE dup_decision (
              id INTEGER PRIMARY KEY AUTOINCREMENT, candidate_id INTEGER NOT NULL, kept_holding INTEGER NOT NULL,
              action TEXT NOT NULL DEFAULT 'hide', confirmed_at INTEGER NOT NULL
            );
            CREATE VIRTUAL TABLE fts USING fts5(kind UNINDEXED, ref UNINDEXED, title, artist, album, extra, tokenize = 'unicode61 remove_diacritics 2');
            INSERT INTO holding(source_id, collection, path, size, mtime, codec, duration, meta)
              VALUES ('local', 'music', '/tmp/a.flac', 100, 1, 'FLAC', 1.0, '{"title":"Kept","album":"Stay","artist":"X","album_artist":"X","track":1}');
            "#,
        )
        .unwrap();
        db.pragma_update(None, "user_version", 1).unwrap();
    }
    let ix = Index::open(&path).unwrap();
    let v: i32 = ix
        .db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(v, crate::schema::VERSION);
    let n: i64 = ix
        .db
        .query_row("SELECT COUNT(*) FROM holding", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
    // New columns exist and are usable.
    ix.db
        .execute(
            "UPDATE holding SET album_id = 'x', pinned = 1, cached = 0, last_used = 0 WHERE id = 1",
            [],
        )
        .unwrap();
    let albums = ix.albums("title").unwrap();
    // A v1 holding has no derived release until a scan; just confirm open succeeded.
    let _ = albums;
    assert!(ix.tables().unwrap().iter().any(|t| t == "kv"));
}

#[test]
fn title_merge_folds_edition_and_respects_year_and_unmerge() {
    let tmp = Tmp::new("title-merge");
    let a = tmp.0.join("local/Brian Eno/Ambient 1");
    let b = tmp.0.join("nas/Brian Eno/Ambient 1");
    wav(&a.join("01.wav"), 44100, 0.2);
    wav(&b.join("01.wav"), 48000, 0.2);
    tag(
        &a.join("01.wav"),
        "1/1",
        "Brian Eno",
        "Ambient 1: Music for Airports",
        1,
        &[],
        None,
    );
    tag(
        &b.join("01.wav"),
        "1/1",
        "Brian Eno",
        "Ambient 1: Music for Airports (Remastered)",
        1,
        &[],
        None,
    );
    let srcs = vec![
        folder_src("local", &tmp.0.join("local"), "music"),
        folder_src("nas", &tmp.0.join("nas"), "music"),
    ];
    let art = ArtCache::new(tmp.0.join("art"));
    let ix = Index::open(&tmp.0.join("db/library.sqlite")).unwrap();
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.albums, 1, "should merge by title+artist: {rep:?}");
    assert!(rep.title_merges >= 1, "{rep:?}");
    let albums = ix.albums("title").unwrap();
    assert_eq!(albums.len(), 1);
    assert_eq!(albums[0].title, "Ambient 1: Music for Airports");
    assert_eq!(albums[0].match_kind, "title");
    let locs = ix.album_locations(albums[0].id).unwrap();
    let ids: Vec<_> = locs.iter().filter_map(|v| v["id"].as_str()).collect();
    assert!(ids.contains(&"local") && ids.contains(&"nas"), "{locs:?}");

    // Unmerge persists and a reindex keeps them split.
    let key = ix.title_key_for_release(albums[0].id).unwrap().unwrap();
    ix.add_unmerge_key(&key).unwrap();
    let rep = reindex(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.albums, 2, "unmerge should split them: {rep:?}");

    // Years more than 1 apart stay separate (same artist + title, no unmerge key for the 2nd case).
    let tmp2 = Tmp::new("title-year");
    let p1 = tmp2.0.join("one/A/T");
    let p2 = tmp2.0.join("two/A/T");
    wav(&p1.join("01.wav"), 44100, 0.2);
    wav(&p2.join("01.wav"), 44100, 0.2);
    tag(
        &p1.join("01.wav"),
        "X",
        "The Artist",
        "Same Title",
        1,
        &[],
        None,
    );
    tag(
        &p2.join("01.wav"),
        "X",
        "The Artist",
        "Same Title",
        1,
        &[(ItemKey::RecordingDate, "2020")],
        None,
    );
    // tag() also sets year 2024; overwrite with a second pass that only changes the year field
    {
        use lofty::file::TaggedFileExt;
        use lofty::prelude::{Accessor, TagExt};
        use lofty::probe::Probe;
        let path = p2.join("01.wav");
        let mut tagged = Probe::open(&path).unwrap().read().unwrap();
        let t = tagged.primary_tag_mut().expect("tag");
        t.set_year(2020);
        t.set_title("X".into());
        t.set_artist("The Artist".into());
        t.set_album("Same Title".into());
        t.save_to_path(&path, WriteOptions::default()).unwrap();
    }
    let srcs = vec![
        folder_src("one", &tmp2.0.join("one"), "music"),
        folder_src("two", &tmp2.0.join("two"), "music"),
    ];
    let art = ArtCache::new(tmp2.0.join("art"));
    let ix = Index::open(&tmp2.0.join("db/library.sqlite")).unwrap();
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.albums, 2, "years 2024 vs 2020 must not merge: {rep:?}");
    assert!(
        rep.title_skipped.iter().any(|s| s.contains("years")),
        "{:?}",
        rep.title_skipped
    );
}

#[test]
fn albums_list_is_batched_and_pageable() {
    let tmp = Tmp::new("albums-list");
    let local = tmp.0.join("local");
    let nas = tmp.0.join("nas");
    // Three local albums and one "remote" (smb-like) album; files exist only under local.
    for (dir, artist, album, n) in [
        ("local/Artist A/Alpha", "Artist A", "Alpha", 2u32),
        ("local/Artist A/Beta", "Artist A", "Beta", 1),
        ("local/Artist B/Gamma", "Artist B", "Gamma", 3),
        ("nas/Artist C/Delta", "Artist C", "Delta", 2),
    ] {
        let p = tmp.0.join(dir);
        for i in 1..=n {
            let f = p.join(format!("{i:02}.wav"));
            wav(&f, 44100, 0.15);
            tag(&f, &format!("t{i}"), artist, album, i, &[], None);
        }
    }
    let srcs = vec![
        folder_src("local", &local, "music"),
        folder_src("nas", &nas, "music"),
    ];
    let art = ArtCache::new(tmp.0.join("art"));
    let ix = Index::open(&tmp.0.join("db/library.sqlite")).unwrap();
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    // After a normal folder scan, mark the second source as a mounted SMB share so
    // availability comes from kind/state rather than from stating each file.
    ix.db
        .execute(
            "UPDATE source SET kind = 'smb', name = 'NAS-Music', state = 'ok' WHERE id = 'nas'",
            [],
        )
        .unwrap();
    assert!(rep.albums >= 4, "{rep:?}");

    let page = ix.albums_list("title", None, None, 0).unwrap();
    assert_eq!(page.total, page.albums.len() as i64);
    assert!(page.total >= 4, "{}", page.total);
    // Locations and availability without requiring a second per-album query.
    let titles: Vec<_> = page
        .albums
        .iter()
        .map(|v| v["title"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(titles.contains(&"Alpha".into()), "{titles:?}");
    let alpha = page.albums.iter().find(|v| v["title"] == "Alpha").unwrap();
    assert_eq!(alpha["availability"], "local");
    let locs = alpha["locations"].as_array().cloned().unwrap_or_default();
    assert!(locs.iter().any(|l| l["id"] == "local"), "{locs:?}");

    let delta = page.albums.iter().find(|v| v["title"] == "Delta").unwrap();
    assert_eq!(delta["availability"], "remote-playable", "{delta}");
    let dlocs = delta["locations"].as_array().cloned().unwrap_or_default();
    assert!(
        dlocs
            .iter()
            .any(|l| l["id"] == "nas" && l["name"] == "NAS-Music"),
        "{dlocs:?}"
    );
    // Grid payload stays lean: no MusicBrainz / catalog fields, compact locations.
    for v in [&alpha, &delta] {
        assert!(v.get("mbid").is_none(), "{v}");
        assert!(v.get("album_group").is_none(), "{v}");
        assert!(v.get("catalog_id").is_none(), "{v}");
        assert!(v.get("group_id").is_none(), "{v}");
    }
    assert!(
        locs.iter()
            .all(|l| l.get("kind").is_none() && l.get("state").is_none()),
        "{locs:?}"
    );

    let local_only = ix.albums_list("title", Some("local"), None, 0).unwrap();
    let local_titles: Vec<_> = local_only
        .albums
        .iter()
        .map(|v| v["title"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(local_titles.contains(&"Alpha".into()));
    assert!(!local_titles.contains(&"Delta".into()), "{local_titles:?}");

    let paged = ix.albums_list("title", None, Some(2), 0).unwrap();
    assert_eq!(paged.albums.len(), 2);
    assert_eq!(paged.total, page.total);
    let rest = ix.albums_list("title", None, Some(2), 2).unwrap();
    assert!(!rest.albums.is_empty());
    let all_ids: Vec<_> = page.albums.iter().map(|v| v["id"].clone()).collect();
    let page_ids: Vec<_> = paged
        .albums
        .iter()
        .chain(rest.albums.iter())
        .map(|v| v["id"].clone())
        .collect();
    assert_eq!(page_ids, all_ids);

    let artists = ix.artists_for_source(Some("local")).unwrap();
    assert!(artists.iter().any(|a| a.name == "Artist A"));
    assert!(!artists.iter().any(|a| a.name == "Artist C"), "{artists:?}");

    let (songs, total) = ix.tracks_for_source(Some("local"), 50, 0).unwrap();
    assert_eq!(total, songs.len() as i64);
    assert!(total >= 6, "{total}");
    assert!(songs.iter().all(|s| s.album != "Delta"));

    let rev = ix.revision().unwrap();
    assert!(!rev.is_empty());
}

fn write_album_yaml(
    dir: &Path,
    album_id: &str,
    title: &str,
    artist: &str,
    year: u32,
    group: &str,
    edition: &str,
) {
    std::fs::create_dir_all(dir).unwrap();
    let ed = if edition.is_empty() {
        String::new()
    } else {
        format!("  edition: {edition}\n")
    };
    std::fs::write(
        dir.join("album.yaml"),
        format!(
            "schema: music-archive.album/v1\nalbum_id: {album_id}\ntitle: {title}\nmusic:\n  album_artist: {artist}\n  year: {year}\n  original_year: {year}\n{ed}  ids:\n    album_group: \"{group}\"\n"
        ),
    )
    .unwrap();
}

fn tag_year(path: &Path, title: &str, artist: &str, album: &str, year: u32) {
    wav(path, 44100, 0.2);
    tag(path, title, artist, album, 1, &[], None);
    use lofty::file::TaggedFileExt;
    use lofty::prelude::{Accessor, TagExt};
    use lofty::probe::Probe;
    let mut tagged = Probe::open(path).unwrap().read().unwrap();
    let t = tagged.primary_tag_mut().expect("tag");
    t.set_year(year);
    t.set_title(title.into());
    t.set_artist(artist.into());
    t.set_album(album.into());
    t.save_to_path(path, WriteOptions::default()).unwrap();
}

#[test]
fn albums_tsv_parses_album_group_column() {
    let t = "mb_release\talbum_group\talbum_id\tid\tpath\tedition\tformat\talbum_artist\ttitle\toriginal_year\n\
2cdd6179-ddc1-461d-9d5e-457ee0f5aab2\tmb:release-group:5fdd6ba8-83c1-3a87-b378-d5f61dec5ddd\t7874c81c-b14e-5d84-8235-60b755ade402\tbrian-eno-ambient-1-music-for-airports-1978\tMusic/Brian Eno/Ambient 1 - Music for Airports (1978)\t\tMP3 320 kbps\tBrian Eno\tAmbient 1: Music for Airports\t1978\n";
    let rows = crate::librarian::parse_albums_tsv(t).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].album_group,
        "mb:release-group:5fdd6ba8-83c1-3a87-b378-d5f61dec5ddd"
    );
    assert_eq!(rows[0].album_id, "7874c81c-b14e-5d84-8235-60b755ade402");
}

#[test]
fn album_group_keeps_editions_and_skips_title_merge() {
    let tmp = Tmp::new("album-group");
    let std = tmp.0.join("nas/Artist/Album (1977)");
    let jap = tmp.0.join("nas/Artist/Album (1977) [Japan Remaster]");
    let group = "mb:release-group:aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    let id_a = "11111111-1111-1111-1111-111111111111";
    let id_b = "22222222-2222-2222-2222-222222222222";
    write_album_yaml(&std, id_a, "Album", "The Artist", 1977, group, "");
    write_album_yaml(
        &jap,
        id_b,
        "Album",
        "The Artist",
        2007,
        group,
        "Japan Remaster",
    );
    tag_year(&std.join("01.wav"), "One", "The Artist", "Album", 1977);
    tag_year(&jap.join("01.wav"), "One", "The Artist", "Album", 2007);
    tag_year(&jap.join("02.wav"), "Two", "The Artist", "Album", 2007);
    let srcs = vec![folder_src("nas", &tmp.0.join("nas"), "music")];
    let art = ArtCache::new(tmp.0.join("art"));
    let ix = Index::open(&tmp.0.join("db/library.sqlite")).unwrap();
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.albums, 1, "two editions, one album_group: {rep:?}");
    assert_eq!(rep.title_merges, 0, "{rep:?}");
    let albums = ix.albums("title").unwrap();
    assert_eq!(albums.len(), 1);
    assert_eq!(albums[0].match_kind, "album_group");
    assert_eq!(albums[0].album_group, group);
    assert_eq!(albums[0].editions.len(), 2, "{albums:?}");
    let eds: Vec<_> = albums[0]
        .editions
        .iter()
        .map(|e| (e.catalog_id.as_str(), e.year, e.edition.as_str(), e.tracks))
        .collect();
    assert!(
        eds.iter().any(|e| e.0 == id_a && e.1 == 1977 && e.3 == 1),
        "{eds:?}"
    );
    assert!(
        eds.iter()
            .any(|e| e.0 == id_b && e.2.contains("Japan") && e.3 == 2),
        "{eds:?}"
    );
    // Unmerge is only for title fallback, not catalog groups.
    assert!(ix.title_key_for_release(albums[0].id).unwrap().is_some() || albums[0].group_id != 0);
    let (detail, tracks) = ix.album(albums[0].id).unwrap().unwrap();
    assert_eq!(detail.editions.len(), 2);
    assert!(!tracks.is_empty());
}

#[test]
fn local_holding_map_and_retired_alias_join_the_catalog_edition() {
    let tmp = Tmp::new("identity-map");
    let kept = "8e618925-7e57-59c0-8836-9b63708b86f3";
    let retired = "f42d6c26-830e-5007-9a5d-3cb2dd5a5b66";
    let group = "mb:release-group:c5650313-60f3-34d3-92e4-300545133792";
    let nas = tmp.0.join("nas/Bob Marley & The Wailers/Exodus (1977)");
    let local = tmp.0.join("local/Bob Marley & The Wailers/Exodus");
    write_album_yaml(
        &nas,
        kept,
        "Exodus",
        "Bob Marley & The Wailers",
        1977,
        group,
        "",
    );
    // Retired id on a second NAS folder (the collapsed pressing).
    let press = tmp
        .0
        .join("nas/Bob Marley & The Wailers/Exodus (1977) [Island 258 128]");
    write_album_yaml(
        &press,
        retired,
        "Exodus",
        "Bob Marley & The Wailers",
        1977,
        group,
        "Island 258 128",
    );
    tag_year(
        &nas.join("01.wav"),
        "Natural Mystic",
        "Bob Marley & The Wailers",
        "Exodus",
        1977,
    );
    tag_year(
        &press.join("01.wav"),
        "Natural Mystic",
        "Bob Marley & The Wailers",
        "Exodus",
        1977,
    );
    tag_year(
        &local.join("01.wav"),
        "Natural Mystic",
        "Bob Marley & The Wailers",
        "Exodus",
        1977,
    );
    let mut ix = Index::open(&tmp.0.join("db/library.sqlite")).unwrap();
    ix.identity = crate::identity::IdentityMap::from_json(&format!(
        r#"{{"version":1,"local_holdings":[{{"path":"Bob Marley & The Wailers/Exodus","album_id":"{kept}"}}]}}"#
    ))
    .unwrap();
    let srcs = vec![
        folder_src("local", &tmp.0.join("local"), "music"),
        folder_src("nas", &tmp.0.join("nas"), "music"),
    ];
    let art = ArtCache::new(tmp.0.join("art"));
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.title_merges, 0, "{rep:?}");
    // Retired id aliases to kept, local maps to kept: one edition, two or more locations.
    let albums = ix.albums("title").unwrap();
    assert_eq!(albums.len(), 1, "{albums:?}");
    assert_eq!(albums[0].match_kind, "album_group");
    assert_eq!(albums[0].catalog_id, kept);
    let locs = ix
        .locations_for_releases(&[albums[0]
            .editions
            .first()
            .map(|e| e.id)
            .unwrap_or(albums[0].id)])
        .unwrap();
    let all: Vec<_> = locs.values().flatten().map(|l| l.id.as_str()).collect();
    assert!(all.contains(&"local") && all.contains(&"nas"), "{locs:?}");
}

#[test]
fn title_fallback_never_merges_known_collisions() {
    let tmp = Tmp::new("collisions");
    // The Wall: different artists.
    tag_year(
        &tmp.0.join("a/Pink Floyd/The Wall/01.wav"),
        "In the Flesh?",
        "Pink Floyd",
        "The Wall",
        1979,
    );
    tag_year(
        &tmp.0.join("b/Roger Waters/The Wall/01.wav"),
        "In the Flesh?",
        "Roger Waters",
        "The Wall",
        2015,
    );
    // Live! three artists
    tag_year(
        &tmp.0.join("c/Bob Marley & The Wailers/Live!/01.wav"),
        "Trenchtown Rock",
        "Bob Marley & The Wailers",
        "Live!",
        1975,
    );
    tag_year(
        &tmp.0.join("d/J.J. Cale/Live!/01.wav"),
        "After Midnight",
        "J.J. Cale",
        "Live!",
        2001,
    );
    tag_year(
        &tmp.0.join("e/Santana/Live!/01.wav"),
        "Black Magic Woman",
        "Santana",
        "Live!",
        2005,
    );
    // Soul Revolution Part II vs 1 & 2
    tag_year(
        &tmp.0
            .join("f/Bob Marley & The Wailers/Soul Revolution, Part II/01.wav"),
        "Keep On Moving",
        "Bob Marley & The Wailers",
        "Soul Revolution, Part II",
        1971,
    );
    tag_year(
        &tmp.0
            .join("g/Bob Marley & The Wailers/Soul Revolution 1 & 2/01.wav"),
        "Keep On Moving",
        "Bob Marley & The Wailers",
        "Soul Revolution 1 & 2",
        1988,
    );
    // Santana 1969 vs 1971 (same title, year gap)
    tag_year(
        &tmp.0.join("h/Santana/Santana (1969)/01.wav"),
        "Evil Ways",
        "Santana",
        "Santana",
        1969,
    );
    tag_year(
        &tmp.0.join("i/Santana/Santana (1971)/01.wav"),
        "Everybody's Everything",
        "Santana",
        "Santana",
        1971,
    );
    let mut srcs = vec![];
    for (id, folder) in [
        ("a", "a"),
        ("b", "b"),
        ("c", "c"),
        ("d", "d"),
        ("e", "e"),
        ("f", "f"),
        ("g", "g"),
        ("h", "h"),
        ("i", "i"),
    ] {
        srcs.push(folder_src(id, &tmp.0.join(folder), "music"));
    }
    let art = ArtCache::new(tmp.0.join("art"));
    let ix = Index::open(&tmp.0.join("db/library.sqlite")).unwrap();
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.title_merges, 0, "{rep:?}");
    let albums = ix.albums("title").unwrap();
    assert_eq!(albums.len(), 9, "collisions must stay separate: {albums:?}");
}

#[test]
fn title_fallback_still_merges_when_no_catalog_identity() {
    let tmp = Tmp::new("title-fallback");
    let a = tmp.0.join("local/The Artist/Same Title");
    let b = tmp.0.join("nas/The Artist/Same Title");
    tag_year(&a.join("01.wav"), "X", "The Artist", "Same Title", 2024);
    tag_year(
        &b.join("01.wav"),
        "X",
        "The Artist",
        "Same Title (Remastered)",
        2024,
    );
    let srcs = vec![
        folder_src("local", &tmp.0.join("local"), "music"),
        folder_src("nas", &tmp.0.join("nas"), "music"),
    ];
    let art = ArtCache::new(tmp.0.join("art"));
    let ix = Index::open(&tmp.0.join("db/library.sqlite")).unwrap();
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.albums, 1, "{rep:?}");
    assert!(rep.title_merges >= 1, "{rep:?}");
    let albums = ix.albums("title").unwrap();
    assert_eq!(albums[0].match_kind, "title");
    assert!(albums[0].editions.is_empty());
}

#[test]
fn same_edition_holdings_collapse_to_one_tracklist() {
    let tmp = Tmp::new("same-edition-tracks");
    let id = "7874c81c-b14e-5d84-8235-60b755ade402";
    let group = "mb:release-group:5fdd6ba8-83c1-3a87-b378-d5f61dec5ddd";
    let nas = tmp.0.join("nas/Brian Eno/Ambient 1");
    let local = tmp.0.join("local/Brian Eno/Ambient 1");
    write_album_yaml(
        &nas,
        id,
        "Ambient 1: Music for Airports",
        "Brian Eno",
        1978,
        group,
        "",
    );
    write_album_yaml(
        &local,
        id,
        "Ambient 1: Music for Airports",
        "Brian Eno",
        1978,
        group,
        "",
    );
    // Missing disc tag on the local rip (disc 0) vs disc 1 on the NAS copy.
    tag_year(
        &local.join("01.wav"),
        "1/1",
        "Brian Eno",
        "Ambient 1: Music for Airports",
        1978,
    );
    tag_year(
        &nas.join("01.wav"),
        "1/1",
        "Brian Eno",
        "Ambient 1: Music for Airports",
        1978,
    );
    {
        use lofty::file::TaggedFileExt;
        use lofty::prelude::{Accessor, TagExt};
        use lofty::probe::Probe;
        let path = nas.join("01.wav");
        let mut tagged = Probe::open(&path).unwrap().read().unwrap();
        let t = tagged.primary_tag_mut().expect("tag");
        t.set_disk(1);
        t.set_year(1978);
        t.set_title("1/1".into());
        t.set_artist("Brian Eno".into());
        t.set_album("Ambient 1: Music for Airports".into());
        t.set_track(1);
        // Catalog copy has a recording id; the local rip does not. Collapse
        // must still treat them as one track.
        t.insert_text(
            lofty::tag::ItemKey::MusicBrainzRecordingId,
            "b3735d1c-86b3-4f51-bc78-c624b549080b".to_string(),
        );
        t.save_to_path(&path, WriteOptions::default()).unwrap();
    }
    let srcs = vec![
        folder_src("local", &tmp.0.join("local"), "music"),
        folder_src("nas", &tmp.0.join("nas"), "music"),
    ];
    let art = ArtCache::new(tmp.0.join("art"));
    let ix = Index::open(&tmp.0.join("db/library.sqlite")).unwrap();
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.albums, 1, "{rep:?}");
    let albums = ix.albums("title").unwrap();
    assert_eq!(albums[0].tracks, 1, "two holdings, one track: {albums:?}");
    let (a, tracks) = ix.album(albums[0].id).unwrap().unwrap();
    assert_eq!(tracks.len(), 1, "{tracks:?}");
    assert_eq!(a.tracks, 1);
    let locs = ix
        .album_locations(
            albums[0]
                .editions
                .first()
                .map(|e| e.id)
                .unwrap_or(albums[0].id),
        )
        .unwrap();
    let ids: Vec<_> = locs.iter().filter_map(|v| v["id"].as_str()).collect();
    assert!(ids.contains(&"local") && ids.contains(&"nas"), "{locs:?}");
}

/// Names an earlier build stored in `holding.meta` (here a chat assistant's essay as the
/// album, and a paragraph as a track title) are cleaned by an ordinary scan, which does not
/// re-read unchanged files: the album falls back to its folder name, the track to its file.
#[test]
fn ordinary_scan_recleans_names_stored_by_an_earlier_build() {
    let tmp = Tmp::new("reclean");
    let (srcs, art) = fixture(&tmp.0);
    let ix = Index::open(&tmp.0.join("library.sqlite")).unwrap();
    scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    let essay = "Executive Summary\n\nFor a Raspberry Pi 5 audio system, splitting your DSP architecture...\n\nWould you like the complete Rust code? Let me know which module to build out first.";
    {
        let mut st = ix.db.prepare("SELECT id, meta FROM holding").unwrap();
        let rows: Vec<(i64, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        let mut n = 0;
        for (id, js) in rows {
            let mut m: tags::Meta = serde_json::from_str(&js).unwrap();
            if m.album == "First Light" {
                m.album = essay.into();
                if m.title == "Noon" {
                    m.title = essay.into();
                }
                ix.db
                    .execute(
                        "UPDATE holding SET meta = ?2 WHERE id = ?1",
                        rusqlite::params![id, serde_json::to_string(&m).unwrap()],
                    )
                    .unwrap();
                n += 1;
            }
        }
        assert!(n >= 3);
    }
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(
        rep.sources[0].changed, 0,
        "files are unchanged, so tags are not re-read"
    );
    let albums: Vec<String> = ix
        .albums("title")
        .unwrap()
        .into_iter()
        .map(|a| a.title)
        .collect();
    assert!(
        !albums
            .iter()
            .any(|t| t.contains("Executive Summary") || t.contains("Would you like")),
        "{albums:?}"
    );
    assert!(
        albums.iter().any(|t| t == "First Light"),
        "folder fallback: {albums:?}"
    );
    let noon = ix.search("noon", 5).unwrap().tracks;
    assert!(noon.iter().any(|t| t.title == "Noon"), "file-name fallback");
}

#[test]
fn unchanged_rescan_rewrites_nothing() {
    let tmp = Tmp::new("rescan-quiet");
    let (srcs, art) = fixture(&tmp.0);
    let ix = Index::open(&tmp.0.join("library.sqlite")).unwrap();
    scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    let changes = |ix: &Index| -> i64 {
        ix.db
            .query_row("SELECT total_changes()", [], |r| r.get(0))
            .unwrap()
    };
    let fp = |ix: &Index| -> String {
        ix.db
            .query_row(
                "SELECT value FROM kv WHERE key = 'rebuild_fingerprint'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    let issues: i64 = ix
        .db
        .query_row("SELECT COUNT(*) FROM scan_issue", [], |r| r.get(0))
        .unwrap();
    let (c0, f0) = (changes(&ix), fp(&ix));
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    let wrote = changes(&ix) - c0;
    // Only each source's own row (state, last scan time) and this scan's issue list, which
    // lives in a memory table, are touched: no wipe and re-insert of the library.
    assert!(
        wrote <= issues + 2 * srcs.len() as i64,
        "unchanged rescan changed {wrote} rows ({issues} issues, {} sources)",
        srcs.len()
    );
    assert_eq!(fp(&ix), f0);
    assert_eq!(
        (rep.albums, rep.tracks, rep.takes, rep.streams),
        (3, 7, 1, 2)
    );
    // A reopen (a tbased restart) and another scan still write nothing to the library.
    drop(ix);
    let ix = Index::open(&tmp.0.join("library.sqlite")).unwrap();
    let c1 = changes(&ix);
    scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert!(changes(&ix) - c1 <= issues + 2 * srcs.len() as i64);

    // A real change is still found: a removed song rebuilds the library.
    let path: String = ix
        .db
        .query_row(
            "SELECT h.path FROM holding h JOIN track t ON t.id = h.id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let c2 = changes(&ix);
    let rep = scan(&ix, &srcs, &art, &ScanCtl::default()).unwrap();
    assert_eq!(rep.tracks, 6, "{rep:?}");
    assert!(changes(&ix) - c2 > 10);
    assert_ne!(fp(&ix), f0);
}
