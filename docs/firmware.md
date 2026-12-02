<!-- Copyright (C) 2026 Paul Lambert. SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Board firmware

Trillium Base can update the firmware of a Trillium board plugged into it over USB, from the
console (**Firmware** page) or the command line, without anyone at a keyboard of another
machine. Today that board is the Seeed XIAO nRF52840 Sense running the Trillium firmware
(Adafruit-derived UF2 bootloader, SoftDevice S140 7.3.0).

## The shared crate: `tbase-firmware`

All of the logic lives in `rust/crates/tbase-firmware`, a small portable crate with no
service or web dependencies (serde, serde_json, toml only). It runs on the Pi 5 and is meant
to be reused on ZPOD (Pi Zero / Zero W, armv6/armv7) to update boards there. Front ends are
thin:

| Front end | Where | How it reaches the hardware |
|---|---|---|
| Firmware page | console, `#firmware` | tbased → crate (HELLO from the device manager's cache; ACTION 6 and the post-update HELLO live) |
| `trillium-base firmware …` | the Base | tbased API (`/api/v1/firmware/*`), so the console sees every update; `fetch --file` and `inspect` run locally |
| `tbase-fw …` | any Linux box (ZPOD) | crate directly: sysfs, `/proc`, `aseqdump`/`aseqsend`, `mount` (through `sudo -n` unless root) |

Nothing in the crate assumes Trillium Base paths: the front end passes `Paths` (images,
backups, private mount points) and a board allow-list. tbased uses `~/.local/share/trillium-base/firmware/`
(backups in `backups/`, private mounts under `$XDG_RUNTIME_DIR/trillium-base-firmware/`);
`tbase-fw` defaults to `$XDG_DATA_HOME/trillium/firmware/` or `--dir DIR`.

### Board allow-list (`boards.toml`)

`rust/crates/tbase-firmware/boards.toml` is built in. A Base reads
`~/.config/trillium-base/firmware-boards.toml` instead when it exists; `tbase-fw` takes
`--config FILE`. Each `[[board]]` gives the running USB ids, the bootloader's USB ids, how to
reach the bootloader (`sysex-action6` or manual), a `[board.uf2]` profile (Board-ID, chip
family, application window, RAM range, SoftDevice) and an optional `[board.source]` (CI repo,
workflow, artifact). Shipped entries:

| Board | USB ids | Flashable |
|---|---|---|
| Trillium (XIAO nRF52840 Sense) | running `1209:0003`, `1209:0002`; bootloader `2886:0045`; Board-ID `nRF52840-SeeedXiaoSense-v1` | yes |
| Trillium Zero (Nordic `1915:1025`) | `1915:1025` | **no**: shown read-only, never flashed |

A USB device that is not listed is never touched. `1209:000x` are pid.codes test ids, so a
running board only counts as a Trillium once it answers the configuration SysEx HELLO.

## Safety rules

The image rules are those of the Trillium repository's `tools/xiao_uf2.py` (vendored here as
`tools/xiao_uf2.py`, from nymble/trillium `bc654ee`) and of the Trillium app
(`TrillKit/UF2.swift`, `FirmwareInstall.swift`), ported rule for rule:

- well-formed 512-byte UF2 blocks numbered 0..n-1, payload ≤ 476, file ≤ 2 MiB;
- every main-flash block typed with the board's family (nRF52840 `0xADA52840`); untyped
  blocks refused; a bootloader image (`0xD663823C`) is **always** refused;
- every byte inside the application window `0x27000..0xEC000` (after MBR + SoftDevice,
  before storage and the bootloader at `0xF4000`);
- vector table at `0x27000`: stack pointer in RAM `0x20000000..0x20040000`, Thumb reset
  vector inside the application.

Fixed in code, whatever the config says: the bootloader family is refused, the window must
start after the MBR and end before the bootloader (and at `0x27000` or later with S140 v7).

Before and during a write:

1. the board is allow-listed with `flashable = true`; a running board answered HELLO;
2. the image passes the rules above; a downgrade needs *allow downgrade* (a restore is one);
3. **explicit confirmation**: the console's dialog (type *install* / *restore*) or `--yes` on
   the CLI. Through the API the caller must send the plan's `confirm_code` (first 8 hex
   digits of the image's SHA-256), so a confirmation only ever applies to the image shown;
4. ACTION 6 over the configuration SysEx (USB MIDI cable 1, ALSA sequencer) restarts the board
   into its bootloader (firmware 0.6+, HELLO capability `0x40`). Older firmware: double-tap
   RST to GND (or double-press RESET); the page says so;
5. the drive must belong to a USB device with a bootloader id **on the same USB port**, be
   ≤ 128 MiB, and its `INFO_UF2.TXT` must name Board-ID `nRF52840-SeeedXiaoSense-v1` and
   SoftDevice S140 7.3.0. It is mounted privately (0700 directory, `nosuid,nodev,noexec,sync`)
   only for the update;
6. `CURRENT.UF2`, `INFO_UF2.TXT` and an application-only restore image are saved first. No
   backup, no write;
7. optional second check: `python3 xiao_uf2.py inspect IMAGE` must pass when the tool is
   installed next to the images (the install script puts it there);
8. after the write the drive is unmounted, and the board must come back on the same port and
   report the image's version over HELLO.

## Getting images

- **CI build** (latest successful `CI` run on `nymble/trillium` main, artifact
  `xiao-sense-fw-unvalidated-on-hardware`): needs `gh` signed in as an account that can read
  the repository. The Base has no `gh`, so on the Mac run `sh scripts/fetch-firmware.sh`: it
  downloads the artifact, checks `SHA256SUMS`, reads the version from `Cargo.toml` at that
  commit, and copies it to the Base (`firmware fetch --file … --version … --commit …`). It
  never flashes.
- **Published release** (public, curl): *Get latest release* or `firmware fetch --release`.
- **A file**: upload on the page, or `firmware fetch --file F.uf2 [--version X.Y.Z]`.

Stored images are `xiao-sense-fw-<version>-g<commit>.uf2` with a `.json` manifest (version,
board, sha256, commit, source). Refused images are not kept.

## Console: Firmware page

Plug a board in: it appears with installed and latest version (same comparison as the app:
up to date, update available, newer than the images here). **Upgrade to X.Y.Z** shows the
plan (steps, warnings, image hash), asks for the typed confirmation, then shows each step live
(bootloader, drive, backup, write, restart, verify) and the result. **Restore previous**
writes the newest backup's application-only image the same way. Images, backups and the
allow-list are listed below. The Devices page keeps its summary card.

## Command line

```text
trillium-base firmware list                      boards on USB: installed vs latest, flashable or why not
trillium-base firmware images | backups
trillium-base firmware fetch --release | --file F.uf2 [--version X.Y.Z] [--commit SHA]
trillium-base firmware inspect F.uf2             read-only check (exit 1 if refused)
trillium-base firmware flash [IMAGE|latest] [--port 3-1] [--allow-downgrade] [--dry-run | --yes]
trillium-base firmware restore [BACKUP] [--port 3-1] [--dry-run | --yes]
trillium-base firmware job                       progress / result of the last update (JSON)
```

Without `--yes`, `flash` and `restore` print the plan and write nothing. Add `--json` for
machine-readable output (scripts and AI agents use the same commands). `tbase-fw` takes the
same commands for a machine without tbased.

API: `GET /firmware/boards`, `POST /firmware/fetch`, `POST /firmware/upload?name=`,
`POST /firmware/plan`, `POST /firmware/flash`, `GET /firmware/job` (and the older
`GET /firmware`, `POST /firmware/check`, `POST /firmware/update`).

## Status on the lab unit (2026-12-01)

- The XIAO was updated once by hand (owner-approved) to the CI build of nymble/trillium
  `bc654ee` (version 0.8.0, renamed USB strings: manufacturer `M-of-N`, product `Trillium`,
  ports `Trillium MIDI 1/2`). Its previous image is backed up and restorable from the page.
- The tool itself has not written any board yet: tested with dry runs, image inspection and
  board detection only.
