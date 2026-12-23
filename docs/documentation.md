<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Documentation structure

Status: **draft for review, 2026-12-22.** A short hierarchy of documents, in the spirit of
the HP Clean Room practice of short, well-reviewed documents that refine a system step by
step from intent to implementation and test. Each level has one job, a length limit and a
review expectation.

## Levels

| Level | Document | Job | Length limit | Reviewed by |
| --- | --- | --- | --- | --- |
| 1 | [VISION.md](../VISION.md) | What the product is for and where it is going | 250 lines | The owner |
| 2 | [requirements.md](requirements.md) | Top-level requirements: product, security, usability, real time | 150 lines | The owner |
| 3 | [architecture/README.md](architecture/README.md) | Major parts, their boundaries and how they fit | 450 lines | The owner |
| 4 | Design docs, one per feature (for example [pod-format.md](pod-format.md)) | How one feature meets its requirements | 300 lines | The owner, before implementation |
| 5 | Implementation notes and code comments | What the code does and why, where it is not obvious | 200 lines per note | Pull request review |
| 6 | Test plans and assurance area files (for example [console-test-plan.md](console-test-plan.md), [assurance/](assurance/README.md)) | How each requirement is verified, with evidence | 300 lines | The owner |

User guides ([INSTALL.md](../INSTALL.md), [console.md](console.md)) and reports are not
design levels; they follow the same style and name rules.

## Rules

1. **Trace.** Every design, implementation and test document names the requirement IDs it
   serves. A test names the requirement it checks.
2. **Do not diverge.** A lower document does not contradict or redefine a higher one. If the
   design needs a change above it, change the higher document first, in the same pull request
   or an earlier one.
3. **One place.** Each fact lives in one document; others link to it. Requirements live in
   [requirements.md](requirements.md); detailed security requirements live in
   [assurance/requirements.md](assurance/requirements.md).
4. **Short.** A document over its limit is split or cut at its next revision. Existing
   documents that exceed a limit are brought within it when next revised.
5. **Reviewed.** A level is reviewed before the level below it is written or changed on its
   basis. Agents draft; the owner reviews and decides.
6. **Accurate status.** Documents say what exists, what is drafted and what is planned, and
   say what was tested, on what and when.
7. **Names.** No personal names or handles in documents, except a copyright line.

## Open questions

1. Are the length limits right?
2. Should level 3 be split into several architecture documents with a short index?
