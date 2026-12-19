// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Console data model: scenes (sound slots + MIDI routing), settings, storage.

pub mod apps;
pub mod authz;
pub mod cve_gate;
pub mod devices;
pub mod drivetest;
pub mod firstrun;
pub mod glob;
pub mod hardening;
pub mod input;
pub mod legacy;
pub mod midi_router;
pub mod netpolicy;
pub mod pcm;
pub mod presets;
pub mod routing;
pub mod scene;
pub mod settings;
pub mod storage;
pub mod store;
pub mod update;
pub mod zero;
pub mod zero_map;

pub use devices::{classify, DeviceClass, SourceIdentity, Transport};
pub use input::{InputSource, INPUT_SLOTS};
pub use routing::{compile_routes, compile_routes_with, PortDevices, PortNames};
pub use scene::{Route, Scene, Slot, SCENE_FORMAT, SCENE_VERSION};
pub use settings::Settings;
pub use store::SceneStore;
