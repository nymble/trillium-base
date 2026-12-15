<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-build-and-supply-chain
description: Use when checking how a Trillium Base build or SD image is produced, what is pinned, what the SBOM and vulnerability scans say, whether licensing is complete, or how reproducible a build is.
---

# Build and supply chain

> **Hostile-network baseline:** this file was written for a trusted LAN and is kept as the area procedure. The target is an active attacker on the LAN or Wi-Fi; see [threat-model.md](threat-model.md) and [requirements.md](requirements.md) for the stricter requirements and re-scored claims.

## Purpose

Show what goes into a Trillium Base build, how to check it, and where the chain is still open.
Longer review: [security: supply chain and updates](../security.md). SBOM details: [sbom/README.md](../../sbom/README.md).

## Assurances

1. Rust builds use the committed lock file (`--locked`), and the ZPOD crates are pinned to one commit (`rev =` in `rust/Cargo.toml`).
2. The image builder (rpi-image-gen) is pinned to a commit in `image/build.sh` (`RIG_REV`).
3. Every image built by `image/build.sh` gets a `.sha256` file next to it. The script never flashes or publishes; that needs owner approval.
4. The repository carries SBOMs: SPDX 2.3 for the published image (0.3.0-beta.1), CycloneDX 1.5 for the Rust workspace and for the lab unit's Debian packages, a licence summary, and vulnerability scans (grype, osv-scanner).
5. The Rust OSV scan of 2026-11-24 found no known vulnerabilities.
6. The published image scan shows 0 Critical findings with a fix already in the archive (6 High with a fix).
7. Licensing is recorded with REUSE (`REUSE.toml`): first-party files are `GPL-3.0-or-later OR LicenseRef-Commercial`; unmodified Raspberry Pi captures are marked separately.
8. No keys, passwords or tokens are set in the image config.

## Procedure

Read-only on a checkout. No builds.

```sh
# 1. Locked and pinned inputs
grep -n 'rev = ' rust/Cargo.toml | head -3
grep -n -- '--locked' scripts/install-console.sh image/build.sh
grep -n 'RIG_REV=' image/build.sh
# 2. Checksum written by the image build
grep -n 'sha256sum' image/build.sh
# 3. SBOM inventory (read only; do not regenerate or edit sbom/)
ls sbom/
tail -3 sbom/*-rust-osv.txt
sed -n 1,15p sbom/*-image-vulnerabilities.md
# 4. Licensing
reuse lint            # if the reuse tool is installed on the review machine
# 5. No secrets in the image config
sed -n 1,40p image/config/trillium-base.yaml
```

Only regenerate SBOMs for a release, and never change `tools/sbom.sh` or `sbom/` as part of a review.

## Pass criteria

| Check | Pass |
| --- | --- |
| Lock file | `Cargo.lock` committed; build commands use `--locked` |
| Pins | ZPOD `rev` and `RIG_REV` are full commit hashes |
| Image checksum | `<name>.img.xz.sha256` produced beside the image |
| Rust vulnerabilities | 0 findings in the OSV report |
| Image vulnerabilities | 0 Critical with a fix in the archive; every High with a fix listed and assigned |
| Licensing | `reuse lint` reports compliant |

## Evidence

- `image/build.sh`, `image/config/trillium-base.yaml`, `image/VERSION`, [BUILD.md](../../BUILD.md), [docs/image.md](../image.md)
- `sbom/` (read-only), `tools/sbom.sh` (do not change)
- `REUSE.toml`, `LICENSES/`, `NOTICE.md`, [CONTRIBUTING.md](../../CONTRIBUTING.md)

## Known gaps / planned

- **Release authenticity (S8):** the SHA-256 sits beside the download, so it proves integrity, not origin. Plan: sign the image, SBOM and checksum with an offline minisign key.
- **Image not boot-tested on hardware (R9):** the published image was checked by mounting it only.
- **No CI (S10):** no workflow runs `tools/sbom.sh`, `cargo deny` or `reuse lint`. A proposed job is sketched in [sbom/README.md](../../sbom/README.md).
- **Container build (PR #23):** `build/linux-arm64/Dockerfile` pins the base image by digest, but `build.sh` does not pass `--locked` and `apt-get install` inside the build is unpinned. Fetch details: [internet-fetch-inventory.md](internet-fetch-inventory.md).
- **Scan age:** the Rust OSV scan is from 2026-11-24 and the image scan from 2026-11-25; there is no image SBOM for 0.4.0-beta.x yet.
- **Source builds** (shairport-sync, nqptp, Cabbage) are built from pinned tags without a checksum or signature check of the tarballs.
- **Reproducibility limits:** inputs are pinned, but bit-for-bit identical images are not claimed or tested; Debian packages come from the archive at build time, and the Trillium kernel's source commit is not pinned ([kernel/README.md](../../kernel/README.md)).
- **Image contents (S14):** the image carries tools a music server does not need (`flashrom`, `binutils`, `net-tools`).
