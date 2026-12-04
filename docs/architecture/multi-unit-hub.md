<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Multi-unit audio: leaf, hub and grandmaster

Status: **proposal, updated 2026-12-03.** Nothing here is applied to a running unit. The
survey of the lab unit was read-only (no package, service, network or EEE change). Items
marked *unverified* come from the reference material the owner supplied or from strings
in a binary, and need a test before anyone relies on them.

Goals, the **phylos** distributed core, application suites, the standalone vs
multi-unit settings profile, shared filesystems, and the per-feature gap list for
beta testers live in [README.md](./README.md) in this folder. Config capture
(`tbase-provision apply`, backup, restore) is **on hold**. The image recipe is on
`main` ([docs/image.md](../image.md)); building or flashing it still needs a
separate approval.

## 1. Use cases

1. **Coordinated units.** Several Trillium Base units act as one system: shared clock, shared
   scenes, one console that sees all of them.
2. **Hub.** One unit receives several audio streams (other units, a Mac, commercial
   Dante/AES67 gear, AirPlay), routes, processes and mixes them, and re-sends the result.
3. **Distributed speakers with controlled per-zone delay** (stadium style): the same audio
   reaches every zone at the same instant on the wire, and each zone delays its own output so
   the sound from near and far speakers arrives together at the listener.

Throughput is not the constraint. Uncompressed 64 channels at 48 kHz / 24 bit is about
74 Mbit/s of payload; one gigabit link is plenty. What matters is **clock agreement,
deterministic latency, and delay accuracy**. Sound travels about 1.13 ft/ms, so 1 ft of
speaker offset is about 0.9 ms; one sample at 48 kHz is 20.8 µs (about 7 mm). A target of
**±100 µs between zones** is far tighter than any listener can hear and is realistic;
"sub-microsecond" is not needed and is not the design goal.

## 2. Roles

A unit has one **role** set in its unit config (section 11). Roles combine; the lab unit
today is a *leaf player + synth*.

| Role | Does | Needs |
| --- | --- | --- |
| **Leaf** | Receives one or more AES67 streams, applies its zone delay and EQ, plays on its local DAC. Keeps today's local features (synth, MPD, AirPlay out). | PTP follower, AES67 receive, I2S DAC |
| **Hub / mixer** | Receives N streams, runs the routing and DSP graph, transmits M mixes. Optionally also a leaf. | PTP follower (or grandmaster), AES67 receive and send, spare CPU |
| **Grandmaster** | Source of PTP time for the segment. Either a unit (Pi 5 as ordinary or GPS-fed clock) or a commercial device. | Hardware timestamping NIC; GPS + PPS if absolute time matters |
| **Controller** | The console in a browser, `tbasectl`, a later Mac app. Not a role on the unit. | Discovery (section 8) |

Rule: **one grandmaster per segment, chosen by configuration, not by luck.** PTP's best
master clock algorithm will elect something; priorities in the unit config make the election
deterministic, and the console shows who won.

## 3. Diagram

```mermaid
flowchart LR
  subgraph clock[Clock domain: PTP IEEE 1588, UDP 319/320]
    GM[Grandmaster\ncommercial DSP or Base + GPS PPS]
  end
  subgraph src[Sources]
    MAC[Mac mini\nAES67 / Dante driver]
    COM[Commercial AES67/Dante gear]
    MIC[Yeti Nano / line in]
    AP[AirPlay sender\nphone, Mac]
  end
  subgraph hub[Hub unit - Trillium Base]
    RX[AES67 receive\nrtp-source + SAP]
    MIX[Route + mix + DSP\nPipeWire filter-chain\ngain, EQ, delay, limiter]
    TX[AES67 send\nrtp-sink + SAP]
    CON[tbased\nconsole + peer API\nport 8410]
  end
  subgraph zones[Zones]
    L1[Leaf zone A\ndelay 0 ms]
    L2[Leaf zone B\ndelay 41.2 ms]
    L3[Leaf zone C\ndelay 177.8 ms]
    AIR[AirPort / HomePod\nconsumer, NOT phase-aligned]
  end
  GM -. PTP .-> hub
  GM -. PTP .-> L1
  GM -. PTP .-> L2
  GM -. PTP .-> L3
  MAC -->|AES67 multicast| RX
  COM -->|AES67 multicast| RX
  MIC --> RX
  AP -->|AirPlay 2 receiver| RX
  RX --> MIX --> TX
  TX -->|AES67 multicast, 1 ms packets| L1
  TX --> L2
  TX --> L3
  MIX -->|RAOP, about 2 s buffer| AIR
  CON <-->|HTTPS peer API, mDNS| L1
  CON <--> L2
  CON <--> L3
```

## 4. Clock design

**Two clock domains, kept apart on purpose.**

1. **Network time (PTP).** `ptp4l` on `eth0` (the Pi 5's RP1 `macb` MAC, `/dev/ptp0`,
   hardware timestamps), profile **IEEE 1588-2008 default, domain 0, UDP/IPv4, E2E delay
   mechanism**, which is what AES67 uses (the AES67 profile can be set to the media profile
   values of the commercial gear; match whatever the grandmaster speaks). `phc2sys` keeps
   `CLOCK_REALTIME` (or `CLOCK_TAI`) in step with the PHC so the rest of the OS shares the
   same time.
2. **Sample clock (the DAC).** The Allo Katana is I2S. Its sample clock is **not** derived
   from the PHC, and PTP does not discipline it. Two units with free-running DAC clocks
   drift apart by their crystal difference (tens of ppm is about 1 sample per ms at the
   worst case), so a leaf must **play each packet at its RTP timestamp plus a fixed link
   offset, in PTP time, and resample slightly to hold that**. This is the key technical
   risk and the first spike (section 14, phase 2). The reference material's statement that an
   I2S HAT "derives its clock from the system clock, which you will discipline via PTP" is
   misleading for this hardware (*unverified for the Katana's master/slave mode; check the
   overlay and `/proc/asound/card3` before trusting either reading*).

**Grandmaster options**

| Option | Accuracy (expected, *unverified*) | Cost |
| --- | --- | --- |
| Commercial Dante/AES67 device as grandmaster | Whatever it delivers; the interop default | Already owned if present |
| Base unit, free-running | Stable but not tied to wall time | None |
| Base unit + GPS module with PPS into a GPIO, `chrony` → `phc2sys -s CLOCK_REALTIME -c eth0` | A few µs to tens of µs from UTC. The Pi 5 NIC cannot take a PPS input directly, so the PHC is steered through the system clock, not the reverse | GPS HAT plus antenna |

Absolute time only matters if units must align to wall-clock events or span buildings. For a
single site, a free-running grandmaster is enough. **Default to that; buy GPS only on demand.**

**NTP stays.** `systemd-timesyncd` (SNTP) is enough for wall time on a leaf. A grandmaster
that wants real UTC runs `chrony` (not installed today; Debian offers 4.6.1) and feeds the
PHC from it. Keep PTP time and NTP time in one declared direction per role to avoid two
servos fighting.

**Conflict to design around: `nqptp`.** The AirPlay 2 receiver needs `nqptp`, which binds
**UDP 319 and 320 on all interfaces** (observed listening, running as
a dynamic user with `SCHED_FIFO` priority 5). `ptp4l` needs the same two ports. They cannot both run
on one unit unless a test shows a safe sharing arrangement. Options:

- (a) PTP-participating units run the AirPlay receiver in classic AirPlay 1 mode (no
  `nqptp`); AirPlay 2 receive stays on non-PTP units. Simplest. Costs AirPlay 2 receive on
  hubs and leaves.
- (b) Move `nqptp` and `shairport-sync` into a network namespace with its own macvlan. More
  moving parts.
- (c) Make AirPlay 2 and PTP mutually exclusive in the app manager (it already starts
  `nqptp` on demand and could refuse one while the other runs). Cheap and honest.

Recommendation: **(c) first, (a) as the documented hub profile.** Verify by testing, because
whether `ptp4l` can coexist (socket reuse) is *unverified*.

## 5. Stream transport

| Path | Use | Phase-aligned? |
| --- | --- | --- |
| **AES67** (RTP over UDP multicast, SAP/SDP announcements) | Between units and with commercial gear. 48 kHz, L24, **1 ms packets**, up to 8 channels per stream (1 ms of 24-bit audio is 144 bytes per channel, so 10 fit a 1440-byte payload; AES67 sets the practical figure at 8). 64 channels is therefore 8 streams. | **Yes**, given PTP and the leaf playout rule in section 4 |
| **AirPlay** (RAOP out, AirPlay 2 receiver in) | Consumer speakers (the three AirPort Express units, HomePods), phones and Macs sending to a unit. | **No.** About 2 s of buffering, per-device jitter, no shared clock with the PTP segment. The console marks AirPlay outputs "not phase-aligned" and excludes them from zone groups |
| **USB audio** (Yeti Nano, Scarlett) | Local mic or interface on one unit | **No**, see section 9 |
| **Local graph** (MPD, synth, patch panel "Signals") | Sources inside one unit | N/A |

What PipeWire 1.4.2 on the lab unit already ships, from the module list and the strings in
the binaries (*not exercised*): `rtp-sink`, `rtp-source`, `rtp-sap`, `rtp-session`,
`filter-chain`, `avb`, `netjack2`, `vban`, `roc`, `snapcast`, `raop`. The RTP modules carry
properties for AES67-style use: `sess.ts-refclk`, `sess.ts-direct`, `rtp.ptime`,
`rtp.framecount`, `net.dscp` (default 34), `aes67.driver-group`, and `rtp-sap` can read the
PTP grandmaster identity from `ptp4l`'s management socket for the SDP `ts-refclk` line. The
defaults are not AES67 defaults, and need explicit settings:

- audio format `S16BE` by default; set `L24` (`S24BE`), `audio.rate=48000`, `rtp.ptime=1`;
- SAP address default `224.0.0.56`; AES67 and Dante announce on `239.255.255.255` port 9875
  (*unverified: confirm against the actual Dante Controller output*);
- `sess.latency.msec` default **100 ms** on a receiver; a leaf wants a few ms (an integer
  multiple of the packet time);
- TTL default 1, which is right for one segment and wrong across routed links;
- the system quantum is 64 frames (1.33 ms), not a multiple of 48-frame packets; test 48 or
  96 on the hub and leaf graphs.

**Alternative to build-vs-use:** `aes67-linux-daemon` (RAVENNA kernel driver plus daemon) is
a heavier path with its own ALSA device and clock handling. Keep it as the fallback if the
PipeWire modules fail the interop test with a commercial Dante device in AES67 mode. Do not
adopt it first: it adds a kernel module to an RT kernel build we already maintain.

**Separate process, same pattern as the AirPlay sender.** Run AES67 in its own PipeWire
client process (`tbase-aes67.service`, like `tbase-airplay-sender.service`), so toggling a
stream never restarts the main real-time graph. The process boundary is also where the
two clock domains meet.

## 6. Hub routing, mixing and DSP graph

The hub graph is a PipeWire graph, driven from `tbased`, not a second audio engine.

```
rtp-source  (stream 1..N)  ─┐
local inputs (Yeti, MPD, synth, AirPlay in) ─┤→ per-input gain / mute / trim
                             └→ mixer buses (builtin mixer, one per output mix)
                                   → per-output chain: EQ (biquad), high-pass, delay, limiter
                                          → rtp-sink  (one AES67 stream per 8 channels)
                                          → local DAC (hub as a leaf, own delay)
                                          → RAOP sink (AirPlay, unaligned)
```

- **Mixing and DSP:** PipeWire `filter-chain` with the builtin `mixer`, `bq_*`, `delay`,
  `linear` and clip plugins, and LADSPA where needed. CamillaDSP is an alternative with a
  nicer config model but another process, another buffer hop and no Debian package (it is
  not in `apt` on the lab unit); keep it out unless filter-chain proves too limiting.
- **Control path:** `tbased` already owns the patch panel ("Signals"). It gains a *routing
  matrix* over named buses, and writes filter-chain parameters through the PipeWire
  control API. Matrix, gains and delays are **scene state**: saved in `scenes/*.toml`, so a
  scene recall changes the hub as it changes the synth today.
- **Budget:** a hub mixing 16 inputs to 4 outputs at 48 kHz is a fraction of one core; the
  audio thread stays on CPU 3. Network RX runs in the softirq on CPU 1 today
  (`irq-affinity.service`). Watch CPU 1 and the xrun watchdog; the existing watchdog and
  `xruns_per_s` settings are reused.
- **Latency budget (target):** stream packet 1 ms + receiver latency 2–3 ms + hub quantum
  1.3 ms + output chain and DAC buffer 2.7 ms: **about 8 ms hub in to out**, plus the zone
  delay. Measure; do not trust the estimate.
- **Loops and safety:** the console refuses a route that would feed a bus back into itself.
  Levels at power-up stay at the quiet defaults (DAC 0.70, synth −18 dB); a hub scene
  never raises them without an explicit action.

## 7. Per-zone delay and its calibration

**Model.** Every leaf has `zone_delay_us`, applied in the leaf's own filter-chain `delay`
node, in whole samples (20.8 µs steps). The wire delivers identical audio to every leaf
at the same PTP instant, so zone delay is the **only** thing that moves one zone against
another:

```
zone_delay = (distance_to_farthest_reference − distance_to_this_zone) / c  + haas_offset
c ≈ 1125 ft/s (343 m/s, temperature dependent)
example: zones 200 ft apart differ by about 177.8 ms (200 / 1125 s)
```

The console shows delay in ms, samples and feet/metres, and lets the user type a distance
or a delay. Delay limits are checked against the filter-chain `max-delay` (configured at
about 500 ms, memory trivial).

**Calibration (measured, not typed).**

1. One unit with a measurement microphone at the listening position (the Yeti Nano works
   for a first pass; a calibrated mic is better). Its capture latency is measured once with a
   loopback and stored.
2. The hub sends a log sweep (or MLS) tagged with a PTP start time to one zone at a time.
   The leaf plays it at that time.
3. The measuring unit cross-correlates the recording with the reference and gets arrival
   time per zone. The existing `tools/measure-*.py` and recorder cover most of this.
4. The console proposes `zone_delay_us` for each zone from the arrival differences, shows
   the impulse responses, and applies them **only after the owner presses apply**.
5. Result stored in the unit config and in the scene; a rerun after moving a speaker
   takes minutes.

Accuracy is limited by the USB microphone's clock domain (it is only used for relative
timing inside one capture, so drift over a 1-second sweep is negligible), and by the
speed of sound, not by the network.

## 8. Discovery and control between units

**Discovery** reuses what is published today (`docs/discovery.md`): `_trillium-base._tcp`
on port 8410 with a stable 12-hex `id`. Add TXT keys, backwards compatible:

| Key | Meaning |
| --- | --- |
| `role` | `leaf`, `hub`, `gm` (comma list) |
| `zone` | zone name, if a leaf |
| `ptp` | `gm`, `follower`, `off`, with `ptp_off_ns` in the API only (not in mDNS) |
| `api` | already present; bumped when the peer API changes |

AES67 stream discovery is separate and standards-based (SAP/SDP), so commercial gear shows
up as sources without any Trillium-specific work.

**Coordination model: peers, not a master.** Each `tbased` stays the authority for its own
unit. A *controller* (a console served by any unit) talks to the others over the peer API.
A hub holds the **desired state of its zones** (zone list, delays, which stream goes to
which leaf) and pushes it; leaves apply and report. No leader election above PTP's own.
Config version numbers and last-writer-wins by hybrid logical clock are already in the
`tbase-spoken-model` crate; reuse that merge rule rather than inventing another.

**Trust.** Today the console is bearer-token over plain HTTP on the LAN (see
`docs/security.md`). Unit-to-unit control must not stay that way:

- pair units explicitly (the owner approves on both ends, as with console pairing);
- each unit keeps a per-peer token and pins the peer's public key or fingerprint
  (self-signed TLS on 8410 or a second port);
- peer tokens live under `/etc/trillium-base/secrets`, never in the repo or in mDNS;
- AES67 multicast is unauthenticated by design; the answer is a dedicated audio VLAN or
  segment (request in section 10), not a feature.

Units may also share **filesystems** (music libraries, recordings, samples, spoken
trees). That model — local, publish, or consume, default local, no unexpected
network writes — is in [README.md](./README.md) section 5 and is part of phylos,
not a side script.

## 9. USB versus I2S clock domains

| | I2S HAT (Katana) | USB interface or microphone (Yeti Nano, Scarlett) |
| --- | --- | --- |
| Sample clock | On the HAT or Pi audio clock; not PTP-disciplined, but fixed and low-jitter | Its own crystal; asynchronous to the Pi and to PTP |
| In a PipeWire graph | Can be the graph driver (today it is, pinned by `51-tbase-dac.conf`) | A follower; PipeWire resamples (ASRC) to the driver |
| Fit | Zone outputs and the hub's main output | Measurement mic, local monitor, one-off capture |

Rule: **zone outputs use I2S (or a proper AES67 or AVB endpoint). USB audio is for
measurement and local use.** It can carry a zone in a pinch, with ASRC and a few ms more
headroom (the repo already raises `api.alsa.headroom` to 512 for USB), but the delay is
then a measured, not a computed, figure. The Yeti's headphone jack is for monitoring only.

## 10. Network requirements: request list for the IT Department

These are **requests**. Nothing here is changed by us. Items marked *confirm* ask for facts
we do not have.

1. **Switch facts:** make and model of each switch between the units, the Mac and the
   router, and whether any supports IEEE 1588 transparent or boundary clock. *Confirm* the
   claim that the UniFi 8-port PoE model lacks PTP and has IGMP quirks (*unverified*). Do
   not buy hardware until the section 14 phase-2 measurement says it is needed. Two to four
   units on one switch are expected to work without PTP-aware hardware.
2. **IGMP snooping with a querier** on the audio VLAN, with fast leave, and the snooping
   state per port (so AES67 multicast reaches only subscribers). *Confirm* who is the
   querier today.
3. **A segment or VLAN for audio and PTP** (multicast addresses 239.x for streams,
   224.0.1.129 for PTP, UDP 319/320, SAP on 9875), no multicast-to-WiFi forwarding on it.
4. **QoS:** DSCP 46 (EF) for PTP in the top queue, DSCP 34 (AF41) for AES67 audio in the
   next. We set the DSCP on the units; the switch must honour it.
5. **EEE off** (Green Ethernet, 802.3az) on the ports used for audio. The lab unit's
   eth0 shows "EEE enabled, inactive" because the link partner does not advertise it. We
   will also turn it off on the unit itself once approved (section 12).
6. **Addressing:** DHCP reservations (or static) for each unit and the grandmaster; mDNS
   allowed within the segment.
7. **Cabling:** wired Ethernet for hubs, leaves and grandmaster. WiFi is not used for
   AES67. Distances over 100 m need fibre; ask IT for the planned runs.
8. **Firewall:** none changed by us. If IT runs host or network rules, the ports in
   section 4, section 5 and `docs/airplay.md` ("Ports and services") are the list.

## 11. Console and API changes

The console's base views and look stay as they are; these are **additions**, and a left-nav
placement or any restructuring is an owner decision.

- **Units page:** peers seen over mDNS, role, zone, PTP state and offset, last-seen, pair
  and unpair, health (xruns, CPU 3, temperature).
- **Streams page:** AES67 sources found by SAP, our own outgoing streams (name, channels,
  multicast address, packet time), subscribe and unsubscribe, per-stream level and drop
  counters.
- **Hub page:** the routing matrix and per-bus gain, mute, EQ and delay, saved with
  scenes.
- **Zones page:** list, delay (ms, samples, distance), calibration wizard (section 7).
- **Settings:** unit role and PTP priority; EEE and DSCP shown read-only with the drift
  status from section 12.
- **API (all under `/api/v1`, token-guarded):** `GET net/ptp` (state, offset, grandmaster
  id, path delay), `GET/POST streams`, `GET/POST routes`, `GET/POST zones`,
  `POST zones/{id}/calibrate`, `GET peers`, `POST peers/pair`. Telemetry gains PTP offset so
  the existing watchdog can mute or fall back to local if the clock is lost.
- **Failure rules:** loss of PTP lock mutes after a configurable hold, not instantly; the
  console shows why. A leaf with no stream plays its local sources.

## 12. OS and configuration gaps (lab unit survey, 2026-12-03)

Surveyed read-only. **Good:** Debian 13 with the Raspberry Pi **PREEMPT_RT** kernel
(`6.18.60+rpt-rpi-v8-rt`), PipeWire/WirePlumber 1.4.2 with the RTP, filter-chain, AVB and
RAOP modules, `/dev/ptp0` present (`gem-ptp-timer`, `max_adjustment` 64,000,000 ppb),
`ethtool -T eth0` reports hardware transmit and receive timestamps, `onestep-sync`, and a
hardware raw clock (driver `macb`), CPU 3 isolated (`isolcpus=managed_irq,domain,3`,
`irqaffinity=0-2`, governor `performance`), `rtprio 95` and `memlock` limits, and a
stable audio path.

| # | Gap | Evidence | Fix |
| --- | --- | --- | --- |
| 1 | **No PTP software** | `linuxptp` and `chrony` not installed; Debian candidates 4.2 and 4.6.1 | Add to package list; `ptp4l`, `phc2sys` units shipped by the repo |
| 2 | **`nqptp` owns UDP 319/320** | listening on `0.0.0.0` and `*` while the AirPlay receiver is on | Section 4 (c) then (a) |
| 3 | **EEE on `eth0`** | `EEE status: enabled - inactive`, Tx LPI 250 µs | Persist `ethtool --set-eee eth0 eee off` in a unit (needs approval; host NIC setting, not network config) |
| 4 | **Time is SNTP only** | `systemd-timesyncd` | Fine for leaves; `chrony` on a grandmaster |
| 5 | **PipeWire defaults are not AES67** | 64-frame quantum, `S16BE`, SAP `224.0.0.56`, 100 ms receive latency | A drop-in per role (section 5) |
| 6 | **Kernel deltas never built** | `nohz_full` and `rcu_nocbs` absent from `/proc/cmdline`; `trillium-rt.fragment` is "proposed, not built" | Decide with the PTP jitter measurement (section 14) |
| 7 | **Services a hub or leaf does not need** | enabled: `lightdm`, `cups`, `ModemManager`, `wayvnc-lab` (user), `udisks2`, `accounts-daemon`, `nfs-blkmap`, `cloud-init*`, `rpi-eeprom-update`; `nfs-common`, `rpcbind` are already masked | A "headless" profile that disables them; **not applied without approval** (desktop and VNC removal has not been approved) |
| 8 | **Root is a 29 GB SD card, 81 % used** | `/dev/mmcblk0p2` 23 GB of 29 GB; cache 2.3 GB | NVMe or a read-only root plus overlay for event units |
| 9 | **Hostname is still `pilab`**; legacy units | `pilabd`, `pilab-mpd`, `mpd`, `fluidsynth`, `pulseaudio` still present under `~/.config/systemd/user` (some masked) | `scripts/migrate-legacy-names.sh`; new units get `tbase-xxxx` |
| 10 | **Peer control is plain HTTP + bearer** | `docs/security.md` | Pairing and pinned TLS (section 8) |
| 11 | **No host firewall** | `docs/airplay.md` ports table | IT owns it; request list only |
| 12 | **Multicast behaviour untested** | `eth0` uses IGMPv3; no AES67 group has ever been joined; querier unknown | Test with a second unit in phase 2 |

On NFS and ModemManager (answered earlier question, for the record): `nfs-common` and
`rpcbind` are masked and the NAS mount is read-only **CIFS** (`mnt-net-nas-music.mount`);
`nfs-blkmap` is enabled and running but unused. `ModemManager` is running and nothing here uses a cellular
modem. Neither was changed.

## 13. Reproducibility: what a reflash loses

The owner's main concern is that every feature can be rebuilt from initial setup,
for beta testers. The approved path is the SD image recipe, now on `main`, plus
settings that turn suites and profiles on. See the goal statement and the
per-feature gap list in [README.md](./README.md).

**On hold:** do not implement `tbase-provision apply`, `backup` or `restore`,
and do not start backing up config. A later read-only `check` can wait. Backup
options and open questions are in section 17.


**Already in the repo** (diffed against the unit, comments ignored, all identical):
`boot/config.txt` and `user-data`, `etc/pipewire`, `etc/security/limits.d`,
`etc/systemd/system.conf.d`, `cpu-performance`, `irq-affinity`, `trillium/apps.d/*`,
`shairport-sync.conf`, the user units (`tbased`, `tbase-mpd`, `tbase-airplay-*`,
`tbase-fluidsynth`, `shairport-sync`, `wayvnc-lab`), `tbase-airplay-sender.conf`, the
Avahi record (generated by `tbased mdns-service`, so it legitimately differs), package
lists in `packages/`, kernel config, `scripts/install-*.sh`, and source-build recipes for
`nqptp`, `shairport-sync` and Cabbage.

**Lost on a reflash today** (not in git, or only generated):

| Item | Where | Size / note |
| --- | --- | --- |
| Settings, scenes, devices, radio and MIDI-router files, state | `~/.config/trillium-base/` | 132 KB. **Highest value, smallest cost to protect** |
| Console token and pairing code | same | Secret. Regenerated on first boot; clients must re-pair |
| NAS credentials | `/etc/trillium-base/credentials`, `/etc/trillium-base/secrets` | Secret. Out of band only |
| Recordings, library index, measurements, album identity, spoken, firmware blobs | `~/.local/share/trillium-base/` | 737 MB; recordings are unique |
| Caches (cover art, etc.) | `~/.cache/trillium-base/` | 2.3 GB; rebuildable |
| `/data/tbase` mount | `/etc/fstab` line for UUID `6B0F-5BBD` (exFAT) | one line; the drive itself survives |
| NAS mount and automount units, library disk udev rule | `/etc/systemd/system/mnt-net-*.mount`, `99-tbase-library-disk.rules` | generated by `tbase-library-helper`; recreated only if the library is re-added |
| WirePlumber DAC pin | `~/.config/wireplumber/.../51-tbase-dac.conf` | recreated by `scripts/install-dac-pin.sh` if someone runs it |
| Which units are **enabled, masked or linger-enabled** | systemd state (`fluidsynth` and `mpd` user units masked, `linger=yes`) | no declarative list; partly done by install scripts |
| Built binaries | `/usr/local/bin/{nqptp,shairport-sync,cabbage,tbase-*}`, `~/.local/bin/{tbased,tbasectl,tbase-fw}`, `~/.local/lib/tbase-pw-modules` | recipes exist; no check that the installed version equals the pinned one |
| SSH authorized key, host keys, hostname, Wi-Fi/NM profile (`Wired connection 1`) | `~/.ssh`, `/etc` | by design not in git |
| Hand-installed extras | `~/src`, `~/csound`, `~/faust`, `~/rescue`, `~/xiao-flash`, `~/tbase-measure` | scratch-like |
| The **image tooling itself** | branch `image/v0.3.0-beta.1` only; **not on `main`** | a fresh clone of `main` cannot build the image |

**Root cause:** the repo captures *files* (`pull-from-pi.sh` copies unit → repo), not a
*desired state that can be applied and checked*. There is no single list of enabled
services, masks, packages-by-role, or unit parameters.

**Direction, when unblocked (not started now):** declarative suite and role profiles
in the repo; a later read-only `check`; an idempotent `apply` only after the owner
unblocks config capture; per-unit non-secret config kept outside the public repo;
secrets out of band; pinned and verified binaries (`nqptp`, `shairport-sync`, the
RAOP module). The image tooling is already on `main`. Building an image or flashing
a card stays manual and needs the owner's approval.

## 14. Build order and sizes

Sizes are engineer-days of work for the described scope, not elapsed time.

| Phase | What | Size | Needs approval or hardware |
| --- | --- | --- | --- |
| **0** | This plan; survey; image tooling merged to `main`; settings profile and backup discussion written | done | owner reads the remaining decisions |
| **1** | **Close image gaps for beta testers**: irq-affinity, DAC pin, Zero udev rules; then, as approved suites, Music / AirPlay / Spoken so a fresh flash can turn them on from settings. No config apply, backup or restore | M–L | each suite's first enable on a unit needs approval if it installs packages or starts services; no image build until separately approved |
| **2** | **PTP spike**: `linuxptp` on two Pi 5 units (or one unit + the Mac mini), EEE off as a setting, measure offset and path delay with and without switch hops; resolve `nqptp` coexistence; test DAC-clock resampling to PTP time | M, 3–5 d | a **second Pi 5 + DAC** (or a loaned unit); IT notified of PTP multicast on the LAN; owner approval to install packages and to apply EEE=off |
| **3** | **AES67 leaf pair**: one unit sends, one receives, 48 k / L24 / 1 ms; interop test against a commercial or software AES67 source; latency and xrun measurements | M, 3–4 d | a Dante/AES67 source (the Mac mini with a driver) for interop |
| **4** | **Hub graph**: filter-chain mixer, routing matrix in `tbased`, scenes; Hub page | L, 6–8 d | none beyond phase 3 |
| **5** | **Zones**: delay node, Zones page, calibration wizard | M, 4–5 d | measurement mic |
| **6** | **Peers**: TXT keys, Units page, pairing, pinned TLS, state push/pull, PTP loss behaviour | L, 6–8 d | none |
| **7** | **Headless profile as a setting**, NVMe/read-only root option, remaining image suites, GPS grandmaster if wanted | M–L, 4–6 d | owner decisions on desktop removal and hardware |

Each phase ends with a measured result written into this folder before the next starts.

## 15. Decisions for the owner

1. **Second Pi 5 + I2S DAC** for phase 2 and 3? Without a second unit, nothing multi-unit can
   be proven. (Recommended: yes, one.)
2. **PTP-aware switch:** **defer.** Measure first (phase 2); request facts from IT now.
3. **GPS HAT and antenna:** **defer** unless wall-clock alignment across sites is wanted.
4. **I2S versus USB** for zone outputs: **I2S** (section 9).
5. **AirPlay 2 receive on PTP units:** exclusive per section 4 (c), or drop to AirPlay 1 on
   hubs and leaves?
6. **Headless profile** (removes lightdm, VNC, cups, ModemManager): approve or not.
7. **Merge `image/v0.3.0-beta.1` tooling into `main`:** **done.** Building, tagging,
   flashing or releasing an image still needs a separate approval.
8. **Backup** is not started. The questions are in section 17.
9. **Interop target:** is commercial Dante/AES67 gear actually in scope, and which models?
   (Decides how much of the AES67 default profile must match.)
10. **Kernel deltas** (`nohz_full`, `rcu_nocbs`): decide after the jitter numbers.
11. **Settings profile** in [README.md](./README.md) section 4: is the standalone vs
    multi-unit split, and the suite list, the right shape?

## 16. What the reference material got right, and what to verify

| Claim | Assessment |
| --- | --- |
| Bandwidth is not the constraint; deterministic latency and PTP are | **Agree.** Arithmetic checked: 64 ch × 48 kHz × 24 bit ≈ 74 Mbit/s |
| Pi 5 NIC has hardware PTP timestamping and `/dev/ptp0` | **Verified on the lab unit** (`ethtool -T`, `/sys/class/ptp/ptp0`) |
| Run `ptp4l` and `phc2sys` | **Agree**; not installed yet |
| PipeWire `module-rtp-sap` / AES67 | **Present in 1.4.2** (strings and module list); behaviour *unverified* |
| I2S "derives its clock from the system clock, disciplined via PTP" | **Misleading.** PTP disciplines the PHC and system time, not the DAC clock (section 4) |
| Speed of sound ≈ 1,125 ft/s; 200 ft ≈ 177 ms; 1 sample = 0.0208 ms | **Correct** (177.8 ms; 20.83 µs) |
| Sub-microsecond sync | **Not needed**; ±100 µs is inaudible and achievable. Whether the Pi hits sub-µs is *unverified* |
| US-8-60W lacks PTP and has IGMP quirks | *Unverified*; ask IT for the real switch list |
| Mac mini runs Dante Virtual Soundcard / AES67 drivers | *Unverified*: DVS is a Dante endpoint and its AES67 mode, and licence, need checking |
| UniFi "Pro AV" tier as PTP-capable | *Unverified*; vendor claims, not tested |

## 17. Backup: options, trade-offs and open questions

**Do not back up config yet.** This section is a discussion only. Backup is
complicated; the work starts after the owner answers the questions below.

### What might be backed up

Four different kinds of state, which should not be treated as one bundle:

| Kind | Examples | If lost |
| --- | --- | --- |
| **Secrets** | console token, pairing code, peer tokens, NAS credentials, SSH keys | Re-pair and re-enter; or a sealed restore. Never in git, never in chat, never in an unencrypted archive that leaves the unit |
| **Per-unit settings** | `settings.toml`, MIDI router, radio favourites, device files, hostname, role, zone delay | A tester can re-enter most of this; a lab unit's accumulated settings would take time to rebuild |
| **Shared / group state** | hub routes, scenes meant to be common, phylos membership, published filesystem declarations | Should be reconstructible from the group, not only from one unit |
| **Media** | recordings, local library additions, samples that are not in the image, spoken trees | Often large and sometimes unique. Caches (cover art) are rebuildable and should stay out |

### Options

1. **Do nothing for now; start from the image.** First boot creates new tokens; the
   tester pairs again and sets suites from defaults. Cheapest, safest, already the
   beta path. Cost: the lab unit's accumulated settings and recordings are not
   protected.
2. **Settings export without secrets.** A downloadable, reviewable file (or a small
   archive of `~/.config/trillium-base` minus `console-token`, `pair-code` and
   anything under `/etc/trillium-base/secrets`). Good for moving scenes and radio
   lists to a new card. Restoring it must not overwrite secrets unless the owner
   says so.
3. **Encrypted full config bundle.** Settings plus secrets, sealed with a passphrase
   the owner holds. Needed if the goal is "this exact unit, including pairing, on a
   new card." Trade-off: key handling, a restore path that can lock the owner out,
   and a clear rule for what happens to old tokens.
4. **Media-only copy.** Recordings and one-off library files to an owner-held disk
   or, if approved, a NAS path. Separate from config. The existing archive settings
   (`[archive]` in `settings.toml`) already point at a NAS share and are off.
5. **Peer / phylos replica.** Shared state lives on more than one unit, so a single
   reflash does not lose the group's routes and membership. Does not protect
   secrets or unique recordings on the lost unit.

Combinations are likely (2 + 4, or 3 + 4). 5 only helps once multi-unit exists.

### Trade-offs

- **Where it goes:** an owner-held USB or disk; a NAS (any write needs approval);
  another unit; or a file the owner downloads from the console. NAS is convenient
  and is already in the archive settings, but credentials and write policy are
  unresolved.
- **Per-unit vs shared.** Backing up one unit as a blob mixes secrets, local
  taste, and group state. Restoring that blob onto a second unit could clone a
  token or a hostname, or overwrite a shared scene. Exports should label which
  kind each file is.
- **Frequency and trigger.** Manual only, before a reflash, or periodic. Periodic
  to a NAS is the most useful and the easiest to get wrong.
- **Restore vs first-boot.** A fresh image must still boot usable with no backup
  present (the beta-tester path). Restore is optional and explicit.
- **Recordings size and uniqueness.** Config is tiny (about 132 KB on the lab
  unit). Recordings and `~/.local/share` are hundreds of megabytes and growing.
  A config backup should not silently include them.

### Open questions for the owner

1. Is the beta-tester path (option 1, plus optional settings export later) enough
   for now, with media copies handled by hand?
2. If config is exported, should secrets be left out (option 2) or sealed in
   (option 3)?
3. Where may a backup live: owner disk, NAS, another unit, a console download?
4. May recordings use the already-configured NAS archive, or is that still off?
5. How should shared phylos state be separated from per-unit taste when both
   exist?
6. Who is allowed to restore onto a unit, and should a restore rotate tokens
   (forcing a re-pair) by default?

