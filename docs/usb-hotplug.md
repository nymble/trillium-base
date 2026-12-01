<!-- Copyright (C) 2026 Paul Lambert. SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Plugging in USB audio and MIDI devices

What the unit does when an audio interface, microphone or MIDI controller is plugged in
while it is running. In short: **new devices are found and shown, but audio devices are
never used for the synth unless you choose them.** MIDI controllers are connected to the
synth's MIDI inputs automatically.

## Audio interfaces (Scarlett 2i2, USB mics, …)

| What | Happens on plug-in |
|---|---|
| Kernel | The card appears (`/proc/asound/cards`). |
| PipeWire / WirePlumber | Creates its outputs (sinks) and inputs (sources) within a second or two. |
| Default output | Stays the DAC. `~/.config/wireplumber/wireplumber.conf.d/51-tbase-dac.conf` (written by `scripts/install-dac-pin.sh` from the `audio.dac_sink` setting) gives the DAC, matched by node **name** (not card number), session and driver priority 3000; USB devices get about 1000. |
| Synth output | Never moves. tbased links the synth's outputs to the configured port names (`audio.output_ports`). If the DAC node disappears and comes back (WirePlumber restart, replug), tbased re-links it by name within about 2 s and logs "DAC reappeared". |
| Synth clock | The DAC drives the synth's graph. When graphs join (the console's meters tap a USB device, or music plays on DAC and USB together), the DAC stays the driver and the USB device follows, resampled by PipeWire. |
| Input strip | Connects only the configured source (`input.source`, a glob). A new microphone or interface input is not used until you pick it as the input source in the console. |
| Music player | Keeps playing where it was going (the DAC by default). The new output appears in the Music page's output picker and the CLI's `trillium-base music outputs`, with an event "audio device added: Scarlett 2i2 USB: 1 output(s) (FL FR), 2 input(s). Not used until you pick it". |
| Console meters | While someone views the meters, they tap running outputs, app streams and only those capture devices something else already uses (the input strip's source). An idle USB microphone is never woken just to be metered, so it does not join the DAC's graph as an extra clock. |
| Not picked up | If the kernel has a USB card that PipeWire has not set up after about 10 s, tbased logs a warning and the output picker shows it. Fix: replug, or `systemctl --user restart wireplumber` (the synth re-links by itself). |

Seen on a Pi with a WirePlumber that had been up for five days: a Scarlett 2i2 plugged in
appeared in the kernel but not in PipeWire until WirePlumber was restarted. The warning
above exists for that case.

## Measured on the Pi (Scarlett unplugged, 2026-11-27)

About 11 min each, with album play, radio, stop and quiet stretches: Yeti linked to the
input strip, 0 synth xruns; Yeti unlinked, 0; console meters open (before the meter change,
which also tapped an idle USB Composite microphone), 1 xrun as music started.
The 18-30 xrun bursts on 2026-11-26 all fell within WirePlumber restarts, console
restarts, music moving to or from the Scarlett, and full-API snapshots that opened the
meters while USB inputs with their own clocks were in the graph.

## With the Scarlett attached (2026-11-28)

Reproduced once in about 25 min of tests: music playing on the Scarlett only, then moved back
to the DAC. The Yeti's input (a follower in the DAC's graph) got stuck re-syncing and the synth
had 122 xruns in 40 s until the general watchdog reset the DAC. Console closed, console open,
DAC + Scarlett and radio were all clean (0-1 xruns per stretch). Since then the player is paused
for about 0.3 s while it moves between outputs, and a burst of 8 or more synth xruns within
20 s of a move resets the DAC at once.

What was found during a burst (pw-top / pw-dump): MPD was on the Scarlett's own clock (not in
the DAC's group) and the Yeti followed only the DAC. The Scarlett's error count climbed and
the Yeti capture logged "follower delay ~2500 ... resync" every couple of seconds; the DAC's
error count climbed with it. USB outputs get 512 frames of ALSA headroom
(`install-dac-pin.sh`); the fast reset after a move catches what is left.

Tried and removed (2026-11-28), none of which helped:

- A separate PipeWire data loop for the USB devices (own thread, own CPU). Four more
  Scarlett-only cycles gave about 410 synth xruns, no better than before. Removed.
- Moving the USB controller interrupts to another CPU. No change. Not adopted.

Retest numbers, honestly: an earlier 4-cycle run gave 19 xruns after the headroom change
(256 before), but repeats with the same settings gave 129, 0 and 138 xruns per start, and
about 400 per 4 cycles. So the headroom change did not cure it; the burst is intermittent
(roughly every other Scarlett-only start). Music on the DAC only, on the DAC + Scarlett, and
radio stay clean in every run. Open: Scarlett-only start/stop-play can still burst synth
xruns for up to about 20 s until the fast reset clears it; use DAC + Scarlett if that
matters. Sample-lock of DAC + Scarlett: the DAC drives the graph and the Scarlett follows
with PipeWire's adaptive resampling, so the two do not drift apart, but they keep a fixed
offset of roughly the Scarlett's headroom (512 frames, about 10 ms). Not measured acoustically.

## MIDI controllers

The MIDI router (`midi.autoconnect`, on by default) connects every new MIDI source to the
next free synth MIDI input (1-7), except sources matching `midi.ignore`
(default `*Midi Through*`). Removing a device frees its input. Turn `midi.autoconnect` off
to connect controllers by hand on the MIDI page. Bluetooth MIDI works the same way
(see [bluetooth-midi.md](bluetooth-midi.md)).

## Focusrite Scarlett 2i2 (3rd gen), as measured on the Pi

- USB 1235:8210, class-compliant; the kernel's Scarlett Gen 2/3 mixer driver is loaded.
- Playback: 2 channels (Line/Headphones 1-2), S32_LE (24-bit), 44.1 / 48 / 88.2 / 96 /
  176.4 / 192 kHz. Capture: 2 channels (Mic/Line 1 and 2), same formats.
- PipeWire (UCM "HiFi" profile): one stereo sink, "Scarlett 2i2 3rd Gen Headphones / Line
  1-2", and two mono sources (Mic1, Mic2). Runs at the graph's 48 kHz.
- No MIDI ports.
- Use: a second music output (Music page → output picker), or an input for recording
  (the console's input source). It never takes over the synth on its own.
