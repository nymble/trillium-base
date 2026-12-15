<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-index
description: Use when asked what Trillium Base (Raspberry Pi 5) assures about its build, OS, security, updates, network exposure, real-time performance or robustness, or when starting a security or quality review.
---

# Assurance index

What Trillium Base promises, how each promise is checked, and where the evidence is. Each area
file is written as a skill: purpose, numbered claims, a verification procedure, pass criteria,
evidence paths and gaps. The longer reviews stay where they are and are linked, not copied:
[security](../security.md), [robustness](../robustness.md), [network use](../NETWORK.md),
[latency](../latency.md), [updates](../updates.md), [firmware](../firmware.md).

Status: **met** = the repository or a recorded measurement shows it; **partial** = true in part,
only on the lab unit, or missing a piece; **planned** = decided or proposed, not yet in place.

**Target (owner, December 2026):** a highly secure, deployable system that works on a hostile
network, with tamper resilience later. The baseline is therefore an active attacker on the LAN or
Wi-Fi, not a trusted LAN. The first set of claims (PR #11) is kept below and re-scored against
that baseline. Fixes are repeatable Rust routines in the codebase, not shell one-offs.

## Areas

| File | Covers |
| --- | --- |
| [build-and-supply-chain.md](build-and-supply-chain.md) | Image recipe, pinned inputs, SBOMs and vulnerability scans, licensing, reproducibility limits |
| [os-hardening.md](os-hardening.md) | SSH, Bluetooth, VNC, journald, RT limits, sudo, unneeded services, Wi-Fi |
| [update-integrity.md](update-integrity.md) | Signed application updates, signing keys, board firmware writes, release publishing |
| [network-exposure.md](network-exposure.md) | Listening ports, console token, AirPlay, AES67/PTP, mDNS, outbound calls, first-start approvals |
| [performance-realtime.md](performance-realtime.md) | Trillium RT kernel, CPU 3 isolation, measured latency and xruns |
| [robustness-and-ops.md](robustness-and-ops.md) | Restart and watchdog, atomic writes, deploy rollback, drive tests, backups |
| [threat-model.md](threat-model.md) | Assets, trust boundaries, adversaries, STRIDE attack paths for a hostile LAN and Wi-Fi |
| [internet-fetch-inventory.md](internet-fetch-inventory.md) | Every fetch from the internet: endpoint, transport, integrity, pinning, off switch |
| [supply-chain-and-ai.md](supply-chain-and-ai.md) | Third-party code, media and build infrastructure; our own and others' AI as adversaries |
| [requirements.md](requirements.md) | 66 numbered requirements, configuration matrix (C0 to C4), status and what closes each |
| [tamper-resilience.md](tamper-resilience.md) | Secure boot, encrypted data, sealed keys, port lockdown (roadmap only) |

## Claims, re-scored against the hostile baseline

"Trusted LAN" is the status in PR #11; "Hostile" is the status now. Requirement IDs are in [requirements.md](requirements.md).

| # | Claim | Trusted LAN | Hostile | Why | Requirement |
| --- | --- | --- | --- | --- | --- |
| 1 | Rust build inputs are locked (crates and the ZPOD commit pinned) | met | **partial** | The container build (`build/linux-arm64/build.sh`) does not pass `--locked`; no CI | U6 |
| 2 | The image tool is pinned; every image ships with a SHA-256 | met | **partial** | The checksum proves integrity, not origin; images unsigned | U4 |
| 3 | Rust dependencies have no known vulnerabilities | partial | **partial** | Scan dated 2026-11-24; crates changed since; no scan in CI | U7, U8 |
| 4 | The published image has no Critical Debian finding with a fix in the archive | partial | **partial** | Scan of 0.3.0-beta.1 dated 2026-11-25; no image SBOM for 0.4.0 | U8 |
| 5 | Every file has a licence recorded (REUSE) | partial | **partial** | `reuse lint` not run or enforced | U7 |
| 6 | SSH is public-key only; the service account has no password | met | **met** | Holds on a hostile network; scanning exposure stays | A5 |
| 7 | Bluetooth is off at boot in the image | met | **met** | Unchanged | N6 |
| 8 | VNC is reachable only through an SSH tunnel | met | **met** | Loopback bind; not in the image | N6 |
| 9 | Logs persist across reboots and are capped | met | **met** | No remote or tamper-evident log (T6) | P5 |
| 10 | The service account cannot become root without limit | planned | **planned** | Image still sets passwordless sudo; root helpers unreviewed | A6, A7, P1 |
| 11 | Wi-Fi radio is off unless the owner sets it up | planned | **planned** | Off on the lab unit by owner statement; no repo control or Wi-Fi profile | N11 |
| 12 | An update is installed only after its manifest signature and file hashes pass | met | **met** | Strong flow; key strength and freshness are separate (14, U2, U3) | U1 |
| 13 | Releases are signed with a strong offline production key | planned | **planned** | Scheduled pre-launch | U2 |
| 14 | Only the latest pre-release is published | met | **partial** | Two pre-releases are listed: app `v0.4.0-beta.4` and image `v0.3.0-beta.1` | U12 |
| 15 | A board firmware write needs an allow-listed board, a valid image, a backup and typed confirmation | partial | **partial** | Image downloaded without signature, `--proto` or size cap | U5, F2, F4 |
| 16 | The console refuses foreign `Host` and `Origin` requests | met | **partial** | Stops browser-borne attacks; a network attacker on plain HTTP bypasses it | N4, N1 |
| 17 | The console token is protected in transit (TLS) | planned | **planned** | Highest-severity hostile-network gap (H1) | N1, N2, N3 |
| 18 | Internet features are approved one by one on first start; offline mode stops them | met | **partial** | Policy covers `tbased` only; apt, NTP, scripts and MPD streams are outside; calibration and update checks have no separate switch | F1, F7 |
| 19 | The Trillium RT kernel keeps the DAC ring at 64 frames or more and adds no xruns in a measurement run | partial | **partial** | Not measured under hostile traffic (multicast or request floods) | none (performance, see [performance-realtime](performance-realtime.md)) |
| 20 | MIDI to synth stays near 2 ms (mean) | partial | **partial** | Five strikes in one run; same caveat | none (performance, see [performance-realtime](performance-realtime.md)) |
| 21 | No xrun burst after boot | planned | **planned** | Open since November | none (performance, see [performance-realtime](performance-realtime.md)) |
| 22 | A bad console deploy is rolled back to the `.prev` binary if port 8410 does not answer 200 within 10 s | met | **met** | Unchanged; PR #18 adds a watchdog and `/recovery` | P2 |
| 23 | Settings survive a power cut (atomic writes) | met | **met** | Unchanged | P5 |
| 24 | Drive handling survives unplug, damage and repair | planned | **planned** | Guided tests scheduled; mounts are `noexec` | D2 |

Counts, trusted LAN: 12 met, 6 partial, 6 planned. **Hostile baseline: 7 met, 11 partial, 6 planned.**
Five claims moved from met to partial (1, 2, 14, 16, 18); none improved.

## Top gaps (hostile baseline)

Ranked by severity on a hostile network. IDs H1 to H8 are new; S and R IDs are in [security.md](../security.md) and [robustness.md](../robustness.md).

| # | Severity | Gap | Closes via |
| --- | --- | --- | --- |
| H1 | Critical | Console, WebSocket and pairing redeem are plain HTTP: token and pairing result can be sniffed or altered (S1) | Rust TLS listener, pinned certificate, token out of URLs (N1 to N3) |
| H2 | Critical | Clients trust the mDNS name: a spoofed `tbase-xxxx.local` receives the bearer token; mDNS reveals the device id and version | Pin the unit key at first pair in `tbasectl` and the Mac app; trim mDNS (N5, N8) |
| H3 | High | Web process is root-equivalent: passwordless sudo in the image, unsandboxed `tbased`, root helpers not reviewed (S3) | Narrow sudoers, systemd sandboxing, typed and fuzzed helper arguments (A6, A7, P1) |
| H4 | High | Update channel has no freshness (freeze or replay of a valid old manifest), and the firmware image download has no signature, `--proto` or size cap | Signed manifest sequence or expiry; firmware hashes in the signed manifest (U3, U5, F2, F4) |
| H5 | High | Time is unauthenticated NTP, and security expiries use the wall clock; time and apt sit outside the network policy (R6) | Monotonic expiries, NTS or local time source, a time and package source setting (N13, F8) |
| H6 | High | AirPlay receiver has no password on the lab unit; AES67, PTP and SAP are unauthenticated and their scope is not enforced | Password or PIN, allow-listed sources, pinned PTP domain, off by default (N6, N9, N10) |
| H7 | High | Repository and agent governance: `main` unprotected, no CI, 11 of the last 20 commits unsigned, no dependency policy, development key unencrypted on the release machine | Branch protection, a Rust `xtask` for policy checks, signed commits, task-scoped agent access (U7, U10 to U12, G2 to G5) |
| H8 | Medium | Untrusted media reaches C decoders (FluidSynth, MPD libraries) as `lab`; `udisks2` and unknown USB classes are accepted; no Wi-Fi security profile exists | Sandboxed decoders, USB class allow-list, Rust Wi-Fi settings with a hostile profile (D1, D3, N11) |

Older gaps S2, S4 to S7, S10 to S12, S14 and R6 to R10 still apply; S13 was closed by PR #19 and R1 largely by PR #18.

Ownership: the network, firewall, VLANs, backups and hardening baselines belong to home IT. The product documents what it exposes and what it needs from IT; it does not change network configuration.
