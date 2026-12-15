<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-os-hardening
description: Use when checking how a Trillium Base unit (Raspberry Pi 5, Debian 13) is hardened at the OS level: SSH, sudo, Bluetooth, VNC, journald, real-time limits, unneeded services and radios.
---

# OS hardening

> **Hostile-network baseline:** this file was written for a trusted LAN and is kept as the area procedure. The target is an active attacker on the LAN or Wi-Fi; see [threat-model.md](threat-model.md) and [requirements.md](requirements.md) for the stricter requirements and re-scored claims.

## Purpose

State which OS hardening settings the repository ships and how to confirm them on a unit.
Threat model and ranked gaps: [security](../security.md). IT Department owns hardening baselines; this file does not change them.

## Assurances

1. SSH accepts public keys only: `ssh.pubkey_only: y` in the image config; password and keyboard-interactive login off; the `lab` password is locked.
2. Bluetooth is off at boot in the image (`AutoEnable=false` in `/etc/bluetooth/main.conf`). BLE MIDI needs an explicit pairing window.
3. wayvnc listens on 127.0.0.1 only and is reached through an SSH tunnel.
4. The journal is persistent (survives reboots), capped at 200 MB, keeps 2 GB free, and is kept for one month.
5. Real-time audio is allowed by limits: `@audio` gets rtprio 95, unlimited memlock and nice −19 (`etc/security/limits.d/95-audio.conf`).
6. System services default to CPUs 0-2 (`etc/systemd/system.conf.d/10-cpu-affinity.conf`), keeping CPU 3 for audio.
7. The image does not install the lab unit's desktop services (cups, ModemManager, lightdm). It does install `udisks2`, `curl`, `nano`, `stress-ng`, `cloud-init` and Python (`image/layer/trillium-base.yaml`); whether each is needed is open (S14).

## Procedure

On a checkout (read-only):

```sh
grep -n -A2 '^ssh:' image/config/trillium-base.yaml
grep -n 'AutoEnable' image/layer/trillium-base.yaml
grep -n 'address' etc/wayvnc/config
grep -v '^#' etc/journald-persistent.conf | grep .
cat etc/security/limits.d/95-audio.conf
cat etc/systemd/system.conf.d/10-cpu-affinity.conf
```

On a unit (read-only, development SSH):

```sh
sudo -n sshd -T | grep -Ei '^(passwordauthentication|kbdinteractiveauthentication|permitrootlogin|x11forwarding|allowtcpforwarding) '
sudo -n grep -n AutoEnable /etc/bluetooth/main.conf
sudo -n ss -tulpn | grep -E ':(22|5900) '
journalctl --disk-usage
systemctl --failed
```

## Pass criteria

| Check | Pass |
| --- | --- |
| SSH | `passwordauthentication no`, `kbdinteractiveauthentication no`, root key-only or disabled |
| Bluetooth (image) | `AutoEnable=false` |
| VNC | Only `127.0.0.1:5900` in `ss` |
| Journal | Persistent, ≤ 200 MB |
| Failed units | None |
| sudo | Only the listed commands for the SSH switch (target; see gaps) |

## Evidence

- `image/config/trillium-base.yaml`, `image/layer/trillium-base.yaml`
- `etc/wayvnc/config`, `etc/journald-persistent.conf`, `etc/security/limits.d/95-audio.conf`, `etc/systemd/system.conf.d/10-cpu-affinity.conf`
- [docs/security.md](../security.md) (exposure table, S3, S11, S12), [docs/robustness.md](../robustness.md)

## Known gaps / planned

- **sudo (S3):** `lab` has `NOPASSWD: ALL`, and `tbased` runs unsandboxed as `lab`, so a bug in `tbased` is root. Plan: one narrow sudoers rule for the SSH switch, then systemd sandboxing (`NoNewPrivileges`, `ProtectSystem=strict`, `PrivateTmp`).
- **Lab unit differs from the image:** the lab unit runs cups, ModemManager, lightdm, udisks2 auto-mount, wide-area mDNS, and has Bluetooth powered (S12). These are IT Department items.
- **SSH extras:** `X11Forwarding yes` and TCP forwarding are on; one authorized key although two are advised. IT Department.
- **No host firewall (S11):** IT Department.
- **Wi-Fi:** the lab unit has Wi-Fi disabled in software (owner statement; not evidenced in the repository). Configurations with Wi-Fi must be treated as hostile ([requirements N11](requirements.md)).
- **Wi-Fi (repository):** the unit is Ethernet-first. A boot-partition setup file with `[wifi]` is described in [first-run](../first-run.md), and the proposal there is "radio on only after the owner presses the button". Nothing in the repository disables the Wi-Fi radio; not verified.
