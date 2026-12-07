<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Player fixes (PL-32): speakers, levels, radio health, recordings

Status: plan, then implemented in the same change. Scope is the shared players (Music, Radio,
Spoken, Listen). Base views and their look stay as they are; the speaker control is one shared
component, not a restructure.

## 1. Stations that do not play

**Found.** "Voice of Indonesia RRI World Service" is served at `…/voi.mp3`, but the server sends
AAC (ADTS, `Content-Type: audio/aac`). The player picks its decoder by the address suffix
first, so the MP3 decoder took an AAC stream, read garbage and stopped after a moment. The
health check only asked "did audio bytes arrive?", so the card kept saying "Checked just now".
The station's own site (voinews.id) links the same address; there is no `.aac` address.

**Fix.**
- The check sniffs the real format of the first bytes (MP3, AAC/ADTS, Ogg, FLAC, MP4) and keeps
  it with the station's health. When the format does not match the address suffix, Play hands
  the player the same address with a format hint (`#.aac`), which is not sent to the server but
  makes the player choose the right decoder. The station now plays as-is; no URL change needed.
- A real play is verified: a few seconds after Play, the unit checks the player actually runs
  this stream with audio moving. If it stopped by itself or reports an error, the station gets
  a **Won't play here** state (with the reason) that a passing reachability check does not
  clear. Only a later successful play clears it.

## 2. One routing and one set of levels (owner decisions, 2026-12-07)

**Found.** Every time new links were made from a player stream to an AirPlay speaker, the unit
"capped" that speaker at 40 %. New links are made far more often than when a speaker is chosen:
a Spoken speed change restarts its stream, a station or format change re-opens the player's
stream, and AirPlay speakers drop off and re-appear on the network ("AirPlay speaker found").
Each of these silently pulled a speaker the user had set to 88 % down to 40 %. The first fix
replaced the cap with "put back the user's saved level" and kept a 40 % cap for a speaker's
first use. The owner then ruled on how levels work:

1. **Levels are human interface controls.** The software never changes a level except to apply
   defaults at startup. The synth master's startup default is −18 dB, applied at every start
   whatever the loaded scene stores.
2. **A chosen speaker that drops off the network stays chosen** and rejoins when it is back.
3. **One common routing and one set of levels for all sources** (Music, Radio, Spoken, Listen,
   Play/synth). The console is modal: one source plays at a time, and changing the source never
   changes speakers or levels. Spoken's own volume is removed; there is one master volume.
   Splitting sources to different speakers may come later, only as an explicit user action. The
   seam is `targets_for_source()` in `music_out.rs`; it returns the one chosen list for every
   source today.
4. **No cap.** The unit reads each AirPlay speaker's current level and leaves it. The 40 %
   first-use cap and the restore-on-relink are removed. The level last set by the user is still
   remembered in `outputs.json`, for display and later presets, and is never written back.
5. **One master volume control in the header on every view.** It is the player volume (MPD
   software volume, 0–100 %). The duplicate volume sliders in the Music bar, the Now Playing
   sheet, the Radio now-playing card and the Spoken bar are removed. The header Synth slider is
   removed from the header; the synth master stays on the Play page's Level card and in the
   Signals patch panel.

**How Spoken follows the master.** Spoken's gain uses the same curve as MPD's software mixer,
(e^(p/25) − 1) / (e^4 − 1), so one slider position is the same loudness for Music, Radio and
Spoken. Spoken follows the master when it starts, when the master changes from the console, and
once a second while it plays (another MPD client may move it). Spoken's `volume` control now
sets the master. A Spoken volume stored earlier (100) is no longer used.

## 3. Shared speaker control

One "Speakers" chip (icon plus where it plays now) opens the same picker everywhere: Music,
Radio, Spoken (page head and its bar) and Listen. Listen gets the shared now-playing bar, and its
recordings play on the unit through the chosen speakers (in-browser playback stays as a
secondary option). Before this, Listen's recordings played only in the browser, and its Output
card showed only the DAC, which is where the synth always plays.

## 4. Header volume

See section 2, point 5: the header shows one Volume slider (the master volume) on every view.

## 5. Recordings that do not play back

**Found.** Rec only ever recorded the synth master. Music, Radio and Spoken play through the
player, which never reached the recorder, so a take made while the radio played is digital
silence (both of today's takes: peak 0.0). They "play", but there is nothing in them.

**Fix.** A take now records what is playing: when the player (Music, Radio or Spoken) is
playing at the start, the take captures the player's stream (the same signal the speakers get,
after the player volume); otherwise it records the synth master as before. The take card says
which source it used and its peak level, and the console marks a silent take as silent.

## 6. Scenes as presets (design only)

See `docs/scenes-presets.md`. Nothing is built.

## Tests

- Unit: format sniffing and decoder hint; health with a play failure; the recorder link plan;
  the routing seam (every source gets the one chosen list); Spoken's gain curve equals MPD's.
- On the unit: Spoken speed change and source switches with an AirPlay speaker chosen (speaker
  levels unchanged, read from PipeWire); Spoken loudness follows the master; the synth master
  is −18 dB after a restart. Playback and the queue are put back as found afterwards.
