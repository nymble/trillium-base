// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! A/B system slots (docs/system-updates.md): which slot runs, where the boot and root file
//! systems sit inside a release image, and what a new slot carries over from the running one.
//! Pure: nothing here reads a device or writes a file.
//!
//! Slot A is boot partition 2 + root partition 4, slot B is boot 3 + root 5, on the layout that
//! [crate::plan] writes. The Pi firmware picks the boot partition from `autoboot.txt` on p1:
//! `boot_partition` under `[all]` normally, the one under `[tryboot]` for a single trial start
//! (`reboot "0 tryboot"`). A trial that does not come up healthy is never committed, so the next
//! start returns to the old slot by itself.

use serde::{Deserialize, Serialize};

use crate::plan::SECTOR;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    A,
    B,
}

impl Slot {
    pub fn other(self) -> Slot {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }
    pub fn boot_partition(self) -> u32 {
        match self {
            Slot::A => 2,
            Slot::B => 3,
        }
    }
    pub fn root_partition(self) -> u32 {
        match self {
            Slot::A => 4,
            Slot::B => 5,
        }
    }
    /// The slot whose boot partition the firmware started from.
    pub fn from_boot_partition(n: u32) -> Option<Slot> {
        match n {
            2 => Some(Slot::A),
            3 => Some(Slot::B),
            _ => None,
        }
    }
}

/// The running A/B system: its disk (kernel name) and slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Running {
    pub disk: String,
    pub slot: Slot,
}

impl Running {
    /// Device node of partition `n` on the running disk.
    pub fn part(&self, n: u32) -> String {
        format!("/dev/{}p{n}", self.disk)
    }
}

/// From the root file system's device (`findmnt -n -o SOURCE /`, e.g. `/dev/nvme0n1p4`): the
/// running slot, or why this is not an A/B system.
pub fn running_from_root(source: &str) -> Result<Running, String> {
    let name = source.trim().trim_start_matches("/dev/");
    let Some(i) = name.rfind('p') else {
        return Err(format!(
            "the system runs from {source}, not from an A/B slot"
        ));
    };
    let (disk, num) = (&name[..i], &name[i + 1..]);
    let disk_ok = (disk.starts_with("nvme") || disk.starts_with("mmcblk"))
        && disk.bytes().all(|b| b.is_ascii_alphanumeric());
    let slot = match num {
        "4" => Some(Slot::A),
        "5" => Some(Slot::B),
        _ => None,
    };
    match (disk_ok, slot) {
        (true, Some(slot)) => Ok(Running {
            disk: disk.to_string(),
            slot,
        }),
        _ => Err(format!(
            "the system runs from {source}, not from an A/B slot: install it on NVMe first"
        )),
    }
}

/// `autoboot.txt` that makes `slot` the normal start and the other slot the trial start.
pub fn autoboot_for(slot: Slot) -> String {
    crate::plan::autoboot_txt(slot.boot_partition())
}

/// The slot that `autoboot.txt` starts normally (`boot_partition` under `[all]`).
pub fn committed_slot(autoboot: &str) -> Option<Slot> {
    let mut section = "all".to_string();
    for l in autoboot.lines() {
        let t = l.trim();
        if t.starts_with('[') && t.ends_with(']') {
            section = t[1..t.len() - 1].to_string();
        } else if section == "all" {
            if let Some(v) = t.strip_prefix("boot_partition=") {
                return v.trim().parse().ok().and_then(Slot::from_boot_partition);
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    Fat,
    Linux,
    Other,
}

/// A partition inside a release image (a whole-disk `.img`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImagePart {
    pub number: u32,
    pub start_sector: u64,
    pub sectors: u64,
    pub kind: PartKind,
}

impl ImagePart {
    pub fn offset(&self) -> u64 {
        self.start_sector * SECTOR
    }
    pub fn bytes(&self) -> u64 {
        self.sectors * SECTOR
    }
}

fn le32(b: &[u8], at: usize) -> u64 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as u64
}

fn le64(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

const GUID_FAT: [u8; 16] = [
    0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7,
];
const GUID_LINUX: [u8; 16] = [
    0xaf, 0x3d, 0xc6, 0x0f, 0x83, 0x84, 0x72, 0x47, 0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4,
];

/// The partitions of a disk image, from its first sectors (at least 34 for a GPT, 1 for MBR).
/// Release images are MBR with a FAT boot partition and an ext4 root (rpi-image-gen); a GPT is
/// read too.
pub fn image_partitions(head: &[u8]) -> Result<Vec<ImagePart>, String> {
    if head.len() < 512 || head[510] != 0x55 || head[511] != 0xaa {
        return Err("not a disk image (no partition table signature)".into());
    }
    let mbr: Vec<(u8, u64, u64)> = (0..4)
        .map(|i| {
            let e = 446 + 16 * i;
            (head[e + 4], le32(head, e + 8), le32(head, e + 12))
        })
        .collect();
    if mbr[0].0 == 0xee {
        return gpt_partitions(head);
    }
    let mut out = Vec::new();
    for (i, (ty, start, n)) in mbr.into_iter().enumerate() {
        if ty == 0 || n == 0 {
            continue;
        }
        let kind = match ty {
            0x0b | 0x0c | 0x0e => PartKind::Fat,
            0x83 => PartKind::Linux,
            _ => PartKind::Other,
        };
        out.push(ImagePart {
            number: i as u32 + 1,
            start_sector: start,
            sectors: n,
            kind,
        });
    }
    Ok(out)
}

fn gpt_partitions(head: &[u8]) -> Result<Vec<ImagePart>, String> {
    let h = 512;
    if head.len() < 1024 || &head[h..h + 8] != b"EFI PART" {
        return Err("protective MBR but no GPT header".into());
    }
    let entries_lba = le64(head, h + 72);
    let count = le32(head, h + 80) as usize;
    let size = le32(head, h + 84) as usize;
    if size < 128 || count > 256 {
        return Err("unexpected GPT entry layout".into());
    }
    let mut out = Vec::new();
    for i in 0..count {
        let at = entries_lba as usize * 512 + i * size;
        if at + 128 > head.len() {
            break;
        }
        let e = &head[at..at + 128];
        if e[..16].iter().all(|&b| b == 0) {
            continue;
        }
        let first = le64(e, 32);
        let last = le64(e, 40);
        let kind = if e[..16] == GUID_FAT {
            PartKind::Fat
        } else if e[..16] == GUID_LINUX {
            PartKind::Linux
        } else {
            PartKind::Other
        };
        out.push(ImagePart {
            number: i as u32 + 1,
            start_sector: first,
            sectors: last + 1 - first,
            kind,
        });
    }
    Ok(out)
}

/// The boot (first FAT) and root (first Linux) partitions of a release image.
pub fn image_boot_and_root(parts: &[ImagePart]) -> Result<(ImagePart, ImagePart), String> {
    let boot = parts
        .iter()
        .find(|p| p.kind == PartKind::Fat)
        .ok_or("the image has no FAT boot partition")?;
    let root = parts
        .iter()
        .find(|p| p.kind == PartKind::Linux)
        .ok_or("the image has no Linux root partition")?;
    Ok((*boot, *root))
}

/// Per-unit files a new slot takes from the running one. The rest of the slot is the release.
/// Identity (machine id, host name, SSH host keys and authorized keys), the console's paired
/// devices and settings, and the drive and library configuration. Paths are absolute in the
/// running system and copied to the same place in the new slot.
pub const CARRY_OVER: &[&str] = &[
    "/etc/machine-id",
    "/etc/hostname",
    "/etc/hosts",
    "/etc/ssh/ssh_host_ed25519_key",
    "/etc/ssh/ssh_host_ed25519_key.pub",
    "/etc/ssh/ssh_host_ecdsa_key",
    "/etc/ssh/ssh_host_ecdsa_key.pub",
    "/etc/ssh/ssh_host_rsa_key",
    "/etc/ssh/ssh_host_rsa_key.pub",
    "/etc/avahi/services/tbase-console.service",
    "/etc/fstab.d",
    "/etc/udisks2",
    "/var/lib/tbase-priv",
    "/var/lib/trillium-base",
    "/var/lib/systemd/linger",
    "/etc/systemd/system/tbased.service",
    "/etc/systemd/system/tbase-privd.service",
    "/etc/systemd/system/tbase-privd.socket",
    "/etc/systemd/system/multi-user.target.wants/tbased.service",
    "/etc/systemd/system/sockets.target.wants/tbase-privd.socket",
    "/etc/sudoers.d",
    // Network library credentials (root only) written by tbase-library-helper.
    "/etc/trillium-base",
];

/// Files picked by name pattern inside a directory, copied to the same directory in the new
/// slot: the network library mounts (`mnt-net-<id>.mount`/`.automount`, from
/// tbase-library-helper) and the links that enable them at boot.
pub const CARRY_MATCHING: &[(&str, &str)] = &[
    ("/etc/systemd/system", "mnt-net-*"),
    ("/etc/systemd/system/multi-user.target.wants", "mnt-net-*"),
];

/// Directories that become exactly what the running system has (files the release put there
/// are removed): the console's state, and the old account's SSH keys and user units (where
/// privilege separation masked the image's own console).
pub const CARRY_EXACT: &[&str] = &[
    "/var/lib/tbase",
    "/home/lab/.ssh",
    "/home/lab/.config/systemd/user",
];

/// Account files: the release's own entries stay, and the running system's accounts that the
/// release does not have (the console's account `tbase`) are added by [merge_accounts].
pub const MERGE_ACCOUNTS: &[&str] = &["/etc/passwd", "/etc/group", "/etc/shadow", "/etc/gshadow"];

/// Merge an account file (passwd, group, shadow or gshadow: colon-separated, name first).
/// Every line of `release` stays. A name only in `running` is added. For group files (`group`
/// true), members of a group present in both are joined, so `tbase` keeps its `audio` and
/// other memberships. For passwd and group, an added entry whose id the release already gives
/// to another name is refused: the update stops instead of sharing an id.
pub fn merge_accounts(
    release: &str,
    running: &str,
    group: bool,
    id_field: Option<usize>,
) -> Result<String, String> {
    let fields = |l: &str| l.split(':').map(str::to_string).collect::<Vec<String>>();
    let mut out: Vec<Vec<String>> = release
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(fields)
        .collect();
    for l in running
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let f = fields(l);
        let name = f[0].clone();
        if let Some(have) = out.iter_mut().find(|x| x[0] == name) {
            // Group membership is the last field of group and gshadow.
            if group && have.len() == f.len() && !f.is_empty() {
                let last = f.len() - 1;
                let mut members: Vec<String> = have[last]
                    .split(',')
                    .filter(|m| !m.is_empty())
                    .map(str::to_string)
                    .collect();
                for m in f[last].split(',').filter(|m| !m.is_empty()) {
                    if !members.iter().any(|x| x == m) {
                        members.push(m.to_string());
                    }
                }
                have[last] = members.join(",");
            }
            continue;
        }
        if let Some(i) = id_field {
            if let Some(id) = f.get(i) {
                if let Some(other) = out.iter().find(|x| x.get(i) == Some(id)) {
                    return Err(format!(
                        "id {id} of {name} is {} in the new release",
                        other[0]
                    ));
                }
            }
        }
        out.push(f);
    }
    let mut s: String = out
        .iter()
        .map(|f| f.join(":"))
        .collect::<Vec<_>>()
        .join("\n");
    s.push('\n');
    Ok(s)
}

/// Copy up to `n` bytes; fewer only at the end of the stream.
fn copy_n(r: &mut dyn std::io::Read, n: u64, w: &mut dyn std::io::Write) -> Result<u64, String> {
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    while done < n {
        let want = ((n - done) as usize).min(buf.len());
        let got = match r.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        };
        w.write_all(&buf[..got]).map_err(|e| e.to_string())?;
        done += got as u64;
    }
    Ok(done)
}

/// Copy the boot and root partitions out of a decompressed image stream, in one pass. The
/// image must hold boot before root (rpi-image-gen does). Returns the bytes written to each.
pub fn split_image(
    r: &mut dyn std::io::Read,
    boot: ImagePart,
    root: ImagePart,
    boot_out: &mut dyn std::io::Write,
    root_out: &mut dyn std::io::Write,
) -> Result<(u64, u64), String> {
    if boot.offset() + boot.bytes() > root.offset() {
        return Err(
            "the image's root partition comes before or overlaps its boot partition".into(),
        );
    }
    let mut at = 0u64;
    let skip_to = |r: &mut dyn std::io::Read, at: &mut u64, to: u64| -> Result<(), String> {
        let n = copy_n(r, to - *at, &mut std::io::sink())?;
        *at += n;
        if *at != to {
            return Err("the image ended early".into());
        }
        Ok(())
    };
    let copy = |r: &mut dyn std::io::Read,
                at: &mut u64,
                n: u64,
                w: &mut dyn std::io::Write|
     -> Result<u64, String> {
        let got = copy_n(r, n, w)?;
        *at += got;
        if got != n {
            return Err("the image ended inside a partition".into());
        }
        Ok(got)
    };
    skip_to(r, &mut at, boot.offset())?;
    let b = copy(r, &mut at, boot.bytes(), boot_out)?;
    skip_to(r, &mut at, root.offset())?;
    let rt = copy(r, &mut at, root.bytes(), root_out)?;
    Ok((b, rt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_and_autoboot() {
        assert_eq!(Slot::A.other(), Slot::B);
        assert_eq!((Slot::B.boot_partition(), Slot::B.root_partition()), (3, 5));
        assert_eq!(Slot::from_boot_partition(2), Some(Slot::A));
        assert_eq!(Slot::from_boot_partition(1), None);
        assert_eq!(committed_slot(&autoboot_for(Slot::B)), Some(Slot::B));
        assert_eq!(committed_slot(&autoboot_for(Slot::A)), Some(Slot::A));
        // The [tryboot] line is the other slot and never counts as the committed one.
        assert_eq!(
            committed_slot("[tryboot]\nboot_partition=3\n[all]\nboot_partition=2\n"),
            Some(Slot::A)
        );
        assert_eq!(committed_slot("nothing"), None);
    }

    fn mbr(parts: &[(u8, u32, u32)]) -> Vec<u8> {
        let mut b = vec![0u8; 512];
        for (i, (ty, start, n)) in parts.iter().enumerate() {
            let e = 446 + 16 * i;
            b[e + 4] = *ty;
            b[e + 8..e + 12].copy_from_slice(&start.to_le_bytes());
            b[e + 12..e + 16].copy_from_slice(&n.to_le_bytes());
        }
        b[510] = 0x55;
        b[511] = 0xaa;
        b
    }

    #[test]
    fn reads_a_release_image_table() {
        // rpi-image-gen: FAT boot at 8192, ext4 root after it.
        let p = image_partitions(&mbr(&[(0x0c, 8192, 1048576), (0x83, 1056768, 4000000)])).unwrap();
        assert_eq!(p.len(), 2);
        let (boot, root) = image_boot_and_root(&p).unwrap();
        assert_eq!(
            (boot.number, boot.offset(), boot.bytes()),
            (1, 8192 * 512, 1048576 * 512)
        );
        assert_eq!((root.number, root.kind), (2, PartKind::Linux));
        assert!(image_partitions(&[0u8; 512]).is_err());
        assert!(
            image_boot_and_root(&image_partitions(&mbr(&[(0x83, 2048, 10)])).unwrap()).is_err()
        );
    }

    #[test]
    fn reads_a_gpt_image_table() {
        let mut b = mbr(&[(0xee, 1, 0xffff_ffff)]);
        b.resize(34 * 512, 0);
        b[512..520].copy_from_slice(b"EFI PART");
        b[512 + 72..512 + 80].copy_from_slice(&2u64.to_le_bytes());
        b[512 + 80..512 + 84].copy_from_slice(&128u32.to_le_bytes());
        b[512 + 84..512 + 88].copy_from_slice(&128u32.to_le_bytes());
        let ent = |b: &mut Vec<u8>, i: usize, g: [u8; 16], first: u64, last: u64| {
            let at = 1024 + i * 128;
            b[at..at + 16].copy_from_slice(&g);
            b[at + 32..at + 40].copy_from_slice(&first.to_le_bytes());
            b[at + 40..at + 48].copy_from_slice(&last.to_le_bytes());
        };
        ent(&mut b, 0, GUID_FAT, 2048, 4095);
        ent(&mut b, 1, GUID_LINUX, 4096, 8191);
        let p = image_partitions(&b).unwrap();
        let (boot, root) = image_boot_and_root(&p).unwrap();
        assert_eq!((boot.start_sector, boot.sectors), (2048, 2048));
        assert_eq!((root.number, root.sectors), (2, 4096));
    }

    #[test]
    fn finds_the_running_slot() {
        let r = running_from_root("/dev/nvme0n1p5\n").unwrap();
        assert_eq!((r.disk.as_str(), r.slot), ("nvme0n1", Slot::B));
        assert_eq!(r.part(1), "/dev/nvme0n1p1");
        assert_eq!(running_from_root("/dev/mmcblk0p4").unwrap().slot, Slot::A);
        // The single-root SD image (p2) and odd devices are not A/B.
        for bad in [
            "/dev/mmcblk0p2",
            "/dev/sda4",
            "/dev/root",
            "overlay",
            "/dev/nvme0n1p4/x",
        ] {
            assert!(running_from_root(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn splits_an_image_stream() {
        let boot = ImagePart {
            number: 1,
            start_sector: 2,
            sectors: 2,
            kind: PartKind::Fat,
        };
        let root = ImagePart {
            number: 2,
            start_sector: 5,
            sectors: 3,
            kind: PartKind::Linux,
        };
        let mut img = vec![0u8; 9 * 512];
        img[2 * 512..4 * 512].fill(b'b');
        img[5 * 512..8 * 512].fill(b'r');
        let (mut bo, mut ro) = (Vec::new(), Vec::new());
        let n = split_image(&mut img.as_slice(), boot, root, &mut bo, &mut ro).unwrap();
        assert_eq!(n, (1024, 1536));
        assert!(bo.iter().all(|&x| x == b'b') && ro.iter().all(|&x| x == b'r'));
        // Truncated, or root before boot: refused.
        let short = &img[..6 * 512];
        assert!(split_image(
            &mut &short[..],
            boot,
            root,
            &mut Vec::new(),
            &mut Vec::new()
        )
        .is_err());
        assert!(split_image(
            &mut img.as_slice(),
            root,
            boot,
            &mut Vec::new(),
            &mut Vec::new()
        )
        .is_err());
    }

    #[test]
    fn accounts_keep_the_release_and_add_the_console_account() {
        let rel = "root:x:0:0:root:/root:/bin/bash\nnewsvc:x:991:991::/:/usr/sbin/nologin\n";
        let run =
            "root:x:0:0:root:/root:/bin/bash\ntbase:x:990:990::/var/lib/tbase:/usr/sbin/nologin\n";
        let m = merge_accounts(rel, run, false, Some(2)).unwrap();
        assert!(m.contains("newsvc:x:991") && m.contains("tbase:x:990"));
        assert_eq!(m.lines().filter(|l| l.starts_with("root:")).count(), 1);
        // The same id under another name stops the update.
        let clash = "root:x:0:0:root:/root:/bin/bash\nnewsvc:x:990:990::/:/usr/sbin/nologin\n";
        assert!(merge_accounts(clash, run, false, Some(2)).is_err());
        // Group members are joined.
        let g = merge_accounts(
            "audio:x:29:pipewire\n",
            "audio:x:29:lab,tbase\ntbase:x:990:\n",
            true,
            Some(2),
        )
        .unwrap();
        assert!(g.contains("audio:x:29:pipewire,lab,tbase"), "{g}");
        assert!(g.contains("tbase:x:990:"));
    }
}
