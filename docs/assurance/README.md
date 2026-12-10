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

## Areas

| File | Covers |
| --- | --- |
| [build-and-supply-chain.md](build-and-supply-chain.md) | Image recipe, pinned inputs, SBOMs and vulnerability scans, licensing, reproducibility limits |
| [os-hardening.md](os-hardening.md) | SSH, Bluetooth, VNC, journald, RT limits, sudo, unneeded services, Wi-Fi |
| [update-integrity.md](update-integrity.md) | Signed application updates, signing keys, board firmware writes, release publishing |
| [network-exposure.md](network-exposure.md) | Listening ports, console token, AirPlay, AES67/PTP, mDNS, outbound calls, first-start approvals |
| [performance-realtime.md](performance-realtime.md) | Trillium RT kernel, CPU 3 isolation, measured latency and xruns |
| [robustness-and-ops.md](robustness-and-ops.md) | Restart and watchdog, atomic writes, deploy rollback, drive tests, backups |

## Claims

| # | Claim | How verified | Evidence | Status |
| --- | --- | --- | --- | --- |
| 1 | Rust build inputs are locked (crates and the ZPOD commit pinned) | `cargo build --locked`; `rev =` in `rust/Cargo.toml` | `rust/Cargo.lock`, `scripts/install-console.sh` | met |
| 2 | The image tool is pinned; every image ships with a SHA-256 | Read `image/build.sh` | `image/build.sh` | met |
| 3 | Rust dependencies have no known vulnerabilities | OSV scan of `Cargo.lock`, 2026-11-24 | `sbom/*-rust-osv.txt` | partial |
| 4 | The published image has no Critical Debian finding with a fix in the archive | grype image scan | `sbom/*-image-vulnerabilities.md` | partial |
| 5 | Every file has a licence recorded (REUSE) | `reuse lint` | `REUSE.toml` | partial |
| 6 | SSH is public-key only; the service account has no password | Image config and sshd settings | `image/config/trillium-base.yaml`, [security](../security.md) | met |
| 7 | Bluetooth is off at boot in the image | `AutoEnable=false` in the image layer | `image/layer/trillium-base.yaml` | met |
| 8 | VNC is reachable only through an SSH tunnel | wayvnc binds 127.0.0.1 | `etc/wayvnc/config` | met |
| 9 | Logs persist across reboots and are capped | journald drop-in | `etc/journald-persistent.conf` | met |
| 10 | The service account cannot become root without limit | sudoers | [security](../security.md) S3 | planned |
| 11 | Wi-Fi radio is off unless the owner sets it up | first-boot setup file | [first-run](../first-run.md) F2 | planned |
| 12 | An update is installed only after its manifest signature and file hashes pass | Update client steps; HTTPS only | [updates](../updates.md) | met |
| 13 | Releases are signed with a strong offline production key | Key ceremony before launch | `keys/README.md`, [updates](../updates.md#signing-keys) | planned |
| 14 | Only the latest pre-release is published | GitHub releases list | [updates](../updates.md#making-a-release) | met |
| 15 | A board firmware write needs an allow-listed board, a valid image, a backup and typed confirmation | Firmware rules | [firmware](../firmware.md#safety-rules) | partial |
| 16 | The console refuses foreign `Host` and `Origin` requests | Guard tests and a live check | [security](../security.md), `rust/crates/tbased/src/security.rs` | met |
| 17 | The console token is protected in transit (TLS) | — | [security](../security.md) S1 | planned |
| 18 | Internet features are approved one by one on first start; offline mode stops them | First-start questions; network audit | [first-run](../first-run.md), [NETWORK](../NETWORK.md) | met |
| 19 | The Trillium RT kernel keeps the DAC ring at 64 frames or more and adds no xruns in a measurement run | Before/after bench, 8 Dec 2026 | [latency](../latency.md), `bench/20261208-*` | partial |
| 20 | MIDI to synth stays near 2 ms (mean) | Rehearsal strikes, 8 Dec 2026 | [latency](../latency.md) | partial |
| 21 | No xrun burst after boot | Boot logs | [latency](../latency.md) | planned |
| 22 | A bad console deploy is rolled back to the `.prev` binary if port 8410 does not answer 200 within 10 s | Update client; rollback script | [updates](../updates.md), `scripts/rollback-console.sh` | met |
| 23 | Settings survive a power cut (atomic writes) | Robustness review | [robustness](../robustness.md) R4 | met |
| 24 | Drive handling survives unplug, damage and repair | Guided drive tests (scheduled) | [drivetest](../drivetest.md) | planned |

Counts: 12 met, 6 partial, 6 planned.

## Honest gaps (top)

1. The console is plain HTTP: the bearer token can be sniffed on a shared LAN, and the WebSocket sends it in the URL (S1).
2. The update signing key is an early development key of low security value; the strong offline key and root rotation are scheduled for pre-launch.
3. `lab` has `NOPASSWD: ALL` and `tbased` runs unsandboxed, so a bug in the web process is root (S3). There is no host firewall in the product (S11, IT Department).
4. Release images: SHA-256 only, not signed, and not yet boot-tested on hardware (S8, R9). No CI runs the SBOM or dependency checks (S10).
5. Boot-time xrun burst (about 11 to 30 s after the synth starts) is still open; the Trillium kernel is the default on the lab unit, but the image recipe still selects the stock RT kernel.

Ownership: the network, firewall, VLANs, backups and hardening baselines belong to IT
Department. The product documents what it exposes so they can set policy; it does not change
network configuration.
