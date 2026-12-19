// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! What the unit started from (the bootloader's device-tree report and the root mount) and
//! how the bootloader EEPROM is configured.

use serde::{Deserialize, Serialize};

use crate::disks::{Drive, Medium, Mount};
use crate::{Host, Program};

/// Where the bootloader reports its decisions (Raspberry Pi 4 and 5).
pub const CHOSEN: &str = "/proc/device-tree/chosen/bootloader";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BootSource {
    /// The disk that holds the running root file system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub medium: Option<Medium>,
    /// The bootloader's boot mode, decoded (sd, nvme, usb, network, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// The boot partition the bootloader used (2 or 3 under A/B).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<u32>,
    /// This boot is a one-time tryboot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tryboot: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Bootloader {
    /// First line of `vcgencmd bootloader_version` (the build date).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The build time, seconds since 1970, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_order: Option<String>,
    /// The order decoded, first tried first ("nvme", "sd", "usb", ...).
    pub boot_order_sources: Vec<String>,
    /// PCIE_PROBE=1: probe PCIe for drives without a HAT+ EEPROM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcie_probe: Option<bool>,
}

impl Bootloader {
    pub fn nvme_first(&self) -> bool {
        self.boot_order_sources.first().map(String::as_str) == Some("nvme")
    }
}

/// One boot mode digit, as BOOT_ORDER and the device tree number them.
pub fn mode_name(d: u32) -> Option<&'static str> {
    Some(match d {
        0x1 => "sd",
        0x2 => "network",
        0x3 => "rpiboot",
        0x4 => "usb",
        0x5 => "bcm-usb",
        0x6 => "nvme",
        0x7 => "http",
        0xe => "stop",
        0xf => "restart",
        _ => return None,
    })
}

/// BOOT_ORDER is read from the least significant digit: 0xf416 tries NVMe, then USB, then
/// SD, then starts over. "restart" ends the list.
pub fn decode_boot_order(v: &str) -> Vec<String> {
    let hex = v.trim().trim_start_matches("0x").trim_start_matches("0X");
    let Ok(mut n) = u32::from_str_radix(hex, 16) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while n != 0 {
        let d = n & 0xf;
        n >>= 4;
        match mode_name(d) {
            Some("restart") => break,
            Some(name) => out.push(name.to_string()),
            None => out.push(format!("unknown-{d:x}")),
        }
    }
    out
}

/// `rpi-eeprom-config` output: KEY=value lines under [all] (other sections are ignored).
pub fn parse_eeprom_config(text: &str) -> (Option<String>, Option<bool>) {
    let mut order = None;
    let mut probe = None;
    let mut in_all = true;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_all = l == "[all]";
            continue;
        }
        if !in_all || l.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            match k.trim() {
                "BOOT_ORDER" => order = Some(v.trim().to_string()),
                "PCIE_PROBE" => probe = Some(v.trim() == "1"),
                _ => {}
            }
        }
    }
    (order, probe)
}

/// `vcgencmd bootloader_version`: the date line, then "timestamp N".
pub fn parse_version(text: &str) -> (Option<String>, Option<u64>) {
    let first = text
        .lines()
        .next()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.starts_with("error"));
    let ts = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("timestamp "))
        .and_then(|n| n.trim().parse().ok());
    (first, ts)
}

pub fn bootloader(host: &dyn Host) -> Bootloader {
    let (boot_order, pcie_probe) = host
        .run(Program::RpiEepromConfig, &[])
        .map(|t| parse_eeprom_config(&t))
        .unwrap_or((None, None));
    let (version, timestamp) = host
        .run(Program::Vcgencmd, &["bootloader_version"])
        .map(|t| parse_version(&t))
        .unwrap_or((None, None));
    Bootloader {
        version,
        timestamp,
        boot_order_sources: boot_order
            .as_deref()
            .map(decode_boot_order)
            .unwrap_or_default(),
        boot_order,
        pcie_probe,
    }
}

/// A device-tree cell: a big-endian u32.
fn dt_u32(host: &dyn Host, prop: &str) -> Option<u32> {
    let b = host.read_bytes(&format!("{CHOSEN}/{prop}"))?;
    let a: [u8; 4] = b.get(..4)?.try_into().ok()?;
    Some(u32::from_be_bytes(a))
}

pub fn boot_source(host: &dyn Host, drives: &[Drive], mounts: &[Mount]) -> BootSource {
    let root_dev = mounts
        .iter()
        .rev()
        .find(|m| m.target == "/")
        .map(|m| &m.dev);
    let root_disk = root_dev.and_then(|dev| {
        drives.iter().find(|d| {
            d.partitions.iter().any(|p| {
                host.read(&format!("/sys/block/{}/{}/dev", d.name, p.name))
                    .is_some_and(|s| s.trim() == dev)
            }) || host
                .read(&format!("/sys/block/{}/dev", d.name))
                .is_some_and(|s| s.trim() == dev)
        })
    });
    BootSource {
        disk: root_disk.map(|d| d.name.clone()),
        medium: root_disk.map(|d| d.medium),
        mode: dt_u32(host, "boot-mode")
            .and_then(mode_name)
            .map(str::to_string),
        partition: dt_u32(host, "partition"),
        tryboot: dt_u32(host, "tryboot").map(|v| v != 0),
    }
}
