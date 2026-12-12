<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Output chain: per-speaker EQ, delay and trim, and speaker measurement

Stage E1 of the [EQ and room-correction plan](./reports/eq-room-correction.md). The names are
fixed: **Output chain** (this page: a filter chain on one speaker's output) and **Program EQ**
(a later stage: an EQ on the programme before it reaches every speaker).

**Off by default.** A fresh unit, and a unit after an upgrade, has no chain. Nothing here
changes a volume, a speaker level or the current audio until someone sets a chain up *and*
turns it on. The trim in a chain is a gain you set; software never moves it.

## What it is

One chain per speaker (up to 4 chains, one per speaker). Each chain has:

| Part | Range | Notes |
| --- | --- | --- |
| EQ bands | up to 20 per channel | Bell, low shelf, high shelf, low pass, high pass, notch, all pass. Frequency 20 Hz to 20 kHz, Q 0.1 to 30, gain -24 to +12 dB. Each band is on both channels, or the left or the right only |
| Delay | 0 to 500 ms | In whole samples (20.8 µs at 48 kHz). The console shows samples and centimetres of air |
| Polarity | normal or inverted | |
| Trim | -48 to +6 dB | A gain in the chain. Yours: there is no auto-gain and no preamp compensation |

**How it runs.** Each chain is its own PipeWire client process, `tbase-eq@<id>.service` (the same
pattern as `tbase-aes67.service`; CPUs 0-2, no `[Install]`, started by tbased only while the chain
is on). It makes a virtual sink `tbase-oc-<id>` and an output stream `tbase-oc-<id>.out` with no
automatic connection. tbased makes the links itself: player → chain sink, chain output → the
speaker, and only while the chain's nodes exist. If the chain is off, missing or crashes, the links
go straight from the player to the speaker, as they always did. A speaker that is
asleep or has a new IP address does not break the chain, because the link is made by tbased from
the speaker's name (the AirPlay name without its address), not from a stored node id.

The filters are PipeWire `bq_raw` biquads. tbased computes the coefficients (the standard RBJ
cookbook formulas, the same as PipeWire's own `biquad.c`) and sends them with `pw-cli set-param`,
so any band type changes live without restarting the unit, and the curve drawn in the console is
the same maths as the audio. 20 slots per channel are always present; unused slots are exact
pass-throughs. Every band is checked before it is used: the filter must be stable and its
coefficients inside the range `bq_raw` accepts.

Settings are in `~/.config/trillium-base/eq.json`; the generated PipeWire config is
`~/.config/pipewire/tbase-eq-<id>.conf` (rewritten by tbased; edits are lost).

### What it does not do yet

- The **synth** is not routed through a chain; only the Music player is. (Program EQ, later.)
- There is **no limiter** in the chain. Boosts can clip: lower the trim yourself. A preamp line in
  an imported file is shown and ignored.
- A chain adds the delay you set and one PipeWire period (64 frames, 1.3 ms at 48 kHz) of its own
  latency; see Cost below. AirPlay speakers have their own, larger and fixed latency, so delay to
  align speakers is meaningful only between speakers of the same kind.
- **Applying a change restarts the filter state.** PipeWire resets a biquad when its settings
  change, so a change while music plays can click once. The console applies when you finish editing a
  field, not while you drag. Change settings with playback paused.

## Using it

Console: **Settings → Advanced → Output chain** (`#eq`), or the *Output chain* link under the
Patch panel.

1. Under *speakers*, choose **Set up a chain** on a speaker. The chain starts flat and off.
2. Add bands (or **Import…** Equalizer APO, AutoEq or REW filter text), and set delay, polarity and
   trim. The plot shows the response of what you have set, left and right.
3. Turn it **on** with the switch (the console asks first). Turn it off to go back to the direct
   path at once.
4. **Check** tests the unit, the nodes and the links, and that the curve matches the settings.
   **Export** gives Equalizer APO text. **Reset to flat** clears the chain; **Remove** deletes it.

**What a take records** is a separate choice: *before the chain* (the default; the player's own
audio, as takes always were) or *after the chain* (what you hear). Each take records which one it
used. It cannot be changed while a take is recording. While a chain is running the bit-perfect
indicator shows the output as *processed*.

## Measuring a speaker

The measurement card prepares for a calibrated measurement microphone (the miniDSP UMIK-1).
The microphone is detected by name; any capture source can be chosen, but only the UMIK-1 with its
own calibration file is meant for response work (a USB podcast mic is for timing only).

1. **Calibration file.** Download the file for your UMIK-1's serial number from miniDSP and import
   it (**Import a calibration file…**, or `trillium-base eq cal import FILE.txt`). The file has a
   header (`"Sens Factor =…dB, AGain =…dB, SERNO: …"`) and `frequency dB` lines. Keep the 0° file
   for pointing the microphone at the speaker, and the 90° file for pointing it up. It is
   stored under `~/.config/trillium-base/eq/calibration/`, per unit.
2. **Sweep.** Choose the speaker (or chain), the channel and the microphone, then **Measure**. The
   console asks first. tbased plays an exponential sweep from 20 Hz to 20 kHz (about 8 s, 11 s in all
   with lead-in and tail) at -24 dBFS *in the file* (adjustable from -50 to -12). How loud that is
   depends on the speaker's volume, which is yours: set it low first. The sweep is refused while
   music or Spoken is playing, and only one measurement runs at a time.
3. **Result.** The recording is deconvolved with the inverse sweep (Farina), windowed, the
   calibration file is subtracted, and the response is saved with its level, signal-to-noise ratio
   and any warnings (clipping, too quiet, no calibration). It can be drawn over the chain's curve
   (level-matched at 0.5 to 2 kHz so the shape is easy to compare), and listed, shown or deleted
   from the console or the command line.

*Play through the Output chain* measures the speaker with its chain on, to check a correction.

Saved measurements are in `~/.local/share/trillium-base/eq-measurements/`.

**Not in this stage:** suggested corrections, the guided multi-position flow, averaging several
positions, per-speaker results for a stereo pair, FIR filters and time alignment. The sign and scale
of the calibration correction should be compared with REW once the microphone is in hand.

## Command line

```sh
trillium-base eq status                     # speakers, chains, state
trillium-base eq setup KEY [--id ID] [--label TEXT]
trillium-base eq band ID add bell 105 1.4 -3.2 [--ch left]
trillium-base eq band ID set 1 freq=110 gain=-2
trillium-base eq delay ID 1.5               # ms
trillium-base eq trim ID -3                 # dB, yours
trillium-base eq on ID | off ID | check ID  # check exits non-zero if anything fails
trillium-base eq import ID filter.txt [--add]; trillium-base eq export ID
trillium-base eq tap [source|heard]
trillium-base eq mic; trillium-base eq cal import FILE.txt [--angle 0|90]
trillium-base eq cal fetch 722-1506         # both UMIK-1 files from miniDSP (needs the internet)
trillium-base eq cal show ID [--points|--json]; trillium-base eq cal list | rm ID
trillium-base eq measure KEY left --yes [--through-chain] [--cal ID] [--position TEXT]
trillium-base eq measurements [show ID | rm ID]
```

Every command checks its input and says what is wrong; the service checks it again.

## API

| Method | Path | What |
| --- | --- | --- |
| GET | `/eq` | Chains (settings, state, curve), speakers, tap, limits |
| PUT / DELETE | `/eq/outputs/{id}` | Create or replace / remove a chain (validated; applied live) |
| POST | `/eq/outputs/{id}/enabled` | `{on}` put the chain in or out of the audio path |
| POST | `/eq/outputs/{id}/flat` | Reset to flat |
| POST / GET | `/eq/outputs/{id}/import`, `/export` | Equalizer APO text (`{text, replace}`) |
| POST | `/eq/outputs/{id}/check` | Checks: unit, nodes, links, settings applied |
| PUT | `/eq/tap` | `{tap: "source"\|"heard"}` |
| GET | `/eq/mic` | Capture sources, UMIK-1 present, calibration files |
| POST / GET / DELETE | `/eq/calibration`, `/eq/calibration/{id}` | Import (`{text, orientation}`), review (serial, angle, sensitivity_db, range, min/max dB, header lines, points), delete |
| POST | `/eq/calibration/fetch` | `{serial}`: download and import the UMIK-1's 0° and 90° files from miniDSP (the owner's request; refused in offline mode) |
| GET / POST | `/eq/measure` | Job state / start (`confirm: true` required) |
| POST | `/eq/measure/cancel` | Stop a running measurement |
| GET / DELETE | `/eq/measurements`, `/eq/measurements/{id}` | Saved results |

## Cost (Pi 5, PREEMPT_RT kernel, quantum 64 at 48 kHz)

Measured on the lab unit on 8 Dec 2026 (the silent bench `scripts/eq-bench.py` runs a scratch PipeWire client with a null sink and a
loopback microphone; nothing reaches a speaker):

- **Response:** a sweep through a chain with all 40 filter slots matches the coefficients tbased wrote to within
  0.14 dB at most and 0.03 dB rms between 40 Hz and 16 kHz.
- **CPU:** a stereo chain (40 biquads, delay, gain) runs at about 1 to 2 % of one core, on cores 0-2 (1.0 % over 45 s
  with a continuous signal through the live chain; 2.0 % in the bench). The isolated audio core is not used. The console's DSP load
  stayed at 6.0 to 6.7 % with the chain running.
- **Latency:** no extra buffering was measurable: with the delay at 0 the chain's output arrived within one sample (0.02 ms)
  of the direct path in the same graph. What you set as delay is added; nothing else.
- **Xruns:** none while a chain ran steadily (45 s of signal, 20 s idle). Turning a chain **on** while the DAC runs costs one
  xrun at the moment its output is linked (4 of 4 times; PipeWire adds a new node to a running graph). Turning it off costs none.
  With music playing that is one short glitch, as in the click note above; with nothing playing it is silent.
- **Live change:** a parameter change while a tone plays gives a one-off step in the output (PipeWire resets the
  filter); the console applies on release for that reason.

The measurement path was checked end to end through a loopback with a synthetic calibration file: the saved curve plus the
calibration curve was flat within 0.7 dB from 30 Hz to 16 kHz once the loopback had settled (its first minute or so is not flat).

## Microphone calibration (console)

Settings, Output chain, Measure a speaker, Microphone calibration. Two ways in, side by side: **Fetch a UMIK-1 file by serial** (type the 7-digit serial printed on the mic, like 722-1506; both the 0° and 90° files are downloaded from miniDSP, checked, and stored under `~/.config/trillium-base/eq/calibration/`; an HTML "no data" page or a file for another serial is refused) and **Import a calibration file** (choose a file, pick 0° or 90°, Import; works offline). Each stored file has **Review**: serial, angle, sensitivity factor, range, correction min/max, point count, the curve on the same log-frequency grid as the EQ plot (with the other angle as a comparison when both exist) and the raw frequency/dB table. Nothing here changes a level or plays a sound.
