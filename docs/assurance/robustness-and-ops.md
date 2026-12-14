<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-robustness-and-ops
description: Use when checking how Trillium Base behaves after a crash, power cut, reboot or bad deploy, when reviewing the deploy and rollback procedure, or when planning drive tests and backups.
---

# Robustness and operations

> **Hostile-network baseline:** this file was written for a trusted LAN and is kept as the area procedure. The target is an active attacker on the LAN or Wi-Fi; see [threat-model.md](threat-model.md) and [requirements.md](requirements.md) for the stricter requirements and re-scored claims.

## Purpose

State what keeps a unit running and recoverable, and how deploys roll back.
Details: [robustness](../robustness.md), [drive tests](../drivetest.md), [updates](../updates.md).

## Assurances

1. `tbased` restarts on failure after 3 s (`Restart=on-failure`, `RestartSec=3`).
2. The hardware watchdog is on (systemd runtime watchdog, 1 minute), so a hung kernel or init resets the board.
3. Settings, state, scenes and device profiles are written atomically (temp file and rename). A settings file that fails to parse is kept as `settings.toml.bad-<time>`, not replaced silently.
4. The master starts at −18 dBFS with a fade-in, so a restart is not loud.
5. Logs persist across reboots (journald persistent, capped at 200 MB).
6. **Deploy rollback:** the previous binaries are kept as `tbased.prev` / `tbasectl.prev`; only `tbased` is restarted; port 8410 must answer 200 within 10 s, otherwise the `.prev` builds go back. `scripts/rollback-console.sh` does the swap by hand.
7. The drive test tool never formats a drive and never writes a file to one; it refuses the protected drive `5TB_01`; it needs the drive name typed to start.
8. CPU isolation and kernel changes keep backups of `cmdline.txt` and have a `revert` command.

## Deploy procedure (development)

```sh
# on the unit
mkdir /home/lab/.tbase-deploy-lock          # hold the deploy lock; remove it when done
# build with taskset -c 0-2 nice ...
cp -p ~/.local/bin/tbased ~/.local/bin/tbased.prev
# install the new binary, then:
systemctl --user restart tbased             # restart only tbased
for i in $(seq 10); do curl -fs -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8410/ && break; sleep 1; done
# if not 200 within 10 s:
sh scripts/rollback-console.sh && systemctl --user restart tbased
```

Leave playback as found; do not interrupt someone listening. Kill processes by PID only. The deploy lock is a lab convention, not a file in the repository.

## Procedure (verification)

Read-only checks:

```sh
systemctl --user show tbased -p Restart -p RestartSec
cat /proc/sys/kernel/watchdog 2>/dev/null; systemctl show -p RuntimeWatchdogUSec
ls -l ~/.local/bin/*.prev
systemctl --failed
journalctl --disk-usage
```

Robustness tests that need a person or approval: the five in [robustness: verification to run](../robustness.md#verification-to-run) (power cut during save, PipeWire restart, full recordings folder, boot without network, reboots with persistent logs).

## Pass criteria

| Check | Pass |
| --- | --- |
| Restart | `Restart=on-failure`, `RestartSec=3` |
| Watchdog | Runtime watchdog 60 s |
| Deploy | `:8410` returns 200 within 10 s, or `.prev` restored and 200 |
| Power cut during save | Settings file parses every time (10 cuts) |
| Failed units | None |
| Drive tests | Each case PASS; protected drives refused |

## Evidence

- [docs/robustness.md](../robustness.md), [docs/drivetest.md](../drivetest.md), [docs/updates.md](../updates.md)
- `home/.config/systemd/user/tbased.service`, `scripts/install-console.sh`, `scripts/rollback-console.sh`, `kernel/cpu-isolation.sh`

## Known gaps / planned

- **R1:** largely closed by PR #18: `tbased.service` is `Type=notify` with `WatchdogSec=30s`, and a `/recovery` safe mode exists ([console-resilience.md](../console-resilience.md)). The earlier text of this file predates it.
- **R2:** image updates are single-slot; A/B `tryboot` is planned.
- **R3:** no backup or restore of config and recordings. Backups belong to IT Department.
- **R6:** no reliable clock without NTP or an RTC battery.
- **R8 / boot-time xrun burst:** see [performance-realtime](performance-realtime.md).
- **R9:** published image not boot-tested on hardware.
- **R10:** no `doctor` self-check command.
- **Drive tests (scheduled):** need a spare drive and a time with a person at the unit to unplug it.
