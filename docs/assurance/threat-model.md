<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-threat-model
description: Use when reviewing or changing anything that crosses a trust boundary of a Trillium Base unit, when assessing a hostile LAN or Wi-Fi deployment, or when asking which attacker a control is for.
---

# Threat model (hostile-network baseline)

## Purpose

The target is a highly secure, deployable system that works on a hostile network and later
resists tampering. This model assumes the worst network first; [security.md](../security.md)
(trusted-LAN review) stays as the detailed exposure table. Requirements are in
[requirements.md](requirements.md), fetches in [internet-fetch-inventory.md](internet-fetch-inventory.md),
supply-chain and AI adversaries in [supply-chain-and-ai.md](supply-chain-and-ai.md).

## Baseline assumptions

1. The network is controlled by the attacker: active, on the same segment, able to spoof ARP/ND, DHCP, DNS, mDNS, NTP and AirPlay/RAOP, run a rogue or evil-twin access point, MITM plain HTTP, replay and drop traffic.
2. Wi-Fi is currently disabled in software on the lab unit (owner statement; nothing in the repository enforces it). Configurations with Wi-Fi are modelled as hostile (C2 in the [matrix](requirements.md#configuration-matrix)).
3. The attacker has no physical access in C0 to C3. In C4 (later) they do.
4. Network, firewall and VLAN policy belong to home IT, not the product. The product must stay secure when that policy is absent, and must document what it needs from it.
5. Remediation is a repeatable Rust routine in the codebase (a `trillium-base` subcommand, a test, or a build check), never a shell one-off on a unit.

## Assets

| ID | Asset | Why it matters |
| --- | --- | --- |
| AS1 | Console token and pairing code | Whoever holds it controls sound, routing, settings, recording, the SSH switch |
| AS2 | Shell as `lab` (root via sudo) | Full device takeover |
| AS3 | Update and firmware trust (signing key, installed binaries, board firmware) | Persistent compromise of every unit |
| AS4 | DAC and headphone output | A loud or hostile signal is a safety issue |
| AS5 | Owner data: recordings, scenes, library index, calibration | Privacy and work |
| AS6 | Unit clock | Expiries, certificates and freshness depend on it |
| AS7 | Build, release and signing pipeline | Supply-chain root |
| AS8 | Connected devices: Trillium Zero, USB drives, speakers, other units | Pivot targets |

## Trust boundaries

| ID | Boundary | Crossing today |
| --- | --- | --- |
| TB1 | LAN/Wi-Fi to unit | Plain HTTP on 8410, SSH 22, mDNS 5353, AirPlay 7000 and PTP 319/320 (lab unit), AES67/SAP multicast |
| TB2 | Unit to internet | `net.rs` curl calls, apt, NTP; see the fetch inventory |
| TB3 | Browser or app to console | Bearer token, Host/Origin guard, no TLS, no CSP |
| TB4 | `tbased` (user `lab`) to root | `sudo` (`NOPASSWD: ALL` on the reference build; narrow rules for the library and storage helpers) |
| TB5 | Removable media and USB devices to unit | Drive mounts (`nosuid,nodev,noexec`), MIDI/serial, firmware UF2 |
| TB6 | Untrusted content to parsers | Station metadata, tags, art, soundfonts, samples, calibration files |
| TB7 | Developer or agent to repository and release | PRs from the maintainer's GitHub account, release machine key, container build |

## Adversaries

| ID | Adversary | Capability |
| --- | --- | --- |
| ADV1 | Passive observer on the segment | Sniffs HTTP, mDNS, AirPlay setup |
| ADV2 | Active LAN or Wi-Fi attacker | Spoofs ARP/ND, DHCP, DNS, mDNS, NTP, RAOP; rogue AP and evil twin; MITM; replay; flood |
| ADV3 | Malicious web page in an owner's browser | Cross-origin requests to `tbase-xxxx.local` |
| ADV4 | Malicious upstream content | Station, soundfont, sample, tag, calibration or art file; hostile drive or USB device |
| ADV5 | Supply-chain attacker | Crate, package, source tarball, container image, CI or release host |
| ADV6 | Hostile AI tooling (external) | Automated recon and exploit, fabricated or squatted dependency names, AI-written malicious content |
| ADV7 | Our own agents, compromised or misled | Prompt injection, over-broad credentials, unreviewed changes |
| ADV8 | Physical attacker (C4 only) | SD card theft, port access, boot media |

## Attack paths on a hostile network (C2)

STRIDE: S spoofing, T tampering, R repudiation, I information disclosure, D denial of service, E elevation.

| ID | Adversary | Path | STRIDE | Today | Requirements |
| --- | --- | --- | --- | --- | --- |
| AP1 | ADV1, ADV2 | Sniff the bearer token; the WebSocket also carries it in the URL | I, E | Open: plain HTTP | N1, N2 |
| AP2 | ADV2 | Intercept `pair/redeem`: the one-time code is accepted and the token is returned in clear | I, E | Open: single use does not help against a MITM | N1, N3 |
| AP3 | ADV2 | Spoof `tbase-xxxx.local` (mDNS or DNS): CLI and apps send `Authorization: Bearer` to `http://<name>.local` | S, I | Open: no pinned identity | N5, N8 |
| AP4 | ADV2 | Rewrite console HTML or JS in flight, then steal or abuse the session | T, E | Open: no TLS, no CSP | N1, A8 |
| AP5 | ADV2 | Impersonate an AirPlay speaker to the unit's sender, or a source to the receiver (no password) | S, T | Open on lab unit | N6, N10 |
| AP6 | ADV2 | Inject or replay AES67/SAP streams; become PTP grandmaster; flood multicast | T, D | Unverified: no source allow-list documented | N9 |
| AP7 | ADV2 | Shift the clock with spoofed NTP; stretch pairing and token expiries; defeat freshness | T, E | Open: unauthenticated timesyncd; expiry on wall clock | N13, U3 |
| AP8 | ADV2 | Rogue DHCP/DNS steer fetches to attacker hosts (plain-HTTP art, streams, apt over HTTP) | T, I | Partial: updates, calibration and directory use HTTPS | N12, F2, F3 |
| AP9 | ADV2 | Withhold or replay old signed manifests (freeze/rollback) | T, D | Partial: downgrade refused, no freshness | U3 |
| AP10 | ADV2 | Rogue AP or evil twin when Wi-Fi is enabled; auto-join unknown SSID; open network | S, I | Planned: no Wi-Fi profile exists | N11 |
| AP11 | ADV2 | Brute-force or lock out pairing from many addresses | E, D | Strong: per-source lockout (PR #19) | A2 |
| AP12 | ADV3 | Cross-origin request or DNS rebinding to the console | E | Met: Host/Origin guard (`security.rs`) | N4 |
| AP13 | ADV4 | Hostile soundfont, sample, audio file or image reaches a C decoder (FluidSynth, MPD libraries) running as `lab` | T, E, D | Open: unsandboxed | D1, P1 |
| AP14 | ADV4 | Station URL or art URL aims the unit at LAN hosts (SSRF) | I | Partial: art refuses private addresses; streams not reviewed | F5 |
| AP15 | ADV4 | Tampered calibration file shapes the EQ curve | T | Partial: format and serial check, owner review step | F3 |
| AP16 | ADV4 | Hostile USB device (keyboard, network, storage) or file system | E | Open on image: `udisks2` installed; helper mounts are `noexec` | D2, D3 |
| AP17 | ADV2 | Web-process bug becomes root (`NOPASSWD: ALL`, unsandboxed `tbased`, root helpers) | E | Open | A6, A7, P1 |
| AP18 | ADV5 | Malicious crate, package, source tag or container layer | T, E | Partial: locked crates, digest-pinned container, tags not hashes | U6 to U10 |
| AP19 | ADV5, ADV7 | Release signed with a development key stored unencrypted on a build host | S, T | Open until the pre-launch key change | U2, U12 |
| AP20 | ADV6, ADV7 | Prompt injection through issues, web pages, logs or station text; agent with write or deploy rights acts on it | T, E | Open (process) | G2 to G6 |
| AP21 | ADV6 | Fabricated or typosquatted dependency suggested by an AI tool | T | Open (process) | G5 |
| AP22 | ADV6 | Automated scanning, credential stuffing and exploit chaining at machine speed | E, D | Partial: lockouts, no default secrets | A2, G7 |
| AP23 | ADV8 | Read SD card, change boot, use debug ports | all | Out of scope until C4 | T1 to T6 |

## STRIDE coverage by component

| Component | Main residual risk on a hostile network |
| --- | --- |
| Console (8410) | S/I/T: no TLS, name-based trust, no CSP (AP1 to AP4) |
| Pairing | I: the redeem response is the token (AP2) |
| SSH (22) | Strong (key-only); exposed to scanning; second key and forwarding limits are IT items |
| Discovery (mDNS) | S: announces name, product, version and device id; trusted by clients (AP3) |
| AirPlay receiver and sender | S/T: no password; sender trusts speaker identity (AP5) |
| AES67, PTP, SAP | T/D: protocols are unauthenticated; scope is not enforced by the product (AP6) |
| Update client | Strong verification; freshness and key strength open (AP9, AP19) |
| Firmware writer | Backup, allow-list and typed confirmation; the image itself is unsigned (AP18) |
| Fetchers | Mostly HTTPS and capped; plain-HTTP art and streams by design (AP8, AP14) |
| Time | T: unauthenticated NTP (AP7) |
| Root helpers | E: argument handling not yet reviewed (AP17) |
| Build and release | E/T: unprotected `main`, no CI, development key (AP19, AP20) |

## Procedure

1. For any change that touches a boundary, name the attack path (AP) it affects and the requirement (see [requirements.md](requirements.md)) it satisfies or weakens, in the PR description.
2. Re-run the checks in the area files; do not change the network or the unit to do so.
3. New fixes ship as Rust: a typed routine, a test that fails when the control is removed, and a line in `trillium-base` self-check output.

## Pass criteria

Every AP has at least one requirement, and every requirement at the target level for the deployed configuration is `met`. For C2, all `M` requirements in the matrix are `met` before a unit is described as suitable for a hostile network.

## Evidence

[docs/security.md](../security.md), [docs/NETWORK.md](../NETWORK.md), [docs/enrollment.md](../enrollment.md), [docs/console-resilience.md](../console-resilience.md), [docs/network-audio.md](../network-audio.md), `rust/crates/tbased/src/security.rs`, `rust/crates/tbased/src/enroll.rs`.

## Known gaps / planned

- AP1 to AP4, AP7, AP17 and AP19 are open and set the severity ranking in [README.md](README.md#top-gaps-hostile-baseline).
- The model has not been validated against a live hostile-network test; planned as a Rust test harness against a loopback attacker, not an exercise on the home network.
- AES67/PTP/SAP exposure and the root helpers have not been reviewed in depth (marked "unverified" above).
