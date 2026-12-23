<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Trillium Base vision

Status: **draft for review, 2026-12-22.** This page states what Trillium Base is for and where
it is going. It separates what exists today from what is planned. The detailed status of each
claim is in the [assurance index](docs/assurance/README.md) and on the
[security assurance site](https://nymble.github.io/trillium-base/topics/security-assurance/);
the feature plan is in the [roadmap](docs/roadmap-base.md). The top-level requirements are in
[docs/requirements.md](docs/requirements.md).

## What Trillium Base is

**Trillium Base is a robust, secure, real-time, open Linux distribution for applications,
built and operated by people and AI agents side by side.** It starts on the Raspberry Pi 5;
other platforms follow once the Pi 5 base is proven. Its applications, media and knowledge
arrive as **pods**: signed, self-describing bundles that are installed, updated and removed
like applications.

Audiophile and real-time audio is the **first showcase**, not the whole identity. Audio is a
demanding first use: it needs deterministic latency, careful tuning and honest measurement, so
it proves the base. The same base is meant to carry local AI, agent-run data pipelines, media
libraries and knowledge graphs, and products built by others.

## Features

A product data sheet: what the platform offers, and whether it is available today or planned.

### Real-time

| Feature | What it gives you | Status |
| --- | --- | --- |
| Real-time kernel | PREEMPT_RT 6.18 with CPU 3 isolated for audio | Today |
| Measured latency | Worst-case scheduling latency under 100 µs under load (cyclictest) | Today |
| Real-time gate | Every kernel or hardening change keeps the real-time acceptance checks | Planned |

### Boot and recovery

| Feature | What it gives you | Status |
| --- | --- | --- |
| Fast boot | 10.8 s to the graphical target, recorded | Today |
| Boot speedups | Boot waits that are not needed removed (drafted, not yet measured) | Planned |
| Update rollback | The previous app build is kept and restored if the new one fails | Today |
| Safe-mode page | The `/recovery` page when the console does not start normally | Today |
| SD rescue | The SD card kept as a rescue medium | Today |
| A/B boot | Two system slots, a trial start and automatic fallback (drafts, not on `main`) | Planned |
| Return to a known state | A console action that returns a unit to a known state | Planned |

### Installation and maintenance

| Feature | What it gives you | Status |
| --- | --- | --- |
| Five-step install | SD image, first-boot hostname and QR pairing, guided by [INSTALL.md](INSTALL.md) | Today |
| Console operations | Pairing, libraries, drives, storage and updates from the web console | Today |
| Console update prompt | The console offers each new GitHub release; the owner chooses to install | Today |
| Setup without SSH | Setup entirely from the console | Planned |
| System install from the console | Install the system on NVMe from the console (draft, not on `main`) | Planned |
| Remote management | The web console today; an iPhone app console later | Today / Planned |

### Security and trust

| Feature | What it gives you | Status |
| --- | --- | --- |
| Secure pairing | One-time QR code, short-lived and single use, never the raw token | Today |
| Signed app updates | minisign (Ed25519) signatures, verified before install | Today |
| Least privilege | The console runs as its own unprivileged account | Today |
| Local first | Each network feature is off until the owner approves it | Today |
| SBOM and vulnerabilities | CycloneDX and SPDX SBOMs and vulnerability reports from the tooling | Today |
| SBOM per release | An SBOM, vulnerability report and VEX attached to every release | Planned |
| Signed OS images | Signed images and a production signing key kept offline | Planned |
| Small attack surface | A recurring scrub of unused packages, services and code | Planned |

### Pods

| Feature | What it gives you | Status |
| --- | --- | --- |
| Media pods | Lean pod schema v0.4, shown read-only in the console | Today |
| Signed pod envelope | Common envelope, file hashes, signature, SBOM and permissions ([pod format](docs/pod-format.md)) | Proposed |
| App and knowledge-graph pods | Tools and graphs delivered, verified and removed like apps | Planned |

## Pods: applications, media and knowledge, delivered like apps

A pod is a folder with a record that describes it. Today, **media pods** in the lean
[pod schema v0.4](docs/pods-console.md) hold curated films, books and spoken word, and the
console shows them read-only. The proposed [pod format extension](docs/pod-format.md) keeps
every v0.4 media pod valid and adds what any pod needs to be delivered and trusted like an
application:

- a common envelope: identity, kind (`media`, `app`, `knowledge-graph`, with room for more)
  and version;
- a manifest of files with SHA-256 hashes and a signature;
- an SBOM and vulnerability status per pod;
- the permissions a pod requests and the sandbox or trust tier it runs under.

| Pod kind | What it carries | Status |
| --- | --- | --- |
| Media | Curated films, books, spoken word, music, with display fields and file hashes | v0.4 layout exists; shown read-only in the console |
| Application | A program or tool with its runtime, entry points and console registration | Planned. The [app manager](docs/app-manager.md) manifest is the starting point |
| Knowledge graph | A graph payload with its schema reference, kept on local storage | Planned. The local music and spoken indexes are the first graphs on a unit |

Pods keep optional or heavy capabilities out of the base image: synths and instruments,
spoken-word tooling, radio, local AI and library tooling can each ship as a pod, installed
only when needed, with its own SBOM and permissions. That split is described in the draft
hardening work (package trust tiers and pod boundaries) and is not on `main` yet.

## Use cases

### Experimental or untrusted bundles, under known protections

A unit will sometimes run things that are not trusted yet: experimental or insecure bundles
such as charts, containers and pods, including third-party software and code written by
agents. The goal is to set up such bundles, use them, and know exactly which protections and
isolation apply to them: their own user and sandbox, no network unless declared, declared
permissions, and a recorded trust tier. The pod format proposal gives each bundle a signature,
an SBOM and declared permissions ([pod format](docs/pod-format.md)); the draft hardening work
places unreviewed third-party code in a pod sandbox only. Neither is implemented yet.

This is also why **rapid, or at least easy, return to a known state** matters. If a bundle
misbehaves or an observation changes the system, the unit should go back to a known state
quickly and predictably. Today that means rollback of a failed app update, the `/recovery`
safe-mode page and an SD rescue card. A/B boot with automatic fallback and a console action
that returns a unit to a known state are planned.

### Observing software and agents on the device

The platform is meant to observe application software, and agents or LLMs, while they run on
the device: what they do, what they use, and how they behave, with the observations kept
locally. This is planned; there is no observation tooling for this today.

One possibility, not a committed feature: audio channels mapped over Ethernet could be an
input to an audio agent, so the agent hears and works on streams that arrive over the network.
The existing AES67 network audio support ([network audio](docs/network-audio.md)) could be a
starting point.

## Platform goals

The features above serve these goals. Status for each is in the feature tables.

- **Real time**, with limits measured and published.
- **Secure and securely developed.** Planned: a written secure-development process, a CVE/VEX
  gate in CI, kernel hardening, and build provenance (SLSA). A product security process and
  CVE gate are drafted, not merged.
- **Easy to set up**, from a blank card and, later, entirely from the console.
- **Fast boot**, with unneeded waits removed.
- **Known security status**, down to a console view of the unit's security status.
- **Secure upgrade**, including signed OS updates and A/B system updates.
- **Small system, small attack surface.** Some removals are recorded: the image leaves out
  the lab unit's desktop services such as cups, ModemManager and lightdm. Whether other
  installed packages (`udisks2`, `curl`, `nano`, `stress-ng`, `cloud-init`, Python) are needed
  is still open ([OS hardening](docs/assurance/os-hardening.md)). Each release should be
  checked for unused packages, services and code, and what is removed, and why, should be
  recorded. The draft release audit proposal would list removal candidates per release; it
  is not merged.
- **Rapid setup and recovery to a known state.**

## For a small product vendor

A small vendor that ships a device wants a base it can measure, update safely and show
evidence for. Trillium Base offers three things:

1. **A measured real-time base.** The kernel tuning and its measured limits are published, so a
   product can build on known numbers rather than on assumptions.
2. **Signed, recoverable updates.** App updates are signed, checked before install, and rolled
   back automatically if the service does not come back. The console prompts the owner when a
   new release is available, so updates follow one path.
3. **Evidence with every release.** SBOMs, vulnerability reports and assurance claims, with the
   gaps listed rather than hidden.

Gaps today, which a vendor would ask about:

- Releases are signed with a **development key**; the offline production key is planned.
- **OS images are not signed**; only app updates are.
- The web console is served over **plain HTTP** on the LAN.
- There is **no SLSA build provenance** yet, and current releases do not attach an SBOM or
  vulnerability report.
- A/B system updates and the CVE/VEX gate are drafted, not merged.

Closing these gaps is part of the goals above.

## People and agents, side by side

Every user operation has a console tool, with its checks and confirmations, and **works
without AI**. Agents are assisted operators, not a requirement: they read the same
documentation, use the same console and API, and leave the same records. The repository is
written to be read by people and by AI agents alike, and agent-made changes go through the same
review and release path as any other change.

## A reproducible example of a security and build process

An early major vision goal: **this repository as a reproducible example of a security process,
the build process and review, and the agent steps for a code release.** Later agents that use
the system should be able to bootstrap from it, for example when porting to a new platform or
adding a new knowledge schema. The steps, checks, approvals and evidence should be written down
so that a person or an agent can repeat them and get the same result.

What exists today:

- [AGENTS.md](AGENTS.md): instructions for coding agents, including the core development
  principles, which actions need the owner's approval (building an image, pushing a tag,
  publishing a release, merging), where to build, and repository conventions.
- The [assurance index](docs/assurance/README.md) and its area files, each written with claims,
  a verification procedure, pass criteria, evidence and gaps; and
  [supply chain and AI](docs/assurance/supply-chain-and-ai.md), which sets rules for agents that
  touch the code, the release or a unit.
- CI on every pull request: format, lint, tests, an aarch64 build and `cargo deny`. The
  active "Protect main" ruleset requires a pull request and those five checks, and blocks
  deletion and force-pushes to `main`.
- [tools/release.sh](tools/release.sh): builds, describes and signs an application release
  ([updates](docs/updates.md)).

What is missing: one written, step-by-step process that ties these together, from change to
review to signed release, including the agent steps; a product security process based on FIRST
standards and a CVE/VEX gate (drafted, not merged); a release audit (drafted, not merged);
and build provenance. Review by a person is also not enforced: the ruleset requires no
approving review, so a pull request can merge once its checks pass.

## Documentation

The documentation follows a short hierarchy, from this vision to requirements, architecture,
design, implementation and testing, with a length limit for each level. Lower documents trace
back to the [top-level requirements](docs/requirements.md) and do not diverge from them. The
levels, limits and review expectations are in the
[documentation structure](docs/documentation.md).

## Where to go next

- [README](README.md): status, what works today, getting started.
- [Top-level requirements](docs/requirements.md) and [documentation structure](docs/documentation.md).
- [Roadmap](docs/roadmap-base.md) and [architecture and goals](docs/architecture/README.md).
- [Assurance index](docs/assurance/README.md) and the
  [security assurance site](https://nymble.github.io/trillium-base/topics/security-assurance/).
- [Pod format extension (proposal)](docs/pod-format.md) and [Pods console](docs/pods-console.md).
- [Contributing](CONTRIBUTING.md).
