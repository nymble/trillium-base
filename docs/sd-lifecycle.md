<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# SD card lifecycle and reliable operation

An SD card wears out and fails without warning. This page says how Trillium Base keeps writes
off it, how it stays able to boot when it fails, and how to replace one. Status 2026-12-11.
Measurements are from the reference unit (32 GB card, Raspberry Pi 5, up 3 days).

## Principle

1. **The SD card is a boot and rescue medium, not a data disk.** With an NVMe drive it is only the
   fallback ([install-and-first-boot.md](./install-and-first-boot.md#4-optional-move-the-system-to-nvme)).
2. **Anything written often or large lives off the SD card:** on the NVMe `/data`, on an
   attached drive, or in RAM.
3. **Everything on the SD card can be rebuilt** from the release image plus a small backup.

## Where things are written

| Data | Today (SD only) | With NVMe | Rule |
|---|---|---|---|
| System, kernels | SD `/`, `noatime` | NVMe slot A (B for updates) | read-mostly |
| Knowledge graph: music index (36 MB + WAL), spoken index, catalog | SD `~/.local/state/trillium-base` | `/data/kg` | local ext4 only: SQLite WAL needs real file locks, so never on exFAT or a network share |
| Unit state: scenes, queue, drive status | SD `~/.config`, `~/.local/share` | `/data/var` | small, but frequent |
| Caches: cover art, music cache, sample downloads | SD `~/.cache` | `/data/cache` | evictable, with a size budget |
| Build output, toolchains, source trees | SD (6 GiB of Rust output was cleared 2026-12-11) | `/data/build` | development only; never on a production unit's SD |
| Recordings (WAV masters) | SD | `/data/recordings` or the attached drive | file them away, do not keep them on the SD |
| Music and libraries | SD 8.5 GiB, USB drive, NAS (read-only) | USB drive at `/data/tbase`, NAS | bulk media off the system disk |
| Logs | persistent journal, 164 MB, no cap | journal on NVMe, capped | see below |
| `/tmp` | RAM (tmpfs) | RAM | |
| Swap | zram 2 GiB, no swap file (the 1 GiB `/var/swap` was removed 2026-12-11) | same | never swap to SD |

Writes since the last boot (3 days) on the reference unit: about 4.9 GB to the SD card, from
`/sys/block/mmcblk0/stat`. Re-measure whenever behaviour changes (command below).

## Wear reduction checklist

| Measure | State |
|---|---|
| `noatime` on `/` | in place |
| zram swap, no swap file | in place |
| `/tmp` in RAM | in place |
| Library and indexes on local ext4, bulk media on drives | partly: music still on the SD card (move planned) |
| Persistent journal, **size cap** | cap proposed, not shipped (snippet below) |
| Caches and build output off the SD card | NVMe `/data` once fitted; cleaned by hand until then |
| `fsck.repair=yes` on the command line, ext4 journal | in place |
| `nofail` on `/data` so a missing drive never blocks boot | in the `tbase-nvme` copy |
| A/B system slots, update to the idle slot, switch by boot flag | slots laid out by `tbase-nvme`; update logic planned ([updates.md](./updates.md)) |
| Read-only root (immutable-style system, state in `/data`) | planned, after A/B |

Proposed journal cap (`/etc/systemd/journald.conf.d/20-trillium-cap.conf`):

    [Journal]
    Storage=persistent
    SystemMaxUse=50M
    SystemKeepFree=1G

## Keeping the SD card as a rescue medium

- After the NVMe is the boot disk, the SD card is no longer written, so it ages slowly but
  **goes stale**. Refresh it with the same release image after each system update (reflash, then
  restore the small backup below), and boot it once to confirm it reaches the console.
- Label the card with the release version and date. Keep one spare card flashed the same way.
- The bootloader tries NVMe first and falls back to the SD card when the NVMe does not boot
  (`BOOT_ORDER=0xf416`). If a unit boots from the SD card unexpectedly, `tbase-nvme status` says so.

## Health checks (read-only)

    findmnt -no OPTIONS /                           # must say rw; ro means the kernel remounted it after errors
    dmesg | grep -iE 'mmc[0-9]|I/O error|EXT4-fs (error|warning)'
    vcgencmd get_throttled                          # 0x0; undervoltage corrupts writes
    systemctl --failed
    awk '{printf "%.0f MB written since boot\n", $7*512/1e6}' /sys/block/mmcblk0/stat
    sudo dd if=/dev/mmcblk0 of=/dev/null bs=4M status=progress    # full read, finds unreadable blocks

Most SD cards report no wear counter, so judge by errors and by age.

**Signs of wear, replace the card when you see any:**
- the root file system remounts read-only, or `fsck` finds repeated errors at boot;
- `mmc` timeouts or `I/O error` in the kernel log;
- boots that hang, or take much longer than before;
- writes that stall (the console freezes while saving) or a full read test that fails or slows;
- the card is over about two years old in 24/7 use, or the unit lost power often.

Buy a high-endurance or industrial card from a known maker (A1 or A2 class, 32 GB or more) and
keep 20 % or more of it free: wear levelling needs free space. After the 2026-12-11 cleanup the
reference card is 75 % full.

## Backup and mirroring

The IT Department owns backup schedules and targets. What has to be protected:

| What | Where | Note |
|---|---|---|
| Rescue image of a known-good SD card | file with `.sha256` | made with the card in a reader on another computer, so the file system is quiet: `dd if=<card> of=rescue-<date>.img bs=4M`, then `xz` |
| Unit identity and settings | `~/.config/trillium-base` (holds the console token: keep private) | tiny; back up encrypted |
| State | `/data/var` or `~/.local/share/trillium-base` | scenes, playlists, drive registry |
| Knowledge graph | `/data/kg` or `~/.local/state/trillium-base` | rebuildable by a library scan, but slow: back up |
| Library media | NAS, USB drive | not the SD card's job |
| Recordings | `/data/recordings` | file to an archive |

Mirroring: the NVMe system and the SD rescue card are two copies of the system, refreshed by
`tbase-nvme sync` (SD to NVMe) and by reflashing the release image (to the SD card). Take the NAS and
drives as read-only sources unless a task says otherwise.

## Replace the SD card

1. Stop playback. Note `tbase-nvme status` and the release in `/etc/trillium-release`.
2. Back up `~/.config/trillium-base`, the state and the knowledge graph (table above), or confirm the
   NVMe holds them.
3. Power off. Flash the release image to a new card (needs the owner's OK), add the SSH key as in
   [image.md](./image.md), boot with Ethernet.
4. Restore the config and state, then check: console on 8410, Katana present, library counts as
   before, `tbase-bench` not worse. With an NVMe system the new card is just the fallback: no
   restore is needed for it to boot.
5. Keep the old card until the new one has run for a week, then wipe it before disposal.
