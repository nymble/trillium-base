<!--
Copyright (C) 2026 Paul Lambert
SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
-->
# Hardening plan: closing the serious gaps

This plan works from the gaps and requirement IDs in [requirements.md](requirements.md) and [threat-model.md](threat-model.md).
Two owner decisions apply:
* TLS is required in the home configuration (C1) as well as C2 and C3.
* The console is becoming a native iPhone app. Every step below has to serve the browser and the app through the same API and the same check point.

H7 (CI, protected `main`) is handled in its own pull request. Every change below is a Rust
routine in the repository, either the provisioning code or `tbased`, never a manual tweak.

## Done in this pull request

**H3: the console is not root** (A6 partial, A7 partial, P1 met for `tbased`). See [privilege-separation.md](privilege-separation.md).
* `tbased` runs as `tbase` with no sudo and an empty capability set, under a hardened unit.
* Privileged steps go through `tbase-privd`: typed, allow-listed, peer-checked, audited.
* `tbase_core::authz` is the single check point for every client.
* `tbase-privd` keeps drive commands off the system disk and off non-managed mounts and fstab lines; audit lines are bounded.
* Apply, rollback and re-apply tested on the Pi (6 to 8 s each); negative suite of 71 requests, see privilege-separation.md.

H3 work still open:
* C1 and later images: `lab` without `NOPASSWD` (A6). Today it is kept as the C0 developer path: the lab and root passwords are locked, so removing the rule needs a recovery plan first. Options are in privilege-separation.md; the owner decides.
* Port `tbase-storage-helper` and `tbase-library-helper` from shell into `tbase-privd`, with argument fuzzing (A7).
* Add `MemoryDenyWriteExecute`, `DeviceAllow` and `IPAddressAllow` to the console unit.
* Pass the verified key id from the session to `privops`, so tbase-privd's audit records name the person, not "service" (P7).

## Phases (smallest safe step first)

### Phase 1: H8a, cut the decoder surface (D1)
* MPD today loads about 20 decoder plugins, including ffmpeg with hundreds of demuxers, openmpt, modplug, mikmod, sidplay, gme, adplug and wildmidi, plus the bz2/zip/iso archive plugins.
* A Rust-rendered `mpd.conf` should enable only flac, mpg123, vorbis, opus, faad, wavpack, sndfile and pcm, keep ffmpeg only for ALAC/M4A, and turn the archive plugins off.
* Sandbox `tbase-mpd.service` as a user unit: `NoNewPrivileges`, `ProtectSystem=strict`, read-only library paths, `PrivateTmp`, `RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6` (curl streams), `MemoryMax`, `SystemCallFilter=@system-service`.
* Do the same for FluidSynth and ZynAddSubFX. They get no network at all.

### Phase 2: H4, update freshness and firmware signatures (U3, U5, F2, F4)
* Signed manifests gain `seq` (monotonic) and `expires`.
* `tbase-core::update` stores the highest `seq` it has accepted and rejects lower or expired manifests. It reports "updates withheld" when no fresh manifest has been seen for 14 days, using the monotonic clock plus the stored last-good time.
* Firmware images are listed by sha256 in a minisign-signed firmware manifest (same key infrastructure) and checked before the UF2 rules and the typed confirmation.
* Firmware downloads are HTTPS-only with size and time caps.
* Image releases get a signature that is verified before writing (U4).

### Phase 3: H5, time you can trust (N13, F8)
* Expiries (sessions, pairing codes, lockouts, manifest freshness) use the monotonic clock. Wall-clock time is checked against sanity bounds: never before the build date of the running binary.
* A time-source setting through a new tbase-privd operation, `TimeSource { nts | local(server) | manual }`:
  * chrony with NTS (authenticated NTP) for C1 and C2
  * a local server named by IT
  * manual time or GPS for C3
* It replaces unauthenticated systemd-timesyncd against the Debian pool.

### Phase 4: H2, trust the key, not the name (N5, N8)
* Pairing pins the unit's public key. The QR code carries the device key id and the TLS certificate's SPKI hash.
* `tbasectl`, the Mac app and the iPhone app store the pin. A mismatch is a hard failure that leads to an explicit re-pair, never a warning to click through.
* mDNS TXT records shrink to the minimum (no device id, no version). Discovery is only a hint for where to connect.

### Phase 5: H1, TLS for the console, required from C1 (N1, N2, N3, A3)
* A rustls listener in `tbased` with a device key generated on the unit (mode 0600 in `tbase`'s state). Plain HTTP is served only on loopback.
* Browsers can't pin a self-signed key, so the browser needs a certificate it trusts. The proposal is a per-unit local certificate authority whose root is offered at pairing:
  * as an Apple configuration profile for iPhone, iPad and Mac
  * as a file for other systems

  The QR carries the key id and the certificate hash so the owner can check them. ACME with DNS-01 for a per-unit name is the alternative when internet and DNS are acceptable; it doesn't work for C3.
* The native iPhone app pins the SPKI hash from the QR and needs no trust store.
* N2: no token in a URL. The WebSocket authenticates by its first message, and `?token=` is removed.
* Sessions: the identity design proposes replacing the shared pairing token with:
  * 15-minute sessions bound to a key id after a mutual-nonce challenge-response
  * per-device keys, listed and revocable in Settings (A3)
  * a Pi-signed audit log

  This plugs into `tbase_core::authz` (`Authn::VerifiedKey`, `Attestation`) once a Rust verifier exists. Until then, key principals are refused.

### Phase 6: H6, local audio protocols (N6, N9, N10)
* AirPlay receiver: off by default with an auto-off timer.
  * Classic AirPlay gets a per-unit password generated by the console.
  * In AirPlay 2 mode, shairport-sync takes no password, so the receiver can only be reached from the LAN scope by firewall rules (N7, which IT owns). The console shows that limit.
* AirPlay sender: pin each speaker's device id when the owner chooses it, and ask again if it changes (N10).
* AES67, PTP and SAP:
  * bound to a designated interface
  * SAP announcements accepted only from an allow-list
  * PTP domain pinned
  * off by default (N9)

### Phase 7: H8b, media isolation, USB and Wi-Fi (D1, D3, N11, P3)
* A `tbase-decode` worker:
  * separate process, symphonia decoders
  * no network (`RestrictAddressFamilies=AF_UNIX`, `IPAddressDeny=any`)
  * read-only view of the one file it is given
  * seccomp, CPU and memory limits, killed on timeout

  It probes and decodes untrusted files and hands PCM to PipeWire. MPD keeps only internet streams, sandboxed. New media is quarantined and inspected (format, size, tags, decode test in the worker) before the library takes it.
* Remove `udisks2` and `gvfs`:
  * Drive power-off becomes a Rust sysfs operation in tbase-privd (USB port `remove` / `authorized=0`).
  * The image drops the packages (P3).
* USB policy: unknown USB classes (HID keyboard, network, mass storage outside the drive manager) are not authorized by default. This is a udev rule rendered by Rust (D3).
* Wi-Fi profile, a Rust setting applied through tbase-privd (NetworkManager keyfile):
  * off by default
  * WPA2/WPA3 only
  * no open networks and no auto-join
  * regulatory country set
  * the interface treated as C2 (N11)
