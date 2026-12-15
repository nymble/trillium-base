// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! UF2 bootloader drives. A drive is only ever looked for behind a USB device whose id is a
//! listed bootloader id (so a USB disk, SD card or NAS mount can never be picked), and it is
//! mounted privately (0700 directory, nosuid,nodev,noexec, owned by the caller) only for
//! the moment it is read or written.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::config::Board;
use crate::uf2;
use crate::usb::UsbDevice;

/// Bootloader drives are small; anything bigger is not one (the XIAO's is 32 MiB).
pub const MAX_DRIVE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Default)]
pub struct Info {
    pub bootloader: String,
    pub model: String,
    pub board_id: String,
    pub softdevice: String,
    pub date: String,
}

/// Same parsing as `xiao_uf2.py parse_info` / TrillKit `BootloaderInfo`.
pub fn parse_info(text: &str) -> Info {
    let mut i = Info::default();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let v = v.trim().to_string();
            match k.trim() {
                "Model" => i.model = v,
                "Board-ID" => i.board_id = v,
                "SoftDevice" => i.softdevice = v,
                "Date" => i.date = v,
                _ => {}
            }
        } else if let Some(b) = line.strip_prefix("UF2 Bootloader") {
            i.bootloader = b.trim().to_string();
        }
    }
    i
}

/// "S140 7.3.0" == "S140 version 7.3.0" (as the Python tool tolerates).
pub fn softdevice_ok(found: &str, want: &str) -> bool {
    let norm = |s: &str| {
        s.replace("version", "")
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    norm(found) == norm(want)
}

/// Same rules as `xiao_uf2.py require_target`, with the expected Board-ID from the profile.
pub fn require_target(p: &uf2::Profile, i: &Info) -> Result<(), String> {
    if !format!("{} {}", i.board_id, i.model)
        .to_lowercase()
        .contains(&p.chip.to_lowercase())
    {
        return Err(format!(
            "Board-ID/Model {:?} / {:?} do not identify a {} board",
            i.board_id, i.model, p.chip
        ));
    }
    if !softdevice_ok(&i.softdevice, &p.softdevice) {
        return Err(format!("SoftDevice is {:?}, expected {:?}; the 0x{:X} application address is only valid for it", i.softdevice, p.softdevice, p.app_start));
    }
    if i.board_id != p.board_id {
        return Err(format!(
            "drive Board-ID {:?} is not the allow-listed {:?}",
            i.board_id, p.board_id
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Drive {
    pub port: String,
    /// "/dev/sdb" or "/dev/sdb1".
    pub device: String,
    pub bytes: u64,
    /// Where it is mounted now, if anywhere.
    pub mounted_at: Option<String>,
}

fn block_size(dev: &str) -> u64 {
    std::fs::read_to_string(format!("/sys/class/block/{dev}/size"))
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
        * 512
}

fn mount_of(device: &str) -> Option<String> {
    std::fs::read_to_string("/proc/mounts")
        .ok()?
        .lines()
        .find_map(|l| {
            let mut it = l.split_whitespace();
            (it.next()? == device)
                .then(|| it.next().map(|m| m.replace("\\040", " ")))
                .flatten()
        })
}

/// The bootloader drive of a USB device that is in its bootloader (by USB id).
pub fn of_device(board: &Board, dev: &UsbDevice) -> Option<Drive> {
    if !board.matches_bootloader(&dev.usb_id) {
        return None;
    }
    let disk = dev.disks.first()?;
    // A partitioned disk: take its first partition; the XIAO exposes a bare FAT volume.
    let part = std::fs::read_dir(format!("/sys/class/block/{disk}"))
        .ok()
        .and_then(|rd| {
            let mut p: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.starts_with(disk.as_str()) && n.len() > disk.len())
                .collect();
            p.sort();
            p.into_iter().next()
        });
    let name = part.unwrap_or_else(|| disk.clone());
    let device = format!("/dev/{name}");
    let bytes = block_size(&name);
    Some(Drive {
        port: dev.port.clone(),
        mounted_at: mount_of(&device),
        device,
        bytes,
    })
}

/// A drive mounted for the duration of one operation. Unmounts on drop if we mounted it.
pub struct Mounted {
    pub dir: PathBuf,
    ours: bool,
    /// Mounted by tbase-privd (the console runs unprivileged); otherwise mounted directly as root.
    via_privd: bool,
}

fn run(args: &[&str]) -> Result<(), String> {
    let o = Command::new(args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| format!("{}: {e}", args[0]))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

fn privd(req: tbase_priv::Request) -> Result<serde_json::Value, String> {
    tbase_priv::client::call(
        "service/firmware",
        req,
        None,
        std::time::Duration::from_secs(60),
    )
    .map_err(|e| e.error)
}

impl Mounted {
    /// Mount d privately (read-only unless write), or reuse an existing mount. Refuses
    /// anything that is not small enough to be a bootloader drive. As root it mounts under
    /// runtime itself; otherwise tbase-privd mounts it below /run/tbase-uf2 for this
    /// account (no sudo).
    pub fn open(d: &Drive, runtime: &Path, write: bool) -> Result<Mounted, String> {
        if d.bytes == 0 || d.bytes > MAX_DRIVE_BYTES {
            return Err(format!(
                "{} is {} bytes: not a UF2 bootloader drive; nothing mounted",
                d.device, d.bytes
            ));
        }
        if let Some(m) = &d.mounted_at {
            return Ok(Mounted {
                dir: PathBuf::from(m),
                ours: false,
                via_privd: false,
            });
        }
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            if !tbase_priv::client::available() {
                return Err(
                    "mounting a bootloader drive needs root or the privileged helper (tbase-privd)"
                        .into(),
                );
            }
            let v = privd(tbase_priv::Request::Uf2Mount {
                device: d.device.clone(),
                write,
            })?;
            let dir = v["dir"]
                .as_str()
                .ok_or("tbase-privd returned no mount directory")?;
            return Ok(Mounted {
                dir: PathBuf::from(dir),
                ours: true,
                via_privd: true,
            });
        }
        std::fs::create_dir_all(runtime).map_err(|e| format!("{}: {e}", runtime.display()))?;
        let _ = std::fs::set_permissions(runtime, std::fs::Permissions::from_mode(0o700));
        let dir = runtime.join(format!("uf2-{}-{}", d.port, std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        let meta = std::fs::metadata(&dir).map_err(|e| e.to_string())?;
        let opts = format!(
            "uid={},gid={},umask=077,nosuid,nodev,noexec,sync{}",
            meta.uid(),
            meta.gid(),
            if write { "" } else { ",ro" }
        );
        let dirs = dir.to_string_lossy().to_string();
        if let Err(e) = run(&["mount", "-t", "vfat", "-o", &opts, &d.device, &dirs]) {
            let _ = std::fs::remove_dir(&dir);
            return Err(e);
        }
        Ok(Mounted {
            dir,
            ours: true,
            via_privd: false,
        })
    }

    pub fn info(&self) -> Result<Info, String> {
        let p = self.dir.join("INFO_UF2.TXT");
        let meta = std::fs::metadata(&p)
            .map_err(|_| "no INFO_UF2.TXT: not a UF2 bootloader drive".to_string())?;
        if meta.len() > 64 * 1024 {
            return Err("INFO_UF2.TXT is too large".into());
        }
        Ok(parse_info(&String::from_utf8_lossy(
            &std::fs::read(&p).map_err(|e| e.to_string())?,
        )))
    }

    pub fn current(&self) -> Result<Vec<u8>, String> {
        std::fs::read(self.dir.join("CURRENT.UF2")).map_err(|_| {
            "the drive has no CURRENT.UF2, so the current firmware can't be backed up".into()
        })
    }

    /// Copy the image onto the drive. The bootloader restarts the board as soon as the last
    /// block lands, so the drive often vanishes before close: that is reported, not failed.
    pub fn write(&self, name: &str, image: &[u8]) -> Result<String, String> {
        use std::io::Write;
        let dest = self.dir.join(name);
        let mut f = std::fs::File::create(&dest)
            .map_err(|e| format!("could not create {name} on the drive: {e}"))?;
        match f.write_all(image).and_then(|_| f.sync_all()) {
            Ok(()) => Ok("written".into()),
            Err(e) => Ok(format!(
                "drive went away during/after the write ({e}); normal once every block has arrived"
            )),
        }
    }

    pub fn close(mut self) {
        self.unmount();
    }

    fn unmount(&mut self) {
        if self.ours {
            self.ours = false;
            let d = self.dir.to_string_lossy().to_string();
            if self.via_privd {
                if privd(tbase_priv::Request::Uf2Unmount {
                    dir: d.clone(),
                    lazy: false,
                })
                .is_err()
                {
                    let _ = privd(tbase_priv::Request::Uf2Unmount { dir: d, lazy: true });
                }
                return;
            }
            if run(&["umount", &d]).is_err() {
                let _ = run(&["umount", "-l", &d]);
            }
            let _ = std::fs::remove_dir(&self.dir);
        }
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        self.unmount();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = "UF2 Bootloader 0.9.0 lib/nrfx (v2.0.0) lib/tinyusb (0.12.0-145-g9775e7691) lib/uf2 (remotes/origin/configupdate-9-gadbb8c7)\nModel: Seeed XIAO nRF52840\nBoard-ID: nRF52840-SeeedXiaoSense-v1\nDate: May  9 2024\nSoftDevice: S140 7.3.0\n";

    #[test]
    fn lab_unit_info_passes_and_others_fail() {
        let p = uf2::Profile::default();
        let i = parse_info(INFO);
        assert_eq!(i.board_id, "nRF52840-SeeedXiaoSense-v1");
        assert!(i.bootloader.starts_with("0.9.0"));
        require_target(&p, &i).unwrap();
        let mut other = i.clone();
        other.board_id = "nRF52840-SeeedXiao-v1".into(); // the non-Sense XIAO
        assert!(require_target(&p, &other).is_err());
        let mut sd = i.clone();
        sd.softdevice = "S140 6.1.1".into();
        assert!(require_target(&p, &sd).is_err());
        assert!(softdevice_ok("S140 version 7.3.0", "S140 7.3.0"));
    }

    #[test]
    fn only_bootloader_ids_have_drives() {
        let b = crate::config::Config::load(None)
            .unwrap()
            .board("trillium-xiao-sense")
            .unwrap()
            .clone();
        let disk = UsbDevice {
            port: "2-1".into(),
            usb_id: "0bc2:a003".into(),
            manufacturer: String::new(),
            product: String::new(),
            serial: String::new(),
            bcd_device: String::new(),
            cards: vec![],
            ttys: vec![],
            disks: vec!["sda".into()],
        };
        assert!(
            of_device(&b, &disk).is_none(),
            "a USB hard disk is never a bootloader drive"
        );
    }
}
