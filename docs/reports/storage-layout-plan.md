<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Trillium Base storage layout plan (pilab)

> **Update 2026-12-11.** Quick wins 1-3 of section 6 are done on the lab unit (apt cache, the unused swap file and the Rust debug build output: root went from 0.9 GiB to 7.1 GiB free). The NVMe Base and a 500 GB drive are ordered. Built since: the IRQ steering for NVMe/PCIe (kernel/irq-affinity.sh), the provisioning tool (bin/tbase-nvme, stages 4-6) and the guides [hardware](../hardware.md), [install-and-first-boot](../install-and-first-boot.md) and [sd-lifecycle](../sd-lifecycle.md). The tool's default layout uses the sizes from section 2.2 (boot 512 MiB, slots 12 GiB), configurable with --boot-size and --root-size. The rest of this report is the 2026-12-08 plan as written.

2026-12-08. Plan only. Every check on the Pi was read-only (`lsblk`, `df`, `du`, `dpkg-query`,
`apt-get -s`, `smartctl`, reading config files). Nothing on the Pi, the drives or the NAS was changed,
nothing was flashed or imaged, and nothing was bought. Sizes are MiB as reported by `du -xB1M` and
`df -BM`, measured on pilab at about 17:15-17:40 PT on 2026-12-08.

## Summary

- **Root is 97 % full (1,026 MiB free of 29 GiB), but the operating system is not the cause.** About
  20 GiB of the 26.6 GiB used is data, build output and caches in `/home/lab` and `/var` that belong on
  an attached drive or can be rebuilt.
- **Top recommendation:** do the no-cost cleanup and move the bulk data first (root goes from about
  1.0 GiB free to about 18 GiB free, no purchase). Then, if the owner wants a real SSD for the knowledge graph,
  add a **Pimoroni NVMe Base under the Pi** with a 500 GB NVMe, partitioned like ZPOD's A/B Buildroot image:
  boot, system A, system B, and a `/data` partition that holds the indexes and catalog. The underside base
  leaves the GPIO header, and so the Katana DAC stack, untouched.
- **The 1 TB drive at `/data/tbase` is a 5,400 rpm hard disk** (Seagate/Samsung SpinPoint M8, USB 3), not an
  SSD, and it is **exFAT mounted `noexec`**. It suits media, but not SQLite indexes or build output.
- **RAM is not a constraint:** pilab is a Pi 5 with 16 GB (the largest model), 14 GiB available, and swap
  is unused.

## 1. What uses root space now

| Device | Medium | Mount | Size | Used | Free | Use |
|---|---|---|---|---|---|---|
| `mmcblk0p1` | SD card, FAT32 `bootfs` | `/boot/firmware` | 512 MiB | 164 MiB | 341 MiB | 33 % |
| `mmcblk0p2` | SD card, ext4 `rootfs` | `/` | 29.3 GiB | 27,204 MiB | 1,026 MiB | 97 % |
| `sdb1` | 1 TB 2.5" HDD, USB 3, exFAT label `4_1TB`, UUID `6B0F-5BBD` | `/data/tbase` | 931.5 GiB | 5,974 MiB | 947,864 MiB | 1 % |
| NAS `Media` share | CIFS, read-only (`tbase-ro`) | `/mnt/net/nas-music` | 22 TB | 9.9 TB | 13 TB | 45 % |

The SD card uses an MBR (dos) partition table with two partitions: 512 MiB boot and the rest root. The
1 TB drive passed its SMART health check (12,512 power-on hours, 0 reallocated sectors).

### Breakdown of the 27,204 MiB on root

| Group | Path | MiB | Kind | Proposed home |
|---|---|---|---|---|
| Music on the SD card | `/home/lab/Music` (769 indexed files, source `local`) | 8,554 | media | attached drive |
| Rust build output | `~/.cache/trillium-base/target` (debug 4,979, release 1,199) | 6,178 | rebuildable cache | attached SSD, or clean debug |
| apt download cache | `/var/cache/apt` | 1,279 | rebuildable cache | delete |
| Swap file | `/var/swap` (loop device set up, not active; zram 2 GiB is the active swap) | 1,037 | unused | delete |
| Source trees | `/home/lab/src` (cabbage2 852, pyatv-venv 73, six old `trillium-base*` trees about 50) | 1,000 | development | attached drive |
| Recordings | `~/.local/share/trillium-base/recordings` (2 WAV masters) | 585 | user data | attached drive, then archive |
| Rust toolchain | `~/.rustup` 505, `~/.cargo` 185 | 690 | development | keep, or attached SSD |
| Sample downloads | `~/.cache/trillium-base/samples-dl` (archives) | 497 | rebuildable cache | attached drive |
| Installed sample libraries | `~/.local/share/trillium-base/library` (samples 428, AKWF 18) | 446 | content | keep local (loaded by the synth) |
| Inventory dumps | `/home/lab/rescue` (`inventory.tsv` 241, `inventory-1208.nul` 169) | 392 | working files | attached drive |
| Music caches | `~/.local/share/trillium-base/cache/music` 151, `~/.cache/trillium-base/music-art` 150 (art for 2,470 items) | 301 | cache | attached drive (art can be rebuilt) |
| Old binaries | `~/.local/bin` (several `tbased.*` and `pilabd.prev` copies) | 118 | rollback copies | keep `.prev`, archive the rest |
| Journal | `/var/log/journal` | 117 | logs | keep on root, cap it |
| Demo music | `~/.local/share/trillium-base/music/demo` | 81 | content | attached drive |
| **Music index (knowledge graph)** | `~/.local/state/trillium-base/music/library.sqlite` 36 + WAL 12 | 48 | **index** | **local SSD** |
| Release bundles | `~/.cache/trillium-base/rel-0.4.0-beta.{2,3}` | 56 | rollback copies | keep the latest only |
| Operating system | `/usr` 5,266 (incl. 6 kernel module trees, 194), `/var/lib` 234 | about 5,500 | OS | root |
| Boot files | `/boot/firmware` (4 kernels and initramfs pairs, `backup-20261208` 28) | 164 | OS | boot partition |

Six kernel trees are installed: stock 6.18.50 (2712 and v8), stock 6.18.60 (2712 and v8), stock RT 6.18.60,
and `6.18.60-trillium-rt+` (running). `apt-get -s autoremove` (simulation only) would remove the two 6.18.50
kernels and their headers, about 230 MiB.

**Takeaway:** media (8.6 GiB), build output (6.2 GiB), caches and swap (about 3.2 GiB) and development
trees (1.7 GiB) make up about three quarters of root. The indexes are tiny (48 MiB).

## 2. Target layout

The idea, matching the owner's direction: **the main drive (root) holds only the system; the knowledge graph
(catalog and indexes) sits on fast local storage that is always attached; the items it points to can be on
attached drives, the NAS or cold storage.**

### 2.1 Interim layout (no new hardware)

Keep the SD card as it is and use the 1 TB drive for bulk data. Do not split the SD card: taking space
from a 29 GiB root to make a `/data` partition needs the card to be rewritten or shrunk offline, which is an
image/flash operation and needs the owner's OK. There is no need, because the bulk data leaves root anyway.

| Mount | Device | Holds |
|---|---|---|
| `/boot/firmware`, `/` | SD card | system only |
| `/data/tbase/media/music` | 1 TB HDD | the 8.4 GiB from `/home/lab/Music`, demo albums |
| `/data/tbase/recordings` | 1 TB HDD | recordings, until filed to an archive |
| `/data/tbase/dev/{src,rescue,samples-dl,build}` | 1 TB HDD | source trees, inventory dumps, downloaded archives (build output only if `noexec` is lifted, see 2.3) |
| `~/.local/state/trillium-base` | SD card (local) | Music index and other indexes, until an SSD exists |

### 2.2 Target layout with an NVMe SSD (ZPOD-aligned)

Use the ZPOD Buildroot A/B layout (4 primary partitions on MBR), scaled to the Pi 5 and a full
Raspberry Pi OS:

| # | ZPOD Buildroot A/B | Trillium Base on NVMe (proposed) | Mount | File system |
|---|---|---|---|---|
| 1 | boot, FAT32, 64 MB | boot, 512 MiB (as on the SD card today; holds several kernels and initramfs files) | `/boot/firmware` | FAT32 |
| 2 | system A, squashfs, 256 MB | system A, 12 GiB (OS today about 5.5 GiB, plus room for updates) | `/` | ext4 (read-only later) |
| 3 | system B, squashfs, 256 MB | system B, 12 GiB (A/B updates) | none until used | ext4 |
| 4 | `/data`, ext4, rest of card | `/data`, rest of the SSD (about 470 GiB on 500 GB) | `/data` | ext4, `noatime`, `nofail` |

Proposed `/data` layout on the SSD (the names follow ZPOD's `/data/media` and `/data/var`, and
Trillium Base's existing `~/.local/...` layout):

```text
/data/
  kg/                 knowledge graph: indexes and the catalog copy (always local, on the SSD)
    music/library.sqlite
    spoken/           spoken index and manifest cache
    comics/ books/    later, Comics and Books indexes and thumbnails
    catalog/          copy of the Librarian's exported catalog (checked by checksum and schema version)
  var/                unit state: scenes, playlists, queue, drive status (volumes-status.json)
  cache/              evictable caches with a budget: music cache, cover art
  recordings/         new recordings (masters), until filed to an archive or the attached drive
  media/              small local content the synth loads: installed sample libraries, demo albums
  build/              cargo target dir, toolchains (development only)
  logs/               optional: persistent journal (117 MiB today, already small)
```

The tbased drive registry (`storage.toml`) keeps drives by **filesystem UUID** (today `6B0F-5BBD` for the
1 TB drive). The Librarian's `library.yaml` gives each volume a stable **volume id**, `tier: hot|cold` and a
role (master/mirror/staging). The two stay separate, as agreed in `shared-library-comics-plan.md`: tbased
binds a registered drive to a volume id but does not merge the keys. The knowledge graph in `/data/kg`
stores volume id + relative path for each item, so it does not depend on where a volume is mounted and keeps
working when the volume is unplugged or cold.

### 2.3 Where each kind of file goes

| Kind | Examples (today) | Target | Why |
|---|---|---|---|
| System | `/usr`, `/etc`, kernels | root (system A/B) | replaceable by an update |
| Knowledge graph | Music index 48 MiB, Spoken index, catalog export, later Comics/Books | **`/data/kg` on local SSD** (SD until then) | always attached, fast, small; SQLite in WAL mode needs a local file system with working locks |
| Unit state and config | `~/.config/trillium-base`, scenes, drive status | `/data/var` on SSD (SD until then) | survives system updates and slot changes (ZPOD keeps this on `/data`) |
| Caches | music cache, cover art, sample downloads, apt, cargo target | `/data/cache` or `/data/build` on SSD; apt cache deleted | rebuildable; budget against free space |
| Local media | `~/Music` 8.4 GiB, recordings 585 MiB, demo albums | attached 1 TB drive | bulk data off the main drive |
| Attached library | Spoken on `/data/tbase` 5.8 GiB | 1 TB drive (unchanged) | |
| Remote | NAS `Media` (17,294 indexed music holdings, books, audiobooks) | NAS, read-only | |
| Cold | 5TB_01 and other unplugged volumes | stays where it is; the graph lists it as cold | |

**Two limits of the 1 TB drive:**
- It is a **5,400 rpm HDD**. Fine for streaming audio and large files, slow for many small random reads
  (SQLite, thumbnails).
- It is **exFAT mounted `noexec,nosuid,nodev`**. Programs and build outputs stored there cannot run, and
  exFAT has no Unix permissions or symlinks. The earlier shared-library note suggested putting indexes on
  the 1 TB drive; with the owner's direction and these limits, indexes should stay on local ext4 (SD now, SSD
  later).

## 3. How this matches ZPOD

Sources on the Mac mini: `~/cb/projects/zpod/docs/STORAGE.md` (Pi OS image, M5 layout),
`~/cb/projects/zpod/docs/AB-UPDATES.md` and `~/cb/projects/zpod/buildroot/board/zpod/genimage.cfg.in`
(Buildroot A/B image, branch `test8`).

| | ZPOD Pi OS (M5) | ZPOD Buildroot A/B | Trillium Base pilab today | Trillium Base target |
|---|---|---|---|---|
| Table | MBR, 3 partitions | MBR, 4 partitions | MBR, 2 partitions | MBR, 4 partitions on NVMe |
| Boot | FAT32 512 MiB | FAT32 64 MB | FAT32 512 MiB | FAT32 512 MiB |
| System | ext4, fixed (rootfs + 30 % + 512 MiB, at least 3 GiB) | squashfs A and B, 256 MB each, read-only | ext4, whole card, read-write | ext4 A and B, 12 GiB each |
| Data | ext4 `zpoddata`, grown to the end of the card at first boot | ext4 `zpoddata` p4, rest of card, never written by an update | none (data sits in `/home/lab` on root; drives under `/data/tbase`) | ext4 `/data`, rest of the SSD |
| Why ZPOD changed | on a 128 GB card the old layout put 120 GB of music on root | update the system without touching `/data` | pilab has the same problem: 8.4 GiB of music on root | same fix |

What to take from ZPOD:
1. **Fixed small root, data on its own partition.** A full data partition cannot fill root, and the system
   can be replaced without touching data.
2. **`/data` is `nofail`.** The ZPOD still boots if `/data` is missing. Trillium Base already follows this
   rule for drives ("The unit always starts, with or without its drives attached").
3. **Stable paths through bind mounts.** ZPOD bind-mounts `/data/media` on `/srv/zpod/media`. Trillium Base
   can do the same so `~/Music` keeps working after the files move (section 5).
4. **Grow `/data` once at first boot** (`zpod-data-grow`), with no `resize` in `cmdline.txt`.
5. **A/B slots with `/data` shared.** `docs/roadmap-base.md` already plans A/B with tryboot for the first
   image. The 4-partition layout above leaves room for it without another repartition.

Differences: ZPOD's squashfs systems are about 256 MB; Trillium Base runs Raspberry Pi OS with audio
engines, so each system slot needs about 12 GiB. ZPOD's `/data` is on the SD card; for pilab it should be on
an SSD.

## 4. Upgrade options

Prices are list or reseller prices found on 2026-12-08; SSD prices rose sharply during 2026, so check
before buying. Nothing was bought.

| Option | Price | Link | Fit with the Katana DAC | Notes |
|---|---|---|---|---|
| **Pimoroni NVMe Base** (underside) + 500 GB NVMe 2280 | Base $14.00 (Pimoroni), $18.95 (PiShop US); 500 GB drive about $95-110 (Kingston NV3 500 GB $95-109, WD Blue SN580 500 GB about $110) | https://shop.pimoroni.com/products/nvme-base , https://www.pishop.us/product/nvme-base-for-raspberry-pi-5-nvme-base/ | **Best.** Mounts under the Pi, no GPIO connection, top and GPIO stay free for the Katana | Takes 2230-2280 drives. Adds depth under the Pi; a standard case may not close. Keep it clear of any surface the Pi sits on |
| Raspberry Pi M.2 HAT+ (top) + NVMe 2230/2242 | HAT+ $12 list (Compact $15) | https://www.raspberrypi.com/products/m2-hat-plus/ | Possible but awkward. The HAT+ has a pass-through 40-pin header and uses only the ID pins (GPIO 0/1) plus power, but the Katana would have to stack above it, with a longer stacking header. The Katana is itself a stack of boards | One forum report of a DAC + M.2 HAT stack not starting turned out to be the power supply. The HAT+ ID EEPROM can clash with another HAT's EEPROM |
| USB 3 SSD (ext4) | Samsung T7 500 GB about $110 | retailer listings | No effect on GPIO | No opening the stack. USB boot depends on the enclosure; some adapters (RTL9210, JMicron) are known to be unreliable. Shares a USB 3 controller with the 1 TB drive |
| Official Raspberry Pi SSD 256/512 GB | $145 / $165 at PiShop US (Nov 2026), out of stock | https://www.raspberrypi.com/products/ssd/ | needs an adapter | Not recommended at current price and stock |
| More RAM | Pi 5 16 GB board $385 (raised 2026-11-02) | https://www.raspberrypi.com/news/price-rises-for-some-16gb-raspberry-pi-products/ | n/a | **Not needed.** RAM is soldered; pilab already has 16 GB, 14 GiB available, zram swap unused |
| No purchase | $0 | | | Cleanup and moving data (section 6) frees about 15 GiB on root |

### RT kernel and NVMe boot

- The running kernel `6.18.60-trillium-rt+` (PREEMPT_RT) has **NVMe built in**: `CONFIG_NVME_CORE=y`,
  `CONFIG_BLK_DEV_NVME=y`, `CONFIG_PCIE_BRCMSTB=y` (from `/proc/config.gz`). No extra module or initramfs
  change is needed for the driver.
- The bootloader is dated 2025-08-28 (NVMe boot has been supported since late 2023). `BOOT_ORDER=0xf461`
  tries SD first, then NVMe, then USB. Booting from NVMe means changing it to `0xf416` (NVMe first, SD as
  fallback), which is a bootloader (EEPROM) setting. **Bootloader change: needs the owner's OK.**
  `rpi-eeprom-update` reports an update available; not needed for this and not applied.
- **Katana:** the overlay `dtoverlay=allo-katana-dac-audio` is in `config.txt`. The underside NVMe Base does
  not touch the GPIO header. With a top M.2 HAT+, check that the Katana is detected (card `Katana` in
  `aplay -l`) after stacking.
- **Latency:** the NVMe controller adds a PCIe interrupt. `irq-affinity.service` steers USB and network IRQs
  off CPU 3 today; it would need to cover the NVMe IRQ too. Remeasure with `tbase-bench` after fitting,
  the same way as the kernel trial.
- exFAT is a module (`CONFIG_EXFAT_FS=m`); the 1 TB drive keeps working from an NVMe-booted system.

## 5. Safe migration sequence, with rollback

Each stage is separate and can be rolled back on its own. Stages 1-2 need no new hardware.

**Stage 0. Baseline (read-only).** Save `df -BM`, `lsblk -f`, `du` of the paths in section 1 and a copy of
`storage.toml`, `sources.toml` and `config.txt` to the Mac mini. Done for this plan.

**Stage 1. Quick wins and moving bulk data (proposals in section 6).**
1. Copy, do not move: `rsync -a "/home/lab/Music/" /data/tbase/media/music/`
   (the 1 TB drive is writable; it is registered `rw`). Compare file counts and sizes, and checksums for a
   sample.
2. Keep the original folder on the SD card, renamed `~/Music.moved-<date>`, and **bind-mount** the drive
   folder on `~/Music` (`mount --bind`), so the Music source `local` (`path = "~/Music"`) keeps working with
   no config change. A bind mount survives a restart only if it is in fstab or a mount unit; use
   `nofail`, so a missing drive never blocks boot (ZPOD does the same).
3. Only after the console shows the local albums playing from the drive for a few days, delete
   `~/Music.moved-<date>`.
- Rollback: unmount the bind, rename `~/Music.moved-<date>` back to `~/Music`. The originals were never
  deleted.
- Alternative without a bind mount: change the `local` source path in the console to the drive folder.
  That is a settings change and needs the owner's OK.

**Stage 2. Indexes stay local.** Leave `library.sqlite` and the Spoken index on the SD card until an SSD
exists. Do not put them on the exFAT HDD.

**Stage 3. Fit the NVMe Base (hardware, needs the owner's OK and a purchase).**
1. Power off. Fit the NVMe Base under the Pi. The Katana stays on top.
2. Boot from the SD card as usual (`BOOT_ORDER` unchanged). Check `lsblk` shows `nvme0n1`, the Katana card is
   present, and run `tbase-bench` for a latency comparison.

**Stage 4. Partition the NVMe (new, empty drive only; needs the owner's OK).**
Create the 4-partition layout from section 2.2 (boot 512 MiB FAT32, system A 12 GiB, system B 12 GiB,
`/data` the rest, ext4). Nothing on the SD card or the 1 TB drive is touched.

**Stage 5. Put the system and data on the NVMe.**
- Either copy the running SD system to system A (`rsync -aHAX`, then fix `PARTUUID`s in `fstab` and
  `cmdline.txt`), or build a fresh image onto system A. **Image builds and flashes need the owner's OK.**
- Copy the indexes and state to `/data/kg` and `/data/var` on the SSD; add bind mounts or config so tbased
  finds them at the same paths as today. Changing tbased's default paths is a code change for later.
- Rollback: the SD card is untouched and still first in the boot order, so removing the NVMe or leaving the
  boot order alone returns to today.

**Stage 6. Switch boot to NVMe (needs the owner's OK).**
Set `BOOT_ORDER=0xf416` (NVMe first, SD fallback). If the NVMe fails, the bootloader falls back to the SD
card. Keep the SD card in place as the rescue system until the NVMe has run for a while.
- Verify: console on port 8410 returns 200, Katana present, Music library shows the same counts (local 769,
  NAS 17,294), drives card shows the 1 TB drive online, latency within the kernel-trial numbers.

Playback: do every stage while nobody is listening, and leave playback as found.

## 6. Quick wins for space (proposals only, not done)

None of these were carried out. "Needs OK" marks anything that deletes user data or changes settings.

| # | Proposal | Frees (MiB) | Needs OK? |
|---|---|---|---|
| 1 | `apt-get clean` (download cache `/var/cache/apt`) | 1,279 | No: cache, downloaded again when needed |
| 2 | Remove the unused `/var/swap` (1 GiB, not active; zram is the swap) through the rpi-swap tool so it is not recreated | 1,037 | Low risk; confirm no one relies on file swap |
| 3 | `cargo clean` of the debug build output `~/.cache/trillium-base/target/debug` (keep release) | 4,979 | No for the unit; next debug build is slower |
| 4 | Copy `~/Music` (8.4 GiB) to the 1 TB drive and bind-mount it (stage 1) | 8,554 after the original is removed | Yes, before deleting the SD copy |
| 5 | Move `/home/lab/rescue` inventory dumps to the 1 TB drive | 392 | Yes (working files) |
| 6 | Move `~/.cache/trillium-base/samples-dl` archives to the 1 TB drive | 497 | No if the installed libraries stay |
| 7 | Move old source trees (`~/src/cabbage2` 852, old `trillium-base*` copies about 50) to the 1 TB drive | about 900 | Yes (development files) |
| 8 | Move recordings (585 MiB) to `/data/tbase/recordings` | 585 | Yes (user recordings) |
| 9 | `apt-get autoremove` of the two 6.18.50 kernels and headers | about 230 | Keep the stock RT 6.18.60 rollback kernel and the Trillium kernel |
| 10 | Keep only the latest release bundle and the `.prev` binaries in `~/.local/bin` | about 100 | Yes, if older rollback copies are wanted |

Items 1-3 alone free about **7.1 GiB** (root free goes from 1.0 GiB to about 8.1 GiB). Items 1-8 free about
**18 GiB**.

## 7. What needs the owner's OK

1. Deleting the SD copy of `~/Music` after it is copied to the 1 TB drive (and any move of recordings,
   rescue dumps or source trees).
2. Removing `/var/swap` and cleaning the debug build output, if the owner wants to approve even low-risk cleanup.
3. Buying an NVMe Base (or M.2 HAT+) and an SSD, and fitting it (power off, handling the Katana stack).
4. Partitioning a new NVMe drive, and any image build or flash.
5. Changing the bootloader boot order to NVMe first.
6. Any change to tbased's default index and state paths, or to the `local` Music source path.

## Sources

- ZPOD layouts: `~/cb/projects/zpod/docs/STORAGE.md`, `docs/AB-UPDATES.md`,
  `buildroot/board/zpod/genimage.cfg.in` (Mac mini).
- Trillium Base: `docs/storage.md`, `docs/library.md`, `docs/roadmap-base.md`, `docs/robustness.md`,
  `rust/crates/tbase-core/src/storage.rs` (Mac mini checkout `~/cb/projects/pilab`).
- Shared library and Comics: `/workspace/research/trillium-base/shared-library-comics-plan.md`.
- Hardware: Raspberry Pi M.2 HAT+ product page and brief (https://www.raspberrypi.com/products/m2-hat-plus/);
  Pimoroni NVMe Base (https://shop.pimoroni.com/products/nvme-base); Allo Katana manual pin table
  (https://www.manuallib.com/download/named/2f/allo-katana-user-manual.pdf); Raspberry Pi forum threads on
  stacking M.2 and DAC HATs (https://forums.raspberrypi.com/viewtopic.php?t=391210); SSD price survey,
  November 2026 (https://specpicks.com/reviews/best-ssd-for-raspberry-pi-boot-2026); Pi 5 price rise
  (https://www.raspberrypi.com/news/price-rises-for-some-16gb-raspberry-pi-products/).
