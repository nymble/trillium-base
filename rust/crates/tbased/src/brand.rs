// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Product naming in one place; the web console, API, discovery records and CLI follow.
//! Trillium Base is the device, Trillium Console the control UI, Trillium Synth the synth.
//! Internal ids are tbased, tbasectl, tbase-core, ~/.config/trillium-base; `_pilab._tcp` is still advertised next to `_trillium-base._tcp` so clients from before the rename find the unit.

/// The control UI (web console now; the Mac app later).
pub const PRODUCT_NAME: &str = "Trillium Console";
/// The device this runs on.
pub const DEVICE_NAME: &str = "Trillium Base";
/// mDNS service types: the original one (kept for existing clients) and the product one.
pub const MDNS_TYPES: [&str; 2] = ["_pilab._tcp", "_trillium-base._tcp"];
/// Library-root advertisement (identity is library.yaml id, in TXT `id=` when known).
pub const MDNS_LIBRARY_TYPE: &str = "_tbase-library._tcp";
pub const PRODUCT_TAGLINE: &str = "Trillium, an Ambient Lab project";
/// `TBASE_VERSION` at build time overrides the crate version (test releases).
pub const VERSION: &str = match option_env!("TBASE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
/// Git commit of the deployed tree (set by scripts/install-console.sh from COMMIT).
pub const COMMIT: &str = match option_env!("TBASE_COMMIT") {
    Some(c) => c,
    None => "dev",
};
/// The synth as people see it: the PipeWire/JACK node name, labels and docs. The stable
/// internal id (service id, crate name) stays `tbase-synth`; `LEGACY_SYNTH_CLIENT` is the
/// node name before the rename, accepted wherever a port name is given.
pub const SYNTH_NAME: &str = "Trillium Synth";
pub const SYNTH_ID: &str = "tbase-synth";
pub const LEGACY_SYNTH_CLIENT: &str = "tbase-synth";
pub const DEFAULT_PORT: u16 = 8410;
pub const API_PREFIX: &str = "/api/v1";
