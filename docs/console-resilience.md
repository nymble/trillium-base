<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Console resilience and recovery

**Promise:** no single feature can wedge the Trillium Console, and there is always a way back
that needs neither SSH nor a reboot. Three layers, each with a check you can run.

| Layer | Contains a fault in | Recovery without SSH |
| --- | --- | --- |
| 1. Daemon (`tbased`) | one feature's state machine | systemd restarts `tbased` on a stall (`WatchdogSec=30s`) |
| 2. Browser UI | one page, one request, one socket | Retry banner, timed-out requests, auto-reconnect |
| 3. Recovery path | the console app itself | `/recovery` safe-mode page, per-feature resets, rollback, A/B + SD rescue |

## 1. Daemon-side isolation

Rules every feature in `tbased` follows (review checklist):

- [ ] **No lock held across I/O or a wait.** Copy what you need out of the lock, drop it, then
      run the subprocess, USB/MIDI read or network call. (The Zero mic hang and the setup-code
      hang were both this.)
- [ ] **Hard timeout on every external call**: subprocesses through `timeout N`, network
      fetches with a deadline, HTTP handlers wrapped in `tokio::time::timeout` where they block.
- [ ] **Blocking work off the async threads**: `spawn_blocking` or a named thread, never inline
      in a handler.
- [ ] **Long work is a cancellable job** (scan, copy, drive test, measurement) with a status
      endpoint and a cancel endpoint; starting it twice returns the running job.
- [ ] **Liveness is real.** `Type=notify`: `READY=1` is sent after the console port is bound.
      A Tokio task sends `WATCHDOG=1` every `WatchdogSec/2` only after (a) the shared `App`
      state can be locked within 5 s and (b) the console answers `GET /api/v1/info` over
      loopback. Either failing withholds the keep-alive; systemd restarts `tbased` after 30 s.
      PipeWire, MPD (Music keeps playing) and the Pi are untouched.

Code: `rust/crates/tbased/src/sdnotify.rs` (dependency-free `sd_notify`), unit
`home/.config/systemd/user/tbased.service`.

**Activating safely:** install the notify-capable `tbased` first, then the unit, then
`systemctl --user daemon-reload && systemctl --user restart tbased`. An older binary under
`Type=notify` never sends `READY=1` and fails after `TimeoutStartSec=90s`. The rollback
action refuses a `.prev` build without notify support for the same reason.

**Check:** `systemctl --user show tbased -p Type -p WatchdogUSec -p NotifyAccess` shows
`notify`, `30s`, `main`; `journalctl --user -u tbased` has no `watchdog:` warnings; pass =
no watchdog restarts in a 24 h soak.

## 2. Browser and UI isolation

- [ ] **Every request has a deadline.** `api()` uses an `AbortController`: 20 s by default,
      180 s for long jobs (updates, firmware, storage, scans, measurement). A timeout says "it
      may still be working" instead of hanging the page.
- [ ] **Per-page error boundary.** A page that throws or rejects shows an inline notice with
      **Retry** and a link to `/recovery`; the header, nav and Settings stay usable.
- [ ] **No double-click storms.** Identical mutating requests in flight share one answer; the
      button that started one is held `aria-busy` until it settles. `busy(btn, fn)` covers
      handlers that make several requests.
- [ ] **Bounded WebSocket reconnects.** 1 s, 2 s, 4 s ... capped at 30 s, with jitter. A **Link**
      chip in the header shows live or the next retry; after about 30 s offline a banner offers
      **Retry now** and **Recovery**.

Code: `rust/crates/tbased/web/app.js` (`api`, `busy`, `guardView`, `scheduleWs`).

**Check:** stop `tbased` for a minute with the console open: the Link chip backs off to
30 s, the banner appears, and the page recovers on its own when `tbased` returns.

## 3. Always-available recovery path

### Per-feature soft resets

`POST /api/v1/recovery/reset/{feature}` (token, Host/Origin guard). None of them reboot,
interrupt Music playback or change a volume or level.

| Feature | What it does |
| --- | --- |
| `enrollment` | Removes `pair-code`, `pair-code.tmp` and any `pair-code.*` temporaries; clears wrong-guess counts. The console token and paired devices are kept |
| `eq` | Turns every Output chain off (bypass to flat) and cancels a running measurement. Saved bands stay |
| `scans` | Cancels a running Music library scan; reports a Spoken scan (short, not cancellable) |
| `drivetest` | Stops a running drive test as the Abort button does |

### `/recovery` safe-mode page

`GET /recovery` is one inline HTML page compiled into `tbased`: no `app.js`, stylesheet,
font or image, so it works when the main console will not load. It reads the token from this
browser's pairing (or asks for it) and every action asks for confirmation:

| Action | API |
| --- | --- |
| Check daemon health | `GET /api/v1/info` |
| Reset stuck enrollment | `POST /api/v1/recovery/reset/enrollment` |
| Bypass EQ to flat | `POST /api/v1/recovery/reset/eq` |
| Stop scans and drive tests | `POST /api/v1/recovery/reset/scans`, `.../drivetest` |
| Restart console service | `POST /api/v1/recovery/restart`: graceful shutdown (fade-out), exit 75, systemd starts it again (`RestartForceExitStatus=75`). Refused when not run by systemd |
| Roll back to `.prev` | `POST /api/v1/recovery/rollback`: checks `~/.local/bin/tbased.prev` exists, is executable and supports notify; swaps it in atomically (the old build becomes `.prev`, so a second rollback rolls forward), then restarts. Refused cleanly otherwise |
| Restart (the whole unit) | `POST /api/v1/system/power/restart` `{"confirm": true}`: stops audio cleanly, syncs, then restarts the unit through tbase-privd. The page waits for the console to come back |
| Shut down (the whole unit) | `POST /api/v1/system/power/shutdown` `{"confirm": true}`: same steps, then powers the unit off. To use it again, switch its power on |

### OS-level fallback

When `tbased` cannot start at all: the A/B root slots on NVMe (boot the other slot) and the
SD rescue card (`BOOT_ORDER=0xf416` falls back to SD). See [storage.md](storage.md) and, once PR #12
lands, `install-and-first-boot.md` and `sd-lifecycle.md`.

## Escalation ladder

1. Page notice → **Retry**.
2. Feature stuck → its soft reset (Settings or `/recovery`).
3. Console unresponsive → wait 30 s (watchdog), or `/recovery` → **Restart console service**.
4. Bad build → `/recovery` → **Roll back**.
5. Still stuck → `/recovery` → **Restart** (the whole unit).
6. Will not boot → other A/B slot, then the SD rescue card.

## For agents changing the console

- A new feature with state gets a soft reset in `recovery.rs` (`FEATURES`) and a line here.
- A new long-running job gets cancel + status endpoints and a `LONG_API` entry if it may
  take over 20 s.
- Never add an external dependency to `recovery.html`; its test fails if you do.
- Keep base views and look stable: resilience adds wrappers and notices, not redesigns.

## Open items

- Per-card (inside a page) boundaries: today the boundary is per page.
- Enrollment reset clears files by name; once the shared enrollment state machine lands
  (setup-code fix), the reset should call it instead.
- Watchdog activation on the lab unit waits for the next planned deploy.

## Restart and shut down the unit

Settings → Unit and the end of `/recovery` have **Restart** and **Shut down** for the whole
unit. They are separate from the soft resets and from **Restart console service**, which only
restart tbased. Both ask for confirmation and send `{"confirm": true}`. They are refused
while a software update, a firmware update, a drive check, repair or other drive operation, a
drive test or a library copy is running, and a second request is refused while one is pending.
The reply is sent first; then audio fades out, a recording is closed, the disks are synced and
tbase-privd runs `systemctl --no-block reboot` or `poweroff`. No volume or level changes.

tbase-privd is root-owned and is installed by the OS image or `tbase-privd provision`, not by
an app-only release. `GET /api/v1/system/power` reports `supported: false` with the reason
when the helper is missing or predates this feature, and the console shows that reason with the
buttons disabled. A console started by hand (not by systemd, or not on a Trillium Base image)
also reports the controls as disabled, so a development copy cannot power off its host.
Not tested on a unit.
