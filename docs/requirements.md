<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Top-level requirements

Status: **draft for review, 2026-12-22.** These are the top-level requirements for Trillium
Base. They say *what* the product must do; the vision ([VISION.md](../VISION.md)) says why,
and lower documents say how. Each item cites where it comes from. The numbered, testable
security requirements and their status per deployment configuration stay in
[assurance/requirements.md](assurance/requirements.md); the IDs below in brackets refer to it.

Levels: **must** is required; **should** is expected unless there is a recorded reason.

## Product

| ID | Requirement | Source |
| --- | --- | --- |
| P-1 | The platform runs on the Raspberry Pi 5 first; other platforms follow once the Pi 5 base is proven | Vision |
| P-2 | Every feature can be reproduced from a fresh setup; a feature that exists only on the lab unit is a gap | [Architecture, goals](architecture/README.md#1-goals) |
| P-3 | Applications, media and knowledge are delivered as pods, installed and updated like applications | Vision; media pods v0.4 exist, the rest is proposed |
| P-4 | Optional or heavy capabilities stay out of the base image and ship as pods | Vision |

## Security

| ID | Requirement | Source |
| --- | --- | --- |
| S-1 | Least privilege: services run as unprivileged accounts, and privileged steps go through narrow, audited helpers | Charter; [A6](assurance/requirements.md) |
| S-2 | No secrets, keys or credentials in the image | Charter |
| S-3 | Pairing is authenticated: a one-time, short-lived QR code, never the raw token | [A2](assurance/requirements.md) |
| S-4 | Updates are signed and verified before install, and roll back automatically if the new build fails | [U1](assurance/requirements.md) |
| S-5 | A device installs updates only from signed releases, and only through a supported management interface that prompts the owner and records the choice: the console today, and other clients of the same API, including agent clients, as they are added. Ad-hoc deployment to a device is not a user path | Owner direction, 2026-12-21 |
| S-6 | Local first: a service is turned on, or the internet reached, only after the owner acknowledges it | [Offline-first policy](architecture/README.md#13-offline-first-and-network-policy), [F1, F7, N6](assurance/requirements.md) |
| S-7 | The security status of a release and a unit is known: SBOM, vulnerability report and VEX | [U8](assurance/requirements.md) |
| S-8 | The system stays small: unused packages, services and code are removed, and removals are recorded | Vision |
| S-9 | Experimental or untrusted bundles run under known protections: own user and sandbox, declared permissions, no network unless declared | Vision; proposed |
| S-10 | Changes reach `main` only by pull request with the required checks; agents follow the same path | [G3](assurance/requirements.md) |
| S-11 | Irreversible or external actions need the owner's explicit approval and leave a record | [G6](assurance/requirements.md) |

## Usability

| ID | Requirement | Source |
| --- | --- | --- |
| U-1 | Every user operation has a console tool with error checks and confirmation for anything destructive; SSH is for development and debugging only | [Architecture, goals](architecture/README.md#1-goals) |
| U-2 | Every operation works without AI; agents use the same console, API and records | Vision |
| U-3 | Setup is a short, documented path from a blank card that a beta tester can follow | Charter, [INSTALL.md](../INSTALL.md) |
| U-4 | The console prompts the owner when a new release is available | [Updates](updates.md) |
| U-5 | A unit can be returned to a known state quickly and predictably | Vision; rollback, `/recovery` and SD rescue exist today |
| U-6 | Levels and volumes are human controls: software changes them only for startup defaults | Owner direction, 2026-12-07 |
| U-7 | Console base views and look stay stable; new pages are fine, significant restructuring is discussed first | Owner direction, 2026-11-25 |
| U-8 | Core functions work with no internet | [Offline-first policy](architecture/README.md#13-offline-first-and-network-policy) |
| U-9 | The device is managed remotely through the console, over the documented API | Owner direction, 2026-12-22 |

## Real time and reliability

| ID | Requirement | Source |
| --- | --- | --- |
| R-1 | Deterministic, low-latency audio and control, with limits measured and published | Charter |
| R-2 | Kernel and hardening changes keep the real-time acceptance checks | Vision |
| R-3 | Platform, audio and service adjustments are repeatable routines in the code, not ad-hoc shell changes | Owner direction, 2026-12-12 |
| R-4 | A/B boot with automatic fallback, and signed OS images | Charter; A/B is drafted, not on `main` |
| R-5 | Boot is fast, and unneeded boot waits are removed | Vision |

## Open questions

1. Which of these should be **must** and which **should**? All are written as must unless
   marked otherwise; none is marked yet.
2. Should top-level IDs be mapped to the detailed assurance IDs in a table here?
3. Which management clients besides the console, such as an app or an agent client, should S-5 name once they exist?
4. What boot time is the target for "fast boot"?
