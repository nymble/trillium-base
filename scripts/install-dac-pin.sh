#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#
# Keep the DAC in charge when other audio interfaces are plugged in. Writes a WirePlumber
# rule that gives the configured DAC sink (settings: audio.dac_sink, matched by node name,
# never by ALSA card number) the highest session and driver priority, so it stays the
# default sink and, whenever graphs join (a USB interface linked to the synth's meters, or
# music sent to two outputs), the DAC's clock drives and the other device follows.
# Does not restart WirePlumber (that briefly drops every device); the rule applies the
# next time WirePlumber starts. tbased re-links the synth to the DAC by name when the DAC
# node comes back. USB outputs and USB inputs (microphones such as a Yeti Nano) also get
# extra ALSA headroom (see the rule).
#
# Also writes a PipeWire drop-in that runs PipeWire's one data loop (the thread that drives
# the DAC and every device that follows it) on the audio core, AUDIO_CPU (default 3), next
# to the synth's audio thread, instead of on the housekeeping cores with the interrupts.
# It applies the next time PipeWire starts. Roll back: delete
# ~/.config/pipewire/pipewire.conf.d/52-tbase-dac-cpu.conf and restart PipeWire.
#
# Tried and removed (2026-11-28): a separate PipeWire data loop for USB devices. It did not
# stop the synth xruns when music starts on a Scarlett alone (about 400 per 4-cycle test
# against 19 with the one shared loop), nor did moving the USB interrupts to another CPU.
# This script removes a loop drop-in left by that try.
set -eu
CONF=${XDG_CONFIG_HOME:-$HOME/.config}
DAC=$(python3 - "$CONF/trillium-base/settings.toml" <<'PY'
import sys, tomllib
try:
    s = tomllib.load(open(sys.argv[1], "rb"))
    print(s.get("audio", {}).get("dac_sink", ""))
except Exception:
    print("")
PY
)
[ -n "$DAC" ] || DAC="alsa_output.platform-soc_107c000000_sound.stereo-fallback"
case "$DAC" in *[!A-Za-z0-9._:-]*) echo "install-dac-pin: unexpected sink name, skipped" >&2; exit 0;; esac
DIR="$CONF/wireplumber/wireplumber.conf.d"
mkdir -p "$DIR"
TMP=$(mktemp)
cat > "$TMP" <<EOT
# Written by scripts/install-dac-pin.sh (Trillium Base). The DAC stays the default sink and
# the graph driver whatever else is plugged in.
monitor.alsa.rules = [
  {
    matches = [ { node.name = "$DAC" } ]
    actions = { update-props = { priority.session = 3000, priority.driver = 3000 } }
  }
  {
    # USB outputs (a Scarlett 2i2 for music): more ALSA headroom, so a USB interface that
    # starts at the 64-frame quantum does not keep under-running.
    matches = [ { node.name = "~alsa_output.usb-.*" } ]
    actions = { update-props = { api.alsa.headroom = 512 } }
  }
  {
    # USB inputs (a Yeti Nano): the same headroom. With none, a USB microphone that follows
    # the DAC's clock at the 64-frame quantum kept losing sync ("follower ... resync").
    # Adds about 10 ms to that input's monitor path only.
    matches = [ { node.name = "~alsa_input.usb-.*" } ]
    actions = { update-props = { api.alsa.headroom = 512 } }
  }
]
EOT
if cmp -s "$TMP" "$DIR/51-tbase-dac.conf" 2>/dev/null; then
  rm -f "$TMP"
  echo "DAC pin: unchanged ($DAC)"
else
  install -m 644 "$TMP" "$DIR/51-tbase-dac.conf"
  rm -f "$TMP"
  echo "DAC pin: written for $DAC (applies the next time WirePlumber starts)"
fi
# The file under its old name (pre-rename), or two copies would both load.
rm -f "$DIR/51-pilab-dac.conf"
# The earlier data-loop try (read by PipeWire at its next start).
rm -f "$CONF/pipewire/pipewire.conf.d/51-usb-data-loop.conf"

# PipeWire's data loop on the audio core.
AUDIO_CPU=${AUDIO_CPU:-3}
case "$AUDIO_CPU" in *[!0-9]*|"") echo "install-dac-pin: bad AUDIO_CPU, data-loop drop-in skipped" >&2; exit 0;; esac
PDIR="$CONF/pipewire/pipewire.conf.d"
mkdir -p "$PDIR"
TMP=$(mktemp)
cat > "$TMP" <<EOT
# Written by scripts/install-dac-pin.sh (Trillium Base). PipeWire's one data loop (the DAC
# driver and its followers) runs on the audio core, beside the synth's audio thread, away
# from the interrupts on the housekeeping cores. Same loop and priority as the default.
context.data-loops = [
  {   loop.rt-prio = -1
      loop.class = [ data.rt audio.rt ]
      thread.name = data-loop.0
      thread.affinity = [ $AUDIO_CPU ]
  }
]
EOT
if cmp -s "$TMP" "$PDIR/52-tbase-dac-cpu.conf" 2>/dev/null; then
  rm -f "$TMP"
  echo "DAC data loop: unchanged (CPU $AUDIO_CPU)"
else
  install -m 644 "$TMP" "$PDIR/52-tbase-dac-cpu.conf"
  rm -f "$TMP"
  echo "DAC data loop: CPU $AUDIO_CPU (applies the next time PipeWire starts)"
fi
