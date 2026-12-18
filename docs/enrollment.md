<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Enrollment: pairing a new device

A new phone, tablet or computer joins the console by exchanging a **one-time pairing code**
for the console token. The code is shown in Settings › Pair another device on an already
paired console, by `trillium-base pair --qr` on the device, and on HDMI at boot
(`trillium-pair-qr.service`). The token itself is never shown, typed or put in a QR code.

All three paths use one implementation, `rust/crates/tbased/src/enroll.rs`
(`enroll::Store`); the HTTP handlers in `api.rs` and the CLI in `bin/tbasectl.rs` only
call it.

## State machine

```text
Idle ──issue──▶ Pending{code, expires, fails}
Pending ──issue(Reuse) with ≥ 60 s left──▶ Pending (same code, same expiry)
Pending ──issue(Rotate), or Reuse with < 60 s left──▶ Pending (new code, fails = 0)
Pending ──redeem(right code)──▶ Idle      file removed before the token is released
Pending ──redeem(wrong)──▶ Pending{fails + 1}
Pending ──fails reaches 20──▶ Idle        code burned
Pending ──now > expires──▶ Idle           removed on the next touch
Pending ──cancel──▶ Idle
corrupt, implausible or unreadable file ──▶ Idle (file removed)
```

Per source address, in memory: 5 wrong codes lock that address out for 10 minutes, without
burning the code for anyone else. The per-code limit (20) is the backstop. A daemon restart
clears source lockouts but not the per-code count, which is stored with the code.

| Entry point | Mode | Notes |
| --- | --- | --- |
| Settings › **Show a pairing code** (`POST /api/v1/pair/code`) | Reuse | Clicking again shows the same code; the button is disabled while a request runs |
| Settings › **New code** (`POST /api/v1/pair/code {"new": true}`) | Rotate | The old code stops working |
| Settings › **Withdraw** (`DELETE /api/v1/pair/code`), `trillium-base pair --cancel` | Cancel | |
| `GET /api/v1/pair/code`, `trillium-base pair --status` | Status | State, time left, failed attempts; never the code |
| `trillium-base pair --qr`, HDMI at boot | Rotate | A fresh code each time. Runs as the console's account, see [privilege separation](assurance/privilege-separation.md#command-line) |
| New device: QR link `#pair=XXXX-XXXX` or the pairing box (`POST /api/v1/pair/redeem`) | Redeem | No token needed; 401 on a miss (after 0.7 s), 429 with `retry_after` when the address is locked out |

## Keys and secrets

| Property | How |
| --- | --- |
| Entropy | `getrandom(2)` (fallback `/dev/urandom`); 8 symbols from 31 (no 0/O/1/I/L) by rejection sampling, about 8.5e11 codes with no modulo bias |
| Comparison | Constant time over the normalised code (letters and digits, upper case); input over 64 characters is a plain miss |
| Single use | The file is deleted under the lock before the token is returned; if deletion fails the request fails and no token is released. Concurrent redeems of one code: exactly one succeeds |
| Expiry | 5 minutes, checked on every operation; an expiry more than one TTL after issue is treated as tampering |
| Storage | `~/.config/trillium-base/pair-code`, mode 0600 in a 0700 directory, `v2 CODE ISSUED EXPIRES FAILS`. Replaced atomically (unique temp file, then rename) without fsync: the code lives five minutes, and on a busy SD card an fsync can wait tens of seconds for the ext4 journal. The console token is written the same way with fsync of the file and the directory. The older `CODE EXPIRES` format is still read |
| Cross-process | An exclusive `flock` on `pair-code.lock`, waited for at most 2 s; every daemon call also gives up after 5 s (then 503 "busy"), so the CLI and the daemon never interleave |
| Memory | Codes are held in a `Secret` that overwrites itself on drop and never prints in `Debug`. The rotated token buffer in the CLI is wiped. The QR picture of the active code is cached in the daemon until the code is replaced, withdrawn or burned |
| Logs | Events say "pairing code created", "console paired", "withdrawn", "destroyed after too many wrong attempts"; never the code or the token. Repeated shows of the same code are not logged again |

## Recovery guarantees

- **Repeated or concurrent "show code" clicks** run one at a time behind an async gate. File
  work and `qrencode` run on blocking threads, never on the two async workers, and
  `qrencode` is killed after 3 s. Every caller gets the code that is actually stored.
- **Bad, expired, replayed or oversized codes** get a clear 401 and change nothing else.
- **Mid-handshake disconnect**: redeem is one request; either the file is gone and the token
  was sent, or nothing changed. A lost response is recovered by showing a new code.
- **Corrupt or missing state file**: treated as Idle and removed; a new code can be issued.
- **Daemon restart while a code is pending**: the code keeps working until it expires, with its
  failure count intact.
- **Poisoned lock**: the token and source-table locks recover the value instead of panicking.

## Root cause of the December 2026 console stall

`POST /pair/code` did its file I/O and ran `qrencode` synchronously inside the async
handler. The daemon runs Tokio with **two** worker threads, so two overlapping clicks
occupied both and every other request, including unauthenticated `/info`, waited about
0.8–1.2 s per burst. The handler also wrote through one fixed temp file (`pair-code.tmp`),
so overlapping requests raced: one got a 400 (rename of a vanished temp file) and another
could be shown a code that was not the stored one, which then failed to redeem. Every click
also minted and logged a new code. While testing the fix live, a first version that fsynced the code file stalled for over 20 s behind a music rescan saturating the SD card's journal; the code file is no longer fsynced and every daemon call is time-boxed. All of this is fixed above and covered by tests in
`enroll.rs`.

## Open

- **S7**: one shared token for every paired device. Per-device tokens issued by redeem,
  listed and revocable in Settings, are the next step; the store above is where they will be
  minted.
- **S1**: plain HTTP, so a code (and the token) can be sniffed on the LAN during pairing.
