// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Console data model: scenes (sound slots + MIDI routing), settings, storage.

pub mod apps;
pub mod devices;
pub mod drivetest;
pub mod glob;
pub mod input;
pub mod legacy;
pub mod presets;
pub mod routing;
pub mod scene;
pub mod netpolicy;
pub mod settings;
pub mod store;
pub mod zero;
pub mod zero_map;
pub mod midi_router;
pub mod pcm;
pub mod update;
pub mod firstrun;
pub mod storage;

pub use devices::{classify, DeviceClass, SourceIdentity, Transport};
pub use routing::{compile_routes, compile_routes_with, PortDevices, PortNames};
pub use scene::{Route, Scene, Slot, SCENE_FORMAT, SCENE_VERSION};
pub use settings::Settings;
pub use input::{InputSource, INPUT_SLOTS};
pub use store::SceneStore;
