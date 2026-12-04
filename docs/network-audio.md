<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Network audio: AES67 streams, hub buses and the unit profile

First slice of [the multi-unit hub plan](architecture/multi-unit-hub.md). Everything here is
**off by default**; a fresh or standalone unit behaves exactly as before.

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

**Console:** Settings → *Network audio* card (profile, PTP and EEE switches, sends,
receives, buses with per-input gain, mute and delay, streams found on the network).
**API:** `GET/PUT /api/v1/aoip`, `POST /api/v1/aoip/off`, `POST /api/v1/aoip/discover`,
`GET /api/v1/net/ptp`. **CLI:** `trillium-base net status | show | set FILE|- | ptp | discover | off`.

Example `aoip.json` (the loopback test below):

```json
{ "sends":    [ { "id": "t1", "enabled": true, "group": "239.69.83.1", "port": 5004, "announce": true, "loopback": true } ],
  "receives": [ { "id": "r1", "enabled": true, "group": "239.69.83.1", "port": 5004, "latency_ms": 5 } ],
  "buses":    [ { "id": "b1", "enabled": true, "out": "none", "inputs": [ { "from": "recv:r1", "gain_db": -6 } ] } ] }
```

## Unit profile (`[system]` in settings.toml)

```toml
[system]
profile = "standalone"      # or "multi-unit"
ptp = true                  # ptp4l + phc2sys, only under multi-unit
ptp_transport = "UDPv4"     # or "L2"
ptp_priority1 = 128
eee_off = true              # Energy-Efficient Ethernet off on eth0, only under multi-unit
```

- **standalone** (default): no PTP, Ethernet left as it is. Streams and buses still work
  (they are off until switched on), timed by the local DAC clock.
- **multi-unit**: tbased starts `tbase-ptp4l@<transport>-<priority1>.service` and
  `tbase-phc2sys.service` (system units, installed, never enabled) and switches EEE off on
  eth0. Back to standalone stops both and puts EEE back on, if tbased was the one that switched
  it off (a marker in `$XDG_RUNTIME_DIR`, so a reboot, which resets EEE, also resets it).
  All of this runs on a background thread, never in tbased's startup path.
- ptp4l config: `/etc/linuxptp/tbase-ptp4l.conf` (AES67 media profile timing, hardware
  timestamps, DSCP 46, read-only management socket `/var/run/ptp4lro` for the console).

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
- PTP: with `UDPv4`, ptp4l fails to bind (port FAULTY) because nqptp, the AirPlay 2
  receiver's clock, holds UDP 319/320. With `L2` it ran as grandmaster (no other PTP clock
  on the LAN) and phc2sys held eth0's clock within ±20 ns of the system clock.
- EEE on eth0 is enabled but **inactive** (the switch port does not advertise it), so
  switching it off changes nothing on this network today. It was not toggled in the test:
  changing EEE can renegotiate the link and drop connections for a few seconds.

## Open decisions (owner)

1. **nqptp vs ptp4l on UDP 319/320.** AES67 and Dante use PTP over UDP; nqptp (AirPlay 2
   receiver) holds those ports. Options: (a) under multi-unit, stop the AirPlay 2 receiver
   (simplest); (b) keep both, run PTP over L2 (works between Pi units, not with Dante or
   most AES67 gear); (c) the receiver for AirPlay 2 on another unit; (d) later, try
   shairport-sync's nqptp alongside ptp4l with SO_REUSEPORT (unverified, may corrupt both).
2. **chrony.** systemd-timesyncd still sets the system clock. On a PTP follower, phc2sys
   also sets it, so the two fight. Options: (a) under multi-unit, stop timesyncd on
   followers and let phc2sys own the clock; (b) install chrony with PTP's PHC as a refclock
   (the cleanest single owner); (c) leave as is while every unit is its own grandmaster
   (today). Not installed.
3. **PTP-driven graph clock.** PipeWire's AES67 example drives the stream graph from
   `/dev/ptp0`. Here the streams follow the DAC's clock, so the main graph never changes
   driver. For phase-aligned leaves, a PTP-driven group (resampling into the DAC) is needed;
   it is a change to how the main graph is clocked and needs a second unit to test.

## Next

- Fixed playout time on receive (`sess.ts-direct`, `sess.ts-refclk`) once PTP runs over UDP.
- More channels per stream (up to 8), and sends from the Signals patch panel's sources.
- Scenes: save sends, receives and buses with a scene.
- A second unit for the two-unit tests in the hub plan.
