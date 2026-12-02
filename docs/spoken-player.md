<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Spoken player (console app, alpha)

Design and research: [spoken-player-ux.md](spoken-player-ux.md). Shared index plan:
`player-core-plan.md` in the catalog repository (section 11, shared crates).

## Pieces

| Piece | Where | What |
|---|---|---|
| Shared model | `tbase-spoken-model` | Items, manifest v1, listening state, hybrid logical clock and last-write-wins sync records; pure Rust, also pinned by the ZPOD ([spoken-shared-model.md](spoken-shared-model.md)) |
| Library index | `tbase-music::spoken` (`config`, `model`, `scan`, `store`) | Spoken items, chapters, collections, the `Store` trait for listening state. Scanner, config and the `Store` trait; the types are re-exported from the shared model. Skips `_Staging`, `_Derived`, `@Recently-Snapshot` and the other librarian skips |
| Player engine | `tbase-spoken` | symphonia decode (MP3, AAC-LC, ALAC, FLAC, Vorbis, WAV), WSOLA time stretch (pitch kept), gain, and a PipeWire client stream `tbase.spoken` |
| HTTP glue | `tbased/src/spoken.rs` | `/spoken/...` API, scan thread, resume and sleep timer |
| Console app registry | `tbased/src/console_apps.rs`, `etc/trillium/apps.d/spoken.toml` | Manifest `[console]` section; enable/disable |
| Page | `tbased/web/apps/spoken/` | `spoken.js`, `spoken.css`, `icon.svg`, loaded on demand |

## Are console apps separable and pluggable?

Yes. An app is a manifest with a `[console]` section (page, nav label, icon, script, style, API
prefix, order, default on/off; see [app-manager.md](app-manager.md)). The console reads
`GET /apps/console`, adds a nav entry before Settings for each enabled app, loads its script and
style once, and the script registers its page with `tbRegisterApp(page, render)`. The page owns
sub-routes (`#spoken/item/<id>`). Settings has a *Console apps* card to switch each one on or
off (`PUT /apps/console/{id}`); off removes the nav entry, makes the app's API return 404 and
stops anything it is playing. State is in `~/.config/trillium-base/console-apps.toml`.

Built-in apps have their manifest compiled into `tbased`; a manifest in an `apps.d` directory
overrides it. The Spoken code itself is compiled in (one binary on the Pi); its Rust is a
separate crate and module and its web files a separate folder, so it can move to its own process
later without changing the API.

## Playback and the signal path

- One PipeWire client stream, `tbase.spoken`, linked by the Music output router to whatever the
  Music page's output picker selected (DAC, AirPlay, ...). Never exclusive ALSA.
- Starting Spoken pauses the music player (MPD); starting music stops Spoken. Neither touches the
  DAC level or the synth master. The Spoken volume is a gain on its own samples.
- Spoken playback vetoes bit-perfect mode. Speed ≠ 1× is time-stretched and never bit-perfect;
  the status `signal` field says what is happening (source rate, resampled, stretched).
- Fade in on start, fade out on stop or sleep (last 8 s), so nothing clicks.

## Data (all unit-local)

| File | What |
|---|---|
| `~/.config/trillium-base/spoken/libraries.toml` | Libraries (root, scan folders), item hints for unfiled folders, collections |
| `~/.local/share/trillium-base/spoken/index.json` | The built index (rebuildable with *Rescan*) |
| `~/.local/share/trillium-base/spoken/probe-cache.json` | Per-file tag and duration cache (rebuildable) |
| `~/.local/share/trillium-base/spoken/state.json` | Resume points (item id + chapter + offset), finished, speed, bookmarks, settings |

Nothing is ever written under a library root.

### Library config

```toml
[[library]]
id = "nas-media-spoken"
name = "Spoken"
root = "/mnt/net/nas-music"
scan = ["Spoken"]              # <Creator>/<Title>/ folders with item.yaml; loose folders also work

[[library.item]]               # a folder outside the scan folders, with hints
path = "Some Folder/Some Course"
title = "..."
kind = "lecture"
categories = ["..."]

[[library.collection]]
id = "..."
title = "..."
summary = "..."
[[library.collection.member]]
role = "listen"                # listen | read | watch
item = "Some Folder/Some Course"
start_part = 8                 # optional: start at part N of that item
[[library.collection.member]]
role = "read"
path = "Books/..."             # any folder: its files are listed, not played
```

### What the scanner reads from an item folder

`item.yaml` (`item_id`, `title`, `authors`/`creators`/`dc.creator`, `spoken.narrators`,
`part_of.name`/`volume`, `categories`/`genres`/`tags`/`dc.subject`, `kind`, `year`/`dc.date`,
`description`, `player.chapters`, `player.resume`, `player.default_speed`, `notes`, `batch`),
`probe.tsv` (duration, codec, rate, channels per file), and `Extras/chapters.tsv`
(`file  start_ms  title  [end_ms]`; the file order there is the play order). Without those it
falls back to tags, then folder and file names, and records each guess as a gap.

Cover pictures come from the archive first: `cover.jpg` in the item folder (the canonical
filed picture), then `folder.jpg` or a `front*.jpg`, then art embedded in an audio file,
then (as a cache only) `~/.local/share/trillium-base/spoken/art/<id>.jpg`, then a generated
cover in the console style. The Details tab reports the image source as "Archive" when the
filed `cover.jpg` is used.

Collection art is `Books/_collections/<id>/cover.jpg` (and a `cover:` path in
`collections/<id>.yaml` when that sidecar is readable). Series art is
`Spoken/<creator>/_series/<slug>/cover.jpg` (and `collections/series/<slug>.yaml` when
readable). Folders whose names start with `_` are never items; both the spoken and music
scanners skip them. The collection/series YAML lives in the git catalog
(`~/music-catalog` on the catalog machine). The player reads it only if `catalog` in
`libraries.toml` points at that tree and it is reachable; it is never copied onto the NAS
by the player. When the YAML is not reachable, unit-local collection entries are kept and
series/collection pictures are still loaded from the filed folder convention above.

## Libraries and the Pi-local copy

A **library** is a root plus where its items are. `kind = "remote"` (default) is a read-only archive such as the NAS; the **Pi library** is local, on the unit's drive. If `libraries.toml` declares no `kind = "local"` library, one named *Pi library* is implied, mirroring the first remote library.

```toml
[local]
dir = "/data/tbase"          # data root on the drive; never created here (absent drive = off)
library = "library/spoken"   # items live at <dir>/<library>/<Creator>/<Title>/
cap_gb = 20                  # budget for temporary copies (pinned copies are not counted)
floor_gb = 20                # keep this much free (at most 10 % of the drive)
```

- **Identity.** An item has one `item_id` (from `item.yaml`) however many libraries hold it; each library's copy is listed on the item. Items with only a derived id are never merged and are not pulled. Nothing is merged by title.
- **Availability** per item: *remote* (NAS only), *temp* (kept offline), *pinned* (archive copy), or *local* (on the drive, not in the manifest).
- The library drive may be exFAT (no symlinks or POSIX permissions). File and folder names that exFAT rejects are rewritten (`:` and the others become `_`; a case-only clash gets a suffix) and the mapping is stored on the manifest entry (`path_mapped`, `files[].src`). Staging is `<dir>/staging/from-nas/<item_id>`, then `rename` into place on the same volume.
- **Pull** copies the item folder (audio, `item.yaml`, `files.tsv`, `origin.tsv`, `probe.tsv`, `Extras/`, `cover.jpg`) and its series art into a staging folder, checks every file's size and sha256 (against `files.tsv` where it lists the file, else against the archive file), then moves it into place and records it in `<dir>/manifest.json`. A failed or cancelled pull leaves nothing visible. The NAS is only read. Copies and hashes run as child processes under `taskset -c 0-2 nice -n 19 ionice -c3`.
- **Keep offline** = `temp`: evicted oldest-use first when the temporary total passes `cap_gb`; never the item playing. **Pin** = `pinned`: never evicted; *Unpin* makes it temporary. **Remove** deletes only the files the manifest lists, then empty folders.
- **Playback** uses the complete local copy when there is one, file by file, and the archive otherwise. Resume points follow `item_id`, so they carry across.
- **Catalog.** `catalog` (or, by default, `<remote root>/_meta/catalog`) is read when it is reachable: `collections/*.yaml` define collections (`members` = read, `related` = listen, `adaptations` = watch, matched to items by `item_id`, with `start_ms`), and the series and collection sidecars give art. A catalog collection replaces a unit-config collection with the same id; with no catalog, the unit's entries and the filed-art convention are used.

## API (under `/api/v1`, token required)

`GET /spoken/library` · `GET /spoken/browse?by=authors|narrators|series|categories|kinds` ·
`GET /spoken/items/{id}` · `GET /spoken/items/{id}/cover` · `POST /spoken/items/{id}/finished {finished}` ·
`POST /spoken/items/{id}/bookmarks {pos_ms?, note}` · `PUT|DELETE /spoken/bookmarks/{bid}` ·
`GET /spoken/status` · `POST /spoken/play {item_id, pos_ms?, chapter?, test?}` ·
`POST /spoken/control {action: pause|resume|toggle|stop|seek|skip|next-chapter|prev-chapter|speed|volume|sleep|sleep-chapter, ...}` ·
`GET /spoken/local` (drive status, cap, copy queue) · `POST /spoken/local/plan {item_ids, mode: temp|pinned}` ·
`POST /spoken/local/pull {item_ids, mode}` · `POST /spoken/local/cancel` · `POST /spoken/local/tier {item_ids, mode}` ·
`POST /spoken/local/remove {item_ids, pinned_ok}` ·
`POST /spoken/scan` · `PUT /spoken/settings` · `GET /apps/console` · `PUT /apps/console/{id} {enabled}`.

`test: true` plays a silent stream (gain 0) and leaves the music player alone, for checks.

## Alpha limits

- No embedded chapters yet (M4B `chpl`, MP4 chapter tracks, ID3 CHAP): chapters come from
  `Extras/chapters.tsv` or one per file.
- HE-AAC is not decoded (symphonia has no decoder); such items are marked and not playable.
  Ogg Opus is decoded with `ogg` + `opus-rs` (BSD-3-Clause, pure Rust).
- The player bar is on the Spoken page only; other console pages do not show what Spoken is
  playing.
- One listener per unit (state is per unit, not per person).
