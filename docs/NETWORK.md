<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Network use: every outbound call

Audit of 2026-12-07 (trillium-base `main`, and the ZPOD crates it pins from `nymble/zpod`
`test8` at 5ab222a; `spoken-app` checked too). The rules are in
[architecture/README.md, section 13](architecture/README.md#13-offline-first-and-network-policy).
The switches are in Settings, **Internet use** (`[network]` in `settings.toml`,
`tbase_core::netpolicy`).

**No AI or LLM service is called anywhere** in trillium-base or the ZPOD code (no OpenAI,
Ollama, Grok/xAI, Anthropic, Gemini or similar, no API keys for them). A test
(`tbased` `net::tests::no_other_way_out`) fails the build if one is added, or if any file
other than `tbased/src/net.rs` starts `curl`.

**No online metadata service is called** either: no MusicBrainz, Cover Art Archive,
Last.fm, Discogs, iTunes or Wikipedia lookups. MusicBrainz ids are read from the files'
own tags and only used to build an optional link.

## Internet calls made by the unit (tbased, trillium-base CLI)

All go through `tbased/src/net.rs` (`net::curl`), which checks the policy first.

| # | Where | Calls | Why | Needed offline? | Switch | Default |
|---|---|---|---|---|---|---|
| 1 | MPD (`tbase-mpd`), started by `/music/play` | The station's stream URL | Play a station the owner pressed Play on | No: internet radio needs the internet | none (the owner's own request); allowed in offline mode | On |
| 2 | `radio_state.rs` `probe_for(RadioPlay)`, `POST /radio/check` | The stream URL, about 12 KB (5 s to connect, 9 s in all) | The check just before or after Play ("Won't play here") | No | none (with Play); allowed in offline mode | On |
| 2a | `radio_state.rs` `check_added` (`probe_for(StationAdded)`), from `stream_add` | The new stream URL, once | Check a station the owner just added | No | Offline mode | On |
| 3 | `radio_state.rs` background loop (`probe_for(RadioCheck)`) | One station at a time, spread over the period | Station freshness (Offline group, "Unreachable since …") | No | `radio.background_check` = off, daily or weekly (Settings, Radio); offline mode stops it | **Off** (was every 6 hours, always on) |
| 4 | `radio.rs` `GET /radio/art` (Radio cards; Now playing for a station) | A station's logo URL, or the cover a stream announces for what is playing (`amgArtworkURL="..."` in its title) | Radio cover art, kept on the unit after the first fetch so it shows offline | No: art already on the unit is served from disk | `network.radio_art` (older name `station_logos`) | On (approved by the owner 2026-12-07) |
| 5 | `radio.rs` `GET /radio/search`, Radio page **Search directory** and **Find new stream** | `*.api.radio-browser.info` | Find stations and replacement streams | No | `network.radio_directory` | On (owner presses the button) |
| 6 | `firmware.rs` `latest`, **Check for firmware** (`/firmware?refresh=1`, `/firmware/boards?refresh=1`) | `api.github.com/repos/nymble/trillium/releases/latest` | Latest Trillium firmware release | No | `network.firmware_release` | On (owner presses the button) |
| 7 | `firmware.rs` `fetch` (release) | The release's UF2 asset on GitHub | Store a published firmware image | No | `network.firmware_release` | On (owner presses the button) |
| 8 | `firmware.rs` `fetch` (ci) via `gh` | GitHub Actions artifacts | Store a CI firmware build | No (needs `gh` and a login; not on a product unit) | `network.firmware_release` | On (owner presses the button) |
| 9 | `update_cli.rs` (`trillium-base update check / apply / auto`, `tbase-update.timer`) | `api.github.com`, `github.com/.../releases/download/...` | Signed application updates | No | `updates.mode` for the timer; offline mode stops all | **Off** (`updates.mode = "off"`) |
| 11 | `eqmeasure.rs` `fetch_cal`, **Fetch** in Measure a speaker, `trillium-base eq cal fetch SERIAL` | `www.minidsp.com/scripts/umikcal/umik.php/SERIAL.txt` and `umik90.php/SERIAL_90deg.txt` | A UMIK-1's calibration files, kept on the unit | Yes: import the file by hand | Offline mode (`Feature::MicCalibration`; the owner's own request) | On (owner presses Fetch) |
| 10 | — | — | Online album art or metadata lookup | — | `network.artwork_lookup` (reserved; nothing uses it) | Off |

On a **new unit**, rows 5 to 9 (the station directory, the firmware and application update
checks) also make no request until the owner answers the two welcome questions
(docs/first-run.md): the switches start off and the unit refuses them with "Not set up yet".
A unit set up before that question existed is treated as answered and keeps its switches.

With **offline mode** on, rows 2a to 10 make no request: `net::curl` refuses before a
command is built, and the console says "Offline mode is on". Row 1 still opens a station
when the owner presses Play, and says plainly that it may not play.

A check the policy refuses opens nothing and records nothing, so offline mode never marks
a station as failing. A station that did fail its check shows as unavailable ("Won't play
here", "Unreachable since …", the Offline group), never as "checked just now".

## Radio cover art: failure handling

Approved 2026-12-07 as an online feature, on by default, with its own switch, and stopped
by offline mode. Code: `tbased/src/radio.rs` (`art`, `fetch_art`, `judge_art`,
`announced_art`); page side `web/radio.js` (cards) and `web/music.js` (`muStreamArt`).

- **Order.** Now playing for a station shows the cover the stream announces, else the
  station's logo, else the station's initials. Cards show the logo or the initials. The
  page paints the placeholder first and swaps in a picture only when one arrives, so art
  never holds up playback or the page.
- **Cache first.** Art already fetched is served from `<radio dir>/art/` on the data drive
  (bounded to 3000 files) whatever the network state, so it shows offline.
- **Off or offline.** No fetch; 404, and the page keeps its logo or placeholder.
- **Short and bounded.** At most three network fetches at once; the page waits at most
  2 s for a slot (then 503 and the placeholder). Each fetch: 3 s to connect, 8 s in all,
  http(s) only, at most 4 redirects, public addresses only (no LAN, loopback or `.local`),
  under `taskset -c 0-2 nice -n 19`, never on the audio CPU.
- **No network, DNS failure, refused, TLS failure, timeout** (curl 5, 6, 7, 28, 35, 52,
  55, 56): no art, retried after 10 minutes.
- **HTTP error, not an image, empty, oversized** (curl 22 or 63, or the bytes are not
  PNG, JPEG, GIF, WebP, ICO or SVG, or more than 1.5 MB): no art, remembered for 6 hours.
  The type is decided from the bytes, not from the server's Content-Type.
- **Remote text is never metadata.** Only the image address is taken from a stream
  title; the title shown is the sanitised "Artist - Title" (see Now-playing text). An
  SVG is served with `Content-Security-Policy: sandbox`.
- **Tests.** `radio::tests::art_network_failures_retry_soon`,
  `art_bad_answers_are_remembered`, `art_images_pass`, `miss_markers_expire`,
  `offline_or_off_fetches_nothing`, `announced_cover_is_an_address_only`, and
  `art_fetch_failure_paths` (real curl against a local server: refused, DNS, HTTP 500
  and 404, junk with an image type, oversized, a real image).

## In the browser

The console page loads nothing from the internet. Its `Content-Security-Policy` includes
`img-src 'self' data: blob:`, so even a stray remote image URL is not loaded; station
logos and stream covers come through row 4. Links to websites are plain links that open only when clicked:

| Link | Where | Switch |
|---|---|---|
| MusicBrainz ↗ (album page) | `web/music.js` `muMbLink` | `network.web_links` |
| Website ↗ (station card) | `web/radio.js` | `network.web_links` |
| Trillium Base, Source, Releases, Support (About card, page footer) | `web/app.js`, `web/index.html` | always shown (project links) |

## Local traffic (never gated)

| What | Where | Notes |
|---|---|---|
| MPD control | `zpod-mpd` (`UnixStream` to the unit's MPD socket, else `127.0.0.1:6600`) | Local socket only |
| CLI to service | `tbasectl` to `127.0.0.1:<port>` | Loopback |
| Libraries: folders, USB drives, SMB and NAS shares | `tbase-music` `smb.rs`, `sources.rs`, `cache.rs` | The owner's own libraries; exempt from the policy |
| Recording archive to the NAS | `settings.archive` | Off by default; LAN share |
| Spoken libraries | `tbase-music::spoken` | Local and NAS copies only; descriptions come from sidecar files and tags |
| Discovery | `avahi-browse` (`tbase-music` `discover.rs`), mDNS records | Link-local |
| AirPlay 2 receive and send | `shairport-sync`, PipeWire RAOP (`tbase-airplay-*`) | LAN speakers |
| AES67 streams and PTP | `aoip.rs`, `ptp4l` | LAN multicast, off by default |
| Bluetooth MIDI | `bluetoothctl` | Radio link, not IP |

## Operating system (outside tbased)

| What | Notes |
|---|---|
| NTP (`systemd-timesyncd`) | Uses the Debian pool today; see [proposals/egress-allowlist.md](proposals/egress-allowlist.md) for the router-only proposal |
| apt | Manual or in an approved window only |
| DHCP, DNS | Router |

## Owner and workstation tools (run by hand, never by the service)

| Script | Calls | Purpose |
|---|---|---|
| `tools/radio-catalog.py` | somafm.com, station sites, radio-browser.info | Build the built-in station list on a workstation (`pi-check` opens streams from the unit when run by hand) |
| `tools/radio-import.py` | radio-browser.info, internet-radio.com, a saved Wikipedia page | Import station sources |
| `scripts/tbase-samples.py` | Pinned FreePats URLs, raw.githubusercontent.com (VCSL, pinned commits) | Install sample banks once |
| `scripts/fetch-music-demo.sh` | archive.org | Demo music for testing |
| `scripts/install-console.sh` | sh.rustup.rs | Toolchain for a source build |
| `image/build.sh` | apt mirrors, git | Image build on a workstation |

## ZPOD crates used by trillium-base

| Crate | Network | Notes |
|---|---|---|
| `zpod-mpd` | Local MPD socket or `127.0.0.1:6600` | No internet |
| `zpod-voices` | None | |
| `zpod-midi` | None | |
| `zpod-music-core` | None (starts `aplay`) | |

No ZPOD change was needed for this audit.

## Spoken book descriptions

`tbase_music::display::description` (used by the Spoken scan and on the saved Spoken
index when tbased starts): plain text, HTML removed (`<p>` and `<br>` become paragraph
breaks), a few paragraphs and at most 2,000 characters, cut back to the end of a sentence
with an ellipsis (or at a word when no sentence ends in the second half). A chat
assistant's text ("Would you like …", "Let me know …", "As an AI …", "Executive summary",
long numbered answers with Pros/Cons) or a key="value" dump is dropped, and the page shows
no description. Paragraph breaks show in the Spoken item page (`white-space: pre-line`).

## Stored names

Music stores each file's tags as JSON in `holding.meta` and reuses them while the file is
unchanged, so a tag an earlier build stored is not re-read by a scan. The rebuild that every
scan runs cleans those stored names (`display::tag`, with the folder or file-name fallback
when a name is dropped). So an ordinary `POST /api/v1/music/scan` (`trillium-base music
scan`) re-cleans them; no special flag is needed. tbased starts one scan about 15 s after
it starts.

## Now-playing text

Text shown as now playing or album information comes from the files' tags, folder names,
the catalog (`album.yaml`), and for a live station the stream's own name (`icy-name`) and
title (ICY `StreamTitle`, Ogg comments). All of it passes through
`tbase_music::display`: one plain line, no control or invisible formatting characters,
names capped at 200 characters, station names at 120, live titles at 160; a paragraph,
many sentences or more than 400 characters is dropped (a tag then falls back to the
folder or file name). Broadcaster key="value" dumps (`Artist - text="Song" song_spot=...
amgArtworkURL=...`) are reduced to "Artist - Song". The page renders all of it as text.
