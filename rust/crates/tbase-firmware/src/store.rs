// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Images kept on this machine (with a small manifest each) and backups of what was on a
//! board before it was written.
//!
//! Images: `<images>/<name>.uf2` + `<images>/<name>.json` (version, board, sha256, commit,
//! source); a file without a manifest takes its version from a `-X.Y.Z.uf2` name.
//! Backups: `<backups>/<stamp>-<board>/` with CURRENT.UF2 (full read-back), INFO_UF2.TXT,
//! app-only.uf2 (what a restore writes) and backup.json.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Board, Config};
use crate::uf2;
use crate::version::Version;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Manifest {
    pub version: String,
    pub board: String,
    pub sha256: String,
    pub commit: String,
    /// "ci:<repo>@<run id>", "release:<tag>", "file:<original name>", "upload".
    pub source: String,
    /// Unix seconds.
    pub added: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Image {
    pub name: String,
    pub path: PathBuf,
    pub version: Option<String>,
    pub board: Option<String>,
    pub manifest: Option<Manifest>,
    pub report: uf2::Report,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Letters, digits, `-_.+`, ending in .uf2, no leading dot, no path.
pub fn safe_name(name: &str) -> Result<String, String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let ok = base.ends_with(".uf2")
        && base.len() > 4
        && base.len() <= 96
        && !base.starts_with('.')
        && base
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
    ok.then(|| base.to_string()).ok_or_else(|| {
        format!("{name:?}: image names use letters, digits, - _ . + and end in .uf2")
    })
}

/// "xiao-sense-fw-0.8.0.uf2" or "xiao-sense-fw-0.8.0-gbc654ee.uf2" → 0.8.0.
pub fn version_from_name(name: &str) -> Option<String> {
    let stem = name.rsplit('/').next()?.strip_suffix(".uf2")?;
    stem.split(['-', '_', '+'])
        .rev()
        .find_map(Version::parse)
        .map(|v| v.to_string())
}

fn board_for<'a>(cfg: &'a Config, m: Option<&Manifest>) -> Option<&'a Board> {
    match m.map(|m| m.board.as_str()).filter(|b| !b.is_empty()) {
        Some(id) => cfg.board(id),
        None => cfg.boards.iter().find(|b| b.flashable && b.uf2.is_some()),
    }
}

pub fn load_image(cfg: &Config, path: &Path) -> Result<Image, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let manifest: Option<Manifest> = std::fs::read_to_string(path.with_extension("json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let board = board_for(cfg, manifest.as_ref());
    let profile = board.and_then(|b| b.uf2.clone()).unwrap_or_default();
    let report = uf2::check(&profile, &bytes);
    let version = manifest
        .as_ref()
        .map(|m| m.version.clone())
        .filter(|v| Version::parse(v).is_some())
        .or_else(|| version_from_name(&name));
    Ok(Image {
        name,
        path: path.to_path_buf(),
        version,
        board: board.map(|b| b.id.clone()),
        manifest,
        report,
    })
}

/// Every stored image, newest version first.
pub fn images(cfg: &Config, dir: &Path) -> Vec<Image> {
    let mut v: Vec<Image> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("uf2"))
        .filter_map(|p| load_image(cfg, &p).ok())
        .collect();
    v.sort_by(|a, b| {
        let k = |i: &Image| {
            (
                i.version.as_deref().and_then(Version::parse),
                i.manifest.as_ref().map(|m| m.added).unwrap_or(0),
            )
        };
        k(b).cmp(&k(a)).then(a.name.cmp(&b.name))
    });
    v
}

/// Newest valid image for a board.
pub fn latest<'a>(imgs: &'a [Image], board: &str) -> Option<&'a Image> {
    imgs.iter()
        .find(|i| i.report.ok && i.board.as_deref() == Some(board) && i.version.is_some())
}

/// Check and store an image (bytes from a file, an upload or a CI artifact). Refused images
/// are not kept.
pub fn add_image(
    cfg: &Config,
    dir: &Path,
    board: &Board,
    name: &str,
    bytes: &[u8],
    mut m: Manifest,
) -> Result<Image, String> {
    let name = safe_name(name)?;
    let profile = board
        .uf2
        .clone()
        .ok_or_else(|| format!("{} has no UF2 profile", board.label))?;
    let r = uf2::check(&profile, bytes);
    if !r.ok {
        return Err(format!("image refused: {}", r.problem.unwrap_or_default()));
    }
    if m.version.is_empty() {
        m.version = version_from_name(&name).unwrap_or_default();
    }
    if !m.version.is_empty() && Version::parse(&m.version).is_none() {
        return Err(format!("version {:?} is not X.Y.Z", m.version));
    }
    m.board = board.id.clone();
    m.sha256 = r.sha256.clone();
    if m.added == 0 {
        m.added = now();
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(&name);
    let tmp = dir.join(format!(".{name}.part"));
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    std::fs::write(
        path.with_extension("json"),
        serde_json::to_vec_pretty(&m).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    load_image(cfg, &path)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct BackupMeta {
    pub board: String,
    pub port: String,
    pub serial: String,
    /// Firmware the board reported before it was written ("" if unknown).
    pub version: String,
    pub bootloader: String,
    pub taken: u64,
    /// What was written after this backup.
    pub replaced_by: String,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Backup {
    pub id: String,
    pub dir: PathBuf,
    pub meta: BackupMeta,
    /// app-only.uf2 present and valid for its board: it can be restored.
    pub restorable: bool,
    pub problem: Option<String>,
}

pub fn backups(cfg: &Config, dir: &Path) -> Vec<Backup> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let d = e.path();
        if !d.is_dir() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let meta: BackupMeta = std::fs::read_to_string(d.join("backup.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let profile = cfg
            .board(&meta.board)
            .and_then(|b| b.uf2.clone())
            .unwrap_or_default();
        let check = std::fs::read(d.join("app-only.uf2")).map(|b| uf2::check(&profile, &b));
        let (restorable, problem) = match check {
            Ok(r) if r.ok => (true, None),
            Ok(r) => (false, r.problem),
            Err(_) => (false, Some("no app-only.uf2".into())),
        };
        v.push(Backup {
            id,
            dir: d,
            meta,
            restorable,
            problem,
        });
    }
    v.sort_by(|a, b| b.meta.taken.cmp(&a.meta.taken).then(b.id.cmp(&a.id)));
    v
}

/// Save a read-back before anything is written. Never overwrites an existing backup.
pub fn save_backup(
    dir: &Path,
    profile: &uf2::Profile,
    current: &[u8],
    info_txt: &[u8],
    meta: &BackupMeta,
) -> Result<Backup, String> {
    let app = uf2::app_only(profile, current)
        .map_err(|e| format!("backup has no restorable application: {e}"))?;
    let stamp = stamp(meta.taken);
    let board: String = meta
        .board
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let mut d = dir.join(format!("{stamp}-{board}"));
    let mut n = 2;
    while d.exists() {
        d = dir.join(format!("{stamp}-{board}-{n}"));
        n += 1;
    }
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    std::fs::write(d.join("CURRENT.UF2"), current).map_err(|e| e.to_string())?;
    std::fs::write(d.join("INFO_UF2.TXT"), info_txt).map_err(|e| e.to_string())?;
    std::fs::write(d.join("app-only.uf2"), &app).map_err(|e| e.to_string())?;
    std::fs::write(
        d.join("backup.json"),
        serde_json::to_vec_pretty(meta).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    Ok(Backup {
        id: d.file_name().unwrap().to_string_lossy().to_string(),
        dir: d,
        meta: meta.clone(),
        restorable: true,
        problem: None,
    })
}

pub fn set_replaced_by(b: &Backup, what: &str) {
    let mut m = b.meta.clone();
    m.replaced_by = what.into();
    let _ = std::fs::write(
        b.dir.join("backup.json"),
        serde_json::to_vec_pretty(&m).unwrap(),
    );
}

/// "20261201-181513" (UTC) from Unix seconds, without a time crate.
pub fn stamp(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Civil-from-days (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_versions_and_stamps() {
        assert_eq!(
            version_from_name("xiao-sense-fw-0.8.0.uf2").as_deref(),
            Some("0.8.0")
        );
        assert_eq!(
            version_from_name("xiao-sense-fw-0.8.0-gbc654ee.uf2").as_deref(),
            Some("0.8.0")
        );
        assert_eq!(version_from_name("xiao-sense-fw.uf2"), None);
        assert!(safe_name("../x.uf2").is_ok_and(|n| n == "x.uf2"));
        assert!(
            safe_name(".x.uf2").is_err()
                && safe_name("x.bin").is_err()
                && safe_name("a b.uf2").is_err()
        );
        assert_eq!(stamp(1_796_092_824), "20261201-024024");
    }

    #[test]
    fn store_backup_and_images_roundtrip() {
        let cfg = Config::load(None).unwrap();
        let b = cfg.board("trillium-xiao-sense").unwrap();
        let p = b.uf2.clone().unwrap();
        let root = std::env::temp_dir().join(format!("tbase-fw-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let img = crate::uf2::tests::image(&p, &[0x27100]);
        let i = add_image(
            &cfg,
            &root,
            b,
            "xiao-sense-fw-0.9.0-gabc1234.uf2",
            &img,
            Manifest {
                commit: "abc1234".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(i.version.as_deref(), Some("0.9.0"));
        assert!(add_image(&cfg, &root, b, "bad.uf2", b"nope", Manifest::default()).is_err());
        assert!(!root.join("bad.uf2").exists());
        let all = images(&cfg, &root);
        assert_eq!(
            latest(&all, "trillium-xiao-sense").unwrap().name,
            "xiao-sense-fw-0.9.0-gabc1234.uf2"
        );
        let meta = BackupMeta {
            board: b.id.clone(),
            version: "0.8.0".into(),
            taken: 1_796_092_824,
            ..Default::default()
        };
        let bk = save_backup(&root.join("backups"), &p, &img, b"Board-ID: x\n", &meta).unwrap();
        let bk2 = save_backup(&root.join("backups"), &p, &img, b"", &meta).unwrap();
        assert_ne!(bk.dir, bk2.dir);
        let list = backups(&cfg, &root.join("backups"));
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|b| b.restorable));
        let _ = std::fs::remove_dir_all(&root);
    }
}
