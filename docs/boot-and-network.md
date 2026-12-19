<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Boot time and network access at boot

Rule: nothing on the unit talks to a cloud service, and nothing reaches the internet, unless the
owner turned it on. Boot should be short and should not wait for a network.

## What the image does at boot

| Contact | What | Why it stays |
| --- | --- | --- |
| DHCP on Ethernet | Address from the local router | Needed to reach the console |
| mDNS (avahi) | Answers `tbase-xxxx.local` on the local network only | Needed to find the console |
| NTP (systemd-timesyncd) | Sets the clock from the Debian NTP pool | The Pi has no battery-backed clock; signatures, TLS and logs need the time. It is the only internet contact the image makes by itself |
| SSH | Listens; public keys only | Owner access |

The console's own internet features (cover art, artwork lookup, station directory, radio checks,
update checks) are off until the owner answers the welcome questions, and each has its own
switch (`tbase-core` `netpolicy`). The update timer is installed but not enabled.

## Removed or masked by the image recipe

The recipe (`image/layer/trillium-base.yaml`) removes these, and its sanity step fails the build
if one comes back:

- **cloud-init.** Not installed, and purged if a base layer pulls it in. It ran four Python
  stages on every boot. Its two jobs moved: SSH keys come from `authorized_keys` on the boot
  partition (`trillium-firstboot`), and the root filesystem grows once on first boot
  (`trillium-growroot`, which uses `growpart` and `resize2fs`, local only). Raspberry Pi Imager
  customisation (user, Wi-Fi, timezone) is therefore not read.
- **Masked units:** `apt-daily.timer` and `apt-daily-upgrade.timer` (network and card writes),
  `man-db.timer`, `e2scrub_all.timer`, `e2scrub_reap.service`, `rpi-eeprom-update.service`
  (bootloader changes need the owner's approval), `keyboard-setup.service`, and the
  network-online wait services.
- **No network-online wait.** The console unit (`tbase-privd provision`) does not order itself
  after `network-online.target`; it listens on every address and comes up without a network.
  A test in `tbase-priv` fails if the dependency returns.

## Shorter boot

Firmware (`config.txt.d/95-trillium-boot-speed`): `disable_splash=1`, `boot_delay=0`,
`camera_auto_detect=0`, `display_auto_detect=0` (DSI only; HDMI is not affected). Kernel
command line (`cmdline.d/95-trillium-quiet`): `quiet loglevel=3`, so the HDMI screen is not
filled with boot messages and ends on the pairing code and the login prompt.

These follow the trims measured on a comparable Pi 5 project. Not kept yet: dropping the
initramfs (the Trillium kernel's root and NVMe drivers need checking first).

## Tested

Not tested on hardware. The changes are checked by the image build's sanity step and by
`cargo test -p tbase-priv`; boot time before and after has not been measured
(`systemd-analyze`, `systemd-analyze blame`).
