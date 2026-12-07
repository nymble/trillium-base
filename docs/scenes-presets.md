<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Scenes as listening presets (design only)

Status: **design for review; nothing is built.** Follows the one speaker and level model in
`docs/player-fixes-pl32.md`.

## Idea

Today a scene is a synth patch (slots, MIDI routes, synth master, engine). A home listener
also wants one-tap setups such as "Kitchen and dining, quiet", "Whole house party" or "Office
only, late". These are the same kind of thing as a scene: a named, saved state you recall.

Proposal: a **listening preset** is a separate, small object that sits next to synth scenes
(same Scenes page, its own section), so loading a synth patch never moves the music and
recalling a room setup never changes the synth.

## What a preset holds

| Field | Meaning |
|---|---|
| `name` | "Kitchen + dining, evening" |
| `speakers` | the chosen speakers, by level key (`raop_sink.Kitchen.local`, the DAC, a USB sink) |
| `levels` | each speaker's own level (0–1), optional per speaker |
| `player_volume` | Music and Radio player volume, optional |
| `spoken_volume` | Spoken level, optional |
| `max` | an optional ceiling per speaker for the preset (e.g. "late": nothing above 35 %) |

Left out on purpose: the DAC level (stays 0.70), the synth master, the queue and what plays.
A field that is absent is left as it is when the preset is recalled.

## Behaviour

- **Recall** sets exactly the stored fields through the same paths the user uses (the speaker
  picker and the level sliders), so the levels become the user's saved levels and stay put.
  A missing speaker stays chosen and joins when it comes back (same rule as today).
- **Save from now**: "Save these speakers and levels as a preset" in the speaker picker.
- **Safe recall**: when a recall would raise any speaker by more than 20 points while music is
  playing, the levels ramp over about 2 s instead of jumping.
- Recall from the console, `trillium-base preset <name>` and the API
  (`POST /api/v1/listen-presets/{name}/recall`); later from a MIDI control or the Apple app.
- Stored in `<config>/listen-presets.toml`; included in the configuration backup.

## Later

Per-speaker delay and EQ trims (multi-device mode), a "follow me" preset per room, and
schedule-based recall ("quiet after 22:00") through routines.

## Decisions for the owner

1. Separate listening presets (proposed) or one scene type holding both synth and room setup.
2. Whether a preset may also start a source (a station, a playlist) or only set speakers and
   levels (proposed: only speakers and levels).
