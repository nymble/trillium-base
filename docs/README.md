<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
---
id: TB-INDEX
title: Documentation index
version: 0.2
status: Draft
date: 2026-12-24
parent: null
children: []
related: [TB-VISION, TB-REQ, TB-DOCS]
---

# Documentation index

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-INDEX | 0.2 | Draft | 2026-12-24 |

Every document in this repository, for a new agent or contributor. Start with the
[architecture and goals](architecture/README.md) (including the
[offline-first and network policy](architecture/README.md#13-offline-first-and-network-policy)), the [roadmap](roadmap-base.md) and the
[console](console.md). Latest player work (one speaker and level model, stations that will not
play, recordings of what is playing): [player-fixes-pl32.md](player-fixes-pl32.md).

## Architecture and roadmap

| Document | What it covers |
|---|---|
| [architecture/README.md](architecture/README.md) | Architecture and goals: phylos (distributed core), suites, settings profile, feature gaps for beta testers |
| [architecture/README.md#13-offline-first-and-network-policy](architecture/README.md#13-offline-first-and-network-policy) | **Offline-first and network policy**: works without internet, local art and metadata, opt-in rule, settings |
| [NETWORK.md](NETWORK.md) | Every outbound network call: where, what, why, switch and default |
| [architecture/multi-unit-hub.md](architecture/multi-unit-hub.md) | Multi-unit plan: leaf, hub and grandmaster, AES67 and PTP, per-zone delay, backup |
| [roadmap-base.md](roadmap-base.md) | Trillium Base roadmap: hardware, kernel, release tooling |
| [../VISION.md](../VISION.md) | Vision (TB-VISION, Draft): a secure, real-time, open Linux distribution for the Raspberry Pi 5; feature tables; pods; platform goals |
| [requirements.md](requirements.md) | Top-level requirements (TB-REQ, Draft): product, platform, security, usability, real time and reliability |
| [requirements/](requirements/) | Requirement category documents (Draft placeholders): [product](requirements/product.md), [platform](requirements/platform.md), [security](requirements/security.md), [usability](requirements/usability.md), [real time](requirements/real-time.md) |
| [documentation.md](documentation.md) | Documentation structure (TB-DOCS, Draft): knowledge-graph annotation, document headers, iterative approval, levels, length limits and rules |
| [pod-format.md](pod-format.md) | Pod format extension (proposal): common envelope, signed manifest, SBOM, permissions, app and knowledge-graph pods; schemas in [schemas/](schemas/) |
| [zpod-convergence.md](zpod-convergence.md) | ZPOD reuse and proposed API changes |
| [robustness.md](robustness.md) | Robustness review |
| [playback-architecture.md](playback-architecture.md) | Playback architecture: one owner per destination (Music and Spoken handoff) |
| [console-resilience.md](console-resilience.md) | **Console resilience and recovery**: daemon isolation and watchdog, UI timeouts and boundaries, `/recovery` safe mode, soft resets, rollback |
| [security.md](security.md) | Threat model, defaults and gaps |
| [assurance/README.md](assurance/README.md) | Assurance claims (build, OS, security, updates, network, real time, robustness), checks and status |
| [enrollment.md](enrollment.md) | Pairing a new device: state machine, key handling, recovery |

## Console and players

| Document | What it covers |
|---|---|
| [console.md](console.md) | Trillium Console and Trillium Synth |
| [player-fixes-pl32.md](player-fixes-pl32.md) | Shared players (Music, Radio, Spoken, Listen): one speaker and level model, station health with "Won't play here", takes of what is playing |
| [scenes-presets.md](scenes-presets.md) | Scenes as listening presets (design only, for review) |
| [music.md](music.md) | Music library and player (v1) |
| [spoken-player.md](spoken-player.md) | Spoken player (console app, alpha) |
| [spoken-player-ux.md](spoken-player-ux.md) | Spoken player usability research and design |
| [spoken-shared-model.md](spoken-shared-model.md) | Spoken shared model |
| [mac-console-requirements.md](mac-console-requirements.md) | Requirements for a native Mac console |
| [console-test-plan.md](console-test-plan.md) | Console test plan |
| [app-manager.md](app-manager.md) | Adding and removing apps from the console |

## Audio, MIDI and devices

| Document | What it covers |
|---|---|
| [midi-router.md](midi-router.md) | MIDI router and sound engines |
| [bluetooth-midi.md](bluetooth-midi.md) | Bluetooth LE MIDI |
| [devices.md](devices.md) | Devices and the audio input strip |
| [usb-hotplug.md](usb-hotplug.md) | Plugging in USB audio and MIDI devices |
| [airplay.md](airplay.md) | AirPlay 2 receiver and sender |
- [audio-supervision.md](./audio-supervision.md): who supervises each audio service, AirPlay session states and automatic recovery
| [network-audio.md](network-audio.md) | AES67 streams, hub buses and the unit profile |
| [eq.md](eq.md) | Output chain (per-speaker EQ, delay, trim) and speaker measurement |
| [latency.md](latency.md) | Gesture-to-sound latency |
| [trillium-zero.md](trillium-zero.md) | Trillium Zero on Trillium Base |
| [zero-mapping.md](zero-mapping.md) | Trillium Zero mapping |
| [firmware.md](firmware.md) | Board firmware |

## System, storage and updates

| Document | What it covers |
|---|---|
| [../AGENTS.md](../AGENTS.md) | Instructions for coding agents: approvals, where to build, running units, conventions |
| [../INSTALL.md](../INSTALL.md) | **Install Trillium Base**: five steps from download to the console |
| [../BUILD.md](../BUILD.md) | Rebuilding from a blank card |
| [first-run.md](first-run.md) | First boot to first sound |
| [image.md](image.md) | SD card image recipe |
| [hardware.md](hardware.md) | Hardware and bill of materials: base and NVMe configurations, parts, stack, one image with hardware detection |
| [install-and-first-boot.md](install-and-first-boot.md) | Install and first boot: image, SD card, first start, optional NVMe (`tbase-nvme`), verification, rollback |
| [test/nvme-bench-bringup.md](test/nvme-bench-bringup.md) | Bring-up test plan for the headless NVMe bench (configuration C) |
| [sd-lifecycle.md](sd-lifecycle.md) | SD card lifecycle: wear reduction, SD as rescue medium, health checks, backups, replacement |
| [discovery.md](discovery.md) | mDNS records, audit, failure modes and fallbacks |
| [library.md](library.md) | Library sources, tiers, roots and manifests |
| [storage.md](storage.md) | Drives |
| [drivetest.md](drivetest.md) | Drive tests with human prompts (unplug, failed check, repair, file systems) |
| [updates.md](updates.md) | Application updates |
| [release-notes.md](release-notes.md) | Release notes |
| [network-tools.md](network-tools.md) | Network tools (owner's network only) |
| [proposals/egress-allowlist.md](proposals/egress-allowlist.md) | Proposed egress allowlist (not applied) |
| [../CHANGELOG.md](../CHANGELOG.md) | Changelog |

## Reports

| Document | What it covers |
|---|---|
| [reports/plan-latency-milan.md](reports/plan-latency-milan.md) | Plan, low-latency status and Milan-AVB |
| [reports/kernel-trial-1-postmortem.md](reports/kernel-trial-1-postmortem.md) | Trillium RT kernel trial 1 (2026-12-08): post-mortem of a boot hang |
| [reports/eq-room-correction.md](reports/eq-room-correction.md) | Parametric EQ, room correction and audio processing (PL-35) |
| [reports/storage-layout-plan.md](reports/storage-layout-plan.md) | Storage layout plan (2026-12-08): root space, NVMe target layout, ZPOD match, migration stages |
