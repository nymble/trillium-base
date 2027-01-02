<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Home apps: requirements

Status: **draft for the owner's review, 2026-12-19. Design only; nothing here is built.**

What Trillium Base needs to grow from an audio unit into the one interface for the home: media, home
control, cameras, mail, messages and music making. Security: [home security
requirements](assurance/home-security-requirements.md) (HS, LM). Model: [local-llm.md](local-llm.md). Sorting files: [file-sorting.md](file-sorting.md).

## 1. What exists and what is new

| Area | State | Work |
| --- | --- | --- |
| Music, radio, AirPlay, spoken word | Built | Show in the new app |
| MIDI, synth, engines, scenes, recording | Built | Show in the new app; patch proposals |
| Film and book pods | Draft pull request #50, read-only | Show in the new app |
| Native app | [Mac requirements](mac-console-requirements.md) only | New: iPhone, iPad and Mac |
| Home control, cameras, inbox, voice messages | None | New apps |
| Local model | None; new G1 wording accepted 2026-12-19, not yet applied | New service |

## 2. The no-AI rule

**Every app is complete without a model. A model may save the owner time; it never adds a function that has
no other way to be done.** The model may be absent, switched off, busy, broken or not worth its cost.

| ID | Requirement | Accept when |
| --- | --- | --- |
| NA1 | Every function can be done by a person in the app, without a model | A written walk-through of each app passes with the model not installed |
| NA2 | The model is a separate, optional package. The product builds and passes all tests without it | CI runs the full suite with the `assist` feature off and on |
| NA3 | Rust code gives every input a defined, safe outcome: done, refused with a reason, or sent to a person | No catch-all error, no silent skip, no panic under fuzzing |
| NA4 | Code decides; the model only suggests. The same input gives the same decision with or without it | Outcomes compared in a test, as in [file-sorting.md](file-sorting.md#6-accept-when) |
| NA5 | If the model is missing, its button is hidden and the normal screen stays. No waiting and no error | Stop the service during each job |
| NA6 | No function needs paid tokens, an account or the internet. Features whose purpose is online, such as radio and mail fetch, are the exception | Tested in offline mode |
| NA7 | Manual work is quick: group by reason, act on many, filter, search, undo, keyboard | 100 review items in 10 minutes *(target, not measured)* |
| NA8 | An accepted suggestion is stored as an ordinary decision and works later without the model | Remove the model; decisions still apply |
| NA9 | Build the manual version first. Add a model only where measured time saved justifies it | Before and after times are recorded |

NA3 does not promise that code always knows the right answer. It promises that nothing is lost, guessed or
left undefined when it does not.

### What each app does without a model

| App | Complete without a model | A model may add |
| --- | --- | --- |
| Home control | Buttons, scenes, schedules, rules, fixed spoken phrases | Understands unusual phrasing |
| Cameras | Recording, zones, alerts, timeline, search by time and zone | A written daily summary |
| Inbox | Sender and list rules, filters, search, reply templates | Suggested label, short summary |
| Voice messages | Record, play, send, search by person and date | Summary of a transcript |
| Files and library | Full sort, review list, undo | Suggestions on the review list |
| Music making | All editing, presets, random and morph within limits | A patch from a description |

Speech to text is also a model. It is optional too: a message without a transcript still plays.

## 3. Where things run

| Unit role | Runs | Does not run |
| --- | --- | --- |
| **Studio** (configuration A or B, with DAC) | Audio, MIDI, synth, playback | Model, cameras, home hub |
| **Home** (configuration C: 16 GB, NVMe, no DAC) | Home control, camera recording, inbox, voice, small model | Real-time audio |
| **Helper** (optional larger computer on the LAN) | Larger models, long jobs, encrypted backups | Anything the house depends on |

- **PL1** The home works with the helper off.
- **PL2** One app shows all units. A unit's role is a setting, not a different image.
- **PL3** Each unit makes its own access decisions. Reaching one unit gives no rights on another.

## 4. The app: the main interface

One SwiftUI app for iPhone, iPad and Mac. The web console stays for setup, recovery and other systems.

| ID | Requirement | Accept when |
| --- | --- | --- |
| UI1 | Find, pair and switch between units | Two units appear; pairing by QR pins each unit's key (N5) |
| UI2 | Sections: **Home, Listen, Play, Security, Inbox, Ask** | Sections the key has no right to are hidden, and the server also refuses them |
| UI3 | Same API as the web console; no private endpoints | Every call the app makes is in `/api/v1/endpoints` |
| UI4 | Stop sound, lights and panic work in one tap and without the model | Tested with the model service stopped |
| UI5 | Approval screen for agent proposals: exact action, target, data used, and where the request came from | Approving one action never approves a second |
| UI6 | Notifications carry no private content by default | Lock screen shows "Activity at a camera", not a picture or mail subject |
| UI7 | Remote use through the owner's VPN only | No relay service, no forwarded port |
| UI8 | VoiceOver, keyboard use and Dynamic Type on every screen | Accessibility audit has no blocking issue |
| UI9 | Losing every phone does not lock the owner out | Recovery from the unit's screen or USB is tested |

Apple's push service sees that a notification was sent. UI6 keeps its content empty. Push also needs a
sending credential and an internet route, so the first version should notify only while the app can reach
the unit.

## 5. App platform changes

| ID | Change | Why |
| --- | --- | --- |
| PF1 | Manifest schema 2: kinds `home`, `camera`, `inbox`, `messages`, `assistant` | `apps.rs` rejects kinds outside its list |
| PF2 | Manifest lists `capabilities` the app offers and needs | HS1 to HS3 |
| PF3 | `network` entries name the allowed destinations, and the system enforces them | HS6; today `outbound` is only a declaration |
| PF4 | Support `source = "oci"` for non-real-time apps: rootless Podman, digest-pinned | Frigate and Home Assistant ship as containers. `app-manager.md` defers this |
| PF5 | Per-app `data` class: `none`, `personal` or `sensitive`, with retention | HS10, HS12 |
| PF6 | Per-app CPU, memory, disk and I/O limits, never on CPU 3 | LM10, HS8 |
| PF7 | Install, update, roll back and remove with data kept or deleted, as already designed | [app-manager.md](app-manager.md) |

## 6. New apps

### Home control

Home Assistant runs as a hidden backend, not a second interface. Trillium holds the only token.

- **HC1** Covers lights, climate, switches, scenes, shades and sensors. Locks, garage and alarm are a
  separate group under `ControlAccess` (HS3, HS4).
- **HC2** The owner picks which devices are exposed. Nothing is exposed by default.
- **HC3** Common actions take under 300 ms from tap to command sent on the LAN. *Target, not measured.*
- **HC4** Automations are fixed rules. The model may draft one; the owner reviews and enables it.
- **HC5** If Home Assistant stops, wall switches and locks still work by themselves.

### Cameras and physical security

Frigate is the candidate recorder. Cameras are wired (PoE) with H.265 video and local streams.
The Pi 5 decodes H.265 in hardware but H.264 only on the CPU. *To check: Frigate's H.265 preset on a Pi 5.*

- **CM1** Recording is continuous or on motion and never depends on the model or the internet.
- **CM2** Object detection runs in the camera or on the helper. Frigate
  [advises against](https://docs.frigate.video/frigate/hardware) detection on the CPU and no longer
  recommends Coral for new installs. Its Pi 5 choice, Hailo, needs the PCIe connector that the NVMe drive
  uses in configuration C.
- **CM3** Start with two cameras, measure, then add more. State the tested number, not a guess.
- **CM4** Alerts come from rules (person, zone, time). The model may only write the summary.
- **CM5** No face recognition in the first version. Adding it is a separate owner decision.
- **CM6** Set a disk limit for footage, so a full drive cannot stop the unit.
- **CM7** Not a certified alarm. Smoke, carbon monoxide and intruder alarms remain separate devices.

### Inbox (mail triage)

- **IN1** Read-only mail access where the provider allows it. Trillium stores its own labels and
  summaries and does not change the mailbox in the first version.
- **IN2** Never opens links, loads remote images or runs attachments.
- **IN3** Rules do the sorting (known sender, list mail, invoices). The model may suggest a label only for
  what is left.
- **IN4** The job that reads mail has no other tool and no network. A separate fetcher, with no model,
  connects to the mail server only (LM6).
- **IN5** Drafts are text the owner copies or approves. There is no send function in the first version.
- **IN6** Every label shows why, and a correction changes the rules, not the model.

### Voice messages and intercom

- **VM1** Record, send, play and transcribe messages between paired devices and rooms.
- **VM2** Transcription is local. Recordings have a retention period (HS12).
- **VM3** Use Weft for messages between people if it fits; do not design a second secure messenger.
  *To check: whether Weft can carry audio messages.*
- **VM4** Intercom rings first. A room never opens its microphone silently.

### Music making

- **MM1** The model may propose a scene, patch, MIDI pattern or name. It never makes sound in real time.
- **MM2** A proposal is a scene file that passes the existing validation, is loaded to a spare slot and
  is played through `audition`. Nothing overwrites a saved scene.
- **MM3** Proposals never change master level, routing to outputs, or device firmware.
- **MM4** Audio generation and stem separation run on the helper, as files.

## 7. Order of work

| Step | Delivers | Depends on |
| --- | --- | --- |
| 1 | Per-device keys, TLS, pinning, per-route capabilities | Hardening plan phases 4 and 5; HS1 to HS3 |
| 2 | App shell with Listen and Play on the existing API | Step 1 |
| 3 | Model service on the home unit, offline jobs only | G1 change applied; LM1 to LM14; the manual version of each job exists (NA9) |
| 4 | Platform changes PF1 to PF6, then home control | Steps 1 and 2 |
| 5 | Ask: push-to-talk commands for lights and media | Steps 3 and 4 |
| 6 | Cameras | Step 4; camera network |
| 7 | Inbox and voice messages | Steps 3 and 4 |
| 8 | Patch proposals | Step 3 |

Step 3 does not wait for step 1 if it stays on a bench unit with test data.

## 8. Open questions

1. Which home devices, locks and camera models are in use or planned?
2. Which mail provider, and does it offer a read-only scope?
3. Who else in the home needs access, and to what?
4. Is the helper always on, or only sometimes?
5. How many days of camera footage?
