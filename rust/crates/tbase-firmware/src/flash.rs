// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Finding boards, planning an update, and the update itself:
//!
//! 1. the board must be on the allow-list with `flashable = true`, and a running board must
//!    answer HELLO (a pid.codes test id alone is not enough);
//! 2. the image must pass every [`uf2`] rule for that board; a downgrade needs
//!    `allow_downgrade` (a restore is one by design);
//! 3. the caller passes the plan's confirmation code (first 8 hex digits of the image's
//!    SHA-256): the console shows it in its confirm dialog, the CLI needs `--yes`;
//! 4. ACTION 6 restarts the board into its UF2 bootloader (firmware 0.6+; otherwise the
//!    owner double-taps RST to GND); the drive must belong to the same USB socket and
//!    its INFO_UF2.TXT must carry the allow-listed Board-ID and SoftDevice;
//! 5. CURRENT.UF2 is backed up (with an application-only restore image) before anything is
//!    written; no backup, no write;
//! 6. the image is copied, the drive unmounted, and the version the board reports after it
//!    restarts is compared with the image's.
//!
//! [`plan`] runs every check that does not need the bootloader and writes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::config::{Board, Config, Paths};
use crate::drive::{self, Drive, Mounted};
use crate::store::{self, Image};
use crate::sysex::{DeviceLink, Hello};
use crate::uf2;
use crate::usb::{self, UsbDevice};
use crate::version::{Status, Version};

/// What the updater needs from its host. `usb` is normally [`usb::list`].
pub struct Env<'a> {
    pub cfg: &'a Config,
    pub paths: &'a Paths,
    pub link: &'a dyn DeviceLink,
    pub usb: &'a dyn Fn() -> Vec<UsbDevice>,
}

impl<'a> Env<'a> {
    pub fn new(cfg: &'a Config, paths: &'a Paths, link: &'a dyn DeviceLink) -> Env<'a> {
        Env {
            cfg,
            paths,
            link,
            usb: &usb::list,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    pub board: String,
    pub label: String,
    /// "running" (application) or "bootloader".
    pub mode: &'static str,
    pub port: String,
    pub usb_id: String,
    pub manufacturer: String,
    pub product: String,
    pub serial: String,
    pub hello: Option<Hello>,
    pub installed: Option<String>,
    pub latest: Option<String>,
    pub latest_image: Option<String>,
    pub status: Status,
    pub flashable: bool,
    /// Why not, when `flashable` is false.
    pub reason: Option<String>,
    pub can_enter_bootloader: bool,
    /// Shown when the board can't be restarted into its bootloader remotely.
    pub manual_bootloader: String,
    pub drive: Option<Drive>,
    pub note: String,
}

/// Every allow-listed board on USB. Asks running boards for HELLO; writes nothing.
pub fn scan(env: &Env, images: &[Image]) -> Vec<Found> {
    let mut v = vec![];
    for dev in (env.usb)() {
        for b in &env.cfg.boards {
            let running = b.matches_app(&dev.usb_id);
            let boot = b.matches_bootloader(&dev.usb_id);
            if !running && !boot {
                continue;
            }
            let hello = if running && b.not_flashable().is_none() {
                env.link.hello(&dev, b.config_cable)
            } else {
                None
            };
            let installed = hello.as_ref().map(|h| h.firmware.clone());
            let lat = store::latest(images, &b.id);
            let mut reason = b.not_flashable();
            if reason.is_none() && running && hello.is_none() {
                reason = Some(format!("{} did not answer the configuration HELLO, so it is not confirmed as a Trillium board", dev.product));
            }
            let can_boot = boot
                || (b.enter_bootloader == "sysex-action6"
                    && hello.as_ref().is_some_and(|h| h.can_enter_bootloader()));
            v.push(Found {
                board: b.id.clone(),
                label: b.label.clone(),
                mode: if boot { "bootloader" } else { "running" },
                port: dev.port.clone(),
                usb_id: dev.usb_id.clone(),
                manufacturer: dev.manufacturer.clone(),
                product: dev.product.clone(),
                serial: usb::short_serial(&dev.serial),
                status: Status::compare(
                    installed.as_deref().and_then(Version::parse),
                    lat.and_then(|i| i.version.as_deref())
                        .and_then(Version::parse),
                ),
                installed,
                hello,
                latest: lat.and_then(|i| i.version.clone()),
                latest_image: lat.map(|i| i.name.clone()),
                flashable: reason.is_none(),
                reason,
                can_enter_bootloader: can_boot,
                manual_bootloader: b.manual_bootloader.clone(),
                drive: if boot {
                    drive::of_device(b, &dev)
                } else {
                    None
                },
                note: b.note.clone(),
            });
            break;
        }
    }
    v
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub board: String,
    pub label: String,
    pub port: String,
    pub mode: &'static str,
    pub image: String,
    pub image_path: PathBuf,
    pub image_version: Option<String>,
    pub sha256: String,
    pub installed: Option<String>,
    pub status: Status,
    pub downgrade: bool,
    /// Pass this back to [`flash`] to confirm exactly this image.
    pub confirm_code: String,
    pub steps: Vec<String>,
    pub warnings: Vec<String>,
}

fn find_board<'a>(
    env: &'a Env,
    port: &str,
    images: &[Image],
) -> Result<(Found, &'a Board), String> {
    let found = scan(env, images);
    let f = match port {
        "" => {
            let fl: Vec<&Found> = found.iter().filter(|f| f.flashable).collect();
            match fl.len() {
                1 => fl[0].clone(),
                0 => {
                    return Err(found
                        .first()
                        .and_then(|f| f.reason.clone())
                        .unwrap_or_else(|| "no flashable board connected".into()))
                }
                _ => {
                    return Err(format!(
                        "{} flashable boards connected; name one by USB port ({})",
                        fl.len(),
                        fl.iter()
                            .map(|f| f.port.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                }
            }
        }
        p => found
            .into_iter()
            .find(|f| f.port == p)
            .ok_or_else(|| format!("no allow-listed board on USB port {p}"))?,
    };
    if let Some(r) = &f.reason {
        return Err(r.clone());
    }
    let b = env
        .cfg
        .board(&f.board)
        .ok_or("board vanished from the config")?;
    Ok((f, b))
}

/// Every check short of the bootloader. Writes nothing, sends nothing but HELLO.
pub fn plan(
    env: &Env,
    port: &str,
    image: &Path,
    version: Option<&str>,
    allow_downgrade: bool,
) -> Result<Plan, String> {
    let images = store::images(env.cfg, &env.paths.images);
    let (f, b) = find_board(env, port, &images)?;
    let profile = b.uf2.clone().ok_or("no UF2 profile")?;
    let bytes = std::fs::read(image).map_err(|e| format!("{}: {e}", image.display()))?;
    let r = uf2::check(&profile, &bytes);
    if !r.ok {
        return Err(format!("image refused: {}", r.problem.unwrap_or_default()));
    }
    let img = store::load_image(env.cfg, image).ok();
    if let Some(i) = &img {
        if i.board.as_deref().is_some_and(|ib| ib != b.id) {
            return Err(format!(
                "{} is an image for {}, not {}",
                i.name,
                i.board.as_deref().unwrap_or("?"),
                b.id
            ));
        }
    }
    let iv = version
        .map(str::to_string)
        .or_else(|| img.as_ref().and_then(|i| i.version.clone()));
    let status = match iv.as_deref().and_then(Version::parse) {
        // An image of unknown version (e.g. a backup) is neither newer nor older.
        None => Status::Unknown { available: None },
        v => Status::compare(f.installed.as_deref().and_then(Version::parse), v),
    };
    let downgrade = matches!(status, Status::NewerThanAvailable { .. });
    if downgrade && !allow_downgrade {
        return Err(format!(
            "{} is older than the board's firmware {}; allow a downgrade to install it",
            iv.as_deref().unwrap_or("?"),
            f.installed.as_deref().unwrap_or("?")
        ));
    }
    let mut warnings = vec![];
    if iv.is_none() {
        warnings.push("the image's version is unknown, so the result can only be checked by the board answering again".into());
    }
    if matches!(status, Status::Current { .. }) {
        warnings.push("the board already runs this version; installing it again is allowed".into());
    }
    if f.mode == "running" && !f.can_enter_bootloader {
        warnings.push(format!(
            "this firmware can't restart into its bootloader on request. {}",
            f.manual_bootloader
        ));
    }
    let mut steps = vec![];
    if f.mode == "running" {
        steps.push(if f.can_enter_bootloader {
            "restart the board into its UF2 bootloader (SysEx ACTION 6)".to_string()
        } else {
            format!(
                "wait for you to start the bootloader: {}",
                f.manual_bootloader
            )
        });
    }
    steps.push(format!("wait for its drive on USB port {}, mount it privately, check Board-ID {} and SoftDevice {}", f.port, profile.board_id, profile.softdevice));
    steps.push("back up CURRENT.UF2 and an application-only restore image".into());
    steps.push(format!(
        "write {} ({} blocks, 0x{:05X}..0x{:05X})",
        image.file_name().unwrap_or_default().to_string_lossy(),
        r.blocks,
        r.start,
        r.end
    ));
    steps.push("unmount, wait for the board to restart, read its version".into());
    Ok(Plan {
        board: b.id.clone(),
        label: b.label.clone(),
        port: f.port.clone(),
        mode: f.mode,
        image: image
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        image_path: image.to_path_buf(),
        image_version: iv,
        confirm_code: r.sha256[..8].to_string(),
        sha256: r.sha256,
        installed: f.installed.clone(),
        status,
        downgrade,
        steps,
        warnings,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Outcome {
    pub ok: bool,
    pub board: String,
    pub port: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub expected: Option<String>,
    pub backup: Option<String>,
    pub log: Vec<String>,
}

/// Progress callback: (step, message). Steps: plan, bootloader, drive, backup, write,
/// restart, verify, done.
pub type Progress<'a> = &'a mut dyn FnMut(&str, &str);

fn wait<T>(secs: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn crosscheck(cfg: &Config, image: &Path) -> Result<Option<String>, String> {
    let Some(tool) = cfg.crosscheck.as_deref().filter(|t| Path::new(t).exists()) else {
        return Ok(None);
    };
    let o = Command::new("python3")
        .arg(tool)
        .arg("inspect")
        .arg(image)
        .output()
        .map_err(|e| format!("python3: {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "{tool} inspect refused the image: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        ));
    }
    Ok(Some(
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .last()
            .unwrap_or("")
            .to_string(),
    ))
}

/// Writes the board's flash. `confirm` must equal the plan's `confirm_code`.
pub fn flash(env: &Env, p: &Plan, confirm: &str, progress: Progress) -> Result<Outcome, String> {
    let mut log: Vec<String> = vec![];
    let mut say = |log: &mut Vec<String>, step: &str, msg: String| {
        progress(step, &msg);
        log.push(msg);
    };
    // Re-plan: the board, the image and the confirmation must all still match.
    let again = plan(
        env,
        &p.port,
        &p.image_path,
        p.image_version.as_deref(),
        p.downgrade,
    )?;
    if confirm.is_empty()
        || confirm != again.confirm_code
        || again.sha256 != p.sha256
        || again.board != p.board
    {
        return Err("not confirmed: the confirmation does not match this image and board; nothing was written".into());
    }
    let b = env.cfg.board(&p.board).ok_or("unknown board")?;
    if let Some(r) = b.not_flashable() {
        return Err(r);
    }
    let profile = b.uf2.clone().ok_or("no UF2 profile")?;
    let image = std::fs::read(&p.image_path).map_err(|e| e.to_string())?;
    if !uf2::check(&profile, &image).ok {
        return Err("image no longer passes its checks; nothing was written".into());
    }
    if let Some(line) = crosscheck(env.cfg, &p.image_path)? {
        say(&mut log, "plan", format!("xiao_uf2.py: {line}"));
    }
    say(
        &mut log,
        "plan",
        format!(
            "{} on USB {}: {} → {}",
            p.label,
            p.port,
            p.installed.as_deref().unwrap_or("?"),
            p.image_version.as_deref().unwrap_or("?")
        ),
    );

    let dev_at = |port: &str| (env.usb)().into_iter().find(|d| d.port == port);
    if p.mode == "running" {
        let dev = dev_at(&p.port).ok_or("the board was unplugged")?;
        let f = scan(env, &[])
            .into_iter()
            .find(|f| f.port == p.port)
            .ok_or("the board was unplugged")?;
        if f.can_enter_bootloader {
            env.link.enter_bootloader(&dev, b.config_cable)?;
            say(
                &mut log,
                "bootloader",
                "asked the board to restart into its bootloader".into(),
            );
        } else {
            say(
                &mut log,
                "bootloader",
                format!("waiting up to 60 s: {}", b.manual_bootloader),
            );
        }
    }
    let secs = if p.mode == "running" && !again.warnings.iter().any(|w| w.contains("can't restart"))
    {
        20
    } else {
        60
    };
    let drv = wait(secs, || dev_at(&p.port).filter(|d| b.matches_bootloader(&d.usb_id)).and_then(|d| drive::of_device(b, &d)))
        .ok_or_else(|| format!("the bootloader drive did not appear on USB port {} within {secs} s; nothing was written (unplug and replug the board to return to its current firmware)", p.port))?;
    say(
        &mut log,
        "drive",
        format!(
            "bootloader drive {} ({} MiB)",
            drv.device,
            drv.bytes / (1024 * 1024)
        ),
    );

    let m = Mounted::open(&drv, &env.paths.runtime, true)?;
    let info_txt = std::fs::read(m.dir.join("INFO_UF2.TXT")).unwrap_or_default();
    let info = m.info()?;
    drive::require_target(&profile, &info).map_err(|e| format!("{e}; nothing was written"))?;
    say(
        &mut log,
        "drive",
        format!(
            "Board-ID {} · SoftDevice {} · bootloader {}",
            info.board_id,
            info.softdevice,
            info.bootloader.split_whitespace().next().unwrap_or("")
        ),
    );
    let current = m.current()?;
    let serial = dev_at(&p.port)
        .map(|d| usb::short_serial(&d.serial))
        .unwrap_or_default();
    let meta = store::BackupMeta {
        board: b.id.clone(),
        port: p.port.clone(),
        serial,
        version: p.installed.clone().unwrap_or_default(),
        bootloader: info.bootloader.clone(),
        taken: store::now(),
        replaced_by: String::new(),
        note: String::new(),
    };
    let bk = store::save_backup(&env.paths.backups, &profile, &current, &info_txt, &meta)
        .map_err(|e| format!("{e}; nothing was written"))?;
    say(&mut log, "backup", format!("backup {} saved", bk.id));

    let w = m.write(&profile.target_name, &image)?;
    say(&mut log, "write", format!("image written ({w})"));
    m.close();
    store::set_replaced_by(
        &bk,
        &format!("{} {}", p.image, p.image_version.as_deref().unwrap_or("")),
    );

    say(
        &mut log,
        "restart",
        "waiting for the board to restart".into(),
    );
    let back = wait(45, || dev_at(&p.port).filter(|d| b.matches_app(&d.usb_id)));
    let after = back
        .as_ref()
        .and_then(|d| wait(15, || env.link.hello(d, b.config_cable)).map(|h| h.firmware));
    let ok = match (&after, &p.image_version) {
        (Some(a), Some(e)) => a == e,
        (Some(_), None) => true,
        _ => false,
    };
    let msg = match (&back, &after) {
        (None, _) => "the board did not come back within 45 s; unplug and replug it".to_string(),
        (Some(_), None) => "the board is back but did not answer HELLO".to_string(),
        (Some(_), Some(a)) if ok => format!("the board runs {a}"),
        (Some(_), Some(a)) => format!(
            "the board runs {a}, expected {}",
            p.image_version.as_deref().unwrap_or("?")
        ),
    };
    say(&mut log, if ok { "done" } else { "verify" }, msg);
    Ok(Outcome {
        ok,
        board: b.id.clone(),
        port: p.port.clone(),
        before: p.installed.clone(),
        after,
        expected: p.image_version.clone(),
        backup: Some(bk.id),
        log,
    })
}

/// Plan a restore of a backup's application-only image (a downgrade is allowed: that is
/// what a restore is). `backup` = "" picks the newest restorable one for the board.
pub fn plan_restore(env: &Env, port: &str, backup: &str) -> Result<Plan, String> {
    let all = store::backups(env.cfg, &env.paths.backups);
    let pick = if backup.is_empty() {
        all.iter().find(|b| b.restorable)
    } else {
        all.iter().find(|b| b.id == backup)
    };
    let bk = pick.ok_or_else(|| {
        if backup.is_empty() {
            "no restorable backup".to_string()
        } else {
            format!("no backup {backup}")
        }
    })?;
    if !bk.restorable {
        return Err(format!(
            "backup {} can't be restored: {}",
            bk.id,
            bk.problem.clone().unwrap_or_default()
        ));
    }
    let v = Some(bk.meta.version.as_str()).filter(|v| Version::parse(v).is_some());
    let mut p = plan(env, port, &bk.dir.join("app-only.uf2"), v, true)?;
    if p.board != bk.meta.board && !bk.meta.board.is_empty() {
        return Err(format!(
            "backup {} is from {}, not {}",
            bk.id, bk.meta.board, p.board
        ));
    }
    p.image = format!("backup {} (app-only.uf2)", bk.id);
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake {
        hello: Option<Hello>,
        boots: Cell<u32>,
    }
    impl DeviceLink for Fake {
        fn hello(&self, _: &UsbDevice, _: u8) -> Option<Hello> {
            self.hello.clone()
        }
        fn enter_bootloader(&self, _: &UsbDevice, _: u8) -> Result<(), String> {
            self.boots.set(self.boots.get() + 1);
            Ok(())
        }
    }

    fn dev(port: &str, id: &str, product: &str) -> UsbDevice {
        UsbDevice {
            port: port.into(),
            usb_id: id.into(),
            manufacturer: "M-of-N".into(),
            product: product.into(),
            serial: "9A5A3C95547C7839".into(),
            bcd_device: "0201".into(),
            cards: vec![4],
            ttys: vec![],
            disks: vec![],
        }
    }

    fn hello(fw: &str) -> Hello {
        Hello {
            protocol: 1,
            firmware: fw.into(),
            variant: 2,
            caps: 0x7F,
            params: 41,
            uptime_s: 1,
            boot_id: 1,
        }
    }

    fn setup(tag: &str) -> (Config, Paths, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("tbase-fw-flash-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cfg = Config::load(None).unwrap();
        let p = cfg
            .board("trillium-xiao-sense")
            .unwrap()
            .uf2
            .clone()
            .unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("xiao-sense-fw-0.9.0.uf2"),
            crate::uf2::tests::image(&p, &[]),
        )
        .unwrap();
        std::fs::write(
            root.join("xiao-sense-fw-0.7.0.uf2"),
            crate::uf2::tests::image(&p, &[0x27100]),
        )
        .unwrap();
        (cfg, Paths::under(&root), root)
    }

    #[test]
    fn scan_marks_the_zero_read_only_and_needs_hello() {
        let (cfg, paths, root) = setup("scan");
        let usb = || {
            vec![
                dev("3-1", "1209:0003", "Trillium"),
                dev("3-2", "1915:1025", "USB Composite Device"),
                dev("2-1", "0bc2:a003", "Backup+ BK"),
            ]
        };
        let link = Fake {
            hello: Some(hello("0.8.0")),
            boots: Cell::new(0),
        };
        let env = Env {
            cfg: &cfg,
            paths: &paths,
            link: &link,
            usb: &usb,
        };
        let imgs = store::images(&cfg, &paths.images);
        let f = scan(&env, &imgs);
        assert_eq!(f.len(), 2, "the USB disk is not a board");
        assert!(f[0].flashable && f[0].can_enter_bootloader);
        assert_eq!(f[0].latest.as_deref(), Some("0.9.0"));
        assert!(matches!(f[0].status, Status::UpdateAvailable { .. }));
        assert!(!f[1].flashable && f[1].reason.as_deref().unwrap().contains("read-only"));
        let silent = Fake {
            hello: None,
            boots: Cell::new(0),
        };
        let env2 = Env {
            cfg: &cfg,
            paths: &paths,
            link: &silent,
            usb: &usb,
        };
        assert!(
            !scan(&env2, &imgs)[0].flashable,
            "a test pid without HELLO is not ours"
        );
        assert!(plan(
            &env2,
            "3-1",
            &root.join("xiao-sense-fw-0.9.0.uf2"),
            None,
            false
        )
        .is_err());
        assert!(plan(
            &env,
            "3-2",
            &root.join("xiao-sense-fw-0.9.0.uf2"),
            None,
            false
        )
        .unwrap_err()
        .contains("read-only"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn plan_gates_downgrades_and_flash_needs_the_code() {
        let (cfg, paths, root) = setup("plan");
        let usb = || vec![dev("3-1", "1209:0003", "Trillium")];
        let link = Fake {
            hello: Some(hello("0.8.0")),
            boots: Cell::new(0),
        };
        let env = Env {
            cfg: &cfg,
            paths: &paths,
            link: &link,
            usb: &usb,
        };
        let p = plan(&env, "", &root.join("xiao-sense-fw-0.9.0.uf2"), None, false).unwrap();
        assert_eq!(p.port, "3-1");
        assert_eq!(p.confirm_code.len(), 8);
        assert!(
            plan(&env, "", &root.join("xiao-sense-fw-0.7.0.uf2"), None, false)
                .unwrap_err()
                .contains("older")
        );
        assert!(
            plan(&env, "", &root.join("xiao-sense-fw-0.7.0.uf2"), None, true)
                .unwrap()
                .downgrade
        );
        let mut n = 0;
        let e = flash(&env, &p, "deadbeef", &mut |_, _| n += 1).unwrap_err();
        assert!(e.contains("not confirmed"));
        assert!(flash(&env, &p, "", &mut |_, _| {}).is_err());
        assert_eq!(
            link.boots.get(),
            0,
            "no bootloader entry without confirmation"
        );
        assert_eq!(n, 0);
        let _ = std::fs::remove_dir_all(&root);
    }
}
