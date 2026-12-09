<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Network audio: AES67 streams, hub buses and the unit profile

First slice of [the multi-unit hub plan](architecture/multi-unit-hub.md). Streams and buses
are **off by default**. A unit in AirPlay mode (the default; also the older name
`standalone`) behaves as a living-room player: phones and Macs can play to it, and
the three AirPlay speakers still work as destinations.

A per-speaker EQ, delay and trim on a speaker's output is the separate [Output chain](eq.md). It is
not a bus and does not touch AES67 streams.

## What it does

| Piece | How | Notes |
| --- | --- | --- |
| **Send** | PipeWire `rtp-sink`: 48 kHz, L24 (`S24BE`), 2 channels, 1 ms packets, TTL 1, MTU 1280, DSCP 34 (default) | Shows up as the sink `tbase-tx-<id>`. Fed by a bus routed to it and/or one source (`from`). Announced over SAP on 239.255.255.255:9875 |
| **Receive** | PipeWire `rtp-source` with explicit L24/48 kHz format, receive buffer `latency_ms` (default 5) | Shows up as the source `tbase-rx-<id>`. Manual group and port, or **Receive** on a stream found over SAP |
| **Bus** | PipeWire `filter-chain` virtual sink `tbase-bus-<id>` with gain, mute and delay; one small strip (gain, mute, delay) per input | Inputs: `recv:<id>`, `bus:<id>`, `node:<capture node>`, `monitor:<sink>` or `monitor:dac`. Output: `none`, `dac`, `sink:<name>` (AirPlay or any sink) or `send:<id>`. Loops are refused |
| **Stats** | tbased reads a copy of each received stream's packets | Packets, loss %, RFC 3550 jitter, packet time; SAP list |

All of it runs in one separate PipeWire client, `tbase-aes67.service`
(`pipewire -c ~/.config/pipewire/tbase-aes67.conf`, CPUs 0-2), the same pattern as the AirPlay
sender. tbased writes that config from `~/.config/trillium-base/aoip.json`, starts the unit
when something is enabled and stops it when nothing is. The unit has no `[Install]` section,
so it never starts at boot on its own. Gain, mute and delay change live; adding or removing
streams, buses or inputs restarts only this client (about a second of silence on its own
streams; music, the synth and AirPlay are untouched). Nothing here changes MPD, the DAC
volume or the synth level.

**Console:** Settings → *Network audio* card (one mode, status lines, a short How to use,
sends, receives, buses, streams found on the network).
**API:** `GET/PUT /api/v1/aoip`, `POST /api/v1/aoip/off`, `POST /api/v1/aoip/discover`,
`GET /api/v1/net/ptp`, and the mode in `GET/PUT /api/v1/settings` (`system.profile`).
**CLI:** `trillium-base net status | show | set FILE|- | mode [airplay|multi-device] | ptp | discover | off`.

Example `aoip.json` (the loopback test below):

```json
{ "sends":    [ { "id": "t1", "enabled": true, "group": "239.69.83.1", "port": 5004, "announce": true, "loopback": true } ],
  "receives": [ { "id": "r1", "enabled": true, "group": "239.69.83.1", "port": 5004, "latency_ms": 5 } ],
  "buses":    [ { "id": "b1", "enabled": true, "out": "none", "inputs": [ { "from": "recv:r1", "gain_db": -6 } ] } ] }
```

## Unit mode (`[system].profile` in settings.toml)

One setting, two exclusive modes. The console offers only this choice; PTP, the AirPlay 2
receiver and Energy-Efficient Ethernet follow from it. Older files that still say
`standalone` or `multi-unit` are read as `airplay` and `multi-device`.

```toml
[system]
profile = "airplay"         # or "multi-device"
ptp_transport = "UDPv4"     # used in multi-device; L2 remains available
ptp_priority1 = 128
# ptp and eee_off are written to match the profile; they are not independent toggles
```

| | AirPlay (default) | Multi-device |
| --- | --- | --- |
| **When to use** | This unit as a living-room player: phones and Macs play to it; it can still send to AirPlay speakers | Several units share AES67 streams and a clock |
| **PTP** | Off (ptp4l stopped) | On, UDP on eth0 (`tbase-ptp4l@UDPv4-128`, installed, never enabled at boot; tbased starts it) |
| **AirPlay 2 receive** | May run; started when you switch to this mode | Stopped (shairport-sync and nqptp), so UDP 319/320 are free for PTP. The AirPlay *sender* is left alone |
| **EEE on eth0** | Left as negotiated, or turned back on if this unit switched it off | Off |
| **System clock** | systemd-timesyncd, untouched | systemd-timesyncd, untouched. phc2sys is not started; PTP owning the clock on followers comes later |

AirPlay 2 receive and PTP cannot share UDP 319/320, which is why the mode is exclusive. The
console refuses to start the receiver while the mode is multi-device. Switching modes runs
on a background thread, never in tbased's startup path.

**EEE warning.** Switching Energy-Efficient Ethernet can renegotiate the link and drop
connections for a few seconds. The console asks for confirmation before a mode change that
does this, and `trillium-base net mode` prints the same warning. On this lab network EEE is
enabled but inactive (the switch port does not advertise it), so a change may still do
nothing to the link — treat the warning as applying wherever the partner does advertise it.

ptp4l config: `/etc/linuxptp/tbase-ptp4l.conf` (AES67 media profile timing, hardware
timestamps, DSCP 46, read-only management socket `/var/run/ptp4lro` for the console).

## How to use

- **Receive a stream.** In Settings → Network audio, click *Look for streams*, wait a few
  seconds, then *Receive* on a row and switch that receive on. Or add a receive with the
  multicast group and port you were given (for example 239.69.83.1 port 5004). The source
  appears as `tbase-rx-<id>` and can feed a bus.
- **Send a stream.** Add a send: a short id, a multicast group, port 5004. Point a bus at
  it (`out = send:<id>`), or set a source. Tick "loop to this unit" only to hear it back
  here. Switch the send on; other units see the SAP announcement (`tbase-tx-<id>`).
- **Build a hub bus.** Add a bus, add inputs (`recv:<id>`, a capture node, or
  `monitor:dac`), set gain, mute and delay in whole samples (20.8 µs at 48 kHz), and choose
  an output: the DAC, an AirPlay speaker, a send, or none. A bus cannot feed itself. CLI:
  `trillium-base net show` and `trillium-base net set FILE`.

## Measured on the lab unit (2026-12-03, single Pi, multicast loopback)

- Send → multicast loopback → receive → strip → bus: 1000 packets/s, 288-byte payload
  (1 ms, 2 × 24-bit), **0 loss** over about 45,000 packets, RFC 3550 jitter **0.33 ms**
  (packet gaps: median 0.76 ms, p99 1.38 ms, max 2.65 ms).
- Round trip measured with `jack_iodelay` through send, network and receive at a 5 ms
  receive buffer: **6.3 to 7.0 ms** (302 to 335 samples) in most runs, but the receive side
  settled anywhere from about 3.8 to 7 ms from one client start to the next. Without PTP
  and `sess.ts-direct`, `rtp-source` does not hold a fixed playout time; that is the next
  step for phase-aligned zones, not a fault.
- Levels: a −30 dBFS 1 kHz tone sent and received back through a −6 dB strip measured
  **−39.02 dBFS** RMS (expected −39.0).
- Delay: bus delays of 0, 480 and 4800 samples measured **exactly** 0, 480 and 4800
  samples (sample-aligned capture), set at start and changed live.
- CPU with one send, one receive and one bus running: the client used **4.7 % of one core**,
  all its threads on CPUs 0-2 (`Cpus_allowed_list 0-2`); CPU 3 unchanged; **0 xruns**.
- PTP (2026-12-03, before the modes were tied together): with `UDPv4`, ptp4l failed to bind
  because nqptp held UDP 319/320. With `L2` it ran as grandmaster. Multi-device now stops
  the AirPlay 2 receiver first and starts PTP over UDP; that path was not re-run on the
  live unit (the mode was left at AirPlay).
- EEE on eth0 is enabled but **inactive** (the switch port does not advertise it). It was
  not toggled on the live unit.

## Decided, and what comes later

- **AirPlay vs multi-device** (2026-12-04): one mode, as above. PTP and AirPlay 2 receive
  do not share UDP 319/320; Energy-Efficient Ethernet is set with the same choice.
- **System clock:** left with systemd-timesyncd in both modes. PTP owning the clock on
  followers (stop timesyncd there, or install chrony fed from the PTP hardware clock) comes
  later. phc2sys is installed but not started, so it cannot fight timesyncd.
- **PTP-driven graph clock.** Still later: streams today follow the DAC's clock. A
  PTP-driven group (resampling into the DAC) needs a second unit to test.

## Next

- Fixed playout time on receive (`sess.ts-direct`, `sess.ts-refclk`) once PTP runs over UDP
  in multi-device mode.
- More channels per stream (up to 8), and sends from the Signals patch panel's sources.
- Scenes: save sends, receives and buses with a scene.
- A second unit for the two-unit tests in the hub plan.
