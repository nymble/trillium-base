<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# System drive

The system drive report says where the unit started from, how its bootloader is set up, and whether an
attached NVMe drive is fit to hold the A/B system layout. It is the first, read-only phase of the
console-driven NVMe setup: the installer, A/B slots and system updates come later. **Status
2026-12-19: tested with fixtures in CI only, not on a Raspberry Pi.**

Nothing here writes to a drive, the bootloader or a setting.

## Where to see it

| Where | How |
| --- | --- |
| Console | Settings, **System drive** card; *Check again* reads it again |
| CLI | `trillium-base system drives` (text) or `--json` |
| API | `GET /api/v1/system/drives` (a paired client; capability View) |

## What it reports

| Part | Source |
| --- | --- |
| Started from: disk, medium, boot partition, trial boot | the root mount in `/proc/self/mountinfo`; `boot-mode`, `partition` and `tryboot` under `/proc/device-tree/chosen/bootloader` |
| Bootloader version | `vcgencmd bootloader_version` |
| Start-up order, `PCIE_PROBE` | `rpi-eeprom-config` (the `[all]` section) |
| Disks and partitions: size, model, file system, label, mounts | `/sys/block`, the udev database in `/run/udev/data`, mountinfo |
| NVMe PCIe link: speed and width, current and maximum | `current_link_*` and `max_link_*` of the drive's PCI function in sysfs |
| NVMe health | `smartctl --json=c -a`: overall result, critical warning bits, temperature, spare, life used, media errors, power-on hours, data written |

Each drive has an opaque id (`drv-` and 16 hex digits of a SHA-256 over model, serial and size). Later
requests name a drive by this id, never by a `/dev` path. The serial number itself is not reported.

## Verdicts

| Verdict | When |
| --- | --- |
| Running system | The disk holds `/`, `/boot*`, `/usr`, `/var`, `/home`, `/etc` or `/opt` |
| Ready to install | Big enough, not mounted, link at 5 GT/s, SMART without findings |
| Works, slow link | The link runs below 5 GT/s (the Pi 5 connector's default); check the ribbon cable |
| Health warning | Any critical warning bit except read-only, 90 % or more of rated life used, media errors, 70 °C or hotter, or no SMART report |
| Not usable | SMART says failing, the drive is read-only, the link is down, it is mounted, or it is smaller than the layout |

The layout used for the size check is the A/B layout: 64 MiB config, two 256 MiB boot partitions, two
10 GiB system slots and at least 4 GiB of `/data`, so a drive needs about 25 GiB.

When an NVMe drive could be installed on, the report also lists the bootloader changes an install would
make: the start-up order NVMe first with the SD card as fallback, and `PCIE_PROBE=1` for adapters
without a HAT+ ID (known issue K2 in the bring-up plan).

## How it runs

The console runs unprivileged, and SMART and the bootloader need root. `tbased` therefore asks
`tbase-privd` with the request `system_inspect`, which takes no arguments. The daemon reads the files
itself and runs only three fixed programs (`/usr/sbin/smartctl`, `/usr/bin/rpi-eeprom-config`,
`/usr/bin/vcgencmd`) with a clean environment and a 20-second deadline each. A missing program leaves
its part of the report empty. The code is `rust/crates/tbase-system`; every read goes through a
`Host` trait so the tests run against a fixture tree.

## Not yet

- Installing on the drive, the A/B layout, slot updates and rollback.
- A minimum bootloader version for NVMe boot.
- Checked on hardware: the device-tree properties, the sysfs link paths on the X1002 and the
  `smartctl` JSON of a real drive.
