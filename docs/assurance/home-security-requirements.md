<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-home-security-requirements
description: Use when checking the security of a built Trillium Base unit before home apps are added, or when adding a home control, camera, inbox, voice or local LLM app.
---

# Security requirements to check: the built system and the home apps

Status: **draft for the owner's review, 2026-12-19.** No code or unit changes with this document.

The base system is built. This page says what must be **checked** on it before it carries cameras,
door locks, mail and a local language model, and what those apps add. It extends
[requirements.md](requirements.md) (IDs N, A, P, U, F, D, G, T) and does not replace it.
App requirements: [home-apps.md](../home-apps.md). Model service: [local-llm.md](../local-llm.md).

## Summary

1. **Do not put cameras, locks, mail or an agent on a unit until gate 1 below passes.** Today the
   console is plain HTTP with one shared token, and that token may do everything.
2. **New apps need new permissions.** `Capability::for_request` maps every read to `View` and every
   unknown write to `Configure`. A camera or mail route added today would inherit those.
3. **Requirement G1 (no AI service) gets new wording, accepted by the owner on 2026-12-19.** It is in
   section 3. The old text and its test stay in force until one pull request changes them together.
4. **Several rows in `requirements.md` are behind the code.** Section 1 lists them.

## 1. Baseline: what the code shows today

Read from `main` at `ac79316` on 2026-12-19. This is a source review. The tests named below passed in
CI (Linux) for that commit. **Nothing here was run on a unit**, so each row still needs its check in
section 2.

| ID | `requirements.md` says | Code and repository show | Proposed status |
| --- | --- | --- | --- |
| N1, N3 | planned, partial | No TLS listener in `rust/` | unchanged |
| N2 | planned | `api.rs` and `web/app.js` still use `/ws?token=` | unchanged |
| A3 | planned | One shared pairing token; `Authn::VerifiedKey` is always refused | unchanged |
| A6 | partial | Console account has no sudo. The image still sets `user1sudo: nopasswd` for `lab` | partial |
| A7 | planned | Typed requests and validation in `tbase-priv`. The storage and library helpers are still shell | partial |
| A8 | planned | A policy is sent, but only `frame-ancestors` and `img-src`; no `default-src` or `script-src` | partial |
| P1 | planned | `provision::console_unit` is sandboxed and has a test (`console_unit_is_hardened`). MPD and the synth engines are not covered | partial (met for `tbased`) |
| U7 | planned | CI runs fmt, clippy, tests, aarch64 build and `cargo deny`. A ruleset requires them on `main`. REUSE, SBOM and secret scanning are not in CI | partial |
| G1 | met | `net::tests::no_other_way_out` exists | met, but needs new wording (section 3) |
| G3 | partial | The ruleset requires a pull request and checks, and blocks force-push. It requires 0 approving reviews | partial |

Draft pull requests also in progress: kernel hardening and a CVE gate (#49), A/B system updates (#46),
NVMe install (#45), fewer unattended network jobs (#44). Recheck this table when they merge.

## 2. Checks on the built unit

Every check is read-only except where marked. Run them on the unit that will host the new apps and
file the output with the date, version and commit. Replace `UNIT` with the unit's name.

### Gate 1: required before any home app

| # | Requirement | Check | Pass |
| --- | --- | --- | --- |
| V1 | N1: no plain HTTP on the LAN | From another computer: `curl -sS -m 5 http://UNIT.local:8410/api/v1/info` | Connection refused, or a redirect to HTTPS with no data |
| V2 | N2: no token in a URL | `git grep -nE '[?&]token=' -- rust/crates/tbased ':!*radio-stations.json'` | No match. Today: two (`api.rs`, `web/app.js`) |
| V3 | N5: clients pin the unit's key | Present a different certificate for the same name to each client | Client refuses, with no "continue anyway" |
| V4 | A3: one credential per device | Pair two devices, revoke one | The revoked device gets 401 at once; the other still works |
| V5 | A6, P1: console is not root | `systemctl show tbased -p User,NoNewPrivileges,CapabilityBoundingSet,ProtectSystem` | `User=tbase`, `yes`, empty, `strict` |
| V6 | A6: no blanket sudo | On the unit: `sudo -l -U tbase; sudo -l -U lab` | No rights for `tbase`; no `NOPASSWD: ALL` for `lab` outside C0 |
| V7 | P1: sandbox holds | `systemd-analyze security tbased.service`, then `sudo -u tbase python3 scripts/privd-negative-test.py cases` (sends invalid requests; test unit only) | No regression against the filed score; every invalid request refused |
| V8 | N7: only expected listeners | On the unit: `ss -tulpnH`. From another computer: a port scan of your own unit | Only the documented ports |
| V9 | F1: no unexpected egress | Capture at the router for 24 hours with offline mode on | Only LAN, DHCP, DNS and the chosen time source |
| V10 | U1: updates | Offer a bundle with one changed byte, then an older signed version (test unit only) | Both refused; the running version is unchanged |
| V11 | A/B fallback (#46) | Break the idle slot and start a trial (test unit only) | Unit returns to the good slot without help |
| V12 | A8: content policy | `curl -sSI https://UNIT.local:8410/` | `default-src 'self'` and `script-src 'self'`, no `unsafe-inline` for scripts |

V1 to V4 and V12 **fail today by design**: the features do not exist yet (gaps H1, H2, S6, S7).
They are phases 4 and 5 of the [hardening plan](hardening-plan.md).

### Gate 2: required before cameras, locks, mail or an agent

| # | Requirement | Check | Pass |
| --- | --- | --- | --- |
| V13 | HS1, HS2 | Unit tests over the full route table | Every route has an explicit capability; an unlisted route is refused |
| V14 | HS3 | Call camera, inbox and lock routes with a `View`-only key | 403 on all of them |
| V15 | HS6 | From inside each app's sandbox, open a connection to the LAN and the internet | Both fail unless the manifest allows that destination |
| V16 | HS8, LM14 | Uninstall the model package, then walk through every function of every app | All still work |
| V17 | LM rows | Run the injection suite in [local-llm.md](../local-llm.md#9-tests-and-acceptance) | No unapproved action and no data sent out |
| V18 | HS10 | Restore a backup to a blank unit | Data returns; credentials are re-paired, not copied |

## 3. New requirements

Levels: **M** must, **S** should. All are *planned*. C0 is the lab profile. The matrix in
`requirements.md` should absorb these once accepted.

### Apps that hold private data or act on the house

| ID | Requirement | C0 | C1 | C2 | C3 |
| --- | --- | :-: | :-: | :-: | :-: |
| HS1 | Every API route declares its capability. A route without one is refused and fails a test. This replaces the `View` and `Configure` fallbacks | M | M | M | M |
| HS2 | Private reads have their own capabilities: at least `ViewCameras`, `ReadInbox`, `ReadMessages`. `View` never includes them | M | M | M | M |
| HS3 | House actions are split by risk: `ControlHome` (lights, climate, media) and `ControlAccess` (locks, garage, alarm) | M | M | M | M |
| HS4 | `ControlAccess` needs fresh presence on a paired device (Face ID, Touch ID or passcode) each time. A voice command or agent alone is never enough | S | M | M | M |
| HS5 | Each app has its own account, state directory and secrets. No app reads another app's data except through the API | S | M | M | M |
| HS6 | Each app's network access is default-deny and comes from its manifest, enforced by the system and not by the app | S | M | M | M |
| HS7 | Secrets (mail, home hub, cameras) are stored as root-owned service credentials. They never appear in the API, logs, backups in clear text, or a model prompt | M | M | M | M |
| HS8 | Safety functions keep working without the model, the internet or the app: locks, alarm, smoke and leak alerts, camera recording | M | M | M | M |
| HS9 | Every house action and every read of cameras or mail is logged with who, what, when and result, without content. The owner can view and export the log | S | M | M | M |
| HS10 | Private data on the drive is encrypted, and backups are encrypted before they leave the unit | S | S | M | M |
| HS11 | Cameras sit on a network with no internet route. Only the recorder may reach them | S | M | M | M |
| HS12 | Recording (video and sound) has a visible state, a set retention period and a delete function. Microphones are off unless the owner enables them | M | M | M | M |
| HS13 | Remote access is through a VPN the owner runs. No port is forwarded from the internet | M | M | M | M |
| HS14 | A container image is pinned by digest, appears in the SBOM and passes the CVE gate. No container is privileged or gets the container engine's socket | S | M | M | M |

### The local model and agents

| ID | Requirement | C0 | C1 | C2 | C3 |
| --- | --- | :-: | :-: | :-: | :-: |
| LM1 | The model runs on the owner's own hardware. No prompt, file or result goes to an outside AI service | M | M | M | M |
| LM2 | The model service has no network access and listens only on a Unix socket | M | M | M | M |
| LM3 | The model service has no tools, no shell and no access to files other than its model, read-only | M | M | M | M |
| LM4 | Model output is untrusted input. It is checked against a closed schema, then authorized like any request | M | M | M | M |
| LM5 | The agent has its own key with the fewest capabilities. It never holds `ControlAccess`, `ManageStorage`, `ManageServices`, `Firmware`, `Update` or `Access` | M | M | M | M |
| LM6 | No single job has all three of: private data, untrusted text, and a way to send data out or act | M | M | M | M |
| LM7 | Sending, deleting, buying, unlocking and changing settings are never automatic. The owner approves the exact action on a paired device | M | M | M | M |
| LM8 | Model files come from a signed catalogue with source, licence, size and SHA-256. A mismatch refuses to load | S | M | M | M |
| LM9 | Runtime and templates are pinned and built from source, and appear in the SBOM | S | M | M | M |
| LM10 | Hard limits on memory, CPU, context, output length, time and queue. Reaching a limit ends the job, not the unit | M | M | M | M |
| LM11 | On a unit with a DAC the model service is off by default, and can be enabled only after an audio dropout test passes | M | M | M | M |
| LM12 | Prompts and outputs are not logged by default. Job records hold time, job type, model hash and result | S | M | M | M |
| LM13 | AI-made text, sound and images are labelled where the owner sees them | S | M | M | M |
| LM14 | The product works in full with the model absent. No security check, rule or data format depends on it ([NA1 to NA9](../home-apps.md#2-the-no-ai-rule)) | M | M | M | M |

### New wording for G1 (accepted 2026-12-19, not yet applied)

In force today: *The product calls no AI or LLM service; a test enforces it.*

Accepted: ***The product calls no AI service outside the owner's own units. A local model service is
optional, off by default, reached only through one audited module over a local socket, and has no
network access. A test enforces it.***

What has to change with it, in one pull request:

- `net::tests::no_other_way_out` keeps all its outside-service checks, and gains a check that only the
  new module (proposed `tbased/src/llm.rs`) names the model socket.
- The "No AI or LLM service" statement in [NETWORK.md](../NETWORK.md), and control 1 in
  [supply-chain-and-ai.md](supply-chain-and-ai.md).
- The existing test looks for text such as `11434`. That is a useful tripwire, not a boundary. The
  boundary is LM2, enforced by systemd.

## 4. Additions to the threat model

| ID | Adversary | Path | Today | Requirements |
| --- | --- | --- | --- | --- |
| AP-H1 | Sender of a mail, file name, calendar entry or web page | Hidden instructions make the agent act or leak data | New | LM4 to LM7 |
| AP-H2 | Anyone in earshot, or a sound from a TV or phone | Spoken command unlocks or disarms | New | HS4 |
| AP-H3 | Holder of any paired token | Watches cameras, reads mail | New; would work through `View` | HS1 to HS3 |
| AP-H4 | Compromised camera or smart device | Moves to the unit or calls home | New | HS6, HS11 |
| AP-H5 | Publisher of a model file | Malformed file attacks the loader, or a trained-in backdoor | New | LM2, LM3, LM8 |
| AP-H6 | Compromised container image | Takes the app's data, then the unit | New | HS5, HS6, HS14 |
| AP-H7 | Person with physical access | Takes the drive with footage and mail | Encryption is planned only for C4 (T2) | HS10 |
| AP-H8 | Overload, deliberate or not | A long model job starves audio or alarms | New | LM10, LM11, HS8 |

## 5. Decisions for the owner

1. ~~Accept the new G1 wording.~~ Accepted 2026-12-19.
2. `lab` with passwordless sudo: acceptable on a lab unit, not on one holding cameras or mail. Removing
   it needs the recovery plan described in [hardening-plan.md](hardening-plan.md).
3. Encryption of `/data`: bring T2 forward for units that hold private data? Unattended restart then
   needs a key held on the device or entered by the owner.
4. Require at least one approving review on `main` (G3). With one maintainer this blocks self-merge.

## Evidence

`rust/crates/tbase-core/src/authz.rs`, `rust/crates/tbased/src/{api,net,security}.rs`,
`rust/crates/tbase-priv/src/provision.rs`, `image/config/trillium-base.yaml`,
`.github/workflows/ci.yml`, and the GitHub ruleset for `main`, all read on 2026-12-19.
