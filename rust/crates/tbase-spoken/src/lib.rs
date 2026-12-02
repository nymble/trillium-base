// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Trillium Base **Spoken** player: decoding (`decode`, Symphonia; Ogg Opus in `opus`), pitch-preserving speed
//! (`stretch`, WSOLA) and playback (`engine`, a PipeWire client stream routed by the console's
//! output picker; never exclusive ALSA). No index, web or service code: the library index and
//! listening state are `tbase_music::spoken`; `tbased` mounts the app under
//! `/api/v1/spoken/...` only while it is enabled. A seed for the shared player core.

/// The shared Spoken data model (also pinned by the ZPOD).
pub use tbase_spoken_model as model;

pub mod decode;
pub mod opus;
pub mod engine;
pub mod stretch;
