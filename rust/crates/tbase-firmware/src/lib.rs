// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Portable firmware updater for Trillium USB boards that use a UF2 bootloader (today the
//! Seeed XIAO nRF52840 Sense running the Trillium firmware).
//!
//! The same code runs inside the Trillium Base service (console page and `tbasectl
//! firmware`), as the stand-alone `tbase-fw` command, and on ZPOD (Pi Zero / Zero W,
//! armv6/armv7). It depends only on serde, serde_json and toml; it talks to hardware through
//! sysfs, `/proc`, alsa-utils (`aseqdump`, `aseqsend`) and `mount`/`umount` (directly as root,
//! otherwise through the privileged helper tbase-privd). Front ends choose the paths ([`Paths`]) and the board allow-list
//! ([`Config`], `boards.toml`).
//!
//! The image rules are those of the Trillium repository's `tools/xiao_uf2.py` and of the
//! Trillium app (`TrillKit/UF2.swift`, `FirmwareInstall.swift`); see [`uf2`] and [`flash`].

pub mod cli;
pub mod config;
pub mod drive;
pub mod fetch;
pub mod flash;
pub mod sha256;
pub mod store;
pub mod sysex;
pub mod uf2;
pub mod usb;
pub mod version;

pub use config::{Board, Config, Paths};
pub use flash::{flash, plan, plan_restore, scan, Env, Found, Outcome, Plan};
pub use sysex::{AlsaSeqLink, DeviceLink, Hello};
pub use version::{Status, Version};
