<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-internet-fetch-inventory
description: Use when adding, changing or reviewing anything the unit, its build or its tools fetch from the internet, or when checking what runs offline.
---

# Internet fetch inventory

## Purpose

Every fetch is attack surface: DNS, DHCP and routing can be hostile, and the far end can be
compromised. This lists each fetch found in the code on `main` (December 2026) with its
endpoint, transport, integrity check, pinning and off switch. Behaviour per feature is also in
[NETWORK.md](../NETWORK.md); this file adds the integrity and attacker view.

## Assurances

1. Every internet call made by `tbased` and `trillium-base` is built by `net::curl` in `rust/crates/tbased/src/net.rs`, which checks the network policy first; a build test fails if another file starts `curl`.
2. Offline mode makes the optional calls refuse before a command is built. Playing a station the owner chose still opens the stream.
3. No AI or LLM service is called anywhere in the product.
4. Fetches outside `net.rs` (apt, NTP, scripts, container and image builds) are not covered by the policy; they are listed here as gaps.

## A. Fetches by the running unit (`tbased`, `trillium-base`)

| ID | Fetch | Endpoint | Transport | Integrity | Pinning | Off or offline |
| --- | --- | --- | --- | --- | --- | --- |
| I1 | Application update (manifest and files) | `api.github.com/repos/nymble/trillium-base/releases`, `github.com/.../releases/download` (redirects to storage), or a custom `source` URL | HTTPS only, TLS 1.2+, https-only redirects (`update_cli.rs`); `--allow-http` only with `--source` | Minisign on the manifest, then size and sha256 per file; downgrade refused; health check and rollback | Key compiled in (development key today); no host pin; no freshness | `updates.mode` (default off); offline mode; Check now is the owner's request |
| I2 | Firmware release check | `api.github.com/repos/nymble/trillium/releases/latest` | HTTPS URL; curl flags have no `--proto`, no size cap (`firmware.rs`) | None: JSON read from the response | None | `network.firmware_release`; offline mode |
| I3 | Firmware image download | Release asset URL from I2 | As I2, 60 s limit, redirects followed | **No signature or hash from a trusted source.** Image must pass the UF2 rules, a backup is saved, and the owner types a confirmation | None | `network.firmware_release`; offline mode; image can be supplied from a file |
| I4 | UMIK-1 calibration by serial | `www.minidsp.com/scripts/umikcal/umik.php/<serial>.txt` and `umik90.php` (`eqmeasure.rs`, PR #13) | HTTPS only (`--proto =https`), 15 s, 300 kB cap | Parsed and checked: format, and the serial must match; owner reviews the curve before use. The vendor publishes no signature | Fixed vendor host; system CA | Offline mode; no separate switch (owner presses Fetch); importing a file always works |
| I5 | Station directory search | `https://<h>.api.radio-browser.info/json/stations/search` (`h` from a fixed host list in `radio.rs`) | HTTPS, 4 MB cap | None; records are trimmed and URLs checked when used | Fixed host list | `network.radio_directory` (default on); offline mode |
| I6 | Radio cover art and logos | Station-supplied or stream-announced image URLs | `http` and `https` (art is often plain HTTP), `--max-filesize`, 4 redirects | Private, link-local and loopback hosts refused; cached on the unit | None | `network.radio_art` (default on); offline mode |
| I7 | Station check and Play probes | Station stream URL, about 12 kB | http or https | None | None | Background check off by default; Play is the owner's request |
| I8 | Radio streams (MPD) | Station URL the owner chose | http or https, decoded by MPD libraries | None | None | Offline mode still allows Play; inherent to internet radio |
| I9 | Browser links | `musicbrainz.org`, GitHub release page (`web_links`) | Browser, on click only | Not applicable | Not applicable | `network.web_links` |
| I10 | Time | `systemd-timesyncd` default pool | NTP over UDP 123, unauthenticated | None; no NTS | None | Not configurable in the console |
| I11 | OS packages and kernel | Debian and Raspberry Pi archives (`apt`) | HTTP by default ([security.md](../security.md)); signed repository metadata | Archive signatures (`Signed-By`) | Archive keyrings; no snapshot pin | No unattended updates; owner runs apt (IT item S3b) |

## B. Fetches by build, install and tooling

| ID | Fetch | Where | Transport and integrity | Pinning | Gap |
| --- | --- | --- | --- | --- | --- |
| B1 | Rust crates | `cargo` (crates.io), `Cargo.lock` | HTTPS; lock file holds checksums | Locked; `--locked` in `install-console.sh` and `image/build.sh`, **not** in `build/linux-arm64/build.sh` | Container build can re-resolve silently |
| B2 | ZPOD crates | `github.com/nymble/zpod` | git over HTTPS | `rev = 5ab222a...` (commit hash) | None known |
| B3 | Container base image | `build/linux-arm64/Dockerfile`: `rust:1.100.0-slim-trixie@sha256:...` | Registry; digest-checked | Digest pinned (PR #23) | `apt-get update && install` inside the build is unpinned |
| B4 | Rust toolchain on a unit | `install-console.sh`: `curl https://sh.rustup.rs \| sh` when `cargo` is missing | HTTPS only; no hash | None | Pipe-to-shell; superseded by the container build, remove from the release path |
| B5 | SD image inputs | `image/build.sh`: `rpi-image-gen` clone, Debian and Raspberry Pi packages, AKWF wavetables | git, apt (signed metadata) | `RIG_REV` commit pinned; packages from the archive at build time | No package snapshot; AKWF see B8 |
| B6 | Source builds on a unit | `build-airplay.sh` (nqptp 1.2.9, shairport-sync 5.6.3), `build-cabbage.sh` (Cabbage, JUCE 6.1.2) | git clone over HTTPS | **Tags**, not commit hashes | Tags can move; no signature check |
| B7 | VCSL, MuldjordKit, FreePats samples | `scripts/tbase-samples.py`; `library/*.tsv` | HTTPS (`urllib`) | Upstream commit pinned; per-file git blob id (SHA-1) or sha256 in the TSV; mismatch refuses | Commit and hashes pinned; SHA-1 blob ids are weaker |
| B8 | AKWF wavetables | `scripts/fetch-akwf.sh` | `git clone` then `git pull --ff-only` of the default branch | **None** (commit recorded after the fact) | Moving target; pin a commit |
| B9 | Demo music | `scripts/fetch-music-demo.sh` (`archive.org`) | HTTPS; sha256 per file | Hash pinned | None known |
| B10 | Firmware CI artifacts | `scripts/fetch-firmware.sh` (`gh`, workstation only) | GitHub API; `SHA256SUMS` from the same run | Latest successful run | Integrity from the same source as the file |
| B11 | Radio catalogue tooling | `tools/radio-catalog.py` (workstation) | `curl` with size and redirect limits | None | Developer tool only |
| B12 | Release publishing | `tools/release.sh` to GitHub | HTTPS; manifest signed | Owner approval | Key on the release machine (U2, U12) |

## Procedure

```sh
# 1. All curl use in the daemon goes through net.rs
grep -rn 'Command::new("curl")\|"curl"' rust/crates --include=*.rs | grep -v 'net.rs\|test'
# 2. Fetch hosts in code and scripts
grep -rnoE 'https?://[A-Za-z0-9._/-]+' rust/crates scripts image build --include=*.rs --include=*.sh --include=*.py --include=Dockerfile
# 3. Flags on each curl
grep -rn -B2 -A12 'net::curl' rust/crates/tbased/src | grep -E 'proto|max-filesize|max-time|tlsv'
```

The planned replacement is a Rust test in `tbased` that walks every `net::curl` call site and fails
unless it sets `--proto`, a size cap and a time limit, and records an integrity class.

## Pass criteria

| Check | Pass |
| --- | --- |
| Single path | Step 1 prints nothing |
| Transport | Every fetch except I6, I7, I8 and I10 to I11 is HTTPS-only |
| Integrity | Every executable or flashable artifact (I1, I3, B5 to B8) is verified by a signature or a pinned hash |
| Caps | Every download has a size and time limit |
| Offline | Each A-row works or fails cleanly with offline mode on |

## Evidence

`rust/crates/tbased/src/net.rs`, `update_cli.rs`, `firmware.rs`, `eqmeasure.rs`, `radio.rs`, `radio_state.rs`; `rust/crates/tbase-core/src/netpolicy.rs`, `update.rs`; `scripts/`, `image/build.sh`, `build/linux-arm64/`, `library/*.tsv`.

## Known gaps / planned

- **I3:** the firmware image is not signed. Plan: firmware hashes inside a signed manifest, enforced by the Rust firmware crate; add `--proto =https` and a size cap to I2 and I3.
- **I10, I11:** time and packages sit outside the policy. Plan: a Rust time-source setting (disable, local server, NTS) and a package-source setting in the first-start flow.
- **I6, I8:** plain HTTP is inherent to radio. Plan: prefer HTTPS when a station offers it; decode in a sandboxed process.
- **B1, B4, B6, B8:** add `--locked` to the container build, drop the on-unit rustup path, pin source builds by commit hash, pin AKWF.
- Calibration, directory and updates have no switch separate from offline mode (I4); the owner's button press is the control.
