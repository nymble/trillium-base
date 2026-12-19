<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# System drive

The system drive report says where the unit started from, how its bootloader is set up, and whether an
attached NVMe drive is fit to hold the A/B system layout. The same card installs the system on that drive
(below). A/B slot updates come later. **Status 2026-12-19: tested with fixtures in CI only, not on a
Raspberry Pi.**

The report writes nothing. Only the install writes, and only after the owner confirms and presses
the unit's power button.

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

The layout used for the size check is the A/B layout: 64 MiB config, two 512 MiB boot partitions (the size of the release image's own boot partition), two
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

## Installing on NVMe

On a drive with the verdict *ready*, *works, slow link* or *health warning*, the card offers
**Install the system here…**. The same steps are `trillium-base system install DRIVE_ID` on the
command line, and these API calls (capability Update, except the plan and status):

| Call | What it does |
| --- | --- |
| `POST /api/v1/system/install/plan` `{drive_id}` | The plan: partitions in sectors, what is erased, bootloader changes, and a SHA-256 over all of it. Writes nothing |
| `POST /api/v1/system/install/arm` `{drive_id, plan_hash, erase_confirmed}` | Checks the drive again against the hash, then waits 60 s for the power button |
| `GET /api/v1/system/install/status` | Waiting, each step, done or failed |
| `POST /api/v1/system/install/cancel` | Only while waiting for the button |
| `POST /api/v1/system/install/restart` | Only after a finished install |

The flow:

1. **Plan.** The console shows the layout, every partition that would be erased, and the
   bootloader changes. A drive that is not blank needs the word ERASE typed.
2. **Presence.** After the confirmation, one press of the unit's power button within 60 s
   starts the install. A logind inhibitor keeps the press from shutting the unit down. A stolen
   console token can therefore look at drives but cannot erase one.
3. **Install.** `tbase-privd` starts a transient unit, `tbase-install.service`, running
   `tbase-privd install-job`, so restarting the console does not stop it. It has no network.
   Its steps: check the drive against the plan hash again; `wipefs` and a GPT from `sfdisk`;
   format; write `autoboot.txt` (tryboot A/B, slot A first) to TBCONFIG; copy the running
   system into slot A with `rsync`; stop the console for a final copy of its databases and start
   it again; point slot A's `cmdline.txt` and `fstab` at its own partitions, mark it
   `growroot-disabled`, and add `/data`; create the `/data` folders owned by `tbase`; verify; and
   last, set the bootloader to `BOOT_ORDER=0xf416` (NVMe, SD, USB) with `PCIE_PROBE=1`. The old
   bootloader configuration is kept in `/var/lib/tbase-priv/eeprom-before-nvme-install.conf`.
4. **Restart.** The card offers *Restart now*. The unit starts from NVMe; the SD card is only
   read and stays as the rescue system, used when NVMe does not start.

If any step fails, the job stops, unmounts, and leaves the bootloader alone, so the unit keeps
starting from the SD card. Every program runs by fixed path with a clean environment and a
deadline (an hour for the copy, five minutes for the rest).

| Partition | Label | Size | For |
| --- | --- | --- | --- |
| p1 | TBCONFIG (FAT) | 64 MiB | `autoboot.txt`: which slot starts |
| p2, p3 | TBBOOTA, TBBOOTB (FAT) | 512 MiB each | kernel, `config.txt`, `cmdline.txt` per slot |
| p4, p5 | tbase-rootA, tbase-rootB (ext4) | 10 GiB each | the system, slot A and slot B |
| p6 | tbase-data (ext4) | the rest | `/data`: what the unit writes |

Tested: the order of steps, a changed drive stopping before any write, a failed copy leaving the
bootloader alone, and the console being started again after a failed final copy, all with a
recording stand-in for the machine (`tbase-priv` install tests). **Not tested on a Raspberry Pi**:
no drive has been partitioned by this code yet, and the power button wait has not been tried.

## Not yet

- Writing slot B and switching slots (system updates), and automatic fallback to the other slot.
- Moving the console's state to `/data` (it is created, not yet used).
- A minimum bootloader version for NVMe boot.
- Checked on hardware: the device-tree properties, the sysfs link paths on the X1002 and the
  `smartctl` JSON of a real drive.
