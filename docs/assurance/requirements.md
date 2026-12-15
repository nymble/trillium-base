<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-requirements
description: Use when you need the numbered, testable security requirements for Trillium Base, the target level for a deployment configuration, or the status of a requirement and what closes it.
---

# Security requirements and configuration matrix

## Purpose

Turn the goal (a highly secure system that works on a hostile network, with tamper resilience
later) into numbered, testable requirements with a target level per deployment configuration.
Threats: [threat-model.md](threat-model.md). Fetches: [internet-fetch-inventory.md](internet-fetch-inventory.md).

## Configuration matrix

One build must support all of these configurations, selected by settings and image profile,
not by separate code. Wi-Fi-enabled units are C2 unless the owner has isolated them.

| Config | Name | Network | Attacker | Notes |
| --- | --- | --- | --- | --- |
| C0 | Lab and development | Trusted LAN, Ethernet | None assumed on the LAN | Developer SSH, passwordless sudo and the development signing key are acceptable (owner decision, 8 Dec 2026) |
| C1 | Home | Untrusted home LAN (guests, IoT), Ethernet | Passive and opportunistic active | Wi-Fi off; the default shipped profile |
| C2 | Hostile network | Wi-Fi, public or shared Ethernet | Active attacker on the segment ([threat model](threat-model.md)) | The design baseline; all C2 "M" must be met before a unit is called suitable |
| C3 | Offline or air-gapped | No internet; local audio network at most | Local only | Updates, calibration, firmware and samples arrive by local media |
| C4 | Tamper-resilient hardware | Any of the above | Physical access | Later phase; see [tamper-resilience.md](tamper-resilience.md) |

Levels: **M** must, **S** should, **-** not required in that configuration. Status is today's
state against the **M or S target of the strictest configuration that applies**: *met* means
the repository evidences it, *partial* means some of it, *planned* means decided or proposed.
"Closes via" names the PR that did, or the gap ID (S, R from [security.md](../security.md) and
[robustness.md](../robustness.md); H1 to H8 from [README.md](README.md#top-gaps-hostile-baseline)).

**Remediation rule:** a fix is a repeatable Rust routine in the codebase (a typed setting, a
`trillium-base` subcommand, a unit test or a build check) that can be run again and fails when
the control is removed. Shell one-offs on a unit are not remediation.

## Summary

| Configuration | Must-have (M) | met | partial | planned |
| --- | --: | --: | --: | --: |
| C0 Lab | 14 | 12 | 2 | 0 |
| C1 Home | 44 | 12 | 15 | 17 |
| C2 Hostile | 59 | 12 | 19 | 28 |
| C3 Offline | 50 | 12 | 17 | 21 |
| C4 Tamper | 65 | 12 | 20 | 33 |

Counts per configuration are the "M" requirements and their status. Totals: 66 requirements,
12 met, 20 partial, 34 planned.

## Requirements

### Network and transport

| ID | Requirement | C0 | C1 | C2 | C3 | C4 | Status | Closes via |
| --- | --- | :-: | :-: | :-: | :-: | :-: | --- | --- |
| N1 | Console served over TLS with a device certificate pinned by device id (carried in the pairing QR); plain HTTP only on loopback | S | M | M | M | M | planned | Gap S1 (H1): Rust TLS listener and pinning in `tbased`, `tbasectl` |
| N2 | Bearer token never appears in a URL or a log; WebSocket authenticates by subprotocol or first message | S | M | M | M | M | planned | Gap S1 (H1) |
| N3 | Pairing redeem and token release happen only over TLS; code entropy of 40 bits or more | S | M | M | M | M | partial | Code strength and lockout met (PR #19); TLS planned (H1) |
| N4 | Host and Origin guard on state-changing and WebSocket requests | M | M | M | M | M | met | `security.rs` and tests (PR #11 baseline) |
| N5 | Clients authenticate a unit by pinned key or certificate, never by its mDNS name | S | M | M | M | M | planned | Gap H2: pin on first pair in `tbasectl` and the Mac app |
| N6 | Optional services (AirPlay receiver, BLE MIDI, VNC, AES67) are off until the owner enables each; AirPlay needs a password or PIN when on | S | M | M | M | M | partial | Image: AirPlay not installed, Bluetooth off. Lab unit: AirPlay on at boot. Gap S2 |
| N7 | Host firewall default-deny inbound except enabled services and LAN scope; product ships the exact port list and a tested rule set for home IT to adopt | - | S | M | S | M | planned | Gap S11 (IT Department owns the network policy) |
| N8 | mDNS announces the minimum (no device id or version in TXT); discovery results are never used to authenticate | - | S | M | S | M | planned | Gap H2: Rust discovery change |
| N9 | AES67, PTP and SAP confined to a designated interface; streams accepted only from an allow-list; PTP domain pinned; off by default | - | S | M | S | M | planned | Gap H6: review `tbase-aes67.service`, `tbase-ptp4l@.service` |
| N10 | AirPlay sender transmits only to speakers the owner chose; identity is shown and re-confirmed if it changes | S | S | M | S | M | planned | Gap H6 |
| N11 | Wi-Fi radio off by default; if enabled: WPA2 or WPA3 only, no open networks, no auto-join of unknown SSIDs, interface treated as C2, regulatory country set | S | M | M | - | M | planned | Gap H8: Rust Wi-Fi settings and first-start step ([first-run](../first-run.md) F2) |
| N12 | No security decision depends on DNS, DHCP or ARP answers; TLS and signatures authenticate remote parties | - | S | M | S | M | partial | Updates, calibration, directory use HTTPS; plain-HTTP art and streams by design (F2, F3) |
| N13 | Expiries use the monotonic clock; wall-clock sanity bounds; authenticated or manual time in C2 and C3 | - | S | M | M | M | planned | Gap H5, R6: Rust time source setting (NTS or local server) |

### Identity and access

| ID | Requirement | C0 | C1 | C2 | C3 | C4 | Status | Closes via |
| --- | --- | :-: | :-: | :-: | :-: | :-: | --- | --- |
| A1 | Console token is 192-bit random and compared in constant time | M | M | M | M | M | met | Baseline; `security.md` |
| A2 | Pairing codes are single use, expire in 5 minutes, and lock out per source address with a global backstop | M | M | M | M | M | met | PR #19 (`enroll.rs`); closes S13 |
| A3 | Per-device tokens, listed and revocable in Settings, with idle expiry | - | M | M | M | M | planned | Gap S7 |
| A4 | Token and pairing files are mode 0600 in a 0700 directory, wiped from memory, never logged | M | M | M | M | M | met | [enrollment.md](../enrollment.md) |
| A5 | SSH is public-key only; no password logins | M | M | M | M | M | met | `image/config/trillium-base.yaml` |
| A6 | No blanket passwordless sudo outside C0; root helpers allowed by exact path only | - | M | M | M | M | partial | Helpers use narrow sudoers files; the image still sets `nopasswd` for `lab`. Gap S3 (H3) |
| A7 | Root helpers (`tbase-library-helper`, `tbase-storage-helper`) validate every argument against allow-lists, with tests and fuzzing | S | M | M | M | M | planned | Gap H3: review and Rust-side argument types |
| A8 | Console has a Content-Security-Policy and reviewed output escaping | S | M | M | M | M | planned | Gap S6 |
| A9 | BLE MIDI pairing uses numeric comparison, bonds can be listed and removed, window of 5 minutes or less | S | M | M | M | M | planned | Gap S5 |
| A10 | Settings that take paths (recording location) accept only allow-listed roots | S | M | M | M | M | planned | Gap S4 |

### Platform

| ID | Requirement | C0 | C1 | C2 | C3 | C4 | Status | Closes via |
| --- | --- | :-: | :-: | :-: | :-: | :-: | --- | --- |
| P1 | `tbased` and its helpers run sandboxed: NoNewPrivileges, ProtectSystem, PrivateTmp, RestrictAddressFamilies | - | S | M | M | M | planned | Gap S3 (H3) |
| P2 | A hung daemon is restarted by a watchdog and a recovery mode exists | M | M | M | M | M | met | PR #18 (`Type=notify`, `WatchdogSec=30s`, `/recovery`) |
| P3 | The image holds only needed packages (no `flashrom`, `binutils`, `net-tools`, `stress-ng`, `nano`; `curl` and `udisks2` justified) | - | S | M | S | M | planned | Gap S14; `udisks2` and `curl` are in the image layer |
| P4 | OS security updates applied automatically, or the image rebuilt monthly and on any Critical | - | M | M | S | M | planned | Gap S3b (IT Department) |
| P5 | Logs are persistent and bounded | M | M | M | M | M | met | `etc/journald-persistent.conf` |
| P6 | Safe audio defaults hold whatever the caller: master -18 dB default, fade-in, limiter | M | M | M | M | M | met | [robustness.md](../robustness.md) |
| P7 | Security events (pairing, lockout, update, firmware write) are logged without secrets and can be exported | - | S | M | S | M | partial | Pairing events logged (PR #19); others to audit |

### Updates and supply chain

| ID | Requirement | C0 | C1 | C2 | C3 | C4 | Status | Closes via |
| --- | --- | :-: | :-: | :-: | :-: | :-: | --- | --- |
| U1 | Application updates are verified (minisign, size, sha256) over HTTPS; downgrades refused; automatic rollback | M | M | M | M | M | met | `update.rs`, `update_cli.rs` |
| U2 | Production signing key is strong, passphrase-protected and offline; root rotated so no field unit trusts the development key | - | M | M | M | M | planned | Scheduled pre-launch ([updates.md](../updates.md#signing-keys)) |
| U3 | Signed manifests carry a sequence or expiry; clients reject stale ones and report a withheld channel | - | S | M | M | M | planned | Gap H4: Rust manifest field and client check |
| U4 | Image releases are signed and the signature is verified before flashing | - | M | M | M | M | planned | Gap S8 |
| U5 | Firmware images are checked against hashes in a signed manifest as well as the UF2 rules | S | S | M | M | M | partial | UF2 rules, backup and typed confirmation exist; no signature (H4) |
| U6 | All builds use the lock file (`--locked`) in a digest-pinned container; no release build on a unit | S | M | M | M | M | partial | Container pinned (PR #23); its `build.sh` lacks `--locked`; on-unit rustup path remains |
| U7 | CI enforces dependency policy, REUSE, tests, SBOM and secret scanning; `main` is protected | S | M | M | M | M | planned | Gap S10 (H7): Rust `xtask` plus a workflow |
| U8 | Every release has an SBOM and vulnerability scan; High and Critical fixed or waived with an expiry | - | M | M | M | M | partial | `sbom/` exists; scans dated 2026-11-24 and 25; no image SBOM for 0.4.0 |
| U9 | Third-party sources pinned by commit hash and verified; no unpinned `git pull` | S | M | M | M | M | partial | ZPOD and VCSL pinned; shairport-sync, nqptp, Cabbage by tag; AKWF unpinned |
| U10 | Reproducible builds: two independent builds of a tag give identical binaries | - | S | M | M | M | planned | Gap H7 |
| U11 | Commits on `main` are signed by allowed identities; agent identities are distinct; release tags are signed | - | M | M | M | M | planned | Gap H7 |
| U12 | Release publishing needs owner approval and a signing host that no agent session can reach | S | M | M | M | M | partial | `release.sh` needs approval; key is on the release machine, unencrypted |

### Fetch and offline

| ID | Requirement | C0 | C1 | C2 | C3 | C4 | Status | Closes via |
| --- | --- | :-: | :-: | :-: | :-: | :-: | --- | --- |
| F1 | Every internet call from the product goes through the audited policy path with a switch and offline mode; a test fails the build otherwise | M | M | M | M | M | partial | Met for `tbased` (`net.rs`); apt, NTP, scripts and MPD streams are outside |
| F2 | Every fetch is HTTPS-only (TLS 1.2+, https redirects) except media streams and cover art | S | M | M | M | M | partial | Updates and calibration comply; firmware check and download lack `--proto` |
| F3 | Every downloaded artifact is verified by signature or pinned hash; unverifiable inputs are size-capped, parsed defensively and shown to the owner | S | M | M | M | M | partial | Updates, samples, demo music verified; firmware, directory, art not |
| F4 | Every download has a size and time limit | S | M | M | M | M | partial | Firmware download has no size cap (H4) |
| F5 | Remote-supplied URLs cannot reach private, link-local or loopback hosts except stations the owner added | - | M | M | M | M | partial | Art guarded in `radio.rs`; stream and probe paths to review |
| F6 | Full function offline: update, calibration, firmware and samples can be imported from local media with the same verification | S | S | S | M | M | partial | Calibration import and a local update source exist; others by script |
| F7 | No network feature fetches before the owner answers the first-start question | M | M | M | M | M | met | PR #8 ([first-run](../first-run.md)) |
| F8 | Time and package sources are listed and configurable (disable, local mirror or server) from the console or setup file | - | S | M | M | M | planned | Gap H5: Rust settings |

### Untrusted content and devices

| ID | Requirement | C0 | C1 | C2 | C3 | C4 | Status | Closes via |
| --- | --- | :-: | :-: | :-: | :-: | :-: | --- | --- |
| D1 | Media, soundfonts, samples, images and tag text are untrusted: size limits, text filtered, decoders in a sandboxed or memory-safe process | S | S | M | S | M | partial | Text filtered (PR #6); C decoders run unsandboxed as `lab` (H8) |
| D2 | Removable drives mount `nosuid,nodev,noexec`, read-only on fault | M | M | M | M | M | met | `tbase-storage-helper`, [storage.md](../storage.md) |
| D3 | Unknown USB classes (keyboard, network, storage) do not bind outside an allow-list | - | S | M | M | M | planned | Gap H8: Rust-managed USB policy |

### AI and agents

| ID | Requirement | C0 | C1 | C2 | C3 | C4 | Status | Closes via |
| --- | --- | :-: | :-: | :-: | :-: | :-: | --- | --- |
| G1 | The product calls no AI or LLM service; a test enforces it | M | M | M | M | M | met | `net::tests::no_other_way_out` |
| G2 | Agents hold task-scoped, revocable access; none holds a unit token, SSH key or the signing key outside an approved task | S | M | M | M | M | planned | Gap H7 (process; owner decides what becomes tooling) |
| G3 | Agent changes reach `main` only by reviewed pull request with required checks; direct pushes blocked | S | M | M | M | M | partial | PR practice in place; branch unprotected, no CI |
| G4 | Sessions that read untrusted text (issues, web, logs, station data) hold no write, deploy or release credential | - | M | M | M | M | planned | Gap H7 |
| G5 | New dependencies are verified (exists, intended project, age, maintainer) and recorded in the SBOM | S | M | M | M | M | planned | Gap H7 |
| G6 | Irreversible or external actions need explicit owner approval and leave a record | M | M | M | M | M | partial | Typed firmware confirmation, release approval; not enforced for every action |
| G7 | Machine-speed defence: lockouts, no default secrets, secret scanning, monthly rebuild, out-of-band Critical path | - | M | M | M | M | partial | Lockouts and no default secrets met; scanning and rebuild cadence planned |

### Tamper resilience (later)

| ID | Requirement | C0 | C1 | C2 | C3 | C4 | Status | Closes via |
| --- | --- | :-: | :-: | :-: | :-: | :-: | --- | --- |
| T1 | Signed boot chain: firmware, kernel, initramfs, root | - | - | - | - | M | planned | [tamper-resilience.md](tamper-resilience.md) phases 1 and 2 |
| T2 | Encrypted `/data` with a device-sealed key | - | - | - | - | M | planned | Phase 3 |
| T3 | Device keys sealed to the device, not copyable from the SD card | - | - | - | - | M | planned | Phase 3 |
| T4 | Physical port lockdown: no removable boot, no debug UART or serial console, no USB gadget, USB class allow-list, SSH off by default | - | - | - | - | M | planned | Phase 4 |
| T5 | Anti-rollback counters for kernel and image | - | - | - | - | M | planned | Phase 2 |
| T6 | Tamper evidence and optional attestation | - | - | - | - | S | planned | Phase 5 |

## Procedure

1. Pick the deployment configuration (C0 to C4).
2. List its "M" rows; each must be `met` before release, each "S" row is reviewed.
3. For a `met` row, rerun the check named in the area file; for others, follow the "Closes via" entry.
4. Change a status only with evidence in the PR (a test, a code path or a measurement).

## Pass criteria

A configuration passes when every "M" requirement for it is `met` and every "S" has a recorded decision. No configuration passes today; C0 is closest (12 of 14 "M" rows met; F1 and G6 are partial).

## Evidence

Area files in this folder, [docs/security.md](../security.md), [docs/robustness.md](../robustness.md), and the code paths named in each row.

## Known gaps / planned

C1 has 32 "M" rows not yet met and C2 has 47. The largest groups are transport security (N1 to N5), root exposure (A6, A7, P1), update freshness and signing (U2 to U5), repository and agent governance (U7, U11, G2 to G5), and untrusted content (D1, D3).
