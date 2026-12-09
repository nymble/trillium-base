<!-- Copyright (C) 2026 Paul Lambert. SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Music: library and player (v1)

The console's **Music** page browses a music library and plays it on the unit, through the
DAC, beside the synth. The browser is the remote; sound comes out of the Trillium Base.

## Pieces

| Piece | What it is | Where |
| --- | --- | --- |
| Library index | `tbase-music` crate: sources, scanner, SQLite + FTS5 index, cover-art cache, M3U lists | `rust/crates/tbase-music` |
| API | `/api/v1/music/...` in tbased (list: `GET /api/v1/endpoints`) | `rust/crates/tbased/src/music.rs` |
| CLI | `trillium-base music ...` | `rust/crates/tbased/src/music_cli.rs` |
| Player | MPD, a separate GPL process (`tbase-mpd.service`), driven over its private UNIX socket with the `zpod-mpd` client; tbased does not link MPD | `home/.config/trillium-base/mpd.conf.in`, `home/.config/systemd/user/tbase-mpd.service` |
| Page | `web/music.js`, `web/music.css`; Music nav entry | `rust/crates/tbased/web` |
| Radio page | `web/radio.js`, `web/radio.css`; its own nav entry (`#radio`) | same; streams still use `/api/v1/music/streams` and MPD URLs |
| Demo content | Three CC0 albums from the Internet Archive and four radio links | `scripts/fetch-music-demo.sh`, `home/.config/trillium-base/music/streams.m3u`, `library/ATTRIBUTION.md` (id `music-demo`) |

## Sources and collections

Sources are listed in `~/.config/trillium-base/music/sources.toml` (defaults below when the file is
absent; `PUT /api/v1/music/sources` writes it). Every source is read-only: the scanner never
writes to music files.

| id | kind | path | collection |
| --- | --- | --- | --- |
| demo | folder | `~/.local/share/trillium-base/music/demo` | music |
| local | folder | `~/Music` | music |
| drive | folder | `/srv/library/music` (the USB SSD, when mounted) | music |
| recordings | folder | the recorder's folder (`[recording] location`, default `~/.local/share/trillium-base/recordings`) | recordings |
| drive-recordings | folder | `/srv/library/recordings` | recordings |
| radio | urls | `~/.config/trillium-base/music/streams.m3u` | music |

Two collections never mix: **Music** (published releases) and **Recordings** (takes made on
this unit, with their record cards). A missing optional source is "not connected" and keeps
its last index, so unplugging the drive does not empty the library until the next scan with
the source removed.

## Branch libraries

Trillium Base is a branch, not a second master. A `kind = "library"` source is a
Librarian tree (schema v1.1: `library.yaml` at the root, `album.yaml` + `files.tsv`
in each album folder). Identity is `library.yaml` `id`, never a host or mount path.
`kind = "smb"` is a read-only CIFS mount (`vers=3.0`); the credentials file is
`/etc/trillium-base/credentials/<source-id>-ro` and is never stored in `sources.toml`.
A missing credentials file leaves the source offline.

Scan skips `_meta/`, `_inbox/`, and `_Staging/` (intake next to the filed library; also not followed when `Music_in` or another directory symlink points at it). Reindex is incremental on the sha256 in `files.tsv`.
`format = "flac"` or `"lossy"` filters files. Multi-disc albums use flat `D-NN` names.
`album_id` is taken from `album.yaml`.

The Music > Library panel lists library roots, offers a network browse
(`_tbase-library._tcp` and `_smb._tcp`; addresses are hints only; nothing is added
automatically), cache settings (an initial estimate from free space, then a settable
budget; LRU evicts unpinned copies), and an edits-back outbox
(`/var/lib/trillium-base/outbox/<date>-<n>/`). Album and track rows can show Local,
On shelf, or Offline. Playback prefers a local copy. ZPOD sync is a later release.


The Music > Library panel can add a library without editing files on the unit:
choose SMB share, a local folder, or a USB drive. Hosts are picked from a
network browse (`_tbase-library._tcp` and `_smb._tcp`); addresses are hints
only and are never hard-wired. For SMB, the username and password are posted
once over the signed-in console session. The privileged helper
`/usr/local/sbin/tbase-library-helper` writes them root-only (mode 0600) to
`/etc/trillium-base/credentials/<source-id>-ro`. The password is never logged,
never returned by the API, and never stored in `sources.toml`. **Test
connection** mounts the share read-only (`vers=3.0`) at a temporary point,
lists it, and unmounts, with a clear error if authentication fails, the share
is missing, the host is unreachable, or the server rejects SMB 3. **Save**
mounts at `/mnt/net/<source-id>` with a systemd automount so the share returns
after a reboot or a brief NAS outage. A library can be browsed, disconnected,
reconnected, rescanned, or removed (local cache copies are kept unless you
confirm deleting them). Compare two libraries and extract copies to the local
cache, or write a merge proposal to the outbox; this unit never writes into a
master library.

A short **Using libraries** page in the same panel walks through these steps.


## Index

`~/.local/state/trillium-base/music/library.sqlite` (WAL). Holdings (one row per file: path, size,
mtime, codec, rate, bit depth, channels, duration, tags as JSON) are kept between scans;
tags are read again only when size or mtime change. Releases, artists, tracks, takes,
streams and the search table are rebuilt from holdings after every scan, with stable ids
(track id = holding id; release, artist and stream ids are hashes), so playlists keep working
across rescans. Tables for later library management are created empty now: `override`
(edits), `merge`, `dup_candidate`, `dup_decision`, and `holding.sha256` / `fingerprint`.

Grouping and fallbacks:

- Release = MusicBrainz release id if tagged, else album + album artist, else album + folder.
- Release artist = album artist, else the one track artist, else "Various Artists".
- Untagged files: title and number from `NN - Title`, `NN. Title`; album and artist from an
  `Artist - Album` folder name.
- MusicBrainz ids (recording, track, release, release group, artist) are read and stored.
- Cover art: `cover|folder|front|album|albumart|0cover.jpg|png` in the album folder (or the
  only image there), else the same in a `Covers/`, `Scans/`, `Artwork/`, `Art/` or `Images/`
  subfolder (where `1.jpg` / `01.jpg` counts as the front), else the first embedded picture. Thumbnails: 300 and 600 px square JPEGs
  in `~/.cache/trillium-base/music-art`.
- Search: FTS5, prefix match per word, accents ignored (`beyon` finds Beyoncé).

### The index in plain terms

- **Holding**: one file on disk. Path, size, modification time, codec, sample rate, bit
  depth, channels, bitrate, duration, every tag as read (JSON), and which source it came
  from. Rows are reused between scans, so ids stay put.
- **Track**: what you play. Title, disc and track number, duration, genre, year, and the
  MusicBrainz recording and track ids and ISRC when the file's tags carry them.
- **Release** (album): title, album artist, year, genre, MusicBrainz release and release
  group ids (from tags), the folder, the format (MP3, FLAC …), number of tracks, total
  length, the cover art key and where the art came from (`folder` or `embedded`), and when
  it was first added. Multi-disc folders with the same release id or album + album artist
  become one release.
- **Artist**: name, sort name, MusicBrainz artist id (from tags).
- **Take**: a recording made on this unit (its `record.toml` card: scene, session, rights,
  role). Recordings never mix with releases.
- **Stream**, **playlist**, **play event** (what played and when), and the empty tables
  for later library work (edits, merges, duplicate candidates and decisions).

What the import adds beyond the file's own tags: the source and collection, the size and
time stamp used to skip unchanged files, the stable ids, the "added" date, the art source
and thumbnails, and the search index. Nothing is written back into the files, and nothing
is looked up online.

Possible next annotations (proposals, not built): per-field provenance (tag, folder name or
file name), an import batch id and date per source, user ratings, notes and "loved", the
file's sha256 for duplicate checks (the column exists), ReplayGain values read from tags
(for display only; playback stays unprocessed), and MusicBrainz ids used only as they come
in the tags (for grouping and future links), with no audio fingerprint service.

The scan runs on a background thread at nice 15 on CPUs 0-2 (tbased's affinity; CPU 3 is
the synth's), holds while a recording is running, writes in short transactions, starts 15 s
after tbased starts, and re-runs when the recordings folder changes.

## Radio

Internet radio is a left-nav page of its own (`#radio`, `web/radio.js`), not a tab on Music.
A station plays as an MPD stream on this unit, through the Music output picker and player
volume. The page has a now-playing panel with the live ICY title when the station sends one,
play/stop (no seek, shuffle, repeat or queue), and a form to add a station by URL.

Where stations come from:

- **Built-in list** (`web/data/radio-stations.json`, built by `tools/radio-catalog.py`):
  each station has a primary genre (`group`, used for Featured sort and the card label)
  and category tags (`cats`). The Radio page filters on those tags, in one *Genre* row,
  so each name appears once. A station also has place, language, an ad-free note, a
  format note (`fmt`), a description and, for imported ones, a `source`
  ("via internet-radio.com", "via Wikipedia list", "via Instead of Doomscrolling"). Every
  stream was opened from the unit before it was listed. `tools/radio-import.py` fetches the
  two directory sources into `tools/radio-sources/`; `tools/radio_notes.py` holds the
  category rules and curated notes. Tags also mark political talk as `left` or `right`,
  political and foreign stations as `official` (the broadcaster's own stream) or `unofficial`
  (a third-party relay or platform listing), and holiday SomaFM channels as `seasonal`.
  A station that failed the 15 s real-play test on this unit is kept with a `blocked` reason
  and its card shows **Blocked** with that reason; Play still tries it.
- **Added by you**: streams added by URL or from a directory search
  (`GET`/`POST`/`DELETE /api/v1/music/streams`, file `~/.config/trillium-base/music/streams.m3u`).
- **Directory search**: a proxy for radio-browser.info; nothing is kept unless you add it.

**My stations** is an ordered list of station keys (a catalog id, or `u:<url>` for an added
stream) in `~/.config/trillium-base/radio.json`, edited through `/api/v1/radio/mine`.
Removing a station from it only unlists it. The same file holds the built-in stations you
hid, when each was last played, and replacement stream URLs picked with *Find new stream*.
The first visit imports the browser's old starred list and every previously added stream.

**Stream health** (`radio_state.rs`): the unit checks a station when it is first added (a
stream added through `POST /api/v1/music/streams` is probed in the background) and when it is
selected for play (the Radio page probes just before Play). A background re-check of every
known stream is optional: the setting `radio.background_check` (Settings → Radio, or
`PUT /api/v1/settings`) is `off` (default), `daily` or `weekly`; any other value is refused
with 400. When it is on, the pass opens one stream at a time, spread evenly over the period,
oldest first, and only a station whose last check is a full period old (or that was never
checked), so there is no burst. A check reads about 12 KB with `curl` under
`taskset -c 0-2 nice -n 19`, and closes it. `GET /api/v1/radio/state` reports the mode as
`background_check`. Results
(`checked`, `ok_at`, `since`, `note`) live in `radio/health.json`. A station with no audio for
3 days is shown in an *Offline* group; it is still checked and returns by itself. Checks never
start or touch playback. The radio directory is `/data/tbase/radio/` when the data drive is
mounted, else `<data>/radio/`; it also holds the logo cache (`art/`).

Old routes open the new page: `#music/radio`, and Music with the saved tab `radio`
(from before this split). Music search can still find and start a station. Stream entries
may still be added to a Music playlist.

## Playback and levels

- MPD plays `file://` paths from the index (local socket clients only) and stream URLs. It
  keeps no database of its own and listens only on `~/.local/state/trillium-base/mpd/socket`
  (`MPD_HOST` in `tbased.service`). Debian's system and user `mpd` units are masked so no
  other MPD opens the DAC.
- Output: MPD's PipeWire stream is started with `node.autoconnect = false`, so WirePlumber
  never links it. tbased (`music_out.rs`) links it **by node name** to the outputs picked
  on the Music page: the DAC by default, or a USB interface, AirPlay speakers (from the
  AirPlay sender), or several at once. A picked output that is unplugged is skipped; if none
  is left, music falls back to the DAC. Plugging in an interface never takes the music (or
  the synth) over. The DAC sink level (0.70) and the synth master (−18 dB) are not touched.
  See "Outputs" below.
- Volume is MPD's software volume, **0–100%** (`DEFAULT_VOLUME` 40, `MAX_VOLUME` 100 in
  `music.rs`). A fresh player starts at 40%. 100% is unity: a 48 kHz source reaches PipeWire
  unscaled. The DAC sink level (0.70) and the synth master (−18 dB) are never changed by this
  slider. This slider is the one master volume in the header for Music, Radio, Spoken and
  Listen. The unit never sets an AirPlay speaker's level by itself (no cap, no restore): it
  reads the speaker's current level and leaves it (see `architecture/README.md`, section 12). ReplayGain and
  normalisation are off.
- Bit-perfect, honestly: the PipeWire graph stays at 48 kHz and quantum 64 for the synth.
  MPD's output is fixed at 48 kHz float and kept open (`always_on`): a 48 kHz source at 100%
  player volume reaches PipeWire unchanged (float holds 16/24-bit samples exactly); other
  rates (44.1, 96 kHz) are resampled inside MPD by soxr ("very high"), outside the real-time
  graph, and any volume below 100% scales samples. The status line shows the path
  (`44100:16:2 → resampled to 48 kHz by the player`).
- Bit-perfect music (Settings › Audio, **off by default**; `audio.music_bit_perfect`,
  `bitperfect.rs`). Off is exactly the behaviour above. On: the `format "48000:f:2"` line in
  `~/.config/trillium-base/mpd.conf` is commented out (marked "set by the console") so MPD
  sends each file in its own format, and while the synth is idle (no voice and no MIDI channel
  message for 10 s), no input is monitored, nothing is recording, music plays on the DAC only
  and player volume is 100%, tbased sets PipeWire's `clock.force-rate` to the file's rate. Any
  of those changing puts the graph back at 48 kHz at once (PipeWire then resamples the music)
  and clears the forced rate. Editing mpd.conf needs a player restart; tbased does it only when
  the player is stopped or paused (MPD restores queue, position, volume and pause), never
  mid-song, and at most once a minute. Each rate switch is a short gap on the DAC, and a song
  with a different format reopens the player's stream (the cost measured above). The line
  reads `FLAC · 44.1 kHz 16-bit · bit-perfect` only when the DAC sink also applies no
  software volume; with the DAC at 0.70 PipeWire uses a hardware step plus a small software
  trim (about −0.3 dB), so it reads `· native rate`. A forced rate left by a crash is cleared
  when tbased starts, before the synth opens. Two safeguards (2026-12-01): the graph never
  changes rate while a USB capture device is linked (a rate switch made the Yeti Nano re-sync
  dozens of times and set off the DAC watchdog), and at a forced rate the cycle is pinned at
  64 frames (`clock.force-quantum`), so 44.1 kHz does not drop to a 32-frame cycle.
- An Output chain (docs/eq.md) vetoes bit-perfect while it is running: the sound is processed, so
  the status line says so and the graph stays at 48 kHz. Turning the chain off lifts the veto.
- Keeping the synth clean: MPD runs with `CPUAffinity=0-1` (off the synth's CPU 3 and the
  PipeWire driver's usual CPU 2), `Nice=10` and idle I/O. Measured on the Pi 5 (quantum 64):
  with the first config (output reopened per rate, CPUs 0-2) about one synth xrun per
  play/stop/format change; with the fixed 48 kHz output kept open, about 1 in 16 and none
  in steady playback. `node.async` was tried (2026-11-25) and removed: after a night idle the
  player's stream errored on every graph cycle, MPD reported "play" at 0:00 and nothing was
  heard (2026-11-26).
- Watchdog: if MPD reports "play" but the position has not moved for 8 s, tbased reopens
  the player output; after 20 s it restarts `tbase-mpd` and resumes at the same place (at
  most once every 2 minutes). The Music page shows a note when this happens.

## Outputs

`GET /api/v1/music/outputs` lists every PipeWire sink with its kind (`dac`, `usb`,
`airplay`, `bluetooth`, `hdmi`, `other`), channels, whether it is chosen, used (chosen and
present) and active (linked now), the USB stream capabilities from
`/proc/asound/cardN/stream0`, and any USB sound card the kernel has that PipeWire has not
set up. `PUT {outputs:[node.name, ...]}` chooses (saved in
`~/.config/trillium-base/music/outputs.json`; empty = the DAC; up to 4). The player bar shows the
output chip ("Allo Katana · 2 ch"); tapping it opens the picker. CLI:
`trillium-base music outputs`, `trillium-base music output dac|NAME..` (name, or the start
of the label, e.g. `output scarlett kitchen`).

Several outputs play the same stream. They are not sample-locked: a USB interface joins the
DAC's graph as a resampled follower, and AirPlay adds about 2 s. Use one output for
critical listening. Checking an AirPlay (or Bluetooth) speaker in the picker unchecks this
unit so the stream moves there; tick both if you want both. A successful move is logged as
a console event ("music output: playing on …"); a failure stays on screen and is logged
too. The unit never sets an AirPlay speaker's level by itself; the DAC level (0.70) is never
changed, and the synth master starts at −18 dB at every start. Confirm links
with `pw-link` or `pw-dump` — `wpctl status` often shows only the path to the default
device, even when the stream is also (or only) linked to an AirPlay sink.

## Now playing

Tap the cover or title in the Music bottom bar to open a Now Playing overlay (Escape or Close to dismiss). Existing Music views are unchanged. The overlay shows large art, title and artist, format / bit depth / sample rate and the output path, progress and seek, transport and volume (0–100%), the output picker, a link to the album when known, Up next (tap to play, remove, move up) and Played from the current queue.

What to add next, in this order (without restructuring the library views): a session history you can scroll back through after the queue has moved on; drag-to-reorder in Up next; richer album credits (year, label, MusicBrainz) on this page; save the queue as a playlist; lyrics only if a local or licensed source exists; a compact “instrument” layout (format + output always visible, as on Volumio / moOde). Roon-style artist biographies and Apple/Spotify time-synced lyrics need a metadata source the unit does not have yet.


## Deleting recordings

Recordings → ⋯ → Move to Trash (confirm, then Undo in the toast). The take (its folder:
WAV and `record.toml`) moves to `.trash/` inside the recordings folder it came from, a
rename on the same disk. Recordings → Trash lists it with Restore; Empty Trash deletes for
good and needs the word `delete` typed. Only sources in the Recordings collection qualify;
anything in the Music collection is refused. CLI: `trillium-base music take rm ID`,
`music trash`, `music trash restore ID`, `music trash empty --yes`. API:
`DELETE /music/takes/{id}`, `GET /music/trash`, `POST /music/trash/{id}/restore`,
`DELETE /music/trash/{id}` and `POST /music/trash/empty` (both `{confirm:"delete"}`).

## Console

Music (between Listen and Record): Albums (grid, sort by artist, title, year, recently
added), Artists, Songs, Playlists, Recordings, Radio; search across all; album, artist and
playlist pages; Play, Shuffle, Play next, Add to queue, Add to playlist; a now-playing bar
(transport, seek, volume, shuffle, repeat, output format) and a queue drawer. Library shows
the sources, their state and file counts, and Scan now. Touch targets are at least 44 px on
touch screens (iPad).

## CLI

```text
trillium-base music status | scan [--wait] | sources | albums | artists | songs | takes | streams
trillium-base music search TEXT..        play album|artist|track|take|stream|playlist ID
trillium-base music play TEXT..          play url URL | add KIND ID | next-up KIND ID
trillium-base music queue [clear] | toggle | pause | resume | stop | next | prev | seek SECS | vol N
trillium-base music repeat on|off | shuffle on|off | stream add NAME URL | stream rm ID | playlists
```

## Tests

- `cargo test -p tbase-music`: schema, scan (tags, fallbacks, MusicBrainz ids, art),
  incremental rescan, offline and removed sources, search, playlists, URIs, M3U, sources,
  pause during recording. `TBASE_MUSIC_DEMO=DIR` also scans the real demo albums.
- `python3 scripts/music-smoke.py [--port N] [--no-play]`: API smoke test against a running
  tbased (reads the token from `~/.config/trillium-base/console-token`, never prints it); plays a few
  seconds at the default volume, checks the cap, then stops and clears the queue.

## Later (see the library plan)

Tag editing (overrides with undo), merge, duplicate detection and decisions, Apple Music
import/export, smart playlists, playing on the iPad itself, multi-room, publishing.
