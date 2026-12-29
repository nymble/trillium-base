// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Firmware page and `tbasectl firmware`: a thin front end over the portable
//! `tbase-firmware` crate (board allow-list, image checks, backup, flash, restore, verify).
//!
//! Paths: images in `<data>/firmware/`, backups in `<data>/firmware/backups/`, private
//! mount points in `$XDG_RUNTIME_DIR/trillium-base-firmware/`. The allow-list is the crate's
//! `boards.toml` unless `<config>/firmware-boards.toml` exists. A write runs as one
//! background job at a time; the console polls `/firmware/job` for its progress.
//!
//! The older Devices-card endpoints (`GET /firmware`, `/firmware/check`, `/firmware/update`)
//! are kept and go through the same checks.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::{json, Value};
use tbase_firmware::{self as fw, store, Config, DeviceLink, Hello, Paths};

use crate::devices::Manager;
use crate::state::App;
use tbase_core::netpolicy::Feature;

pub const RELEASES_API: &str = "https://api.github.com/repos/nymble/trillium/releases/latest";

pub fn dir(data: &Path) -> PathBuf {
    data.join("firmware")
}

pub fn paths(data: &Path) -> Paths {
    let mut p = Paths::under(&dir(data));
    p.runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir(data))
        .join("trillium-base-firmware");
    p
}

pub fn config_path(config: &Path) -> PathBuf {
    config.join("firmware-boards.toml")
}

/// The allow-list, plus `xiao_uf2.py` as a second check when it is installed next to the images.
pub fn config(app_config: &Path, data: &Path) -> Result<Config, String> {
    let mut c = Config::load(Some(&config_path(app_config)))?;
    if c.crosscheck.is_none() {
        let tool = dir(data).join("xiao_uf2.py");
        if tool.exists() {
            c.crosscheck = Some(tool.to_string_lossy().to_string());
        }
    }
    Ok(c)
}

/// HELLO from the device manager's cache (cheap, refreshed every few seconds), or a live
/// query (`live`) when an update must see the board's current answer.
pub struct ManagerLink<'a> {
    pub dm: &'a Manager,
    pub live: bool,
}

impl DeviceLink for ManagerLink<'_> {
    fn hello(&self, dev: &fw::usb::UsbDevice, cable: u8) -> Option<Hello> {
        if self.live {
            return fw::AlsaSeqLink.hello(dev, cable);
        }
        let (_, h) = self.dm.by_usb_path(&dev.port)?;
        let h = h?;
        Some(Hello {
            protocol: h.version,
            firmware: h.firmware,
            variant: h.variant,
            caps: h.caps,
            params: h.params,
            uptime_s: h.uptime_s,
            boot_id: h.boot_id,
        })
    }
    fn enter_bootloader(&self, dev: &fw::usb::UsbDevice, cable: u8) -> Result<(), String> {
        match self.dm.by_usb_path(&dev.port) {
            Some((key, _)) => self.dm.enter_bootloader(&key),
            None => fw::AlsaSeqLink.enter_bootloader(dev, cable),
        }
    }
}

/// Latest published release, from a cached copy (refreshed on request; public, no sign-in).
/// The refresh reaches GitHub only when the network policy allows the firmware release check.
pub fn latest(app: &App, refresh: bool) -> Value {
    let data = app.paths.data.as_path();
    let cache = dir(data).join("latest.json");
    if refresh {
        let _ = std::fs::create_dir_all(dir(data));
        let out =
            crate::net::curl(&app.settings(), Feature::FirmwareRelease, false).map(|mut c| {
                c.args([
                    "-fsSL",
                    "--max-time",
                    "10",
                    "-H",
                    "Accept: application/vnd.github+json",
                    RELEASES_API,
                ])
                .output()
            });
        if let Ok(Ok(o)) = out {
            if o.status.success() {
                if let Ok(j) = serde_json::from_slice::<Value>(&o.stdout) {
                    let asset = j["assets"].as_array().and_then(|a| {
                        a.iter()
                            .find(|x| {
                                x["name"].as_str().is_some_and(|n| {
                                    n.starts_with("xiao-sense-fw-") && n.ends_with(".uf2")
                                })
                            })
                            .cloned()
                    });
                    let slim = json!({
                        "tag": j["tag_name"], "published": j["published_at"], "url": j["html_url"],
                        "asset": asset.as_ref().map(|a| json!({ "name": a["name"], "size": a["size"], "download": a["browser_download_url"] })),
                        "checked": crate::timefmt::now_secs(),
                    });
                    let _ = std::fs::write(&cache, serde_json::to_vec_pretty(&slim).unwrap());
                }
            }
        }
    }
    std::fs::read_to_string(&cache)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

// ------------------------------------------------------------------ jobs

#[derive(Clone, Debug, Serialize, Default)]
pub struct Job {
    pub id: u64,
    pub kind: String,
    pub running: bool,
    pub started: i64,
    pub finished: i64,
    pub plan: Option<fw::Plan>,
    pub step: String,
    pub log: Vec<(i64, String, String)>,
    pub outcome: Option<fw::Outcome>,
    pub error: Option<String>,
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);

pub fn job() -> Value {
    json!(JOB.lock().unwrap().clone())
}

fn job_running() -> bool {
    JOB.lock().unwrap().as_ref().is_some_and(|j| j.running)
}

/// Whether a firmware update or restore is writing a board's flash now.
pub(crate) fn job_is_running() -> bool {
    job_running()
}
// ------------------------------------------------------------------ views

/// Everything the Firmware page shows. Reads only (HELLO comes from the manager's cache).
pub fn boards(app: &App) -> Result<Value, String> {
    let cfg = config(&app.paths.config, &app.paths.data)?;
    let p = paths(&app.paths.data);
    let link = ManagerLink {
        dm: &app.devmgr,
        live: false,
    };
    let env = fw::Env::new(&cfg, &p, &link);
    let imgs = store::images(&cfg, &p.images);
    let found = fw::scan(&env, &imgs);
    let allow: Vec<Value> = cfg.boards.iter().map(|b| json!({ "id": b.id, "label": b.label, "flashable": b.not_flashable().is_none(), "reason": b.not_flashable(), "usb_ids": b.app_usb_ids, "bootloader_usb_ids": b.bootloader_usb_ids, "board_id": b.uf2.as_ref().map(|u| u.board_id.clone()), "source": b.source.as_ref().map(|s| format!("{} {} ({})", s.repo, s.branch, s.workflow)), "note": b.note })).collect();
    Ok(json!({
        "boards": found,
        "allow_list": allow,
        "config": { "path": config_path(&app.paths.config), "custom": config_path(&app.paths.config).exists(), "crosscheck": cfg.crosscheck },
        "images": imgs,
        "backups": store::backups(&cfg, &p.backups),
        "release": latest(app, false),
        "gh": Command::new("gh").arg("--version").output().map(|o| o.status.success()).unwrap_or(false),
        "job": JOB.lock().unwrap().clone(),
    }))
}

/// Store a CI build (needs gh on the Base) or the latest published release (curl, public).
pub fn fetch(app: &App, source: &str) -> Result<Value, String> {
    let cfg = config(&app.paths.config, &app.paths.data)?;
    let p = paths(&app.paths.data);
    let b = cfg
        .boards
        .iter()
        .find(|b| b.not_flashable().is_none())
        .ok_or("no flashable board in the allow-list")?;
    let img = match source {
        "ci" | "" => {
            // A CI build comes from GitHub through `gh`: the same switch as the release check.
            app.settings().net_allows(Feature::FirmwareRelease)?;
            fw::fetch::fetch_ci(&cfg, &p.images, b)?
        }
        "release" => {
            app.settings().net_allows(Feature::FirmwareRelease)?;
            let rel = latest(app, true);
            let url = rel["asset"]["download"]
                .as_str()
                .ok_or("no published release with a UF2 image")?
                .to_string();
            let name = store::safe_name(rel["asset"]["name"].as_str().unwrap_or(""))?;
            std::fs::create_dir_all(&p.images).map_err(|e| e.to_string())?;
            let tmp = p.images.join(format!(".dl-{name}"));
            let o = crate::net::curl(&app.settings(), Feature::FirmwareRelease, false)?
                .args(["-fsSL", "--max-time", "60", "-o"])
                .arg(&tmp)
                .arg(&url)
                .output()
                .map_err(|e| e.to_string())?;
            if !o.status.success() {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!(
                    "download failed: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ));
            }
            let tag = rel["tag"].as_str().unwrap_or("");
            let bytes = std::fs::read(&tmp).map_err(|e| e.to_string());
            let _ = std::fs::remove_file(&tmp);
            let v = fw::Version::parse(tag)
                .map(|v| v.to_string())
                .or_else(|| store::version_from_name(&name))
                .unwrap_or_default();
            store::add_image(
                &cfg,
                &p.images,
                b,
                &name,
                &bytes?,
                store::Manifest {
                    version: v,
                    source: format!("release:{tag}"),
                    ..Default::default()
                },
            )?
        }
        other => return Err(format!("source {other:?}: use ci or release")),
    };
    Ok(json!(img))
}

/// Store and check an uploaded image. Nothing is sent to a board.
pub fn upload(app: &App, name: &str, bytes: &[u8]) -> Result<Value, String> {
    let cfg = config(&app.paths.config, &app.paths.data)?;
    let p = paths(&app.paths.data);
    let b = cfg
        .boards
        .iter()
        .find(|b| b.not_flashable().is_none())
        .ok_or("no flashable board in the allow-list")?;
    let img = store::add_image(
        &cfg,
        &p.images,
        b,
        name,
        bytes,
        store::Manifest {
            source: "upload".into(),
            ..Default::default()
        },
    )?;
    Ok(json!(img))
}

fn image_path(cfg: &Config, p: &Paths, sel: &str) -> Result<PathBuf, String> {
    if sel.is_empty() || sel == "latest" {
        return fw::cli::resolve_image(cfg, p, "latest");
    }
    let name = store::safe_name(sel)?;
    let path = p.images.join(&name);
    path.exists()
        .then_some(path)
        .ok_or_else(|| format!("{name} is not stored on the Base"))
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct Req {
    /// USB port path ("3-1"); empty = the only flashable board.
    pub port: String,
    /// Stored image name or "latest" (flash).
    pub image: String,
    /// Backup id or "" for the newest (restore).
    pub backup: String,
    pub restore: bool,
    pub allow_downgrade: bool,
    /// The plan's confirm_code (first 8 hex digits of the image's SHA-256).
    pub confirm: String,
}

/// Dry run: every check short of the bootloader. Writes nothing.
pub fn plan(app: &App, r: &Req) -> Result<fw::Plan, String> {
    let cfg = config(&app.paths.config, &app.paths.data)?;
    let p = paths(&app.paths.data);
    let link = ManagerLink {
        dm: &app.devmgr,
        live: false,
    };
    let env = fw::Env::new(&cfg, &p, &link);
    if r.restore {
        fw::plan_restore(&env, &r.port, &r.backup)
    } else {
        fw::plan(
            &env,
            &r.port,
            &image_path(&cfg, &p, &r.image)?,
            None,
            r.allow_downgrade,
        )
    }
}

/// Start a write (flash or restore) in the background. Needs the plan's confirm code.
pub fn start(app: Arc<App>, r: Req) -> Result<Value, String> {
    let pl = plan(&app, &r)?;
    if r.confirm.is_empty() || r.confirm != pl.confirm_code {
        return Err("not confirmed: pass the plan's confirm code; nothing was written".into());
    }
    {
        let mut j = JOB.lock().unwrap();
        if j.as_ref().is_some_and(|j| j.running) {
            return Err("a firmware update is already running".into());
        }
        let id = j.as_ref().map(|j| j.id + 1).unwrap_or(1);
        *j = Some(Job {
            id,
            kind: if r.restore {
                "restore".into()
            } else {
                "flash".into()
            },
            running: true,
            started: crate::timefmt::now_secs(),
            plan: Some(pl.clone()),
            step: "plan".into(),
            ..Default::default()
        });
    }
    app.event(
        "warn",
        format!(
            "Firmware: {} {} on USB {} ({} → {}) confirmed; writing the board's flash",
            if r.restore { "restore of" } else { "update to" },
            pl.image,
            pl.port,
            pl.installed.as_deref().unwrap_or("?"),
            pl.image_version.as_deref().unwrap_or("?")
        ),
    );
    let a = app.clone();
    let confirm = r.confirm.clone();
    std::thread::Builder::new()
        .name("firmware".into())
        .spawn(move || {
            let res = (|| {
                let cfg = config(&a.paths.config, &a.paths.data)?;
                let p = paths(&a.paths.data);
                let link = ManagerLink {
                    dm: &a.devmgr,
                    live: true,
                };
                let env = fw::Env::new(&cfg, &p, &link);
                fw::flash(&env, &pl, &confirm, &mut |step, msg| {
                    if let Some(j) = JOB.lock().unwrap().as_mut() {
                        j.step = step.to_string();
                        j.log.push((
                            crate::timefmt::now_secs(),
                            step.to_string(),
                            msg.to_string(),
                        ));
                    }
                })
            })();
            let mut g = JOB.lock().unwrap();
            if let Some(j) = g.as_mut() {
                j.running = false;
                j.finished = crate::timefmt::now_secs();
                match res {
                    Ok(o) => {
                        a.event(
                            if o.ok { "info" } else { "warn" },
                            format!(
                                "Firmware: {} on USB {}: {} → {}",
                                if o.ok {
                                    "done"
                                } else {
                                    "finished with problems"
                                },
                                o.port,
                                o.before.as_deref().unwrap_or("?"),
                                o.after.as_deref().unwrap_or("?")
                            ),
                        );
                        j.step = if o.ok { "done".into() } else { "verify".into() };
                        j.outcome = Some(o);
                    }
                    Err(e) => {
                        a.event("warn", format!("Firmware: stopped: {e}"));
                        j.step = "failed".into();
                        j.error = Some(e);
                    }
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(job())
}

// ------------------------------------------------------------------ Devices card (older API)

/// `GET /firmware`: the Devices-card summary.
pub fn status(app: &App) -> Value {
    let zeros: Vec<Value> = app
        .devmgr
        .connected_keys_live()
        .into_iter()
        .map(|k| {
            let h = app.devmgr.hello_of(&k);
            json!({
                "key": k,
                "firmware": h.as_ref().map(|h| h.firmware.clone()),
                "imu": h.as_ref().map(|h| h.imu()),
                "mic": h.as_ref().map(|h| h.mic()),
                "ble": h.as_ref().map(|h| h.ble()),
                "bootloader_on_request": h.as_ref().map(|h| h.caps & tbase_core::zero::CAP_BOARD != 0),
                "params": h.as_ref().map(|h| h.params),
            })
        })
        .collect();
    let b = boards(app).unwrap_or(Value::Null);
    let images: Vec<Value> = b["images"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(legacy_image)
        .collect();
    let drives: Vec<Value> = b["boards"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| {
            f["drive"]
                .as_object()
                .map(|d| json!({ "device": d.get("device"), "mount": d.get("mounted_at") }))
        })
        .collect();
    json!({ "zeros": zeros, "drives": drives, "images": images, "latest": latest(app, false) })
}

fn legacy_image(i: Value) -> Value {
    let r = &i["report"];
    json!({ "name": i["name"], "report": { "ok": r["ok"], "blocks": r["blocks"], "bytes": r["bytes"], "lo": r["start"], "hi": r["end"], "family": r["family"], "sha256": r["sha256"], "version": i["version"], "problems": r["problem"].as_str().map(|p| vec![p.to_string()]).unwrap_or_default() } })
}

fn compare_note(app: &App, version: Option<&str>) -> Value {
    let Some(key) = app.devmgr.first_connected() else {
        return json!({ "note": "no Zero connected" });
    };
    let cur = app
        .devmgr
        .hello_of(&key)
        .map(|h| h.firmware)
        .unwrap_or_default();
    let st = fw::Status::compare(
        fw::Version::parse(&cur),
        version.and_then(fw::Version::parse),
    );
    let note = match st {
        fw::Status::Current { .. } => "same version as the Zero".to_string(),
        fw::Status::UpdateAvailable { .. } => "newer than the Zero's firmware".to_string(),
        fw::Status::NewerThanAvailable { .. } => {
            "OLDER than the Zero's firmware (downgrade)".to_string()
        }
        _ => "image version unknown (name it xiao-sense-fw-X.Y.Z.uf2)".to_string(),
    };
    json!({ "current": cur, "note": note })
}

/// `POST /firmware/check?name=` (upload) or `?path=` (a file on the Base). Read-only.
pub fn check(
    app: &App,
    name: Option<&str>,
    path: Option<&str>,
    body: &[u8],
) -> Result<Value, String> {
    match (path, name) {
        (Some(p), _) if body.is_empty() => {
            let cfg = config(&app.paths.config, &app.paths.data)?;
            let i = store::load_image(&cfg, Path::new(p))?;
            Ok(
                json!({ "report": legacy_image(json!(i))["report"], "compare": compare_note(app, i.version.as_deref()) }),
            )
        }
        (_, Some(n)) => match upload(app, n, body) {
            Ok(i) => Ok(
                json!({ "report": legacy_image(i.clone())["report"], "kept": true, "compare": compare_note(app, i["version"].as_str()) }),
            ),
            Err(e) => Ok(
                json!({ "report": { "ok": false, "blocks": body.len() / 512, "lo": 0, "hi": 0, "sha256": fw::sha256::hex(body), "problems": [e] }, "kept": false, "compare": compare_note(app, None) }),
            ),
        },
        _ => {
            Err("name=FILE.uf2 with the image as the body, or path= for a file on the Base".into())
        }
    }
}

/// `POST /firmware/update` (Devices card, typed confirmation): same path as the Firmware
/// page, run to the end before answering.
pub fn update(
    app: &Arc<App>,
    key: &str,
    name: &str,
    confirm: bool,
    allow_downgrade: bool,
) -> Result<Value, String> {
    if !confirm {
        return Err("firmware update needs confirm: true (it writes the board's flash)".into());
    }
    if job_running() {
        return Err("a firmware update is already running".into());
    }
    let port = key.strip_prefix("zero-").unwrap_or(key).to_string();
    let mut r = Req {
        port,
        image: name.to_string(),
        allow_downgrade,
        ..Default::default()
    };
    r.confirm = plan(app, &r)?.confirm_code;
    start(app.clone(), r)?;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let j = JOB.lock().unwrap().clone().unwrap_or_default();
        if !j.running {
            return match (j.outcome, j.error) {
                (Some(o), _) => {
                    Ok(json!({ "ok": o.ok, "before": o.before, "after": o.after, "log": o.log }))
                }
                (_, Some(e)) => Err(e),
                _ => Err("update ended without a result".into()),
            };
        }
    }
}
