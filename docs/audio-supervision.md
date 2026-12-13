<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Audio service supervision and AirPlay session recovery

Trillium Base keeps music playing without anyone opening a shell. This page describes what supervises each audio process, the silent AirPlay stall found on 2026-12-12, and the Rust routines in tbased that now detect and heal it. Every adjustment described here is done by tbased code (rust/crates/tbased/src/raop.rs, music_out.rs). Nothing depends on a hand-run command.

## Who supervises what

| Process | Supervisor | Recovers from | Gap before this change |
| --- | --- | --- | --- |
| pipewire, pipewire-pulse, filter-chain | systemd user units | process exit | none for exits |
| wireplumber | systemd user unit | process exit | a long-running WirePlumber can miss a hot-plugged USB card (reported by music_out, no automatic fix yet) |
| tbase-mpd (player) | systemd (Restart=on-failure) and tbased's player watchdog (music.rs) | exit, stuck player | none |
| tbase-airplay-sender (PipeWire raop-discover and raop-sink) | systemd (Restart=on-failure) | process exit | **a dropped AirPlay session inside a live process was never noticed or reopened** |
| tbase-airplay-lladdr | systemd (Restart=always) | process exit, address changes | same session gap as above |
| tbased | systemd | exit (the watchdog in PR #18 adds hangs) | none here |
| Player links to outputs | tbased music_out loop | sinks re-created, speakers leaving and coming back | none |
| AirPlay sessions | **tbased raop.rs (new)** | silent session loss, handshake that never finishes | — |

GET /api/v1/audio/pipewire shows the state of all of these units, the running PipeWire nodes and every AirPlay session, and the Music page's Speakers sheet has a collapsible *PipeWire & AirPlay sessions* panel with the same data.

## The stall of 2026-12-12 (Office)

What was seen: the player was playing and linked to raop_sink.Office.local.10.10.1.141.7000, the sink was running in PipeWire (with 29 errors in pw-top), the speaker answered ping and its TCP port 7000, and **no socket at all** existed from pilab to 10.10.1.141 or 10.10.1.136. Nothing played.

Root cause: PipeWire 1.4.2's raop-sink opens its RTSP session only when the sink's format is set, that is when the sink goes from suspended to running (stream_param_changed, SPA_PARAM_Format). When the speaker closes the session (another AirPlay source such as a phone takes the HomePod over, the HomePod restarts or drops off Wi-Fi briefly), rtsp_disconnected() frees all sockets and sets connected = false, and nothing reconnects while the sink stays running. The player keeps feeding a sink that sends nothing. The sender ran with log.level = 0, so even PipeWire's own log was silent.

Proof: suspending and resuming only that sink (format cleared and set again) opened a fresh session at once: one TCP connection to 10.10.1.141:7000 and two connected UDP sockets, with the player still linked and no volume touched.

## What Office and Office (2) are

Both are first-generation HomePods (model AudioAccessory1,1, AirPlay 2 software 27.2.1, encryption types 0,3,5, so classic unencrypted RAOP is accepted). They are an **Apple stereo pair** named "Office" in Home: both advertise the same tight-sync id (tsid). Office (10.10.1.141) is the **pair leader** (igl=1); Office (2) (10.10.1.136) is the **follower** (igl=0, parent group pgid). Play to the leader, Office: the pair plays as one stereo target. Choosing the follower as well sends the stream twice. The console now labels them *Stereo pair · leader* and *Stereo pair · follower*.

## Session states

raop.rs looks at every raop_sink every 2 s, from the kernel's socket tables (/proc/net/tcp, tcp6, udp, udp6; no external command) and the PipeWire graph that music_out already keeps:

| State | Meaning |
| --- | --- |
| streaming | sink running, something feeds it, an established TCP connection to the speaker's AirPlay port and at least one connected UDP socket |
| connecting | fed and running, no stream yet, for less than 6 s |
| idle | sink suspended or idle, or running with nothing linked to it |
| stalled | fed and running with no stream for 6 s or more. Reason: no active stream (speaker closed the session or another device took it over), or the TCP connection is up but the handshake never finished |
| error | PipeWire reports the sink in error |

## Recovery

- **Automatic.** A stalled session is reopened by suspending and resuming that one sink (pactl suspend-sink NAME 1, then 0, each with a 3 s timeout), which makes raop-sink tear down and open a new session. At most one automatic reconnect per speaker every 60 s and at most 3 in 10 minutes; after that it pauses and posts one console event, so a speaker that another device keeps taking over is never fought over in a loop. A manual reconnect re-arms it.
- **Manual.** Reconnect on the speaker's row in Music → Speakers, POST /api/v1/music/outputs/reconnect {name}, or trillium-base music reconnect NAME. Rate limited to once per 5 s per speaker.
- **Volumes.** Never changed. The sink keeps its volume through suspend and resume; PipeWire re-sends that same value to the speaker when the session opens.
- Every automatic action posts a console event (warn when it starts, info when the session is back, error if it fails or pauses).

## API and CLI

- GET /api/v1/music/outputs — each AirPlay output carries session: state, reason, ip, rtsp, udp_sockets, role, pair_name, pair_leader, model, recovery (stalls, recent automatic reconnects, paused).
- GET /api/v1/audio/pipewire — nodes (pw-top: state, rate, quantum, errors), sessions, speakers (mDNS metadata), services (systemd states), and the thresholds.
- POST /api/v1/music/outputs/reconnect {name}
- trillium-base music sessions, trillium-base music reconnect NAME

## Follow-ups

- Upstream: raop-sink should reconnect after rtsp_disconnected() while the stream runs; once a PipeWire with that fix ships, the automatic reconnect simply never fires.
- Raise the sender's log level to warnings so RAOP errors reach the journal (needs a sender restart, which drops all sessions; do it with the next PipeWire update).
- Automatic WirePlumber recovery for an unclaimed USB card (separate item, PL-48).
