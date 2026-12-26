<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
---
id: TB-POD-GN
title: Graphic-novel pod example
version: 0.1
status: Draft
date: 2026-12-25
parent: TB-POD
children: []
related: [TB-REQ-PROD, TB-DOCS]
---

# Graphic-novel pod example

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-POD-GN | 0.1 | Draft | 2026-12-25 |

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
| `_envelope/sources.json` | Proposed list of remote sources and files for the items | Proposed, new in this draft |
| Location record | Proposed per-unit state: where each item's bytes are now | Proposed, new in this draft |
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
  from the item's file numbering, and `path` naming the folder the volume occupies when
  its bytes are held.
- A volume with no local bytes has `state: linked` and `keep: none`. The current
  read-only reader already shows `linked` as *available from archive.org* and does not
  treat it as missing.

`item.yaml` in v0.4 is the film record (`media-archive.movie/v0.4`) and requires film
fields such as `runtime_min`. It is not used for a comic volume. A volume that is held may
get its own record in a later media schema; until then its file list and remote reference
are in `sources.json`.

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
to be local. Proposed `_envelope/sources.json`, one entry per item:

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

Location is recorded per item, per unit. It is not written into the published `pod.yaml`
or `sources.json`, so the pod stays the same on every unit.

| Location | Meaning | v0.4 terms |
| --- | --- | --- |
| `remote` | The graph refers to the Internet Archive file. No copy is on this unit | `state: linked`, `keep: none` |
| `cache` | A temporary copy on this unit. It may be removed to free space | `keep: cache`, bytes present |
| `local` | Explicitly added to local machine storage. Kept until the owner removes it | `keep: pinned`, bytes present |

| Action | From | To |
| --- | --- | --- |
| Load the pod description | none | `remote` |
| Load to temporary cache | `remote` | `cache` |
| Add to local storage | `remote` | `local` |
| Keep a cached copy | `cache` | `local` |
| Remove the cached copy, or evict it | `cache` | `remote` |
| Remove the local copy (confirmed) | `local` | `remote` |

Removing a copy does not remove the reference. A later load can place the item in the
cache or in local storage again.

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

## 8. Open questions

1. Should the source list be `_envelope/sources.json`, or part of the knowledge-graph
   payload once that format is chosen?
2. Should a comic volume use item type `book`, or a new type in a later media schema?
3. Where is the per-unit location record kept: the copy ledger, or a new local record?
4. Is a cached copy removed only by the owner, or also by a space limit, and what is that
   limit?
5. Where do cached and local copies live: the data partition, or an attached drive?
6. May a reference name a derivative (EPUB, PDF), or only the original comic file?
7. Should the item's numbering prefix be the item order when prefixes repeat or are
   missing? In the item metadata, prefixes `210` and `225` to `228` are each used
   twice, and one file has no ` - ` separator after its number.
