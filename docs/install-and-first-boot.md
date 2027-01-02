<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Install and first boot

A reproducible path from nothing to a running Trillium Base unit: one image, one first-boot
flow, optional NVMe. Each step says what to do, how to check it, and how to undo it.
Status 2026-12-11: the image recipe is **not yet built or boot-tested** ([image.md](./image.md));
the NVMe tool was tested on a scratch loop device only, not on a real NVMe drive.

Rules for people and agents: flashing a card, building an image, changing the bootloader and
partitioning a drive each need the owner's explicit OK. User operations belong in the console
([storage.md](./storage.md)); the commands here are the developer and bring-up path.

## 1. Build or get the image

    ZPOD_SRC=/path/to/zpod TBASE_KERNEL_DEB=/path/to/linux-image-6.18.60-trillium-rt+_*.deb \
        sh image/build.sh /path/to/outdir

- Output: `trillium-base-<version>.img.xz` and `.sha256`. Details and prerequisites:
  [image.md](./image.md). The kernel .deb comes from `kernel/build-deb.sh`.
- `TBASE_KERNEL=stock` builds the stock RT kernel variant (rollback image).
- **Pass:** `shasum -a 256 -c` on the .sha256 file succeeds.

## 2. Flash one removable SD card

Raspberry Pi Imager, *Use custom*, the `.img.xz`. Use Ethernet. Provide an SSH public key as an
`authorized_keys` file on the boot partition (see [image.md](./image.md)); Imager customisation is not read.
No keys, passwords or tokens are in the image.

- **Pass:** the card boots; the unit names itself `tbase-xxxx` and shows a pairing QR on HDMI.
- **Undo:** reflash. Nothing else was touched.

## 3. First boot and first start

1. The first boot grows the root file system, creates host keys, the hostname and the console
   token (on this unit only).
2. Pair a browser (QR or `trillium-base pair --qr`) and open `http://tbase-xxxx.local:8410/`.
3. **Network approvals (decided 2026-12-08, setup step still to be built):** network features
   (for example AirPlay discovery, update checks, radio and metadata lookups) are on by default,
   but setup asks the user to approve each one with its default shown. Units that already exist
   are never asked. Every outbound call is listed in [NETWORK.md](./NETWORK.md); the policy is in
   [architecture/README.md](./architecture/README.md#13-offline-first-and-network-policy).
4. **Pass:** `curl -s http://tbase-xxxx.local:8410/api/v1/info` answers; `aplay -l` lists
   **Allo Katana**; `uname -r` ends in `trillium-rt+` and `cat /sys/devices/system/cpu/isolated` is `3`.

## 4. Optional: move the system to NVMe

Only when `tbase-nvme status` shows an NVMe drive. The SD card is never written; it stays the
rescue system. Nobody should be listening: do this with playback stopped.

    tbase-nvme status                                   # NVMe present? root is SD? DAC present?
    tbase-nvme plan --device /dev/nvme0n1               # dry run: checks and exact layout
    sudo tbase-nvme provision --device /dev/nvme0n1 --confirm nvme0n1
    # stop playback and tbased, then the final copy:
    sudo tbase-nvme sync --device /dev/nvme0n1 --confirm nvme0n1
    sudo tbase-nvme boot-order --set 0xf416 --confirm-boot-order     # needs the owner's OK
    sudo reboot

Layout (MBR, four primary partitions, like the ZPOD A/B image; sizes are options):

| # | Size | File system | Mount | Holds |
|---|---|---|---|---|
| p1 | 512M | FAT32 `TBASEBOOT` | `/boot/firmware` | kernels, initramfs, `config.txt`, `cmdline.txt` |
| p2 | 12G | ext4 `tbase-rootA` | `/` | system A (the running system is copied here) |
| p3 | 12G | ext4 `tbase-rootB` | none | system B, empty until an A/B update |
| p4 | rest | ext4 `tbase-data` | `/data` (`noatime,nofail`) | `kg/` knowledge graph, `var/` state, `cache/`, `media/`, `recordings/`, `build/`, `tbase/` |

- `/data/tbase` is where the USB library drive mounts. It already exists on the partition.
- A smaller 256M boot and 8G slots also work (`--boot-size`, `--root-size`); the defaults leave
  room for several kernels and for updates. The OS uses about 5.5 GiB today.
- `tbase-nvme` refuses: anything but a whole `/dev/nvmeXnY` disk, the disk holding `/`, a mounted
  drive, and a drive with partitions unless `--wipe-confirmed <name>` is added. It changes the
  bootloader only through `boot-order --confirm-boot-order` (or `provision --set-boot-order`).
- `sync` may be repeated. Run the last one with tbased stopped: the indexes are SQLite files and
  must not be copied while they are written (`--live` allows an interim copy).
- The provisioned copy gets its own PARTUUIDs in `fstab` and `cmdline.txt`; the SD card keeps its own.
- `boot-order --set` stages the packaged bootloader image with the new `BOOT_ORDER`; it takes
  effect at the next reboot. Check `rpi-eeprom-update` first if the bootloader version matters.
  This step is untested on hardware.

**Pass (after reboot):** `tbase-nvme status` shows root on `nvme0n1`; console answers on 8410;
Katana present; library counts unchanged; `lsblk` shows `/data` mounted.
**Undo:** `sudo tbase-nvme boot-order --set 0xf461 --confirm-boot-order` (SD first) and reboot, or
simply remove the drive; with the SD card still in the slot the unit boots as before.

## 5. Verify latency and interrupts

    sudo tbase-bench                          # cyclictest, idle and under load; writes /var/lib/trillium-base/bench/
    sudo trillium-irq-affinity status         # USB on 2, network on 1, NVMe/PCIe off CPU 3
    cat /proc/interrupts | grep -E 'nvme|PCIe'
    curl -s http://localhost:8410/api/v1/status   # xruns stays 0

**Pass:** CPU 3 max latency and xruns no worse than the kernel-trial numbers in
[latency.md](./latency.md); no NVMe interrupt counts on CPU 3 (the managed queue IRQs may refuse
a mask write, which is fine while their effective CPU is 0-2). Compare with the SD-only run.

## 6. Roll back the kernel

`config.txt`: `kernel=kernel8_rt.img` and delete the `initramfs initramfs8_trillium followkernel`
line (the stock `initramfs8_rt` is then loaded). Or copy the `*.pre-trillium-<date>` files back
from any computer. Details: [../kernel/README.md](../kernel/README.md).
