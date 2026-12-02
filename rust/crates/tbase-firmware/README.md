<!-- Copyright (C) 2026 Paul Lambert. SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# tbase-firmware

Portable firmware updater for Trillium USB boards with a UF2 bootloader. Shared by the
Trillium Base service (console Firmware page, `trillium-base firmware`), the stand-alone
`tbase-fw` command, and ZPOD (Pi Zero / Zero W). Dependencies: serde, serde_json, toml.

- `config`: the board allow-list (`boards.toml`) and `Paths` chosen by the front end
- `uf2`: image rules from nymble/trillium `tools/xiao_uf2.py`; application-only backups
- `version`: version compare, as in the Trillium app's `FirmwareInstall.swift`
- `usb`, `sysex`, `drive`: sysfs devices, HELLO / ACTION 6, private UF2 drive mounts
- `store`, `fetch`: images with manifests, backups, CI artifacts via `gh`
- `flash`: `scan`, `plan` (dry run), `flash` (confirmed write), `plan_restore`
- `cli`: the `tbase-fw` command line

See `docs/firmware.md` for the safety rules.
