<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Pods console (read-only, lean pod schema v0.4 and v0.3.1)

The Pods console app shows curated pods of films, books and spoken word. It only reads: it
never fills, evicts, downloads or changes a pod, a record or the copy ledger. It builds on the
read-only pods module in `tbase-music` (the parser, copy ledger and library rules).

## Where it is

- **Console:** a *Pods* entry in the nav, after Spoken. It is a console app like Spoken
  (`etc/trillium/apps.d/pods.toml`, `web/apps/pods/`), so it can be turned off in
  Settings > Apps; while it is off its API answers 404. `index.html` and the base views are
  unchanged.
- **API** (read-only, behind the console token):
  - `GET /api/v1/pods` lists every pod under the pods root, active pods and cold-only pods
    (`Media/Pods/_meta/<pod_id>/`). A missing `Pods/` folder or an offline share answers
    `200` with `status: "missing"` and an empty list.
  - `GET /api/v1/pods/{id}` gives one pod by its slug `id` or its `pod_id`: components
    with `state`, `held`, archive.org status, effective `keep`, narrative, topics and fill
    plan; sections; holdings with cold-drive details; the copy ledger entries for the pod; a
    summary of the `_pod` tables. An unknown pod answers 404.
  - Both take `?today=YYYY-MM-DD` to evaluate the 90-day and 365-day windows on another date
    (default: today, UTC). Other values answer 400. Writes (POST, PUT, DELETE) answer 405.
- **Where the pods are**, in order (unit-local, read only):
  1. `~/.config/trillium-base/pods.toml` with `root = "<Media>/Pods"` and optional
     `catalog` (default `<Media>/_meta/catalog`);
  2. the Spoken library roots (`spoken/libraries.toml`): `<root>/Pods` and
     `<root>/_meta/catalog`;
  3. `/mnt/net/<share>/Pods`, then `/srv/library/Pods`.

  The first root that is a folder is used; if none is, the list reports the first candidate as
  missing.

## Pod schema v0.4 (lean layout)

The page also reads the lean v0.4 layout. v0.3.1 pods under `Media/Pods/` are still read as
before.

- **Layout.** Video pods live under `Movies/`, and `Movies/` can itself be the top-level video
  pod (`Movies/pod.yaml`). A video pod under it may hold nested pods (`items[].type: pod`).
  Mixed-media pods sit beside `Movies/` at the archive base. A pod folder holds `pod.yaml`,
  `cover.jpg`, an optional `manifest.tsv`, and its film folders directly inside it. A film
  folder holds `item.yaml`, `thumb.jpg` or `poster.jpg`, the video and subtitles, and `extras/`
  only when there are extras. The schemas live once at the archive root `_schemas/`.
- **Display fields** are read as already computed in `pod.yaml` and `item.yaml`: title, year,
  `runtime_min`, `summary`, display `image`, `director`, `cast`, `version`, `extras`, video and
  subtitles, and the item `type`. Nothing is looked up or derived from media files.
- **Dropped files** from v0.3.1 (`probe.tsv`, `origin.tsv`, `files.tsv`, `fileinfo.tsv`,
  `wikidata.json`, `_pod/`) are not parsed. If some are still present they are ignored and
  listed in the *Pod folder* card.
- **`movie.nfo`** is an allowed Jellyfin sidecar. It is never parsed and never an error; the
  *Pod folder* card counts the sidecars found.
- **Root.** The root may be the archive base (`Media`), `Movies/`, or `Media/Pods`. From the
  Spoken library roots and network shares, a root that holds `Movies/` or a `pod.yaml` is used
  as the archive base; otherwise `<root>/Pods`.
- **Images.** `GET /api/v1/pods/{id}/image/{path}` serves a display image read-only. The path
  must be one the pod names (its cover or an item image), stay inside the pod folder after
  symlinks are resolved, and be a JPEG, PNG or WebP file; anything else answers 404. Writes
  answer 405, and the route answers 404 while the Pods app is off.
- **API additions.** Pod summaries carry `schema_version`, `parent` and `nested_pods`.
  Components of v0.4 pods carry `display` (item type, runtime, summary, image and image kind,
  director, cast, genres, version, video and whether it is present, subtitles, extras, file
  count and bytes, and for a nested pod its `nested_pod_id`). A v0.4 pod detail carries
  `folder` (cover and manifest present, `movie.nfo` sidecars, dropped files present, extras
  folders, named paths that are missing).
- **Page.** The list shows each v0.4 pod's cover, its schema, its parent pod and how many
  nested pods it has. A pod page shows the cover and a link to the parent pod. A v0.4 pod with
  the `poster-wall` hint opens as a poster wall of display images, with nested pods as links
  to their own page and the item details below. The list layout shows each item's image,
  runtime, summary, director, cast, extras and video status. The layout chips work as before.
- **Holdings and backups.** The copy ledger, `holdings.tsv`, the archive.org 90-day re-check
  and the cold-drive 365-day verification cue work the same for v0.4 pods.

## What the page shows

- **Pod list:** title, kind, media types, component count, state counts, how many components
  are backed up by archive.org, pod `keep`, topics, and a *cold only* badge.
- **Pod page:** summary, topics, narrative, components, holdings, copy ledger and pod tables.
- **Components:** `state` (wanted, linked, partial, present, verified) and `held` (held
  locally, held on cold storage only, not held locally). A `linked` component gets
  *available from archive.org*; a reference gets a *reference* badge.
- **archive.org:** *Backed up (archive.org)* with the last re-check date, *Re-check due* (last
  re-check older than 90 days), *Copy changed* (published checksums no longer match) or *Not
  yet re-checked* (no `remote_check` recorded).
- **keep:** the effective `keep` (pinned, cache, none) with where it was decided. `none`
  with a counting archive.org copy is shown as *no local copy is normal*.
- **Cold storage:** holdings on cold libraries show the drive label, shelf location, last
  verification, *offline cold library (normal)* when the drive is away, and *verify drive X*
  when the last verification is older than 365 days. The holding's state is not changed.
- **Narrative:** each excerpt is labelled *narrative, not fact* and shows its attribution (and
  licence). The first entry is marked as the preferred source.
- **Layout:** the pod's `presentation.view` hint is followed. Pods with sections open in the
  sections layout (a section may name its own view); *Topics* groups components by topic.
  Unknown hints fall back to the list, with a note. The layout chips (As hinted, List,
  Sections, Topics) only change the display.
- **Fill plan preview:** per component, the files, sizes, default or optional selection, best
  quality, rights, sources and `fill_policy`. Display only.

## POD-SCHEMA §14, point by point

1. **New root and schema.** Reads `Media/Pods/*/pod.yaml` (`media-archive.pod/v0.3.1`) and
   component records under `films/ books/ spoken/ music/`. `Video/Collections/` is not read.
   The catalog `collections/pods/<id>.yaml` is not read yet; the pod export is the source.
2. **Mixed media.** Components dispatch on `record.schema`. Every component is shown as a
   card with its media type; nothing is played from this page.
3. **States, not only held.** `state` and `held` are both shown; `linked` shows
   *available from archive.org* and is not treated as missing or as an error.
4. **No fills from the console.** The fill plan is shown read-only. There is no fill, evict,
   download or record change in the API or the page.
5. **Copy ledger additions.** `remote_ref`, `verified_by` and `op_id` are read; unknown
   fields are rejected as the schema does. `archive-org` copies are reported as remote
   backup status and are not counted as local redundancy.
6. **Manifest format.** `_pod/manifest.tsv` is read by its `#` header; the manifest hash is
   checked over `original` lines only and shown as matching or not.
7. **Item schema additions.** `placement`, `remote`, `narrative`, `topics`,
   `extensions` and status `linked` are read; a linked spoken item without a spoken block
   is fine.
8. **Movie v0.3.** Film records are read as `movie`; film `remote` and fill plans come from
   the default version.
9. **Narrative display.** Excerpts are shown with attribution, labelled as narrative, first
   entry preferred.
10. **Topics.** Topics are shown with their labels; `local:` topics are marked; the Topics
    layout groups components by topic id. Search by topic is not added yet.
11. **Extensions.** Unknown `extensions.<ns>` blocks are kept and returned in the API; they
    never fail a read. The page does not render them yet.
12. **Self-describing pods.** The reader uses the built-in v0.3.1 rules; it does not read
    `_pod/schemas/` yet.

## MOVIE-SCHEMA §10, point by point

1. **Schema ids and depth.** Film records at `Media/Pods/<pod>/films/<film>/item.yaml` are
   read by the path in the component record, never by globbing; `_pod/` and `_meta/` are
   read by name. `Video/Movies/` and series are outside this page.
2. **Generic fields.** Title, year, `mediatype` and `kind` are read under their usual names.
3. **Versions.** The default version supplies the film's remote source and fill plan. The page
   does not play, pull, pin or evict.
4. **Copy ledger `version_id` and `pod_id`.** Read; ledger entries are matched to the pod by
   `pod_id` or by the record ids of its components.
5. **Version hash and manifest hash.** The pod manifest hash is checked (see §14 point 6).
   Version hashes of film copies are not checked on this page.
6. **Cold libraries.** A cold library that is offline is shown as *offline cold library
   (normal)* with its drive label and shelf location; it is never marked failed or stale.
7. **Backup rule.** A cold copy not verified within 365 days shows *verify drive X*; its state
   is unchanged.
8. **Display source.** Cold-only pods are read from `Media/Pods/_meta/<pod_id>/` and shown
   with a *cold only* badge. `Video/_meta/cards/` is not read.
9. **No live lookups.** Nothing is fetched from the internet. TMDb attribution and stale
   markers are not shown yet.
13. **Series.** Not part of the pods page; pods use sections instead.
14. **Folder names are not identity.** Pods and records are identified by `pod_id`, `id`
    and `item_id` from the yaml, not by folder names.
15. **Player neutrality.** `movie.nfo` is not read.
16. **Kinds.** Kinds are shown as written; unknown kinds are shown as they are.
17. **Annotations for video.** None are written or read.
18. **Ids.** Ids are taken from the yaml; none are computed.
19. **Link-only films.** A `linked` film shows *available from archive.org*; nothing is
    fetched.
20. **Narrative.** `narrative[0].excerpt` is shown with its attribution and labelled as
    narrative, not fact.

## Tested

- `tbase-music` v0.4 view tests (4): the sanitized v0.4 archive fixture (top-level `Movies`
  pod, the nested *Harbour Watch trilogy* with a `movie.nfo` sidecar and an `extras/` folder,
  and the mixed-media *Harbour Stories* pod): list with parent and nested pods, detail with
  display fields and folder notes, images served only when the pod names them (traversal,
  other files and unknown pods refused), and a cover symlink pointing outside the pod refused.
- `tbased` v0.4 API tests: list, detail, image serving and refusals over HTTP, and root
  discovery of an archive base with `Movies/`.
- `tbase-music` view tests (9): the five example pods laid out as on the share (Samurai,
  Classics of Strategy, Public-domain Noir, Three Colours trilogy, and the cold-only Toshirō
  Mifune pod under `_meta/`); a missing root gives an empty list; archive.org backed up,
  re-check due, copy changed and not yet re-checked; `keep: none` with a counting copy is
  normal and stops being normal when the re-check is overdue; cold holdings offline with drive
  label and shelf, and the verify cue after 365 days; sections, topics, references and an
  unknown presentation falling back to list.
- `tbased` API tests (4): HTTP requests to `/api/v1/pods` and `/api/v1/pods/{id}` for the
  example pods, a missing root or offline share, cold drives, archive.org states, 404 for an
  unknown pod, 400 for a bad `today`, 405 for POST, and root discovery from `pods.toml` and
  the Spoken libraries.
- In a browser against a local `tbased` with the example pods: the list, each pod page, the
  sections and topics layouts, and the verify cue with a later *As of* date. No console errors.
