// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The Pi-local Spoken library: copies of archive items on the unit's own drive, so they play
//! with the NAS away and without network load.
//!
//! - Copies go one way only, remote to local. The remote library is read, never written.
//! - Every file is copied to a staging folder (`<dir>/staging/from-nas/<item_id>`), checked by
//!   size and sha256 against the source's `files.tsv` (or the source file itself when the sidecar
//!   does not list it), and only then moved into place. A partial copy is never visible to the
//!   scanner. The drive may be exFAT (no symlinks or POSIX permissions); copies use `cp` and
//!   `rename` on the same volume, and names that exFAT rejects are sanitized, with the mapping
//!   recorded in the manifest.
//! - A manifest (`<dir>/manifest.json`) records each copy: tier, files, sizes, digests, times.
//!   Tier `temp` is a cache that may be evicted (oldest use first) to stay under the cap;
//!   `pinned` is the archive copy and is never evicted.
//! - File copying and hashing run as child processes under `taskset -c 0-2 nice -n 19 ionice -c3`
//!   (never CPU 3, idle I/O class), so listening and the rest of the unit are not disturbed.
//! - The drive is never formatted or created here. If `dir` is absent, everything reports
//!   "not available" and nothing is written.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use super::config::{Config, Library, Local};
use super::model::{Copy, Index, Item};
use super::scan::local_rel;

pub const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

// The manifest types are in the shared `tbase-spoken-model` crate (also pinned by the ZPOD).
pub use tbase_spoken_model::manifest::{Entry, FileRec, Manifest};

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ------------------------------------------------------------------------------- space

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    pub available: bool,
    pub dir: String,
    pub root: String,
    pub manifest: String,
    pub why_not: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub floor_bytes: u64,
    pub cap_bytes: u64,
    pub temp_count: usize,
    pub temp_bytes: u64,
    pub pinned_count: usize,
    pub pinned_bytes: u64,
    /// The data folder sits on the root filesystem (the SD card), not a separate drive.
    pub on_system_disk: bool,
}

pub fn floor_bytes(l: &Local, total: u64) -> u64 {
    ((total as f64 * 0.10).min(l.floor_gb * GIB)) as u64
}

fn dev_of(p: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| m.dev())
}

pub fn status(l: &Local, mf: &Manifest) -> Status {
    let mut s = Status {
        dir: l.dir_path().display().to_string(),
        root: l.root().display().to_string(),
        manifest: l.manifest_path().display().to_string(),
        cap_bytes: (l.cap_gb * GIB) as u64,
        ..Default::default()
    };
    (s.temp_count, s.temp_bytes) = mf.tier_bytes("temp");
    (s.pinned_count, s.pinned_bytes) = mf.tier_bytes("pinned");
    if !l.available() {
        s.why_not = format!("{} is not there (the drive is not mounted)", s.dir);
        return s;
    }
    s.available = true;
    if let Ok((free, total)) = super::super::cache::disk_space(&l.dir_path()) {
        s.free_bytes = free;
        s.total_bytes = total;
        s.floor_bytes = floor_bytes(l, total);
    }
    s.on_system_disk =
        dev_of(&l.dir_path()).is_some() && dev_of(Path::new("/")) == dev_of(&l.dir_path());
    s
}

// ------------------------------------------------------------------------------- child processes

/// `taskset -c 0-2 nice -n 19 ionice -c3 <prog>`: never CPU 3, lowest CPU and I/O priority.
fn wrapped(prog: &str) -> Command {
    let mut c = Command::new("taskset");
    c.args(["-c", "0-2", "nice", "-n", "19", "ionice", "-c", "3", prog]);
    c
}

fn sha256_of(p: &Path) -> Result<String, String> {
    let out = wrapped("sha256sum")
        .arg("--")
        .arg(p)
        .output()
        .map_err(|e| format!("sha256sum: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "sha256sum {}: {}",
            p.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let t = String::from_utf8_lossy(&out.stdout);
    let h = t.split_whitespace().next().unwrap_or("").to_string();
    if h.len() == 64 {
        Ok(h)
    } else {
        Err(format!("sha256sum {}: unreadable output", p.display()))
    }
}

fn copy_file(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let out = wrapped("cp")
        .arg("--no-preserve=mode,ownership,timestamps")
        .arg("--")
        .arg(src)
        .arg(dst)
        .output()
        .map_err(|e| format!("cp: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "copy {}: {}",
            src.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    // exFAT has no POSIX permissions; ignore failure on the library drive.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dst, std::fs::Permissions::from_mode(0o644));
    }
    Ok(())
}

// ------------------------------------------------------------------------------- source listing

#[derive(Clone, Debug)]
struct Src {
    /// Relative to the item folder.
    rel: String,
    abs: PathBuf,
    size: u64,
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<Src>, depth: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut v: Vec<_> = rd.flatten().collect();
    v.sort_by_key(|e| e.file_name());
    for e in v {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() || name.starts_with('.') {
            continue;
        }
        let p = e.path();
        if ft.is_dir() {
            if depth < 5 {
                walk(&p, base, out, depth + 1);
            }
        } else if ft.is_file() {
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            out.push(Src {
                rel: p
                    .strip_prefix(base)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .to_string(),
                abs: p,
                size,
            });
        }
    }
}

/// `files.tsv`: `path<TAB>size<TAB>sha256<TAB>mime`, one row per file, no header.
fn files_tsv(text: &str) -> BTreeMap<String, (u64, String)> {
    let mut m = BTreeMap::new();
    for l in text.lines() {
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() >= 3 && c[2].len() == 64 && c[2].bytes().all(|b| b.is_ascii_hexdigit()) {
            if let Ok(sz) = c[1].trim().parse::<u64>() {
                m.insert(c[0].to_string(), (sz, c[2].to_ascii_lowercase()));
            }
        }
    }
    m
}

fn safe_rel(rel: &str) -> bool {
    !rel.is_empty() && !rel.starts_with('/') && !rel.split('/').any(|c| c == ".." || c == ".")
}

/// Characters a file or folder name cannot have on exFAT (and thus on the Pi library drive).
const EXFAT_FORBIDDEN: &[char] = &[':', '?', '"', '*', '<', '>', '|', '\\'];

/// One path component that exFAT will accept: forbidden characters become `_`, trailing dots
/// and spaces are dropped, and `.` / `..` become `_`.
pub fn sanitize_component(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if EXFAT_FORBIDDEN.contains(&c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    if s.is_empty() || s == "." || s == ".." {
        "_".into()
    } else {
        s
    }
}

/// A unique name in a folder on a case-insensitive volume. `used` holds the lower-cased names
/// already taken (on disk or already assigned).
pub fn unique_name(used: &mut BTreeSet<String>, name: &str) -> String {
    let base = sanitize_component(name);
    let mut cand = base.clone();
    let mut n = 2u32;
    loop {
        let key = cand.to_ascii_lowercase();
        if used.insert(key) {
            return cand;
        }
        cand = format!("{base}_{n}");
        n += 1;
    }
}

/// Sanitize a relative path for exFAT, component by component. The second value is true when
/// any component changed.
pub fn sanitize_rel(rel: &str) -> (String, bool) {
    let out: Vec<String> = rel
        .split('/')
        .filter(|c| !c.is_empty())
        .map(sanitize_component)
        .collect();
    let s = out.join("/");
    (s.clone(), s != rel)
}

fn names_in(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    e.file_name()
                        .into_string()
                        .ok()
                        .map(|n| n.to_ascii_lowercase())
                })
                .collect()
        })
        .unwrap_or_default()
}

// ------------------------------------------------------------------------------- plan

#[derive(Clone, Debug, Serialize)]
pub struct PlanItem {
    pub id: String,
    pub title: String,
    pub bytes: u64,
    /// `copy`, `promote` (a temp copy becomes pinned), `have` (nothing to do) or `skip`.
    pub action: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Plan {
    pub mode: String,
    pub available: bool,
    pub items: Vec<PlanItem>,
    pub copy_bytes: u64,
    pub free_bytes: u64,
    pub floor_bytes: u64,
    pub fits: bool,
    pub cap_bytes: u64,
    pub temp_bytes_after: u64,
    pub message: String,
}

fn remote_for<'a>(cfg: &Config, it: &'a Item) -> Option<(Library, &'a Copy)> {
    let c = it.copies.iter().find(|c| c.kind == "remote")?;
    let lib = cfg.libraries().into_iter().find(|l| l.id == c.library)?;
    Some((lib, c))
}

/// What pulling these items as `mode` (`temp` or `pinned`) would do and whether it fits.
pub fn plan(cfg: &Config, ix: &Index, ids: &[String], mode: &str, mf: &Manifest) -> Plan {
    let l = &cfg.local;
    let st = status(l, mf);
    let mut p = Plan {
        mode: mode.into(),
        available: st.available,
        free_bytes: st.free_bytes,
        floor_bytes: st.floor_bytes,
        cap_bytes: st.cap_bytes,
        ..Default::default()
    };
    if !st.available {
        p.message = st.why_not;
        return p;
    }
    for id in ids {
        let Some(it) = ix.item(id) else {
            p.items.push(PlanItem {
                id: id.clone(),
                title: id.clone(),
                bytes: 0,
                action: "skip".into(),
                reason: "not in the index".into(),
            });
            continue;
        };
        let mut pi = PlanItem {
            id: id.clone(),
            title: it.title.clone(),
            bytes: it.bytes,
            action: "copy".into(),
            reason: String::new(),
        };
        match mf.items.get(id) {
            Some(e) if e.tier == mode => {
                pi.action = "have".into();
                pi.reason = format!(
                    "already {}",
                    if mode == "temp" {
                        "kept offline"
                    } else {
                        "pinned"
                    }
                );
            }
            Some(e) if e.tier == "pinned" && mode == "temp" => {
                pi.action = "have".into();
                pi.reason = "already pinned".into();
            }
            Some(_) => {
                pi.action = "promote".into();
                pi.reason = "a temporary copy becomes the archive copy".into();
            }
            None => {
                if it.id_source != "item.yaml" {
                    pi.action = "skip".into();
                    pi.reason = "no item.yaml: the catalog id is provisional (ask the Librarian to file one)".into();
                } else if remote_for(cfg, it).is_none() {
                    pi.action = "skip".into();
                    pi.reason = "no archive copy to pull from".into();
                } else if it.copies.iter().any(|c| c.kind == "local") {
                    pi.action = "skip".into();
                    pi.reason = "already on the drive outside the manifest".into();
                }
            }
        }
        if pi.action == "copy" {
            p.copy_bytes += pi.bytes;
        }
        p.items.push(pi);
    }
    let have_temp = st.temp_bytes;
    p.temp_bytes_after = if mode == "temp" {
        have_temp + p.copy_bytes
    } else {
        have_temp
    };
    let need =
        p.copy_bytes + 1024 * 1024 * p.items.iter().filter(|i| i.action == "copy").count() as u64;
    p.fits = st.free_bytes >= need + st.floor_bytes;
    if !p.fits && p.copy_bytes > 0 {
        p.message = format!(
            "needs {} but only {} is free above the {} floor",
            human(need),
            human(st.free_bytes.saturating_sub(st.floor_bytes)),
            human(st.floor_bytes)
        );
    } else if mode == "temp" && p.temp_bytes_after > st.cap_bytes && p.copy_bytes > 0 {
        p.message = format!(
            "the temporary cache ({} cap) will evict the oldest-used temporary copies",
            human(st.cap_bytes)
        );
    }
    p
}

pub fn human(b: u64) -> String {
    let b = b as f64;
    if b >= GIB {
        format!("{:.1} GB", b / GIB)
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.0} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.0} KB", b / 1024.0)
    }
}

// ------------------------------------------------------------------------------- pull

#[derive(Clone, Debug, Serialize, Default)]
pub struct Progress {
    pub item_id: String,
    pub title: String,
    /// `listing`, `copying`, `verifying`, `finishing`.
    pub phase: String,
    pub file: String,
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// Copy one archive item to the local library and verify it. Returns the manifest entry; the
/// caller stores it (and evicts). Nothing under the remote root is written.
pub fn pull_item(
    cfg: &Config,
    ix: &Index,
    id: &str,
    tier: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Entry, String> {
    let l = &cfg.local;
    if !l.available() {
        return Err(format!(
            "{} is not there (the drive is not mounted)",
            l.dir_path().display()
        ));
    }
    let it = ix.item(id).ok_or("not in the index")?;
    if it.id_source != "item.yaml" {
        return Err("no item.yaml: the catalog id is provisional, so it is not copied".into());
    }
    let (rlib, rcopy) = remote_for(cfg, it).ok_or("no archive copy to pull from")?;
    let rroot = super::scan::expand(&rlib.root);
    let src_dir = rroot.join(&rcopy.path);
    if !src_dir.is_dir()
        || std::fs::symlink_metadata(&src_dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true)
    {
        return Err(format!(
            "{}: not a folder in the archive (single files are not pulled)",
            rcopy.path
        ));
    }
    let local = cfg.local_library().ok_or("no local library")?;
    let lroot = super::scan::expand(&local.root);
    let want = local_rel(&rlib, &rcopy.path);
    if !safe_rel(&want) {
        return Err(format!("unsafe path {want}"));
    }
    // exFAT-safe names; a case-only clash with a different folder gets a suffix. If the
    // intended folder is already there, we stop (never overwrite).
    let (mut lrel, mut path_mapped) = sanitize_rel(&want);
    if !safe_rel(&lrel) {
        return Err(format!("unsafe path {lrel}"));
    }
    let dest = lroot.join(&lrel);
    if dest.exists() {
        return Err(format!(
            "{} already exists on the drive; not overwriting it",
            dest.display()
        ));
    }
    let parent_dir = dest.parent().unwrap_or(&lroot).to_path_buf();
    let leaf = dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| lrel.clone());
    let used = names_in(&parent_dir);
    if used.contains(&leaf.to_ascii_lowercase()) {
        let mut used = used;
        let leaf_s = unique_name(&mut used, &leaf);
        lrel = match dest.parent().and_then(|p| p.strip_prefix(&lroot).ok()) {
            Some(p) if !p.as_os_str().is_empty() => format!("{}/{leaf_s}", p.to_string_lossy()),
            _ => leaf_s,
        };
        path_mapped = true;
    }
    let dest = lroot.join(&lrel);
    if dest.exists() {
        return Err(format!(
            "{} already exists on the drive; not overwriting it",
            dest.display()
        ));
    }
    let mut pr = Progress {
        item_id: id.into(),
        title: it.title.clone(),
        phase: "listing".into(),
        ..Default::default()
    };
    progress(&pr);
    let mut srcs: Vec<Src> = vec![];
    walk(&src_dir, &src_dir, &mut srcs, 0);
    if srcs.is_empty() {
        return Err("the archive folder is empty or unreadable".into());
    }
    let total: u64 = srcs.iter().map(|s| s.size).sum();
    // Series art travels with the item (one small file shared by the series).
    let art = ix
        .series
        .iter()
        .find(|g| g.members.contains(&it.id) && !g.cover.is_empty() && g.library == rlib.id)
        .map(|g| g.cover.clone());
    let art_src = art
        .as_ref()
        .map(|r| {
            let orig = local_rel(&rlib, r);
            let (safe, _) = sanitize_rel(&orig);
            (rroot.join(r), orig, safe)
        })
        .filter(|(p, _, safe)| p.is_file() && safe_rel(safe));
    let (free, tot) = super::super::cache::disk_space(&l.dir_path())?;
    if free < total + floor_bytes(l, tot) {
        return Err(format!(
            "needs {} but only {} is free above the {} floor",
            human(total),
            human(free.saturating_sub(floor_bytes(l, tot))),
            human(floor_bytes(l, tot))
        ));
    }
    if tier == "temp" && total > (l.cap_gb * GIB) as u64 {
        return Err(format!(
            "{} is bigger than the {} cache cap",
            human(total),
            human((l.cap_gb * GIB) as u64)
        ));
    }
    let tsv = std::fs::read_to_string(src_dir.join("files.tsv"))
        .map(|t| files_tsv(&t))
        .unwrap_or_default();
    let stage = l.staging().join(id);
    if stage.exists() {
        let _ = std::fs::remove_dir_all(&stage);
    }
    let stage_item = stage.join("item");
    pr.files_total = srcs.len();
    pr.bytes_total = total;
    let mut recs: Vec<FileRec> = vec![];
    let mut from_tsv = 0usize;
    let fail = |stage: &Path, e: String| -> String {
        let _ = std::fs::remove_dir_all(stage);
        e
    };
    for s in &srcs {
        if cancel.load(Ordering::Relaxed) {
            return Err(fail(&stage, "cancelled".into()));
        }
        pr.phase = "copying".into();
        pr.file = s.rel.clone();
        progress(&pr);
        let expect = match tsv.get(&s.rel) {
            Some((sz, h)) => {
                if *sz != s.size {
                    return Err(fail(&stage, format!("{}: size {} differs from files.tsv ({sz}); the archive copy looks damaged", s.rel, s.size)));
                }
                from_tsv += 1;
                h.clone()
            }
            None => sha256_of(&s.abs).map_err(|e| fail(&stage, e))?,
        };
        let safe_inner = sanitize_rel(&s.rel).0;
        if !safe_rel(&safe_inner) && !safe_inner.is_empty() {
            return Err(fail(&stage, format!("unsafe path {safe_inner}")));
        }
        let dst = stage_item.join(&safe_inner);
        copy_file(&s.abs, &dst).map_err(|e| fail(&stage, e))?;
        pr.phase = "verifying".into();
        progress(&pr);
        let got_size = std::fs::metadata(&dst).map(|m| m.len()).unwrap_or(0);
        if got_size != s.size {
            return Err(fail(
                &stage,
                format!("{}: copied {got_size} bytes of {}", s.rel, s.size),
            ));
        }
        let got = sha256_of(&dst).map_err(|e| fail(&stage, e))?;
        if got != expect {
            return Err(fail(
                &stage,
                format!(
                    "{}: sha256 mismatch after copy (expected {expect}, got {got})",
                    s.rel
                ),
            ));
        }
        let orig = format!("{lrel}/{}", s.rel);
        let safe = format!("{lrel}/{safe_inner}");
        let mapped = safe != orig;
        if mapped {
            path_mapped = true;
        }
        recs.push(FileRec {
            rel: safe,
            src: if mapped { orig } else { String::new() },
            size: s.size,
            sha256: got,
        });
        pr.files_done += 1;
        pr.bytes_done += s.size;
        progress(&pr);
    }
    let mut shared: Vec<FileRec> = vec![];
    let mut art_stage: Option<(PathBuf, PathBuf)> = None;
    if let Some((asrc, orig, arel)) = art_src {
        let adst = lroot.join(&arel);
        if !adst.exists() {
            let stg = stage.join("art").join(&arel);
            let h = sha256_of(&asrc).map_err(|e| fail(&stage, e))?;
            copy_file(&asrc, &stg).map_err(|e| fail(&stage, e))?;
            if sha256_of(&stg).map_err(|e| fail(&stage, e))? != h {
                return Err(fail(&stage, format!("{arel}: sha256 mismatch after copy")));
            }
            let size = std::fs::metadata(&stg).map(|m| m.len()).unwrap_or(0);
            shared.push(FileRec {
                rel: arel.clone(),
                src: if arel != orig { orig } else { String::new() },
                size,
                sha256: h,
            });
            art_stage = Some((stg, adst));
        } else if let Ok(md) = std::fs::metadata(&adst) {
            if let Ok(h) = sha256_of(&adst) {
                shared.push(FileRec {
                    rel: arel.clone(),
                    src: if arel != orig { orig } else { String::new() },
                    size: md.len(),
                    sha256: h,
                });
            }
        }
    }
    pr.phase = "finishing".into();
    progress(&pr);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| fail(&stage, format!("{}: {e}", parent.display())))?;
    }
    std::fs::rename(&stage_item, &dest)
        .map_err(|e| fail(&stage, format!("moving into place: {e}")))?;
    if let Some((from, to)) = art_stage {
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::rename(from, to);
    }
    let _ = std::fs::remove_dir_all(&stage);
    let t = now();
    Ok(Entry {
        item_id: id.into(),
        title: it.title.clone(),
        tier: tier.into(),
        source_library: rlib.id.clone(),
        source_path: rcopy.path.clone(),
        local_library: local.id.clone(),
        local_path: lrel,
        bytes: total,
        files: recs,
        shared,
        pulled_at: t,
        verified_at: t,
        last_used: t,
        sha_from: if from_tsv == srcs.len() {
            "files.tsv".into()
        } else if from_tsv == 0 {
            "source".into()
        } else {
            "files.tsv+source".into()
        },
        path_mapped,
        ..Default::default()
    })
}

// ------------------------------------------------------------------------------- remove, evict

/// Delete a local copy's files (only those the manifest lists, only under `lroot`), then any
/// folders left empty. Series art is kept while another copy lists it. Returns bytes freed.
pub fn remove_entry(
    lroot: &Path,
    e: &Entry,
    others: &BTreeMap<String, Entry>,
) -> Result<u64, String> {
    let mut freed = 0u64;
    let drop_file = |rel: &str| -> Result<u64, String> {
        if !safe_rel(rel) {
            return Err(format!("refusing unsafe path {rel}"));
        }
        let p = lroot.join(rel);
        let sz = std::fs::symlink_metadata(&p).map(|m| m.len()).unwrap_or(0);
        match std::fs::remove_file(&p) {
            Ok(()) => {}
            Err(er) if er.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(er) => return Err(format!("{}: {er}", p.display())),
        }
        let mut d = p.parent();
        while let Some(dir) = d {
            if dir == lroot || !dir.starts_with(lroot) || std::fs::remove_dir(dir).is_err() {
                break;
            }
            d = dir.parent();
        }
        Ok(sz)
    };
    for f in &e.files {
        freed += drop_file(&f.rel)?;
    }
    let held: BTreeSet<&str> = others
        .values()
        .filter(|o| o.item_id != e.item_id)
        .flat_map(|o| o.shared.iter().map(|f| f.rel.as_str()))
        .collect();
    for f in &e.shared {
        if !held.contains(f.rel.as_str()) {
            freed += drop_file(&f.rel)?;
        }
    }
    Ok(freed)
}

/// Remove the oldest-used temporary copies until the temporary total fits the cap. Items in
/// `keep` (just pulled, or playing) are never chosen. Returns the removed ids.
pub fn evict(l: &Local, mf: &mut Manifest, keep: &[String]) -> Vec<String> {
    let cap = (l.cap_gb * GIB) as u64;
    let lroot = l.root();
    let mut gone = vec![];
    loop {
        let (_, used) = mf.tier_bytes("temp");
        if used <= cap {
            break;
        }
        let Some(victim) = mf
            .items
            .values()
            .filter(|e| e.tier == "temp" && !keep.contains(&e.item_id))
            .min_by_key(|e| e.last_used)
            .map(|e| e.item_id.clone())
        else {
            break;
        };
        let e = mf.items.get(&victim).cloned().unwrap();
        if remove_entry(&lroot, &e, &mf.items).is_err() {
            break;
        }
        mf.items.remove(&victim);
        gone.push(victim);
    }
    gone
}

// ------------------------------------------------------------------------------- index

/// Bring the index's local copies in line with the manifest and the drive: a manifest copy
/// whose folder exists is a copy of that item; a copy whose folder is gone is dropped (an item
/// that then has no copy at all leaves the index). Tier, size and last use come from the manifest.
pub fn sync_index(ix: &mut Index, cfg: &Config, mf: &Manifest) {
    let Some(local) = cfg.local_library() else {
        return;
    };
    let lroot = super::scan::expand(&local.root);
    if !cfg.local.available() {
        // The drive is not attached: keep what the last manifest knew, marked offline, so
        // the items stay in the library and come back when the drive does.
        for it in ix.items.iter_mut() {
            let mut have = false;
            for c in it.copies.iter_mut().filter(|c| c.library == local.id) {
                c.offline = true;
                have = true;
            }
            if let (false, Some(e)) = (have, mf.items.get(&it.id)) {
                it.copies.push(Copy {
                    library: local.id.clone(),
                    kind: "local".into(),
                    path: e.local_path.clone(),
                    tier: e.tier.clone(),
                    bytes: e.bytes,
                    last_used: e.last_used,
                    offline: true,
                });
            }
        }
        // Prefer an online copy as the item's description.
        for it in ix.items.iter_mut() {
            if let Some(c) = it.copies.iter().find(|c| !c.offline) {
                if c.library != it.library {
                    it.library = c.library.clone();
                    it.path = c.path.clone();
                }
            }
        }
        return;
    }
    for it in ix.items.iter_mut() {
        let man = mf.items.get(&it.id);
        let mut found = false;
        it.copies.retain_mut(|c| {
            if c.library != local.id {
                return true;
            }
            if !lroot.join(&c.path).exists() {
                return false;
            }
            found = true;
            if let Some(e) = man {
                c.tier = e.tier.clone();
                c.bytes = e.bytes;
                c.last_used = e.last_used;
            }
            c.offline = false;
            true
        });
        if let (false, Some(e)) = (found, man) {
            if lroot.join(&e.local_path).is_dir() {
                it.copies.push(Copy {
                    library: local.id.clone(),
                    kind: "local".into(),
                    path: e.local_path.clone(),
                    tier: e.tier.clone(),
                    bytes: e.bytes,
                    last_used: e.last_used,
                    offline: false,
                });
            }
        }
    }
    ix.items.retain(|i| !i.copies.is_empty());
    // An item whose first copy went away is described by what is left.
    for it in ix.items.iter_mut() {
        if let Some(c) = it.copies.first() {
            if c.library != it.library {
                it.library = c.library.clone();
                it.path = c.path.clone();
            }
        }
    }
}

/// Where a file of `it` is read from: the complete local copy when there is one, else the
/// archive. Returns (library id, path relative to that library's root).
pub fn locate(cfg: &Config, it: &Item, rel: &str) -> (String, String) {
    let order = |c: &&Copy| if c.kind == "local" { 0 } else { 1 };
    let mut cs: Vec<&Copy> = it.copies.iter().collect();
    cs.sort_by_key(order);
    for c in cs.into_iter().filter(|c| !c.offline) {
        let r = it.rel_in(c, rel);
        if c.kind == "local" {
            if let Some(l) = cfg.libraries().iter().find(|l| l.id == c.library) {
                let root = super::scan::expand(&l.root);
                if root.join(&r).is_file() {
                    return (c.library.clone(), r);
                }
                let (safe, changed) = sanitize_rel(&r);
                if changed && root.join(&safe).is_file() {
                    return (c.library.clone(), safe);
                }
            }
        } else {
            return (c.library.clone(), r);
        }
    }
    (it.library.clone(), rel.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tbase-local-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sha(b: &[u8]) -> String {
        crate::librarian::sha256_bytes(b)
    }

    /// An archive with one item that has a files.tsv, plus a config whose drive is `data`.
    fn setup(n: &str) -> (PathBuf, PathBuf, Config) {
        let base = tmpdir(n);
        let nas = base.join("nas");
        let item = nas.join("Spoken/Some Creator/Some Title (2001)");
        std::fs::create_dir_all(item.join("Extras")).unwrap();
        let a = vec![7u8; 5000];
        let b = vec![9u8; 3000];
        std::fs::write(item.join("01.mp3"), &a).unwrap();
        std::fs::write(item.join("02.mp3"), &b).unwrap();
        std::fs::write(item.join("cover.jpg"), b"jpg").unwrap();
        std::fs::write(item.join("Extras/chapters.tsv"), b"x").unwrap();
        std::fs::write(
            item.join("files.tsv"),
            format!(
                "01.mp3\t5000\t{}\taudio/mpeg\n02.mp3\t3000\t{}\taudio/mpeg\n",
                sha(&a),
                sha(&b)
            ),
        )
        .unwrap();
        std::fs::write(
            item.join("item.yaml"),
            "item_id: 11111111-2222-3333-4444-555555555555\ntitle: Some Title\nbytes: 8001\n",
        )
        .unwrap();
        let data = base.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let mut cfg = Config::default();
        cfg.library.push(Library {
            id: "nas".into(),
            name: "Spoken".into(),
            root: nas.display().to_string(),
            scan: vec!["Spoken".into()],
            ..Default::default()
        });
        cfg.local = Local {
            dir: data.display().to_string(),
            cap_gb: 1.0,
            floor_gb: 0.0,
            ..Default::default()
        };
        (base, data, cfg)
    }

    fn built(cfg: &Config) -> Index {
        let mut cache = super::super::scan::ProbeCache::default();
        super::super::scan::build(cfg, &mut cache, &|_| {})
    }

    #[test]
    fn drive_offline_keeps_items_and_they_come_back() {
        let (_base, data, cfg) = setup("offline");
        let ix = built(&cfg);
        let id = ix.items[0].id.clone();
        let e = pull_item(
            &cfg,
            &ix,
            &id,
            "pinned",
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
        let mut mf = Manifest::default();
        mf.items.insert(id.clone(), e);
        mf.save(&cfg.local.manifest_path()).unwrap();
        // Eject: the drive manager leaves its marker in the empty mount point.
        std::fs::write(data.join(".tbase-not-mounted"), b"").unwrap();
        assert!(!cfg.local.available());
        let mut off = built(&cfg);
        sync_index(&mut off, &cfg, &mf); // the SD-card copy of the manifest
        let it = off.item(&id).unwrap();
        let lc: Vec<_> = it.copies.iter().filter(|c| c.kind == "local").collect();
        assert_eq!(lc.len(), 1);
        assert!(lc[0].offline, "local copy kept, marked offline");
        assert_eq!(it.library, "nas", "described by the copy that is online");
        assert_eq!(
            it.availability(),
            "remote",
            "plays from the NAS while the drive is away"
        );
        let (lib, _) = locate(&cfg, it, &format!("{}/01.mp3", it.path));
        assert_eq!(lib, "nas", "an offline copy is never played");
        // Reattach: no rescan needed for the copy to come back online.
        std::fs::remove_file(data.join(".tbase-not-mounted")).unwrap();
        let mut on = built(&cfg);
        sync_index(&mut on, &cfg, &mf);
        let it = on.item(&id).unwrap();
        assert!(it.copies.iter().any(|c| c.kind == "local" && !c.offline));
        assert_eq!(it.availability(), "pinned");
        assert_eq!(
            locate(&cfg, it, &format!("{}/01.mp3", it.path)).0,
            "pi-spoken"
        );
    }

    #[test]
    fn files_tsv_rows() {
        let m = files_tsv(&format!(
            "a.mp3\t10\t{}\taudio/mpeg\nbad\tx\ty\n",
            "ab".repeat(32)
        ));
        assert_eq!(m.len(), 1);
        assert_eq!(m["a.mp3"].0, 10);
    }

    #[test]
    fn local_rel_drops_the_scan_folder() {
        let l = Library {
            scan: vec!["Spoken".into()],
            ..Default::default()
        };
        assert_eq!(local_rel(&l, "Spoken/A/B (1999)"), "A/B (1999)");
        assert_eq!(local_rel(&l, "Other/A"), "Other/A");
    }

    #[test]
    fn pull_verifies_places_and_removes() {
        let (base, data, cfg) = setup("pull");
        let ix = built(&cfg);
        assert_eq!(ix.items.len(), 1);
        let id = ix.items[0].id.clone();
        assert_eq!(ix.items[0].bytes, 8001);
        let plan0 = plan(
            &cfg,
            &ix,
            std::slice::from_ref(&id),
            "temp",
            &Manifest::default(),
        );
        assert_eq!(plan0.items[0].action, "copy");
        assert!(plan0.fits);
        let mut seen = vec![];
        let e = pull_item(&cfg, &ix, &id, "temp", &AtomicBool::new(false), &mut |p| {
            seen.push(p.phase.clone())
        })
        .unwrap();
        assert!(seen.contains(&"verifying".to_string()));
        assert_eq!(e.local_path, "Some Creator/Some Title (2001)");
        assert_eq!(e.sha_from, "files.tsv+source");
        assert_eq!(e.files.len(), 6); // 2 audio + cover + chapters.tsv + files.tsv + item.yaml
        let root = cfg.local.root();
        assert_eq!(
            std::fs::read(root.join("Some Creator/Some Title (2001)/01.mp3"))
                .unwrap()
                .len(),
            5000
        );
        assert!(!cfg.local.staging().join(&id).exists());
        let mut mf = Manifest::default();
        mf.items.insert(id.clone(), e.clone());
        mf.save(&cfg.local.manifest_path()).unwrap();
        // the index now shows two libraries, one identity
        let ix2 = built(&cfg);
        assert_eq!(ix2.items.len(), 1);
        assert_eq!(ix2.items[0].copies.len(), 2);
        let mut ix3 = built(&cfg);
        sync_index(&mut ix3, &cfg, &Manifest::load(&cfg.local.manifest_path()));
        assert_eq!(ix3.items[0].availability(), "temp");
        let (lib, rel) = locate(
            &cfg,
            &ix3.items[0],
            &format!("{}/01.mp3", ix3.items[0].path),
        );
        assert_eq!(lib, "pi-spoken");
        assert_eq!(rel, "Some Creator/Some Title (2001)/01.mp3");
        // pulling again is refused, not overwritten
        assert!(
            pull_item(&cfg, &ix, &id, "temp", &AtomicBool::new(false), &mut |_| {})
                .unwrap_err()
                .contains("already exists")
        );
        // removal deletes only what the manifest lists and tidies empty folders
        let freed = remove_entry(&root, &e, &mf.items).unwrap();
        assert!(freed >= 8001);
        assert!(!root.join("Some Creator").exists());
        // the archive is untouched
        assert!(base
            .join("nas/Spoken/Some Creator/Some Title (2001)/01.mp3")
            .is_file());
        let _ = (data, std::fs::remove_dir_all(&base));
    }

    #[test]
    fn a_damaged_copy_is_caught_and_leaves_nothing() {
        let (base, _data, cfg) = setup("bad");
        let item = base.join("nas/Spoken/Some Creator/Some Title (2001)");
        std::fs::write(item.join("02.mp3"), vec![1u8; 3000]).unwrap(); // same size, wrong content
        let ix = built(&cfg);
        let id = ix.items[0].id.clone();
        let err = pull_item(
            &cfg,
            &ix,
            &id,
            "pinned",
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.contains("sha256 mismatch"), "{err}");
        assert!(!cfg.local.root().join("Some Creator").exists());
        assert!(!cfg.local.staging().join(&id).exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_absent_drive_is_reported_not_created() {
        let (base, _data, mut cfg) = setup("absent");
        cfg.local.dir = base.join("nodrive").display().to_string();
        let ix = built(&cfg);
        assert_eq!(ix.items.len(), 1);
        let id = ix.items[0].id.clone();
        let st = status(&cfg.local, &Manifest::default());
        assert!(!st.available && st.why_not.contains("not mounted"));
        assert!(
            !plan(
                &cfg,
                &ix,
                std::slice::from_ref(&id),
                "pinned",
                &Manifest::default()
            )
            .available
        );
        assert!(pull_item(
            &cfg,
            &ix,
            &id,
            "pinned",
            &AtomicBool::new(false),
            &mut |_| {}
        )
        .is_err());
        assert!(!base.join("nodrive").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn eviction_takes_the_oldest_temp_copy_and_spares_pinned() {
        let (base, _data, mut cfg) = setup("evict");
        cfg.local.cap_gb = 100.0 / GIB * 1.0; // 100 bytes
        let root = cfg.local.root();
        let mut mf = Manifest::default();
        for (id, tier, used, rel) in [
            ("a", "temp", 10u64, "A/x"),
            ("b", "temp", 20, "B/x"),
            ("c", "pinned", 5, "C/x"),
        ] {
            std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
            std::fs::write(root.join(rel), vec![0u8; 80]).unwrap();
            mf.items.insert(
                id.into(),
                Entry {
                    item_id: id.into(),
                    tier: tier.into(),
                    bytes: 80,
                    last_used: used,
                    files: vec![FileRec {
                        rel: rel.into(),
                        size: 80,
                        sha256: String::new(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
        }
        let gone = evict(&cfg.local, &mut mf, &["b".into()]);
        assert_eq!(gone, vec!["a".to_string()]);
        assert!(
            root.join("B/x").exists() && root.join("C/x").exists() && !root.join("A/x").exists()
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn unsafe_paths_are_refused() {
        assert!(!safe_rel("../x"));
        assert!(!safe_rel("/etc/passwd"));
        assert!(safe_rel("A/B (1)/01.mp3"));
    }
    #[test]
    fn exfat_names_are_sanitized_and_kept_unique() {
        assert_eq!(sanitize_component("Lecture 8: Dune"), "Lecture 8_ Dune");
        assert_eq!(sanitize_component("a?.mp3"), "a_.mp3");
        assert_eq!(sanitize_component("ends."), "ends");
        assert_eq!(sanitize_rel("A:B/c*|d.mp3").0, "A_B/c__d.mp3");
        let (p, ch) = sanitize_rel("Isaac Asimov/Foundation and Empire (1952)");
        assert!(!ch && p.contains("Asimov"));
        let mut used = BTreeSet::from(["foo".into()]);
        assert_eq!(unique_name(&mut used, "Foo"), "Foo_2");
        assert_eq!(unique_name(&mut used, "bar"), "bar");
    }
}
