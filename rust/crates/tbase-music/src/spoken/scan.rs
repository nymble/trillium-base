// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Build the Spoken index from the libraries: read-only walks (symlinks are not followed),
//! tags through the music library's reader (lofty), the Librarian's `item.yaml` and
//! `Extras/chapters.tsv` when present, then folder and file names. Every field records where
//! it came from; anything taken from the unit's config or guessed from names is a gap to send
//! back to the Librarian.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::tags::{self, Meta};
use serde::{Deserialize, Serialize};

use super::config::{skip_dir, Config, ItemHint, Library};
use super::model::{Chapter, Collection, Copy, FileEntry, Index, Item, Member, MemberFile, Series};

const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png"];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Cached {
    size: u64,
    mtime: u64,
    meta: Meta,
}

/// Tag and duration reads, kept between scans (keyed by path, size and mtime).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ProbeCache {
    files: HashMap<String, Cached>,
    #[serde(skip)]
    pub probed: usize,
    #[serde(skip)]
    pub hits: usize,
}

impl ProbeCache {
    pub fn load(path: &Path) -> ProbeCache {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
    fn get(&mut self, p: &Path) -> (Meta, u64) {
        let md = std::fs::metadata(p).ok();
        let size = md.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime = md
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key = p.to_string_lossy().to_string();
        if let Some(c) = self.files.get(&key) {
            if c.size == size && c.mtime == mtime {
                self.hits += 1;
                return (c.meta.clone(), mtime);
            }
        }
        let meta = tags::read(p).unwrap_or_default();
        self.probed += 1;
        self.files.insert(
            key,
            Cached {
                size,
                mtime,
                meta: meta.clone(),
            },
        );
        (meta, mtime)
    }
}

pub use crate::expand;

pub use tbase_spoken_model::text::natural_key;

fn is_symlink(p: &Path) -> bool {
    std::fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(true)
}

fn audio_files(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if is_symlink(&p) {
            continue;
        }
        if p.is_dir() {
            if depth < 4 && !skip_dir(&name) {
                audio_files(&p, out, depth + 1);
            }
        } else if !name.starts_with('.') && tags::is_audio(&p) {
            out.push(p);
        }
    }
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .to_string()
}

pub fn slug(s: &str) -> String {
    let mut o = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            o.push(ch.to_ascii_lowercase());
        } else if !o.ends_with('-') {
            o.push('-');
        }
    }
    o.trim_matches('-').to_string()
}

/// Same namespace recipe as the catalog's ids (UUID5 of "library:slug").
pub fn derived_id(library: &str, rel: &str) -> String {
    let ns = uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_URL,
        b"https://nymble.local/music-archive/item",
    );
    uuid::Uuid::new_v5(&ns, format!("{library}:{}", slug(rel)).as_bytes()).to_string()
}

/// Folder name -> readable title: drops posting junk such as `yEnc`, `(32-11-js)`, `[~:26]`,
/// `~ of 18.mp3`, quotes, and a trailing `.mp3`.
pub fn clean_name(s: &str) -> String {
    let mut t = s.replace(['"', '_'], " ");
    for junk in ["yEnc", " EN ", " NMR ", "ByReq", " mp3 CD", " - mp3"] {
        t = t.replace(junk, " ");
    }
    let mut out = String::new();
    let mut depth = 0i32;
    for ch in t.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    if let Some(i) = out.find('~') {
        out.truncate(i);
    }
    let out = out.trim().trim_end_matches(".mp3").trim();
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| c == '-' || c == ' ')
        .to_string()
}

fn most_common(vals: impl Iterator<Item = String>) -> Option<String> {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for v in vals.filter(|v| !v.trim().is_empty()) {
        *m.entry(v).or_default() += 1;
    }
    m.into_iter().max_by_key(|(_, n)| *n).map(|(v, _)| v)
}

/// Strip words shared by every title at the start and at the end (only if all keep text).
fn strip_common(titles: &mut [String]) {
    if titles.len() < 3 {
        return;
    }
    let words: Vec<Vec<&str>> = titles
        .iter()
        .map(|t| t.split_whitespace().collect())
        .collect();
    let min = words.iter().map(|w| w.len()).min().unwrap_or(0);
    let mut pre = 0;
    while pre < min && words.iter().all(|w| w[pre] == words[0][pre]) {
        pre += 1;
    }
    let mut suf = 0;
    while suf < min - pre
        && words
            .iter()
            .all(|w| w[w.len() - 1 - suf] == words[0][words[0].len() - 1 - suf])
    {
        suf += 1;
    }
    if pre + suf >= min {
        return;
    }
    let new: Vec<String> = words
        .iter()
        .map(|w| {
            w[pre..w.len() - suf]
                .join(" ")
                .trim_matches(|c: char| c == '-' || c == ' ')
                .to_string()
        })
        .collect();
    if new.iter().all(|t| !t.is_empty()) {
        for (t, n) in titles.iter_mut().zip(new) {
            *t = n;
        }
    }
}

/// "07 of 18", "08-07", "Track 07" -> "Track 7"; titles with words stay as they are.
fn tidy_title(t: &str) -> String {
    let s = t.trim();
    let digits: Vec<&str> = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|x| !x.is_empty())
        .collect();
    let letters = s
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect::<String>()
        .to_lowercase();
    if !digits.is_empty()
        && (letters.is_empty() || letters == "of" || letters == "track" || letters == "part")
    {
        let n: u64 = if letters == "of" {
            digits[0].parse().unwrap_or(0)
        } else {
            digits[digits.len() - 1].parse().unwrap_or(0)
        };
        return format!("Track {n}");
    }
    s.to_string()
}

fn yaml_str(v: &serde_yaml::Value, path: &[&str]) -> Option<String> {
    let mut cur = v;
    for k in path {
        cur = cur.get(*k)?;
    }
    match cur {
        serde_yaml::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn yaml_list(v: &serde_yaml::Value, path: &[&str]) -> Vec<String> {
    let mut cur = v;
    for k in path {
        match cur.get(*k) {
            Some(x) => cur = x,
            None => return vec![],
        }
    }
    match cur {
        serde_yaml::Value::Sequence(s) => s
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        serde_yaml::Value::String(s) if !s.trim().is_empty() => vec![s.trim().to_string()],
        _ => vec![],
    }
}

/// The files named in a chapters.tsv, in order (first mention wins).
fn tsv_file_order(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (n, line) in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .enumerate()
    {
        let f = line.split('\t').next().unwrap_or("").trim();
        if n == 0 && f == "file" || f.is_empty() || f == "*" {
            continue;
        }
        if !out.iter().any(|o| o == f) {
            out.push(f.to_string());
        }
    }
    out
}

/// probe.tsv (header row with path, duration_ms, codec, sample_rate, channels) -> per-file facts.
fn probe_tsv(text: &str) -> HashMap<String, (u64, String, u32, u32)> {
    let mut lines = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    let Some(head) = lines.next() else {
        return HashMap::new();
    };
    let cols: Vec<&str> = head.split('\t').map(str::trim).collect();
    let ix = |n: &str| cols.iter().position(|c| *c == n);
    let (Some(ip), id, ic, ir, ich) = (
        ix("path"),
        ix("duration_ms"),
        ix("codec"),
        ix("sample_rate"),
        ix("channels"),
    ) else {
        return HashMap::new();
    };
    lines
        .map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            let g = |i: Option<usize>| i.and_then(|i| c.get(i)).map(|s| s.trim()).unwrap_or("");
            (
                g(Some(ip)).to_string(),
                (
                    g(id).parse().unwrap_or(0),
                    g(ic).to_string(),
                    g(ir).parse().unwrap_or(0),
                    g(ich).parse().unwrap_or(0),
                ),
            )
        })
        .collect()
}

/// Part N is the part numbered N ("8 · …", "Disc 8", or a title such as "Lecture 8: …").
/// Parts can be missing, so fall back to the N-th distinct part, or the N-th chapter
/// when parts are blank.
pub fn start_part_ms(chapters: &[Chapter], n: u32) -> Option<u64> {
    if n == 0 {
        return None;
    }
    let number = |s: &str| -> Option<u32> {
        let t = s.trim();
        let rest = t
            .strip_prefix("Disc ")
            .or_else(|| t.strip_prefix("Lecture "))
            .or_else(|| t.strip_prefix("Part "))
            .or_else(|| t.strip_prefix("Pt. "))
            .or_else(|| t.strip_prefix("Pt "))
            .unwrap_or(t);
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().ok().filter(|v| *v > 0)
    };
    if let Some(ch) = chapters
        .iter()
        .find(|ch| number(&ch.part).or_else(|| number(&ch.title)) == Some(n))
    {
        return Some(ch.start_ms);
    }
    let mut seen: Vec<&str> = vec![];
    let all_parts_blank = chapters.iter().all(|ch| ch.part.is_empty());
    if all_parts_blank {
        return chapters
            .get((n as usize).saturating_sub(1))
            .map(|ch| ch.start_ms);
    }
    chapters
        .iter()
        .find(|ch| {
            if !seen.contains(&ch.part.as_str()) {
                seen.push(&ch.part);
            }
            seen.len() == n as usize
        })
        .map(|ch| ch.start_ms)
}

/// Codecs the alpha player cannot decode (symphonia has no HE-AAC decoder).
pub fn unsupported_codec(codec: &str) -> Option<&'static str> {
    let c = codec.to_ascii_lowercase();
    if c.contains("he-aac") || c.contains("aac/he") || c.contains("sbr") {
        Some("HE-AAC")
    } else {
        None
    }
}

/// `cover.jpg`, `folder.jpg`, or a name starting with / containing "front" (not "back").
fn is_cover_file(name: &str) -> Option<u8> {
    let n = name.to_ascii_lowercase();
    let (stem, ext) = n.rsplit_once('.').unwrap_or((&n, ""));
    if !IMAGE_EXT.contains(&ext) {
        return None;
    }
    if stem == "cover" || stem == "cover-front" {
        Some(0)
    } else if stem == "folder" {
        Some(1)
    } else if stem.starts_with("front")
        || stem.contains("-front")
        || stem.contains("_front")
        || stem.contains(" front")
    {
        Some(2)
    } else {
        None
    }
}

/// `Extras/chapters.tsv`: file, start_ms, title[, end_ms]. `*` or empty file = item timeline.
fn chapters_tsv(text: &str, files: &[FileEntry], item_rel: &str) -> Vec<Chapter> {
    let mut out: Vec<Chapter> = vec![];
    for (n, line) in text.lines().enumerate() {
        if n == 0 || line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() < 3 {
            continue;
        }
        let Ok(start) = c[1].trim().parse::<u64>() else {
            continue;
        };
        let base = if c[0].trim().is_empty() || c[0].trim() == "*" {
            0
        } else {
            let want = format!("{item_rel}/{}", c[0].trim());
            match files
                .iter()
                .find(|f| f.rel == want || f.rel.ends_with(&format!("/{}", c[0].trim())))
            {
                Some(f) => f.start_ms,
                None => continue,
            }
        };
        out.push(Chapter {
            title: c[2].trim().to_string(),
            part: String::new(),
            start_ms: base + start,
            duration_ms: 0,
        });
    }
    out.sort_by_key(|c| c.start_ms);
    out
}

fn fill_durations(ch: &mut [Chapter], total: u64) {
    for i in 0..ch.len() {
        let end = ch.get(i + 1).map(|n| n.start_ms).unwrap_or(total);
        ch[i].duration_ms = end.saturating_sub(ch[i].start_ms);
    }
}

fn location_category(rel: &str) -> String {
    let top = rel.split('/').next().unwrap_or("");
    match top {
        "Audio Books" | "Spoken" => "Audiobooks".into(),
        "Audio Recordings" => "Recordings".into(),
        "_Staging" => "Not yet filed".into(),
        "Music" => "Music".into(),
        t => t.to_string(),
    }
}

pub fn build_item(
    lib: &Library,
    root: &Path,
    rel: &str,
    hint: Option<&ItemHint>,
    cache: &mut ProbeCache,
) -> Result<Item, String> {
    let abs = root.join(rel);
    if is_symlink(&abs) {
        return Err(format!("{rel}: is a symlink (not followed)"));
    }
    let mut paths = vec![];
    if abs.is_dir() {
        audio_files(&abs, &mut paths, 0);
    } else if abs.is_file() && tags::is_audio(&abs) {
        paths.push(abs.clone());
    }
    if paths.is_empty() {
        return Err(format!("{rel}: no audio files"));
    }
    paths.sort_by_key(|p| natural_key(&p.to_string_lossy()));
    let item_dir = if abs.is_dir() {
        abs.clone()
    } else {
        abs.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    let yaml: Option<serde_yaml::Value> = std::fs::read_to_string(item_dir.join("item.yaml"))
        .ok()
        .and_then(|s| serde_yaml::from_str(&s).ok());
    let y = yaml.as_ref();
    // Extras/chapters.tsv (or player.chapters) also gives the play order when it names files:
    // names that sort wrongly as text ("10-01" before "2-01") follow the list, not the sort.
    let tsv_path = y
        .and_then(|y| yaml_str(y, &["player", "chapters"]))
        .map(|p| item_dir.join(p))
        .unwrap_or_else(|| item_dir.join("Extras/chapters.tsv"));
    let tsv_text = std::fs::read_to_string(&tsv_path).ok();
    if let Some(t) = &tsv_text {
        let order = tsv_file_order(t);
        if !order.is_empty() {
            let pos = |p: &PathBuf| {
                let inner = p
                    .strip_prefix(&item_dir)
                    .map(|x| x.to_string_lossy().to_string())
                    .unwrap_or_default();
                order.iter().position(|o| *o == inner).unwrap_or(usize::MAX)
            };
            paths.sort_by_key(|p| (pos(p), natural_key(&p.to_string_lossy())));
        }
    }
    // probe.tsv from the Librarian: duration and codec per file, preferred over our own probe.
    let probe = std::fs::read_to_string(item_dir.join("probe.tsv"))
        .map(|t| probe_tsv(&t))
        .unwrap_or_default();
    let mut files = vec![];
    let mut metas = vec![];
    let mut t = 0u64;
    let mut added = 0u64;
    for p in &paths {
        let (mut m, mtime) = cache.get(p);
        added = added.max(mtime);
        let inner = p
            .strip_prefix(&item_dir)
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut d = (m.duration * 1000.0).round() as u64;
        if let Some(pr) = probe.get(&inner) {
            if pr.0 > 0 {
                d = pr.0;
            }
            if !pr.1.is_empty() {
                m.codec = pr.1.clone();
            }
            if pr.2 > 0 {
                m.sample_rate = pr.2;
            }
            if pr.3 > 0 {
                m.channels = pr.3;
            }
        }
        files.push(FileEntry {
            rel: rel_of(root, p),
            start_ms: t,
            duration_ms: d,
            codec: m.codec.clone(),
            rate: m.sample_rate,
            channels: m.channels,
            kbps: m.bitrate,
        });
        t += d;
        metas.push(m);
    }
    let h = hint.cloned().unwrap_or_default();
    let mut prov: Vec<(String, String)> = vec![];
    let mut gaps: Vec<String> = vec![];
    let folder = abs
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();

    // Title
    let tag_album = most_common(metas.iter().map(|m| m.album.clone()));
    let title = if let Some(v) = y.and_then(|y| yaml_str(y, &["title"])) {
        prov.push(("title".into(), "item.yaml".into()));
        v
    } else if !h.title.is_empty() {
        prov.push(("title".into(), "unit config".into()));
        gaps.push("title: not in the files or an item.yaml (set from the unit's config)".into());
        h.title.clone()
    } else if let Some(a) = tag_album.clone() {
        prov.push(("title".into(), "album tag".into()));
        a
    } else {
        prov.push(("title".into(), "folder name".into()));
        gaps.push("title: guessed from the folder name".into());
        let c = clean_name(&folder);
        c.split_once(" - ").map(|(_, b)| b.to_string()).unwrap_or(c)
    };

    // Authors
    // First non-empty of these keys, in order.
    let mut authors = y
        .map(|y| {
            [
                &["authors"][..],
                &["creators"],
                &["artist"],
                &["dc", "creator"],
            ]
            .iter()
            .map(|k| yaml_list(y, k))
            .find(|a| !a.is_empty())
            .unwrap_or_default()
        })
        .unwrap_or_default();
    if !authors.is_empty() {
        prov.push(("authors".into(), "item.yaml".into()));
    } else if !h.authors.is_empty() {
        authors = h.authors.clone();
        prov.push(("authors".into(), "unit config".into()));
        gaps.push("author: not tagged (set from the unit's config)".into());
    } else if let Some(a) = most_common(metas.iter().map(|m| m.album_artist.clone()))
        .or_else(|| most_common(metas.iter().map(|m| m.artist.clone())))
    {
        authors = vec![a];
        prov.push(("authors".into(), "artist tag".into()));
    } else if let Some((a, _)) = clean_name(&folder).split_once(" - ") {
        authors = vec![a.trim().to_string()];
        prov.push(("authors".into(), "folder name".into()));
        gaps.push("author: guessed from the folder name".into());
    } else {
        gaps.push("author: unknown".into());
    }

    // Narrators
    let mut narrators = y
        .map(|y| yaml_list(y, &["spoken", "narrators"]))
        .unwrap_or_default();
    if !narrators.is_empty() {
        prov.push(("narrators".into(), "item.yaml".into()));
    } else if !h.narrators.is_empty() {
        narrators = h.narrators.clone();
        prov.push(("narrators".into(), "unit config".into()));
        gaps.push("narrator: not tagged (set from the unit's config)".into());
    } else {
        gaps.push("narrator: unknown".into());
    }

    // Series
    let (mut series, mut series_index) = (String::new(), None);
    let mut series_id = String::new();
    if let Some(s) = y.and_then(|y| yaml_str(y, &["part_of", "name"])) {
        series = s;
        series_index = y
            .and_then(|y| yaml_str(y, &["part_of", "volume"]))
            .and_then(|v| v.parse().ok());
        series_id = y
            .and_then(|y| yaml_str(y, &["part_of", "series_id"]))
            .unwrap_or_default();
        prov.push(("series".into(), "item.yaml".into()));
    } else if !h.series.is_empty() {
        series = h.series.clone();
        series_index = h.series_index;
        prov.push(("series".into(), "unit config".into()));
        gaps.push("series: not in an item.yaml part_of (set from the unit's config)".into());
    }

    // Categories
    // `categories` and `genres` (S1 items carry `genres`, e.g. sci-fi, history) are both read and
    // joined; `tags` and `dc.subject` are used only when neither is there.
    let mut categories = y
        .map(|y| {
            let mut c = yaml_list(y, &["categories"]);
            for g in yaml_list(y, &["genres"]) {
                if !c.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
                    c.push(g);
                }
            }
            for k in [&["tags"][..], &["dc", "subject"]] {
                if c.is_empty() {
                    c = yaml_list(y, k);
                }
            }
            c
        })
        .unwrap_or_default();
    if !categories.is_empty() {
        prov.push(("categories".into(), "item.yaml".into()));
    } else if !h.categories.is_empty() {
        categories = h.categories.clone();
        prov.push(("categories".into(), "unit config".into()));
        gaps.push("category: not in the files or an item.yaml (set from the unit's config)".into());
    } else {
        let g: Vec<String> = {
            let mut v: Vec<String> = metas
                .iter()
                .map(|m| m.genre.clone())
                .filter(|g| {
                    !g.is_empty()
                        && ![
                            "other",
                            "audiobook",
                            "audiobooks",
                            "speech",
                            "spoken & audio",
                        ]
                        .contains(&g.to_lowercase().as_str())
                })
                .collect();
            v.sort();
            v.dedup();
            v
        };
        if !g.is_empty() {
            categories = g;
            prov.push(("categories".into(), "genre tag".into()));
        } else {
            categories = vec![location_category(rel)];
            prov.push(("categories".into(), "location".into()));
            gaps.push("category: from the folder location only".into());
        }
    }

    let kind = y
        .and_then(|y| yaml_str(y, &["kind"]))
        .or_else(|| (!h.kind.is_empty()).then(|| h.kind.clone()))
        .unwrap_or_else(|| "audiobook".into());
    let year = y
        .and_then(|y| yaml_str(y, &["year"]).or_else(|| yaml_str(y, &["dc", "date"])))
        .and_then(|v| v.get(..4).and_then(|v| v.parse().ok()))
        .or(h.year)
        .or_else(|| {
            most_common(
                metas
                    .iter()
                    .filter(|m| m.year > 0)
                    .map(|m| m.year.to_string()),
            )
            .and_then(|v| v.parse().ok())
        });
    // Plain text, a few paragraphs (2,000 characters, cut at a sentence); a chat assistant's
    // text or a key="value" dump is dropped (tbase_music::display::description).
    let description = crate::display::description(
        &y.and_then(|y| yaml_str(y, &["description"]))
            .unwrap_or_else(|| h.description.clone()),
    );

    // Chapters: chapters.tsv, else one per file grouped by part (sub-folder or disc).
    let mut chapters = tsv_text
        .as_deref()
        .map(|t| chapters_tsv(t, &files, rel))
        .unwrap_or_default();
    let chapter_source;
    if !chapters.is_empty() {
        fill_durations(&mut chapters, t);
        chapter_source = "chapters.tsv".to_string();
        // Group by disc when the files carry more than one disc number.
        let discs: std::collections::BTreeSet<u32> =
            metas.iter().map(|m| m.disc).filter(|d| *d > 0).collect();
        if discs.len() > 1 {
            for c in chapters.iter_mut() {
                if let Some(i) = files.iter().rposition(|f| f.start_ms <= c.start_ms) {
                    if metas[i].disc > 0 {
                        c.part = format!("Disc {}", metas[i].disc);
                    }
                }
            }
        }
    } else {
        chapter_source = "files".to_string();
        let discs: std::collections::BTreeSet<u32> =
            metas.iter().map(|m| m.disc).filter(|d| *d > 0).collect();
        let mut parts = vec![];
        let mut titles = vec![];
        for (p, m) in paths.iter().zip(&metas) {
            let inner = p.strip_prefix(&item_dir).unwrap_or(p);
            let comps: Vec<String> = inner
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect();
            let fname = comps.last().cloned().unwrap_or_default();
            let stem = Path::new(&fname)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let dp: Option<(u32, String)> = stem.split_once('-').and_then(|(a, b)| {
                let a = a.trim();
                let b = b.trim_start();
                let nd = b.chars().take_while(|c| c.is_ascii_digit()).count();
                (a.len() <= 2 && !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()) && nd > 0)
                    .then(|| (a.parse().unwrap_or(0), b[nd..].trim().to_string()))
            });
            let part = if comps.len() > 1 {
                let mut d = comps[0].clone();
                if let Some(r) = d.strip_prefix(&folder) {
                    d = r.to_string();
                }
                let d = d
                    .trim_end_matches(".mp3")
                    .trim()
                    .trim_matches(|c: char| c == '-' || c == ' ')
                    .to_string();
                match d.split_once("- ") {
                    Some((n, rest))
                        if n.trim().chars().all(|c| c.is_ascii_digit()) && !n.trim().is_empty() =>
                    {
                        format!("{} · {}", n.trim().trim_start_matches('0'), rest.trim())
                    }
                    _ => d,
                }
            } else if discs.len() > 1 && m.disc > 0 {
                format!("Disc {}", m.disc)
            } else if let Some((d, _)) = &dp {
                format!("Disc {d}")
            } else {
                String::new()
            };
            let from_name = dp
                .map(|(_, r)| r)
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| tags::title_from_filename(Path::new(&fname)).1);
            let title = if !m.title.trim().is_empty() {
                m.title.trim().to_string()
            } else {
                from_name
            };
            parts.push(part);
            titles.push(title);
        }
        // Tidy titles within each part.
        let mut start = 0;
        while start < titles.len() {
            let mut end = start + 1;
            while end < titles.len() && parts[end] == parts[start] {
                end += 1;
            }
            strip_common(&mut titles[start..end]);
            if end - start > 1 && titles[start..end].iter().all(|t| *t == titles[start]) {
                for (k, t) in titles[start..end].iter_mut().enumerate() {
                    *t = format!("Track {}", k + 1);
                }
            }
            start = end;
        }
        let one_part = parts.iter().all(|p| *p == parts[0]);
        for (i, f) in files.iter().enumerate() {
            chapters.push(Chapter {
                title: tidy_title(&titles[i]),
                part: if one_part {
                    String::new()
                } else {
                    parts[i].clone()
                },
                start_ms: f.start_ms,
                duration_ms: f.duration_ms,
            });
        }
        if files.len() > 1 {
            gaps.push(
                "chapters: one per file (no embedded chapters or Extras/chapters.tsv)".into(),
            );
        }
    }

    // Cover: the sidecar's cover.file or cover.jpg in the folder is archive art;
    // then folder.jpg / front*.jpg; then art embedded in a file.
    let mut cover = String::new();
    let mut cover_source = String::new();
    if abs.is_dir() {
        if let Some(file) = y.and_then(|y| yaml_str(y, &["cover", "file"])) {
            let p = abs.join(&file);
            if p.is_file() && !is_symlink(&p) {
                cover = rel_of(root, &p);
                cover_source = "archive".into();
                prov.push(("cover".into(), "archive".into()));
            }
        }
        if cover.is_empty() {
            if let Ok(rd) = std::fs::read_dir(&abs) {
                let mut imgs: Vec<(u8, PathBuf)> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| !is_symlink(p))
                    .filter_map(|p| {
                        let n = p
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_default();
                        is_cover_file(&n).map(|rank| (rank, p))
                    })
                    .collect();
                imgs.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
                if let Some((_, p)) = imgs.first() {
                    cover = rel_of(root, p);
                    let name = p
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    cover_source = if name.eq_ignore_ascii_case("cover.jpg")
                        || name.eq_ignore_ascii_case("cover.jpeg")
                        || name.eq_ignore_ascii_case("cover.png")
                    {
                        "archive".into()
                    } else {
                        format!("folder:{name}")
                    };
                    prov.push(("cover".into(), cover_source.clone()));
                }
            }
        }
    }
    if cover.is_empty() {
        if let Some((p, _)) = paths.iter().zip(&metas).find(|(_, m)| m.has_picture) {
            cover = format!("embedded:{}", rel_of(root, p));
            cover_source = format!(
                "embedded:{}",
                Path::new(&rel_of(root, p))
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            );
            prov.push(("cover".into(), cover_source.clone()));
        } else {
            gaps.push(
                "cover: none in the folder (a generated cover is shown until one is filed)".into(),
            );
        }
    }

    let mut unsupported: Vec<&str> = files
        .iter()
        .filter_map(|f| unsupported_codec(&f.codec))
        .collect();
    unsupported.dedup();
    let unsupported = unsupported
        .first()
        .map(|c| format!("{c} audio: the alpha player cannot decode it yet"))
        .unwrap_or_default();
    if !unsupported.is_empty() {
        gaps.push(format!("playback: {unsupported}"));
    }
    if let Some(n) = y.and_then(|y| yaml_str(y, &["notes"])) {
        prov.push(("librarian notes".into(), n));
    }
    if let Some(b) = y.and_then(|y| yaml_str(y, &["batch"])) {
        prov.push(("batch".into(), b));
    }
    let narrators_unknown = narrators.is_empty()
        && y.is_some_and(|y| {
            ["spoken", "narrators_unknown"]
                .iter()
                .try_fold(y, |v, k| v.get(*k))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        });
    if narrators_unknown {
        prov.push(("narrators".into(), "item.yaml: narrators_unknown".into()));
    }
    let (id, id_source) = match y.and_then(|y| yaml_str(y, &["item_id"])) {
        Some(v) => (v, "item.yaml".to_string()),
        None => {
            gaps.insert(
                0,
                "no item.yaml: id is provisional (derived from the path)".into(),
            );
            (derived_id(&lib.id, rel), "derived".to_string())
        }
    };
    let resume = y
        .and_then(|y| yaml_str(y, &["player", "resume"]))
        .map(|v| v != "off")
        .unwrap_or(kind != "music");
    let default_speed = y
        .and_then(|y| yaml_str(y, &["player", "default_speed"]))
        .and_then(|v| v.parse().ok());
    let bytes = y
        .and_then(|y| yaml_str(y, &["bytes"]))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or_else(|| {
            paths
                .iter()
                .filter_map(|p| std::fs::metadata(p).ok())
                .map(|m| m.len())
                .sum()
        });
    let copy = Copy {
        library: lib.id.clone(),
        kind: if lib.is_local() {
            "local".into()
        } else {
            "remote".into()
        },
        path: rel.to_string(),
        tier: String::new(),
        bytes,
        last_used: 0,
        offline: false,
    };
    Ok(Item {
        id,
        id_source,
        library: lib.id.clone(),
        path: rel.to_string(),
        kind,
        title,
        authors,
        narrators,
        narrators_unknown,
        series,
        series_id,
        series_index,
        categories,
        year,
        description,
        duration_ms: t,
        files,
        chapters,
        chapter_source,
        cover,
        cover_source,
        resume,
        default_speed,
        added,
        provenance: prov,
        gaps,
        collections: vec![],
        unsupported,
        bytes,
        copies: vec![copy],
    })
}

/// Catalog sidecars and hidden files: not part of what a member holds.
fn is_sidecar(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('.')
        || n == "item.yaml"
        || n.ends_with(".tsv")
        || (n.starts_with("readme") && n.ends_with(".md"))
}

fn list_member_files(p: &Path) -> Vec<MemberFile> {
    if p.is_file() {
        return vec![MemberFile {
            name: p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
            bytes: std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
        }];
    }
    let mut v: Vec<MemberFile> = std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    !is_symlink(&e.path())
                        && e.path().is_file()
                        && !is_sidecar(&e.file_name().to_string_lossy())
                })
                .map(|e| MemberFile {
                    name: e.file_name().to_string_lossy().to_string(),
                    bytes: e.metadata().map(|m| m.len()).unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|f| natural_key(&f.name));
    v
}

/// Add a scanned item to the index. The same catalog id (`item.yaml`) found in a second
/// library is the same item: one entry, one more copy. Items with only a derived id are never
/// merged (they are told apart by library and path), and nothing is merged by title.
fn push_item(ix: &mut Index, it: Item) {
    if it.id_source == "item.yaml" {
        if let Some(ex) = ix.items.iter_mut().find(|i| {
            i.id == it.id
                && i.id_source == "item.yaml"
                && !i.copies.iter().any(|c| c.library == it.library)
        }) {
            ex.copies.extend(it.copies);
            ex.added = ex.added.max(it.added);
            return;
        }
    }
    ix.items.push(it);
}

/// The item folder inside a remote library as the local library names it: the remote `scan`
/// folder it sits under is dropped (`Spoken/<Creator>/<Title>` -> `<Creator>/<Title>`).
pub fn local_rel(remote: &Library, rel: &str) -> String {
    for s in &remote.scan {
        let s = s.trim_matches('/');
        if !s.is_empty() {
            if let Some(r) = rel.strip_prefix(&format!("{s}/")) {
                return r.to_string();
            }
        }
    }
    rel.to_string()
}

/// Scan every library. `progress` is told which item is being read. Remote libraries come
/// first so their metadata leads; the Pi-local library adds copies of the same items (and any
/// item that exists only there). A local library whose drive is absent is skipped quietly.
pub fn build(cfg: &Config, cache: &mut ProbeCache, progress: &dyn Fn(&str)) -> Index {
    let mut ix = Index {
        built: std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        ..Default::default()
    };
    let mut libs = cfg.libraries();
    libs.sort_by_key(|l| l.is_local());
    for lib in &libs {
        let root = expand(&lib.root);
        if !root.is_dir() {
            if !lib.is_local() {
                ix.problems.push(format!(
                    "{}: library root {} is not reachable",
                    lib.name,
                    root.display()
                ));
            }
            continue;
        }
        let mut todo: Vec<(String, Option<&ItemHint>)> =
            lib.item.iter().map(|h| (h.path.clone(), Some(h))).collect();
        for s in &lib.scan {
            let dir = root.join(s);
            if is_symlink(&dir) || !dir.is_dir() {
                ix.problems.push(format!(
                    "{}: scan folder {s} is missing or a symlink",
                    lib.name
                ));
                continue;
            }
            let mut subs: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map(|rd| rd.flatten().map(|e| e.path()).collect())
                .unwrap_or_default();
            subs.sort_by_key(|p| natural_key(&p.to_string_lossy()));
            for p in subs {
                let name = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                if is_symlink(&p) || skip_dir(&name) {
                    continue;
                }
                // The shelf layout is <Creator>/<Title>/ with an item.yaml per title; a folder
                // with no item.yaml whose sub-folders have them is a creator folder. Anything
                // else (a loose folder or file) is one item.
                let mut found: Vec<PathBuf> = vec![];
                if p.is_dir() && !p.join("item.yaml").is_file() {
                    let mut kids: Vec<PathBuf> = std::fs::read_dir(&p)
                        .map(|rd| {
                            rd.flatten()
                                .map(|e| e.path())
                                .filter(|k| k.is_dir() && !is_symlink(k))
                                .collect()
                        })
                        .unwrap_or_default();
                    kids.retain(|k| {
                        !k.file_name()
                            .map(|n| skip_dir(&n.to_string_lossy()))
                            .unwrap_or(true)
                    });
                    if kids.iter().any(|k| k.join("item.yaml").is_file()) {
                        kids.sort_by_key(|k| natural_key(&k.to_string_lossy()));
                        found = kids;
                    }
                }
                if found.is_empty() && (p.is_dir() || tags::is_audio(&p)) {
                    found.push(p.clone());
                }
                for f in found {
                    let rel = rel_of(&root, &f);
                    if !todo.iter().any(|(r, _)| *r == rel) {
                        todo.push((rel, None));
                    }
                }
            }
        }
        for (rel, hint) in todo {
            progress(&rel);
            match build_item(lib, &root, &rel, hint, cache) {
                Ok(it) => push_item(&mut ix, it),
                Err(e) => ix.problems.push(e),
            }
        }
    }
    // Collections: the catalog's sidecars (`collections/*.yaml`) when readable, else the unit's own
    // entries. A catalog collection replaces a unit entry with the same id.
    if let Some(cat) = catalog_dir(cfg) {
        let cols = catalog_collections(&cat, &libs, &mut ix);
        ix.collections.extend(cols);
    }
    for lib in &libs {
        let root = expand(&lib.root);
        if !root.is_dir() {
            continue;
        }
        let from_catalog: Vec<String> = ix.collections.iter().map(|c| c.id.clone()).collect();
        for c in lib
            .collection
            .iter()
            .filter(|c| !from_catalog.contains(&c.id))
        {
            let mut col = Collection {
                id: c.id.clone(),
                library: lib.id.clone(),
                title: c.title.clone(),
                summary: c.summary.clone(),
                categories: c.categories.clone(),
                members: vec![],
                cover: String::new(),
                cover_source: String::new(),
            };
            for m in &c.member {
                let mut mem = Member {
                    role: m.role.clone(),
                    title: m.title.clone(),
                    note: m.note.clone(),
                    path: if m.item.is_empty() {
                        m.path.clone()
                    } else {
                        m.item.clone()
                    },
                    ..Default::default()
                };
                if !m.item.is_empty() {
                    if let Some(it) = ix.items.iter_mut().find(|i| {
                        i.copies
                            .iter()
                            .any(|c| c.library == lib.id && c.path == m.item)
                    }) {
                        mem.item_id = it.id.clone();
                        mem.present = true;
                        if mem.title.is_empty() {
                            mem.title = it.title.clone();
                        }
                        if let Some(n) = m.start_part {
                            mem.start_ms = start_part_ms(&it.chapters, n);
                        }
                        if !it.collections.contains(&c.id) {
                            it.collections.push(c.id.clone());
                        }
                    }
                } else if !m.path.is_empty() {
                    let p = root.join(&m.path);
                    mem.present = !is_symlink(&p) && p.exists();
                    if mem.present {
                        mem.files = list_member_files(&p);
                    }
                }
                col.members.push(mem);
            }
            ix.collections.push(col);
        }
        attach_archive_art(&mut ix, lib, &root, catalog_dir(cfg).as_deref());
    }
    ix
}

/// Collection role in the catalog -> what the player offers: read, watch or listen.
fn member_role(role: &str) -> &'static str {
    match role {
        "novel" | "companion" | "biography" | "notes" | "text" | "book" | "ebook" | "reference" => {
            "read"
        }
        "adaptation" | "documentary" | "film" | "movie" | "video" => "watch",
        _ => "listen",
    }
}

/// "…: Lecture 8, The World Builder: Frank Herbert" -> "The World Builder: Frank Herbert".
fn lecture_title(t: &str) -> String {
    if let Some(i) = t.find("Lecture ") {
        let rest = &t[i + 8..];
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 {
            let tail = rest[digits..].trim_start_matches([',', ':', ' ']);
            if !tail.is_empty() {
                return tail.to_string();
            }
        }
    }
    t.to_string()
}

/// Read `collections/*.yaml` from the catalog: `related`, `members` and `adaptations` become the
/// collection's members. Entries naming an indexed item (`item_id`) are playable here, with the
/// sidecar's `start_ms`; others are listed from their path when it exists under a remote root.
fn catalog_collections(cat: &Path, libs: &[Library], ix: &mut Index) -> Vec<Collection> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(cat.join("collections"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "yaml") && p.is_file())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    let roots: Vec<(String, PathBuf)> = libs
        .iter()
        .filter(|l| !l.is_local())
        .map(|l| (l.id.clone(), expand(&l.root)))
        .filter(|(_, r)| r.is_dir())
        .collect();
    let mut out = vec![];
    for f in files {
        let Some(v) = yaml_file(&f) else { continue };
        let Some(id) = yaml_str(&v, &["id"]) else {
            continue;
        };
        let entries: Vec<&serde_yaml::Value> = ["related", "members", "adaptations"]
            .iter()
            .filter_map(|k| v.get(*k).and_then(|x| x.as_sequence()))
            .flatten()
            .collect();
        if entries.is_empty() || roots.is_empty() {
            continue;
        }
        let mut col = Collection {
            id: id.clone(),
            library: roots[0].0.clone(),
            title: yaml_str(&v, &["title"]).unwrap_or_else(|| id.clone()),
            summary: yaml_str(&v, &["summary"]).unwrap_or_default(),
            categories: yaml_list(&v, &["categories"]),
            members: vec![],
            cover: String::new(),
            cover_source: String::new(),
        };
        for e in entries {
            let role = member_role(&yaml_str(e, &["role"]).unwrap_or_default()).to_string();
            let mut mem = Member {
                role,
                title: yaml_str(e, &["title"]).unwrap_or_default(),
                ..Default::default()
            };
            let item_id = yaml_str(e, &["item_id"]).unwrap_or_default();
            if let Some(it) = ix
                .items
                .iter_mut()
                .find(|i| !item_id.is_empty() && i.id == item_id)
            {
                mem.item_id = it.id.clone();
                mem.present = true;
                mem.path = it.path.clone();
                mem.title = lecture_title(&mem.title);
                if mem.title.is_empty() {
                    mem.title = it.title.clone();
                }
                mem.start_ms = yaml_str(e, &["start_ms"]).and_then(|s| s.parse().ok());
                if !it.collections.contains(&id) {
                    it.collections.push(id.clone());
                }
            } else {
                let cands: Vec<String> = ["item_path", "path"]
                    .iter()
                    .filter_map(|k| yaml_str(e, &[k]))
                    .collect();
                let hit = cands.iter().find_map(|c| {
                    roots
                        .iter()
                        .find(|(_, r)| {
                            let p = r.join(c);
                            !is_symlink(&p) && p.exists()
                        })
                        .map(|(_, r)| (c.clone(), r.clone()))
                });
                if let Some((rel, root)) = hit {
                    mem.present = true;
                    mem.files = list_member_files(&root.join(&rel));
                    mem.path = rel;
                } else {
                    mem.path = cands.first().cloned().unwrap_or_default();
                }
                if let Some(s) = yaml_str(e, &["status"]) {
                    if s != "filed" {
                        mem.note = format!("{s}, not yet filed");
                    }
                }
            }
            col.members.push(mem);
        }
        out.push(col);
    }
    out
}

/// The catalog: `catalog` in the unit config, else the read-only mirror the Librarian keeps
/// on each remote library (`<root>/_meta/catalog`), when readable. Absent: the unit's own
/// collection entries and the filed-art convention are used.
pub fn catalog_dir(cfg: &Config) -> Option<PathBuf> {
    cfg.catalog_candidates()
        .into_iter()
        .find(|p| p.is_dir() && p.join("collections").is_dir())
}

fn yaml_file(path: &Path) -> Option<serde_yaml::Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_yaml::from_str(&s).ok())
}

/// Collection art: the path in `collections/<id>.yaml` when the catalog is readable,
/// otherwise the filed convention `Books/_collections/<id>/cover.jpg`.
fn collection_art_path(root: &Path, catalog: Option<&Path>, id: &str) -> Option<(String, String)> {
    if let Some(cat) = catalog {
        if let Some(v) = yaml_file(&cat.join("collections").join(format!("{id}.yaml"))) {
            if let Some(rel) = yaml_str(&v, &["cover", "path"]) {
                if root.join(&rel).is_file() {
                    return Some((rel, "archive".into()));
                }
            }
        }
    }
    let rel = format!("Books/_collections/{id}/cover.jpg");
    root.join(&rel).is_file().then(|| (rel, "archive".into()))
}

/// Series art: sidecar `cover.path` when the catalog is readable, otherwise
/// `<creator folder>/_series/<slug>/cover.jpg` next to the member items.
fn series_art_path(
    root: &Path,
    catalog: Option<&Path>,
    slug: &str,
    member_path: &str,
) -> Option<(String, String)> {
    if let Some(cat) = catalog {
        if let Some(v) = yaml_file(
            &cat.join("collections")
                .join("series")
                .join(format!("{slug}.yaml")),
        ) {
            if let Some(rel) = yaml_str(&v, &["cover", "path"]) {
                if root.join(&rel).is_file() {
                    return Some((rel, "archive".into()));
                }
            }
        }
    }
    // Spoken/<Creator>/<Title> → Spoken/<Creator>/_series/<slug>/cover.jpg
    let mut parts: Vec<&str> = member_path.split('/').collect();
    if parts.len() >= 2 {
        parts.pop();
        let rel = format!("{}/_series/{slug}/cover.jpg", parts.join("/"));
        if root.join(&rel).is_file() {
            return Some((rel, "archive".into()));
        }
    }
    None
}

fn attach_archive_art(ix: &mut Index, lib: &Library, root: &Path, catalog: Option<&Path>) {
    for c in ix.collections.iter_mut().filter(|c| c.library == lib.id) {
        if let Some((rel, src)) = collection_art_path(root, catalog, &c.id) {
            c.cover = rel;
            c.cover_source = src;
        }
    }
    // Group items that name a series, and point at filed series art.
    let mut g: BTreeMap<String, Series> = BTreeMap::new();
    for it in ix
        .items
        .iter()
        .filter(|i| i.library == lib.id && !i.series.is_empty())
    {
        let slug = slug(&it.series);
        let e = g.entry(slug.clone()).or_insert_with(|| Series {
            id: it.series_id.clone(),
            slug: slug.clone(),
            title: it.series.clone(),
            library: lib.id.clone(),
            cover: String::new(),
            cover_source: String::new(),
            members: vec![],
        });
        if e.id.is_empty() && !it.series_id.is_empty() {
            e.id = it.series_id.clone();
        }
        e.members.push(it.id.clone());
        if e.cover.is_empty() {
            if let Some((rel, src)) = series_art_path(root, catalog, &slug, &it.path) {
                e.cover = rel;
                e.cover_source = src;
            }
        }
    }
    for g in g.into_values() {
        match ix.series.iter_mut().find(|e| e.slug == g.slug) {
            Some(e) => {
                for m in g.members {
                    if !e.members.contains(&m) {
                        e.members.push(m);
                    }
                }
                if e.id.is_empty() {
                    e.id = g.id;
                }
            }
            None => ix.series.push(g),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_titles() {
        assert_eq!(
            clean_name(
                "ByReq NMR SF Some Trilogy 01 \"Some Author - K01 A Title (32-11-js) EN yEnc"
            ),
            "SF Some Trilogy 01 Some Author - K01 A Title"
        );
        assert_eq!(
            clean_name("An Author - A Book ~of6.mp3"),
            "An Author - A Book"
        );
        assert_eq!(tidy_title("07 of 18"), "Track 7");
        assert_eq!(tidy_title("08-07"), "Track 7");
        assert_eq!(tidy_title("Introduction"), "Introduction");
        let mut t = vec![
            "X Y Title 01 of 03".to_string(),
            "X Y Title 02 of 03".into(),
            "X Y Title 03 of 03".into(),
        ];
        strip_common(&mut t);
        assert_eq!(t, vec!["01", "02", "03"]);
        let mut k = natural_key("10-01 a");
        k.sort();
        assert!(natural_key("1-01 b") < natural_key("10-01 a"));
        assert!(natural_key("Part 2") < natural_key("Part 10"));
    }

    #[test]
    fn chapters_tsv_on_the_item_timeline() {
        let files = vec![
            FileEntry {
                rel: "B/one.mp3".into(),
                start_ms: 0,
                duration_ms: 1000,
                ..Default::default()
            },
            FileEntry {
                rel: "B/two.mp3".into(),
                start_ms: 1000,
                duration_ms: 1000,
                ..Default::default()
            },
        ];
        let mut c = chapters_tsv(
            "file\tstart_ms\ttitle\n# x\none.mp3\t0\tA\ntwo.mp3\t500\tB\n*\t200\tC\n",
            &files,
            "B",
        );
        fill_durations(&mut c, 2000);
        assert_eq!(
            c.iter()
                .map(|c| (c.start_ms, c.title.as_str(), c.duration_ms))
                .collect::<Vec<_>>(),
            vec![(0, "A", 200), (200, "C", 1300), (1500, "B", 500)]
        );
    }

    #[test]
    fn sidecar_order_and_probe() {
        let t = "# order\nfile\tstart_ms\ttitle\tend_ms\n1-01 A.m4a\t0\tA\t5\n2-01 B.m4a\t0\tB\t5\n10-01 C.m4a\t0\tC\t5\n";
        assert_eq!(
            tsv_file_order(t),
            vec!["1-01 A.m4a", "2-01 B.m4a", "10-01 C.m4a"]
        );
        let p = probe_tsv("path\tsha256\tduration_ms\tcodec\tsample_rate\tbit_depth\tchannels\nx.opus\tab\t6422524\topus\t48000\t\t1\n");
        assert_eq!(
            p.get("x.opus"),
            Some(&(6422524, "opus".to_string(), 48000, 1))
        );
        assert_eq!(unsupported_codec("opus"), None);
        assert_eq!(unsupported_codec("aac/LC"), None);
        assert_eq!(unsupported_codec("he-aac"), Some("HE-AAC"));
    }

    #[test]
    fn start_part_reads_lecture_titles_when_parts_are_blank() {
        let ch: Vec<Chapter> = (1..=14)
            .map(|n| Chapter {
                title: format!("Lecture {n}: Topic"),
                part: String::new(),
                start_ms: (n as u64 - 1) * 1000,
                duration_ms: 1000,
            })
            .collect();
        assert_eq!(start_part_ms(&ch, 8), Some(7000));
        assert_eq!(start_part_ms(&ch, 1), Some(0));
        assert_eq!(start_part_ms(&ch, 14), Some(13000));
        assert_eq!(start_part_ms(&ch, 15), None);
        let numbered = vec![
            Chapter {
                title: "Open".into(),
                part: "1 · Intro".into(),
                start_ms: 0,
                duration_ms: 10,
            },
            Chapter {
                title: "Herbert".into(),
                part: "8 · Dune".into(),
                start_ms: 800,
                duration_ms: 10,
            },
        ];
        assert_eq!(start_part_ms(&numbered, 8), Some(800));
    }

    #[test]
    fn underscore_folders_are_never_items() {
        assert!(skip_dir("_series"));
        assert!(skip_dir("_collections"));
        assert!(skip_dir("_Staging"));
        assert!(!skip_dir("Isaac Asimov"));
    }

    #[test]
    fn series_art_follows_the_filed_convention() {
        let tmp = std::env::temp_dir().join(format!("tbase-spoken-art-{}", std::process::id()));
        let rel = "Spoken/Isaac Asimov/_series/foundation/cover.jpg";
        let p = tmp.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"x").unwrap();
        let (got, src) = series_art_path(
            &tmp,
            None,
            "foundation",
            "Spoken/Isaac Asimov/Foundation and Empire (1952)",
        )
        .unwrap();
        assert_eq!(got, rel);
        assert_eq!(src, "archive");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn collection_art_follows_the_filed_convention() {
        let tmp = std::env::temp_dir().join(format!("tbase-spoken-col-{}", std::process::id()));
        let rel = "Books/_collections/dune-herbert/cover.jpg";
        let p = tmp.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"x").unwrap();
        let (got, src) = collection_art_path(&tmp, None, "dune-herbert").unwrap();
        assert_eq!(got, rel);
        assert_eq!(src, "archive");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn catalog_collection_members_and_lecture_start() {
        let tmp = std::env::temp_dir().join(format!("tbase-spoken-cat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let nas = tmp.join("nas");
        std::fs::create_dir_all(nas.join("Movies/Dune (1984) [1080p]")).unwrap();
        std::fs::write(nas.join("Movies/Dune (1984) [1080p]/Dune.mp4"), b"v").unwrap();
        std::fs::create_dir_all(nas.join("Books/F/Dune (1965)")).unwrap();
        std::fs::write(nas.join("Books/F/Dune (1965)/1 - Dune.epub"), b"e").unwrap();
        let cat = nas.join("_meta/catalog");
        std::fs::create_dir_all(cat.join("collections")).unwrap();
        std::fs::write(cat.join("collections/dune.yaml"), "id: dune\ntitle: Dune (Herbert)\nmembers:\n- item_id: b1\n  role: novel\n  title: Dune\n  item_path: Books/F/Dune (1965)\nrelated:\n- item_id: lec\n  role: lecture\n  title: 'From Here (Drout): Lecture 8, The World Builder: Frank Herbert'\n  start_ms: 14259540\n  start: '3:57:39'\nadaptations:\n- role: adaptation\n  title: Dune\n  status: staged\n  path: Movies/Dune (1984) [1080p]/Dune.mp4\n").unwrap();
        let lib = Library {
            id: "nas".into(),
            root: nas.display().to_string(),
            scan: vec!["Spoken".into()],
            ..Default::default()
        };
        let cfg = Config {
            library: vec![lib.clone()],
            ..Default::default()
        };
        assert_eq!(catalog_dir(&cfg), Some(cat.clone()));
        let mut ix = Index::default();
        ix.items.push(Item {
            id: "lec".into(),
            title: "From Here".into(),
            path: "Spoken/D/From Here".into(),
            library: "nas".into(),
            ..Default::default()
        });
        let cols = catalog_collections(&cat, &[lib], &mut ix);
        assert_eq!(cols.len(), 1);
        let m = &cols[0].members;
        assert_eq!(m.len(), 3);
        assert_eq!(
            (
                m[0].role.as_str(),
                m[0].title.as_str(),
                m[0].start_ms,
                m[0].present
            ),
            (
                "listen",
                "The World Builder: Frank Herbert",
                Some(14259540),
                true
            )
        );
        assert_eq!(m[0].note, "");
        assert_eq!(
            (m[1].role.as_str(), m[1].present, m[1].files.len()),
            ("read", true, 1)
        );
        assert_eq!((m[2].role.as_str(), m[2].present), ("watch", true));
        assert!(m[2].note.contains("staged"));
        assert_eq!(ix.items[0].collections, vec!["dune".to_string()]);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
