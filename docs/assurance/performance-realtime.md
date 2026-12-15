<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-performance-realtime
description: Use when checking real-time audio performance on a Trillium Base unit: the Trillium RT kernel, CPU 3 isolation, DAC ring fill, xruns, MIDI-to-synth latency and AES67 round trip.
---

# Performance and real time

> **Hostile-network baseline:** this file was written for a trusted LAN and is kept as the area procedure. The target is an active attacker on the LAN or Wi-Fi; see [threat-model.md](threat-model.md) and [requirements.md](requirements.md) for the stricter requirements and re-scored claims.

## Purpose

State the real-time targets, the measured results, and how to repeat the measurements.
Details: [latency](../latency.md), [kernel/README.md](../../kernel/README.md), [kernel trial postmortem](../reports/kernel-trial-1-postmortem.md).

## Setup under test

- Kernel `6.18.60-trillium-rt+` (fragment `kernel/trillium-rt.fragment`: `CONFIG_NO_HZ_FULL=y`, `CONFIG_RCU_NOCB_CPU=y`), default on the lab unit since 8 December 2026.
- Command line additions: `isolcpus=managed_irq,domain,3 irqaffinity=0-2 nohz_full=3 rcu_nocbs=3 panic=10` (`kernel/cmdline-proposed.txt`).
- `kernel/cpu-isolation.sh` (cmdline, with backups and `revert`) and `kernel/irq-affinity.sh` / `irq-affinity.service` (movable IRQs, workqueues, kthreads to CPUs 0-2).
- PipeWire 48 kHz, quantum 64 (1.33 ms); performance governor.

## Assurances (measured 8 December 2026, same unit, before = stock RT, after = Trillium)

| Measure | Before | After | Target |
| --- | --- | --- | --- |
| DAC ring fill, real mix, minimum | 4 frames | 64 frames | ≥ 64 frames |
| xruns added during the measurement run | 3 | 0 | 0 |
| Rehearsal MIDI to synth, mean (5 strikes) | 2.24 ms | 2.08 ms | ≤ 2.5 ms |
| CPU 3 interrupts/s, idle | 3218 | 2135 | ≤ 2200 |
| AES67 `jack_iodelay` round trip | 4.288 ms | 4.253 ms | ≤ 4.5 ms |
| cyclictest max, real mix, CPU 3 | 28 µs | 18 µs | ≪ 1.33 ms period |

The targets are proposed from the after-measurements; the owner has not set formal targets yet.

## Procedure

Measurements need owner approval when they take long or interrupt listening. Read the recorded runs first.

```sh
uname -r                                   # expect 6.18.60-trillium-rt+
cat /proc/cmdline                          # expect isolcpus=...3 ... nohz_full=3 rcu_nocbs=3
sudo sh kernel/cpu-isolation.sh status
ls bench/20261208-*                        # raw before/after output
sed -n '/### Trillium kernel with/,/## Host-side levers/p' docs/latency.md
```

To repeat:

- MIDI responsiveness: `tools/measure-midi-responsiveness.py` (does not write to the device unless `--mic`).
- Strike to sound: `tools/measure-strike-to-sound.py` (needs a person to tap).
- Output chain cost: `scripts/eq-bench.py`.
- Method for MIDI-to-recorded-sample: [latency: how to repeat](../latency.md#how-to-repeat-the-midi-to-sample-measurement).

## Pass criteria

All rows in the table meet their target on a repeat run, with the same quantum (64) and a real mix (AES67 loopback, synth under load, cyclictest on all cores). Report the boot-time xrun count separately.

## Evidence

- [docs/latency.md](../latency.md) (Trillium kernel table, 8 December 2026)
- `bench/20261208-before-6.18.60+rpt-rpi-v8-rt.txt`, `bench/20261208-after-6.18.60-trillium-rt+.txt`
- `kernel/`, [docs/reports/kernel-trial-1-postmortem.md](../reports/kernel-trial-1-postmortem.md)

## Known gaps / planned

- **Boot-time xrun burst:** every boot, about 11 to 30 s after the synth starts, xruns climb until the tbased watchdog suspends and resumes the DAC sink about a minute after boot. It predates the Trillium kernel. Open.
- **Image recipe:** `boot/config.txt` and the image layer still select the stock `kernel8_rt.img`. The Trillium kernel is default on the lab unit only.
- **Rollback:** stock kernel via `config.txt.pre-trillium-20261208` and `cmdline.txt.pre-trillium-20261208`, or `kernel=kernel8_rt.img`.
- **Not measured:** strike-to-sound with a person tapping, and the Zero microphone path to the DAC.
- Quantum 32 was tried and reverted (xruns, ~100 % DSP load).
- The stress-ng cyclictest runs are single runs; do not read small differences as regressions.
