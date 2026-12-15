# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#!/usr/bin/env python3
"""Build the topic site into an output directory (default _site).

    python3 site/build.py --out _site [--deny-json deny.json] [--history-url URL]

Steps: compute metrics (metrics.py), append a snapshot to the history, render the topic
index and every live topic. Standard library only.
"""
from __future__ import annotations

import argparse
import importlib
import json
import os
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import metrics  # noqa: E402
from common import Repo, esc, layout  # noqa: E402


def validate_gaps(gaps, prs):
    labels = set(gaps["status_labels"])
    for g in gaps["gaps"]:
        if g["status"] not in labels:
            raise SystemExit(f"{g['id']}: unknown status {g['status']!r}")
        if g["status"] == "closed" and prs and not any(prs.get(str(n), {}).get("state") == "merged" for n in g.get("prs", [])):
            raise SystemExit(f"{g['id']} is marked closed but none of its pull requests is merged")


def build(args):
    root = Path(args.root)
    out = Path(args.out)
    if out.exists():
        shutil.rmtree(out)
    (out / "data").mkdir(parents=True)
    shutil.copytree(HERE / "static", out / "static")
    (out / ".nojekyll").write_text("")

    snap = metrics.compute(root, args.repo, args.deny_json)
    owner, name = args.repo.split("/")
    url = args.history_url or f"https://{owner}.github.io/{name}/data/history.json"
    seed = str(HERE / "data/history.seed.json")
    points = metrics.add_point(metrics.load_history([url, seed]), snap)
    (out / "data/metrics.json").write_text(json.dumps(snap, indent=2) + "\n")
    (out / "data/history.json").write_text(json.dumps({"schema": metrics.SCHEMA, "points": points}, indent=2) + "\n")

    data = HERE / "data"
    gaps = json.loads((data / "gaps.json").read_text())
    pending = json.loads((data / "pending-docs.json").read_text())["docs"]
    library = json.loads((data / "library.json").read_text())
    topics = json.loads((data / "topics.json").read_text())["topics"]
    tracked = metrics.git_files(root)
    pending = [d for d in pending if d["path"] not in set(tracked)]
    validate_gaps(gaps, snap["info"]["prs"])
    repo = Repo(root, args.repo, tracked, pending, snap["info"]["prs"])
    ctx = {"snap": snap, "points": points, "gaps": gaps, "pending": pending, "library": library, "repo": repo, "root": root, "tracked": tracked}

    cards = []
    for t in topics:
        if t["status"] == "live":
            mod = importlib.import_module("topics." + t["module"])
            page_dir = out / "topics" / t["slug"]
            page_dir.mkdir(parents=True)
            body = mod.render(ctx)
            (page_dir / "index.html").write_text(layout(t["title"], body, "../../"))
            cards.append(f'<a class="card live" href="topics/{esc(t["slug"])}/index.html"><h3>{esc(t["title"])}</h3><p>{esc(t["summary"])}</p><span class="tag ok">live</span></a>')
        else:
            cards.append(f'<div class="card planned"><h3>{esc(t["title"])}</h3><p>{esc(t["summary"])}</p><span class="tag pend">planned</span></div>')
    index = (
        "<h1>Trillium Base topics</h1>"
        "<p class='lead'>One page per topic, each with goals, current status, metrics computed from the repository, and links to the documents behind it. "
        "Pages are rebuilt from <code>main</code> on every push.</p>"
        f"<div class='cards'>{''.join(cards)}</div>"
        "<h2>Adding a topic</h2><p>Add an entry to <code>site/data/topics.json</code> and a module <code>site/topics/&lt;module&gt;.py</code> with a <code>render(ctx)</code> function. "
        "See <a href='https://github.com/" + esc(args.repo) + "/blob/main/site/README.md'>site/README.md</a>.</p>"
    )
    (out / "index.html").write_text(layout("Topics", index, ""))
    print(f"built {out} (composite {snap['composite']['score'] * 100:.1f}%, {len(points)} history point(s))")
    return snap


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(HERE.parent))
    ap.add_argument("--out", default="_site")
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY", metrics.DEFAULT_REPO))
    ap.add_argument("--deny-json", default=None)
    ap.add_argument("--history-url", default=None)
    build(ap.parse_args())


if __name__ == "__main__":
    main()
