<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
---
id: TB-DOCS
title: Documentation structure
version: 0.2
status: Draft
date: 2026-12-24
parent: TB-VISION
children: []
related: [TB-REQ, TB-INDEX]
---

# Documentation structure

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-DOCS | 0.2 | Draft | 2026-12-24 |

This document defines how project documents are organised, identified and iterated. The
structure follows the clean room practice of short, reviewed documents that refine a system
step by step.

## Knowledge graph

Every document is a node in a knowledge graph. Links between documents are edges: parent,
child and related.

The annotation is proposed for this iteration. No document annotation format existed in the
repository before it. Each annotated document starts with the copyright and SPDX comments,
then YAML front matter:

```yaml
---
id: TB-REQ-PLAT        # stable document ID
title: Platform requirements
version: 0.1           # raised on each revision
status: Draft          # Draft | In review | Approved | Superseded
date: 2026-12-24       # date of this version
parent: TB-REQ         # parent document ID, or null at the top
children: []           # child document IDs
related: []            # related document IDs
---
```

The same ID, version, status and date appear in a short table directly under the title, so
they are visible wherever the document is read.

IDs are stable and are not reused. A child document lives in a subdirectory named after its
parent document. Example: the children of [requirements.md](requirements.md) are in
[requirements/](requirements/).

## Iteration

1. Write the top-level documents: vision, top-level requirements, and this document.
2. Iterate each top-level document until the owner approves it. Status stays Draft until
   then.
3. After approval, write the lower-level documents under it, each linked as a child.
4. When a requirement set grows long, move it into its own child document and leave a
   pointer in the parent.
5. Repeat at each level: iterate a document until approved, then write its children.

## Levels

| Level | Document | Content | Length limit |
| --- | --- | --- | --- |
| 1 | [VISION.md](../VISION.md) | What the product is | 250 lines |
| 2 | [requirements.md](requirements.md) and its children in [requirements/](requirements/) | Requirements, by category | 150 lines |
| 3 | [architecture/README.md](architecture/README.md) | Major parts, boundaries and how they fit | 450 lines |
| 4 | Design documents, one per feature (for example [pod-format.md](pod-format.md)) | How one feature meets its requirements | 300 lines |
| 5 | Implementation notes and code comments | What the code does and why, where not obvious | 200 lines |
| 6 | Test plans and assurance area files (for example [console-test-plan.md](console-test-plan.md), [assurance/](assurance/README.md)) | How each requirement is verified, with evidence | 300 lines |

User guides ([INSTALL.md](../INSTALL.md), [console.md](console.md)) and reports are not
design levels. They follow the same style, header and name rules.

## Style

- Concise. Short sentences. No marketing language.
- State what exists, what is drafted and what is planned. State what was tested, on what
  and when.

## Rules

1. **Header.** Every document carries its ID, version, status and date in its header.
2. **Trace.** Every design, implementation and test document names the requirement IDs it
   serves. A test names the requirement it checks.
3. **Do not diverge.** A child document does not contradict or redefine its parent. If it
   needs a change above it, change the parent first.
4. **One place.** Each fact lives in one document. Others link to it.
5. **Short.** A document over its limit is split into child documents or cut.
6. **Approved first.** A document's children are written after the owner approves it.
   Agents draft. The owner reviews and decides.
7. **Names.** No personal names or handles in documents, except a copyright line.

## Open questions

1. Are the length limits right?
2. Is the proposed annotation format right?
3. Should level 3 be split into several architecture documents with a short index?
