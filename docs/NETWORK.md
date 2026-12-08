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
| 2 | `radio_state.rs` `probe`, `POST /radio/check` | The stream URL, about 12 KB | Check a station just before or after it is played | No | `RadioPlay` (with Play) | On |
| 3 | `radio_state.rs` background loop | Every saved and built-in station, one at a time | Station freshness ("Checked 12 min ago", Offline group) | No | Station checks (Radio settings) and offline mode | **Off** (was every 6 hours, always on) |
| 4 | `radio.rs` `GET /radio/art` | A station's logo URL (station website, favicon) | Station logos, kept on the unit after the first fetch | No: logos already on the unit are served from disk | `network.station_logos` | **Off** (was on: fetched on first view) |
| 5 | `radio.rs` `GET /radio/search`, Radio page **Search directory** and **Find new stream** | `*.api.radio-browser.info` | Find stations and replacement streams | No | `network.radio_directory` | On (owner presses the button) |
| 6 | `firmware.rs` `latest`, **Check for firmware** (`/firmware?refresh=1`, `/firmware/boards?refresh=1`) | `api.github.com/repos/nymble/trillium/releases/latest` | Latest Trillium firmware release | No | `network.firmware_release` | On (owner presses the button) |
| 7 | `firmware.rs` `fetch` (release) | The release's UF2 asset on GitHub | Store a published firmware image | No | `network.firmware_release` | On (owner presses the button) |
| 8 | `firmware.rs` `fetch` (ci) via `gh` | GitHub Actions artifacts | Store a CI firmware build | No (needs `gh` and a login; not on a product unit) | `network.firmware_release` | On (owner presses the button) |
| 9 | `update_cli.rs` (`trillium-base update check / apply / auto`, `tbase-update.timer`) | `api.github.com`, `github.com/.../releases/download/...` | Signed application updates | No | `updates.mode` for the timer; offline mode stops all | **Off** (`updates.mode = "off"`) |
| 10 | — | — | Online album art or metadata lookup | — | `network.artwork_lookup` (reserved; nothing uses it) | Off |

With **offline mode** on, rows 2 to 10 make no request: `net::curl` refuses before a
command is built, and the console says "Offline mode is on". Row 1 still opens a station
when the owner presses Play, and says plainly that it may not play.

## In the browser

The console page loads nothing from the internet. Its `Content-Security-Policy` includes
`img-src 'self' data: blob:`, so even a stray remote image URL is not loaded; station
logos come through row 4. Links to websites are plain links that open only when clicked:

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

## Now-playing text

Text shown as now playing or album information comes from the files' tags, folder names,
the catalog (`album.yaml`), and for a live station the stream's own name (`icy-name`) and
title (ICY `StreamTitle`, Ogg comments). All of it passes through
`tbase_music::display`: one plain line, no control or invisible formatting characters,
names capped at 200 characters, station names at 120, live titles at 160; a paragraph,
many sentences or more than 400 characters is dropped (a tag then falls back to the
folder or file name). Broadcaster key="value" dumps (`Artist - text="Song" song_spot=...
amgArtworkURL=...`) are reduced to "Artist - Song". The page renders all of it as text.
