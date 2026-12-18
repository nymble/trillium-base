<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Network tools

Trillium Base ships a small **network tools** set for the person who owns the
unit: to see what the machine is sending, to capture a trace on the LAN, and
(when needed) to craft packets toward gear they control. It is not a general
security scanner.

**These tools are for the owner's own network only.** Do not scan, flood, or
send crafted packets at anything you do not own. The same rule as the rest of
the project: security tools only against the owner's own gear.

A `tbasectl net` subcommand can wrap this later. The supported interface in
this release is the `tbase-net` helper (installed to `/usr/local/bin/tbase-net`
by the script below). The helper is a separate script so it does not have to
change the console service binary.

## Install

On a running unit, from the repo:

```sh
sudo sh scripts/install-network-tools.sh
```

The package list is `packages/network-tools.txt`. The script also:

- preseeds Debian so `dumpcap` is usable by group `wireshark` (non-root capture)
- adds the console user (`lab` on development units) to that group
- installs `tbase-net` to `/usr/local/bin/tbase-net`
- leaves `rpi-usb-gadget` alone: it installs `iputils-arping`, not the
  conflicting `arping` package

Log out and back in (or run `newgrp wireshark`) before capturing as a normal
user. Until then, `sudo tcpdump` and `sudo tshark` still work.

The same package list should be added to `image/layer/trillium-base.yaml` when
the SD image branch is next updated. This document is the description for the
release; an image build is a separate, approved step.

## Tools

| Package | What it is for |
| --- | --- |
| `tcpdump`, `tshark`, `wireshark-common`, `libcap2-bin` | Read-only packet capture and analysis. `dumpcap` is setgid `wireshark` / may have `cap_net_raw`. |
| `iftop`, `nethogs` | Live bandwidth by host or by process. |
| `iperf3` | Throughput tests between the owner's own hosts. |
| `nmap` | Recon on the owner's own network, when they ask for it. Do not scan the internet or a neighbour's net. |
| `python3-scapy`, `hping3` | Craft or replay packets, only toward the owner's own devices. |
| `iputils-arping` | ARP ping (`arping`). Debian's other `arping` package conflicts with this and would remove `rpi-usb-gadget`; do not install it unless that trade-off is accepted. |

## Helper

```sh
tbase-net help
tbase-net tools          # what is installed
tbase-net status         # addresses, routes, neighbours, sockets
tbase-net capture 30 host 192.168.1.1 or port 5353
```

`tbase-net capture` writes a pcap under `/var/tmp/tbase-net/`. Prefer a
tcpdump filter so the file stays small and stays on the question you mean to
ask. The helper will not start nmap, hping3, or scapy for you.

## Egress

A running unit should not reach the internet except for destinations the owner
and IT have approved (package updates during an agreed window, time if the
router does not serve NTP, and so on). The proposed allowlist and a draft
nftables policy are in [docs/proposals/egress-allowlist.md](./proposals/egress-allowlist.md).
Nothing in this toolset turns that policy on; network configuration stays with
IT until it is approved.
