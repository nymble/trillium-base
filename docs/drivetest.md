<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Drive tests with human prompts (PL-31)

The drive manager (docs/storage.md) has unit tests for its state machine, but some things
only a person at the unit can try: pulling a cable, plugging a damaged stick in. The drive
test walks you through each case step by step. It tells you what to do ("Unplug the drive
now"), waits for and detects each event from what the unit reports, checks the result and
writes a report.

## Rules the tool follows

- **It never formats a drive and never writes a file to one.** There is no format step anywhere.
  The only things it does to a drive are the drive manager's own operations: attach (check, then
  mount), the read-only check, eject, repair (only after you type the drive's name), and, for NTFS,
  registering the drive read-only under a temporary name and forgetting it again.
- **5TB_01 is never used.** A drive whose name or file-system label is 5TB_01 (ignoring case and
  punctuation) is refused for every case, by the console, the CLI and the API. More names can be
  protected with `TBASE_DRIVETEST_PROTECT=name1,name2` in the tbased environment.
- **You confirm the drive.** Starting needs the drive's name typed again, because the test
  ejects and unplugs it and stops anything playing from it.
- **Repair asks twice.** It runs the read-only check first, and only if that finds problems does it
  ask you to type the drive name before it rewrites anything.
- One test at a time. A test can be aborted at any moment.

## Cases

| Case | What it does | The drive you need |
| --- | --- | --- |
| `unplug` | Attaches the drive, asks you to pull the cable without Eject, checks that the unit shows it as removed, asks you to plug it back in, checks that it is checked and mounted again, then runs a read-only check. A dirty result after the pull is reported as a note, not a failure | A registered drive; a spare is best |
| `failed-check` | Runs the read-only check and expects problems, then ejects and attaches again and checks the mount follows the result: a damaged read-write drive must come up read-only (read-only fallback), never writable | A registered spare with a damaged file system |
| `repair` | Check (must find problems), you type the drive name, repair, the unit mounts it again, check again (must be clean) | The same kind of damaged spare |
| `exfat` | Attach, check (clean), eject, "Unplug the drive now", "Plug it back in", back online, check (clean) | A registered exFAT drive |
| `ext4` | The same as `exfat` | A registered ext4 drive |
| `ntfs` | Registers the drive read-only under a temporary name, expects the unit to refuse to mount it (NTFS is not supported) and never mount it writable, then forgets it | An NTFS drive that is plugged in but not registered |

A result is **PASS**, **FAIL**, **INCONCLUSIVE** (the drive was not suitable, for example the
failed-check case on a drive that is not damaged, so nothing was proven) or **ABORTED**.

### Making a damaged spare

Use a spare stick whose files you do not need, on a computer, not on the unit: start copying a
large file to it and pull the cable in the middle, or format it and damage it with the computer's
own tools. Then confirm the computer's check (`fsck`/Disk Utility) reports problems before you
bring it to the unit. Register it on the unit read-write for `failed-check` so the read-only
fallback is exercised.

## Using it

Console: **Settings > Drive tests**. Pick the case and the drive, type the drive's name, press
Start, and follow the instruction shown. The step list fills in as it goes; reports are listed
under the card.

Command line (on the unit or any paired computer):

```
trillium-base drivetest list                 # the cases and the drives you can use
trillium-base drivetest run exfat usb-ex     # start it and follow it, with prompts
trillium-base drivetest run repair spare-1   # asks you to type the drive name to start
trillium-base drivetest status               # the running or last test
trillium-base drivetest abort                # stop it
trillium-base drivetest reports              # recent reports
trillium-base drivetest report [ID]          # print one (the newest by default)
```

`run` prints each instruction as a line starting `>>>`, then waits while the unit detects what
you did (`(waiting for the drive to be unplugged)`), prints each result as `[ok  ]`, `[FAIL]` or
`[note]`, and ends with the report. The exit status is 0 for a pass and 1 for anything else.
`--confirm NAME` supplies the drive name without the question; `--json` is available on the
read-only commands.

API: `GET/POST /api/v1/storage/drivetest`, `POST .../confirm`, `POST .../abort`,
`GET .../reports/{id}`.

Reports are kept on the unit, not on any drive, in `~/.local/share/trillium-base/drivetests/` as a
`.txt` (read it) and a `.json` (the steps and the log with times).

## When to run it (checklist)

Run the whole set once on the lab unit, and again when any of these happens:

- [ ] Before a beta is called stable, and before an SD image is published.
- [ ] After a change to the drive manager (`storage.rs`, `tbase-storage-helper`, the udev or
      sudoers rules) is deployed to the lab unit.
- [ ] After a kernel change or a Raspberry Pi OS upgrade on the lab unit (USB and file-system
      drivers can change behaviour; the Trillium RT kernel went in on 8 December 2026).
- [ ] When a new kind of drive, enclosure or hub is going to be sold or recommended.
- [ ] When a user reports a drive that was corrupted, not remounted, or "stuck".

Before you start:

- [ ] Nobody is listening. The `exfat` and `ext4` cases eject the drive; if the drive is the
      library drive (`/data/tbase`) the library goes offline until it is back.
- [ ] Use spare drives for `unplug`, `failed-check` and `repair`. Never 5TB_01.
- [ ] Have these ready: one exFAT drive and one ext4 drive (registered), one damaged spare
      (registered), one NTFS drive (not registered). The `ntfs` case needs it plugged in already.
- [ ] You are at the unit with the console or a shell open. Allow about 5 minutes per case.

Suggested order: `ext4`, `exfat`, `unplug`, `failed-check`, `repair`, `ntfs`. Keep the printed
reports with the release notes. A FAIL is a bug to fix; an INCONCLUSIVE means swap the drive and
run it again.
