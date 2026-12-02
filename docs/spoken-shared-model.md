<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Spoken shared model

What the Trillium Base and the ZPOD share for spoken audio: one crate of types and rules, and a
few rules for who writes which files and how an item gets from the Pi's drive onto the ZPOD.
The crate is [`tbase-spoken-model`](../rust/crates/tbase-spoken-model/). The ZPOD side of the
design is `docs/SPOKEN-AUDIO-PLAN.md` in the ZPOD repository.

**Status.** The crate and its use in `tbase-music` and `tbase-spoken` are built. The push, the
`Send to ZPOD` action, the conversion step and the state sync described in sections 3 to 6
are **the agreed protocol, not implemented yet**.

## 1. The crate

Pure Rust: `serde` and `serde_json` only, no C dependencies, no threads, no async. It builds for
`arm-unknown-linux-musleabihf` (Pi Zero W) as well as the Pi 5 and the Mac.

| Module | Holds |
|---|---|
| `item` | `Item`, `FileEntry`, `Chapter`, `Copy`, `Collection`, `Series`, `Index` (the library index types) |
| `manifest` | `Manifest`, `Entry`, `FileRec`: `manifest.json` v1, plus strict `Manifest::parse` |
| `listen` | `ListenState`, `ItemState`, `Bookmark`, `Settings`, `resume_ms`, `smart_rewind_ms` |
| `hlc` | `Hlc`, the hybrid logical clock |
| `sync` | `StateRecord`, `StateSet`, `merge_lww`, the record log and `HubState` |
| `text` | `sort_key`, `natural_key`, `strip_diacritic`: the one copy of the sort rules |

`tbase-music::spoken::{model, store, local}` re-export the same types, so existing paths still
work. `sort_key` and `natural_key` are the same functions as before, moved without changes.

A dependent pins a commit on `main` of this repository; cargo finds the crate by its name:

```toml
tbase-spoken-model = { git = "https://github.com/nymble/trillium-base", rev = "<commit>" }
```

### Versions and compatibility

Each persisted format has its own number, and `MODEL_VERSION` (1) names the set.

| Format | Field | Now |
|---|---|---|
| `manifest.json` | `version` | 1 |
| `ListenState` file | `schema` | 1 |
| `hub-state.json` | `version` | 1 |
| record log | none per line; unknown keys are ignored, an unreadable line is skipped and counted | |

Within a version a change only adds optional fields. Optional fields are left out of the JSON
when unset, so a file written by an older build reads, and a file with only old fields is written
back byte for byte the same. Readers ignore keys they do not know. `Manifest::parse` and
`HubState::parse` refuse a version above their own; the Trillium Base's `Manifest::load` keeps
its old rule (an unreadable file is an empty manifest).

### Manifest v1

`{ "version": 1, "root"?: "...", "items": { "<item_id>": Entry } }`

| Entry field | Type | Notes |
|---|---|---|
| `item_id` | string | catalog item id (UUID5), the key |
| `title`, `tier` (`temp`, `pinned`), `source_library`, `source_path`, `local_library` | string | as before |
| `local_path` | string | item folder **relative to the library root**: `<Creator>/<Title (Year)>`. Never absolute |
| `bytes`, `pulled_at`, `verified_at`, `last_used` | number | |
| `files`, `shared` | `FileRec[]` | `rel` (relative to the same root as `local_path`), `src` (archive name when `rel` was rewritten for exFAT), `size`, `sha256` |
| `sha_from`, `path_mapped` | string, bool | as before |
| `profile` | string, optional | device profile the copy was made for, e.g. `zpod-spoken-v1`; absent for a byte-for-byte archive copy |
| `checkout_id` | string, optional | circulation record id of the checkout that put it there |

`root` (manifest level, optional) says what `local_path` and `files[].rel` are relative to. The
Trillium Base leaves it out (its root is `<dir>/library/spoken` from its config). A manifest
for a ZPOD sets it to `/data/media/spoken`. `Manifest::item_dir(entry, default_root)` and
`file_path` give the path on disk. `local_path` already existed before the shared crate; it is
unchanged and still required.

### Listening state records

`StateRecord` is one resume point for one user in one item, written by one unit at one `hlc`:
`hlc`, `user`, `item_id`, `pos_ms`, `chapter`, `chapter_offset_ms`, `file_sha256`, `file_off_ms`
(also read as `offset`), `speed`, `finished`, and informational `device` and `t`. Its JSON keys
are the ones the ZPOD writes in `state.log.jsonl`. Restore order on a unit: `file_sha256` +
`file_off_ms`, then `pos_ms`, then chapter + `chapter_offset_ms`.

`Hlc` text form is `<wall_ms>:<counter>:<node>` (`1796177000000:0:zpod-3f2a`). It orders by wall
time, then counter, then node text, so two units never write equal clocks. A unit keeps one clock:
`tick(now_ms)` for its own change, `observe(&remote, now_ms)` for every remote clock it merges.

**Merge: last write wins per `(user, item_id)` by `hlc`.** `StateSet::apply` keeps the record with
the greater `hlc`; `merge_lww(a, b)` does it for two lists. The result does not depend on order or
repetition (commutative, associative, idempotent; tests cover it), so two units that have
exchanged all records agree. `StateSet::newer_than(&remote)` is what to send. Bookmarks are not
part of this merge (an add-wins set with tombstones, kept separately).

Files: the log (`state.log.jsonl`) is one JSON object per line, appended; a torn last line is
ignored (`parse_log`). `hub-state.json` is `{ "version": 1, "records": [...] }`, one record per
`(user, item_id)`.

## 2. Where each unit's files live

| On | Path | Written by |
|---|---|---|
| Trillium Base (Pi) | `/data/tbase/` (1 TB drive): `manifest.json`, `library/spoken/`, `staging/`, `derived/`, `devices/<device>/` | T-Base |
| ZPOD | `/data/tbase/*`: `manifest.json`, `hub-state.json` and anything else under it | **T-Base only** |
| ZPOD | `/data/zpod/appdata/spoken/*`: `device.json`, `state.json`, `state.log.jsonl`, `bookmarks.jsonl`, `settings.json`, `local-changes.jsonl`, `index.json` | **the ZPOD only** |
| ZPOD | `/data/media/spoken/<Creator>/<Title (Year)>/`, `.incoming/`, `.trash/` | T-Base puts items in (section 4); the ZPOD may move an item to `.trash/<date>/` and logs it in `local-changes.jsonl` |

### The single-writer rule

On the ZPOD, **only T-Base writes under `/data/tbase/`, and only the ZPOD writes under
`/data/zpod/appdata/spoken/`.** Each side reads the other's files and never edits them. Two
writers on one manifest would corrupt it, so nothing is shared by editing:

- The ZPOD tells T-Base what it did through its own files: the state log, `bookmarks.jsonl`, and
  `local-changes.jsonl` (items removed, returned or trashed).
- T-Base reads those over SSH, merges, and writes the answer under `/data/tbase/` (the manifest
  entry for a new item, `hub-state.json` for merged resume points).
- Files are replaced atomically (temp file, fsync, rename); logs are append-only.
- An item folder under `/data/media/spoken/` is never modified in place. It arrives whole (section
  4) or it is moved whole to `.trash/`.

## 3. Checkout

A checkout is a record `{checkout_id, item_id, device, profile, requested_at}`. It starts from
`Send to ZPOD` in the console, from the ZPOD (Home, Get more), or from the Librarian's tools.
T-Base picks the source (the drive's copy if present, else the NAS, read-only), converts if the
profile needs it (section 5), then pushes (section 4). The manifest entry on the ZPOD carries
`profile` and `checkout_id`.

## 4. Push protocol

T-Base pushes over SSH as the ZPOD's unprivileged login user (no sudo). For each item:

1. **Plan.** Take the file list from the source manifest entry (`files[].rel`, size, sha256),
   never re-derive names (the drive's names may be exFAT-mapped). Check free space on the ZPOD.
2. **Transfer.** `rsync --partial` the item's files into
   `/data/media/spoken/.incoming/<item_id>/`. A broken transfer resumes where it stopped; nothing
   outside `.incoming/` is visible to the ZPOD's scanner.
3. **Verify.** On the ZPOD, sha256 every file in `.incoming/<item_id>/` against the manifest
   entry (and `files.tsv`). Any mismatch: delete the file and re-fetch it, or stop and keep the
   folder out of the library.
4. **Place.** Rename `.incoming/<item_id>/` to `/data/media/spoken/<Creator>/<Title (Year)>/` (the
   entry's `local_path`; same filesystem, so atomic). Refuse if the target exists; never overwrite.
   Create `<Creator>/` first if needed.
5. **Record.** T-Base writes the item's entry (with `profile`, `checkout_id`, and a manifest `root`
   of `/data/media/spoken`) into `/data/tbase/manifest.json` on the ZPOD (atomic replace).
6. **Rescan.** Run `zpod-spoken rescan` on the ZPOD so the new item shows without a restart.

A cancelled copy leaves only `.incoming/<item_id>/`, which is cleaned up on the next attempt. The
NAS is never written. Returning an item goes the other way: the ZPOD moves the folder to
`.trash/<date>/` at once, logs it in `local-changes.jsonl`, and the next sync lets T-Base update
the manifest and close the checkout.

## 5. Conversion cache

Items the Pi Zero cannot decode well (HE-AAC; Opus if the ZPOD's decode benchmark says so) are
converted once on the Trillium Base and kept:

```
/data/tbase/derived/zpod-spoken-v1/<item_id>/     (on the Pi's drive)
  <audio files>                MP3, mono, 64 kbps, 44.1 kHz
  item.yaml  files.tsv         files.tsv lists the derived files (size, sha256)
  chapters.tsv
  derived_from.json            { item_id, sha256_of_files_tsv, recipe }
```

`derived_from.sha256_of_files_tsv` is the source item's `files.tsv` hash, so the cache is
rebuilt when the source changes. A pushed derived copy uses the same steps as section 4 with
`profile: "zpod-spoken-v1"`. Items already in a format the ZPOD plays are pushed as they are.

## 6. State sync

When T-Base can reach the ZPOD (home Wi-Fi, or a manual Sync on either side):

1. Copy the ZPOD's `state.log.jsonl`, `bookmarks.jsonl` and `local-changes.jsonl` to
   `/data/tbase/devices/<device>/` on the Pi (copies for merging; the ZPOD's own files are not touched).
2. Read the records with `parse_log`; merge them with the console's own with `StateSet`
   (section 1), observing each remote `hlc`.
3. Write the merged snapshot as `hub-state.json` and push it to `/data/tbase/hub-state.json` on the
   ZPOD. The ZPOD folds it into its own state on its side.

The Librarian gets finished flags and bookmarks as proposals; raw positions stay on the units.

## 7. Not done yet

The push, `Send to ZPOD`, the conversion step, the `devices/` mirror and the state sync are not
built, and nothing has been sent to the ZPOD. Lines above in the imperative are the contract the
two sides build to.
