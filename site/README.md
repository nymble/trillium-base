<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Topic site (GitHub Pages)

A small static site: a topic index and one page per topic. The first topic is
**Security assurance**. Python standard library only (3.9+); no Node toolchain, no packages.

```
python3 site/build.py --out _site          # needs git; uses gh for GitHub API data when available
python3 -m unittest discover -s site/tests # generator tests
```

`_site/` is build output and is not committed. Open `_site/index.html`.

## Layout

| Path | What |
| --- | --- |
| `build.py` | Orchestrates: metrics, history, topic index, topic pages |
| `metrics.py` | Every number on the Security assurance page, computed from the tree and the GitHub API |
| `common.py` | Layout, links to documents (main, or the open pull request that holds them), SVG chart |
| `topics/<module>.py` | One module per live topic; `render(ctx)` returns the page body |
| `data/topics.json` | The topic index (live or planned) |
| `data/gaps.json` | Gap table H1 to H8: status, owner documents, pull requests, next step. Hand-maintained, reviewed in pull requests |
| `data/attack-surface.json` | Components counted by the sandboxed-surface metric |
| `data/pending-docs.json` | Documents that exist only in open pull requests; each drops off the list when its file reaches main |
| `data/library.json` | Which documents the page lists |
| `data/history.seed.json` | First snapshot, used only until a published `history.json` exists |

## Metrics

See the page for formulas. In short: Rust share of first-party code, unsafe hygiene, dependencies
without advisories (cargo-deny), dependencies vetted (cargo-vet, not set up so 0), sandboxed attack
surface (unit files), requirements with evidence (assurance tables), commit and release signing,
branch protection and CI. The composite uses the weights in `metrics.py` (`WEIGHTS`), prints
its formula, and is a heuristic. A component that cannot be measured is reported as such and counts as 0.

History: each run on main appends a dated snapshot to `data/history.json` in the published
site. The next run downloads the previous `history.json` from the live site and extends it, so
no commit to the protected branch is needed. If the site has never been published, the seed file is used.

## Publishing

`.github/workflows/pages.yml` builds on every push to main, weekly, and on pull requests that touch
`site/` (build and test only, no deploy). Deploy runs from main only, with actions pinned by commit SHA and
`pages: write` and `id-token: write` only on the deploy job.
One repository setting is required once: **Settings, Pages, Build and deployment, Source: GitHub Actions**.

## Adding a topic

1. Add an entry to `data/topics.json` (`status: live` and a `module` name when the page exists).
2. Add `topics/<module>.py` with `render(ctx)`; `ctx` holds the metrics snapshot, history, gap data, pending documents and a `Repo` link helper.
3. Add tests under `tests/` for any new parsing.

## Rules for this site

Status statements must come from the repository or its pull requests; plans are labelled planned.
No personal names except the existing copyright line.
