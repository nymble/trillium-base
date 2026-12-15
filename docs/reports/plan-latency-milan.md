# Trillium Base: plan, low-latency status and Milan-AVB

Page: https://cursor.com/canvas/store-9ae9841c-6c82-4d2a-9c4b-21d9f8ac94e0/7030fb72-6357-473f-b85b-2931a4f40f40
Status as of 8 Dec 2026, about 6 PM PT (after the owner's answers on B2). The settings and path rows are read-only checks from about 12:00 PM PT. Later that day, with the owner's approval and someone at the Pi, the Trillium kernel was installed (three one-time tryboot stages, then committed as the default) and the Pi was measured before and after. Network and switch changes are IT requests only.

## Bottom line

- **Low latency:** solid for a Pi 5 on PREEMPT_RT. Since 8 Dec the Pi runs Trillium kernel 6.18.60-trillium-rt+ with nohz_full=3 rcu_nocbs=3. Synth to speakers 4.1 to 5.4 ms (rehearsal MIDI to synth 2.1 ms). Real mix (synth + AES67 loopback): worst cyclictest on CPU 3 18 µs, was 28 µs; 0 new xruns. CPU 3 interrupts 3,218 to about 2,135 per second. Open: each boot has a start-up burst of 100 to 160 DAC xruns until the tbased watchdog resets the DAC (also seen on the stock kernel); live strike path and mic to DAC not measured yet. The Zero mic configuration-port hang was a tbased bug (not Zero firmware), fixed and deployed on 8 Dec (PR #7).
- **Milan-AVB:** No Milan hardware: AES67 only (too expensive; owner, 8 Dec). Not a fit for the Pi 5 as a stream sender today. Ethernet has hardware PTP timestamps, but the kernel has no CBS, ETF or TAPRIO, and the port has one TX queue and no TC offload. Keep AES67; borrow Milan's stream-health counters and clock-status ideas.
- **Plan:** 13 features tracked (section B1).
- **Decisions and open items:** section B2. Closed 8 Dec: signing keys, releases, network defaults, ssh alias, Milan. Drive tests are scheduled. EQ is active (the measurement microphone is on order).

## A1. Settings measured on the Pi

| Area | Measured | Verdict |
|---|---|---|
| Kernel | 6.18.60-trillium-rt+ (since 8 Dec), PREEMPT_RT=y, NO_HZ_FULL and RCU_NOCB_CPU on; stock 6.18.60+rpt-rpi-v8-rt kept as fallback | Done; installed by tryboot in stages with panic=10, then committed |
| CPU isolation | `isolcpus=managed_irq,domain,3 irqaffinity=0-2 nohz_full=3 rcu_nocbs=3 panic=10`; 1 IRQ may land on CPU 3; CPU 3 interrupts 3,218/s before, about 2,135/s after; governor performance, 2.4 GHz | Good; tick not fully gone on a busy CPU |
| PipeWire | 1.4.2, 48 kHz, quantum 64 (1.33 ms), min 32, max 1024, no forced rate/quantum; same in `/etc/pipewire/pipewire.conf.d/10-lowlatency.conf` | Quantum 32 tried and reverted (xruns 2 to 16, DSP near 100 %) |
| Priorities | pipewire data-loop FIFO 88 on CPU 3; wireplumber, pipewire-pulse, shairport-sync, tbased, mpd, zynaddsubfx FIFO 83; IRQ threads 50; `@audio rtprio 95` | rtkit-daemon runs but logged no grants: priorities come from limits |
| tbased service | CPUAffinity=0-2, LimitRTPRIO=95, PIPEWIRE_LATENCY=64/48000; audio thread on CPU 3 | As designed |
| DAC (Allo Katana) | ALSA ring 32,768 frames (683 ms), period 1024. Actual fill, 400 samples: min 60, p50 94, p95 122, max 128 frames | Real buffering p50 1.96 ms, max 2.67 ms = the 2 x 64 estimate |
| Jitter, live | cyclictest 30 s, CPU 1 (not CPU 3), prio 70, 1 ms: min 1, avg 1, max 33 µs | Fine |
| Jitter, stored | 20 Nov after isolation, prio 95: CPU 3 idle max 9 µs, loaded 38 µs; other cores loaded 55 to 77 µs; before isolation loaded 58 to 96 µs | Worst case under 6 % of a quantum |
| Xruns | Before: 2,413 cumulative since 1 Dec; 273 on the later boot. After: the whole after-run (idle, bench, synth, AES67 loopback) added 0. Each boot has a burst when the synth starts (11 to 30 s in) until the tbased watchdog resets the DAC about 60 s after boot: 103 stock, 1 new kernel without nohz_full, 158 and 145 with nohz_full; stock also showed it on 29, 30 Nov and 1 Dec | Healthy once settled; burst predates the kernel; fix is in synth start-up |
| USB in/out | `api.alsa.headroom` 512 frames (WirePlumber rule) | About +10.7 ms on a USB mic's monitor path |

## A2. End-to-end latency by path

| Path | Latency | How it adds up | Basis |
|---|---|---|---|
| Synth to DAC | 4.1 to 5.4 ms | MIDI to first sample 1.40 to 2.73 ms (1 ms attack) + DAC buffer 2.0 to 2.7 ms. Gesture to sound about 8 to 15 ms; Zero target about 10 ms p95. Trillium kernel rehearsal: 2.0 to 2.1 ms MIDI to synth (mean 2.08, was 2.24); DAC ring idle 64 to 132 frames (was 56 to 124) | Measured 24 Nov; re-measured 8 Dec before and after; no regression |
| Mic to DAC | about 15 to 20 ms | quantum 1.3 + USB headroom 10.7 + graph hop 1.3 + DAC 2.0 to 2.7 + USB framing. Monitoring off by default | Estimate, not measured: the Zero's configuration port hung once the mic test stream was on (a tbased bug, fixed and deployed 8 Dec, PR #7; the Zero is unplugged, so the retest waits for it to be plugged back in); routing a mic to the DAC without an acoustic reference risks feedback |
| AES67 loopback, one Pi | 6.3 to 7.0 ms round trip (3 Dec); jack_iodelay 4.29 ms before, 4.25 ms after the kernel change (8 Dec) | 1 ms packets, 5 ms receive buffer; receive side drifts 3.8 to 7 ms between starts (no PTP playout lock). 0 loss in about 45,000 packets, jitter 0.33 ms, 4.7 % of one core | Measured 3 Dec |
| AES67 hub, in to out | about 8 ms | packet 1 + receiver 2 to 3 + quantum 1.3 + output chain and DAC 2.7, plus zone delay | Design estimate |
| AirPlay | 1.5 to 2 s | negotiated 66,150 frames at 44.1 kHz = 1.5 s + queue | By design |

## A3. Gaps and next steps

1. Fix the boot-time DAC xrun burst: starts when zynaddsubfx comes up; ends only when the tbased watchdog resets the DAC (~1 min after boot). Delay or stage the synth start behind the DAC, or make the watchdog act sooner. Then decide on quantum 32.
2. Strike to sound needs a person tapping the Zero while `trillium-base measure strike` waits (60 s). Mic to DAC waits for the Zero to be plugged back in to retest the fixed configuration port (the hang was a tbased bug, PR #7). The MIDI-to-recorded-sample method needs 2 GB free (SD card has about 1.1 GB).
3. Cyclictest under a real mix: done 8 Dec (synth + AES67 loopback): max 23, 19, 16, 18 µs on CPUs 0 to 3 (before 21, 20, 28, 28). Repeat with AirPlay streaming in a listening session.
4. nohz_full and rcu_nocb on CPU 3: done 8 Dec. CPU 3 interrupts 3,218 to about 2,135 per second at idle; idle max on CPU 3 23 to 15 µs, stress-ng 59 to 66 µs (one run each, within spread). Next: find what still lands on CPU 3 (IRQ-work and rescheduling IPIs, arch timer); longer soak.
5. Fixed AES67 playout (`sess.ts-direct`, `ts-refclk`) once PTP runs over UDP in multi-device mode. Needs a second unit.

## B1. Plan by feature

| Feature | Status | Next actions | Waiting on the owner |
|---|---|---|---|
| Playback sources (Music, Spoken, AirPlay) | Shipped | Spoken is alpha: shared speaker chip (V6). AirPlay receiver password (S2). Re-check PL-33 radio and recording bugs on the current build | Hold on external pushes |
| Radio | Shipped | PL-34: 45 stations, 4 Blocked, opt-in re-check. Verify R1 to R3 | `radio_directory` default |
| Routing and master volume | In progress | PL-32 one master volume (DAC 0.70, synth -18 dB untouched). Next V2 to V5, V11, Speakers screen, groups | Scenes vs Presets; Synth slider; 40 % AirPlay max |
| EQ and room correction | Active | E1 to E6 (E0 done); filter-chain first; E6 needs a second unit. The measurement microphone is on order, so E1 to E4 start now and E5 when it arrives | None: 7 Dec decisions made |
| AES67 / network audio | Shipped | fixed playout, 8 ch/stream, scenes, interop test, live PTP re-run | Is Dante/AES67 gear in scope? |
| Multi-unit hub | Designed | AES67 leaf pair test, zone delay calibration, PTP-driven playout | Second Pi 5 + DAC |
| Drives and library | Shipped | Pin to SD, drives on another unit, NTFS/APFS safety, recordings push account | Run the scheduled drive tests (`trillium-base drivetest`, docs/drivetest.md) |
| Updates and signing | Shipped | Production key, A/B boot, staged rollout, delta; fix stale docs | None now. Pre-launch: strong production key and root rotation |
| Network policy (PL-36) | Shipped | Defaults today: offline=false, radio_art=true, artwork_lookup=false, radio_directory=true, firmware_release=true, web_links=true | None: stay on by default; first start asks about each of the five network features |
| Synth and Listen | Shipped | Listen output chip; live strike measurement (needs a tap); boot-time DAC xruns. nohz_full kernel done 8 Dec | A 60 s window to tap the Zero |
| Security | In progress | TLS (S1), per-device tokens (S7), sudoers (S3); IT: firewall, 21 pending updates, service cleanup | S8 key; sudoers OK |
| Trillium Zero | Shipped | Configuration-port hang fixed 8 Dec in tbased (PR #7), retest pending; SysEx writes from console; production USB PID (1209:0003 is a dev PID) | Plug the Zero back in for the retest |
| Image, OS, Apple app | Designed | Boot-test image, A/B boot, RT kernel, BT off by default; Apple app phase 5 | Flashing; Pi RAM size; ZPOD tooling |

## B2. Decisions (answered 8 Dec 2026) and what is still open

1. **Closed. Signing keys.** Early signing keys have low security value and may be used in any manner for now (the development key). Later the signing keys become strong and the root is changed: a scheduled pre-launch item (generate a strong production key with a passphrase, keep it offline, rotate the root; docs/updates.md).
2. **Closed. Releases.** Only the latest is published: the GitHub releases for v0.4.0-beta.2 and v0.4.0-beta.3 were deleted on 8 Dec (tags kept); v0.4.0-beta.4 is current. Docs and changelog corrected.
3. **Scheduled. In-person drive tests** (unplug without Eject, failed check, repair, exFAT/ext4/NTFS): `trillium-base drivetest` and Settings > Drive tests prompt the person step by step and record a report. It never formats or writes to a drive and never uses 5TB_01. Needs spare drives; checklist in docs/drivetest.md.
4. **Closed. Network defaults.** `radio_directory` and `firmware_release` stay on by default, and first start now asks the user to approve each of the five network features one by one (PR #8).
5. **Open.** Scenes vs Presets naming; Synth slider to Play/Sounds; 40 % AirPlay default max; hold on external pushes.
6. **Done / open.** Done: Trillium RT kernel, ssh alias with HostKeyAlias (Mac mini and box), Zero configuration-port fix (PR #7). Open: plug the Zero back in for the mic retest; a 60 s window for the strike measurement.
7. **Closed. Milan hardware.** No Milan hardware: AES67 only (too expensive).
8. **Open. The main drive and storage layout.** Most data should be on an attached drive or remote, not the SD card. Consider how zpod uses partitioning and whether to upgrade the pilab machine. The knowledge graph should always be on SSD or local storage; knowledge points can be remote or on cold storage.

## C1. Milan summary: claims checked

| Claim | Verdict | Sources say |
|---|---|---|
| Hive is open-source AVDECC controller | True | GPL-3.0 (COPYING.txt); builds on L-Acoustics la_avdecc (LGPL-3.0) |
| Hive has Linux binaries | Not in the repo | README: precompiled for macOS and Windows; v1.3.0 and v1.4.0 assets are a macOS .pkg and a Windows .exe. Linux = build from source (CMake 3.29, Qt 6.8.3, g++ 11) + `setcap cap_net_raw+ep`. Avnu's 1.3.0 news says Linux downloads exist; the repo does not show them |
| Control works on a standard NIC | Plausible, untested | libpcap raw frames; only raw-socket capability asked |
| Upstream PipeWire has an AVB module | True | `libpipewire-module-avb.so` in the Pi's 1.4.2 (133 KB); source MIT (Wim Taymans, 2022) |
| kebag-logic fork experimental | Partly outdated | FSCK 2025 talk: hobby PoC. Their "milan-avb" commits are now in PipeWire master (MVU handler Apr 2026, fixes to Jul 2026); 1.6.0 NEWS: "work is ongoing to merge the Milan protocol". Fork README URL gave 404 |
| OpenAvnu daemons gptp, mrpd, maap | Half right | OpenAvnu daemons: maap, mrpd, shaper, common. gPTP is Avnu/gptp (last commit Mar 2023). PipeWire does not need them |
| Needs NIC with HW PTP + ETF/SO_TXTIME | True for senders | 1.4.2 talker sets SO_PRIORITY and SO_TXTIME (CLOCK_TAI). i210/igb: ETF + CBS offload, no taprio offload; i225/i226/igc: ETF, CBS, taprio. Qdiscs on talkers, not listeners. PipeWire master adds CBS-only mode |
| Needs Avnu-certified switch | True | Meyer Sound list: Luminex GigaCore, Netgear M4250/M4350, Extreme 5520/X460-G2; Cisco selective. Cisco IE 4000: 802.1AS + Qbv documented, Avnu certification not established. Netgear license: Netgear page (Oct 2025) says separate; Meyer Sound says free since fw 13.0.4.17 |
| linuxptp gPTP, VLAN egress-qos-map, cbs/etf | True in outline | linuxptp `configs/gPTP.cfg`; tsn.readthedocs mqprio + cbs + etf; egress-qos-map not re-verified |

## C2. Does the Pi 5 qualify?

| Question | Answer | Evidence |
|---|---|---|
| HW timestamping | Yes | RP1 GEM (`macb`); `ethtool -T`: hw tx/rx/raw-clock; tx off/on/onestep-sync; /dev/ptp0. gPTP on the wire not tried |
| cbs/etf/taprio | No | NET_SCH_CBS, ETF, TAPRIO, NET_ACT_GATE not set; 1 TX/1 RX queue; hw-tc-offload off [fixed]; fq_codel |
| Custom kernel fixes it? | Only half | Adds the qdiscs, but one queue and no offload = software shaping only |
| PipeWire 1.4.2 AVB module | Built, pre-Milan | ADP, ACMP, AECP, MAAP, MMRP, MRP; no Milan strings; not loaded. Milan v1.2 code appears in 1.6.0 |
| PCIe NIC route | Driver ready | IGB=m, IGC=m, PCIE_BRCMSTB=y; slot setup untested |
| Clash with AirPlay 2 | No for gPTP | nqptp holds UDP 319/320; gPTP is layer 2. AES67 PTP and gPTP share one PHC and need separate domains |

## C3. AES67 vs Milan/AVB vs Dante

| | AES67 (ours) | Milan / AVB | Dante |
|---|---|---|---|
| Latency | 1 ms packets; our buffer 5 ms; loop 6.3 to 7.0 ms | fixed 2 ms presentation time, 125 µs frames | 1 ms default; 150 µs small gigabit |
| Sync | PTPv2 (1588), UDP | gPTP 802.1AS, layer 2, every hop | PTPv1; PTPv2 in AES67 mode |
| Switches | managed gigabit + QoS | Avnu-certified AVB (gPTP, SRP, CBS) | gigabit; unmanaged OK small |
| Pi 5 | built-in NIC works | needs PCIe i226 + custom kernel | proprietary; AES67 mode only |
| Control | SAP/SDP | AVDECC (Hive) | Dante Controller |
| Extra cost | none | AVB switch + i226 | not priced |

## C4. Adopt now, later, never

- **Now:** stream health counters (media locked/unlocked, late/early timestamps, sequence gaps); clock status per stream and unit (grandmaster id, offset, lock; `GET /api/v1/net/ptp` has the data); a unit description (streams in/out, clock source, counters) in the API.
- **Later:** Milan listener test on a spare Pi (stock kernel, PipeWire 1.6+ on a spare image, Hive on the Mac mini); sender test with PCIe i226 + CBS/ETF/TAPRIO kernel + AVB switch, only if Milan gear enters the plan.
- **Never:** our own AVB/MSRP stack; OpenAvnu daemons beside PipeWire's; the Pi 5 built-in port as a Milan sender; claiming Milan or Avnu compliance; AVB on the production Pi.

## C5. Experiment kit, IT requests, licences

Prices from search-result listings, not re-fetched:

- Intel I226-V PCIe x1 card: $24 to $26 (Amazon), $28 (Newegg). Pi 5 PCIe adapter not priced.
- Netgear M4250 AVB license only: $299.99 to $1,099.95 by model (Pro AV Warehouse). Switch not priced; may be free on newer firmware.
- Luminex GigaCore 10: about $1,825 (AVLGEAR), EUR 1,954 incl. VAT (Bekafun).

IT requests (nothing done): a spare port on a dedicated AVB VLAN; confirm whether the lab switch is Avnu-certified with gPTP and SRP; no changes to existing VLANs.

| Component | Licence | Reuse (Trillium Base is GPL-3.0-or-later OR commercial) |
|---|---|---|
| PipeWire module-avb | MIT (file headers) | Already on the Pi |
| linuxptp | GPL-2.0 | Separate process only |
| Hive | GPL-3.0 | Tool only; do not link or bundle |
| la_avdecc | LGPL-3.0 | Not needed |
| OpenAvnu maap/mrpd/shaper; Avnu/gptp | BSD-style (Intel); kernel parts GPLv2 | Not needed |

Licence notes are a technical screening, not legal advice.

## Sources

Hive https://github.com/christophe-calmejane/Hive · Hive v1.3.0 https://github.com/christophe-calmejane/Hive/releases/tag/v1.3.0 · la_avdecc https://github.com/L-Acoustics/avdecc · PipeWire NEWS https://github.com/PipeWire/pipewire/blob/master/NEWS · module-avb https://gitlab.freedesktop.org/pipewire/pipewire/-/tree/master/src/modules/module-avb · FSCK talk https://media.ccc.de/v/fsck-2025-120-milan-meets-pipewire-deterministic-audio-streaming-for-everyone · OpenAvnu https://github.com/Avnu/OpenAvnu · Avnu Pro AV spec https://avnu.org/wp-content/uploads/2014/05/Avnu_Base-and-ProAV_Functional_Interop_Specification_1.1.pdf · TSN qdiscs https://tsn.readthedocs.io/qdiscs.html · Meyer Sound switches https://docs.meyersound.com/products/en/recommended-network-switches-for-milan-avb-systems-387688.html · Netgear M4250 https://www.netgear.com/hub/business/av/netgear-av-line-m4250-series/ · Dante latency https://dev.audinate.com/GA/dante-controller/userguide/webhelp/content/latency.htm · linuxptp gPTP.cfg https://github.com/richardcochran/linuxptp/blob/master/configs/gPTP.cfg
