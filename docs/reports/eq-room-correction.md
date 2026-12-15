# Parametric EQ, room correction and audio processing for Trillium Base (PL-35)

Research and design only, 2026-12-07. No code, settings or Pi state was changed. The repo
`nymble/trillium-base` was read on the Mac mini at `~/cb/projects/pilab` (read-only). Vendor facts
come from the vendor pages listed in Sources. Licence notes are a technical screening, **not legal
advice**.

**Status 2026-12-08: active.** The measurement microphone is on order, so the EQ work moves from designed to active (E1 to E4 first, E5 calibration when the mic arrives).

Updated 2026-12-07, 6:41 PM PT, with the owner's decisions: selectable recording tap point (default
before Program EQ), measurement planned around the UMIK-1 measurement microphone, headphones on their
own path with on-request AutoEq lookup, and the names "Program EQ" and "Output chain" kept. See
Decisions.

## Summary

- **Two kinds of PEQ, two places in the signal path.** (a) The program PEQ is a taste and tone EQ
  for music and synth, one instance on the shared program bus, the same for every speaker.
  (b) Speaker and room correction is per output: each speaker or zone gets its own correction
  (PEQ biquads, or an FIR from a measurement), its own delay, polarity and trim. Loudness-compensated
  EQ is a third, small stage on the program bus whose curve follows the master Volume position.
- **Graph:** source (one at a time) → program bus (Program EQ, loudness EQ) → per-output chain
  (room EQ / FIR, delay, polarity, output trim, limiter) → speaker (DAC line, AirPlay speaker, AES67
  send). Headphones have their own path from the source: headphone profile EQ, crossfeed, limiter →
  Katana headphone output. This is one EQ feeding many outputs for the program part,
  plus optional per-output chains. It fits the owner's modal, common-routing rule because the program
  bus and the output list never depend on which source plays.
- **Best in class:** Dirac Live (with Bass Control and ART), Trinnov Optimizer, Anthem ARC Genesis,
  Genelec GLM / Smart IP, Neumann MA 1, Roon MUSE, HQPlayer, Lyngdorf RoomPerfect, Sonos Trueplay,
  WiiM RoomFit and PEQ, miniDSP with Dirac, Eversolo room correction. For headphones: Sonarworks
  SoundID, Roon Audeze presets, AutoEq / oratory1990 profiles, Wavelet.
- **Patch panel:** add EQ as insert nodes, one "Program" insert on the bus and one optional "Output"
  insert before each speaker. Keep the look; the new parts are one insert badge per cable end and
  one new card, the Output chain editor.
- **Phase and delay:** the DAC and AES67 paths can be aligned to the sample (AES67 bus delay was
  measured sample-exact). AirPlay cannot: about 1.5 to 2 s of buffering, per device, with no shared
  clock. AirPlay speakers stay outside alignment groups, as the hub plan already says.
- **Ethernet test now:** yes, on one Pi, with the existing multicast loopback (send → loopback →
  receive → bus). It proves levels, EQ shape and sample-exact delay. A second device (a second Pi,
  or the Mac mini with an AES67 virtual sound card) is only needed for two-unit and cross-device
  clock tests.
- **Decisions (owner, 2026-12-07):** recording tap selectable, default before Program EQ; UMIK-1 is
  the measurement mic (Yeti Nano for timing only); presets for EQ and correction sets are a
  first-class use case; headphones separate from speakers, AutoEq lookup online only on request
  behind a new network setting; names "Program EQ" and "Output chain" kept.
- **Engine:** start with PipeWire `filter-chain` builtin biquads, delay and convolver in the same
  AES67 client we already run. Add our own Rust DSP in tbased only if the synth path needs lower
  latency. CamillaDSP is a good fallback (GPL-3.0 or MPL-2.0).

## 1. Current state (from the code and docs)

| Area | Today | Source |
|---|---|---|
| Patch panel (Signals) | Sources left, destinations right; jacks, stereo brackets, cables; drag or click to patch; undo 50; Amber meters; faders per node. A logical "Buses" column on the right holds Record bus, Monitor / master, and three disabled "coming" buses: **Effects, Sidechain, Control** | `docs/console.md` "Signals"; `rust/crates/tbased/web/app.js` (signals section); `state.rs` bus list |
| Player routing | The player streams (MPD and `tbase.spoken`) start with `node.autoconnect = false`; `music_out.rs` links them by node name to the one chosen speaker list in `~/.config/trillium-base/music/outputs.json` (up to 4) | `music_out.rs` |
| Modal, common routing | `targets_for_source()` returns the same list for Player and Synth; it is the seam for an explicit later split | `music_out.rs`; `docs/architecture/README.md` §12 |
| Levels | Levels are user-only; startup default synth master −18 dB; one header Volume (MPD software volume); synth safety: −6 dBFS master cap, DC blocker, −1 dBFS limiter, soft clip | `docs/architecture/README.md` §12; `docs/console.md` "Output safety" |
| Network audio | Sends = `rtp-sink` 48 kHz L24 1 ms; receives = `rtp-source` (5 ms buffer default); buses = `filter-chain` virtual sinks with gain, mute, delay; strips per input. Separate client `tbase-aes67.service` on CPUs 0-2. Off by default | `docs/network-audio.md`; `aoip.rs` |
| Measured AES67 (2026-12-03, one Pi, loopback) | 0 loss over about 45,000 packets; jitter 0.33 ms; loop round trip 6.3 to 7.0 ms (receive settled 3.8 to 7 ms between starts, because no PTP-fixed playout yet); bus delays 0, 480, 4800 samples exact; client 4.7 % of one core; 0 xruns | `docs/network-audio.md` |
| Hub plan DSP | "per-output chain: EQ (biquad), high-pass, delay, limiter"; zones with `zone_delay_us`; sweep-based calibration that applies only after the owner presses apply | `docs/architecture/multi-unit-hub.md` §6, §7 |
| Synth latency | Quantum 64 at 48 kHz = 1.33 ms; MIDI to speakers about 4.1 to 5.4 ms (1 ms attack). Quantum 32 was tried and reverted (xruns, 100 % DSP load) | `docs/latency.md` |
| AirPlay | Both directions add about 1.5 to 2 s; AirPlay speakers are resampled 44.1 kHz followers; hub plan: "not phase-aligned" | `docs/airplay.md`; `docs/architecture/multi-unit-hub.md` §5 |
| Bit-perfect | Music-only mode switches the graph to the file's rate; any DSP in the path breaks bit-perfect | `bitperfect.rs` |
| Presets | Listening presets design: speakers and levels; "Later: per-speaker delay and EQ trims" | `docs/scenes-presets.md` |

No EQ or convolution exists in the product today. The Effects bus on Signals is a placeholder.

## 2. The two kinds of PEQ (question 1)

| | (a) Program PEQ: real-time music and synth | (b) Speaker / room correction | (c) Loudness-compensated EQ |
|---|---|---|---|
| Purpose | Taste, tone, genre, creative sound design | Correct speaker response and room modes at the listening position | Keep bass and treble balance when listening quietly |
| Where | Program bus, once, before the split to outputs | Per output chain, after the split | Program bus, after program PEQ |
| Filters | 5 to 10 bands: peaking, low/high shelf, high/low pass | 10 to 20 biquads per channel, or one FIR per channel from a measurement | Two shelves (low and high) driven by the Volume position |
| Latency | IIR: a few samples | IIR: small, frequency-dependent group delay. Linear-phase FIR: half the filter length | Small |
| Presets | Per listener or genre ("Warm", "Vocal") | Per speaker, per room, per seat (Focus / Global) | Reference level and strength |
| Changes with source? | No. One setting for the program, whatever source plays | No. Belongs to the speaker | Follows the Volume slider only |

**Loudness compensation.** Human hearing loses bass and treble sensitivity as level drops (ISO 226
equal-loudness contours). CamillaDSP's `Loudness` filter is a good model: two shelves boost below a
`reference_level`, reach full `high_boost` / `low_boost` (0 to 20 dB) 20 dB below it, and
`attenuate_mid: true` lowers the mids instead, so it cannot clip when an external volume is used.
EasyEffects has a Loudness plugin using ISO 226-2023. Roon MUSE and Dirac Live have no built-in
volume-tracking loudness; Dirac users switch between static target curves in filter slots.

Rules for us, from the owner's levels rule:
- Loudness EQ is **off by default** and only on when the user turns it on.
- It changes only the EQ curve. It never moves the Volume slider or any speaker level.
- It reads the Volume position the user set. The speaker sliders are left alone.
- Use the mid-cut form (`attenuate_mid`) so boosts never push peaks up; keep the existing −1 dBFS
  limiter and soft clip at the end of each output chain.

## 3. What best-in-class vendors offer (question 2)

| Product | What it is | EQ / correction | Measurement | Time / phase / delay | Notes and source |
|---|---|---|---|---|---|
| **Dirac Live Room Correction** | Licensed software in AVRs, streamers, miniDSP | Mixed-phase correction of frequency and impulse response; Limited Bandwidth 20 Hz to 500 Hz, Full Bandwidth 20 Hz to 20 kHz | Desktop app + measurement mic | Impulse response correction | Target curve per speaker group, "curtains" set the correction range, several filter slots. dirac.com/products/room-correction |
| **Dirac Live Bass Control** | Add-on, needs Room Correction | Sub and speaker bass blending, crossovers | Same | Phase and arrival-time alignment between subs and speakers | Multiple subs. dirac.com/products/bass-control |
| **Dirac Live ART** | Add-on; needs Room Correction, plus Bass Control with subs | MIMO: all speakers act together to reduce room resonances, 20 Hz to 150 Hz | Desktop app + omni mic | First measurement at main seat sets inter-speaker gain and delay | ART-certified device required. dirac.com/products/art |
| **Trinnov Optimizer** | High-end processors | High-resolution FIR + IIR, up to 64 channels | Own 4-capsule 3D mic, localises speakers in 3D | Time and phase alignment, group delay, level alignment | Multi-point, weighted, per-channel targets. trinnov.com |
| **Anthem ARC Genesis** | Anthem AVRs and STR | Room correction; default no EQ above 5 kHz | ARC mic; phone mics in ARC Mobile | Automatic phase adjust (STR); sub distance / time alignment with all-pass; speaker distance delays | Professional Mode target controls: room gain, deep bass boost, tilt. anthemarc.com |
| **Genelec GLM** | Studio monitors (SAM) | AutoCal sets EQ, level and delay per monitor; 5 to 11 parametric filters per monitor | GLM mic, unlimited positions | Time-of-flight delay 0 to 45–200 ms | Each monitor group has its own settings. genelec.com/glm |
| **Genelec Smart IP Manager** | Installed AoIP speakers | 20 filters per speaker (parametric, shelves), presets bass cut, bass roll-off, treble tilt | External tool such as REW | Delay and level per speaker | Profiles stored in the speaker, REST API. genelec.com/smart-ip-manager |
| **Neumann MA 1** | KH monitors | Automatic monitor alignment, stores correction in the speaker | Individually calibrated MA 1 mic | Level and time-of-arrival correction, room modes | Multichannel extension (licensed) up to 7.1.4. neumann.com |
| **Roon MUSE** | Software DSP per zone | Parametric EQ, Procedural EQ, Convolution, Audeze presets, Crossfeed (Bauer) | External tools make IRs | None dedicated | Filter list with fixed Headroom Management and Sample Rate Conversion; 64-bit float; overlap-add convolution. help.roonlabs.com |
| **HQPlayer** | Software player / upsampler | Convolution with FIR filters | External tools | Linear-phase filters add delay | A 128k-tap filter at 96 kHz is about 1.5 s (community report). signalyst.com manual |
| **Lyngdorf RoomPerfect** | Lyngdorf amps | Focus (seat) and Global (room) filters | Included mic; random positions until RoomKnowledge ≥ 90 % | Not a focus | Focus 1 on remote button 1, Global on 9. steinwaylyngdorf.com/roomperfect |
| **Sonos Trueplay** | Sonos speakers | Room tuning | Advanced: iPhone / iPad walk-around. Quick Tuning: built-in mics (Arc Ultra, Era 100/300) | Not a focus | Android: Quick Tuning only. support.sonos.com |
| **WiiM** | Budget streamers | 10-band PEQ plus RoomFit room correction; PEQ applies on top of RoomFit | Mic options in app | Not a focus | RoomFit target: Auto, frequency range, gain limits, Q, smoothing, mic calibration. faq.wiimhome.com |
| **miniDSP** | DSP boxes | Flex: FIR + IIR, PEQ, crossovers, delay. SHD: Dirac Live stereo + 10-band PEQ, no FIR. Flex HTx: 10 PEQ per input/output channel, optional 8-ch Dirac | UMIK mics | Delay per output, matrix | Dirac option on Flex replaces FIR. minidsp.com |
| **Eversolo (China)** | Streamers DMP-A8 / A10 | DSP with PEQ; room correction generates FIR or 20-band PEQ; EvoTune PRO app | USB measurement mic or phone mic (USB recommended) | Not a focus | Target curve, smoothing, range, max gain; left/right separate. eversolo.com |
| **FiiO / HiBy (China)** | Streamers, DAC/amps | FiiO K17: global 31-band PEQ via FiiO Control. HiBy FC4: PEQ written to device | None | None | No room correction found |
| **Audyssey MultEQ XT32** | Denon / Marantz AVRs | Room correction; targets Reference, L/R Bypass, Flat | Included mic | Speaker distances | Dynamic EQ keeps tonal balance as volume drops; Dynamic Volume (Light/Medium/Heavy). manuals.denon.com |
| **Sonarworks SoundID Reference** | Studio software | Headphone and speaker calibration | Own mic for speakers | None | Default headphone target SoundID SR; custom target. sonarworks.com |
| **AutoEq / oratory1990** | Open data and tool | Generates PEQ / graphic EQ for a headphone model against a target | Headphone measurements from contributors | None | github.com/jaakkopasanen/AutoEq |
| **Wavelet** | Android app | Graphic EQ, 5,000+ AutoEq profiles, import | None | None | No native parametric editor. pittvandewitt.github.io/Wavelet |
| **CamillaDSP** | Open-source DSP engine (Rust) | Biquads, FIR convolution, delay, gain, mixer, loudness | External (REW) | Delay, FIR | PipeWire backend; CamillaGUI in the browser |
| **EasyEffects** | Open-source PipeWire effects | Parametric EQ 1 to 32 bands (IIR/FIR/FFT), convolver, loudness | External | None | Community presets |
| **REW** | Measurement tool | Auto-assigns PEQ filters to a target; exports to CamillaDSP YAML, biquad coefficients, IR WAV | Calibrated mic | Measures impulse, phase, decay | Free for personal, educational and commercial use |

Pattern: the leaders split **automatic measured correction** (per speaker) from **manual PEQ**
(taste), and put the taste EQ after the correction (WiiM says this explicitly). Most keep several
filter slots or presets, a target curve the user can tilt, and a limit on boost.

## 4. Headphone EQ and headphone-specific calibration (question 3)

- **How it works:** measure the headphone on a rig (or use a published measurement), compare to a
  target curve, and generate a correction as PEQ bands or an FIR. SoundID uses its "SoundID SR"
  target (matches neutral near-field monitors in a treated room), 500+ headphone profiles and a
  custom target. AutoEq generates settings for many devices; Wavelet applies AutoEq profiles.
- **Decided: headphones are separate from speakers.** Headphones get their own path, their own
  calibration and their own profiles. The headphone path branches from the source, before Program
  EQ and the speaker output chains, so speaker room correction never colours headphones.
  - The Katana has a headphone output, but it is the same PipeWire sink as the line output. When
    the user picks headphones, the common routing (user choice) sends the headphone path to the
    Katana and the speaker output chains are not used. Which output is "headphones" is a user
    setting per output.
  - The headphone path has its own limiter and keeps the headphone-safety ceiling.
- **Crossfeed:** Roon's Bauer crossfeed (presets after Chu Moy and Jan Meier) makes stereo sound
  more speaker-like on headphones. Cheap to add as a small matrix plus filters on the headphone
  profile.
- **Licensing:**
  - AutoEq **code**: MIT. The maintainer said in issue #790 that the licence was meant for the code,
    not the data.
  - AutoEq **measurement data**: third-party; status unclear. oratory1990's database: commercial use
    needs his permission (per the Reddit / AutoEq discussion found).
  - Harman target curves in AutoEq: no reuse licence found.
  - **Decided: do not bundle AutoEq data.** Two ways to get a profile:
    1. **Lookup by headphone model, on request only.** The user types or picks a model and presses
       "Look up". The unit then fetches **one** matching profile from AutoEq and stores it locally
       as a headphone profile. No background sync, no bulk download.
    2. **File import:** AutoEq `ParametricEQ.txt`, REW filters, APO format, from a USB drive or the
       console upload.

### Headphone profile lookup and the offline-first network settings

The egress proposal (`docs/proposals/egress-allowlist.md`) says a unit "should not reach out to the
internet on its own". Lookup therefore needs its own switch, off by default:

```toml
[network]
headphone_profile_lookup = false   # online AutoEq lookup; only runs when the user presses "Look up"
```

- Off (default): the Look up button is disabled with "Online lookup is off. Import a profile file
  instead."
- On: Look up runs once, for one model, on that press. Each lookup is logged as a console event.
- The destination host for AutoEq (GitHub raw or the AutoEq web app) would need to be on the egress
  allowlist if IT applies the default-deny policy. This is a proposal for IT, not a change.

## 5. Closed-loop measurement for custom speaker settings (question 4)

| Mic | Fit | Notes |
|---|---|---|
| Blue Yeti Nano (attached) | Relative timing and a rough first pass only | USB mic, not a calibrated measurement mic, no individual calibration file; fine for arrival-time differences between speakers, not for absolute response |
| **miniDSP UMIK-1 (bought by the owner)** | Measurement mic for EQ and correction | Per-unit calibration file (frequency / dB pairs, plus a 90° file for pointing at the ceiling); serial number in the file header |
| Phone mic (Apple app later) | Convenience | Eversolo and Sonos offer phone-mic measurement; quality varies by phone |

### Guided calibration with the UMIK-1

A new card, "Calibration", walks through these phases. Each phase can be repeated on its own.

1. **Mic and calibration file.** Pick the UMIK-1 on Signals. Import its per-unit calibration file
   (the `.txt` matched to the mic's serial number; choose the 0° or 90° file to match how the mic
   points). The file is stored with the mic and applied to every measurement. Measure the mic's own
   capture latency once with a loopback and store it, for timing.
2. **Placement.** Put the mic at the main listening position, at ear height, pointing as the
   calibration file says. The card shows a short checklist and the outputs to measure.
3. **Level and noise floor.** Record a few seconds of silence; play a short test tone per output;
   set the sweep level well above the noise floor. Sweep level is a test signal, not a listening
   level; the user's speaker levels are not changed.
4. **Sweeps per speaker.** Log sweep (or MLS), one output at a time, per channel (L, R). For AES67
   zones, tag the sweep with a PTP start time.
5. **Multi-position averaging.** Repeat at more positions around the seat (for example 3 to 9).
   Average in the frequency domain with smoothing; keep each position so the user can see the
   spread. Offer Focus (main seat) and Global (all positions) results, like RoomPerfect.
6. **Per-speaker results.** Per output: response before, target curve, proposed PEQ (cut peaks more
   than boost dips; boost limit e.g. +6 dB) or minimum-phase FIR, arrival time, proposed delay and
   trim.
7. **Review and apply.** Before / after curves per speaker. **Nothing is applied until the user
   presses Apply.** Proposed trims are suggestions; the levels rule means the software never
   changes a level by itself.
8. **Verification.** Re-measure with correction on; show before / after against the target. Save the
   result as a named correction set (see Presets).

Multi-speaker homes: run phases 4 to 8 per speaker and per listening seat. Later, a coordinated
low-frequency approach like Dirac ART (MIMO) is research, not a first release.

**Yeti Nano: timing only.** Use it for arrival-time differences between speakers (zone delay),
not for EQ.

Where the maths runs: off the audio thread, on CPUs 0-2, as a job (Python / numpy with REW-style
methods, or Rust). Only filter coefficients are sent to the audio path.

## 6. Processing graph and patch panel (question 5)

Answer: **both**. One program EQ on the shared program bus feeds all outputs; each output can then
have its own chain with its own settings, or none (bypass).

```mermaid
flowchart LR
  subgraph SRC["Sources (one plays at a time)"]
    MU[Music]
    RA[Radio]
    SP[Spoken]
    LI[Listen]
    SY[Synth / Play]
  end
  SRC --> PB
  subgraph PB["Program bus (shared)"]
    PEQ["Program EQ<br/>taste / tone"] --> LE["Loudness EQ<br/>follows Volume (opt-in)"]
  end
  PB --> C1
  PB --> C2
  PB --> C3
  subgraph C1["Output chain: DAC"]
    D1["Room EQ / FIR"] --> D2["Delay / polarity"] --> D3["Output trim"] --> D4["Limiter"]
  end
  subgraph C2["Output chain: AirPlay speaker"]
    A1["Room EQ (optional)"] --> A2["Trim"]
  end
  subgraph C3["Output chain: AES67 send / zone"]
    N1["Room EQ / FIR"] --> N2["Zone delay"] --> N3["Trim"] --> N4["Limiter"]
  end
  C1 --> DAC[(Katana DAC)]
  C2 --> AIR[(AirPlay speaker<br/>not phase-aligned)]
  C3 --> AES[(AES67 receivers / leaves)]
  SRC -. "headphone path (when headphones chosen)" .-> HPP
  SRC -. "record tap: before Program EQ (default)" .-> RC
  PB -. "record tap: after Program EQ" .-> RC
  RC[["Recorder: tap selectable"]]
  subgraph HPP["Headphone path (separate)"]
    HP1["Headphone profile EQ"] --> HP2["Crossfeed (optional)"] --> HP3["Limiter"]
  end
  HPP --> HPJ[(Katana headphone output)]
```

Notes:
- **Headroom:** program PEQ boosts and loudness boosts can clip. Add one headroom trim on the
  program bus (Roon has fixed "Headroom Management"), shown to the user, never auto-applied to
  speaker levels.
- **Bit-perfect:** if any stage is on, the path is processed; show "Processed" instead of
  "bit-perfect". Offer a bypass that removes every stage with a click-free crossfade.
- **Recordings (decided):** the recording tap point is **selectable**. Default: **before Program
  EQ** (clean source). Option: **after Program EQ** (what you hear). The choice sits on the Record
  page and is stored per take in `record.toml`.
- **Headphones (decided):** the headphone path is separate from the speaker output chains and has
  its own profile EQ and crossfeed.
- **Later split:** if sources are ever sent to different speakers, the program bus can be
  duplicated per route; each route keeps the same structure.

### Patch panel sketch (Signals, new cards only)

Keep the existing two-column panel, jacks, colours and legend. Add:

```
 SOURCES                    PROGRAM                 OUTPUTS
 ┌──────────────┐     ┌───────────────────┐   ┌──────────────────────────┐
 │ MPD          ○─────┼──▶ [ Program EQ ] ┼──▶│ Katana DAC      [Out ▸]  │
 │ tbase.spoken ○     │     PEQ · Loudness│   │   Room EQ · Delay 0.0 ms │
 │ Trillium Synth○    │     [Edit]        │   │ Dining (AirPlay)[Out ▸]  │
 └──────────────┘     └───────────────────┘   │   no correction          │
  Buses: Record · Monitor/master              │ AES67 tbase-tx-z1[Out ▸] │
  Effects (turns into "Program EQ insert")    │   Room EQ · Delay 41.2 ms│
                                              └──────────────────────────┘
```

- Insert badge on a node: a small chip "EQ" or "EQ · D" (with delay) on the node band; hollow when
  bypassed. Clicking it opens the card below.
- **New card "Output chain"** (opened from a speaker's badge or from the Speakers picker):
  1. Correction: Off / PEQ / FIR file; band list (type, freq, Q, gain) and a curve plot with
     measured and target lines.
  2. Delay: ms, samples, distance (ft / m); polarity invert.
  3. Output trim: shown, user-only.
  4. Correction sets: save / recall (ties to listening presets, which already plan "per-speaker
     delay and EQ trims").
- **New card "Program EQ"**: bands, presets, loudness EQ on/off with reference and strength.
- **New card "Headphones"**: headphone profiles, model lookup (on request), file import, crossfeed.
- **New card "Calibration"**: the guided UMIK-1 calibration.
- **New card "Presets"**: save and recall EQ and correction sets (below).
- Apple app: same cards over the same API; editing bands on a phone is fine with sliders and a
  curve; measurement with the phone mic is a later option.

### Presets: save and recall EQ and correction sets (first-class use case)

| Preset kind | Holds | Used for |
|---|---|---|
| Program EQ preset | Program PEQ bands, loudness EQ on/off with reference and strength, headroom trim | Taste per listener or genre |
| Correction set | Per output: room EQ / FIR, delay, polarity, and the measurement it came from (mic, calibration file, positions, date) | Per room, seat (Focus / Global) or speaker setup |
| Headphone profile | Headphone EQ bands or FIR, target, crossfeed, source (AutoEq lookup or import) | Per headphone model |
| Listening preset (existing design) | Chosen speakers and levels | Rooms; can link to a correction set |

- Save from the current state ("Save as preset"), name it, recall it from the console, the Apple
  app, `trillium-base preset <name>` or the API.
- Recalling a preset changes EQ and correction only. It does not change any level by itself; levels
  stay with the user (levels rule). A listening preset that holds levels keeps its existing safe
  recall rule.
- A/B: switch between two presets with a click-free crossfade.
- Stored in config (for example `<config>/eq-presets.toml` plus FIR files), included in backup.

## 7. Phase and precise delays (question 6)

| Output | Clock | Latency | Can be aligned? |
|---|---|---|---|
| Katana DAC (I2S) | Graph driver | Quantum 1.33 ms + DAC buffer about 2.67 ms | Yes, sample-exact delay in its chain |
| AES67 send / leaf | PTP when multi-device mode runs | Packet 1 ms + receive buffer (5 ms default) + chain; loop round trip measured 6.3 to 7.0 ms; receive playout varies 3.8 to 7 ms between starts until `sess.ts-direct` with PTP | Yes, once fixed playout is on; bus delay already sample-exact |
| AirPlay speaker | Its own; 44.1 kHz resampled follower | About 1.5 to 2 s. PipeWire `raop.latency.ms` default 1500 ms, floor 250 ms, and a larger receiver request wins | **No.** Exclude from alignment groups |
| USB interface | Own crystal, resampled follower | Extra ms | Measured only |

- Resolution: one sample at 48 kHz is 20.8 µs, about 7 mm of sound travel (343 m/s). Whole-sample
  delay is enough for rooms and zones; the hub plan targets ±100 µs between zones.
- Phase: polarity invert is trivial. Frequency-dependent phase uses all-pass biquads
  (`bq_allpass`) or a designed FIR. Linear-phase FIR adds latency of half its length, so use
  minimum-phase designs for the synth path.
- Concert / multi-speaker: delay nearer speakers so all arrive together at the reference point;
  add an optional Haas offset. Same formula as hub plan §7.

## 8. Ethernet output streams to test now (question 7)

**Yes, on the current Pi**, using the existing loopback: a send with `loopback: true`, a receive on
the same group, a bus. No second device is needed to prove EQ shape, level and delay accuracy.
A second device is needed for two-unit clock tests, cross-device sync, and a real AES67 receiver.

| Sink | Use | Needs |
|---|---|---|
| Pi loopback (exists) | Levels, EQ response, delay exactness, CPU | Nothing new |
| Second Pi 5 + DAC | Two-unit PTP, fixed playout, zone alignment | Hardware (hub plan phase 2) |
| Mac mini (M4, macOS 26.6.2) with Merging VAD or Lawo VSC | Independent AES67 receiver; record and analyse on the Mac | Driver install on the Mac (approval); IT notice for multicast |
| Loopback cable DAC out → mic in (Yeti) | Acoustic check, end-to-end latency | Cable / placement |

Test plan (lab, no level changes beyond the test tone; restore afterwards):

1. Snapshot `aoip.json`, mode, outputs and levels.
2. Create send `t1` (loopback), receive `r1`, bus `b1` with input `recv:r1`. Feed the send from
   `monitor:dac` or a test-tone source.
3. **Baseline:** −30 dBFS 1 kHz tone; check received RMS (doc: −39.02 dBFS through a −6 dB strip).
4. **PEQ:** add `bq_peaking` at 1 kHz, +6 dB, Q 1 to the bus strip. Sweep 20 Hz to 20 kHz (log
   sweep) and compare recorded response to the computed biquad curve within 0.1 dB.
5. **Delay:** set 480 and 4800 samples; cross-correlate send vs receive; expect exact, plus the
   network offset. Repeat 10 client restarts to show the receive-offset spread.
6. **FIR:** load a minimum-phase IR in the convolver; measure added latency and CPU.
7. **Load:** 4 outputs × 20 biquads, then + FIR; watch `pw-top`, xruns, CPU 3.
8. Turn network audio off and restore the snapshot.

## 9. Knobs, controls, presets and calibrations in leading products (question 8)

| Control | Seen in | Proposal for Trillium |
|---|---|---|
| PEQ band: type, frequency, gain, Q | Roon, WiiM, miniDSP, Eversolo, Genelec Smart IP (20 filters), FiiO | Yes, 10 bands program, 20 per output |
| Band types: peak, shelves, HP/LP, notch, all-pass | PipeWire builtins; Genelec | Peak, low/high shelf, HP/LP, all-pass |
| Target curve with tilt, bass boost, curtains | Dirac, ARC Professional Mode, WiiM RoomFit, Eversolo | Target editor in measurement card |
| Correction range and max boost | Dirac curtains, WiiM, Eversolo | Limit boost (default +6 dB) |
| Filter slots / presets | Dirac slots, Lyngdorf Focus/Global, Genelec profiles | Presets: Program EQ presets, correction sets, headphone profiles |
| Delay (ms, distance), polarity | Genelec, ARC, miniDSP, hub plan | Yes, per output |
| Level alignment / trim | Trinnov, Genelec | Suggest only; user sets |
| Sub / bass management | Dirac Bass Control, ARC | Later |
| Loudness compensation | Audyssey Dynamic EQ, CamillaDSP, EasyEffects | Opt-in, program bus |
| Headphone profile / target | SoundID, AutoEq, Roon Audeze | Separate headphone path; model lookup on request; file import |
| Crossfeed | Roon (Bauer) | Headphone profile option |
| Headroom management | Roon | One program headroom trim |
| Measurement: mic choice, calibration file, positions | Dirac, Trinnov, Lyngdorf, UMIK | Mic picker, calibration file, multi-position |
| Before / after curves, apply button | Most | Yes; apply only on user action |
| Bypass / A-B | Most | Yes, click-free |

## 10. Implementation options, latency and CPU (question 9)

| Option | Latency added | CPU | Fit | Licence vs `GPL-3.0-or-later OR LicenseRef-Commercial` |
|---|---|---|---|---|
| **PipeWire filter-chain** builtins: `bq_*`, `delay`, `convolver`, `mixer`, `linear` | IIR: within the graph cycle. A separate client process can add scheduling; measure. Convolver blocksize 64 to 256 samples (1.33 to 5.33 ms at 48 kHz) | Low; AES67 client with send/receive/bus used 4.7 % of one core | Already used by `aoip.rs`; live parameter changes via `pw-cli set-param` | PipeWire MIT (some ALSA/JACK parts LGPL/GPL-2) → GREEN as system library. libsndfile (IR loading) LGPL-2.1 → dynamic OK. SOFA needs libmysofa BSD-3 → GREEN |
| **CamillaDSP** (separate process, PipeWire backend) | One extra buffer hop; configurable | Low to moderate | Good config model, loudness filter, FIR; hub plan: keep out unless filter-chain is too limiting; not in apt | Dual GPL-3.0 or MPL-2.0 → AMBER/GREEN: separate process OK for both builds; linking MPL files into tbased is file-level copyleft |
| **Own Rust DSP in tbased** (`biquad`, `fundsp`, `rustfft`, `fft-convolver`) | Lowest: inside the synth callback | Low | Best for synth path; but the player path (MPD → PipeWire) does not pass through tbased, so it would need a PipeWire filter node anyway | All MIT or Apache-2.0 → GREEN |
| LV2 / LADSPA plugins in filter-chain | Depends | Depends | Optional | Check each plugin; e.g. Convolver LV2 is GPL-2.0-or-later → AMBER |

FIR vs IIR:
- IIR PEQ: tiny latency and CPU; corrects magnitude well; phase follows magnitude (minimum phase).
- Minimum-phase FIR: same latency class, can match any magnitude, good for room correction.
- Linear-phase FIR: corrects phase too, but delays by half the filter length (long bass filters mean
  hundreds of ms). Not for the synth.
- Recommendation: IIR PEQ first; minimum-phase FIR later for measured correction.

Sample rates: keep the 48 kHz graph. Store PEQ as parameters (type, f, Q, gain) and recompute
coefficients per rate, so bit-perfect rate changes stay correct. Store FIR per rate or resample on
load (Roon does this and notes it costs quality and CPU).

Latency budget (estimate, to measure):

| Path | Budget |
|---|---|
| Synth → DAC today | about 4.1 to 5.4 ms |
| + program PEQ (IIR) + output IIR chain | + under 0.1 ms processing; + one graph hop if a separate client (measure) |
| + minimum-phase FIR | + 0 to a few ms |
| + linear-phase FIR (long) | + tens to hundreds of ms: music only |
| AES67 zone | about 8 ms hub in to out (hub plan estimate) + zone delay |
| AirPlay | 1.5 to 2 s |

## 11. Recommendations and phased roadmap (question 10)

1. Use the **program bus + per-output chain** model. Program PEQ and loudness EQ on the bus; room
   EQ, delay, polarity, trim and limiter per output.
2. Build on **PipeWire filter-chain** in the existing AES67 client pattern; measure the added hop.
3. Loudness EQ opt-in, mid-cut form, never touches levels.
4. AirPlay outputs: EQ allowed, alignment excluded.
5. Measurement: UMIK-1 with its per-unit calibration file, guided calibration; Yeti Nano for timing
   only. Apply only on user action.
6. Headphones on their own path; profiles by on-request AutoEq lookup or file import; no bundled
   AutoEq data.
7. Presets for EQ and correction sets are first-class: save, recall, A/B.

| Phase | Scope | Size | Needs |
|---|---|---|---|
| E0 Design | Graph, names ("Program EQ", "Output chain"), recording tap, bypass | S | Done: decided |
| E1 Per-output chain | Output chain node per chosen speaker: PEQ (up to 20 bands), delay, polarity, trim display; Output chain card; recording tap selector (default before Program EQ); AES67 loopback tests | M | None |
| E2 Program EQ | Program EQ on shared bus for all sources; Program EQ presets (save / recall / A-B); headroom trim; bypass | M | E1 |
| E3 Loudness EQ | Opt-in ISO 226-style shelves following Volume | S | E2 |
| E4 Headphones | Separate headphone path; headphone profiles; file import; on-request AutoEq lookup with `[network] headphone_profile_lookup` (default off); crossfeed | S–M | IT allowlist for the AutoEq host if the egress policy is applied |
| E5 Calibration | Guided UMIK-1 calibration: calibration file import, placement, sweeps, multi-position averaging, per-speaker results, verification; save as correction set | L | UMIK-1 (bought) |
| E6 FIR and alignment | Minimum-phase FIR per output; PTP fixed playout; zone alignment | L | Second Pi or Mac AES67 receiver |

### Decisions (owner, 2026-12-07)

| # | Decision | Applied in |
|---|---|---|
| 1 | Recording tap point is selectable; default before Program EQ (clean source); option after it (what you hear) | §6 graph and notes; roadmap E1 |
| 2 | The owner bought a miniDSP UMIK-1. Measurement is planned around it: per-unit calibration file import, guided calibration (placement, sweeps, multi-position averaging, per-speaker results, verification). Yeti Nano for timing only. Preset selection (save and recall EQ and correction sets) is a first-class use case | §5; §6 Presets; roadmap E2, E5 |
| 3 | Headphones are separate from speakers: own path, calibration and profiles. Lookup by model fetches one profile from AutoEq only when the user asks, behind a new network setting (offline-first). File import too. No bundled AutoEq data | §4; §6 graph; roadmap E4 |
| 4 | Names "Program EQ" and "Output chain" kept | Throughout |

## Sources

- Dirac: https://www.dirac.com/products/room-correction , https://www.dirac.com/products/bass-control , https://www.dirac.com/products/art , https://helpdesk.dirac.com/en/dirac-live/Dirac-Live-Active-Room-Treatment-ART-FAQ-9be7
- Trinnov: https://www.trinnov.com/en/technologies/active-acoustics/optimizer/ , https://www.trinnov.com/en/technologies/active-acoustics/3d-microphone/
- Anthem ARC Genesis: https://anthemarc.com/arc-genesis/advanced-settings/review-summary-and-upload.php , https://www.audioholics.com/editorials/anthem-updates-to-arc-genesis-room-correction
- Genelec: https://www.genelec.com/glm , https://www.genelec.com/smart-ip-manager
- Neumann MA 1: https://www.neumann.com/en-us/products/monitor-accessories/ma-1
- Roon MUSE: https://help.roonlabs.com/portal/en/kb/articles/muse , https://help.roonlabs.com/portal/en/kb/articles/dsp-engine-convolution , https://help.roonlabs.com/portal/en/kb/articles/dsp-engine-crossfeed , https://help.roonlabs.com/portal/en/kb/articles/audeze-presets
- HQPlayer: https://community.roonlabs.com/t/hqplayer-roon-delay-out-of-sync/80394/8
- Lyngdorf RoomPerfect: https://steinwaylyngdorf.com/roomperfect/
- Sonos Trueplay: https://support.sonos.com/en-us/article/tune-your-sonos-speakers-with-trueplay
- WiiM RoomFit: https://faq.wiimhome.com/en/support/solutions/articles/72000647399-introducing-roomfit-settings , https://faq.wiimhome.com/en/support/solutions/articles/72000642022-understanding-the-differences-and-relationship-between-eq-and-roomfit-room-correction
- miniDSP: https://www.minidsp.com/products/streaming-hd-series/shd-series , https://www.minidsp.com/products/minidsp-in-a-box/flex , https://www.minidsp.com/products/acoustic-measurement/umik-2
- Eversolo: https://www.eversolo.com/en/products/evotune , https://music.eversolo.com/dmp/instruction/Eversolo_Room_Correction_Guide.pdf
- FiiO K17: https://fiio.com/K17
- Audyssey: https://manuals.denon.com/AVRX8500H/NA/EN/GFNFSYphwaueoj.php
- Sonarworks: https://www.sonarworks.com/blog/learn/what-are-the-target-curve-options-available-in-soundid-reference
- AutoEq licence: https://github.com/jaakkopasanen/AutoEq/issues/790
- Wavelet: https://pittvandewitt.github.io/Wavelet/Features/
- CamillaDSP: https://github.com/HEnquist/camilladsp/ , https://docs.rs/camilladsp/latest/camilladsp/config/struct.LoudnessParameters.html
- EasyEffects: https://github.com/wwmm/easyeffects
- REW: https://www.roomeqwizard.com/help/help/html/eqwindow.html
- PipeWire filter-chain: https://docs.pipewire.org/page_module_filter_chain.html ; RAOP sink: https://docs.pipewire.org/devel/page_module_raop_sink.html
- AES67 on Mac: https://www.merging.com/support/downloads , https://lawo.com/products/lawo-vsc/
- Rust crates: https://crates.io/crates/biquad , https://crates.io/crates/fundsp , https://crates.io/crates/rustfft , https://github.com/neodsp/fft-convolver
- Repo (read-only): `docs/network-audio.md`, `docs/architecture/README.md`, `docs/architecture/multi-unit-hub.md`, `docs/latency.md`, `docs/console.md`, `docs/airplay.md`, `docs/music.md`, `docs/scenes-presets.md`, `rust/crates/tbased/src/aoip.rs`, `rust/crates/tbased/src/music_out.rs`, `rust/crates/tbased/src/state.rs`
