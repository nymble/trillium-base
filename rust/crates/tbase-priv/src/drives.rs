// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Which drives the console may manage. The drive helper acts on any connected filesystem
//! named by UUID, so the daemon decides first: a filesystem is out of bounds if it sits on the
//! disk the system boots from, is mounted anywhere but a managed mount point, or has an
//! /etc/fstab line for a system path. Managing the boot disk's partitions, or releasing the
//! root filesystem from fstab, would let a compromised console stop the machine from booting.

use std::collections::BTreeSet;
use std::process::Command;

use crate::valid_managed_path;

/// What we know about one filesystem, gathered by the caller.
#[derive(Debug, Default, Clone)]
pub struct Facts {
    /// Name of the disk the filesystem lives on (sda for sda1), when it is connected.
    pub disk: Option<String>,
    /// Where it is mounted now.
    pub mounts: Vec<String>,
    /// Mount points of its /etc/fstab lines.
    pub fstab_targets: Vec<String>,
}

/// The decision, separate from gathering the facts so that it can be tested.
pub fn decide(facts: &Facts, system_disks: &BTreeSet<String>) -> Result<(), String> {
    if let Some(d) = &facts.disk {
        if system_disks.contains(d) {
            return Err(format!("that filesystem is on the system disk ({d})"));
        }
    }
    if let Some(m) = facts.mounts.iter().find(|m| !valid_managed_path(m)) {
        return Err(format!(
            "that filesystem is mounted at {m}, not a managed mount point"
        ));
    }
    if let Some(t) = facts.fstab_targets.iter().find(|t| !valid_managed_path(t)) {
        return Err(format!(
            "that filesystem has an fstab entry for {t}, not a managed mount point"
        ));
    }
    Ok(())
}

fn out(prog: &str, args: &[&str]) -> String {
    Command::new(prog)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Parent disk of a block device path (/dev/sda1 -> sda; a whole disk is its own).
fn disk_of(dev: &str) -> Option<String> {
    let base = dev.rsplit('/').next()?.to_string();
    let p = out("/usr/bin/lsblk", &["-no", "PKNAME", dev]);
    let p = p.lines().next().unwrap_or("").trim().to_string();
    Some(if p.is_empty() { base } else { p })
}

/// Disks that hold the running system: whatever backs / and /boot*, /usr, /var, /home, /etc,
/// /opt, and swap.
pub fn system_disks() -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for line in out("/usr/bin/findmnt", &["-rn", "-o", "SOURCE,TARGET"]).lines() {
        let mut f = line.split_whitespace();
        let (Some(src), Some(tgt)) = (f.next(), f.next()) else {
            continue;
        };
        let sys = tgt == "/"
            || tgt.starts_with("/boot")
            || ["/usr", "/var", "/home", "/etc", "/opt"]
                .iter()
                .any(|p| tgt == *p || tgt.starts_with(&format!("{p}/")));
        if sys && src.starts_with("/dev/") {
            if let Some(d) = disk_of(src) {
                set.insert(d);
            }
        }
    }
    if let Ok(s) = std::fs::read_to_string("/proc/swaps") {
        for l in s.lines().skip(1) {
            if let Some(dev) = l
                .split_whitespace()
                .next()
                .filter(|d| d.starts_with("/dev/"))
            {
                if let Some(d) = disk_of(dev) {
                    set.insert(d);
                }
            }
        }
    }
    set
}

/// Gather the facts about a filesystem UUID (already syntax-checked).
pub fn facts_for(uuid: &str) -> Facts {
    let mut f = Facts::default();
    if let Ok(dev) = std::fs::canonicalize(format!("/dev/disk/by-uuid/{uuid}")) {
        let dev = dev.to_string_lossy().into_owned();
        f.disk = disk_of(&dev);
        f.mounts = out("/usr/bin/findmnt", &["-rn", "-S", &dev, "-o", "TARGET"])
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
    }
    if let Ok(t) = std::fs::read_to_string("/etc/fstab") {
        let key = format!("UUID={uuid}");
        for l in t.lines() {
            let mut w = l.split_whitespace();
            if let (Some(a), Some(target)) = (w.next(), w.next()) {
                if !a.starts_with('#') && a == key {
                    f.fstab_targets.push(target.to_string());
                }
            }
        }
    }
    f
}

/// The check the daemon runs before it hands a UUID to the drive helper.
pub fn check_uuid(uuid: &str) -> Result<(), String> {
    decide(&facts_for(uuid), &system_disks())
}
