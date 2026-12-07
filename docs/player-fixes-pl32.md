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

## 2. One speaker and level model

**Found.** Every time new links were made from a player stream to an AirPlay speaker, the unit
"capped" that speaker at 40 %. New links are made far more often than when a speaker is chosen:
a Spoken speed change restarts its stream, a station or format change re-opens the player's
stream, and AirPlay speakers drop off and re-appear on the network ("AirPlay speaker found").
Each of these silently pulled a speaker the user had set to 88 % down to 40 %.

**Model.**
- *Where it plays*: one list of chosen speakers, shared by Music, Radio, Spoken and Listen
  (unchanged: `music/outputs.json`).
- *How loud each speaker is*: each speaker's own level, set only by the user, kept per speaker
  (by its name without the network address) in the same file. When a speaker's node is
  re-created or re-linked, the unit puts back the user's level. A level changed on the same node
  by another app is taken as the user's new level.
- *First use only*: a speaker that has never been used from this unit and has no saved level
  starts at no more than 40 %, once, and that becomes its saved level.
- *Player levels*: Music and Radio share the player volume; Spoken keeps its own speech level.
  None of them is changed by switching players, by speed, or by a speaker coming back.
- The DAC level (0.70) and the synth master are never touched.

## 3. Shared speaker control

One "Speakers" chip (icon plus where it plays now) opens the same picker everywhere: Music,
Radio, Spoken (page head and its bar) and Listen. Listen gets the shared now-playing bar, and its
recordings play on the unit through the chosen speakers (in-browser playback stays as a
secondary option). Before this, Listen's recordings played only in the browser, and its Output
card showed only the DAC, which is where the synth always plays.

## 4. Header synth slider

Hidden on Music, Radio, Spoken and Listen, where it does nothing for what is playing. It stays on
Play, Record, Signals and the other synth views.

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

- Unit: format sniffing and decoder hint; health with a play failure; the speaker level decision
  (restore, adopt, first-use cap, never lower a known level); the recorder link plan.
- On the unit: speed change in Spoken with an AirPlay speaker chosen (level unchanged); switching
  Music, Radio, Spoken (levels and speakers unchanged); the station plays; a radio take has sound
  and plays back on the unit. Playback, queue and levels are put back as found afterwards.
