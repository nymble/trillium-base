// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The install plan for one drive: the GPT A/B layout in sectors, what it erases, and a hash
//! that ties a later start request to exactly this drive as it was seen (docs/system-drive.md).
//! Pure: computing a plan reads nothing and writes nothing.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::disks::{Drive, Medium};
use crate::verdict::{Layout, VerdictState};

/// 512-byte sectors.
pub const SECTOR: u64 = 512;
/// Partitions start on 1 MiB boundaries.
pub const ALIGN: u64 = 2048;
/// The backup GPT at the end of the disk.
pub const GPT_TAIL: u64 = 34;

pub const TYPE_FAT: &str = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7";
pub const TYPE_LINUX: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Fs {
    Vfat,
    Ext4,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanPart {
    pub number: u32,
    /// File system and GPT partition label.
    pub label: String,
    pub fs: Fs,
    pub start_sector: u64,
    pub size_sectors: u64,
    /// What it is for, in plain words.
    pub purpose: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub drive_id: String,
    /// Kernel name (nvme0n1); the device node is /dev/<name>.
    pub drive_name: String,
    pub model: String,
    pub size_bytes: u64,
    pub layout: Layout,
    pub partitions: Vec<PlanPart>,
    /// What is on the drive now and will be erased, one line per partition. Empty for a
    /// blank drive. A non-empty list needs the typed ERASE confirmation.
    pub erases: Vec<String>,
    /// Bootloader changes the install makes.
    pub boot_changes: Vec<String>,
    /// SHA-256 over everything above. A start request must quote it.
    pub hash: String,
}

impl Plan {
    pub fn needs_erase_confirmation(&self) -> bool {
        !self.erases.is_empty()
    }
    pub fn device(&self) -> String {
        format!("/dev/{}", self.drive_name)
    }
    /// The kernel name of partition N (nvme0n1 -> nvme0n1p4).
    pub fn part_name(&self, n: u32) -> String {
        format!("{}p{n}", self.drive_name)
    }
    pub fn part(&self, label: &str) -> Option<&PlanPart> {
        self.partitions.iter().find(|p| p.label == label)
    }
}

pub const LABEL_CONFIG: &str = "TBCONFIG";
pub const LABEL_BOOT_A: &str = "TBBOOTA";
pub const LABEL_BOOT_B: &str = "TBBOOTB";
pub const LABEL_ROOT_A: &str = "tbase-rootA";
pub const LABEL_ROOT_B: &str = "tbase-rootB";
pub const LABEL_DATA: &str = "tbase-data";

fn sectors(bytes: u64) -> u64 {
    bytes.div_ceil(SECTOR).div_ceil(ALIGN) * ALIGN
}

/// The plan for `d`, or why there cannot be one.
pub fn plan(d: &Drive, layout: &Layout, boot_changes: Vec<String>) -> Result<Plan, String> {
    if d.medium != Medium::Nvme {
        return Err(format!("{} is not an NVMe drive", d.name));
    }
    if !crate::health::valid_nvme_name(&d.name) {
        return Err(format!("{} is not a whole NVMe disk", d.name));
    }
    match d.verdict.state {
        VerdictState::Ready | VerdictState::SlowLink | VerdictState::HealthWarning => {}
        _ => {
            return Err(format!(
                "{} cannot be used: {}",
                d.name,
                d.verdict.reasons.join("; ")
            ))
        }
    }
    let total = d.size_bytes / SECTOR;
    let rows: [(&str, Fs, u64, &str); 5] = [
        (
            LABEL_CONFIG,
            Fs::Vfat,
            layout.config_bytes,
            "autoboot.txt: which slot starts",
        ),
        (
            LABEL_BOOT_A,
            Fs::Vfat,
            layout.boot_bytes,
            "kernel and settings of system A",
        ),
        (
            LABEL_BOOT_B,
            Fs::Vfat,
            layout.boot_bytes,
            "kernel and settings of system B",
        ),
        (
            LABEL_ROOT_A,
            Fs::Ext4,
            layout.slot_bytes,
            "system A (a copy of the running system)",
        ),
        (
            LABEL_ROOT_B,
            Fs::Ext4,
            layout.slot_bytes,
            "system B (empty until an A/B update)",
        ),
    ];
    let mut parts = Vec::new();
    let mut at = ALIGN;
    for (i, (label, fs, bytes, purpose)) in rows.iter().enumerate() {
        let n = sectors(*bytes);
        parts.push(PlanPart {
            number: i as u32 + 1,
            label: (*label).into(),
            fs: *fs,
            start_sector: at,
            size_sectors: n,
            purpose: (*purpose).into(),
        });
        at += n;
    }
    let end = total.saturating_sub(GPT_TAIL) / ALIGN * ALIGN;
    if end <= at || (end - at) * SECTOR < layout.min_data_bytes {
        return Err(format!("{} is too small for this layout", d.name));
    }
    parts.push(PlanPart {
        number: 6,
        label: LABEL_DATA.into(),
        fs: Fs::Ext4,
        start_sector: at,
        size_sectors: end - at,
        purpose: "/data: everything the unit writes".into(),
    });
    let erases = d
        .partitions
        .iter()
        .map(|p| {
            format!(
                "{} {} MiB {} {}",
                p.name,
                p.size_bytes / (1024 * 1024),
                p.fstype.as_deref().unwrap_or("unknown"),
                p.label.as_deref().unwrap_or("")
            )
            .trim_end()
            .to_string()
        })
        .collect();
    let mut p = Plan {
        drive_id: d.id.clone(),
        drive_name: d.name.clone(),
        model: d.model.clone(),
        size_bytes: d.size_bytes,
        layout: *layout,
        partitions: parts,
        erases,
        boot_changes,
        hash: String::new(),
    };
    p.hash = plan_hash(&p);
    Ok(p)
}

pub fn plan_hash(p: &Plan) -> String {
    let mut c = p.clone();
    c.hash = String::new();
    let mut h = Sha256::new();
    h.update(serde_json::to_vec(&c).unwrap_or_default());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Input for `sfdisk`: a GPT with the plan's partitions and the given partition GUIDs.
pub fn sfdisk_script(p: &Plan, disk_guid: &str, part_guids: &[String]) -> String {
    let mut s = format!("label: gpt\nlabel-id: {disk_guid}\nunit: sectors\nfirst-lba: {ALIGN}\n\n");
    for (i, part) in p.partitions.iter().enumerate() {
        let ty = match part.fs {
            Fs::Vfat => TYPE_FAT,
            Fs::Ext4 => TYPE_LINUX,
        };
        s.push_str(&format!(
            "start={}, size={}, type={ty}, uuid={}, name=\"{}\"\n",
            part.start_sector,
            part.size_sectors,
            part_guids.get(i).map(String::as_str).unwrap_or(""),
            part.label
        ));
    }
    s
}

/// autoboot.txt for the config partition: slot A by default, slot B for one tryboot.
pub fn autoboot_txt(default_slot_partition: u32) -> String {
    let other = if default_slot_partition == 2 { 3 } else { 2 };
    format!(
        "# Written by tbase-privd install (docs/system-drive.md). Which boot partition starts.\n\
         [all]\ntryboot_a_b=1\nboot_partition={default_slot_partition}\n[tryboot]\nboot_partition={other}\n"
    )
}

/// A random GUID (version 4) from 16 random bytes.
pub fn guid_from(b: [u8; 16]) -> String {
    let mut b = b;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        h[0..4].concat(),
        h[4..6].concat(),
        h[6..8].concat(),
        h[8..10].concat(),
        h[10..16].concat()
    )
}

/// Rewrite `root=` in a cmdline.txt (one line) to the given PARTUUID; add rootwait.
pub fn cmdline_with_root(cmdline: &str, partuuid: &str) -> String {
    let mut words: Vec<String> = cmdline
        .split_whitespace()
        .filter(|w| !w.starts_with("root=") && !w.starts_with("init=/usr/lib/raspberrypi-sys-mods"))
        .map(str::to_string)
        .collect();
    words.insert(0, format!("root=PARTUUID={partuuid}"));
    if !words.iter().any(|w| w == "rootwait") {
        words.push("rootwait".into());
    }
    words.join(" ") + "\n"
}

/// Rewrite fstab for the NVMe copy: /, /boot/firmware and /data on the new partitions.
pub fn fstab_for(old: &str, root: &str, boot: &str, data: &str) -> String {
    let mut out = String::new();
    for line in old.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if line.trim_start().starts_with('#') || f.len() < 2 {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        match f[1] {
            "/" | "/boot/firmware" | "/data" => continue,
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out.push_str(&format!(
        "PARTUUID={root}  /  ext4  defaults,noatime  0  1\n\
         PARTUUID={boot}  /boot/firmware  vfat  defaults,noatime  0  2\n\
         PARTUUID={data}  /data  ext4  defaults,noatime,commit=60,nofail  0  2\n"
    ));
    out
}

/// The bootloader configuration with BOOT_ORDER and PCIE_PROBE set in the [all] section
/// (everything else kept, including other sections).
pub fn eeprom_config_with(old: &str, boot_order: &str, pcie_probe: bool) -> String {
    let mut out = Vec::new();
    let mut in_all = true;
    let mut done_order = false;
    let mut done_probe = false;
    let flush = |out: &mut Vec<String>, done_order: &mut bool, done_probe: &mut bool| {
        if !*done_order {
            out.push(format!("BOOT_ORDER={boot_order}"));
            *done_order = true;
        }
        if !*done_probe {
            out.push(format!("PCIE_PROBE={}", u8::from(pcie_probe)));
            *done_probe = true;
        }
    };
    for line in old.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_all && t != "[all]" {
                flush(&mut out, &mut done_order, &mut done_probe);
            }
            in_all = t == "[all]";
            out.push(line.to_string());
            continue;
        }
        if in_all {
            if let Some((k, _)) = t.split_once('=') {
                match k.trim() {
                    "BOOT_ORDER" => {
                        if !done_order {
                            out.push(format!("BOOT_ORDER={boot_order}"));
                            done_order = true;
                        }
                        continue;
                    }
                    "PCIE_PROBE" => {
                        if !done_probe {
                            out.push(format!("PCIE_PROBE={}", u8::from(pcie_probe)));
                            done_probe = true;
                        }
                        continue;
                    }
                    _ => {}
                }
            }
        }
        out.push(line.to_string());
    }
    if in_all {
        flush(&mut out, &mut done_order, &mut done_probe);
    } else if !done_order || !done_probe {
        out.push("[all]".into());
        flush(&mut out, &mut done_order, &mut done_probe);
    }
    out.join("\n") + "\n"
}
