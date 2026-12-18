#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# tbase-net: helper for the network tools toolset on a Trillium Base unit.
#
# These tools are for the owner's own network only. Do not scan, flood, or
# craft packets toward anything the owner does not control. A `tbasectl net`
# subcommand can wrap this later; this script is the supported interface now
# so the console service binary does not have to change for the toolset.
#
#   tbase-net help
#   tbase-net tools
#   tbase-net status
#   tbase-net capture [SECONDS] [tcpdump-filter...]
set -eu

PROG=${0##*/}

rule() {
  echo "Rule: use these tools only on the owner's own network and devices."
}

usage() {
  cat <<EOF
$PROG — Trillium Base network tools helper

$(rule)

Commands:
  help                          this text
  tools                         packages in the toolset and whether they are installed
  status                        addresses, routes, neighbours, and current sockets
  capture [SECONDS] [filter...] short tcpdump on the default interface (default 30s).
                                Always pass a filter if you can (for example
                                'host 192.168.1.1 or port 5353'). Capture is written
                                under /var/tmp/tbase-net/.

Packet crafting (scapy, hping3, arping, nmap, iperf3) is installed but not
started by this helper. Run those by hand, and only toward hosts you own.
See docs/network-tools.md and docs/proposals/egress-allowlist.md.
EOF
}

have() { command -v "$1" >/dev/null 2>&1; }

cmd_tools() {
  rule
  echo
  # Keep this list in sync with packages/network-tools.txt
  for p in tcpdump tshark dumpcap capinfos iftop nethogs iperf3 nmap scapy hping3 arping getcap setcap; do
    if have "$p"; then
      printf "  %-10s %s\n" "$p" "$(command -v "$p")"
    else
      printf "  %-10s not installed\n" "$p"
    fi
  done
  echo
  if getent group wireshark >/dev/null 2>&1; then
    echo "wireshark group: $(getent group wireshark)"
  else
    echo "wireshark group: missing (run scripts/install-network-tools.sh)"
  fi
}

cmd_status() {
  rule
  echo
  echo "=== interfaces ==="
  ip -br a
  echo
  echo "=== IPv4 routes ==="
  ip route
  echo
  echo "=== IPv6 routes ==="
  ip -6 route
  echo
  echo "=== neighbours ==="
  ip neigh show
  echo
  echo "=== sockets (listening and established; no loopback) ==="
  if have ss; then
    ss -tunap 2>/dev/null | awk 'NR==1 || !/127\.0\.0\.1/ && !/\[::1\]/'
  fi
}

cmd_capture() {
  rule
  if ! have tcpdump; then
    echo "tcpdump is not installed. Run: sudo sh scripts/install-network-tools.sh" >&2
    exit 1
  fi
  secs=${1:-30}
  case "$secs" in
    *[!0-9]*|"") echo "seconds must be a number (got: $secs)" >&2; exit 1 ;;
  esac
  if [ "$#" -gt 0 ]; then
    shift
  fi
  dir=/var/tmp/tbase-net
  mkdir -p "$dir"
  ts=$(date +%Y%m%d-%H%M%S)
  out="$dir/capture-$ts.pcap"
  ifc=$(ip route show default 2>/dev/null | awk '/default/ {print $5; exit}')
  ifc=${ifc:-eth0}
  echo "Capturing on $ifc for ${secs}s -> $out"
  if [ "$#" -gt 0 ]; then
    echo "Filter: $*"
    timeout "$secs" tcpdump -i "$ifc" -nn -s 0 -w "$out" "$@" || true
  else
    echo "No filter given; capturing all frames on $ifc for ${secs}s."
    timeout "$secs" tcpdump -i "$ifc" -nn -s 0 -w "$out" || true
  fi
  if [ -f "$out" ]; then
    ls -lh "$out"
    if have capinfos; then
      capinfos -c -u -d -M "$out" || true
    fi
  fi
}

cmd=${1:-help}
if [ "$#" -gt 0 ]; then
  shift
fi
case "$cmd" in
  help|-h|--help) usage ;;
  tools) cmd_tools ;;
  status) cmd_status ;;
  capture) cmd_capture "$@" ;;
  *)
    echo "unknown command: $cmd" >&2
    usage >&2
    exit 1
    ;;
esac
