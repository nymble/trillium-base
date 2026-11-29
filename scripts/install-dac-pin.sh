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
# next time WirePlumber starts. pilabd re-links the synth to the DAC by name when the DAC
# node comes back. USB outputs also get extra ALSA headroom (see the rule).
#
# Also gives USB audio devices a PipeWire data loop (real-time thread) of their own. All ALSA
# devices otherwise share data-loop.0 with the DAC, and a USB interface that under-runs (a
# Scarlett starting at the 64-frame quantum) held that thread up and stalled the DAC's graph
# and the synth with it. Loop 0 (DAC, synth, everything else) keeps CPUs 0-1 and the top
# priority; loop 1 ("usb.rt": USB devices only) runs on CPU 2 below it. Needs PipeWire to be
# restarted once to take effect (the installer does not do it).
set -eu
CONF=${XDG_CONFIG_HOME:-$HOME/.config}
DAC=$(python3 - "$CONF/pilab/settings.toml" <<'PY'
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
    # USB outputs (a Scarlett 2i2 for music): more ALSA headroom. All ALSA devices share
    # one PipeWire data loop, and a USB interface starting at the 64-frame quantum could
    # keep under-running there, stalling the DAC's graph and the synth with it.
    matches = [ { node.name = "~alsa_output.usb-.*" } ]
    actions = { update-props = { api.alsa.headroom = 512, node.loop.class = "usb.rt", node.loop.name = "data-loop.1" } }
  }
  {
    matches = [ { node.name = "~alsa_input.usb-.*" } ]
    actions = { update-props = { node.loop.class = "usb.rt", node.loop.name = "data-loop.1" } }
  }
]
EOT
if cmp -s "$TMP" "$DIR/51-pilab-dac.conf" 2>/dev/null; then
  rm -f "$TMP"
  echo "DAC pin: unchanged ($DAC)"
else
  install -m 644 "$TMP" "$DIR/51-pilab-dac.conf"
  rm -f "$TMP"
  echo "DAC pin: written for $DAC (applies the next time WirePlumber starts)"
fi

# PipeWire: the second data loop.
PWDIR="$CONF/pipewire/pipewire.conf.d"
mkdir -p "$PWDIR"
TMP=$(mktemp)
cat > "$TMP" <<'EOT'
# Written by scripts/install-dac-pin.sh (Trillium Base). data-loop.0 is the default loop
# (DAC, synth clients, apps); data-loop.1 only takes nodes that ask for class usb.rt (USB
# audio devices, see 51-pilab-dac.conf in WirePlumber's config).
context.properties = {
    context.data-loops = [
        { loop.rt-prio = -1
          loop.class = [ data.rt audio.rt ]
          thread.name = data-loop.0
          thread.affinity = [ 0 1 ] }
        { loop.rt-prio = 80
          loop.class = [ usb.rt ]
          thread.name = data-loop.1
          thread.affinity = [ 2 ] }
    ]
}
EOT
if cmp -s "$TMP" "$PWDIR/51-usb-data-loop.conf" 2>/dev/null; then
  rm -f "$TMP"
  echo "USB data loop: unchanged"
else
  install -m 644 "$TMP" "$PWDIR/51-usb-data-loop.conf"
  rm -f "$TMP"
  echo "USB data loop: written (applies the next time PipeWire starts)"
fi
