<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
---
id: TB-POD
title: Pod format extension (proposal)
version: 0.3
status: Draft
date: 2026-12-25
parent: TB-REQ
children: [TB-POD-GN]
related: [TB-VISION]
---

# Pod format extension (proposal)

| ID | Version | Status | Date |
| --- | --- | --- | --- |
| TB-POD | 0.3 | Draft | 2026-12-25 |

This is a proposal. **Nothing here is implemented.** It extends the lean
media pod schema v0.4 so that a pod can be a media collection, an application or a knowledge
graph, and can be delivered, verified, updated and removed like an application. It is part of
the direction in [VISION.md](../VISION.md).

Related: [Pods console](pods-console.md) (the read-only v0.4 and v0.3.1 reader),
[App manager](app-manager.md) (the app manifest), [Application updates](updates.md)
(the signed update manifest), [assurance index](assurance/README.md).

Schemas for this proposal, JSON Schema draft 2020-12:

| File | Describes |
| --- | --- |
| [schemas/pod-envelope.v0.1.schema.json](schemas/pod-envelope.v0.1.schema.json) | `_envelope/pod.json`: the common envelope |
| [schemas/pod-manifest.v0.1.schema.json](schemas/pod-manifest.v0.1.schema.json) | `_envelope/manifest.json`: every file with size and SHA-256 |

The v0.4 media schemas (`media-archive.pod/v0.4` and `media-archive.movie/v0.4`) are kept by
the media archive and are **not changed** by this proposal.

Child: [Graphic-novel pod example](pod-format/graphic-novel-pod.md) (TB-POD-GN), a draft test
case for a pod that refers to the Internet Archive and is loaded in part.

## 1. Starting point: media pod schema v0.4

A v0.4 pod folder holds `pod.yaml` (`schema: media-archive.pod/v0.4`), `cover.jpg`, an
optional `manifest.tsv`, and one folder per film or nested pod. A film folder holds the video,
subtitles, `thumb.jpg` or `poster.jpg`, `item.yaml` (`media-archive.movie/v0.4`), optionally
`extras/`, and `movie.nfo` as an allowed Jellyfin/Kodi sidecar. Schemas live once at the
archive root (`_schemas/`).

Facts this extension relies on:

- `pod.yaml` identifies the pod with `pod_id` (a UUID), a slug `id`, `title` and `kind`.
  There, `kind` is the **collection shape** (`trilogy`, `collection`, `film-series`, ...),
  not the pod type.
- `item.yaml` already lists every content file of its film folder with `bytes` and
  `sha256`. That is the integrity record for film files.
- Both v0.4 schemas set `additionalProperties: false`. A new top-level key in `pod.yaml`
  would make the file invalid against its own schema, although the Rust reader keeps the known
  fields and only lists unknown keys.
- The reader skips folder names that start with `_`, `@` or `.` when it scans for pods.

## 2. Design choice: a sidecar envelope

The extension lives in a sidecar folder, `_envelope/`, inside the pod folder:

```
<pod folder>/
  pod.yaml                  unchanged v0.4 record (media pods) or the kind's own record
  cover.jpg
  <film folders>/           media pods
  app.toml                  app pods: the app manifest (proposed)
  graph/                    knowledge-graph pods: the payload (proposed)
  _envelope/
    pod.json                the envelope: identity, kind, version, and references below
    manifest.json           every file of the pod with bytes and SHA-256
    manifest.json.minisig   minisign (Ed25519) signature of manifest.json
    sbom.cdx.json           optional: the pod's SBOM (CycloneDX)
    vex.openvex.json        optional: the pod's vulnerability status (OpenVEX)
```

Why a sidecar:

- `pod.yaml` and `item.yaml` stay byte-for-byte valid v0.4, so existing validators and the
  archive's own tools keep working.
- The reader already skips `_` folders, so the envelope does not show up as a pod or a
  dropped file.
- The envelope is plain JSON, like the release `manifest.json`, so the same minisign
  verification code and tooling can be reused.

## 3. Common envelope

`_envelope/pod.json`:

| Field | Required | Meaning |
| --- | --- | --- |
| `schema` | yes | `trillium-base.pod-envelope/v0.1` |
| `pod_id` | yes | Stable UUID of the pod. For a media pod, the same value as `pod_id` in `pod.yaml` |
| `id` | yes | Slug. For a media pod, the same value as `id` in `pod.yaml` |
| `title` | yes | Display title |
| `kind` | yes | Pod type: `media`, `app`, `knowledge-graph`. Other values matching `^[a-z][a-z0-9-]*$` are allowed for future kinds and are shown as unknown, never rejected |
| `version` | yes | Pod version (semver). Updates move forward; rollback returns to the kept previous version |
| `record` | no | The kind's own record file, relative to the pod folder: `pod.yaml` for media |
| `record_schema` | no | The record's schema id, for example `media-archive.pod/v0.4` |
| `requires` | no | Base version range and architecture the pod needs |
| `publisher` | no | Publisher name and key id (no personal names needed) |
| `license` | no | SPDX expression for the pod's content |
| `integrity` | no | `manifest`, `signature` paths and `hash` (`sha256`) |
| `sbom` | no | Path and format of the pod SBOM |
| `vulnerabilities` | no | Path of the VEX file, and an optional summary |
| `permissions` | no | Capabilities the pod requests (section 6) |
| `trust` | no | Requested trust tier and sandbox (section 6) |
| `app` | app | Entry points, runtime, console registration, update and rollback (section 7) |
| `graph` | knowledge-graph | Payload, schema reference and maintenance (section 8) |

Unknown fields are ignored by readers, so later versions can add fields without breaking
older readers. A reader that does not know a `kind` lists the pod but does not run or open it.

## 4. Integrity and authenticity

**Manifest.** `_envelope/manifest.json` lists every file of the pod with its path relative to
the pod folder, its size in bytes and its SHA-256, plus the envelope's `pod_id`, `kind` and
`version`. It lists `_envelope/pod.json` and the optional SBOM and VEX files, so they are
covered too. It does not list itself or its signature.

**Signature.** Proposed: **minisign (Ed25519)**, the same scheme and file format the
application updates already use (`manifest.json.minisig`). Whether pods use the release key or
a separate pod-signing key is an open question (section 10). The project's identity work also
describes ML-DSA-65 as a provisional post-quantum suite; a second signature with it could be
added later as `manifest.json.mldsa`, which older verifiers would ignore. That is not proposed
for v0.1.

**Verification** (proposed, for a future verifier; nothing verifies pods today):

1. If `_envelope/` is missing, the pod is **unsigned**. A media pod is still readable and is
   shown as unsigned. An app or knowledge-graph pod is not installed or run unless the owner
   explicitly allows unsigned local pods.
2. Verify `manifest.json.minisig` over the exact bytes of `manifest.json` with a trusted key.
   A bad or unknown signature means **rejected**.
3. Check that `pod.json`, and for media pods `pod.yaml`, agree with the manifest on
   `pod_id`, `kind` and `version`.
4. Hash every listed file and compare size and SHA-256. Any mismatch means **rejected**.
5. Report files present in the pod but not listed. For media pods these are informational
   (for example a player sidecar added later); for app pods an unlisted executable file means
   **rejected**.
6. Check `requires` against the base version and architecture.

Results are one of **verified**, **unsigned**, **mismatch** or **rejected**, shown in the
console beside the pod.

## 5. SBOM and vulnerability status

- **SBOM per pod.** App pods carry a CycloneDX SBOM of what they ship (binaries, libraries,
  packages, models), in the same format the release SBOM tooling already writes. Media and
  knowledge-graph pods carry no executable code in the normal case; their SBOM may be omitted
  or list only bundled tools.
- **Vulnerability status.** An optional OpenVEX file states, per component and vulnerability,
  whether the pod is affected, not affected, fixed or under investigation, following the
  review rules of the drafted product security process.
- **Exposure follows what is installed.** Installing, updating or removing a pod changes the
  installed set, so the unit's exposure is recomputed from the base SBOM plus each installed
  pod's SBOM. The console can then show the security status of the unit including its pods.

## 6. Permissions and trust

**Permissions** the pod requests. Nothing is granted because it is requested; the owner
approves at install, and the console shows the request in plain language.

| Permission | Values | Notes |
| --- | --- | --- |
| `network` | `none`, `localhost`, `lan`, `outbound` | Default `none`, as in the drafted pod boundary |
| `devices` | list, for example `audio`, `midi`, `sdr`, `camera` | Device classes the pod opens |
| `realtime` | `none`, `soft`, `rt` | Same classes as the app manifest; one `rt` app at a time on the isolated CPU |
| `storage` | list of `{ path, access }` with `read` or `write` | Paths relative to the pod's own data area or named library roots |
| `radio_transmit` | boolean | Always needs a separate owner confirmation |

**Trust tier** requested by the pod, from the drafted package trust tiers:

| Tier | Meaning |
| --- | --- |
| `T0` | The project's own Rust code |
| `T1` | Packages maintained by Debian or Raspberry Pi security, from signed archives |
| `T2` | Reviewed upstream source builds, pinned and checksum or signature verified |
| `T3` | Unreviewed or binary-only third-party code: pod sandbox only, flagged in the console |

**Sandbox.** `trust.sandbox` names a profile from the app manager's hardening levels
(`none`, `basic`, `strict`). An app pod runs as its own user and unit. Media and
knowledge-graph pods are data: the base reads them and never executes anything in them.

## 7. App pods

An app pod carries the program and an app manifest. The existing manifest schema 1
([app manager](app-manager.md)) is the starting point; the pod adds delivery, verification and
rollback around it.

- **Runtime** (`app.runtime`): `native` (aarch64 binaries), `deb`, or a language runtime the
  base provides. Containers are left for later, as in the app manager design.
- **Entry points** (`app.entrypoints`): named commands with their arguments, for example a
  service start and a CLI.
- **Service**: the systemd unit, if the app runs as a service.
- **Console registration** (`app.console`): the app manifest path, and optionally a console
  app id, nav label and settings schema, so the app appears in the console like the built-in
  apps.
- **Install**: verify, show the manifest, permissions and SBOM summary, ask the owner, unpack
  into the pod store, register the manifest, do not enable it.
- **Update**: a newer signed version of the same `pod_id` is offered like an app update; the
  previous version is kept.
- **Rollback**: return to the kept previous version if the new one fails its health check or
  the owner asks.
- **Remove**: stop, unregister, delete the pod's files; its SBOM entries leave the exposure
  calculation. Deleting the pod's data is a separate confirmed step.

## 8. Knowledge-graph pods

A knowledge-graph pod carries a graph as data, with a reference to the schema that describes
it. On a unit today, the knowledge graph means the local indexes (music index, spoken index,
catalog copy) kept on local storage, rebuildable by a library scan.

**Proposal, not an existing format.** The project has no published graph exchange format, so
this proposal does not pick one. `graph.payload.format` names the payload format and
`graph.schema_ref` points to its schema (a path inside the pod or a schema id). Candidate
payloads to decide between: a SQLite file matching the local index, JSON Lines of nodes and
edges, or RDF (Turtle or JSON-LD). Whatever is chosen, the payload files are listed in the
manifest like any other file.

**Maintenance.** `graph.maintenance` says how the graph is kept current:

- `mode`: `snapshot` (replaced whole by a newer pod version), `rebuildable` (an index the
  base can rebuild from its sources) or `incremental` (updated by recorded changes);
- `sources`: where the graph's data comes from;
- `updated`: when the payload was last produced.

The installed graph is copied to local storage for use; the pod itself stays the signed
source it can be restored from.

## 9. Compatibility

- **Existing v0.4 media pods stay readable without signatures.** They have no `_envelope/`,
  so they are read exactly as today and reported as unsigned.
- `pod.yaml` and `item.yaml` are not changed, so v0.4 validators keep accepting them.
- Adding `_envelope/` to a v0.4 media pod does not change how the current reader treats it,
  because it skips `_` folders. `item.yaml` file hashes still cover the film files.
- The optional v0.4 `manifest.tsv` stays as it is. Where both exist, `manifest.tsv` keeps its
  current meaning (cold-storage export or verification pass) and `_envelope/manifest.json` is
  the signed integrity record. Whether they should be merged is an open question.
- v0.3.1 pods are unaffected; they can receive an envelope the same way if wanted.

## 10. Open questions

1. Sidecar `_envelope/` folder, or a new media schema version (v0.5) that allows envelope
   fields inside `pod.yaml`?
2. Should pods be signed with the release key, or with a separate pod-signing key, so that a
   media or app publisher key can be trusted without trusting it for platform updates?
3. Must app and knowledge-graph pods be signed before they can be installed, while media pods
   may stay unsigned?
4. Where do installed pods live on a unit (the data partition, an attached drive), and does
   the pod store keep previous versions for rollback?
5. Which knowledge-graph payload format should be the default?
6. Should the envelope be JSON, as proposed, or YAML to match `pod.yaml`?
7. Should `manifest.tsv` and `_envelope/manifest.json` be unified?
8. Should third-party pods be allowed at all in the first version, or only pods built and
   signed by the project, as the app manager plans for its first catalogue?
