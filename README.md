---
id: TB-README
title: Trillium Base
version: 0.2
status: Draft
date: 2026-12-24
parent: null
children: []
related: [TB-VISION, TB-REQ, TB-INDEX]
---

# Trillium Base

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-README | 0.2 | Draft | 2026-12-24 |

**A secure, real-time, open Linux distribution for the Raspberry Pi 5, operated by people and AI agents. Audio is the current application.**

| Group | Feature | Status |
| --- | --- | --- |
| Real time | PREEMPT_RT kernel, CPU 3 isolated for audio, measured scheduling latency under 100 µs under load | Today |
| Secure pairing | One-time QR code, short-lived and single use | Today |
| Secure updates | Signed application updates, with automatic rollback, offered by the console | Today |
| Installation and maintenance | Five-step SD install; pairing, libraries, drives and updates from the web console | Today |
| Recovery | Update rollback, the `/recovery` safe-mode page and an SD rescue card | Today |
| Fast boot | 10.8 s to the graphical target recorded; further boot speedups drafted | Today / Planned |
| A/B boot | Two system slots with a trial start and automatic fallback | Planned |

The full feature list is in [VISION.md](./VISION.md#features); the top-level requirements are in [docs/requirements.md](./docs/requirements.md).

Trillium Base is an open design: the operating system, the services and the reference hardware are all published, and every build can be traced back to its sources. It is part of the Trillium family (an Ambient Lab project). Applications, media collections and knowledge graphs are meant to arrive as **pods**: self-describing bundles, signed in the proposed format, that are installed and updated like applications. The direction and goals are in [VISION.md](./VISION.md); the security claims, evidence and gaps are on the [security assurance site](https://nymble.github.io/trillium-base/topics/security-assurance/). A unit runs a tuned PREEMPT_RT kernel, a low-latency PipeWire audio graph and **Trillium Synth**, and is controlled from **Trillium Console** in a web browser (a native Mac app comes later).

> **Status: beta (0.4.0-beta.8).** Signed application updates are live and the SD image recipe is in the tree. This page says which features exist today and which are planned; the full plan is in [docs/roadmap-base.md](./docs/roadmap-base.md).

## Charter

Trillium Base is a distribution, not a one-off build. It aims to be:

1. **Real-time.** Deterministic, low-latency audio and control on stock Raspberry Pi 5 hardware first, with its limits measured and published.
2. **Efficient.** A minimal image that does one job well. Only the services a unit needs are installed, and each one is documented.
3. **Secure and traceable.** Least privilege, no secrets in the image, authenticated pairing and updates, and a software bill of materials (SBOM) with vulnerability reports for every release. Any binary should be traceable to the source and packages it was built from.
4. **Open.** Published software and hardware designs, and a repository meant to be read by people and future AI agents alike. Decisions, measurements and post-mortems are kept here.
5. **Robust.** A/B boot and authenticated updates you can roll back, a clear upgrade path, and documentation that a beta tester can follow from a blank card.

The first domain is **audio**: audiophile playback and measured, low-latency signal paths. The same base then carries application modules for audio processing, patching and routing, music libraries, control, and local data pipelines.

## What works today

| Area | Today | Docs |
| --- | --- | --- |
| Real-time kernel | PREEMPT_RT 6.18 kernel; CPU 3 isolated for audio (IRQs, workqueues and kernel threads moved off it), performance governor, RT limits. The Trillium RT kernel is the image default, with `nohz_full=3 rcu_nocbs=3` on the audio core; the stock RT kernel stays as rollback | [kernel/](./kernel/README.md), [docs/latency.md](./docs/latency.md) |
| Measured latency | PipeWire at 48 kHz, quantum 64 (1.33 ms). Worst-case scheduling latency stays under 100 µs on all cores under load (cyclictest) | [bench/](./bench/) |
| Audio | HiFi DAC (ES9038Q2M, up to 384 kHz / 32-bit), bit-perfect check, per-speaker EQ and delay chain, speaker measurement | [docs/eq.md](./docs/eq.md), [docs/network-audio.md](./docs/network-audio.md) |
| Synth and instruments | Trillium Synth, sampler and wavetables; SuperCollider, Pure Data, Csound, Faust; BLE MIDI and a MIDI router | [docs/console.md](./docs/console.md), [docs/midi-router.md](./docs/midi-router.md) |
| Music and media | Local library, internet radio, AirPlay 2 in and out, spoken-word player | [docs/music.md](./docs/music.md), [docs/airplay.md](./docs/airplay.md) |
| Console | Web console on port 8410: patch panel with meters, scenes and presets, devices, storage, updates | [docs/console.md](./docs/console.md) |
| Pairing | One-time QR code (never the raw token), short-lived and single use | [docs/security.md](./docs/security.md) |
| Updates | Signed (minisign, Ed25519) application updates from GitHub Releases; the previous build is kept and restored automatically if the new one fails | [docs/updates.md](./docs/updates.md) |
| Supply chain | CycloneDX and SPDX SBOMs, licence summary, OSV and grype vulnerability reports per release | [sbom/](./sbom/README.md) |
| Offline first | Each network feature is off until you approve it on first start | [docs/first-run.md](./docs/first-run.md) |
| SD image | rpi-image-gen recipe with first-boot hostname and pairing; no keys or credentials in the image | [docs/image.md](./docs/image.md) |

## Planned

| Feature | Notes |
| --- | --- |
| A/B boot with automatic fallback (tryboot) | Comes with the image's partition layout and NVMe storage |
| Signed OS images and a production release key | Beta builds are signed with a development key today |
| Secure boot | Signed boot image and OTP key hash, once the image and update path are stable |
| Reproducible builds | Verifiable from source to image, extending today's SBOMs |
| NVMe SSD as the reference boot device | Preparation merged (#12): `tbase-nvme` detect-and-provision tool, NVMe IRQ steering and install docs. Not yet tested on a real NVMe drive; the SD card is the reference today |
| Open hardware files | BOM, DIN MIDI board, front panel and enclosure under [hardware/](./hardware/README.md) |
| Multi-unit systems | Leaf, hub and grandmaster units over AES67 and PTP ([docs/architecture/multi-unit-hub.md](./docs/architecture/multi-unit-hub.md)) |
| Knowledge and data modules | Local catalogue, signed playlists and sharing, agentic data pipelines |

## Reference hardware

| Part | Choice |
| --- | --- |
| Computer | Raspberry Pi 5 (16 GB recommended for local AI and data work) |
| Audio | Allo Katana DAC HAT (ES9038Q2M); headphone and balanced outputs |
| Storage | SD card today; NVMe SSD next |
| Network | Gigabit Ethernet on a trusted LAN; Wi-Fi and Bluetooth are optional |

v0 is software only: the hardware is built yourself from off-the-shelf parts. Open hardware designs follow.

## Getting started

- **Install it:** [INSTALL.md](./INSTALL.md), five steps from download to the console. Image details: [docs/image.md](./docs/image.md).
- **Build by hand from a blank card:** [BUILD.md](./BUILD.md).
- **Open the console:** `http://<unit>.local:8410/` on your LAN. New units are named `tbase-xxxx`. Pair with `trillium-base pair --qr` on the unit.
- **Build the software:** the Rust workspace is in [rust/](./rust/) (`cargo test --workspace`); deploy with `scripts/deploy-console.sh`.

The synth starts quiet (−18 dBFS at most, with a fade-in and an output limiter).

## Security

Trillium Base is designed for a trusted home or studio LAN with nothing forwarded from the internet. The threat model, defaults, measured exposure and open gaps, ranked, are in [docs/security.md](./docs/security.md); the assurance claims and how to verify them are in [docs/assurance](./docs/assurance/README.md).

## Repository layout

| Path | What |
| --- | --- |
| [rust/](./rust/) | Trillium Console and Trillium Synth: `tbased` (service and web console), `tbasectl` (`trillium-base` CLI), `tbase-core`, `tbase-synth`, `tbase-music`, `tbase-spoken`, `tbase-firmware` |
| [image/](./image/) | SD image recipe (rpi-image-gen) and first-boot services |
| [docs/hardware.md](./docs/hardware.md), [docs/install-and-first-boot.md](./docs/install-and-first-boot.md), [docs/sd-lifecycle.md](./docs/sd-lifecycle.md), `bin/tbase-nvme` | Hardware and parts (base and NVMe), install and first boot (one image, optional NVMe), SD card lifecycle, and the NVMe detect-and-provision tool |
| [kernel/](./kernel/README.md) | Kernel configs, RT tuning, CPU isolation and the Trillium RT kernel fragment |
| `etc/`, `boot/`, `home/` | System and user configuration installed on a unit |
| `bin/`, `scripts/`, `tools/` | On-unit tools, install and deploy scripts, release and SBOM tooling |
| [bench/](./bench/) | Latency benchmark results from real units |
| [sbom/](./sbom/README.md) | Software bills of materials and vulnerability reports |
| [keys/](./keys/README.md) | Public update-signing key |
| [library/](./library/) | Sound library sources and attribution |
| [hardware/](./hardware/README.md) | Open hardware design |
| [docs/](./docs/README.md) | All documentation, indexed |

## Documentation

[docs/README.md](./docs/README.md) indexes every document. Good places to start: the [roadmap](./docs/roadmap-base.md), [architecture and goals](./docs/architecture/README.md), [security](./docs/security.md), [updates](./docs/updates.md) and the [changelog](./CHANGELOG.md).

## Contributing

Contributions are welcome under the terms in [CONTRIBUTING.md](./CONTRIBUTING.md) (sign off each commit). Ground rules for this repository:

- Never commit secrets, private keys, SSH host keys, passwords or disk images.
- No personal names in code, comments, config or docs (an optional copyright line is the only exception).
- Security tools only against your own equipment. No radio transmitting, and no flashing of cards or firmware, without the owner's approval.

## License

See [LICENSE](./LICENSE).
