#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#
# Pin PipeWire's data loop (thread "data-loop.0": the DAC driver and every device that
# follows it) to the audio core. Run by pipewire.service (ExecStartPost, see
# install-dac-pin.sh) with the daemon's PID. PipeWire 1.4's own `thread.affinity` setting in
# context.data-loops was not applied on the Pi (the loop stayed on CPUs 0-2), so this sets it.
#   pin-pipewire-loop.sh PID [CPU]   (CPU defaults to 3)
set -eu
PID=${1:?pid}
CPU=${2:-3}
i=0
while [ $i -lt 20 ]; do
    for c in /proc/"$PID"/task/*/comm; do
        if [ "$(cat "$c" 2>/dev/null)" = "data-loop.0" ]; then
            t=$(basename "$(dirname "$c")")
            taskset -pc "$CPU" "$t" >/dev/null && echo "PipeWire data loop (thread $t) on CPU $CPU"
            exit 0
        fi
    done
    i=$((i + 1))
    sleep 0.25
done
echo "pin-pipewire-loop: no data-loop.0 thread in $PID" >&2
exit 0
