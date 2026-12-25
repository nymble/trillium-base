<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
---
id: TB-AGENTS
title: Instructions for coding agents
version: 0.2
status: Draft
date: 2026-12-24
parent: null
children: []
related: [TB-DOCS, TB-REQ]
---

# Instructions for coding agents

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-AGENTS | 0.2 | Draft | 2026-12-24 |

Trillium Base is a real-time, security-hardened Raspberry Pi 5 distribution: the Rust console
`tbased`, its CLI `tbasectl` (`trillium-base`), the privileged helper `tbase-privd`, and an
rpi-image-gen image recipe. The document index is [docs/README.md](docs/README.md).

**This repository is public.** Do not commit secrets, LAN addresses, MAC addresses, device serials or
personal names (write "the owner"). Keep local knowledge out too: paths on someone's computer, their machines and
host names, the parts they own. It belongs in each person's own agent settings, such as `~/.claude/CLAUDE.md`.

## Needs the owner's approval, each one separately

An approval covers one action. It does not carry over to the next step or the next release.

| Action | Notes |
| --- | --- |
| Build an SD image | `image/build.sh`; `image/VERSION` changes on `main` only with this approval |
| Push a tag | |
| Publish a GitHub release | `tools/release.sh --publish ...`; `--local` publishes nothing |
| Deploy the product website | The site lives in another repository |
| Flash a card, provision or wipe a drive, change the bootloader (EEPROM) | [docs/install-and-first-boot.md](docs/install-and-first-boot.md) |
| Merge to `main` | Work on a branch and open a pull request |

## Where to build

| What | Where |
| --- | --- |
| Tests and app binaries | `build/linux-arm64/build.sh test` or `release`: a pinned arm64 container, run with Docker on an arm64 computer. Do not compile on a unit's SD card |
| App release | `tools/release.sh`. Its `--build-host` option compiles on an arm64 Linux host over SSH |
| Kernel `.deb` | `kernel/build-deb.sh WORKDIR` on Linux ([kernel/README.md](kernel/README.md)) |
| SD image | `image/build.sh` on native arm64 Debian 13 with `CAP_SYS_ADMIN`: a VM, a container or a spare Pi 5 ([docs/image.md](docs/image.md)) |

Before a pull request, in `rust/`: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked`.
CI also runs an aarch64 build and `cargo deny`.

## Working on a running unit

- Read-only checks are fine. Ask before a reboot, a deploy, a kernel or `/boot/firmware` change, or anything
  that stops playback or changes a volume.
- The console runs as the unprivileged account `tbase` (home `/var/lib/tbase`), not as `lab`
  ([privilege separation](docs/assurance/privilege-separation.md)).
- Deploy procedure and lock: [docs/assurance/robustness-and-ops.md](docs/assurance/robustness-and-ops.md).

## Conventions

- Sign off every commit (`git commit -s`, see [CONTRIBUTING.md](CONTRIBUTING.md)).
- New files carry the copyright and SPDX header used by their neighbours.
- Code moves between machines by git only, never by copying a working tree.
- A hardening fix is a repeatable routine in the code with a check that fails when it is removed, not
  a command run once on a unit ([requirements](docs/assurance/requirements.md)).
- Docs say what was tested, on what hardware and when. Mark anything else "not tested".

## Core development principles

The top-level requirements are in [docs/requirements.md](docs/requirements.md); the document
hierarchy is in [docs/documentation.md](docs/documentation.md). People set direction and
review; agents implement against these principles.

- **Security is measured.** Track security with evidence: SBOM, vulnerability and CVE status,
  the numbered requirements in [docs/assurance/requirements.md](docs/assurance/requirements.md)
  and the assurance claims. Change a status only with evidence, and list gaps rather than hide them.
- **Repeatable, reusable processes.** Platform, audio and service changes are repeatable
  routines in the code, with a check that fails when they are removed, not ad-hoc shell
  tweaks on a unit. Write steps so a person or an agent can repeat them and get the same result.
- **Local first.** The product works with no internet. Turning on a service, or reaching the
  internet, happens only after the owner acknowledges it.
- **Managed from the console.** Owners run the unit from Trillium Console. Other clients of
  the same API are planned; see the roadmap. Every user operation gets a console tool with error
  checks; SSH is for development and debugging only.
- **Updates from signed releases.** Device updates install only signed releases, through a
  supported management interface that prompts the owner (S-5). Do not deploy to a unit as the
  user path.
- **Self-improving review.** After a review, a failure or a release, record what was learned
  in the docs and turn it into a check, test or routine so the same problem is caught next time.
- **Knowledge structures.** Research how knowledge is structured, shared and consolidated,
  and turn what holds up into features, such as knowledge-graph pods
  ([docs/pod-format.md](docs/pod-format.md)).
- **Documentation stays structured.** Documents are nodes in a knowledge graph. Follow
  [docs/documentation.md](docs/documentation.md): give every document its ID, version,
  status and date in the header; iterate top-level documents until the owner approves them;
  then write lower-level documents under them as children. Move a long requirement set into
  its own child document. Lower documents name the requirements they serve, link rather
  than copy, and do not diverge from their parents.
- **Stable console.** Console base views and look stay stable; new pages are fine, significant
  restructuring is discussed with the owner first.
- **Names and words.** No personal names or handles in code, comments, fixtures or docs,
  except a copyright line. Never rewrite pronouns.
