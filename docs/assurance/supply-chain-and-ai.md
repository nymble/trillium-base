<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
---
name: assurance-supply-chain-and-ai
description: Use when assessing third-party code, packages, media and build infrastructure as adversaries, or when setting rules for AI agents (ours or an attacker's) that touch the code, the release or a unit.
---

# Supply-chain and AI adversaries

## Purpose

Name the adversaries behind the code, the content and the tools, say what stops each today, and
set the controls. Extends [build-and-supply-chain.md](build-and-supply-chain.md) and
[update-integrity.md](update-integrity.md). Requirement IDs refer to [requirements.md](requirements.md).

## Supply-chain adversaries

| Adversary | Attack | Controls in place | Missing (requirement) |
| --- | --- | --- | --- |
| Third-party crate or library | Malicious release, takeover, typosquat, vulnerable transitive crate | `Cargo.lock`, `--locked` on unit and image builds, 97-crate SBOM, OSV scan (2026-11-24), ZPOD pinned by commit | Dependency policy in CI (`cargo deny`, vet or audit), `--locked` in the container build, scan on every PR (U6, U7) |
| System packages and kernel | Compromised mirror or package; stale vulnerable package | Signed archive metadata, SBOM and grype scans of image and lab unit | No unattended security updates, packages fetched over HTTP, no snapshot pin (P4, U8) |
| Source tarballs and clones | Moved tag, replaced release | Tags for shairport-sync, nqptp, Cabbage, JUCE; commit for VCSL and ZPOD | Pin by commit hash; AKWF unpinned (U9) |
| Soundfonts, samples, music, tags, art, calibration files | Hostile file exploits a parser or lies in metadata | Text from tags and descriptions filtered (PR #6); drives mounted `nosuid,nodev,noexec`; art refuses private hosts; calibration checked and reviewed | Decoders (FluidSynth, MPD libraries) run unsandboxed as `lab`; no fuzzing; samples verified only by hash (D1) |
| Build infrastructure | Compromised build host, container layer or release machine | Container image pinned by digest (PR #23); image builder pinned by commit; release needs owner approval | `apt` inside the container unpinned; development signing key unencrypted on the release machine; no CI, no reproducibility check (U2, U10, U12) |
| Repository and hosting | Force-push, stolen account, malicious PR | Public repo, PR workflow, merge commits | `main` unprotected, 11 of the last 20 commits unsigned, no required reviews or checks (U7, U11, G3) |

Third-party content is untrusted input at TB6 even when its hash matches: a hash proves it is the
file we pinned, not that the file is safe.

## AI as an adversary

**Our own agents (ADV7).** They build, review and operate the system. Risks: prompt injection from
repo issues, web pages, logs, radio metadata or file names; credentials broader than the task;
changes nobody reviewed; secrets pasted into chat or commits.

**Someone else's AI (ADV6).** Risks: machine-speed scanning and exploitation of anything reachable;
AI-written malicious dependencies or fabricated package names a tool suggests; content generated to
fool review (plausible but trojaned patches).

### Controls

| # | Control | Requirement | Status |
| --- | --- | --- | --- |
| 1 | The product calls no AI or LLM service; a test fails the build if one is added (`net::tests::no_other_way_out`) | G1 | met |
| 2 | Review gate: every agent change lands by pull request that the owner reviews; no direct pushes; `main` protected with required checks | G3 | partial (PR practice; branch unprotected; no CI) |
| 3 | Least privilege: agents get task-scoped, revocable access; no agent holds the signing key, a unit token or SSH key outside an approved task | G2 | planned |
| 4 | Untrusted text is data: a session that reads issues, web pages, logs or station text holds no write, deploy or release credential | G4 | planned |
| 5 | Irreversible or external actions (publish, flash, deploy, key use, network config, sending messages) need explicit owner approval and leave a record | G6 | partial (typed firmware confirmation; `release.sh` approval) |
| 6 | Signed commits and signed release tags from allowed identities; agent identities are separate from the owner's | U11 | planned |
| 7 | New dependencies are verified to exist, to be the intended project, and to meet an age and maintainer bar, then recorded in the SBOM | G5 | planned |
| 8 | Reproducible builds: two builds of one tag give identical binaries; the hash is published with the signed manifest | U10 | planned |
| 9 | Machine-speed defence: lockouts per source, no default credentials, secret scanning, a monthly rebuild and an out-of-band path for Critical fixes | A2, G7 | partial |

## Procedure

```sh
gh api repos/nymble/trillium-base/branches/main/protection      # expect 200 with required checks
git log -20 --format='%G? %h %s'                                # expect G (good) on main
git ls-files | xargs grep -lE 'BEGIN (RSA|OPENSSH|EC) PRIVATE KEY' # expect nothing
```

Future checks are Rust: a `cargo xtask` (or build-script) routine that runs the dependency policy,
the lock check and the `net::curl` flag test on every PR.

## Pass criteria

| Check | Pass |
| --- | --- |
| Branch protection | Required review and status checks on `main`; force-push blocked |
| Signed history | Every commit on `main` since the policy date verifies |
| Dependencies | Policy check passes; each new crate listed in the SBOM diff |
| Reproducibility | Two builds give identical `tbased` and `tbasectl` hashes |
| Agent access | No standing agent credential for a unit, the signing key or release publishing |

## Evidence

`docs/NETWORK.md` (no AI service), `rust/crates/tbased/src/net.rs` (test), `tools/release.sh`, `build/linux-arm64/`, `sbom/`, `CONTRIBUTING.md`, GitHub branch and release settings (as queried above, 2026-12-14).

## Known gaps / planned

- Branch protection is off and there is no CI workflow (`.github/` is absent); dependency policy, REUSE lint, tests and secret scanning cannot gate a merge today.
- Commit signing is not enforced; recent history mixes unsigned commits and GitHub-signed merges.
- Agent credential scope, injection handling and approvals are process rules, not enforced by code; the owner decides which become tooling.
- No reproducibility test; the container digest pin helps but `apt` inside the build floats.
