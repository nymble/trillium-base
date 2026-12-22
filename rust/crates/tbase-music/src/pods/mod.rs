// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Media pods (pod schema v0.3.1 and the lean v0.4 layout) and the copy ledger, read-only.
//! The v0.4 reader is in [`v04`]; it maps lean pods to the shared model here.
//!
//! A pod is a topic-first, multi-media collection under `Media/Pods/<pod>/`: films,
//! books, spoken items, albums and nested pods, each keeping its own record schema.
//! Components may be held in full, linked to archive.org with published checksums, or
//! mixed. This module reads the pod export (`pod.yaml`), the pod tables
//! (`_pod/components.tsv`, `_pod/manifest.tsv`, `_pod/remote.tsv`, `_pod/state.tsv`),
//! component records, the copy ledger (`copies.jsonl`, `holdings.tsv`) and library
//! records. Nothing here writes, downloads, fills or evicts.
//!
//! Rules followed (pod schema v0.3.1):
//! - Identity comes from the records (`pod_id`, `record_id`, `version_id`), never from
//!   folder or file names.
//! - `keep` precedence: record, then component, then pod, then `cache` for
//!   archive.org-linked content and `pinned` otherwise.
//! - An archive.org copy counts as a backup while the published checksums match and the
//!   metadata was re-read within the library's `reverify_days` (90).
//! - A cold library that is offline is normal; a cold copy not verified within its
//!   `reverify_days` (365) gets a "verify drive" cue and keeps its state.
//! - Unknown keys, extension blocks and presentation values are ignored; an unknown
//!   presentation view falls back to `list`.

pub mod copies;
pub mod library;
pub mod pod;
pub mod record;
pub mod scan;
pub mod tables;
pub mod time;
pub mod view;

pub use copies::{CopyEvent, CopyLedger, CopyState, HoldingRow};
pub use library::{LibraryRecord, LibraryRole};
pub use pod::{Component, Keep, Pod, Presentation, RecordSchema, View};
pub use record::ComponentRecord;
pub use scan::{scan_pods, FoundPod, PodScan};

#[cfg(test)]
mod tests;
pub mod v04;

#[cfg(test)]
mod v04_tests;
#[cfg(test)]
mod v04_view_tests;

#[cfg(test)]
mod view_tests;
