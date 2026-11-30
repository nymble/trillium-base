<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Proposal: egress allowlist for a Trillium Base unit

Status: **draft for the owner and IT**. Do not apply this on a running unit
until both have agreed. IT owns inventory, network, backups and hardening
baselines; this file is a proposal only. No firewall or network configuration
is changed by landing this in the repo.

A Trillium Base unit should talk on the LAN it was plugged into (console,
discovery, SSH, a library share, AirPlay, ZPOD when that is approved) and
should not reach out to the internet on its own. Package updates and similar
should happen only in an agreed window.

Addresses below that look like a lab unit are **examples taken from one
running machine**. They must not be hard-wired into a product image. On each
unit, take the on-link prefix, router, and DNS from the DHCP lease (and IPv6
from the RA), and substitute them for the placeholders in the nftables draft.

## What a unit may send, once approved

| Destination | Why |
| --- | --- |
| On-link IPv4 prefix and IPv6 ULA/link-local (the LAN the unit joined) | Console, SSH, SMB library, AirPlay, ZPOD, owner workstations. |
| DHCP to the lease server (usually the router), ports 67/68 | Address lease. |
| DNS to the resolver handed out by DHCP (often the router), port 53 | Name lookups. Not public DNS, unless IT says otherwise. |
| NTP to an IT-approved time source, preferably the router, port 123 | Clock. Today systemd-timesyncd uses `*.debian.pool.ntp.org` instead; see below. |
| mDNS (`224.0.0.251`, `ff02::fb`, port 5353) and other link-local discovery the product already uses (`_trillium-base._tcp`, `_tbase-library._tcp`, `_pilab._tcp`, `_smb._tcp`) | Finding the console and libraries on the LAN. |
| Debian and Raspberry Pi apt mirrors (`deb.debian.org`, `deb.debian.org` security, `archive.raspberrypi.com` / `lb.raspberrypi.com`) | **Only during an approved update window**, started by the owner or IT. Not on a daily timer. |
| The default router, as a gateway, only for the approved destinations above | Internet-bound packets are sent to the router MAC; an allowlist has to match the *IP* destination, not only "the gateway". |

Not in the default allowlist: public NTP pools, NetworkManager connectivity
URLs, rpi-connect, firmware download services, GitHub, crates.io, or any
other host a development checkout might use. A build machine can have a
separate, documented exception. A running image should not need them.

## Services and timers to disable or re-point

These are what reached, or is set up to reach, the internet on a current lab
unit. Proposal only; do not change them until IT and the owner agree.

| Unit | What it did | Proposal |
| --- | --- | --- |
| `apt-daily.timer` / `apt-daily.service` | Runs `apt.systemd.daily update`. On the lab unit this fired at 03:31 and 09:06 Pacific (30 Nov 2026), and also right after `apt-get update`. It contacts every apt source, including `archive.raspberrypi.com` (served from `lb.raspberrypi.com`). | Disable the timer. Refresh lists only in an approved update window. |
| `apt-daily-upgrade.timer` / `apt-daily-upgrade.service` | Runs `apt.systemd.daily install` (unattended upgrade path). On the lab unit this fired at 06:17 Pacific (30 Nov 2026), finished in about one second (nothing to install), but can still talk to the mirrors. `unattended-upgrades` itself is not installed. | Disable the timer. Apply upgrades only when the owner or IT asks. |
| PackageKit (`packagekit.service`) | After the 21:21 Pacific reboot on 29 Nov 2026, uid 1000 started a `refresh-cache` at 21:38:20 (3.4 s, success) and `get-updates` at 21:38:23 (4.1 s). That hits the same apt sources, including Raspberry Pi. It started again at 09:05:18 when `apt-get update` ran. | Do not auto-refresh. Leave the daemon off unless a user-started update needs it. |
| `systemd-timesyncd.service` | After the link came back, at 21:37:47 Pacific it contacted `2.debian.pool.ntp.org` (`172.235.60.8`). Earlier the same afternoon it used `0.debian.pool.ntp.org` (`69.197.177.234`). Poll interval was 34 minutes (26 packets in about 11.5 hours). No NTP is configured locally, so the compiled fallback pool is used. | Point NTP at the router or another IT-approved server. Do not use the Debian pool on a unit that should stay on the LAN. |
| `rpi-eeprom-update.service` | On boot it compared the current EEPROM to files already on disk (`/usr/lib/firmware/raspberrypi/...`). It did not download firmware in the journal for this boot. | Keep the local check if wanted; do not enable automatic online bootloader download. |
| `ModemManager.service` | Enabled and running; it probed the Ethernet and Wi-Fi devices, found no modem, and did not go off-LAN. | Disable on units with no modem. |
| `rpi-connect`, `unattended-upgrades`, `fwupd` | Not installed. | Leave uninstalled. |
| NetworkManager connectivity check | No `connectivity.uri` is set in `/etc/NetworkManager`. After DHCP it went `CONNECTED_SITE` then `CONNECTED_GLOBAL` without a configured HTTP check. | Keep checks off unless IT adds a URL they control. |
| `avahi-daemon`, console mDNS | On-LAN only. The router browses `_services._dns-sd._udp.local` and the unit unicasts answers for `_trillium-base._tcp`, `_tbase-library._tcp`, `_pilab._tcp`, `_http._tcp`, `_workstation._tcp`. | Keep. This is intended discovery, not internet egress. |

## Draft nftables policy

See [nftables-egress.nft](./nftables-egress.nft). It is a starting point for
IT: default-deny egress to the internet, allow the LAN and the DHCP/DNS/NTP
roles above, and a disabled `update-window` chain for apt mirrors. It is not
installed or enabled by any script in this repository.

## Related

- [docs/network-tools.md](../network-tools.md) — the toolset used to observe this
- [docs/security.md](../security.md) — threat model for a trusted LAN
