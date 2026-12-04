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

## 4. Settings profile: standalone vs multi-unit

A unit has a **profile** (how it uses the machine and the network) and a set
of **suites** (which applications run). Both live in `settings.toml`, with
defaults equal to today's standalone lab behaviour so a unit that never sets
them keeps working as it does now.

Proposed shape (not implemented; names can change):

```toml
[system]
# standalone = one unit, today's behaviour (default)
# multi-unit = this unit is a member of a phylos group
mode = "standalone"

# Role is only meaningful in multi-unit mode.
# leaf | hub | grandmaster  (can be combined, e.g. "hub,leaf")
role = "leaf"

[system.clock]
# sntp        systemd-timesyncd only (default, standalone)
# chrony      chrony for a unit that should track wall time more tightly
# ptp-follower / ptp-grandmaster   linuxptp (ptp4l + phc2sys)
source = "sntp"

[system.net]
# auto = leave the NIC as the OS and link partner negotiate (default)
# off  = disable Energy-Efficient Ethernet on eth0 (wanted for PTP)
eee = "auto"
# Whether this unit joins AES67 / PTP multicast. Off in standalone.
multicast_audio = false

[system.services]
# Lab extras. Changing these is an owner decision; the defaults below
# match the lab unit, not the headless image.
desktop = true          # lightdm, wayvnc-lab
cups = true
modem_manager = true

[suites]
core = true             # tbased, PipeWire, Katana, mDNS, SSH (always)
music = true
spoken = true
radio = true
airplay_sender = true
airplay_receiver = true
synth_lab = true        # FluidSynth, zynaddsubfx, Cabbage, SuperCollider, …
desktop = true
network_tools = true
```

How the contended knobs are resolved, so they can be discussed or tuned
rather than hard-wired:

| Knob | Standalone default | Multi-unit (leaf / hub / GM) | Impact | Decision |
| --- | --- | --- | --- | --- |
| **PTP vs `nqptp`** | AirPlay 2 receiver may run; `nqptp` binds UDP 319/320 | PTP-participating roles take 319/320; AirPlay 2 receive is off (classic AirPlay 1 may stay). App manager refuses to start both | AirPlay 2 receive vs phase-aligned audio | Setting, with a console warning. Coexistence is unverified; a test is phase 2 of the multi-unit plan |
| **chrony vs SNTP** | `systemd-timesyncd` | Leaves can stay on SNTP; a grandmaster (or a unit that should track UTC) uses chrony. Never run two servos in opposite directions | Package, time source, possible fight with `phc2sys` | Setting derived from `system.clock` |
| **EEE on eth0** | leave as negotiated (lab: enabled, inactive) | `off` when `system.clock` is PTP or `multicast_audio` is true | NIC power-save vs PTP jitter | Setting. Applying it needs owner approval the first time, because it is a host NIC change |
| **CPU and RT budget** | CPU 3 for audio, 0–2 for the rest, quantum 64 | Same isolation. Hub may need a documented cap on stream count and filter-chain load; watchdog already mutes on xruns | Other services on 0–2 (desktop, VNC, mpd) can still steal those cores | Setting for max streams / quantum; desktop off is recommended on a hub, not forced |
| **Multicast** | off (mDNS only) | on for AES67 and PTP, on a dedicated segment if IT provides one | Switch IGMP/QoS, Wi-Fi, other LAN devices | Setting plus the IT request list |
| **Desktop, VNC, cups, ModemManager** | on, as on the lab unit | recommended off on a headless leaf or hub | CPU, memory, attack surface, the open question of removing the desktop | Setting. **Not applied until the owner approves.** The image is already headless; this is about the lab unit and about testers who turn the extras on |

The console Settings page shows the active profile, the derived conflicts
(for example "AirPlay 2 receive is off because PTP is on"), and the current
values, but does not restructure the existing views.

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

## 8. Documents in this folder

| Doc | Contents |
| --- | --- |
| [multi-unit-hub.md](./multi-unit-hub.md) | Leaf, hub and grandmaster roles; PTP and AES67; hub graph; per-zone delay; shared filesystems notes; OS gaps; backup discussion; build order |
