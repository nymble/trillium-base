<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Proposal: measure and audit every release

Status: **draft plan, nothing built or tested.** Drafted 2026-12-18 with Claude Code.

## Summary

Every Trillium Base release gets a measured report: what is in the image, how big
each part is, why it is there, where it came from, what known vulnerabilities it
carries, and who has reviewed it. The report helps decide what belongs in the slim
core image and what becomes an add-on or a pod on the durable drive.

Decided 2026-12-18: **tradar measures, tmodel models.**

- [tradar](https://github.com/Threat-Radar/tradar) gets a `dist` command group that
  measures a release image (tradar `docs/plans/dist-audit.md`).
- [tmodel](https://github.com/Threat-Radar/tmodel) holds the knowledge graph: Trillium
  Base is a Product, each release a ProductInstance, each package a Component, and
  reviews and risk use tmodel's review workflow (tmodel `project/PLAN-0005`).
- A Claude skill, `audit-distribution`, runs both and drafts the summary and review
  proposals. Nothing it writes counts as reviewed until a person accepts it.

## Tiers

| Tier | Where it lives | Admission rule (proposed) |
| --- | --- | --- |
| Core | In the image, in each A/B slot | Provenance P2 or better; licence compatible with `GPL-3.0-or-later OR LicenseRef-Commercial`; no unreviewed service that runs as root or listens on the network; reviewed by k of n maintainers |
| Add-on | Installable package or overlay; in the image only where size permits | Provenance P2 or better; licence compatible; one review |
| Pod | Data on the durable drive (internal or external NVMe), mounted at run time | Digest pinned (P1); licence compatible |

Provenance levels: P0 unknown; P1 digest pinned; P2 signed by its archive; P3 built
here from pinned source with an attestation; P4 P2 or P3 and reviewed by k of n.

## What lands in this repository

```
audit/
  profiles/core.yaml, addons/*.yaml, pods.yaml   root packages per tier
  policy.yaml                                    tier rules, reviewers, k
  catalog/<purl-slug>.yaml                       category and notes per component
  releases/<version>/                            tradar output: facts/*.jsonl,
                                                 snapshots.json, report.json, summary.md
```

Reviews live in the tmodel model for Trillium Base, not here.

`tools/release.sh` runs `tradar dist measure` on the built image and attaches
`summary.md` to the GitHub release, beside the SBOM files `tools/sbom.sh` already
makes. `tools/sbom.sh` stays as it is.

## Per-release report, top to bottom

1. One summary sentence: total size and change since the previous release, core share,
   fixable vulnerabilities, review coverage of core bytes.
2. Stat tiles: compressed and installed size; components by kind; core, add-on and pod
   bytes; vulnerabilities fixable, no fix and kernel leads; review coverage; components
   below P2; licence conflicts.
3. Change since the previous release.
4. Size by tier and category (treemap).
5. Largest 25 components with tier, why installed, provenance and review.
6. Components that run as root or listen on the network, worst first.
7. Bytes by provenance level.
8. Review queue: core components that fail policy, by bytes times exposure.
9. Removal candidates: packages outside every profile, with bytes freed.

## Open questions

- The reviewers (n) and how many must agree for core (k).
- The space budget of one A/B slot (from the NVMe and A/B update design).
- The beta.5 image or rootfs to measure first; `sbom/` has an image SBOM only for
  0.3.0-beta.1.
- Dashboard as a page on the Trillium site, a published page per release, or both.
