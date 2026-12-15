<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-tamper-resilience
description: Use when planning or reviewing hardware-backed security for a Trillium Base unit that an attacker can touch: secure boot, encrypted data, sealed keys, port lockdown. Roadmap only.
---

# Tamper resilience (later phase, roadmap only)

## Purpose

Describe the target for configuration C4 (tamper-resilient hardware) so earlier work does not
block it. Nothing here exists today and none of it is claimed. Requirements T1 to T6 are in
[requirements.md](requirements.md).

## Assurances (targets, all planned)

1. T1: the unit boots only a signed chain: firmware, kernel, initramfs and root file system.
2. T2: user data (`/data`: config, token, recordings, library index) is encrypted, and the key is released only to a booted, verified system.
3. T3: device keys (token seed, update trust anchor, TLS key) are sealed to the device and cannot be copied off the SD card.
4. T4: debug and physical ports are locked: no boot from removable media, no serial console or debug UART, no USB gadget mode, unknown USB classes refused, SSH off until enabled.
5. T5: anti-rollback: an older signed kernel or image cannot be booted after a newer one.
6. T6: tamper evidence: boot and port events are logged to protected storage; an enclosure seal or switch is optional.

## Roadmap

| Phase | Work | Depends on |
| --- | --- | --- |
| 0 (now) | Keep the layout ready: separate `/data` partition and read-only root ([robustness](../robustness.md)), A/B slots with `tryboot`, signed images (S8), strong production key (U2) | Existing plans |
| 1 | Evaluate Raspberry Pi 5 secure boot (customer-signed boot image, OTP key hash) and its provisioning tools; record what the bootloader and firmware support | Hardware on a spare board, owner approval before any OTP write |
| 2 | Signed root: verified read-only root (dm-verity or a signed image check) in the A/B scheme; anti-rollback counter | Phase 1 |
| 3 | Encrypted `/data` with a device-sealed key; decide between OTP-derived keys and an external secure element; key recovery for the owner | Phase 1 |
| 4 | Port lockdown profile for C4 images (USB class allow-list, no serial console, SSH off, boot order locked) as a Rust-managed settings profile | Phase 2 |
| 5 | Tamper evidence and optional attestation | Phases 2 to 4 |

OTP writes are irreversible. Nothing in this roadmap is applied to a unit, a card or the
bootloader without the owner's explicit approval, and a spare board comes first.

## Procedure

Planned verification, each a Rust self-check run on a C4 unit:

1. Boot a card with a modified kernel or root; expect refusal to boot.
2. Remove the SD card and read `/data` elsewhere; expect ciphertext only.
3. Attempt boot from USB or network; expect refusal.
4. Plug a keyboard, a network adapter and a mass-storage device; expect only allow-listed classes to bind.
5. Flash an older signed image; expect the anti-rollback refusal.

## Pass criteria

Each procedure step ends as expected on two units, and `trillium-base` reports the tamper
state (secure boot on, `/data` sealed, ports locked, rollback counter) in one command.

## Evidence

None yet. Related plans: [robustness.md](../robustness.md) (read-only root, A/B), [updates.md](../updates.md) (key rotation), [security.md](../security.md) (secure boot "planned", OTP irreversible).

## Known gaps / planned

All of it. The open design questions are the Pi 5 secure-boot feature set, where a device key can be sealed without a TPM, and how an owner recovers data after a hardware failure.
