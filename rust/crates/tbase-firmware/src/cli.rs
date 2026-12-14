// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Command line shared by `tbase-fw` (stand-alone, e.g. on ZPOD). Talks to the hardware
//! directly; on a Trillium Base use `tbasectl firmware`, which goes through the service so
//! the console sees the update.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::config::{Config, Paths};
use crate::flash::{self, Env};
use crate::{fetch, store, uf2, AlsaSeqLink};

pub const USAGE: &str = "usage: tbase-fw [--config BOARDS.toml] [--dir DIR] [--json] COMMAND
  list                                   connected boards: installed vs latest, flashable or not
  images | backups                       stored images / backups
  fetch [--board ID]                     latest CI build of the board's repo (needs gh)
  fetch --file F.uf2 [--version X.Y.Z] [--commit SHA] [--board ID]   store a local image
  inspect FILE.uf2 [--board ID]          check an image (read-only)
  flash [IMAGE|latest] [--port P] [--allow-downgrade] [--dry-run | --yes]
  restore [BACKUP] [--port P] [--dry-run | --yes]
Without --yes, flash and restore only print the plan. Nothing is written without --yes.";

pub struct Opts {
    pub json: bool,
    pub yes: bool,
    pub dry_run: bool,
    pub allow_downgrade: bool,
    pub port: String,
    pub board: Option<String>,
    pub file: Option<String>,
    pub version: Option<String>,
    pub commit: Option<String>,
    pub config: Option<PathBuf>,
    pub dir: Option<PathBuf>,
    pub args: Vec<String>,
}

pub fn parse(argv: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        json: false,
        yes: false,
        dry_run: false,
        allow_downgrade: false,
        port: String::new(),
        board: None,
        file: None,
        version: None,
        commit: None,
        config: None,
        dir: None,
        args: vec![],
    };
    let mut it = argv.iter();
    while let Some(a) = it.next() {
        let mut val = |n: &str| it.next().cloned().ok_or(format!("{n} needs a value"));
        match a.as_str() {
            "--json" => o.json = true,
            "--yes" | "-y" => o.yes = true,
            "--dry-run" | "-n" => o.dry_run = true,
            "--allow-downgrade" => o.allow_downgrade = true,
            "--port" => o.port = val(a)?,
            "--board" => o.board = Some(val(a)?),
            "--file" => o.file = Some(val(a)?),
            "--version" => o.version = Some(val(a)?),
            "--commit" => o.commit = Some(val(a)?),
            "--config" => o.config = Some(PathBuf::from(val(a)?)),
            "--dir" => o.dir = Some(PathBuf::from(val(a)?)),
            "-h" | "--help" => return Err(USAGE.into()),
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{USAGE}")),
            s => o.args.push(s.to_string()),
        }
    }
    Ok(o)
}

/// Picks IMAGE: a path, a stored name, or "latest" (newest valid image for a flashable board).
pub fn resolve_image(cfg: &Config, paths: &Paths, sel: &str) -> Result<PathBuf, String> {
    let imgs = store::images(cfg, &paths.images);
    if sel.is_empty() || sel == "latest" {
        let b = cfg
            .boards
            .iter()
            .find(|b| b.not_flashable().is_none())
            .ok_or("no flashable board in the config")?;
        return store::latest(&imgs, &b.id)
            .map(|i| i.path.clone())
            .ok_or_else(|| "no stored image yet: run fetch first".into());
    }
    let p = Path::new(sel);
    if p.exists() {
        return Ok(p.to_path_buf());
    }
    imgs.iter()
        .find(|i| i.name == sel)
        .map(|i| i.path.clone())
        .ok_or_else(|| format!("no image {sel}"))
}

fn print(json: bool, v: serde_json::Value, text: impl FnOnce() -> String) {
    if json {
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
    } else {
        println!("{}", text());
    }
}

pub fn plan_text(p: &flash::Plan) -> String {
    let mut s = format!(
        "{} on USB {} ({}): {} → {} [{}]\n",
        p.label,
        p.port,
        p.mode,
        p.installed.as_deref().unwrap_or("?"),
        p.image_version.as_deref().unwrap_or("?"),
        p.status.summary()
    );
    s += &format!("image {} sha256 {}\n", p.image, p.sha256);
    for (i, st) in p.steps.iter().enumerate() {
        s += &format!("  {}. {st}\n", i + 1);
    }
    for w in &p.warnings {
        s += &format!("  note: {w}\n");
    }
    s
}

pub fn found_text(f: &flash::Found) -> String {
    let fl = if f.flashable {
        "flashable".to_string()
    } else {
        format!("not flashable: {}", f.reason.as_deref().unwrap_or(""))
    };
    format!(
        "{}  USB {} {} \"{}\" ({}) {}\n  installed {} · latest {} · {}\n  {}{}",
        f.label,
        f.port,
        f.usb_id,
        f.product,
        f.manufacturer,
        f.serial,
        f.installed.as_deref().unwrap_or("?"),
        f.latest.as_deref().unwrap_or("none fetched"),
        f.status.summary(),
        fl,
        if f.mode == "running" && f.flashable && !f.can_enter_bootloader {
            format!("\n  {}", f.manual_bootloader)
        } else if f.mode == "bootloader" {
            "\n  in its UF2 bootloader".into()
        } else {
            String::new()
        },
    )
}

pub fn run(argv: &[String]) -> Result<(), String> {
    let o = parse(argv)?;
    let cfg = Config::load(o.config.as_deref())?;
    let paths = o
        .dir
        .as_deref()
        .map(Paths::under)
        .unwrap_or_else(|| Paths::xdg("trillium"));
    let link = AlsaSeqLink;
    let env = Env::new(&cfg, &paths, &link);
    let board = |id: &Option<String>| -> Result<&crate::Board, String> {
        match id {
            Some(i) => cfg.board(i).ok_or(format!("no board {i}")),
            None => cfg
                .boards
                .iter()
                .find(|b| b.not_flashable().is_none())
                .ok_or("no flashable board in the config".into()),
        }
    };
    let cmd = o.args.first().map(String::as_str).unwrap_or("list");
    let arg1 = o.args.get(1).cloned().unwrap_or_default();
    match cmd {
        "list" => {
            let imgs = store::images(&cfg, &paths.images);
            let f = flash::scan(&env, &imgs);
            print(o.json, json!({ "boards": f }), || {
                if f.is_empty() {
                    "no allow-listed board on USB".into()
                } else {
                    f.iter().map(found_text).collect::<Vec<_>>().join("\n")
                }
            });
        }
        "images" => {
            let v = store::images(&cfg, &paths.images);
            print(o.json, json!(v), || {
                v.iter()
                    .map(|i| {
                        format!(
                            "{}  {}  {}",
                            i.name,
                            i.version.as_deref().unwrap_or("?"),
                            if i.report.ok {
                                "valid".into()
                            } else {
                                format!("refused: {}", i.report.problem.as_deref().unwrap_or(""))
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        "backups" => {
            let v = store::backups(&cfg, &paths.backups);
            print(o.json, json!(v), || {
                v.iter()
                    .map(|b| {
                        format!(
                            "{}  was {}  {}",
                            b.id,
                            if b.meta.version.is_empty() {
                                "?"
                            } else {
                                &b.meta.version
                            },
                            if b.restorable {
                                "restorable"
                            } else {
                                "not restorable"
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        "fetch" => {
            let b = board(&o.board)?;
            let i = match &o.file {
                Some(f) => fetch::import_file(
                    &cfg,
                    &paths.images,
                    b,
                    Path::new(f),
                    o.version.as_deref(),
                    o.commit.as_deref(),
                )?,
                None => fetch::fetch_ci(&cfg, &paths.images, b)?,
            };
            print(o.json, json!(i), || {
                format!(
                    "stored {} (version {}, sha256 {})",
                    i.name,
                    i.version.as_deref().unwrap_or("?"),
                    i.report.sha256
                )
            });
        }
        "inspect" => {
            let b = board(&o.board)?;
            let bytes = std::fs::read(&arg1).map_err(|e| format!("{arg1}: {e}"))?;
            let r = uf2::check(&b.uf2.clone().unwrap_or_default(), &bytes);
            print(o.json, json!(r), || {
                if r.ok {
                    format!(
                        "OK application-only: 0x{:08X}..0x{:08X} ({} blocks, {} bytes) sha256 {}",
                        r.start, r.end, r.blocks, r.payload, r.sha256
                    )
                } else {
                    format!("refused: {}", r.problem.clone().unwrap_or_default())
                }
            });
            if !r.ok {
                std::process::exit(1);
            }
        }
        "flash" | "restore" => {
            let p = if cmd == "flash" {
                let img = resolve_image(&cfg, &paths, &arg1)?;
                flash::plan(&env, &o.port, &img, o.version.as_deref(), o.allow_downgrade)?
            } else {
                flash::plan_restore(&env, &o.port, &arg1)?
            };
            if o.dry_run || !o.yes {
                print(o.json, json!({ "plan": p, "written": false }), || {
                    format!(
                        "{}dry run: nothing written{}",
                        plan_text(&p),
                        if o.dry_run {
                            ""
                        } else {
                            " (add --yes to write the board's flash)"
                        }
                    )
                });
                return Ok(());
            }
            let json = o.json;
            let out = flash::flash(&env, &p, &p.confirm_code.clone(), &mut |step, msg| {
                if !json {
                    eprintln!("[{step}] {msg}")
                }
            })?;
            print(o.json, json!(out), || {
                format!(
                    "{} ({} → {})",
                    if out.ok {
                        "done"
                    } else {
                        "finished with problems"
                    },
                    out.before.as_deref().unwrap_or("?"),
                    out.after.as_deref().unwrap_or("?")
                )
            });
            if !out.ok {
                std::process::exit(2);
            }
        }
        other => return Err(format!("unknown command {other}\n{USAGE}")),
    }
    Ok(())
}
