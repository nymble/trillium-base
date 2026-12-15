<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-update-integrity
description: Use when checking how Trillium Base application updates and board firmware writes are verified, which signing key units trust, or how releases are published.
---

# Update integrity

> **Hostile-network baseline:** this file was written for a trusted LAN and is kept as the area procedure. The target is an active attacker on the LAN or Wi-Fi; see [threat-model.md](threat-model.md) and [requirements.md](requirements.md) for the stricter requirements and re-scored claims.

## Purpose

State what a unit checks before it installs an update or writes board firmware, and the status of
the signing key. Details: [updates](../updates.md), [firmware](../firmware.md), [keys/README.md](../../keys/README.md).

## Signing key status (read first)

- The key in `keys/update-signing.pub` is an **early development key**. The owner decided on 8 December 2026 that early signing keys have low security value and may be used in any manner for now. Treat everything signed with it as a test build.
- **Pre-launch (scheduled):** generate a strong production key with a passphrase, keep its secret half offline, and rotate the root so no field unit trusts the development key. Rotation ships a release signed with the old key that trusts both keys.
- **Only the latest pre-release stays published.** Older pre-releases were deleted on 8 December 2026; their tags remain. On 14 December 2026 two pre-releases are listed: the application release `v0.4.0-beta.4` and the image release `v0.3.0-beta.1`. Decide whether an image release counts separately.

## Assurances

1. The update client verifies `manifest.json.minisig` with the public key compiled into the build before it uses anything in the manifest.
2. Downloads use HTTPS only (TLS 1.2 or newer, no redirect to plain HTTP). Plain HTTP is allowed only for a loopback test with `--allow-http` together with `--source`.
3. The client refuses another product or architecture, an unknown schema, a beta on a stable unit, and any downgrade.
4. Every downloaded file is checked for size and sha256; one mismatch stops the update with nothing installed.
5. Each binary is kept as `<name>.prev` and swapped by one atomic rename; only `tbased` is restarted; if port 8410 does not answer 200 within 10 s, the `.prev` builds go back.
6. Update checks are off by default on a new unit until the owner answers the first-start question.
7. Publishing a release needs a clean tree at a commit on `origin/main` and the owner's approval; beta versions are pre-releases.
8. A board firmware write needs an allow-listed, flashable board, an image inside the application window (bootloader images always refused), a saved backup ("no backup, no write"), and typed confirmation tied to the image hash.

## Procedure

Read-only.

```sh
sed -n '/## What a unit does/,/## Settings/p' docs/updates.md
sed -n '/## Signing keys/,/## Not done yet/p' docs/updates.md
sed -n '/## Safety rules/,/## Getting images/p' docs/firmware.md
gh release list --repo nymble/trillium-base        # expect only the latest pre-release listed
```

On a unit (owner request only, because it uses the network):

```sh
trillium-base update check
```

## Pass criteria

| Check | Pass |
| --- | --- |
| Signature | A manifest with a bad or missing `.minisig` is refused before use |
| Hashes | A file with a wrong size or sha256 installs nothing |
| Downgrade | An older version is refused |
| Health | `:8410` returns 200 within 10 s, or the `.prev` build is restored |
| Releases | Exactly one pre-release published |
| Firmware | Refused without allow-list, backup, valid window or confirmation |

## Evidence

- [docs/updates.md](../updates.md), [docs/firmware.md](../firmware.md), `keys/README.md` (public key only)
- `rust/crates/tbase-core/src/update.rs`, `rust/crates/tbase-firmware`, `tools/release.sh`

## Known gaps / planned

- Development signing key in use (above). Strong key and root rotation: pre-launch.
- Image and OS updates are not signed or delivered by the update client; the image is single-slot with no A/B rollback ([robustness](../robustness.md) R2).
- The firmware tool itself has not written a board yet (dry runs only, status 2026-12-01).
- No staged rollout; channels are the only control.
- **Freshness (hostile network):** a validly signed old manifest can be replayed or a new one withheld; downgrades are refused but a stale channel is not reported (H4, U3).
- **Firmware release download:** no signature, no `--proto`, no size cap (H4; [inventory](internet-fetch-inventory.md) I2, I3).
