<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
---
id: TB-POD-GN
title: Graphic-novel pod example
version: 0.3
status: Draft
date: 2026-12-26
parent: TB-POD
children: []
related: [TB-REQ-PROD, TB-DOCS]
---

# Graphic-novel pod example

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-POD-GN | 0.3 | Draft | 2026-12-26 |

Parent: [Pod format extension (proposal)](../pod-format.md) (TB-POD).

This document is a draft example and a test case. **Nothing here is implemented.** It uses
one Internet Archive series to show a pod whose knowledge tree refers to a remote source,
and whose items can be loaded in part, to a temporary cache or to local storage. It extends
the media pod model without changing schema v0.4.

## 1. Example source

The source is the Internet Archive item `the-amazing-spider-man-comic-series`, titled
"The Amazing Spider-Man (Comic Series)", in collection `comics`. Its metadata was read on
2026-12-25. No comic file was downloaded.

The series is the pod. Each original comic file in the item is an item of the pod. The item
lists 585 original comic files: 581 CBR or CBZ, about 144 GB, and 4 PDF. A unit
therefore loads parts of the pod, not the whole series.

The first item is volume 1 of *Mighty Marvel Masterworks - The Amazing Spider-Man*,
"With Great Power…" (2021):

| File | Internet Archive source | Format | Bytes |
| --- | --- | --- | --- |
| `01 - Mighty Marvel Masterworks - The Amazing Spider-Man v01 - With Great Power… (2021).cbr` | original | Comic Book RAR | 333379681 |
| same name, `.epub` | derivative | EPUB | 191434039 |
| same name, `.pdf` | derivative | Text PDF | 28493770 |

The original CBR has MD5 `45a84ac704d0bb37d02cad87ab7bfa38` and SHA-1
`6d65876708a072848247daa81616462ac71c3b43` in the item metadata.

Item page: `https://archive.org/details/the-amazing-spider-man-comic-series`

## 2. Schema and example

| Part | What it is | Status |
| --- | --- | --- |
| `pod.yaml`, `media-archive.pod/v0.4` | Existing schema. Unchanged. The series uses it as a media pod | Exists |
| `_envelope/pod.json` | Proposed envelope ([pod format](../pod-format.md), section 3) | Proposed |
| `_envelope/sources.json` | Proposed stored list of remote sources and files for the items. A later knowledge-graph payload includes these references or points to this file | Proposed, new in this draft |
| Location record | Proposed new per-unit record, separate from the copy ledger: where each item's bytes are now | Proposed, new in this draft |
| This series and its volumes | Example only. Not a schema | Example |

## 3. Series as a pod, volumes as items

Proposed layout:

```
The Amazing Spider-Man (Comic Series)/
  pod.yaml                  media-archive.pod/v0.4, unchanged schema
  cover.jpg                 optional
  <volume folders>/         only for volumes whose bytes are held
  _envelope/
    pod.json                envelope, kind media
    sources.json            remote references (proposed)
```

`pod.yaml` stays valid v0.4:

- `kind: collection`. v0.4 `kind` is the collection shape.
- `mediatypes: [image]`.
- `ids.archive_org: the-amazing-spider-man-comic-series`.
- Each volume is an entry in `items` with `type: book`, `mediatype: image`, a `seq`
  giving its position in the order below, and `path` naming the folder the volume occupies
  when its bytes are held.
- A volume with no local bytes has `state: linked` and `keep: none`. The current
  read-only reader already shows `linked` as *available from archive.org* and does not
  treat it as missing.

`item.yaml` in v0.4 is the film record (`media-archive.movie/v0.4`) and requires film
fields such as `runtime_min`. It is not used for a comic volume. A volume that is held may
get its own record in a later media schema; until then its file list and remote reference
are in `sources.json`.

Decided: a comic volume uses item type `book`.

**Order (proposed).** The leading number of the original filename is the item order. It is
read even when ` - ` is missing, and it may be a decimal. `320 Amazing Spider-Man 529
(2006).cbz` therefore has the number 320. Sort by that number, then by filename when the
number repeats, and write the resulting position, starting at 1, as `seq`. In v0.4, `seq` is
an integer with a minimum of 1, so a decimal such as 142.5 is not stored in `seq`. Items with
repeated prefixes stay adjacent. The filename is only the tie-break; it does not claim a
story order. Examples are in section 8.

Example `pod.yaml` (the `pod_id` is a placeholder):

```yaml
schema: media-archive.pod/v0.4
pod_id: 00000000-0000-4000-8000-000000000001
id: amazing-spider-man-comic-series
title: The Amazing Spider-Man (Comic Series)
kind: collection
mediatypes: [image]
summary: Graphic-novel series referenced from the Internet Archive.
ids:
  archive_org: the-amazing-spider-man-comic-series
items:
  - key: mmm-amazing-spider-man-v01
    type: book
    title: "Mighty Marvel Masterworks - The Amazing Spider-Man v01 - With Great Power… (2021)"
    year: 2021
    path: "01 - Mighty Marvel Masterworks - The Amazing Spider-Man v01"
    mediatype: image
    seq: 1
    state: linked
    keep: none
    ids:
      archive_org: the-amazing-spider-man-comic-series
```

The envelope `kind` is `media`. The pod is also a node in the knowledge tree: its items,
their remote sources and their locations are graph data about the pod.

## 4. Internet Archive as a referenced source

The knowledge tree points at the remote item and its files. It does not require the bytes
to be local. The proposed stored source list is `_envelope/sources.json`, one entry per item.
A later knowledge-graph payload includes those references or points to `sources.json`; it
does not keep a second independent copy.

```json
{
  "schema": "trillium-base.pod-sources/v0.1",
  "sources": [
    { "id": "ia", "type": "internet-archive", "identifier": "the-amazing-spider-man-comic-series" }
  ],
  "items": [
    {
      "key": "mmm-amazing-spider-man-v01",
      "source": "ia",
      "files": [
        {
          "name": "01 - Mighty Marvel Masterworks - The Amazing Spider-Man v01 - With Great Power… (2021).cbr",
          "role": "original",
          "bytes": 333379681,
          "md5": "45a84ac704d0bb37d02cad87ab7bfa38",
          "sha1": "6d65876708a072848247daa81616462ac71c3b43"
        }
      ]
    }
  ]
}
```

- A reference may name any or all of the original comic file and its derivatives, such as
  the EPUB, the PDF and other derivatives of the same volume. Each file entry records its
  role (`original` or `derivative`). The example above lists only the original; the
  derivative files of this volume are listed in section 1.
- When an item is selected, one of its referenced files is preferred for opening. The
  preference is by better format and better app support. The exact order is not specified
  here.
- The details URL and the download URL are derived from the identifier and the file name.
- The reference does not change when a copy is loaded or removed.
- The Internet Archive publishes MD5 and SHA-1, not SHA-256. SHA-256, which v0.4 file
  records and the envelope manifest use, is computed from the bytes when they are loaded.
- The remote file can change. A load checks the bytes against the recorded checksums and
  reports a mismatch. The existing archive.org re-check (90 days) is the model for noticing
  a changed remote copy.
- Reaching the Internet Archive is outbound internet. It happens only after the owner
  acknowledges it (S-6).

## 5. Loading a pod or part of a pod

Proposed. A load names a pod, or one or more items of it, and a placement. It is a console
operation with its checks; agents use the same API.

1. **Load the pod description.** The series record and its source references are stored.
   No volume bytes are needed. Every item starts as `remote`.
2. **Load part of the pod.** One volume, for example volume 1, or a chosen set of volumes,
   is fetched from its source.
3. **Load the whole pod.** Every item is fetched. For this series that is about 144 GB, so
   a partial load is the normal case.

A load that fetches bytes shows the item, the file, its size and the placement, and asks
the owner to confirm. Nothing is fetched in the background.

## 6. Location per item

Location is recorded per item, per unit, in a proposed new per-unit location record. That
record stores only where each item's bytes are now. The existing copy ledger,
`copies/copies.jsonl`, can still record copy events. Location is not written into the
published `pod.yaml` or `sources.json`, so the pod stays the same on every unit.

| Location | Meaning | v0.4 terms |
| --- | --- | --- |
| `remote` | The graph refers to the Internet Archive file. No copy is on this unit | `state: linked`, `keep: none` |
| `cache` | A temporary copy on this unit. It may be removed to free space, after the owner is prompted | `keep: cache`, bytes present |
| `local` | Explicitly added to local machine storage. Kept until the owner removes it | `keep: pinned`, bytes present |

| Action | From | To |
| --- | --- | --- |
| Load the pod description | none | `remote` |
| Load to temporary cache | `remote` | `cache` |
| Add to local storage | `remote` | `local` |
| Keep a cached copy | `cache` | `local` |
| Remove the cached copy, or remove it in a cleanup cycle after the owner is prompted | `cache` | `remote` |
| Remove the local copy (confirmed) | `local` | `remote` |

Removing a copy does not remove the reference. A later load can place the item in the
cache or in local storage again.

**Cache and retention.** A space limit applies to the cache: a cached copy may be removed
to free space. If the owner wants a copy kept, it must be saved explicitly, which makes it
`local`. Cleanup cycles prompt the owner; they do not delete silently. The size of the
space limit is not set here.

**Where copies are stored.** Cached and local copies may live on the data partition or on
an attached drive. An attached drive is preferred.

A pod graph may be mixed: some items local or cached, others still only on the Internet
Archive. Example:

| Item | Location |
| --- | --- |
| Volume 1 (Mighty Marvel Masterworks v01) | `cache` |
| Volume 3 (Mighty Marvel Masterworks v02) | `local` |
| Every other item | `remote` |

The console shows the location of each item beside its title.

## 7. Compatibility

- `pod.yaml` uses only v0.4 fields, so v0.4 validators keep accepting it.
- `_envelope/` is skipped by the current reader, as in the pod format proposal.
- A volume folder exists only when its bytes are held. Whether the current reader reports
  a `linked` item whose folder is absent as expected is to be checked.
- Existing v0.4 film, book and spoken-word pods are not changed.

## 8. Decisions and open questions

Decided in review:

- **2.** A comic volume uses item type `book` (section 3).
- **4.** A space limit applies to the cache, so a cached copy may be removed to free space. A
   copy the owner wants kept must be saved explicitly, which makes it `local`. Cleanup
   cycles prompt the owner; they do not delete silently (section 6). The size of the space
   limit is not set.
- **5.** Cached and local copies may live on the data partition or on an attached drive. An
   attached drive is preferred (section 6).
- **6.** A reference may name any or all of the original comic file and its derivatives (EPUB,
   PDF and others). When an item is selected, one file is preferred for opening, by better
   format and better app support (section 4).

Proposed decisions, chosen on request to proceed with this draft. They are not approvals,
and this document remains a draft:

- **1.** Keep `_envelope/sources.json` as the stored source list. A later knowledge-graph
   payload includes those references or points to `sources.json`; it does not keep a second
   independent copy (sections 2 and 4).

   Rationale. The knowledge-graph payload format is not chosen; the
   [pod format proposal](../pod-format.md), section 8, lists a SQLite file, JSON Lines of
   nodes and edges, or RDF. Putting the source list only in the graph would block this
   example. A separate file can be specified now and read without a graph reader. Pointing
   the later graph at that file avoids two places for the same facts.

- **3.** Store location in a new per-unit location record, not in the copy ledger. The record
   stores only where each item's bytes are now (section 6).

   Rationale. The copy ledger `copies/copies.jsonl`, schema `media-archive.copy/v0.1`, is
   append-only copy history. Its states are `present`, `stale`, `removed` and `failed`. It
   has no field for `remote`, `cache` or `local`, and it rejects unknown fields
   (`additionalProperties: false`), so adding location would change that schema and mix
   retention choice into copy history. Cache versus local is retention: temporary versus
   explicitly kept. The ledger can still record copy events. The published `pod.yaml` stays
   the same on every unit.

- **7.** The leading number of the filename is the item order. Read that number even when
   ` - ` is missing, and allow a decimal prefix. Sort by the leading number, then by filename
   when the number repeats, and write the resulting position as integer `seq` (section 3).
   Repeated prefixes stay adjacent; the filename is the tie-break, not a claim about story
   order.

   Rationale. The prefix is the series order the Archive filenames already carry, including
   inserts such as 142.5. It is not unique, so it cannot be the item key, and it cannot be
   copied into `seq` when it is decimal, because v0.4 `seq` is an integer with a minimum
   of 1. The filename tie-break is stable and does not invent an editorial order.

   Examples from the Internet Archive metadata of `the-amazing-spider-man-comic-series`,
   original comic files only, read on 2026-12-25:

   | Case | Files |
   | --- | --- |
   | Prefix `210` used twice | `210 - Spider-Man - The Lost Hunt (2023).cbz`; `210 - The Amazing Spider-Man - The Complete Ben Reilly Epic Vol. 4 (2012).cbr` |
   | Prefix `225` used twice | `225 - Spectacular Spider-Man V1 259.cbr`; `225 - Spider-Man - The Next Chapter v01 (2017).cbr` |
   | Prefix `226` used twice | `226 - Marvel Knights Daredevil by Bendis, Jenkins, Gale & Mack - Unusual Suspects (2019).cbz`; `226 - Spectacular Spider-Man V1 260.cbr` |
   | Prefix `227` used twice | `227 - Spectacular Spider-Man V1 261.cbr`; `227 - Spider-Man - The Next Chapter v02 (2017).cbr` |
   | Prefix `228` used twice | `228 - Amazing Spider-Man 436 (1998).cbz`; `228 - Spider-Man - The Next Chapter v03 (2017).cbr` |
   | No ` - ` after the number | `320 Amazing Spider-Man 529 (2006).cbz`, between `319 - Civil War - The Road to Civil War (2007).cbr` and `321 - Amazing Spider-Man 530 (2006).cbz` |
   | Decimal prefixes | `142.5 - Amazing Spider-Man 378 (1993).cbr`; `264.5 - Peter Parker - Spider-Man 035 (2001).cbz`; `264.6 - Peter Parker - Spider-Man 037 (2002).cbz` |

   In each repeated pair, the first file listed comes first by filename.
   `320 Amazing Spider-Man 529 (2006).cbz` yields 320, between 319 and 321. The file with
   prefix 142.5 comes after 142 and before 143.

No questions remain open in this document. Nothing here is implemented.
