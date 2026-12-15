<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Drives

The system disk (SD card or NVMe, A/B slots, `/data`) is covered in [sd-lifecycle.md](./sd-lifecycle.md), [install-and-first-boot.md](./install-and-first-boot.md) and [hardware.md](./hardware.md).

Trillium Base keeps libraries on USB drives as well as on its SD card and your
NAS. Drives are managed from the console: **Settings > Drives**. You never need
a terminal to attach, eject, check or repair a drive.

## The Drives card

Each registered drive shows its name, role, state, free space and health.

| State | Meaning |
| --- | --- |
| **online** | Mounted and in use (read-write or read-only, as you chose) |
| **checking** | The file system is being checked before mounting |
| **read-only fallback** | The check found problems, so the drive was mounted read-only to protect it. Use **Repair** |
| **ejecting** | Playback from the drive is stopping and data is being written out |
| **safe to unplug** | Ejected. You can pull the cable |
| **not mounted** | Plugged in but not mounted (for example after Eject without unplugging). Use **Attach** |
| **offline** | The drive is not plugged in. Its library items stay, marked offline |
| **removed without eject** | The drive was unplugged without Eject. Plug it back in; it is checked before use |
| **mounted elsewhere** | Another program mounted the drive. Eject it there, then **Attach** |
| **error** | Something failed. The message says what and what to try |

Buttons:

- **Eject** stops playback from the drive, waits for open files, writes
  everything out, unmounts and (if "power off after Eject" is ticked) powers
  the drive down. Wait for **Safe to unplug** before pulling the cable. If a
  program still has files open, Eject stops and names it; try again later.
- **Attach** mounts a drive that is plugged in but not mounted (for example
  after Eject without unplugging). The drive is checked first.
- **Check** runs a read-only file-system check and reports the result. It
  never changes the drive.
- **Repair** fixes file-system problems the check found. It asks you to
  confirm. Repair is never run automatically.
- **Rename** changes the name shown in the console and in offline messages.
  The mount location stays the same, so libraries keep working.
- **Role** and **Access**: role is what the drive is for (library, staging,
  archive, capture); access is read-write or read-only. A read-only drive is
  never written to by the unit. An access change applies the next time the
  drive is attached (Eject, then Attach).
- **Forget** removes the drive from the list (after confirming). Its files are
  not touched. Items that lived only on it leave the library at the next scan.

## Adding a drive

Plug the drive in. It appears under **New drives** with its label and size.
A new drive is never mounted writable on its own.

- **Add** registers it: give it a name, pick a role, and choose read-only or
  read-write (read-write asks you to confirm). It is checked and mounted.
- **Ignore** hides it from the list. Ignored drives are listed at the bottom
  of the card with **show again**.

Supported file systems: exFAT, FAT32 (vfat) and ext4. exFAT is recommended
for drives that also move between computers.

## Offline items

When a library drive is not attached, its items stay in your library:

- **Spoken**: titles show a dimmed drive mark labelled *offline*. Playing one
  says which drive to plug in. Titles that also exist on the NAS play from
  there.
- **Music**: albums show **Offline**. Albums in the Music cache or on another
  library keep playing.

Plug the drive back in and the items come back online. Unchanged files are
not scanned again.

## Unplugging safely

1. Settings > Drives > **Eject** (leave "power off after Eject" ticked).
2. Wait for **Safe to unplug**.
3. Pull the cable.

If a drive is pulled without Eject, the unit notices within a few seconds,
stops using it and shows **Removed**. Plug it back in; it is checked before it
is mounted again. Use **Check** afterwards if you are worried.

The unit always starts, with or without its drives attached.

## Command line and API

The same tools are available to scripts on a paired computer:

- CLI: `trillium-base storage` (`list`, `add`, `eject`, `attach`, `check`,
  `repair --yes`, `rename`, `set`, `forget --yes`, `ignore`, `unignore`;
  add `--json` for machine output).
- API: `GET/POST /api/v1/storage/drives`,
  `POST /api/v1/storage/drives/{id}/{eject|attach|check|repair|edit|forget}`
  (`repair` and `forget` need `{"confirm": true}`), `POST /api/v1/storage/ignore`.

## Testing with a person at the unit

`trillium-base drivetest` and Settings > Drive tests walk you through unplugging, a failed
check, repair and exFAT, ext4 and NTFS drives with prompts, and write a report
(docs/drivetest.md). It never formats or writes to a drive, and never uses 5TB_01.

## Not yet

- Pinning a drive item to the SD card for listening while the drive is away.
- Drives attached to another Trillium unit (planned with multi-unit setups).
