<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Hardware and bill of materials

What a Trillium Base unit is made of, which configurations are supported, and how one image
covers them. Status as of 2026-12-18. Procedures: [install-and-first-boot.md](./install-and-first-boot.md).

## Configurations

| | **A: base** | **B: base + NVMe** | **C: headless base + NVMe** |
|---|---|---|---|
| Board | Raspberry Pi 5 (reference unit: 16 GB) | same | Raspberry Pi 5, with an RTC battery on J5 |
| Audio | HiFi DAC Pro HAT, ES9038Q2M, driver `allo-katana-dac-audio` (ALSA card **Allo Katana**) | same, unchanged on the top header | none |
| Boot and system | SD card (32 GB or larger), one ext4 root | NVMe: boot, system A, system B, `/data` (see below); SD card kept as rescue fallback | same as B |
| Extra storage | USB 3 drive (exFAT or ext4) for libraries, NAS read-only | same; the USB drive mounts at `/data/tbase` | none |
| Boot order | `0xf461` (SD, NVMe, USB) | `0xf416` (NVMe, SD, USB), set only on request | same as B, plus `PCIE_PROBE=1` (see below) |
| Image | the one Trillium Base image | the same image, then `tbase-nvme` ([guide](./install-and-first-boot.md#4-optional-move-the-system-to-nvme)) | the same image |
| Status | reference unit, in service | parts ordered, arriving 2026-12-12; bring-up planned | not tested; [bring-up plan](./test/nvme-bench-bringup.md) |

C is the install and security test bench: the base system without audio hardware.

Common to A and B: Raspberry Pi 5 official 27 W power supply, Raspberry Pi Active Cooler, Ethernet
(Wi-Fi is not used on the reference unit), Trillium RT kernel `6.18.60-trillium-rt+` with CPU 3
isolated for audio.

## Parts

| Part | Used in | Link | Note |
|---|---|---|---|
| Raspberry Pi 5, 16 GB | A, B | https://www.raspberrypi.com/products/raspberry-pi-5/ | 16 GB is not needed: 14 GiB stay free and swap is unused. 4 or 8 GB boards work the same |
| 27 W USB-C power supply | A, B | https://www.raspberrypi.com/products/27w-power-supply/ | A weaker supply is the usual cause of an unstable DAC + NVMe + USB stack |
| Active Cooler | A, B, C | https://www.raspberrypi.com/products/active-cooler/ | Unaffected by the NVMe Base (it sits under the board). Geekworm lists it as compatible with the P580 |
| HiFi DAC Pro HAT (ES9038Q2M, Allo Katana compatible) | A, B | https://www.manuallib.com/download/named/2f/allo-katana-user-manual.pdf | 40-pin header, top of the stack. Overlay `dtoverlay=allo-katana-dac-audio`, onboard audio off |
| Pimoroni NVMe Base | B | https://shop.pimoroni.com/products/nvme-base ; https://www.pishop.us/product/nvme-base-for-raspberry-pi-5-nvme-base/ | Underside board on the PCIe ribbon. No GPIO connection, so the DAC keeps the header. About $14-19 |
| NVMe SSD, M.2 2280, 500 GB | B | e.g. Kingston NV3 500 GB, WD Blue SN580 500 GB | The index and catalog are under 50 MB and the whole system plus music about 15 GB, so 256 GB would also do. Prices rose in 2026, check before buying |
| Standoffs and a stacking header as the DAC requires | A, B | | Keep the underside clear of any surface |
| Suptronics (Geekworm) X1002 V1.1 | C | https://wiki.geekworm.com/X1002 | Underside board, M.2 2280. Powered over the ribbon (5 W continuous at most); V1.1 adds pogo-pin power |
| NVMe SSD, M.2 2280 | C | | Check Geekworm's list of problem drives first (see below) |
| Geekworm P580 metal case | C | https://wiki.geekworm.com/P580 | Made for the X1002, 90.8 x 69 x 35.8 mm. Uses its own M2.5x6 spacers in place of the X1002's M2.5x5 |
| RTC battery on J5 | C | https://www.raspberrypi.com/documentation/computers/raspberry-pi.html#real-time-clock-rtc | The official battery is rechargeable. Never charge a CR2032 |
| Blue Yeti Nano, miniDSP UMIK-1 | optional | | USB input and the measurement microphone for room correction |

Not recommended: the Raspberry Pi M.2 HAT+ on top (https://www.raspberrypi.com/products/m2-hat-plus/)
because the DAC would have to stack above it on a taller header and the two boards' ID EEPROMs can
clash; a USB SSD (shares USB 3 with the library drive, boot depends on the adapter); the official
Raspberry Pi SSD (price, stock). Background: [reports/storage-layout-plan.md](./reports/storage-layout-plan.md).

## Physical stack (configuration B)

    top      HiFi DAC Pro HAT (40-pin header)
             Raspberry Pi 5 + Active Cooler
    bottom   Pimoroni NVMe Base + M.2 2280 SSD  (PCIe ribbon cable only)

- The base adds height under the Pi, so a standard Pi 5 case will probably not close. Use an open
  stack on standoffs, or check the case first.
- Power off and unplug before fitting the ribbon. Do not hot-plug.
- PCIe runs at the standard Gen 2 speed (about 400 MB/s, several times what the unit needs). Gen 3
  (`dtparam=pciex1_gen=3`) is unofficial and not used.
- Cooling: the SSD is the only new heat source. Check `vcgencmd measure_temp` and
  `vcgencmd get_throttled` (expect `0x0`) after an hour of playback.
- The NVMe interrupt is steered off the audio core (CPU 3) by `kernel/irq-affinity.sh` (service
  `irq-affinity.service`). Re-measure with `tbase-bench` after fitting.

## Physical stack (configuration C)

    top      Raspberry Pi 5 + cooler (40-pin header free)
    bottom   X1002 V1.1 + M.2 2280 SSD  (PCIe ribbon, pogo-pin power)
    around   Geekworm P580 metal case

- **The ribbon must not touch the case.** Geekworm says the board may fail to boot if it does, and
  recommends insulating tape on the metal.
- **PCIe has to be turned on by hand** for an adapter without a HAT+ ID EEPROM. Geekworm's page does not
  claim HAT+ support for the X1002. Two settings, both from the
  [Raspberry Pi PCIe documentation](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html#raspberry-pi-connector-for-pcie):
  `dtparam=pciex1` in `config.txt` so that Linux sees the drive, and `PCIE_PROBE=1` in the bootloader
  configuration so that it can boot from it. As of 2026-12-18 the image recipe does not set the first
  and `tbase-nvme` does not set the second.
- Geekworm lists SSDs that have trouble with its boards, including the Kingston NV3 and the WD Blue SN580
  suggested above for configuration B.
- The image enables the Katana overlay on every unit. Without the DAC, `tbase-nvme status` should
  report "overlay configured, card not detected". `tbased` looks for an output for 60 seconds and
  then carries on without one. Not tested on hardware.

## One image, hardware detected at boot

The rule for scaling to more boards and configurations: **one base image per platform (today
Raspberry Pi 5), and differences handled by detection and a profile, not by more images.**

| Detected | How | Effect | State |
|---|---|---|---|
| Board model | `/proc/device-tree/model` | selects the platform image and kernel | design |
| DAC HAT | ALSA card **Allo Katana**, overlay in `config.txt` | audio output and default sink | in use (`tbase-nvme status` reports it) |
| NVMe drive | `/sys/block/nvme*` | first-boot setup offers the A/B + `/data` layout and the boot order | `tbase-nvme` (CLI now, console step planned) |
| Root medium | mount source of `/` | SD (rescue), NVMe or USB; changes wear and update policy | `tbase-nvme status` |
| USB audio, MIDI, drives | udev, console | devices card, [usb-hotplug.md](./usb-hotplug.md), [storage.md](./storage.md) | in use |

Machine-readable: `tbase-nvme status --json`. A single hardware profile record built from these
inputs (design, not implemented) will let first-boot setup, updates and the console branch on
facts instead of on image variants. Adding a platform means a new image recipe under `image/`
(new kernel and boot files); adding an option such as NVMe means a new detector and a setup step.
