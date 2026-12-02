// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! # tbase-spoken-model
//!
//! The Spoken data model shared by the Trillium Base (`tbase-music`, `tbase-spoken`, `tbased`)
//! and the ZPOD (which pins this crate): plain data types and rules, **no I/O beyond reading
//! and writing one JSON file, no C dependencies, no async**. Dependencies are `serde` and
//! `serde_json` only; it builds for `arm-unknown-linux-musleabihf` (Pi Zero W, ARMv6).
//!
//! | module | what |
//! |---|---|
//! | [`item`] | the library index: `Item`, `FileEntry`, `Chapter`, `Copy`, `Collection`, `Series`, `Index` |
//! | [`manifest`] | the local-library manifest, **version 1**: `Manifest`, `Entry`, `FileRec` |
//! | [`listen`] | per-unit listening state: `ListenState`, `ItemState`, `Bookmark`, resume and smart-rewind rules |
//! | [`hlc`] | the hybrid logical clock, `Hlc` |
//! | [`sync`] | listening-state records for sync (`StateRecord`), the last-write-wins merge (`StateSet`, `merge_lww`), log and snapshot formats |
//! | [`text`] | `sort_key`, `natural_key`, `strip_diacritic`: the one copy of the sort rules |
//!
//! ## Versions
//!
//! [`MODEL_VERSION`] names this revision of the wire formats. Each persisted format carries its
//! own number: `Manifest.version` ([`manifest::MANIFEST_VERSION`]), `ListenState.schema`
//! ([`listen::LISTEN_SCHEMA`]) and `HubState.version` ([`sync::STATE_VERSION`]). Within a
//! version, changes are only additions of optional fields, which readers ignore if unknown. A
//! reader refuses a version newer than its own (strict parsers) instead of guessing.
//!
//! See `docs/spoken-shared-model.md` for the rules between units (who writes what, how items
//! are pushed, how state is merged).

pub mod hlc;
pub mod item;
pub mod listen;
pub mod manifest;
pub mod sync;
pub mod text;

/// Revision of the shared wire formats in this crate. Bumped only when a persisted format
/// changes incompatibly; the per-format versions say which one.
pub const MODEL_VERSION: u32 = 1;

pub use hlc::Hlc;
pub use item::{Chapter, Collection, Copy, FileEntry, Index, Item, Member, MemberFile, Series};
pub use listen::{resume_ms, smart_rewind_ms, Bookmark, ItemState, ListenState, Settings};
pub use manifest::{Entry, FileRec, Manifest, ManifestError, MANIFEST_VERSION};
pub use sync::{merge_lww, HubState, StateRecord, StateSet};
pub use text::{natural_key, sort_key};
