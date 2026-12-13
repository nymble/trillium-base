<!-- Copyright (C) 2026 Paul Lambert. SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Playback architecture: one owner per destination

The console has more than one player: **Music** (MPD, which also plays Radio and Listen takes) and **Spoken** (the `tbase.spoken` PipeWire stream). The synth, the AirPlay receiver, the recorder, EQ measurement and network audio are other sources. This page describes how the players share speakers.

## Model

- **Destination** (`DestKey`): an output sink by PipeWire node name (the DAC, an AirPlay speaker, a USB interface), or `default` when none is in use.
- **Kind**: `music`, `spoken`; `airplay-receiver` and `synth` are reserved.
- **Zone**: one per destination, with at most one **owner** (the media player audible there) and a **parked** entry (the last owner: paused by a switch, or stopped).

The arbiter (`rust/crates/tbased/src/playback.rs`) keeps the zones under one lock and serializes claims end to end.

- **Claim** (a player is about to play on some destinations): any *other* media owner on an overlapping destination is paused first (position kept, bounded wait), then the claimer becomes owner. The displaced player is parked with `switched: true`.
- **Release** (a player paused, stopped, finished or hit its sleep timer): its destinations go quiet. **Nothing resumes by itself** (car-stereo behaviour); the parked entry allows a one-click switch back.
- Claims are keyed **per destination**, not by one global lock: players on disjoint destinations never displace each other.
- A reconcile pass (once a second) keeps the zones true to the players: an owner whose player stopped by itself is released after two reads (not within 3 s of its claim), and a player that started without claiming (another MPD client) is given its destinations.

Queue-only Music actions (`/music/play` with `mode: append` or `next`) never claim. Pausing Music never claims.

## Spoken player lifecycle

`tbase_spoken::engine::Engine` holds one lifecycle lock across every whole start and stop (stop, kill the stream, bounded join, spawn, store), so concurrent requests cannot leave two workers or two `pw-cat` streams. Each run has a generation; only the current one may write the shared run state. Stop kills and reaps the run's stream at once (which frees a worker blocked writing to a stalled stream) and joins the worker within 3 s.

## Step 1 (this build): modal single console

Music and Spoken both play on the speakers chosen in the one output picker, so they always share destinations: starting one pauses the other. It is visible in the console header (a compact **Now playing** chip with Stop, and a switch-back button after a switch), as a one-line note on Music, Radio and Spoken, over the WebSocket (`{t:"playback"}` frames), at `GET /api/v1/playback` and `POST /api/v1/playback/stop`, and with `trillium-base playback [show|json|stop [music|spoken]]`.

The synth is never arbitrated (it plays on the DAC with its own master and limiter). The AirPlay receiver is linked to the DAC by WirePlumber and is not arbitrated yet.

## Step 2 (next): per-player destinations

Each player gets its own destination list (the seam is `music_out::targets_for_source`), so Music can play on Office while Spoken plays on the headphones. The arbiter already handles this: claims on disjoint destinations coexist, claims on a shared destination hand off. The AirPlay receiver then becomes a routed, arbitrated owner.

Volumes are never changed by any of this.


## Step 2: per-player speakers and the signal fabric

**Per-player speakers.** Every player has its own speakers: the default list (the Speakers
sheet with "All players") or its own list (the "Music" or "Spoken" pill). The choice is saved
in `music/outputs.json` as `per_source` next to `outputs`; files without it load unchanged and
every player follows the default. `music_out::plan_per` links each player stream only to its
own speakers, so one player is never linked to another's.

- `GET /api/v1/music/outputs` adds `default` and `per_source: {music|spoken: {override, used}}`.
- `PUT /api/v1/music/outputs` takes `{outputs}` (the default, as before) or
  `{source: "music"|"spoken", outputs: [...] | null | "inherit"}` (null or "inherit": follow the default).
- The arbiter claims each player's own speakers (Hooks::dests(kind)): on shared speakers the
  players hand off as in Step 1; on different speakers they play side by side. When a player's
  speakers change while it plays, reconcile moves it and hands off where they now overlap.

**The signal fabric** (fabric.rs). `GET /api/v1/fabric` reads the PipeWire graph and the
console state and returns:

- origins: player, radio, synth, airplay_rx, aes67_rx, input, or stream (anything else),
  each with state, tags, targets and its PipeWire node;
- destinations: dac, airplay_tx, aes67_tx (mode mix), remote_trillium, output_chain or local, each
  with owner (from the arbiter), health (streaming, idle, stalled, disconnected) and mode;
- links between them, each tracked (the console's routing made it) or not;
- orphans: an untracked Spoken stream (stop), a player linked to speakers it should not play on
  (unlink), the AirPlay receiver mixing into speakers a player owns (unlink), and streams the
  console does not know (report only).

`POST /api/v1/fabric/reconcile` unlinks orphan links, stops an untracked Spoken stream (only a
pw-cat child of the daemon), and reapplies routing. It never touches a volume or level. The
CLI is `trillium-base fabric [show|json|reconcile]`; the console has a Signal fabric view
(Settings, the ⋯ on the Now Playing chip and the Speakers sheet).

## North star

- **One playback engine, many sessions.** Music, Radio, Listen takes and Spoken become
  sessions of a common engine; the UI variants come from tags on a session, not from separate
  players. Several sessions can run at once, each on its own destinations.
- **AES67 streams as first-class sources and destinations.** Ethernet receivers and senders sit
  in the fabric beside the DAC and AirPlay, routable from the same Speakers sheet.
- **Remote Trillium endpoints.** Another Trillium Base or Trillium Zero is a destination (and
  a source) with owner and health like any local speaker.
- **Server-side fabric overview.** The daemon owns the whole picture: what plays where, what
  is linked, and what nobody tracks, with reconcile as the one repair path (no ad-hoc fixes).
