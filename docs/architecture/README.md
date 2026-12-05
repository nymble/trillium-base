<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Architecture and goals

Status: **proposal, 2026-12-03**, updated after the owner's review of the
[multi-unit plan](./multi-unit-hub.md). Nothing here changes a running unit.
Config capture (`tbase-provision apply`, backup, restore) is **on hold**.

Trillium Base remains the sound module: a Raspberry Pi 5, a solid real-time OS,
and a console. The project is evolving into a **distributed system** of those
units. The distributed core is named **phylos**. Application features are
grouped into **known, tunable suites**. A beta tester should be able to
reproduce every intended feature from a fresh setup, not only from the lab
unit's accumulated state.

## 1. Goals

1. **Reproduce every feature from a fresh setup.** The primary path for beta
   testers is an approved SD image (`image/`, [docs/image.md](../image.md)),
   then settings that turn suites and profiles on. A feature that exists only
   on the lab unit is a gap (section 6).
2. **A solid, secure OS.** PREEMPT_RT, CPU isolation, least privilege, no
   secrets in the image, pairing and (for unit-to-unit control) pinned TLS,
   documented ports, and a clear request list for the network the units sit
   on. Host firewall and LAN policy stay with the IT Department.
3. **Known, tunable application suites.** Each suite is a named, documented
   set of units, packages and settings. A standalone living-room player and a
   multi-unit hub do not have to run the same extras. Suites are enabled from
   settings, not by hand-editing a unit.
4. **A distributed core (phylos).** Discovery, pairing, peer control, shared
   clock membership, and shared filesystems (libraries, recordings, samples)
   so several units act as one system when the owner wants that.

## 2. phylos, the distributed core

**phylos** is the core that several Trillium Base units share. It is not a
second product and not a replacement for `tbased`. It is the layer that makes
units members of a system:

| Piece | Role |
| --- | --- |
| Discovery | Today's `_trillium-base._tcp` on port 8410, with added TXT for role, zone and clock state ([discovery.md](../discovery.md)) |
| Membership and pairing | The owner pairs units explicitly. Each unit stays the authority for itself. A controller (the console on any unit) talks to peers over a paired, pinned-TLS API |
| Shared desired state | Scenes, routes, zone delays and suite selections that should be the same across a group. Merge with the hybrid-logical-clock / last-writer-wins rule already in `tbase-spoken-model` |
| Clock membership | Who is grandmaster, who follows, lock status and hold-over (see [multi-unit-hub.md](./multi-unit-hub.md) section 4) |
| Shared filesystems | Who publishes or consumes a music library, recordings, samples or spoken trees (section 5) |

A single unit with no peers still runs phylos in a trivial form: it discovers
only itself, has no peer tokens, and uses local storage. Standalone is the
default.

## 3. Solid, secure OS

The OS target is the image in `image/`: Debian 13, the Raspberry Pi PREEMPT_RT
kernel, CPU 3 isolated for audio, PipeWire at 48 kHz / quantum 64, OpenSSH
public-key only, no baked-in secrets, Ethernet first.

Security posture (today and intended):

- Pairing tokens and NAS credentials are created on the unit, never shipped in
  the image or the public repo.
- The console is still bearer-token over plain HTTP on the LAN
  ([security.md](../security.md)). Unit-to-unit control must not stay that
  way; see multi-unit plan section 8.
- Ports used by optional suites (AirPlay, PTP, AES67, VNC) are documented and
  only listen when that suite is on.
- Network, firewall, VLAN and switch policy are a request list for the IT
  Department, not changes we make.

OS settings that can affect other services or performance are not applied
silently. They are either discussed with the owner or exposed in the settings
profile (section 4).

## 4. Settings profile: airplay vs multi-device

A unit has a **profile** (how it uses the machine and the network) and, later,
a set of **suites** (which applications run). The profile is implemented in
`settings.toml` as one exclusive mode. Older names `standalone` and
`multi-unit` are still accepted and stored as the new ones. A unit that never
sets the profile stays in AirPlay mode, which is today's living-room behaviour.

Shipped shape (`[system]` is flat; the nested tables below are a later
expansion, not independent toggles yet):

```toml
[system]
# airplay      = living-room player (default). Legacy name: standalone
# multi-device = shared clock and AES67. Legacy name: multi-unit
profile = "airplay"
ptp_transport = "UDPv4"   # used in multi-device; L2 remains available
ptp_priority1 = 128
# ptp and eee_off are written to match the profile; they are not independent toggles

[updates]                 # signed app updates, see ../updates.md
channel = "beta"          # stable | beta
mode = "off"              # off | notify | automatic
window = "03:00-05:00"    # local time for timed checks and installs
source = "github:nymble/trillium-base"

# Later, not shipped as separate tables:
# [system.clock]   source = "sntp" | "chrony" | "ptp-follower" | "ptp-grandmaster"
# [system.net]     eee, multicast_audio
# [system.services] desktop, cups, modem_manager
# [suites]         core, music, spoken, radio, airplay_sender, airplay_receiver, …
```

What the mode changes today (see [network-audio.md](../network-audio.md)):

| Knob | AirPlay (default) | Multi-device | Notes |
| --- | --- | --- | --- |
| **PTP vs AirPlay 2 receive** | PTP off; the AirPlay 2 receiver may run (nqptp holds UDP 319/320) | PTP on over UDP; the AirPlay 2 receiver and nqptp are stopped. The AirPlay *sender* is left alone | They cannot share UDP 319/320. The console offers one choice, warns before switching, and refuses to start the receiver in multi-device mode |
| **EEE on eth0** | Left as negotiated, or turned back on if this unit switched it off | Off | Switching EEE can drop the link for a few seconds; the console confirms first |
| **System clock** | systemd-timesyncd, untouched | systemd-timesyncd, untouched | PTP owning the clock on followers (chrony, or phc2sys instead of timesyncd) comes later. phc2sys is not started |
| **CPU and RT budget** | CPU 3 for audio, 0–2 for the rest, quantum 64 | Same isolation | A cap on stream count may come later; desktop off is recommended on a hub, not forced |
| **Multicast** | Streams and buses are off until switched on | Same; PTP and AES67 use multicast when those are on | Switch IGMP/QoS stays with the IT Department |
| **Desktop, VNC, cups, ModemManager** | as on the lab unit | recommended off on a headless leaf or hub | **Not applied** until the owner approves |

The console Settings page shows the mode, a one-line description, a
collapsible How to use, and read-only status (PTP, AirPlay 2 receive, EEE,
system clock). It does not restructure existing views. Role (leaf / hub /
grandmaster) and the suite list are still later work.

## 5. Shared filesystems between units

Other units may hold filesystems that take part in the interaction: a music
library, recordings, samples, spoken trees. phylos needs a clear model for
that, separate from "every unit has its own disk."

**Kinds of tree**

| Tree | Today on the lab unit | Between units |
| --- | --- | --- |
| Music library | Local `/data/tbase` (exFAT, UUID-specific fstab) and a read-only CIFS mount `//NAS-4x12.local/Media/Music`. Album identity and dedup belong to the Librarian | A unit can *publish* a library, *consume* a remote one (NAS or another unit), or both. Identity stays with the Librarian, not with a second indexer on each leaf |
| Recordings | `~/.local/share/trillium-base/recordings`. NAS archive is configured but off, and no NAS writes happen without approval | A unit may offer a recordings tree to others read-only, or send finished takes to a designated archive. Who may write, and when, is an owner decision |
| Samples / AKWF / synth assets | `/usr/share/trillium-base/library` (image) and `~/.local/share/trillium-base` | Shared read-only is enough; leaves should not each keep a divergent copy of the same pack |
| Spoken libraries | `~/.config/trillium-base/spoken/` plus media under share | Same pattern as music: one publisher, many consumers, or a NAS |
| Cover-art and other caches | `~/.cache/trillium-base` | Rebuildable; not shared |

**Rules**

- A unit declares each tree as `local`, `publish`, or `consume` in settings,
  with a URL or mount for consume/publish. Credentials stay in
  `/etc/trillium-base/` and are never in the repo.
- Default is `local`. Nothing is exported or written across the network until
  the owner turns it on.
- Mounts are declarative and belong in the image or first-boot data (UUID,
  server, share, read-only flag), not as one-off files on the lab unit only.
- Consistency: consumers are read-only toward a published tree unless a later
  design explicitly allows write-back. The Librarian remains the source of
  album identity.
- A missing remote tree must not block local playback. The console shows the
  tree as unavailable.

This is part of phylos membership, not a side script. It is also a
reproducibility item: a beta tester's unit must be able to attach the same
kind of library the lab unit uses, from settings, without copying hidden
fstab or udev files.

## 6. Feature gap list (fresh setup vs lab unit)

The goal: a beta tester flashes an approved image, pairs the console, and can
turn on every intended feature from settings or a documented suite. The table
is the work list, not a promise that every lab extra ships in v0.

| Feature | In the image recipe? | In the repo (script or doc)? | Only on the lab unit today? | Gap |
| --- | --- | --- | --- | --- |
| Console + synth (`tbased`) | yes | `scripts/install-console.sh` | scenes and `settings.toml` are unit-local | Image path is good; per-unit state belongs in the backup discussion, not a tool yet |
| Pairing, `tbase-xxxx` hostname, mDNS | yes | yes | lab hostname is still `pilab` | Fine for testers |
| CPU isolation, RT limits, PipeWire quantum | yes, except IRQ pinning | `kernel/cpu-isolation.sh`, limits, `10-lowlatency.conf` | `irq-affinity.service` (USB → CPU 2, network → CPU 1) is on the lab unit only | Add irq-affinity to the image layer |
| Katana overlay | yes | `boot/config.txt`, image layer | WirePlumber DAC pin (`51-tbase-dac.conf`) comes from `scripts/install-dac-pin.sh`, not the image | Add the DAC pin to the image |
| Music (tbase-mpd, album grid, covers) | no | `scripts/install-music.sh`, `docs/music.md` | library content, NAS mount, credentials, `mpd.conf` | Suite `music`: packages, unit, and a settings-driven library mount |
| Spoken | no | `etc/trillium/apps.d/spoken.toml`, docs | spoken libraries and media | Suite `spoken` |
| Radio | no | `tools/radio-*.py`, `docs` | `radio.json`, any local station list | Suite `radio` |
| AirPlay sender and receiver | no | `bin/tbase-airplay*`, `docs/airplay.md` | `nqptp` and `shairport-sync` are source builds; RAOP module lives in `~/.local/lib/tbase-pw-modules` | Suite `airplay_*`; pin those builds in the recipe |
| FluidSynth (tbase-fluidsynth, distro unit masked) | no | units + install path | mask state | Suite `synth_lab` (or a smaller `fluidsynth` suite) |
| Synth-lab (SuperCollider, Pd, Faust, Cabbage, zynaddsubfx) | no | `BUILD.md` | Cabbage is a source build | Suite `synth_lab`; not required for a player image |
| Desktop and VNC | no (image is headless) | `BUILD.md`, `wayvnc-lab.service` | enabled on the lab unit | Suite `desktop`; off unless the owner asks |
| MIDI, Trillium Zero, BLE MIDI | BLE tool yes | `70-trillium-zero.rules`, `docs/devices.md` | udev rules and device files not in the image | Add Zero udev rules to the image; BLE already documented |
| Recorder and Signals / patch panel | in `tbased`, so yes | docs | recordings on disk are unit-local | Shared recordings are section 5 |
| Network tools | no | `scripts/install-network-tools.sh` | installed on the lab unit | Suite `network_tools`; keep off the default tester image |
| Library drive `/data/tbase` | no | udev rule | fstab line is UUID-specific | Settings-driven mount (section 5) |
| NAS music mount | no | `tbase-library-helper` | credentials under `/etc/trillium-base/` | Settings-driven consume (section 5) |
| PTP, AES67, hub mix, zone delay, phylos peers | no | this folder; a separate change is adding AES67/RTP in `tbased` | not on the lab unit | Multi-unit suites and the settings profile; no apply/backup work yet |
| `linuxptp`, chrony, EEE off | no | plan only | not installed / not changed | Settings; first apply needs approval |

Until those gaps close, a tester can still start from the image for the core
and follow `BUILD.md` for a lab-like extras set, but that is not yet "from
initial setup."

## 7. Reproducibility work (and what is on hold)

**Done in the repo, not yet built:** the rpi-image-gen recipe is on `main`
(`image/`, [docs/image.md](../image.md)). Building, tagging, flashing or
releasing an image still needs a separate owner approval.

**On hold, per the owner:** any change that captures or restores config.
That includes `tbase-provision apply`, `backup` and `restore`. Do not start
those. A later read-only `check` (diff a unit against a profile, write
nothing) may be useful, but it is not started here.

**Still the right direction, when unblocked:** declarative role and suite
profiles in the repo, an idempotent apply that only does what a check
reports, secrets out of band, and a CI check against a built rootfs. Details
and the "lost on reflash" inventory remain in
[multi-unit-hub.md](./multi-unit-hub.md).

**Backup** is complicated and needs a discussion before any work. Options,
trade-offs and open questions are in the backup section of
[multi-unit-hub.md](./multi-unit-hub.md).

## 8. Distribution and updates

**Requirement (owner):** future releases are deployed through a distribution mechanism,
and the base system retrieves updates automatically and securely. Licensing and payment
may come later; the focus now is easy updates to many installations.

| Layer | Delivered by | Status |
| --- | --- | --- |
| **App** (`tbased` with the console, `tbasectl`, `tbase-fw`) | GitHub Releases: signed `manifest.json` + binaries; pre-release = beta channel | Built: updater, timer, Settings → Updates, `tools/release.sh`. No release published yet ([updates.md](../updates.md)) |
| **OS and system packages** (kernel, PipeWire, helpers in `/usr/local/bin`, units under `/etc`) | The SD image for new units; a signed apt repository for updates in place | Image recipe on `main`; apt repository later. A release names the oldest image it needs (`min_image`) |
| **Media, objects, files** (sample sets, radio catalogs, scenes, firmware images) | phylos: a signed content catalog that units fetch from a store or from each other, with per-item licence terms | Later. Not GitHub Releases: 2 GB per asset, and some content may not be redistributed |

Security model: one Ed25519 (minisign) release key; the public key is compiled into
every build and installed by the image. Units verify the manifest signature before using
anything in it, then each file's size and sha256; they never downgrade unless rolled back
explicitly; installs keep the previous build and roll back automatically when the
console fails its health check. Downloads are HTTPS only. The committed key is a
development key; the production key is kept offline (to be decided with the owner).

Licensing hook: the manifest has an optional `entitlement` (product, tier, required).
Today it is logged and not enforced; later a unit holds a signed entitlement token and
the updater checks it before downloading. Payment is out of scope until then.

**Repository visibility:** `nymble/trillium-base` is **public** (checked 2026-12-04), so
beta testers can download releases without GitHub accounts and the unauthenticated
release URLs work. If the source repository ever becomes private, releases must move to
a public release-only repository (for example `nymble/trillium-base-releases`, holding
only manifests and binaries) or to a static host/CDN; the unit's `updates.source` setting
already takes `github:owner/repo` or any https manifest URL, so that move is a setting
change, not new code. Beta checks use the GitHub API (60 requests per hour per public IP
without a token); many units behind one address should use a static `https://` manifest
URL instead.

Multi-unit later: a hub can mirror the release for the units behind it (the source is a
URL), and phylos can carry releases between units. Each unit still verifies the
signature itself.

## 9. Documents in this folder

| Doc | Contents |
| --- | --- |
| [multi-unit-hub.md](./multi-unit-hub.md) | Leaf, hub and grandmaster roles; PTP and AES67; hub graph; per-zone delay; shared filesystems notes; OS gaps; backup discussion; build order |
