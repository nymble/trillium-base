<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-network-exposure
description: Use when checking what a Trillium Base unit exposes on the LAN (console :8410, SSH, AirPlay, AES67/PTP, mDNS, VNC), what it calls out to the internet, and how first-start approvals work.
---

# Network exposure

> **Hostile-network baseline:** this file was written for a trusted LAN and is kept as the area procedure. The target is an active attacker on the LAN or Wi-Fi; see [threat-model.md](threat-model.md) and [requirements.md](requirements.md) for the stricter requirements and re-scored claims.

## Purpose

List what a unit listens on and what it calls out, and how each is controlled.
Details: [security: what a unit exposes](../security.md), [network use](../NETWORK.md), [network audio](../network-audio.md), [discovery](../discovery.md), [first-run](../first-run.md).

**Ownership:** the network, firewall and VLANs belong to IT Department, not the product. Do not change network configuration from this repository.

## Assurances

1. Designed for a trusted LAN behind a router, with nothing forwarded from the internet. Remote access is through a VPN.
2. The console on TCP 8410 needs a 192-bit bearer token (constant-time compare), except `/api/v1/info`, `/endpoints`, `/pair/redeem` and static files.
3. The console refuses foreign `Host` headers and cross-origin POST and WebSocket requests (403), and sends `X-Frame-Options: DENY`, `nosniff`, `Referrer-Policy: no-referrer` and `Cache-Control: no-store` on API responses.
4. Pairing codes are 8 characters, valid 5 minutes, single use, destroyed after 5 wrong tries.
5. wayvnc (5900) is loopback only.
6. mDNS (avahi, UDP 5353) announces the unit for discovery.
7. Every outbound internet call from tbased goes through `tbased/src/net.rs`, which checks the network policy first. A test fails the build if another file starts `curl` or an AI service is added. No online metadata service is called.
8. A new unit asks five first-start questions, one per network feature, each pre-set to today's default; nothing is fetched for them until they are answered. Units already set up are not asked. Offline mode stops the optional calls.
9. Application update checks are off by default (`updates.mode = "off"`).

## Listening ports (from [security](../security.md), measured 2026-11-24)

| Port | Service | Lab unit | Image |
| --- | --- | --- | --- |
| TCP 22 | sshd, key-only | all interfaces | all interfaces |
| TCP 8410 | console, plain HTTP, token | all interfaces | all interfaces |
| TCP 7000, UDP 319/320 | AirPlay 2 receiver (shairport-sync, nqptp), no password | enabled at boot | not installed |
| UDP 5353 | avahi mDNS | all interfaces | all interfaces |
| TCP 5900 | wayvnc | 127.0.0.1 | not installed |
| AES67 / PTP | `tbase-aes67.service`, `tbase-ptp4l@.service` | see [network-audio](../network-audio.md) | |

## Procedure

On a unit (read-only):

```sh
sudo -n ss -tulpn
curl -s -o /dev/null -w '%{http_code}\n' -H 'Host: evil.example.com' http://127.0.0.1:8410/api/v1/settings   # expect 403
curl -sI http://127.0.0.1:8410/ | grep -Ei 'x-frame-options|x-content-type-options|referrer-policy'
trillium-base firstrun
```

In a checkout:

```sh
sed -n '/## Internet calls made by the unit/,/## Radio cover art/p' docs/NETWORK.md
sed -n '/## First-start questions/,/## Success/p' docs/first-run.md
```

## Pass criteria

| Check | Pass |
| --- | --- |
| Ports | Only the ports in the table above; 5900 on 127.0.0.1 only |
| Host/Origin guard | Foreign `Host` or `Origin` gives 403 |
| Headers | `X-Frame-Options: DENY` and `nosniff` present |
| Outbound | Every call listed in [NETWORK](../NETWORK.md) with a switch; offline mode stops rows 2a to 10 |
| First start | Five questions, each with its default, answered once |

## Evidence

- [docs/security.md](../security.md), `rust/crates/tbased/src/security.rs`
- [docs/NETWORK.md](../NETWORK.md), `rust/crates/tbased/src/net.rs`
- [docs/first-run.md](../first-run.md), `rust/crates/tbased/src/firstrun.rs`
- `etc/avahi/`, `etc/linuxptp/`, `home/.config/systemd/user/tbase-aes67.service`

## Known gaps / planned

- **S1:** plain HTTP carries the token; the WebSocket puts it in the URL. TLS with a pinned device certificate is planned.
- **S2:** the AirPlay receiver is enabled on the lab unit with no password. Plan: password option, off by default everywhere (the image already has no AirPlay).
- **S13** (global pairing counter) is closed by PR #19: lockout is per source address ([enrollment.md](../enrollment.md)).
- **Hostile network:** plain-HTTP pairing and name-based trust (H1, H2), unauthenticated AES67/PTP/SAP scope (H6) and time (H5) are in [threat-model.md](threat-model.md).
- **S6:** no Content-Security-Policy; `innerHTML` used in the console page.
- **S7:** one shared token, never expires, no per-device revoke.
- **S11:** no host firewall. IT Department sets the baseline (22, 8410, 5353 from the LAN only).
- **AES67/PTP exposure** is not in the security exposure table; it needs adding after a fresh `ss` capture.
