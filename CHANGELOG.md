<!-- Copyright (C) 2026 Paul Lambert. SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Changelog

The workspace version is the Trillium Console / pilabd version advertised on the LAN. API remains `/api/v1`. This file is the release notes for software builds. An SD image, git tag or GitHub release is a separate step and is not made from this entry alone.

## Unreleased

- **Console: the system drive is easier to find and no longer offered as new drives.** The System
  page's Storage table shows each NVMe drive's verdict, a *Set up as system drive…* link to the
  System drive card, and what each partition of the A/B layout is for. Settings, Drives no longer
  lists the partitions of a disk that holds the system (any A/B layout label, or mounted at `/`,
  `/boot/firmware` or `/data`), and shows `/data` once as built-in storage. The image now
  includes `ethtool`, which the Ethernet power-saving control needs. Found in the first console-only
  NVMe install on a Pi 5 with a Samsung 990 (2026-12-19); these changes are tested with fixtures
  only.
- Console: the System drive help no longer says that installing is unavailable.
- **Install progress.** The system copy reports how much is copied ("1.5 of 3.0 GB copied") and a
  percent bar every 2 s; the install shows "step N of 10", minutes so far and an overall bar.
  Tested with unit tests only. The install and update panels keep asking while the console restarts
  for the final copy, instead of freezing before *Restart now* (seen on the first hardware install).
- **Boot pairing QR easier to scan.** The HDMI code now uses square two-cell modules and the
  standard 4-module quiet zone when the screen has room (1080p), falling back to the compact form
  on small screens. The compact form with a 2-module margin was not read by an iPhone (2026-12-19).
  Not yet tested on the Pi.
- **Record no longer starts a silent take by itself.** With the player stopped and no input armed,
  Record now asks first ("Nothing to record") and offers *Record the synth anyway*; the API refuses
  `from: auto` in that case unless `allow_missing` or `from: synth` is given. On the first hardware
  run a take recorded silence until stopped. Tested with unit tests only.
- **Services that are not in the image say so.** AirPlay, Faust web controls, SuperCollider and VNC
  are add-ons the slim image leaves out; their switches could only fail. The Services card now
  shows "not installed" for a service whose programs are missing, and the API refuses to start it
  with that reason. Tested with unit tests only.
- **Name the unit in the setup guide.** The guide's *Name and clock* step renames the unit
  (`POST /api/v1/system/name`, privd `SetHostname`) and links to the new `name.local` address. The
  guide now opens right after the first pairing; it used to check once at page load, before
  pairing, and so never opened on a new unit. Tested with unit tests only.
- The music watchdog no longer restarts a player that is not installed (it failed every 2 minutes
  on images without MPD).
- **A/B system updates.** A signed system release (`system-manifest.json`, `.minisig`, the image) is
  written into the idle slot, tried with one restart (`reboot "0 tryboot"`) and committed by
  `tbase-slot-commit.service` only when the console answers with the new version; otherwise the
  unit returns to the old slot. Console (System drive card), `trillium-base system update`,
  `/api/v1/system/update/*`, `tools/system-release.sh`. Boot partitions in the A/B layout are now
  512 MiB, the size of the image's own. Tested with a recording stand-in only. See
  docs/system-updates.md.
- **Install the system on NVMe from the console.** Settings, System drive, *Install the system here…*;
  `trillium-base system install DRIVE_ID`; `POST /api/v1/system/install/{plan,arm,cancel,restart}` and
  `GET .../status`. GPT A/B layout (TBCONFIG, boot A/B, root A/B, `/data`), the running system copied
  to slot A, bootloader set to NVMe first with the SD card as fallback. Needs ERASE typed for a drive
  that is not blank and a press of the unit's power button. Runs in `tbase-privd` (new requests
  `install_*`). Tested with a recording stand-in only, not on hardware. See docs/system-drive.md.
- **System drive report (read-only).** Settings, System drive; `trillium-base system drives [--json]`; `GET /api/v1/system/drives`. Shows where the unit started from, the bootloader version, start-up order and `PCIE_PROBE`, every disk with its partitions, and for NVMe drives the PCIe link, SMART health and whether the drive is fit for the A/B system layout. Gathered by `tbase-privd` (new request `system_inspect`, no arguments) through the new crate `tbase-system`. First phase of console-driven NVMe setup; nothing is written. Tested with fixtures only. See docs/system-drive.md.
- Image: no cloud-init. The root filesystem grows once on first boot (`trillium-growroot`), and
  SSH keys come only from `authorized_keys` on the boot partition. Raspberry Pi Imager
  customisation is no longer read.
- Image: apt timers, boot-time EEPROM update and the network-online wait are masked; the console
  no longer waits for the network. Shorter boot: no splash, no camera or DSI probing,
  `quiet loglevel=3`. See [docs/boot-and-network.md](docs/boot-and-network.md). Not tested on
  hardware.

## 0.4.0-beta.5 (2026-12-18)

**SD card image, beta, not yet started on a Raspberry Pi.** First image with the Trillium RT kernel, the PCIe connector turned on for NVMe adapters, and the console running as its own account.

- Fixed: on a unit whose console runs as the account `tbase`, `trillium-base pair` and `trillium-base update` run as `lab` worked on `lab`'s files. Pairing codes from SSH, and the HDMI code after a reboot, were rejected. Both commands now run as the console's account (through sudo for a login account), and the other commands read the console's current token, so they keep working after `pair --rotate`.
- Fixed: clicking *Show a pairing code* several times could stall the whole console for about a second per burst and show a code that did not work. The handler did its file work and ran qrencode on one of the daemon's two async workers, and overlapping requests shared one temp file. Pairing is now one reusable state machine (src/enroll.rs) shared by the console, the API and `trillium-base pair`: a repeated click shows the same active code, *New code* replaces it, *Withdraw* cancels it, writes are atomic (unique temp file, fsync, rename) under a file lock, and file work runs off the async workers. Wrong codes are limited per address (5, then a 10-minute lockout) with a per-code backstop (20), and the failure count survives a restart. New: `GET/DELETE /api/v1/pair/code`, `trillium-base pair --status | --cancel`. See docs/enrollment.md.
- **AirPlay sessions are supervised.** A speaker that drops its AirPlay session while music plays (PipeWire's raop-sink never reconnects by itself) is detected within about 6 s and reopened automatically, at most 3 times in 10 minutes, without changing any volume. The Speakers sheet shows Streaming, Connecting, Idle or Stalled per AirPlay speaker, labels Apple stereo pair leader and follower, has a Reconnect button and a collapsible PipeWire & AirPlay sessions panel. New: GET /api/v1/audio/pipewire, POST /api/v1/music/outputs/reconnect, trillium-base music sessions and music reconnect NAME. See docs/audio-supervision.md.
- Per-player speakers: Music and Spoken can each play on their own speakers (Speakers sheet pills; PUT /music/outputs with source), side by side when disjoint. New Signal fabric (GET /fabric, POST /fabric/reconcile, trillium-base fabric, console view) shows every source, destination and link, and removes orphans without touching volumes.
- Fixed: the console could stop answering while switching between Music and Spoken. Spoken wrote its listening state (with an fsync) on the request and pause paths, and on a busy SD card one write could wait many seconds, holding the web server and the arbiter. The state is now written by one background writer (newest wins). Fixed: on a narrow window the Now playing chip pushed the level over the Trillium Base name; it now has its own place in the header and its own row on narrow screens.
- **One player per destination (playback arbiter).** Starting Spoken pauses Music on the same speakers and starting Music pauses Spoken; stopping leaves the speakers quiet (nothing resumes by itself). Queueing Music (append, play next) no longer pauses Spoken. A compact Now playing chip in the header shows what plays where with one-click Stop; Music, Radio and Spoken pages say when the other player is playing. `GET /api/v1/playback`, `POST /api/v1/playback/stop`, `trillium-base playback`. See docs/playback-architecture.md.
- Fixed: two Spoken streams could play at once, and Stop could miss one (overlapping start requests left an untracked player thread with its own `pw-cat`). Starts and stops are now serialized, a stopped stream is killed and reaped at once, and a late thread can never change the current state.
- **Record: armed inputs, live meters, gain and clip.** The Record page lists each armed input with a *connected* / *missing* badge (Record captures inputs attached to the unit, not the browser microphone), a live pre-record meter, an inline gain slider (−60 to +24 dB, the same per-input gain as Signals) and a peak / CLIP indicator (−0.1 dBFS, held 2 s). While the page is open, armed inputs stay linked into their metering slots (a 15 s lease renewed by the page); they reach the DAC only when Monitor is on, so there is no monitoring bleed. A synth take with an armed input that is not attached is refused with a warning unless you choose *Record anyway* (`allow_missing`, `trillium-base record on --allow-missing`). New: `GET /api/v1/record/ready`, `POST /api/v1/record/preview`, `trillium-base record ready`.
- **Restart audio devices.** Settings → Audio and the unclaimed sound card notice have a working *Restart audio devices* button (`POST /api/v1/audio/restart-devices`, `trillium-base audio restart-devices`): it restarts WirePlumber, waits for it and for USB cards to be taken up, and reports. Volumes are never changed. When a USB sound card stays unclaimed by PipeWire for more than 10 s, the unit restarts WirePlumber once by itself: at most one nudge per stuck episode, at most every 10 minutes, never during a take; if the card is still stuck 30 s later it asks for a replug.
- **First start asks about each network feature.** The welcome card (and `trillium-base firstrun`, `GET/POST /api/v1/firstrun`) now asks you to approve each network feature one by one: album art from radio streams, artwork lookup, the radio station directory, firmware and software release checks, and web links. Every question is pre-set to the default (radio directory and firmware release checks on, artwork lookup off) so Enter or Done keeps today's behaviour. A unit that was already set up is still never asked. `trillium-base firstrun answer --defaults` accepts all the defaults. See docs/first-run.md.
- **Drive tests with human prompts (PL-31).** `trillium-base drivetest` and Settings > Drive tests walk a person through unplugging without Eject, a failed check, repair, and exFAT, ext4 and NTFS drives, step by step ("Unplug the drive now"), detect each event, check the result and keep a report. It never formats or writes to a drive, and never uses 5TB_01. See docs/drivetest.md.
- Fixed: setting the Zero microphone on or off over the config port could hang (the PCM reader blocked in read and the bridge was stopped while a lock was held). It is now polled with a timeout and the bridge is stopped outside the lock (PR #7).
- The releases for 0.4.0-beta.2 and 0.4.0-beta.3 were withdrawn on 8 December 2026 (tags kept); use 0.4.0-beta.4.
- **Output chain (EQ stage E1).** A per-speaker filter chain: up to 20 EQ bands per channel (bell, shelves, low and high pass, notch, all pass), delay up to 500 ms, polarity and a trim, run as its own PipeWire client (`tbase-eq@<id>.service`) so the main audio graph is untouched. **Off by default**: nothing changes until a chain is set up and turned on, and turning it off puts the direct path back. Nothing changes a volume or a speaker level; the trim is yours. Console page *Output chain* (Settings → Advanced), Equalizer APO / AutoEq / REW text import and export, a Check, and `trillium-base eq ...`. See docs/eq.md.
- **What a take records.** *Before the chain* (default, as before) or *after the chain*; each take notes which. A running chain shows the output as processed in the bit-perfect check.
- **Speaker measurement.** Exponential-sweep capture through a microphone, deconvolution, a UMIK-1 calibration file (imported once, per unit), saved results drawn over the chain's curve. Ready for the UMIK-1; refused while music or Spoken plays, and the sweep is played only after a confirmation.
- Known limits: the synth is not routed through a chain; no limiter in the chain; PipeWire restarts a filter when its settings change, so a change while music plays can click once, and turning a chain on while music plays can drop out once. Cost: about 1 to 2 % of one core, no measurable extra latency (docs/eq.md).

## 0.4.0-beta.4 (2026-12-08)

**Test build, development signing key.** This pre-release is signed with the project's development update key, not a production key.

- **First-start questions.** A new unit asks before it uses the internet for the radio station directory and for software and firmware update checks: a one-time welcome card with two questions (Allow or Not now). Until they are answered both stay off. The answers can be changed later in Settings. `trillium-base firstrun`, `GET/POST /api/v1/firstrun`. A unit that was already set up is not asked and keeps its settings. See docs/first-run.md.
- Offline-first network policy and the Spoken description limit from the main branch (PL-34, PR #5 and #6) are included.
- Upgrading: a unit on 0.4.0-beta.2 cannot fetch updates from GitHub (the updater bug fixed in beta.3) and must be updated once by hand; a unit on 0.4.0-beta.3 updates itself from Settings > Updates, or with `trillium-base update check` then `apply`.

## 0.4.0-beta.3 (2026-12-05)

*Withdrawn: the GitHub release was deleted on 8 December 2026 (the tag is kept). Use 0.4.0-beta.4.*

- **Updates from GitHub Releases work.** The updater looked for the signature next to the address a download was redirected to; GitHub sends release downloads to one-off storage addresses, so 0.4.0-beta.2 could not check for or install updates from GitHub ("signature file unreadable"). The signature and files are now found next to the release address. Units on 0.4.0-beta.2 need this build installed once by hand (Settings > Updates cannot fetch it); later updates work from the console.

## 0.4.0-beta.2 (2026-12-05)

*Withdrawn: the GitHub release was deleted on 8 December 2026 (the tag is kept). Use 0.4.0-beta.4.*

First published pre-release (beta channel). It includes everything below that was previously listed as unreleased.

### Drives and offline library items

- **Drives are managed from the console.** Settings → *Drives* lists registered drives with state, role (library, staging, archive, capture), access (read-only or read-write), free space and health (SMART), with **Eject**, **Attach**, **Check**, **Repair**, **Rename**, role/access and **Forget**. Repair and Forget ask for confirmation. Drives are registered by file-system UUID and mount at `/media/tbase/<name>`; the existing library drive keeps `/data/tbase`.
- **Checked before writing.** A drive is checked read-only (`fsck -n`) before a writable mount; if the check fails it is mounted read-only and the card offers Repair. Repair never runs on its own. exFAT, FAT32 and ext4 are supported (exfatprogs, dosfstools, e2fsprogs added to the image).
- **Safe eject.** Eject stops playback from the drive, waits for open files (and names the program if one stays busy), syncs, unmounts, optionally powers the drive off, then shows "safe to unplug". Unplugging without Eject is detected and cleaned up. Empty mount points carry a marker so nothing writes into the SD card by mistake.
- **New drives are never mounted writable by themselves.** The card offers Add or Ignore. The desktop automounter leaves registered drives alone.
- **Boot does not depend on USB drives.** On first start the library drive's fixed mount entry is taken over by the drive manager (the old entry is kept as a backup and the system mount table is verified).
- **Offline items.** Library items on a drive that is not attached stay in the library, marked offline with the drive's name, and cannot be played (Spoken says which drive to plug in; Music shows *Offline*). Copies on the NAS or in the Music cache keep playing. When the drive comes back, items return without rescanning unchanged files; Spoken keeps a copy of the drive's manifest on the SD card for this.
- `trillium-base storage [list|add|eject|attach|check|repair|rename|set|forget|ignore|unignore]`, `/api/v1/storage/drives`. See docs/storage.md.

### Updates

- **Signed application updates.** Units fetch a signed `manifest.json` (minisign, Ed25519; public key compiled in from `keys/update-signing.pub`) from GitHub Releases (pre-release = beta), check each file's size and sha256, refuse downgrades, swap `tbased`, `tbasectl` and `tbase-fw` in atomically with the previous build kept, restart only tbased and roll back automatically if port 8410 does not answer 200 within 10 s. `trillium-base update [status|check|apply|rollback|auto]`, Settings → *Updates* (mode off / notify / automatic, channel, window), `/api/v1/updates`, `tbase-update.timer` (enabled only while the mode is not off). Licensing hook: optional `entitlement` in the manifest, not enforced. `tools/release.sh` builds, signs and (with approval) publishes. Default mode is off. See docs/updates.md.

### Network audio

- Unit mode is one choice, **AirPlay** (default, the older name standalone) or **Multi-device** (the older name multi-unit). Multi-device starts PTP over UDP, stops AirPlay 2 receive (nqptp holds the same UDP ports), and switches Energy-Efficient Ethernet off on eth0. AirPlay mode does the reverse. The console warns that an EEE change can drop the link for a few seconds, and shows a short How to use on the Network audio card. The system clock is not changed. `trillium-base net mode [airplay|multi-device]`.
- AES67/RTP **sends and receives** (48 kHz, 24-bit, 1 ms packets, multicast, TTL 1, SAP announce and discovery) and **hub buses** (mix any received stream, capture or sink monitor with per-input and per-bus gain, mute and delay in whole samples, out to the DAC, an AirPlay speaker or a new send). One separate PipeWire client, `tbase-aes67`, started only while something is on; everything is off by default. Settings → *Network audio*, `/api/v1/aoip`, `trillium-base net`. See docs/network-audio.md.
- Unit **profile** (`[system]`): *standalone* (default, unchanged behaviour) or *multi-unit*, which runs PTP (`linuxptp`: ptp4l, phc2sys) and switches Energy-Efficient Ethernet off on eth0. PTP state, offset, packet loss, jitter and dropouts in the card and `GET /api/v1/net/ptp`.

### Music

- Album-grid play buttons stay hidden on a phone or tablet (`hover: none`) so a tap opens the album; they appear on hover on a computer, or when the tile or button is keyboard-focused. Hidden buttons do not catch taps. The control is a 38 px glass disc with an accent play glyph, not a solid orange fill. The same treatment is used on Spoken tiles and list rows.
- Album grid on a phone or tablet: the list arrives as a lean page (about 80 albums, then more as you scroll) instead of the whole library at once, cover art loads as ordinary images (Safari can cache them) after pairing sets a cookie, JS and CSS are gzip-compressed, and cover responses carry an ETag. The full list was about 1.1 MB (235 KB gzip) for 1,052 albums and every cover went through JavaScript as a blob, which made the Music page laggy on an iPad over Wi-Fi.

### Console layout

- **Patch panel**: the panel stops growing at about 1160 px and centers, sliders stop at 180 px, device cards grow to fit their controls (no more titles overlapping the card above), and below about 760 px the panel scrolls sideways instead of crushing. A card's level now follows its side: a USB card with both a capture and a playback node (Yeti Nano) shows the capture level on the left and the headphone output level on the right. A saved input that is not plugged in is tagged "not present".
- **Radio**: one *Genre* row, from the category tags, so each name appears once with one count. The old primary-genre chip row is gone (`group` is still used for Featured sort and a station's primary label). *All* is lit only when no view or genre is chosen; clicking it clears the genre. The row wraps, with *More genres* at narrow widths.

### Engines

- FluidSynth is only the Trillium unit (`tbase-fluidsynth`). The distro user unit `fluidsynth.service` (a second General MIDI instance started at login) is stopped, disabled and masked when tbased starts, and again when FluidSynth is started or stopped from Sounds & apps. Starting an already-running engine is a no-op, so a tbased restart cannot create a second process. The mask runs only against the user session, with a timeout, and is started on a background thread so it cannot delay the console port opening.

### Firmware

- New **Firmware** page in the left nav: boards plugged into the Base with installed and latest firmware, **Upgrade** with a typed confirmation, live progress (bootloader, drive, backup, write, restart, verify), **Restore previous** from the automatic backup, stored images (CI build, published release or upload) and backups. Old Devices-card firmware endpoints are kept.
- `trillium-base firmware list | images | backups | fetch | inspect | flash [--dry-run|--yes] | restore | job` (`--json` for scripts and agents), plus the stand-alone `tbase-fw`.
- The logic is a new portable crate, `tbase-firmware` (no service or web dependencies; for reuse on ZPOD), with a board allow-list in `boards.toml`: the Trillium XIAO nRF52840 Sense is flashable, the Trillium Zero (Nordic `1915:1025`) is read-only. Image rules are ported from nymble/trillium `tools/xiao_uf2.py` (vendored as `tools/xiao_uf2.py` and run as a second check), version compare from the Trillium app. `scripts/fetch-firmware.sh` brings the latest CI build over from a machine with `gh`. See `docs/firmware.md`.
- The renamed Trillium firmware (product `Trillium`, ports `Trillium MIDI 1/2`, manufacturer `M-of-N`) is matched by USB id first and now also by name; stored settings gain the new name prefix automatically.

### Radio

- Radio has its own left-nav page, built around stations rather than albums and queues: a station list with favourites, a now-playing panel with the live stream title when the station sends one (ICY title), play/stop (no seek or queue), a recently-played list, adding a station by URL, and the same output picker as Music. Playback is still MPD stream URLs through the existing `/api/v1/music/streams` and play APIs. The Radio tab is removed from Music. `#music/radio` and a saved Music tab of Radio open the new page. A live title change is pushed to the browser as soon as it arrives, not only every 5 s.

- Radio pass 2: 124 built-in stations (SomaFM, Radio Paradise, KEXP, NTS and its mixtapes, WFMU, dublab, KFJC and other college and community stations, public radio, classical and jazz channels, ambient and drone, noise), each opened from the unit before it was listed (`tools/radio-catalog.py`, data in `web/data/radio-stations.json`). Cards show a logo, place, genre tags, a plain-language description, codec and bitrate, an ads note, a website link, play and favourite. Genre filters, a search box, and a **Search directory** button for the public radio-browser.info directory (`GET /api/v1/radio/search`); a directory station can be tried and then saved to My stations. Logos are fetched once by the unit and served from its disk (`GET /api/v1/radio/art`). Saved streams, favourites and recently played are kept.

- Radio catalog pass 3: 28 stations from the “Instead of Doomscrolling” list (and the author’s public Sublime collection) added after each stream was opened from the unit. Cards show a “via Instead of Doomscrolling” source line. NTS, dublab, Cashmere and radio aporee were already in the list and were not duplicated. The Lot Radio and Soho Radio Culture were skipped (HLS-only video feed, and unreachable culture-channel streams). The built-in list is now 152 stations.
- Radio catalog pass 4: the built-in list grows from 152 to 450 stations. Every entry now has a primary genre (`group`) and category tags (`cats`: jazz, classical, ambient & drone, electronic, freeform & eclectic, world & regional, news & talk, community & college, experimental & art, noise & sleep, rock & folk, pop & hits, public radio), a country or city, a language, an ad-free note, a format note (`fmt`) and a longer description. The Radio page filters on the tags. Added after each stream was opened from the unit (three at a time, a few kilobytes each, never on the audio CPU): 203 jazz streams from internet-radio.com (all pages; the same station at several bit rates kept once, at its best rate; six dead streams dropped) and 95 stations from Wikipedia's list of internet radio stations, whose streams were found in the radio-browser.info directory or on the station's own site. Cards show a "via …" source line. The Lot Radio and other video or HLS-only channels are skipped for now. Descriptions of imported stations are assembled from the directory's own facts (type, styles, place, stream format) rather than copied. `tools/radio-catalog.py` builds the list; `tools/radio-import.py` fetches the two sources into `tools/radio-sources/`; `tools/radio_notes.py` holds the categories and curated notes.
- Radio **My stations** redesign. My stations is now your own ordered list of stations, kept on the unit (`~/.config/trillium-base/radio.json`), not the old "saved streams" list. Press ☆ on any station (built-in, a directory result, or one you added) to put it there; **Remove from list** only takes it off the list, the station is kept. Drag a card (or use ↑ ↓) to reorder, with Sort set to *My order*. Streams you add by URL or from a directory search appear under **Added by you**, where **Delete…** (with a confirmation) removes the stream from the unit. Built-in stations you do not want can be hidden (**Hide**, **Show hidden** brings them back). A **Sort** control offers Featured/My order, Name, Genre and Recently played, with unreachable stations last. The first visit moves your browser's old favourites and every stream you had added into My stations.
- Radio **stream health**. Every station (built-in and added) is opened from the unit about every 6 hours, one at a time, reading a few kilobytes under `taskset -c 0-2 nice -n 19`, and again just before you press Play. Cards show "Checked 12 min ago" or "Unreachable since Tue 3:10 PM". A station that has not answered for 3 days moves to an **Offline** group (and an Offline filter); it stays listed, is still checked every 6 hours, and comes back by itself when it answers. **Find new stream** searches radio-browser.info for another address, tests it from the unit, and swaps it in (for a built-in station as a replacement you can undo with "Use the built-in stream again"). If the pre-play check fails, Radio says so and still tries to play. Health is kept in `radio/health.json` on the data drive.
- The Radio page stays quick with 450 stations: 48 cards at a time with more loading as you scroll, logos loaded lazily, and tag chips beside the genre chips. The logo cache moved to the data drive (`/data/tbase/radio/art`, up to 3000 images) when it is mounted; existing logos are moved across on the first start. New endpoints: `/radio/state`, `/radio/mine`, `/radio/hidden`, `/radio/played`, `/radio/override`, `/radio/migrate`, `/radio/check`.
- Spoken sits directly after Music in the left nav (and the phone bar).

### Spoken (console app, alpha)

- Storage marks on titles are two small icons, never a badge over the cover: a drive if a copy is on this Pi, a shelf if it lives in another library. Hover or click the drive for the path and size, and to remove the local copy (kept until you remove it). Hover or click the shelf for each library location in full, and to copy the title to this Pi (which then shows the drive mark). A spinner on the drive mark shows a copy in progress. Temporary cache copies still display as on this Pi, with a note in the popover and a “Keep on this Pi” action; the temporary choice is hidden from the rest of the Spoken UI. Filters are All / On this Pi / Remote only, with a one-line key under them. All titles can be shown as tiles or as a list.

- **All titles** shows every title until you choose a filter. Filters are chips for where an item is (NAS only, on the Pi, kept offline, pinned), library, kind, category and author, with *Clear all*; they live in the address, so Back and links work and a plain *All titles* is never narrowed by an earlier search.
- Spoken items belong to **libraries**: the NAS spoken archive (remote, read-only) and a Pi-local library on the unit's drive (`[local] dir`, default `/data/tbase`, library `library/spoken`, manifest `manifest.json`). One item keeps one `item_id` across libraries; Details lists each library's copy. A new **Libraries** tab reviews libraries, the drive (free space, cap, pinned and temporary totals), what each category would cost to pull, and what is on the Pi.
- The Pi library drive is exFAT (mounted at `/data/tbase`): names that the volume rejects (`: ? " * < > | \`) are sanitized and recorded in the manifest; staging is `<dir>/staging/from-nas`. No symlinks, and POSIX permission bits are not required.
- **Keep offline** (temporary copy, evicted oldest-used first above a cap) and **Pin to Pi archive** (permanent copy with its sidecars, cover and series art), plus **Remove local copy**, one item at a time or for a whole selection (*Select*, e.g. all Science fiction). Copies go one way, NAS to Pi, are verified by size and sha256 before they appear, are recorded in the manifest, and run under `taskset -c 0-2 nice -n 19 ionice -c3`. The player prefers a complete local copy. With the drive absent nothing is created or copied and everything plays from the NAS.
- The catalog is read from `_meta/catalog` on the NAS by default (`catalog` overrides it). Collections (Dune) now come from its `collections/*.yaml`: `members`, `related` and `adaptations`, with the lecture's `start_ms`; the unit-local collection entries remain the fallback when the catalog or a collection is absent. `genres` in `item.yaml` is read with `categories`. An item whose sidecar says `narrators_unknown` shows "Narrator unknown".
- Covers are read from the archive: filed `cover.jpg` in the item folder, collection art at `Books/_collections/<id>/cover.jpg`, and series art at `Spoken/<creator>/_series/<slug>/cover.jpg`. Details reports the source as Archive. The Pi-local art cache is a fallback only. Folders whose names start with `_` are skipped by both the spoken and music scanners.
- Collection and series sidecars (`collections/*.yaml`) are read when a `catalog` path in the unit config is reachable; they are not copied onto the NAS. If they are not reachable, unit-local collection entries are kept.


- Covers: every item, series and collection can show a real picture. The player looks for `cover.jpg` / `folder.jpg` / `front*.jpg` in the item folder, then embedded art, then a Pi-local cache, then a generated cover. Image source is listed on the book Details tab. Published covers are staged for the Librarian to file with the archive (never written to the NAS by the player).
- Ogg Opus playback (pure Rust, `ogg` + `opus-rs`, BSD-3-Clause), so a title such as a podcast in Opus is playable.


- New **Spoken** page for audiobooks, lectures, oral history, radio, audio drama, comedy albums and language courses: Continue listening, collections, browse by author, series, category and narrator, a book page with chapters grouped by part, bookmarks with notes, and details with what the Librarian still needs.
- Player: back 15 s / forward 30 s, chapter scrubber, speed 0.5–3× with pitch kept, sleep timer (minutes or end of chapter), smart rewind after a pause, undo a long jump, resume per item (chapter + offset), mark finished. Plays as a PipeWire client through the Music output picker; pauses the music player while it plays; never changes the DAC level or synth master. See `docs/spoken-player.md`.
- Console apps are now pluggable: a manifest `[console]` section adds a page, nav entry, script, style and API prefix; Settings has a Console apps card to switch each off or on.
- The shared library index (`tbase-music`) gains spoken items, chapters, collections and a listening-state `Store`; the scanner also skips `_Derived` and `@Recently-Snapshot`. One `sort_key` serves both.
- Bit-perfect mode stands aside while Spoken plays.

### Licensing and copyright

- Copyright is now "Copyright (C) 2026 Paul Lambert" in every first-party file and in the console About text (was "M-of-N"); licence stays `GPL-3.0-or-later OR LicenseRef-Commercial`. One `LICENSE-COMMERCIAL.md` text shared with the other repositories; added `LICENSES/`, `REUSE.toml`, `CONTRIBUTING.md` (interim contribution terms) and `NOTICE.md` (names and marks, third-party exceptions). The Cabbage patch is labelled GPL-3.0-only, the sounds manifest names the TimGM6mb exception, `/Users/...` build paths are removed from the Rust SBOM and the owner's name from `docs/security.md`. No functional change.

### NAS library scanner

- The scanner skips `_Staging` wherever it appears (share root or under Music) and does not follow directory symlinks, so the retired `Music_in` intake pointer and other staging compatibility links cannot be indexed. `Music/_inbox`, `Music/_meta` and recycle folders are still skipped.

### Sliders, header faders, Signals and audio CPU

- Header: separate **Music** (player volume) and **Synth** (synth master gain) faders replace the single Master slider.
- Every level slider (header, player and Now Playing volume, Play/Listen/Signals synth master, input gains, Signals faders) shares one behaviour: the value stays yours while you drag (until about 0.3 s after release), changes are sent at most every 50 ms with one request in flight (stale values dropped) plus a final send on release, and server updates are taken only when the slider is idle. Every copy of a control follows the live status.
- Signals faders set the node's volume with one `wpctl` call (no ramp of six calls and two `pw-dump` reads per change). Meters come over the WebSocket instead of 8 HTTP reads a second; the player state is pushed when it changes.
- tbased keeps a live copy of the PipeWire graph from one `pw-dump --monitor` instead of a full `pw-dump` every 2 s; the music-output loop wakes on graph changes.
- Inputs that are only armed (such as the Yeti Nano) are linked into the DAC's graph only while monitored or while a take records; a take connects them first and waits about 0.35 s for the device to start.
- Bit-perfect mode never switches the graph rate while a USB input is connected and keeps the 64-frame cycle at every rate.
- `irq-affinity.service` (`kernel/irq-affinity.sh`, installed as `/usr/local/sbin/trillium-irq-affinity`): USB bus 1 interrupts on CPU 2, network on CPU 1, CPU 0 for the rest, and never CPU 3. Does not change the isolation service or cmdline.txt.
- `scripts/install-dac-pin.sh` also gives USB inputs 512 frames of ALSA headroom and pins PipeWire's data loop (the DAC driver) to the audio core (CPU 3) through a pipewire.service drop-in (PipeWire's own `thread.affinity` setting was not applied on 1.4.2), and masks the PulseAudio user units so PulseAudio can never displace pipewire-pulse.

### Album view

- One edition shows as plain grey text; the picker (labelled "Edition:") appears only with two or more. "MusicBrainz ↗" opens the release on musicbrainz.org in a new tab. Unpin works (it used a route that did not exist). Verify reports files without a checksum and missing files separately from verified ones, and no longer holds the catalog lock while it reads files.

### Bit-perfect music (Settings › Audio, off by default)

- New switch "Bit-perfect music". Off keeps the fixed 48 kHz path (MPD resamples with soxr). On: when the synth is idle, player volume is 100% and music plays on the DAC only, the DAC graph follows the file's rate and the player sends the file's own format; synth use, input monitoring, recording or a lower volume put everything back at 48 kHz. The player restart this needs happens only while it is stopped or paused. Now Playing shows `· bit-perfect` (or `· native rate` when the DAC level includes a software trim). DAC 0.70 and master −18 dB are unchanged.

### Now Playing

- Format line: codec and the numbers only (`FLAC · 44.1 kHz 16-bit → 48 kHz`; lossy files show their bitrate). The album year follows artist and album when known. The output picker is smaller and sits right of the transport controls.

### Signals input patch panel

- The Signals patch panel is the full view of audio inputs and routing. Every present capture (Yeti, Scarlett when plugged in, Zero Mic, AirPlay receiver, Nordic 8 kHz USB capture, engine taps) is a compact source row: name, live peak meter, gain (−60 to +24 dB), record arm, monitor, enable, and channel/rate. More than one source can be armed. Route jacks patch to the Record bus and Monitor/master; Effects, Sidechain and Control are shown disabled and marked coming. The current Music output (the same Katana / AirPlay choice as the Music Output pulldown) is tagged on the destination side.
- The Devices input strip stays a simple picker and is not removed. It, the header Rec state, and Signals all read and write the same settings. A change in one place shows in the others over the status stream.
- A take writes a 32-bit float master WAV plus a stem WAV for each armed input in the take folder (documented on the record card). Monitor still needs confirm for microphones. The limiter, the −6 dBFS master cap, and the DAC 0.70 / master −18 dB defaults are unchanged.

### Music page layout in Safari

- The album grid no longer overflows the Music page in Safari, so the right edge of the last column of covers stays in view and the page does not rubber-band sideways. The grid and the Music column can shrink with the window (`min-width: 0`, and `minmax(min(168px, 100%), 1fr)` so Safari does not invent a column that does not fit). The same `min()` treatment is on other auto-fill grids (Sounds parameters, wavetable, Play, engines). The shell clips only horizontal overflow; vertical scrolling is unchanged.

### Song row icons

- Cover thumbnails and the now-playing mark on song rows no longer flash on each status poll. The poll still updates the seek bar and volume, but it no longer rebuilds a list whose data has not changed, and it only adds or removes the now-playing class on the rows that actually changed (the previous code cleared `now` from every row and set it again). Cover images fade in once, then the fade is disabled so a later layout pass cannot restart it. The Songs list is cached like Albums; the Now Playing queue is not rewritten unless its contents change.

### Catalog album groups

- Local-holding map: local albums can be linked to their catalog editions in `album-identity.json` on the unit.
- Same-edition holdings (a local rip and a catalog copy) collapse to one track list even when only the catalog copy has a MusicBrainz recording id. A missing disc tag is treated as disc 1; unnumbered tracks still stay distinct by title.
- The index reads the Librarian `album_group` field from `album.yaml` and `_meta/albums.tsv`, and groups editions of the same work on that field. Each `album_id` stays an edition, shown with year, edition and format badges. Local rips with no catalog id can be linked as local-only holdings of their matched edition (a mapping file under the unit state directory). Two retired pressing `album_id`s alias to the kept catalog ids. Title-and-artist matching is only a fallback for holdings that have no `album_group` and no mapping; Unmerge stays on those fallback merges only. Known collisions (The Wall, Live!, Soul Revolution Part II vs 1 & 2, Santana 1969 vs 1971) are never title-merged. The Albums list is still a cached, no-stat query.


### Music page navigation and library filter

- Music is the first item in the left nav and the default console landing. The old Music subtitle ("Your library, played on this unit through the DAC") is gone. In its place: a Library pulldown (All libraries, plus each library by its friendly name) and an Output control that shows the current target (This unit / the Katana DAC, or an AirPlay speaker). The library choice applies to Albums, Artists, Songs and search, and is remembered on this browser. Manage (previously the Library button) still opens the libraries panel. The chip row that sat under the Artist sort control is removed.

### Faster Albums grid

- The album list is a lean, cached endpoint: holdings and availability come from a few SQL queries instead of one query and a filesystem `stat` per album (which was walking the NAS share and holding the index lock for about six seconds). Responses send ETag / 304 and gzip. The grid paints the first rows immediately and loads the rest incrementally; tab switches reuse the last list; cover art keeps long cache headers and lazy loading. DAC level (0.70) and synth master (−18 dB) are unchanged.

### Now playing

- Tapping the cover or title in the Music bottom bar opens a Now Playing overlay: large art, title and artist, format and output, seek, transport, volume, the output picker, album link, Up next and Played. Existing Music views are unchanged. Close with Close or Escape.

### Player volume 0–100%

- The Music player slider, API and CLI now go to 100%. The previous 80% cap was software headroom so music into the shared PipeWire graph stayed below digital full scale, leaving the DAC (0.70) and synth master (−18 dB) alone. The cap is lifted; those hardware levels are still unchanged. A new player still starts at 40%. Newly linked AirPlay sinks are still started at 40% PipeWire volume.

### AirPlay speaker select

- Choosing an AirPlay speaker on Music > output now moves the player stream to that speaker (This unit is unchecked; tick both to play in two places). Links are matched by channel (FL to FL, not by port order), and `pw-link` is given a 2 s timeout so a stuck AirPlay sink cannot freeze the console. The API waits until the stream is actually linked, shows an error if it cannot, and logs a console event on success or failure. Newly linked AirPlay sinks are capped at 40% PipeWire volume; the DAC level and synth master are unchanged. The player bar shows the output that is linked now, not only the one that was chosen.

### Network tools

- A network tools toolset is in the release: `tcpdump`, `tshark`, `iftop`, `nethogs`, `iperf3`, `nmap`, `python3-scapy`, `hping3`, and `iputils-arping`, installed with `sudo sh scripts/install-network-tools.sh`. The console user is added to group `wireshark` for non-root capture. `tbase-net` (see `docs/network-tools.md`) lists the tools, shows status, and can take a short capture. These tools are for the owner's own network only.
- A proposed egress allowlist and a draft nftables policy (not applied; IT owns network config) are in `docs/proposals/`. Automatic apt timers, public NTP, and similar unsolicited internet egress are listed there for the owner and IT to approve disabling or re-pointing.

### Music console deadlock

- Opening an album page took the library index lock in a `match` scrutinee and then tried to take it again in the arm. That lock is not re-entrant, so the request never finished and every later Music API call (albums list, Library panel, status poll) queued behind it. The rest of the console still loaded because `/` does not use that lock.

### Console library management

- Music > Library can add an SMB share, a local folder, or a USB drive from the console. Discovered hosts come from an mDNS/SMB browse (no hard-wired addresses). The password is posted once over the signed-in session and written root-only (0600) by `/usr/local/sbin/tbase-library-helper` to `/etc/trillium-base/credentials/<source-id>-ro`; it is never logged or returned. **Test connection** does a temporary read-only SMB 3 mount, lists the share, and unmounts, with clear errors (authentication failed, share not found, host unreachable, SMB version). **Save** mounts at `/mnt/net/<source-id>` with a systemd automount.
- Each library row shows a friendly name and description, kind, role, online/offline, last scan, album and track counts, and free space, with Browse, Rescan, Disconnect, Edit and Remove (Remove keeps local cache copies unless you confirm deleting them). The main album grid has an All libraries filter. Auto-reconnect retries a down SMB mount.
- Per-album copy, remove local copy, pin/unpin and sha256 verify, plus a job queue with progress and cancel. Compare two libraries (only in A / only in B / both / differ by sha256 or album id); selected items can be copied to the local cache or written as a merge proposal in the outbox. The unit never writes a master library directly. A short Using libraries help page is in the console.

### Branch library (PL-11)

- Sources can be a Librarian library root (`library.yaml` + per-album `album.yaml` / `files.tsv`, schema v1.1), a folder, or a read-only SMB share (CIFS vers=3.0). Credentials are only ever read from `/etc/trillium-base/credentials/<source-id>-ro`, never from `sources.toml`. A library is identified by `library.yaml` `id`, never by a host or address.
- Incremental reindex is keyed on sha256 from `files.tsv`. `_meta/` and `_inbox/` are skipped. A format filter (`all` / `flac` / `lossy`) can limit which files are indexed. Multi-disc albums use flat `D-NN` filenames. `album_id` comes from `album.yaml` (UUID5 of `{library}:{slug}` if missing).
- Discovery: `_tbase-library._tcp` is advertised next to the existing console types. The console and `trillium-base music discover` browse that type and `_smb._tcp`. Found addresses are cached as hints only; nothing is mounted or added automatically. SMB is not probed until a credentials file exists.
- Each album can show Local / On shelf / Offline. Playback prefers a local copy; a mounted remote can be played in place; **Copy to this unit** verifies sha256.
- Cache budget is settable in Music > Library, with an initial estimate from free space (10% of the library drive, or 10% of this unit capped at 2 GiB). LRU evicts unpinned copies; pinned copies stay.
- Edits-back proposal bundles are written under `/var/lib/trillium-base/outbox/<date>-<n>/` (or `~/.local/share/trillium-base/outbox` if that path is not writable), matching `proposal.schema.json`: `proposal.yaml`, `annotations/`, `corrections.tsv`, `reports.tsv`, optional `stats.tsv`, and `playlists/<id>.yaml` keyed on sha256 with an `.m3u8` export.
- Opening a v1 `library.sqlite` migrates in place (new columns are added before their indexes). A first deploy that hit this ran on a temporary empty index; the on-disk library was not modified.
- Console: new panels only (Libraries, cache settings, availability badges, outbox). Existing Music views are unchanged. ZPOD sync and a fully distributed compare/merge are not in this release.

### Music player (MPD) errors

- The console no longer shows "player (MPD) not reachable: mpd i/o: Resource temporarily unavailable (os error 11)" for a brief stall. Cause: the music watchdog sent `disableoutput` when playback looked stuck; that command deadlocked MPD's main thread against its PipeWire output, `accept()` stopped, the UNIX socket backlog filled, and new connections failed with EAGAIN. The watchdog no longer uses `disableoutput`; it restarts the player process if playback is stuck or MPD stops answering. Connects are probed with a timeout so a full backlog cannot hang the console, and transient errors reuse the last good status.

### Rename from pilab

- Binaries `tbased` / `tbasectl`, units `tbased.service` / `tbase-mpd.service`, crates `tbase-core` / `tbase-synth` / `tbase-music` / `tbased`, directories under `trillium-base` (config, data, state, cache, /etc, /var/lib), `TBASE_*` variables, `tbase.manifest/v1`-style ids and `tbase://`. New takes are `tbase-rec-…`.
- Existing units are migrated in place by `scripts/migrate-legacy-names.sh` (data moved, old names left as links, library index and config paths rewritten, originals kept as `*.pre-rename`). The old names keep working for one release. The hostname `pilab`, `_pilab._tcp` and the AirPlay name "pilab" are unchanged. Details: README, "Rename from pilab".


### Six-view console

- Navigation is **Play, Listen, Record, Devices, Sounds & apps, Settings** (six tabs on the phone bar too). System, Patch panel (was Signals), Scenes, Scene MIDI map and Set up sit under Settings > Advanced or Sounds & apps, with a back link.
- **Listen**: DAC state, master level, AirPlay on/off, recordings with in-browser playback (`GET /api/v1/recordings/{id}/audio`).
- **Record**: one big start/stop with the take time, where takes go, and the recordings list.
- **Settings > Pair another device**: one-time pairing code with QR and countdown (`POST /api/v1/pair/code`).

### Music

- New **Music** page (one nav entry, between Listen and Record): albums grid with cover art, artists, songs, playlists, a Recordings tab (takes on this unit, kept apart from published music) and a Radio tab; search; album, artist and playlist pages; now-playing bar with transport, seek and volume; queue drawer; library sources with Scan now. iPad-sized touch targets. See `docs/music.md`.
- Library index in a new crate, `pilab-music`: folder and M3U sources, SQLite + FTS5 index, incremental scan (tags read only for new or changed files), MusicBrainz ids, folder and file-name fallbacks, folder or embedded cover art with cached thumbnails. Schema already holds the empty tables for later editing, merging and duplicate handling.
- Playback in MPD as a separate process (`pilab-mpd.service`, private socket, PipeWire output to the DAC), driven by pilabd with the `zpod-mpd` client. Player volume starts at 40% and is capped at 80%; the DAC level and synth master are unchanged. Formats other than 48 kHz are resampled by PipeWire (shown in the bar).
- API: `/api/v1/music/...` (status, sources, scan, albums, artists, tracks, search, takes, streams, art, playlists, play, queue, control). CLI: `trillium-base music ...`.
- Demo content fetched on install: three CC0 albums from the Internet Archive (credits in `library/ATTRIBUTION.md`, id `music-demo`) and four radio links. Tests: `cargo test -p pilab-music`, `scripts/music-smoke.py`.

### MIDI router

- Any input (USB/Bluetooth MIDI, Trillium Zero, console, Zero motion out) to any destination (built-in synth, FluidSynth, ZynAddSubFX, any MIDI output port) with channel filter and remap, key-range splits, merges, message-type filters and transpose; per-device profiles; a live monitor with CSV export. Saved in `~/.config/pilab/midi-router.json`; console (Devices), API and `trillium-base midi ...`. See `docs/midi-router.md`.

### Engines and sounds

- FluidSynth 2.4.4 with FluidR3_GM, and ZynAddSubFX 3.0.6 with its 32 banks, installed on the lab unit and run as sandboxed user services; their audio goes through the master level and limiter. New scenes **general midi** (FluidSynth) and **zynaddsubfx**. Engines card in Sounds & apps: start/stop, SoundFont, GM program per channel, Zyn bank and instrument.
- **MuldjordKit** (acoustic rock kit, CC BY 4.0) mixed to stereo with a GM map. Its credit, "Drum samples provided by DrumGizmo.org", is shown in the Sounds browser, Sounds & apps and Settings > About, and listed in the sounds manifest and ATTRIBUTION.

### Play view, navigation and setup

- New **Play** view, the default: big scene chips, Zero mapping chips, twelve GM drum pads (velocity from where the pad is touched; channel 10 over `/midi`), master level and Panic. Built for iPad and phone touch (targets of 44 px or more, no hover-only controls).
- **Set up** walks the six first-run steps from `docs/first-run.md`; progress is stored with `GET|PUT /api/v1/setup` (`~/.config/pilab/setup.json`) and the console opens it once on a fresh install.
- PNG home-screen icons (180, 192, 512 px, rendered from the existing app icon) and Apple web-app tags, so iPad Safari "Add to Home Screen" gets a proper icon.

### Trillium Zero mapping editor and drum kit

- All 41 Zero settings with names, ranges and app-style groups in the Devices mapping editor, the CLI (`trillium-base zero ...`) and the API (`/zero/schema`, `/zero/presets`, `/devices/{key}/settings|preset|export|import|action|auto`). Changes apply live and save to the profile. See `docs/zero-mapping.md`.
- Presets: trillium-kit, tap-drum, tilt-melody, tilt-strike, theremin, touch-strip, flick-gestures, plus saved presets; import and export in the Trillium app's `trill-preset` format.
- The saved profile is re-applied on connect, replug and reset (the Zero keeps settings in RAM only); `zero auto off` keeps the old manual behaviour.
- Scene **trillium kit**: Zero strike directions and taps on channel 10 play the VCSL kit (down snare, up crash, left kick, right closed hat, forward low tom, back open hat).

### Zero firmware

- Firmware card, `trillium-base firmware status|latest|check|update` and `/api/v1/firmware*`: running version, latest release, UF2 checks (nRF52840 family, application window, no bootloader or SoftDevice images) and a confirmed update path with a backup of `CURRENT.UF2`. The update was not run on the lab unit. See `docs/firmware.md`.

### Sounds

- VCSL Full Kit (GM notes 27-87: toms, ride, crash, splash, china, Latin percussion) and tuned VCSL packs: marimba, vibraphone, glockenspiel, balafon, mbira, all CC0, with presets in the Sounds browser.
- FluidSynth and ZynAddSubFX app manifests.
- `sbom/sounds-manifest.md` lists every pack and instrument app with its licence.

### Trillium Zero sensors and strike measurement

- Sensor inventory per Zero (Motion/IMU, Touch strip/Trill, Microphone, Battery) derived from telemetry and status, in `GET /api/v1/devices` (`sensors`, `note_path`), `trillium-base devices show [KEY]`, and a live **Sensors** table on the Devices Zero card. A Trill strip that stays in Retry is shown as "not fitted" (a motion-only Zero), not as a fault; the retry is logged once instead of repeating.
- `measure strike` follows the sensors: no "touch the play surface" cue without a strip, and it says what makes a note (IMU tap percussion, strike directions, tilt-strike). It waits for the first Zero note-on and reports MIDI to synth and acoustic to synth in one result; `--rehearse` checks the path with an injected note. `GET /api/v1/measure/strike/cue` returns the cue.
- Note-on timestamps are taken on the realtime MIDI thread, so the MIDI to synth delta is no longer quantised to the 66 ms status loop.

### Console polish

- Header carries the Trillium lockup (glyph and wordmark, from the brand kit and the live Trillium pages) with "Base" and the host line. The old header and pairing mark used the glyph as an `<img>` with `currentColor`, which rendered black on black; both now use the lockup.
- Responsive shell: the header wraps to two rows on narrower windows, and on a phone Panic, Rec and the master level stay in the header while the sections become a bottom tab bar. Cards scroll sideways instead of widening the page.
- Footer shows the console version and device id with "Copyright (C) 2026 Paul Lambert" and links to the Trillium Base page and the source.
- Settings gains an About card (version, commit, hardware, licence, trademark notice, links) and an API reference built from `GET /api/v1/endpoints`; the DAC sink field offers the sinks from `GET /api/v1/audio/devices`.
- Browser `confirm()` and `prompt()` are replaced by the console's own dialogs (load, delete and duplicate scene, monitor to DAC, send stored Zero settings).
- Accessibility: real links for navigation with `aria-current`, a skip link, visible focus rings, labelled controls, keyboard-operable rows, `h1` per page, polite live regions for toasts, reduced-motion support, and secondary text lifted to at least 4.5:1 on panels. An axe-core run (WCAG 2 A/AA and best practice) went from 709 findings across the seven views at two widths to none.
- Web app manifest (SVG icon, black theme colour) so a phone can add the console to its home screen. No raster icons are shipped.
- The overview no longer re-renders under a keyboard-focused control, and shows IPv4 addresses only in its subtitle.

### Trillium Zero microphone

- Devices toggle, API and CLI (`devices mic KEY on|off`). ACTION 7/8 only; settings are checked afterwards; the flag is stored in the profile and restored on reconnect. PipeWire source `Trillium Zero Mic` at 48 kHz (from 16 kHz `TRPC` on `/dev/trillium-zero-pcm`). DAC monitor still off by default. The console toggle uses the same styled dialog as other device writes.
- Default synth amplitude-envelope attack 10 ms → 1 ms (existing saved scenes are unchanged).
- Measurement helpers: `tools/measure-midi-responsiveness.py`, `tools/measure-strike-to-sound.py`. Latency notes and before/after numbers in `docs/latency.md` (`PIPEWIRE_LATENCY=32/48000` was tried on the lab unit and reverted: xruns and ~100 % DSP load).
- `trillium-base measure strike` (and `POST /api/v1/measure/strike`): prints GO, waits up to 60 s for a tap and the synth onset, and writes `~/.local/share/pilab/measurements/strike-YYYYMMDD-HHMMSS.json` plus a console event. The take records MIDI note-ons/offs, keeps the input strip out of the WAV (so a room mic cannot be mistaken for synth audio), and reports a signed strike-to-sound time (the Zero mic path can lag the synth). The saved Zero profile has tap percussion off, so a body strike is heard but sends no note; touch the play surface, or enable tap percussion (a device write, not done automatically).

## 0.4.0-beta.1 — 2026-11-24

Toward the next Base image. Deployed to the lab Pi; no image, tag or GitHub release in this step.

### Trillium Zero

- Devices module stores a read-only settings profile per USB socket and re-applies it only on an explicit, confirmed console or CLI action (`trillium-base devices reapply KEY`).
- A Zero moved to another USB port reuses the only stored profile with the same USB id (it is not treated as a brand-new device).
- A pilabd restart no longer flags a still-connected Zero as a reconnect. A genuine replug or a boot-id change is logged distinctly.
- Unplugged Zeros stay in the Devices list as disconnected, so their last settings and profile remain visible.
- Live sensor plot in the Devices view (20 Hz telemetry ring).
- Pitch and roll are also a patch-panel MIDI source, `Trillium Synth:zero_motion` (CC 16 / 17 / 18), not auto-routed to the synth.
- The Zero's own 16 kHz test microphone stays off. Enabling it would write to the device, so it is not a patch-panel source in this build.
- Battery status "absent" means the pack switch is off or the pack is unplugged, not that the hardware is missing.
- USB MIDI cable 0 routes automatically to Trillium Synth; cable 1 (configuration) never does (from 0.2.0 / 883cc9c, still in this build).

### Audio input

- Yeti Nano (and any other JACK capture that matches `[input] source`) feeds `Trillium Synth:input_l/r`. Monitoring to the DAC stays off unless confirmed, to avoid microphone feedback.
- The Nordic `1915:1025` USB capture can be selected as the input strip source from the Devices view.
- Record cards name the source as the synth output plus the input strip when input recording is on.

### Other

- `GET/POST /api/v1/input`, `GET /api/v1/devices`, snapshot / reapply / telemetry endpoints, and `trillium-base devices|input` commands.
- Optional persistent journald (`etc/journald-persistent.conf`) so boot-time dropouts survive a reboot.
- Gesture-to-sound latency method and numbers: [docs/latency.md](docs/latency.md).

## 0.2.0 — 2026-11-20

Trillium Console on Trillium Base, advertised as `_trillium-base._tcp` and `_pilab._tcp`.
