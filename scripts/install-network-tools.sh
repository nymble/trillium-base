#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Install the network tools toolset (packet capture, inspection, and crafting)
# on a Trillium Base unit, and allow the console user to capture without root.
#
#   sudo sh scripts/install-network-tools.sh
#
# These tools are for the owner's own network only. This script does not start
# a capture, scan, or packet generator. See docs/network-tools.md.
set -eu

if [ "$(id -u)" -ne 0 ]; then
  echo "run as root: sudo sh scripts/install-network-tools.sh" >&2
  exit 1
fi

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
LIST="$ROOT/packages/network-tools.txt"
if [ ! -f "$LIST" ]; then
  echo "missing $LIST" >&2
  exit 1
fi

# Packages only: skip comments and blank lines.
pkgs=$(awk '/^[[:space:]]*#/ {next} NF {print}' "$LIST")

# Let the console user (and any later members of group wireshark) run dumpcap
# without root. Debian asks this at wireshark-common install time.
echo "wireshark-common wireshark-common/install-setuid boolean true" | debconf-set-selections

# Do not pull in the `arping` package here. It Conflicts with iputils-arping
# and would remove rpi-usb-gadget.
# shellcheck disable=SC2086
DEBIAN_FRONTEND=noninteractive apt-get install -y -q $pkgs

if ! getent group wireshark >/dev/null; then
  groupadd --system wireshark
fi

# Console account is `lab` on development units; on an image it is the first
# user. Add both when they exist.
for u in lab "${SUDO_USER:-}" "${TBASE_USER:-}"; do
  [ -n "$u" ] || continue
  [ "$u" = "root" ] && continue
  if getent passwd "$u" >/dev/null; then
    usermod -aG wireshark "$u"
  fi
done

DUMPCAP=$(command -v dumpcap || true)
if [ -n "$DUMPCAP" ]; then
  # Debian's setuid question already makes dumpcap setgid wireshark. Reinforce
  # the cap if libcap2-bin is present, so group members can capture if the
  # setgid bit is later lost.
  if command -v setcap >/dev/null && command -v getcap >/dev/null; then
    setcap cap_net_raw,cap_net_admin=eip "$DUMPCAP" || true
    getcap "$DUMPCAP" || true
  fi
  ls -l "$DUMPCAP"
fi

HELPER_SRC="$ROOT/tools/tbase-net.sh"
if [ -f "$HELPER_SRC" ]; then
  install -m 755 "$HELPER_SRC" /usr/local/bin/tbase-net
fi

echo "Network tools installed. Log out and back in (or run: newgrp wireshark) so"
echo "the wireshark group applies. Usage: tbase-net help"
echo "Rule: owner's own network only. See docs/network-tools.md."
