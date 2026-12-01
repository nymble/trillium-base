#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Put back the previous tbased and tbasectl (kept by install-console.sh) and restart the service.
# Run on the Pi as lab. Settings and scenes are not touched. Swapping twice returns to the newer build.
set -eu
BIN=$HOME/.local/bin
[ -x "$BIN/tbased.prev" ] || { echo "no previous build kept in $BIN (tbased.prev)" >&2; exit 1; }
for b in tbased tbasectl; do
  [ -x "$BIN/$b.prev" ] || continue
  mv "$BIN/$b" "$BIN/$b.swap"
  mv "$BIN/$b.prev" "$BIN/$b"
  mv "$BIN/$b.swap" "$BIN/$b.prev"
done
systemctl --user restart tbased.service
sleep 2
"$BIN/tbasectl" status >/dev/null 2>&1 && echo "rolled back: $("$BIN/tbased" --version 2>&1 | head -1)" || echo "service did not answer; check: journalctl --user -u tbased -n 50"
