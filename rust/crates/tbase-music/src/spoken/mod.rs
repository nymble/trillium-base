// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Spoken items (audiobooks, lectures, oral history, language courses) in the shared library
//! index: the music library's scanner rules, tag reader and Librarian sidecars, extended with
//! `item.yaml`, chapters (`Extras/chapters.tsv`, else one per file), collections, and the
//! listening-state `Store` (resume by `item_id` + chapter/offset, bookmarks, finished).
//! Playback is not here (see the `tbase-spoken` player crate).

pub mod config;
pub mod local;
pub mod model;
pub mod scan;
pub mod store;
