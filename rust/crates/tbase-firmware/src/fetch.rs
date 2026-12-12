// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Getting images: the latest successful CI build of a board's source repository (through
//! the GitHub CLI, `gh`, signed in to an account that can read it), or a local file.
//! Every image is checked before it is stored; refused images are not kept.

use std::path::Path;
use std::process::Command;

use crate::config::{Board, Config, Source};
use crate::sha256;
use crate::store::{self, Image, Manifest};

fn gh(args: &[&str]) -> Result<String, String> {
    let o = Command::new("gh").args(args).output().map_err(|e| {
        format!("gh is not available here ({e}); fetch on a machine with gh and import the file")
    })?;
    if !o.status.success() {
        return Err(format!(
            "gh {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&o.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).to_string())
}

/// `version = "X.Y.Z"`: the first one in a Cargo.toml (the workspace's).
pub fn version_in_cargo_toml(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let l = l.trim();
        let rest = l
            .strip_prefix("version")?
            .trim_start()
            .strip_prefix('=')?
            .trim();
        let v = rest.trim_matches('"');
        crate::version::Version::parse(v).map(|v| v.to_string())
    })
}

/// SHA256SUMS line for `file`.
pub fn sum_for(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (h, f) = (it.next()?, it.next()?);
        (f.trim_start_matches('*') == file).then(|| h.to_lowercase())
    })
}

/// Latest successful run of the board's CI workflow on its branch: (run id, commit).
pub fn latest_run(src: &Source) -> Result<(String, String), String> {
    let out = gh(&[
        "run",
        "list",
        "-R",
        &src.repo,
        "--branch",
        &src.branch,
        "--workflow",
        &src.workflow,
        "--status",
        "success",
        "--limit",
        "1",
        "--json",
        "databaseId,headSha",
        "--jq",
        ".[0] | \"\\(.databaseId) \\(.headSha)\"",
    ])?;
    let mut it = out.split_whitespace();
    match (it.next(), it.next()) {
        (Some(id), Some(sha)) if id.chars().all(|c| c.is_ascii_digit()) => {
            Ok((id.to_string(), sha.to_string()))
        }
        _ => Err(format!(
            "no successful {} run on {} {}",
            src.workflow, src.repo, src.branch
        )),
    }
}

/// Download the board's CI artifact, verify its SHA256SUMS, read the version at that
/// commit, check the image, and store it as `<prefix><version>-g<commit7>.uf2`.
pub fn fetch_ci(cfg: &Config, images: &Path, board: &Board) -> Result<Image, String> {
    let src = board
        .source
        .clone()
        .ok_or_else(|| format!("{} has no [board.source]", board.label))?;
    let (run, sha) = latest_run(&src)?;
    let tmp = images.join(format!(".fetch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let res = (|| {
        let t = tmp.to_string_lossy().to_string();
        gh(&[
            "run",
            "download",
            &run,
            "-R",
            &src.repo,
            "-n",
            &src.artifact,
            "-D",
            &t,
        ])?;
        let bytes = std::fs::read(tmp.join(&src.file))
            .map_err(|_| format!("artifact {} has no {}", src.artifact, src.file))?;
        if let Ok(sums) = std::fs::read_to_string(tmp.join("SHA256SUMS")) {
            let want = sum_for(&sums, &src.file)
                .ok_or_else(|| format!("SHA256SUMS does not list {}", src.file))?;
            if want != sha256::hex(&bytes) {
                return Err(format!(
                    "{} does not match its SHA256SUMS; not stored",
                    src.file
                ));
            }
        }
        let vf = gh(&[
            "api",
            "-H",
            "Accept: application/vnd.github.raw",
            &format!("repos/{}/contents/{}?ref={sha}", src.repo, src.version_file),
        ])?;
        let version = version_in_cargo_toml(&vf).ok_or_else(|| {
            format!(
                "no version in {} at {}",
                src.version_file,
                &sha[..7.min(sha.len())]
            )
        })?;
        let name = format!(
            "{}{version}-g{}.uf2",
            src.image_prefix,
            &sha[..7.min(sha.len())]
        );
        store::add_image(
            cfg,
            images,
            board,
            &name,
            &bytes,
            Manifest {
                version,
                commit: sha.clone(),
                source: format!("ci:{}@{run}", src.repo),
                ..Default::default()
            },
        )
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

/// Store a local image file. `version`/`commit` override what the name says.
pub fn import_file(
    cfg: &Config,
    images: &Path,
    board: &Board,
    file: &Path,
    version: Option<&str>,
    commit: Option<&str>,
) -> Result<Image, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let orig = file
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let v = version
        .map(str::to_string)
        .or_else(|| store::version_from_name(&orig))
        .unwrap_or_default();
    let prefix = board
        .source
        .as_ref()
        .map(|s| s.image_prefix.clone())
        .unwrap_or_else(|| "fw-".into());
    let name = match (v.is_empty(), commit) {
        (false, Some(c)) => format!("{prefix}{v}-g{}.uf2", &c[..7.min(c.len())]),
        (false, None) if store::version_from_name(&orig).as_deref() == Some(v.as_str()) => {
            orig.clone()
        }
        (false, None) => format!("{prefix}{v}.uf2"),
        (true, _) => orig.clone(),
    };
    store::add_image(
        cfg,
        images,
        board,
        &name,
        &bytes,
        Manifest {
            version: v,
            commit: commit.unwrap_or("").into(),
            source: format!("file:{orig}"),
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_sums() {
        assert_eq!(
            version_in_cargo_toml("[workspace.package]\nversion = \"0.8.0\"\n").as_deref(),
            Some("0.8.0")
        );
        assert_eq!(version_in_cargo_toml("name = \"x\"\n"), None);
        let s = "abc123  xiao-sense-fw.uf2\ndef  xiao-sense-fw.elf\n";
        assert_eq!(sum_for(s, "xiao-sense-fw.uf2").as_deref(), Some("abc123"));
        assert_eq!(sum_for(s, "nope.uf2"), None);
    }
}
