# Trillium RT kernel, trial 1 (2026-12-08): hung at boot

Status: post-mortem only. Nothing on the Pi's /boot was changed after the failed trial.

## What happened
- 14:37 PT: installed linux-image-6.18.60-trillium-rt+ (sha256 f9e984e2...19c3), copied vmlinuz/initrd to
  /boot/firmware/kernel8_trillium.img + initramfs8_trillium, wrote cmdline-trillium.txt, appended a
  `[tryboot]` block to config.txt, ran `reboot "0 tryboot"`.
- No ping/SSH/mDNS for 9+ minutes. The owner power-cycled at ~15:05; Pi came back on the stock kernel.
- journald has NO boot between 14:37:57 (shutdown) and 15:05:45 -> the trial never reached userspace.
  pstore empty (no panic record). Bootloader DT: tryboot=0, rsts=0x1000 (power-on reset).

## Most likely cause (procedure, not kernel)
Pi bootloader doc (bootflow-eeprom, "Fail-safe OS updates"): with the tryboot flag set, `tryboot.txt` is
loaded INSTEAD OF `config.txt` (unless autoboot.txt sets tryboot_a_b=1). `[tryboot]` in config.txt is
documented for autoboot.txt. No /boot/firmware/tryboot.txt existed, so the kernel/initramfs/cmdline lines in
my config.txt block were never read. BOOT_ORDER=0xf461 (SD, NVMe, USB-MSD, loop) with two USB HDDs
attached fits a silent boot loop. Not proven; the kernel itself was not ruled in or out.

## Kernel checked offline (no evidence of a mismatch)
- 4K pages, VA 39, same as stock v8-rt; arm64 Image header flags identical (0xa).
- Built-in drivers identical to stock: PCIE_BRCMSTB, MFD_RP1, PINCTRL_RP1, MACB, BROADCOM_PHY, MMC_SDHCI_BRCMSTB,
  MMC_BCM2835, EXT4, BLK_DEV_INITRD, RD_GZIP/ZSTD, PL011 console, XHCI.
- Only config differences: NO_HZ_FULL/RCU_NOCB_CPU/VIRT_CPU_ACCOUNTING_GEN/CONTEXT_TRACKING_USER (intended),
  MODULE_SIG=y (not FORCE), LOCALVERSION, native-gcc strings, no COMPAT_VDSO (no 32-bit cross gcc).
- initramfs: same cpio layout/module count as stock initramfs8_rt (24 .ko); the "Unsupported initramfs version"
  warning is only the raspi-firmware hook skipping an unknown flavour, files were copied by hand and cmp-verified.
- nohz_full=3 excludes boot CPU 0; raspberrypi/linux carries the 2024 housekeeping boot-crash fixes.
  Still untested on this build -> keep it out of trial 1.

## Next trial plan (needs the owner's OK; do not reboot before)
0. Stage 0 (optional, safest): tryboot.txt that boots the STOCK kernel with a marker cmdline.
1. Stage 1: tryboot.txt = full copy of config.txt with kernel/initramfs/cmdline overridden, cmdline = stock
   cmdline + `panic=10 softlockup_panic=1 oops=panic` (NO nohz_full/rcu_nocbs). HDMI monitor on, the owner at the Pi.
2. Stage 2: add nohz_full=3 rcu_nocbs=3.
3. Commit only after Stage 2 passes; then run the before/after measurements (before data is in ~/kmeasure/before).

## Outcome of the staged retry (8 Dec 2026, 3:14 PM to about 3:45 PM PT)

Root cause confirmed: tryboot loads `tryboot.txt` instead of `config.txt`, so the `[tryboot]` section was never read. Staged retry with full `tryboot.txt` files: stage 0 (stock kernel plus cmdline marker) proved the mechanism; stage 1 (new kernel, stock cmdline plus panic=10 softlockup_panic=1 oops=panic) and stage 2 (plus nohz_full=3 rcu_nocbs=3) each came back in under 70 s; committed as default with a normal reboot. Backups: config.txt.pre-trillium-20261208 and cmdline.txt.pre-trillium-20261208 in /boot/firmware. Numbers: docs/latency.md in the repo and the Page.
