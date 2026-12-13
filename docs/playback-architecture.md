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
