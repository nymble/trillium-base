<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# System updates (A/B)

A unit with the A/B layout (installed on NVMe from the console, [system-drive.md](system-drive.md))
updates its whole system remotely: the new release is written into the slot that is not
running, tried with one restart, and kept only if the console comes up. Otherwise the unit
returns to the old slot by itself. App updates ([updates.md](updates.md)) still replace only
the console's programs. **Status 2026-12-19: tested with a recording stand-in only, not on a
Raspberry Pi.**

## A release

A system release is three files: `system-manifest.json`, its minisign signature
`system-manifest.json.minisig`, and the image it names, `trillium-base-VERSION.img.xz` (the same
file as the SD card image). `tools/system-release.sh --key SECRET.key --image FILE` writes and
signs the manifest. Units trust only the update key built in from `keys/update-signing.pub`.
The manifest has its own product name (`trillium-base-system`), so it is never taken for an app
update.

## Steps

| Step | Console (Settings, System drive) | CLI | API |
| --- | --- | --- | --- |
| Put the release on the unit | | `sudo tbase-privd system-update-stage DIR` | |
| Check | *Check the update inbox* | `trillium-base system update check` | `POST /api/v1/system/update/check` |
| Write the idle slot | *Write V into slot B* | `trillium-base system update apply` | `POST .../update/apply {version, sha256}` |
| Try | *Restart to try V* | `trillium-base system update try` | `POST .../update/try` |
| Progress | shown on the card | `trillium-base system update` | `GET .../update/status` |

**Check** copies the release from the inbox (`/var/lib/tbase/system-update`) into a root-only
folder on `/data`, then verifies the copy: signature, image sha256 and size, a version newer than
the running one (`--allow-downgrade` to go back), and that the unit runs from slot A or B.

**Write** runs `tbase-privd system-update-job` as the transient unit `tbase-system-update.service`
(no network). It checks the image again, streams it through `xz`, writes the image's root file
system raw into the idle root partition, checks and grows it (`e2fsck`, `resize2fs`), formats the
idle boot partition and copies the image's boot files onto it, points the slot's `cmdline.txt`
and `fstab` at its own partitions, and carries over this unit's identity and settings (machine
id, host name, SSH host and login keys, the console's state in `/var/lib/tbase`, privilege
separation's units and record, drive and library settings, network library credentials in
`/etc/trillium-base` and their `mnt-net-*` mount units). Accounts are merged: the release's
entries stay and the console's account is added; an id clash stops the update. The console's
own copy of the programs is replaced by the release's. Nothing about the running slot,
`autoboot.txt` or the bootloader changes.

**Try** restarts with `reboot "0 tryboot"`: the firmware starts the new slot once. At start,
`tbase-slot-commit.service` runs `tbase-privd slot-commit`, which waits up to 3 minutes for the
console to answer `/api/v1/info` with the new version, then writes `autoboot.txt` so the new slot
is the normal start. If the console does not answer, it restarts without committing and the
firmware starts the old slot; the card then reports the failed trial.

A trial that never gets that far also returns to the old slot: the hardware watchdog
(`RuntimeWatchdogSec=1min`) restarts a frozen kernel or systemd; a trial that falls into
emergency or rescue mode restarts instead of waiting at a console; and
`tbase-trial-deadline.timer` restarts a trial that is not committed 8 minutes after start.
All three act only on an uncommitted trial start (`tbase-trial-fallback`; `slot-commit` leaves
`/run/tbase-slot-committed` once a start needs no fallback). Not tested by making a slot hang.

## Not yet

- Fetching releases from the internet (an owner-enabled check, as for app updates) and uploading
  one through the console; today the release is staged over SSH.
- Installing on NVMe straight from a release image: the installer copies the running system, and
  a system update then brings it to the new release.
- Tested on hardware: the image split on a real release, the trial start and the commit.
