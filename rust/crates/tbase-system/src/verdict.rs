// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Is a drive fit to hold the A/B system layout? One plain verdict per drive, with reasons.

use serde::{Deserialize, Serialize};

use crate::bootloader::Bootloader;
use crate::disks::{Drive, Medium};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

/// The A/B system layout (docs/system-drive.md): config, two boot partitions, two system
/// slots and /data.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Layout {
    pub config_bytes: u64,
    pub boot_bytes: u64,
    pub slot_bytes: u64,
    pub min_data_bytes: u64,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            config_bytes: 64 * MIB,
            boot_bytes: 512 * MIB,
            slot_bytes: 10 * GIB,
            min_data_bytes: 4 * GIB,
        }
    }
}

impl Layout {
    /// Smallest drive the layout fits on, with 1 MiB alignment at the start and room for the
    /// backup GPT at the end.
    pub fn min_drive_bytes(&self) -> u64 {
        self.config_bytes
            + 2 * self.boot_bytes
            + 2 * self.slot_bytes
            + self.min_data_bytes
            + 2 * MIB
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VerdictState {
    /// Fit to install on.
    Ready,
    /// Works, but the PCIe link is slower than it should be.
    SlowLink,
    /// Works today, but SMART reports a problem worth knowing before trusting it.
    HealthWarning,
    /// Do not install on it.
    NotUsable,
    /// It holds the running system.
    System,
    /// Not an NVMe drive: shown for information only.
    #[default]
    NotApplicable,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Verdict {
    pub state: VerdictState,
    /// Why, in plain words; empty for Ready.
    pub reasons: Vec<String>,
}

/// The Pi 5's external PCIe connector runs at Gen 2 (5 GT/s) by default.
pub const EXPECTED_GTS: f32 = 5.0;
/// Above this the drive is running hot.
pub const HOT_C: i64 = 70;
/// Above this much of its rated life used, a drive is worn.
pub const WORN_PCT: u64 = 90;

pub fn judge(d: &Drive, layout: &Layout) -> Verdict {
    if d.system {
        return Verdict {
            state: VerdictState::System,
            reasons: vec!["the running system is on this drive".into()],
        };
    }
    if d.medium != Medium::Nvme {
        return Verdict::default();
    }
    let mut blocking = Vec::new();
    let mut health = Vec::new();
    let mut slow = Vec::new();

    if d.size_bytes < layout.min_drive_bytes() {
        blocking.push(format!(
            "too small: {} GiB, the layout needs at least {} GiB",
            d.size_bytes / GIB,
            layout.min_drive_bytes().div_ceil(GIB)
        ));
    }
    if d.mounted {
        blocking.push("it is in use (mounted); eject it first".into());
    }
    match &d.link {
        Some(l) if l.width == 0 => blocking.push("the PCIe link is down".into()),
        Some(l) if l.speed_gts + 0.05 < EXPECTED_GTS => slow.push(format!(
            "PCIe link at {} GT/s, expected {EXPECTED_GTS} GT/s",
            l.speed_gts
        )),
        _ => {}
    }
    match &d.health {
        None => {
            health.push("no health report (smartctl missing or the drive did not answer)".into())
        }
        Some(h) => {
            if h.passed == Some(false) {
                blocking.push("the drive reports that it is failing".into());
            }
            if h.critical_warning & 0x08 != 0 {
                blocking.push("the drive has switched itself to read-only".into());
            }
            for w in h.warnings() {
                if !w.contains("read-only") {
                    health.push(w.to_string());
                }
            }
            if h.percentage_used.is_some_and(|p| p >= WORN_PCT) {
                health.push(format!(
                    "{}% of its rated life used",
                    h.percentage_used.unwrap_or(0)
                ));
            }
            if h.media_errors > 0 {
                health.push(format!("{} media errors recorded", h.media_errors));
            }
            if h.temperature_c.is_some_and(|t| t >= HOT_C) {
                health.push(format!("running hot: {} °C", h.temperature_c.unwrap_or(0)));
            }
        }
    }

    let (state, reasons) = if !blocking.is_empty() {
        (VerdictState::NotUsable, [blocking, health, slow].concat())
    } else if !health.is_empty() {
        (VerdictState::HealthWarning, [health, slow].concat())
    } else if !slow.is_empty() {
        (VerdictState::SlowLink, slow)
    } else {
        (VerdictState::Ready, Vec::new())
    };
    Verdict { state, reasons }
}

/// Bootloader changes an NVMe install would make.
pub fn setup_needs(bl: &Bootloader) -> Vec<String> {
    let mut v = Vec::new();
    if bl.boot_order.is_none() {
        v.push("read the bootloader settings (rpi-eeprom-config gave no answer)".into());
        return v;
    }
    if !bl.nvme_first() {
        v.push("set the start-up order to NVMe first, SD card as fallback".into());
    }
    if bl.pcie_probe != Some(true) {
        v.push("turn on PCIE_PROBE so the bootloader finds a drive without a HAT+ ID".into());
    }
    v
}
