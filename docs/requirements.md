<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
---
id: TB-REQ
title: Top-level requirements
version: 0.2
status: Draft
date: 2026-12-24
parent: TB-VISION
children: [TB-REQ-PROD, TB-REQ-PLAT, TB-REQ-SEC, TB-REQ-USE, TB-REQ-RT]
related: [TB-DOCS]
---

# Top-level requirements

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-REQ | 0.2 | Draft | 2026-12-24 |

These requirements state what Trillium Base must do. The [vision](../VISION.md) states why.
Lower documents state how.

This document is the top level. It is iterated until approved. Each category below names a
child document in [requirements/](requirements/). Detailed requirements are written in the
child documents after this document is approved. A category that grows is split into
further child documents under its own category document.

Levels: **must** is required. **should** is expected unless a reason is recorded. No item
is marked yet.

Bracketed IDs refer to the detailed security requirements in
[assurance/requirements.md](assurance/requirements.md).

## Categories

| Category | Child document | Scope |
| --- | --- | --- |
| Product | [requirements/product.md](requirements/product.md) (TB-REQ-PROD) | Scope, reproducibility, pods |
| Platform | [requirements/platform.md](requirements/platform.md) (TB-REQ-PLAT) | Hardware and supported configurations |
| Security | [requirements/security.md](requirements/security.md) (TB-REQ-SEC) | Security, updates, supply chain, development process |
| Usability | [requirements/usability.md](requirements/usability.md) (TB-REQ-USE) | Console, setup, management, recovery by the owner |
| Real time and reliability | [requirements/real-time.md](requirements/real-time.md) (TB-REQ-RT) | Latency, boot, repeatable configuration |

## Product

| ID | Requirement | Level |
| --- | --- | --- |
| P-1 | Every feature can be reproduced from a fresh setup. A feature that exists only on the lab unit is a gap | |
| P-2 | Applications, media and knowledge are delivered as pods, installed and updated like applications | |
| P-3 | Optional or heavy capabilities stay out of the base image and ship as pods | |

## Platform

| ID | Requirement | Level |
| --- | --- | --- |
| PL-1 | The platform runs on the Raspberry Pi 5 | |

Hardware specifications are written under [requirements/platform.md](requirements/platform.md).

## Security

| ID | Requirement | Level |
| --- | --- | --- |
| S-1 | Least privilege: services run as unprivileged accounts; privileged steps go through narrow, audited helpers [A6] | |
| S-2 | No secrets, keys or credentials in the image | |
| S-3 | Pairing is authenticated: a one-time, short-lived QR code, never the raw token [A2] | |
| S-4 | Updates are signed and verified before install, and roll back automatically if the new build fails [U1] | |
| S-5 | A device installs updates only from signed releases, and only through a supported management interface that prompts the owner and records the choice: the console today, and other clients of the same API, including agent clients, as they are added. Ad-hoc deployment to a device is not a user path | |
| S-6 | Local first: a service is turned on, or the internet reached, only after the owner acknowledges it [F1, F7, N6] | |
| S-7 | The security status of a release and a unit is known: SBOM, vulnerability report and VEX [U8] | |
| S-8 | The system stays small: unused packages, services and code are removed, and removals are recorded | |
| S-9 | Experimental or untrusted bundles run under known protections: own user and sandbox, declared permissions, no network unless declared | |
| S-10 | Changes reach `main` only by pull request with the required checks; agents follow the same path [G3] | |
| S-11 | Irreversible or external actions need the owner's explicit approval and leave a record [G6] | |

## Usability

| ID | Requirement | Level |
| --- | --- | --- |
| U-1 | Every user operation has a console tool with error checks, and confirmation for anything destructive. SSH is for development and debugging only | |
| U-2 | Every operation works without AI. Agents use the same console, API and records | |
| U-3 | Setup is a short, documented path from a blank card that a beta tester can follow | |
| U-4 | The console prompts the owner when a new release is available | |
| U-5 | A unit can be returned to a known state quickly and predictably | |
| U-6 | Levels and volumes are human controls. Software changes them only for startup defaults | |
| U-7 | Console base views and look stay stable. New pages are allowed; significant restructuring is discussed first | |
| U-8 | Core functions work with no internet | |
| U-9 | The device is managed remotely through the console, over the documented API | |

## Real time and reliability

| ID | Requirement | Level |
| --- | --- | --- |
| R-1 | Deterministic, low-latency audio and control, with limits measured and published | |
| R-2 | Kernel and hardening changes keep the real-time acceptance checks | |
| R-3 | Platform, audio and service adjustments are repeatable routines in the code, not ad-hoc shell changes | |
| R-4 | A/B boot with automatic fallback, and signed OS images | |
| R-5 | Boot is fast, and unneeded boot waits are removed | |

## Open questions

1. Which requirements are **must** and which are **should**?
2. Should top-level IDs be mapped to the detailed assurance IDs in a table?
3. Which management clients besides the console should S-5 name once they exist?
4. What boot time is the target for "fast boot"?
5. Is the proposed document annotation (front matter with id, version, status, parent,
   children, related) acceptable?
