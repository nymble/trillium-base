<!--
Copyright (C) 2026 Paul Lambert
SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
-->
# Privilege separation: the console is not root

Closes the core of gap **H3** (requirements **A6**, **A7**, **P1**; see [requirements.md](requirements.md)).

Before this change `tbased` ran as a user service of `lab`, and `lab` has passwordless sudo
for everything. Anyone who took over the console process (a bug in the HTTP API, a malicious
media file reaching a decoder, a stolen pairing token used against a flaw) owned the unit.

## What runs as what now

| Process | Account | Unit | Privilege |
| --- | --- | --- | --- |
| `tbased` (console, synth) | `tbase` (system account, no shell, no sudo; groups audio, dialout, plugdev, bluetooth) | `/etc/systemd/system/tbased.service`, hardened | none: empty capability set, `NoNewPrivileges`, read-only system, no other homes |
| PipeWire, WirePlumber, MPD, AirPlay, engines | `tbase` | `tbase`'s user session (linger) | none |
| `tbase-privd` | root | `tbase-privd.socket` + `.service` | limited capability set and syscall filter; a fixed list of typed operations |
| `lab` | developer account | SSH | unchanged (C0 decision: passwordless sudo for development; see the lab sudo section below) |

The console account cannot use sudo. `tbased` reaches root only through `tbase-privd`.

## tbase-privd

`rust/crates/tbase-priv` holds the request types, their validation, the server, the client and
the provisioning routine.

* The socket is `/run/tbase-priv/priv.sock`, `root:tbase 0660`, so only root and `tbase` can connect.
  The daemon checks the peer's uid again with `SO_PEERCRED` and refuses everyone else.
* There is one JSON request per connection, at most 64 KiB, read with a 10 s timeout. The
  request is an `Envelope { principal, request, secret? }`, and `request` is a closed Rust enum.
  Every field is validated before anything runs (`Request::validate`). Programs are called
  by fixed absolute path, with a cleared environment, no shell and a deadline.
* Each request writes one JSON audit line to the journal: sequence, peer uid and pid, principal,
  request, result and duration. Secrets (share credentials) travel only in `secret`, go
  only to the helper's stdin, and are never logged.
* `tbase-privd` must mount in the host's mount namespace, so its unit can't use
  `ProtectSystem` or `PrivateTmp`. It is limited by a capability bounding set
  (`CAP_SYS_ADMIN`, DAC, `CAP_NET_ADMIN` for ethtool, `CAP_SYS_RAWIO` for SMART), `NoNewPrivileges`,
  `RestrictNamespaces` and `SystemCallFilter=@system-service @mount` instead.

### Inventory of privileged operations

Inventory taken from the code (`grep sudo`, every `Command::new`), before → after:

| # | Operation | Where | Before | Now |
| --: | --- | --- | --- | --- |
| 1 | Drives: check, repair, mount, unmount, unmount-stale, power-off, busy, SMART, udisks rules, fstab release | `tbased/src/storage.rs` | `sudo -n tbase-storage-helper …` | `Storage{cmd}`: tbase-privd runs the same helper; the caller's uid/gid for mount ownership comes from `SO_PEERCRED` |
| 2 | Network library: write/remove credentials, test mount, install mount, mount now, unmount, remove mount, status | `tbase-music/src/smb.rs`, `tbased/src/muslib.rs` | `sudo -n tbase-library-helper …`, plus a fallback `sudo -n mount -t cifs` / `sudo umount` | `Library{cmd}` with the credentials in `secret`; the sudo fallback is removed |
| 3 | SSH on/off | `tbased/src/sys.rs` | `sudo -n systemctl enable/disable --now ssh` | `Unit{ssh.service, enable_now/disable_now}` (allow-list) |
| 4 | PTP: `tbase-ptp4l@<L2/UDPv4>-<0..255>`, `tbase-phc2sys` start/stop | `tbased/src/aoip.rs` | `sudo -n systemctl start/stop` | `Unit{…, start/stop}` (allow-list with a strict instance pattern) |
| 5 | Energy-Efficient Ethernet on eth0: show, on/off | `tbased/src/aoip.rs` | `sudo -n ethtool` | `EeeShow`, `EeeSet{on}` (eth0 only) |
| 6 | AirPlay receiver clock (nqptp) on/off | `bin/tbase-airplay` (run by tbased) | `sudo systemctl enable/disable --now nqptp` | `Unit{nqptp.service, …}` via `tbase-privd call` (sudo only when a developer runs the script) |
| 7 | AirPlay test tone file | `bin/tbase-airplay` | `sudo tee /usr/local/share/…` | written to the caller's cache when the shared path isn't writable |
| 8 | AirPlay status, listening processes | `bin/tbase-airplay` | `sudo ss -p` | `ss -p` (the account sees its own processes) |
| 9 | UF2 bootloader drive mount/unmount (Firmware page) | `tbase-firmware/src/drive.rs` | `sudo -n mount -t vfat` / `umount` | `Uf2Mount{device, write}` / `Uf2Unmount{dir}`. Allowed only for `/dev/sdX[N]`, at most 128 MiB, vfat. The `mount(2)` call is made directly, in a root-owned `/run/tbase-uf2`, with `nosuid,nodev,noexec`, 0700, owned by the caller |
| 10 | Restart the console after an update | `tbased/src/update_cli.rs` | `systemctl --user restart tbased` | `Unit{tbased.service, restart}` (the only action allowed on that unit) |
| 11 | Restart or roll back from `/recovery` | `tbased/src/recovery.rs` | exit status 75 | unchanged (no privilege needed) |
| 12 | System drive report: SMART of NVMe drives, bootloader version and configuration | `tbased/src/system.rs` | (new) | `SystemInspect`: no arguments, read-only; `smartctl`, `rpi-eeprom-config` and `vcgencmd` by fixed path with a 20 s deadline ([system-drive.md](../system-drive.md)) |
| 13 | Install the system on an NVMe drive (partition, format, copy, bootloader) | `tbased/src/system.rs` | (new) | `InstallPlan`/`InstallArm`/`InstallStatus`/`InstallCancel`/`InstallRestart`: drive named by its opaque id, the start must quote the plan's SHA-256, and nothing runs until the unit's power button is pressed; the job runs as the transient unit `tbase-install.service` without network ([system-drive.md](../system-drive.md#installing-on-nvme)) |
| 14 | Write a system release into the idle A/B slot, try it, commit it | `tbased/src/system.rs` | (new) | `SystemUpdateCheck`/`SystemUpdateApply`/`SystemUpdateStatus`/`SystemUpdateTry`: the release is copied out of the console-writable inbox and verified as root (signature with the built-in key, sha256, newer version); the job runs as `tbase-system-update.service` without network and never writes the running slot or the bootloader ([system-updates.md](../system-updates.md)) |
| 15 | Rename the unit (setup guide) | `tbased/src/system.rs` | `tools/tbase-hostname.sh` over SSH | `SetHostname{name}`: one DNS label of 1 to 40 lower-case letters, digits and inner hyphens; runs `hostnamectl`, rewrites the 127.0.1.1 line of `/etc/hosts`, restarts avahi |

These developer command-line paths are not reachable from the console. They are run by `lab` over SSH and keep sudo:
* `trillium-base flash apply` (sysctl, journald, fstab, zram)
* `trillium-base apps` for system-scope units
* `scripts/install-console.sh`
* `bin/tbase-nvme`

## Command line

`trillium-base pair` and `trillium-base update` work on the console's own files. When the console has been
moved to `tbase`, they run again as `tbase` (`tbased/src/console_account.rs`): through `sudo -u tbase` for a login
account, through `runuser` for root. They use `tbase`'s copy of the program, which is never run as root.
An account without sudo rights gets an error and no code. The other commands use the HTTP API with the
console's current token, read the same way. After a rollback everything runs as `lab` again.

The boot QR service runs as `lab`, so it needs `lab`'s passwordless sudo. If that rule is
removed (see below), give `lab` a rule for this one command or change the service first.

## Hardened console unit

`tbase-privd provision` renders the unit as Rust code (`provision::console_unit`), so it is
tested and repeatable. The sandbox settings are:
* `NoNewPrivileges`
* `CapabilityBoundingSet=` (empty)
* `ProtectSystem=strict`
* `ProtectHome=tmpfs` (empty /home, /root and /run/user), with only `/run/user/<tbase>` bound back in
* `ReadWritePaths` limited to `/var/lib/tbase`, `/media/tbase` and `/data/tbase`
* `PrivateTmp`
* `ProtectKernel*`, `ProtectControlGroups`, `ProtectClock` and `ProtectHostname`
* `RestrictNamespaces`, `RestrictSUIDSGID` and `LockPersonality`
* `RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK`
* `SystemCallFilter=@system-service`
* `UMask=0027`

These are kept from the old unit: watchdog, notify, CPU affinity and real-time limits.

Next steps (tracked in [hardening-plan.md](hardening-plan.md)):
* `MemoryDenyWriteExecute`, once tested with every engine and child process
* `DeviceAllow` for `/dev/snd`, the serial ports and block devices
* `IPAddressAllow` set to the LAN scope
* `ProtectProc=invisible`

## Provisioning and rollback (repeatable, in Rust)

```
sudo tbase-privd provision            # dry run: list what would change
sudo tbase-privd provision --apply    # idempotent
sudo tbase-privd provision --status   # JSON: account, units, socket, console
sudo tbase-privd provision --rollback # back to lab's user service, as recorded
```

Apply does the following:
1. Creates `tbase`.
2. Installs `tbase-privd` (root-owned, `/usr/local/libexec/trillium-base/`) and its units.
3. Records `lab`'s audio session (enabled and active units) in `/var/lib/tbase-priv/provision.json`.
4. Copies state, binaries and user units into `/var/lib/tbase`. Nothing in `lab`'s home is changed or deleted. Absolute home paths in text configs are rewritten.
5. Moves the audio session: stops `lab`'s console and session, and masks `lab`'s PipeWire so two PipeWire daemons never fight over the DAC. It then starts `tbase`'s session (linger) and the hardened console unit.
6. Checks that the console answers on :8410.

Rollback stops the new units and restores `lab`'s units exactly as they were recorded. `lab`'s
original binaries in `~/.local/bin` are never touched, so rollback runs the old console unchanged.

`scripts/install-console.sh` runs the routine when privilege separation is on. The image
installs `tbase-privd`, and `tbase-privsep.service` runs it once on first boot.

## Which drives the console may manage

The drive helper acts on any connected filesystem named by UUID. `tbase-privd` therefore decides
first (`tbase-priv/src/drives.rs`), for every UUID a storage request names:

- refused if the filesystem is on a disk that backs `/`, `/boot*`, `/usr`, `/var`, `/home`, `/etc`, `/opt` or swap
  (so the boot disk's partitions are out of reach: no `fstab-release` of the root filesystem, no
  unmount of the firmware partition);
- refused if it is mounted anywhere but `/data/tbase` or `/media/tbase/<name>`;
- refused if `/etc/fstab` has a line for it whose mount point is not one of those.

Any other drive (an external USB or NVMe data drive) is manageable, since attaching and ejecting those is
the console's job. A UUID with no drive and no fstab line passes the policy; the helper then answers
"not connected" (`fstab-release` of such a UUID is an accepted no-op, `changed: false`). If the boot disk
later moves to NVMe, that disk's other partitions are treated as system too; give data its own drive.

Audit records clip the request text to 512 characters so that one request is one bounded journal line.

## Test record (lab unit, 2026-12-14)

Timings are wall-clock for `provision` on the Pi 5, from the command to "console answers on :8410":

| Step | Time | Result |
|---|---|---|
| apply (lab → tbase) | 5.3 s, 6.3 s | console answers as `tbase`; music library 2,297 albums |
| rollback (tbase → lab) | 8.0 s | console answers as `lab`; its own (older) library; tbase's state untouched |
| re-apply | 6.3 s | tbase library still 2,297 albums |

Two rollback bugs were found and fixed by this test. (1) The old user unit `tbased.service` starts the
synth engines itself and waits for them, and their units are ordered `After=tbased.service`: starting
them in the same systemd transaction deadlocks until the 90 s start timeout. Rollback now starts the
engines in a transaction of their own, just before the console. (2) The console must not connect to PipeWire
while it is still starting, so rollback starts audio, waits for the socket and WirePlumber, lets it settle
four seconds, then starts the console. Apply never starts the engines; the console does.
Rollback keeps the `tbase` account and its files, and re-apply copies only what is missing (never over
tbase's library).

Functional, through the console API as the `tbase` service: album play (state `play`, position advancing, the
DAC sink `RUNNING`); drive eject (unmounted, "Safe to unplug") then attach (mounted at `/data/tbase`,
writable by `tbase`), twice, before and after the drive policy above. Every call showed in the audit log
as `service/internal` or `service/library` with `peer_uid` 999.

Negative tests against `tbase-privd` (`scripts/privd-negative-test.py` sends raw requests over the socket; 71 requests):

| Class | Cases | Outcome |
|---|---|---|
| Peer uid | uid 65534 with group `tbase` (gets past the socket mode); `lab` and `nobody` | the first is refused by the daemon (`denied`, audited as "(not read)"); the others are refused by the socket (mode 0660 root:tbase) before the daemon sees them, so there is no audit line |
| Units | ssh restart, sshd, sudo, tbased stop/disable, nqptp start, PTP priority 999, transport and flag injection, path traversal, newline, user@1000, unknown action | all `denied` or `input` |
| Paths | traversal, `/etc`, `/`, relative, unmount-stale of `/`, `busy /etc`, library subpath/share/host/id injection, UF2 dir and device traversal, system disks | all `denied` |
| UUIDs | root and firmware filesystems for check, mount, unmount, fstab-release, power-off, SMART, udisks rules; option injection, spaces, empty, path; unknown UUIDs | system filesystems `denied`; malformed `denied`; unknown `absent` (except the fstab-release no-op above) |
| Malformed and oversized | bad JSON, truncated, empty, nothing, array, null, invalid UTF-8, 5000-deep nesting, 70 KB principal, 1 MB with no newline, 200 KB secret, 5000-UUID list, wrong types | all `input` or `denied` |

70 of 71 requests were rejected; the one `ok` is the no-op above. The journal held one parseable audit line per
request (71 of 71, contiguous sequence numbers). The first run of this suite found that the helper did not
limit drives to non-system disks and that a 5000-UUID request made a 50 KB audit line; both are fixed above.

## The lab account's passwordless sudo: not changed here

`lab` still has `NOPASSWD:ALL` (`/etc/sudoers.d/90-cloud-init-users`) and the two narrow helper rules. The
console no longer uses any of it: it runs as `tbase`, which has no sudo, and reaches root only through
`tbase-privd`. The rules matter to anything else running as `lab`, and to the rollback path (the old console
calls the helpers with sudo).

The `lab` and `root` passwords are locked and SSH password login is off, so deleting the rule leaves no way to
root except taking the SD card out. The owner chooses; options, safest first:

1. **Set a `lab` password, then require it.** Set it first (`sudo passwd lab`), check that `sudo` with the password
   works in a second session, then remove `90-cloud-init-users`. Recovery is the password. Provisioning is then
   interactive.
2. **Narrow rule for provisioning.** Replace `NOPASSWD:ALL` with a rule for `tbase-privd provision --status`
   and `--rollback` only. Do not allow `--apply`: it installs a binary from `--bin-dir` as root, which is
   root by another name. Other root work then needs option 1 or 3.
3. **Separate break-glass key.** A second SSH key, kept offline, for an account whose sudo is passwordless;
   the everyday key and the daily sessions have none. Recovery is the offline key.
4. **Leave it** while the Pi is a development machine (the C0 decision), and revisit before the Pi holds
   anything of value or is reachable beyond the home network.

Whichever is chosen, keep a copy of the removed file where root can restore it, and test the recovery path
before closing the last session. Last resort: mount the SD card's root filesystem elsewhere and restore
`/etc/sudoers.d/90-cloud-init-users` (`lab ALL=(ALL) NOPASSWD:ALL`, mode 0440, root-owned).

## The seam for users and groups (and the iPhone app)

`tbase_core::authz` is the single authorization check point.
* The API gate maps every authenticated request, from the browser, a native app (`X-Tbase-Client: app`) or the CLI, to one `Capability`:
  * View
  * Perform
  * Configure
  * ManageStorage
  * ManageLibrary
  * ManageServices
  * Firmware
  * Update
  * Access
* It then calls `authorize(principal, capability)` before the handler runs.
* Every privileged operation is checked again in `tbased/src/privops.rs` before it goes to tbase-privd.

Today's policy (`PairedTokenPolicy`) allows the pairing-token holder and the console itself to do everything.

`Principal` already has a place for an authenticated **key id** (`Authn::VerifiedKey`) and for
**attestations** (issuer key id, claims, verified flag). Those are what a key-centric identity design
needs: sessions bound to a key id after a mutual challenge-response, plus delegated attestations.
Until a Rust verifier exists, a key-id principal is refused rather than trusted. The identity
model itself is a separate design. When it lands, it changes only how a `Principal` is
produced and which `Policy` is installed. Handlers and tbase-privd stay the same. The protocol
is the same HTTP API for every client, so a native app gets exactly the same checks as the browser.

## Media decoders (gap H8, requirement D1)

These are the C and C++ decoders that untrusted media reaches today. All of them now run as the
unprivileged `tbase`, not as a sudo-capable account:

| Path | Who parses | Library | Untrusted input |
| --- | --- | --- | --- |
| Music playback | MPD (`tbase-mpd.service`) | ffmpeg (libavformat/libavcodec, hundreds of demuxers), libFLAC, mpg123, mad, vorbis, opus, faad, wavpack, mpcdec, sndfile, openmpt, modplug, mikmod, sidplay, gme, adplug, wildmidi, fluidsynth; archive plugins bz2, zzip, iso | library files on USB drives and NAS shares, internet radio via curl |
| AirPlay receive | shairport-sync | libavcodec (AAC/ALAC), OpenSSL | audio from any AirPlay sender on the LAN |
| SoundFonts | FluidSynth | libfluidsynth, libsndfile | `.sf2` files in the library |
| ZynAddSubFX | zynaddsubfx | its XML/XIZ loader | instrument files |
| Tone and recording playback | `pw-cat` | libsndfile | files the console generates or records |

These are already in-process and pure Rust (memory-safe):
* tag reading with `lofty`
* cover art with `image` (JPEG/PNG only)
* the spoken engine with `symphonia`
* sample FLAC with `claxon`
* WAV

The plan is in [hardening-plan.md](hardening-plan.md), H8:
1. Restrict MPD to an allow-list of decoders and turn off the archive plugins.
2. Sandbox MPD and the engines as their own units: no network for file playback, read-only library paths, seccomp, memory limits.
3. Probe and decode untrusted files in a separate `tbase-decode` worker, using symphonia, with no network, a read-only view, `@system-service` minus networking and resource limits. Hand the worker's output, as PCM, to PipeWire.
4. Quarantine and inspect new media before it enters the library.
