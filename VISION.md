<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
---
id: TB-VISION
title: Trillium Base vision
version: 0.2
status: Draft
date: 2026-12-24
parent: null
children: [TB-REQ]
related: [TB-README, TB-DOCS, TB-POD]
---

# Trillium Base vision

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-VISION | 0.2 | Draft | 2026-12-24 |

This document states what Trillium Base is today. It separates what exists from what is
planned. Detailed status is in the [assurance index](docs/assurance/README.md). The feature
plan is in the [roadmap](docs/roadmap-base.md). Requirements are in
[docs/requirements.md](docs/requirements.md).

## What Trillium Base is

**Trillium Base is a secure, real-time, open Linux distribution for the Raspberry Pi 5,
operated by people and AI agents.** It provides a measured real-time kernel, signed
application updates, secure pairing, and console tools for installation, maintenance and
recovery.

Applications, media and knowledge are delivered as **pods**: self-describing bundles,
signed in the proposed format, that are installed, updated and removed like applications.

Audio is the current application. It needs deterministic latency, careful tuning and
measured limits, and it exercises the base.

## Features

The tables list platform features and whether each is available today or planned.

### Real time

| Feature | Description | Status |
| --- | --- | --- |
| Real-time kernel | PREEMPT_RT 6.18 with CPU 3 isolated for audio | Today |
| Measured latency | Worst-case scheduling latency under 100 µs under load (cyclictest) | Today |
| Real-time gate | Kernel and hardening changes keep the real-time acceptance checks | Planned |

### Boot and recovery

| Feature | Description | Status |
| --- | --- | --- |
| Fast boot | 10.8 s to the graphical target, recorded | Today |
| Boot speedups | Unneeded boot waits removed (drafted, not measured) | Planned |
| Update rollback | The previous app build is kept and restored if the new one fails | Today |
| Safe-mode page | The `/recovery` page when the console does not start normally | Today |
| SD rescue | The SD card kept as a rescue medium | Today |
| A/B boot | Two system slots, a trial start and automatic fallback (drafts, not on `main`) | Planned |
| Return to a known state | A console action that returns a unit to a known state | Planned |

### Installation and maintenance

| Feature | Description | Status |
| --- | --- | --- |
| Five-step install | SD image, first-boot hostname and QR pairing, guided by [INSTALL.md](INSTALL.md) | Today |
| Console operations | Pairing, libraries, drives, storage and updates from the web console | Today |
| Update prompt | A supported management interface offers each new signed release; the owner chooses to install | Today |
| Setup without SSH | Setup entirely from the console | Planned |
| System install from the console | Install the system on NVMe from the console (draft, not on `main`) | Planned |
| Remote management | The web console, over the documented API | Today |

### Security and trust

| Feature | Description | Status |
| --- | --- | --- |
| Secure pairing | One-time QR code, short-lived and single use, never the raw token | Today |
| Signed app updates | minisign (Ed25519) signatures, verified before install | Today |
| Least privilege | The console runs as its own unprivileged account | Today |
| Local first | Each network feature is off until the owner approves it | Today |
| SBOM and vulnerabilities | CycloneDX and SPDX SBOMs and vulnerability reports from the tooling | Today |
| SBOM per release | An SBOM, vulnerability report and VEX attached to every release | Planned |
| Signed OS images | Signed images and a production signing key kept offline | Planned |
| Small attack surface | A recurring review of unused packages, services and code | Planned |

### Pods

| Feature | Description | Status |
| --- | --- | --- |
| Media pods | Lean pod schema v0.4, shown read-only in the console | Today |
| Signed pod envelope | Common envelope, file hashes, signature, SBOM and permissions ([pod format](docs/pod-format.md)) | Proposed |
| App and knowledge-graph pods | Tools and graphs delivered, verified and removed like apps | Planned |

## Pods

A pod is a folder with a record that describes it. Media pods in the lean
[pod schema v0.4](docs/pods-console.md) hold curated films, books and spoken word. The
console shows them read-only.

The proposed [pod format extension](docs/pod-format.md) keeps every v0.4 media pod valid
and adds:

- a common envelope: identity, kind (`media`, `app`, `knowledge-graph`) and version;
- a manifest of files with SHA-256 hashes, and a signature;
- an SBOM and vulnerability status per pod;
- the permissions a pod requests and the sandbox or trust tier it runs under.

| Pod kind | Content | Status |
| --- | --- | --- |
| Media | Curated films, books, spoken word and music, with display fields and file hashes | v0.4 layout exists; shown read-only in the console |
| Application | A program or tool with its runtime, entry points and console registration | Planned. The [app manager](docs/app-manager.md) manifest is the starting point |
| Knowledge graph | A graph payload with its schema reference, kept on local storage | Planned. The local music and spoken indexes are the first graphs on a unit |

Optional or heavy capabilities can ship as pods instead of in the base image: synths and
instruments, spoken-word tooling, radio, local AI and library tooling. Each is installed
only when needed, with its own SBOM and permissions. This split is drafted in the hardening
work and is not on `main`.

## Use cases

### Untrusted bundles under known protections

A unit may run software that is not yet trusted: experimental bundles such as charts,
containers and pods, third-party software, and code written by agents. Each such bundle
runs under known protections: its own user and sandbox, no network unless declared,
declared permissions, and a recorded trust tier. The pod format proposal gives each bundle
a signature, an SBOM and declared permissions. Neither is implemented yet.

A bundle that misbehaves must not leave the unit in an unknown state. Today a failed app
update rolls back, the `/recovery` page provides safe mode, and the SD card is a rescue
medium. A/B boot with automatic fallback and a console action that returns a unit to a
known state are planned.

### Observation of software on the device

The platform is intended to record what application software, agents and LLMs do while
they run on the device, and to keep the records locally. No observation tooling exists
today.

## Platform goals

- **Real time**, with limits measured and published.
- **Secure development.** Planned: a written secure-development process, a CVE/VEX gate in
  CI, kernel hardening, and build provenance (SLSA). A product security process and CVE
  gate are drafted, not merged.
- **Easy setup**, from a blank card and, later, entirely from the console.
- **Fast boot**, with unneeded waits removed.
- **Known security status**, including a console view of the unit's security status.
- **Secure upgrade**, including signed OS updates and A/B system updates.
- **Small system.** Unused packages, services and code are removed, and removals are
  recorded. The image leaves out desktop services such as cups, ModemManager and lightdm.
  Whether other installed packages (`udisks2`, `curl`, `nano`, `stress-ng`, `cloud-init`,
  Python) are needed is open ([OS hardening](docs/assurance/os-hardening.md)).
- **Return to a known state**, quickly and predictably.

## Known gaps

- Releases are signed with a development key. The offline production key is planned.
- OS images are not signed. Only app updates are.
- The web console is served over plain HTTP on the LAN.
- There is no SLSA build provenance. Current releases do not attach an SBOM or
  vulnerability report.
- A/B system updates and the CVE/VEX gate are drafted, not merged.

## People and agents

Every user operation has a console tool, with its checks and confirmations, and works
without AI. Agents use the same documentation, console, API and records. Agent-made
changes follow the same review and release path as any other change.

## Development and release process

The repository records its security, build, review and release steps so that a person or
an agent can repeat them and get the same result.

Exists today:

- [AGENTS.md](AGENTS.md): agent instructions, core development principles, actions that
  need the owner's approval, build locations and conventions.
- The [assurance index](docs/assurance/README.md) and its area files: claims, verification
  procedure, pass criteria, evidence and gaps.
- CI on every pull request: format, lint, tests, an aarch64 build and `cargo deny`. The
  "Protect main" ruleset requires a pull request and those checks.
- [tools/release.sh](tools/release.sh): builds, describes and signs an application release
  ([updates](docs/updates.md)).

Missing: one written step-by-step process from change to signed release, including the
agent steps; the product security process and CVE/VEX gate (drafted, not merged); a
release audit (drafted, not merged); and build provenance. The ruleset requires no
approving review.

## Documentation

Documents are nodes in a knowledge graph. Top-level documents are iterated until approved;
lower-level documents are then written under them. The rules are in the
[documentation structure](docs/documentation.md).

## Related documents

- [README](README.md)
- [Top-level requirements](docs/requirements.md)
- [Documentation structure](docs/documentation.md)
- [Roadmap](docs/roadmap-base.md)
- [Assurance index](docs/assurance/README.md)
- [Pod format extension (proposal)](docs/pod-format.md)
