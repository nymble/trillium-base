// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Read-only inspection of a unit's system disks (docs/system-drive.md).
//!
//! [inspect] answers the questions the console's System drive card asks before anything is
//! installed: which disk did the unit start from, which NVMe drives are attached, how fast is
//! their PCIe link, what does SMART say, how is the bootloader set up, and is a drive fit to
//! hold the A/B system layout. It never writes.
//!
//! Every read goes through [Host], so the same code runs on a unit (as root inside
//! tbase-privd, which can read SMART and the bootloader) and in tests against a fixture tree.
//! Programs are named by [Program], never by a caller-supplied path.

pub mod bootloader;
pub mod disks;
pub mod health;
pub mod plan;
pub mod release;
pub mod slots;
pub mod text;
pub mod verdict;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use bootloader::{BootSource, Bootloader};
pub use disks::{Drive, Medium, Partition, PcieLink};
pub use health::Health;
pub use verdict::{Layout, Verdict, VerdictState};

/// Version of the JSON report; bump when a field changes meaning.
pub const REPORT_SCHEMA: u32 = 1;

/// The external programs inspection may run. Fixed absolute paths, read-only commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    /// `smartctl --json=c -a /dev/<nvme disk>`
    Smartctl,
    /// `rpi-eeprom-config` with no arguments: prints the bootloader configuration.
    RpiEepromConfig,
    /// `vcgencmd bootloader_version`
    Vcgencmd,
}

impl Program {
    pub fn path(self) -> &'static str {
        match self {
            Program::Smartctl => "/usr/sbin/smartctl",
            Program::RpiEepromConfig => "/usr/bin/rpi-eeprom-config",
            Program::Vcgencmd => "/usr/bin/vcgencmd",
        }
    }
}

/// Where inspection reads from. Paths are absolute ("/sys/block"); a fixture host maps
/// them below its own directory.
pub trait Host {
    /// A whole file, as text. None when it is missing or unreadable.
    fn read(&self, path: &str) -> Option<String>;
    /// A whole file, as bytes (device-tree properties are binary).
    fn read_bytes(&self, path: &str) -> Option<Vec<u8>>;
    /// The names in a directory, sorted. Empty when it is missing.
    fn list(&self, dir: &str) -> Vec<String>;
    /// Run a fixed program with fixed arguments; stdout, or None if it could not start.
    /// smartctl exits non-zero for drives with warnings, so the exit status is not checked.
    fn run(&self, prog: Program, args: &[&str]) -> Option<String>;
}

/// A [Host] that reads a real file tree below `root` ("/" on a unit) and runs programs
/// through the supplied function (tbase-privd passes its deadline-bounded runner).
pub struct FsHost<F> {
    pub root: PathBuf,
    pub runner: F,
}

impl<F> FsHost<F> {
    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }
}

impl<F> Host for FsHost<F>
where
    F: Fn(Program, &[&str]) -> Option<String>,
{
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.at(path)).ok()
    }
    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.at(path)).ok()
    }
    fn list(&self, dir: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.at(dir))
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
    fn run(&self, prog: Program, args: &[&str]) -> Option<String> {
        (self.runner)(prog, args)
    }
}

/// Everything the System drive card shows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SystemReport {
    pub schema: u32,
    /// What the unit started from this time.
    pub boot: BootSource,
    pub bootloader: Bootloader,
    /// Every physical disk: the SD card, NVMe drives, USB drives.
    pub drives: Vec<Drive>,
    /// Bootloader changes an NVMe install would make, in plain words. Empty when none.
    pub setup_needs: Vec<String>,
}

/// Inspect the unit. Reads only; safe to call at any time.
pub fn inspect(host: &dyn Host, layout: &Layout) -> SystemReport {
    let mounts = disks::mounts(host);
    let mut drives = disks::drives(host, &mounts);
    let boot = bootloader::boot_source(host, &drives, &mounts);
    let bl = bootloader::bootloader(host);
    for d in drives.iter_mut() {
        if d.medium == Medium::Nvme {
            d.health = health::smart(host, &d.name);
        }
        d.verdict = verdict::judge(d, layout);
    }
    let candidates = drives.iter().any(|d| d.medium == Medium::Nvme && !d.system);
    let setup_needs = if candidates {
        verdict::setup_needs(&bl)
    } else {
        Vec::new()
    };
    SystemReport {
        schema: REPORT_SCHEMA,
        boot,
        bootloader: bl,
        drives,
        setup_needs,
    }
}

#[cfg(test)]
mod tests;
