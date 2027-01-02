// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Disks and partitions from sysfs and the udev database, mounts from mountinfo, and the
//! PCIe link of NVMe drives. No programs are run here.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::health::Health;
use crate::verdict::Verdict;
use crate::Host;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Medium {
    Sd,
    Nvme,
    Usb,
    Other,
}

impl Medium {
    pub fn of(name: &str) -> Medium {
        if name.starts_with("nvme") {
            Medium::Nvme
        } else if name.starts_with("mmcblk") {
            Medium::Sd
        } else if name.starts_with("sd") {
            Medium::Usb
        } else {
            Medium::Other
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Partition {
    /// Kernel name, e.g. nvme0n1p2.
    pub name: String,
    pub number: u32,
    pub size_bytes: u64,
    /// File system type from the udev database (ext4, vfat, ...), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fstype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Where it is mounted now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<String>,
}

/// The negotiated and possible PCIe link of an NVMe drive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PcieLink {
    pub speed_gts: f32,
    pub width: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_speed_gts: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Drive {
    /// Stable opaque id for requests (hash of model, serial and size). The console names a
    /// drive only by this id, never by a /dev path.
    pub id: String,
    /// Kernel name, e.g. nvme0n1. For display and logs.
    pub name: String,
    pub medium: Medium,
    pub model: String,
    pub size_bytes: u64,
    /// Partition table type from udev (gpt, dos), when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    pub partitions: Vec<Partition>,
    /// The disk or one of its partitions is mounted.
    pub mounted: bool,
    /// The disk holds the running system (/, /boot*, /usr, /var, ...).
    pub system: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<PcieLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<Health>,
    pub verdict: Verdict,
}

/// One line of mountinfo: device number and mount point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub dev: String,
    pub target: String,
}

/// Paths whose backing disk counts as the system disk.
pub fn is_system_target(t: &str) -> bool {
    t == "/"
        || t.starts_with("/boot")
        || ["/usr", "/var", "/home", "/etc", "/opt"]
            .iter()
            .any(|p| t == *p || t.starts_with(&format!("{p}/")))
}

/// Undo mountinfo's octal escapes (\040 for a space).
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 4 <= b.len() {
            let oct = &b[i + 1..i + 4];
            if oct.iter().all(|c| (b'0'..=b'7').contains(c)) {
                let v = oct.iter().fold(0u32, |a, c| a * 8 + u32::from(c - b'0'));
                if let Ok(v) = u8::try_from(v) {
                    out.push(v);
                    i += 4;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            if f.len() < 5 {
                return None;
            }
            Some(Mount {
                dev: f[2].to_string(),
                target: unescape(f[4]),
            })
        })
        .collect()
}

pub fn mounts(host: &dyn Host) -> Vec<Mount> {
    host.read("/proc/self/mountinfo")
        .map(|t| parse_mountinfo(&t))
        .unwrap_or_default()
}

fn trimmed(host: &dyn Host, path: &str) -> Option<String> {
    host.read(path)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn number<T: std::str::FromStr>(host: &dyn Host, path: &str) -> Option<T> {
    trimmed(host, path)?.parse().ok()
}

/// udev properties of a block device ("E:KEY=value" lines in /run/udev/data/b<maj>:<min>).
fn udev(host: &dyn Host, dev: &str, key: &str) -> Option<String> {
    let text = host.read(&format!("/run/udev/data/b{dev}"))?;
    let want = format!("E:{key}=");
    text.lines()
        .find_map(|l| l.strip_prefix(&want))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// "5.0 GT/s PCIe" -> 5.0
pub fn parse_speed(s: &str) -> Option<f32> {
    s.split_whitespace().next()?.parse().ok()
}

fn pcie_link(host: &dyn Host, disk: &str) -> Option<PcieLink> {
    // /sys/block/nvme0n1/device is the NVMe controller; its `device` is the PCI function.
    let base = format!("/sys/block/{disk}/device/device");
    let speed = parse_speed(&trimmed(host, &format!("{base}/current_link_speed"))?)?;
    let width = number(host, &format!("{base}/current_link_width"))?;
    Some(PcieLink {
        speed_gts: speed,
        width,
        max_speed_gts: trimmed(host, &format!("{base}/max_link_speed"))
            .and_then(|s| parse_speed(&s)),
        max_width: number(host, &format!("{base}/max_link_width")),
    })
}

/// The opaque drive id: "drv-" and 16 hex digits of SHA-256 over model, serial and size.
pub fn drive_id(model: &str, serial: &str, size: u64) -> String {
    let mut h = Sha256::new();
    h.update(model.as_bytes());
    h.update([0]);
    h.update(serial.as_bytes());
    h.update([0]);
    h.update(size.to_le_bytes());
    let d = h.finalize();
    let hex: String = d.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("drv-{hex}")
}

/// Kernel disk names that are not physical drives.
fn virtual_disk(name: &str) -> bool {
    [
        "loop",
        "ram",
        "zram",
        "dm-",
        "md",
        "sr",
        "mmcblk0boot",
        "mmcblk1boot",
        "nbd",
    ]
    .iter()
    .any(|p| name.starts_with(p))
        || name.contains("rpmb")
}

pub fn drives(host: &dyn Host, mounts: &[Mount]) -> Vec<Drive> {
    let mut out = Vec::new();
    for name in host.list("/sys/block") {
        if virtual_disk(&name) {
            continue;
        }
        let base = format!("/sys/block/{name}");
        let sectors: u64 = number(host, &format!("{base}/size")).unwrap_or(0);
        if sectors == 0 {
            continue; // an empty card reader slot
        }
        let size = sectors * 512;
        let model = trimmed(host, &format!("{base}/device/model"))
            .or_else(|| trimmed(host, &format!("{base}/device/name")))
            .unwrap_or_default();
        let serial =
            trimmed(host, &format!("{base}/device/serial")).unwrap_or_else(|| name.clone());
        let disk_dev = trimmed(host, &format!("{base}/dev")).unwrap_or_default();

        let mut partitions = Vec::new();
        let mut devs = vec![disk_dev.clone()];
        for entry in host.list(&base) {
            let pbase = format!("{base}/{entry}");
            let Some(num) = number::<u32>(host, &format!("{pbase}/partition")) else {
                continue;
            };
            let pdev = trimmed(host, &format!("{pbase}/dev")).unwrap_or_default();
            let psize = number::<u64>(host, &format!("{pbase}/size")).unwrap_or(0) * 512;
            let pm: Vec<String> = mounts
                .iter()
                .filter(|m| !pdev.is_empty() && m.dev == pdev)
                .map(|m| m.target.clone())
                .collect();
            partitions.push(Partition {
                name: entry.clone(),
                number: num,
                size_bytes: psize,
                fstype: udev(host, &pdev, "ID_FS_TYPE"),
                label: udev(host, &pdev, "ID_FS_LABEL"),
                mounts: pm,
            });
            devs.push(pdev);
        }
        partitions.sort_by_key(|p| p.number);

        let targets: Vec<&str> = mounts
            .iter()
            .filter(|m| devs.iter().any(|d| !d.is_empty() && *d == m.dev))
            .map(|m| m.target.as_str())
            .collect();
        let medium = Medium::of(&name);
        out.push(Drive {
            id: drive_id(&model, &serial, size),
            link: if medium == Medium::Nvme {
                pcie_link(host, &name)
            } else {
                None
            },
            name,
            medium,
            model,
            size_bytes: size,
            table: udev(host, &disk_dev, "ID_PART_TABLE_TYPE"),
            partitions,
            mounted: !targets.is_empty(),
            system: targets.iter().any(|t| is_system_target(t)),
            health: None,
            verdict: Verdict::default(),
        });
    }
    out
}
