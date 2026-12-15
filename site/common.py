# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""Shared helpers for the site generator: escaping, layout, links, charts."""
from __future__ import annotations

import html
import re
from pathlib import Path

esc = html.escape


def pc(x, digits=1):
    return "not measured" if x is None else f"{x * 100:.{digits}f}%"


def layout(title: str, body: str, base: str, nav: str = "") -> str:
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(title)} · Trillium Base</title>
<link rel="stylesheet" href="{base}static/style.css">
</head>
<body>
<header class="top"><div class="wrap">
<a class="brand" href="{base}index.html">Trillium Base <span>topics</span></a>
<nav><a href="{base}index.html">All topics</a><a href="{base}topics/security-assurance/index.html">Security assurance</a><a href="https://github.com/nymble/trillium-base">Repository</a></nav>
</div></header>
<main class="wrap">
{body}
</main>
<footer class="wrap foot">Generated from the repository by <code>site/build.py</code>. Copyright (C) 2026 Paul Lambert. Licence: GPL-3.0-or-later OR LicenseRef-Commercial.</footer>
</body>
</html>
"""


class Repo:
    """Where files live: in the checked-out tree (main) or only in an open pull request."""

    def __init__(self, root: Path, slug: str, tracked, pending, prs):
        self.root, self.slug, self.tracked = root, slug, set(tracked)
        self.pending = {d["path"]: d for d in pending}
        self.prs = prs

    def blob(self, path, ref="main"):
        return f"https://github.com/{self.slug}/blob/{ref}/{path}"

    def pr_url(self, n):
        return f"https://github.com/{self.slug}/pull/{n}"

    def link_doc(self, path, label=None):
        label = label or path
        if path in self.tracked:
            return f'<a href="{esc(self.blob(path))}">{esc(label)}</a>'
        p = self.pending.get(path)
        if p:
            where = f"PR #{p['pr']}" if p.get("pr") else f"branch {p['ref']}"
            return f'<a href="{esc(self.blob(path, p["ref"]))}">{esc(label)}</a> <span class="tag pend">{esc(where)}, not on main</span>'
        return f'{esc(label)} <span class="tag pend">not found</span>'

    def pr_chip(self, n):
        info = self.prs.get(str(n))
        state = info["state"] if info else "unknown"
        return f'<a class="chip {esc(state)}" href="{esc(self.pr_url(n))}" title="{esc((info or {}).get("title", ""))}">#{n} {esc(state)}</a>'


def doc_title(text: str, fallback: str) -> str:
    for line in text.splitlines():
        if line.startswith("# "):
            return line[2:].strip()
    return fallback


def doc_description(text: str) -> str:
    m = re.search(r"^description:\s*(.+)$", text, re.M)
    return m.group(1).strip() if m else ""


def line_chart(points, key="composite", width=640, height=220):
    """Inline SVG of one series (0 to 100) over the snapshots."""
    pad_l, pad_r, pad_t, pad_b = 36, 12, 12, 28
    w, h = width - pad_l - pad_r, height - pad_t - pad_b
    n = len(points)
    xs = [pad_l + (w * i / (n - 1) if n > 1 else 0) for i in range(n)]
    ys = [pad_t + h * (1 - (p[key] / 100.0)) for p in points]
    grid = "".join(f'<line x1="{pad_l}" x2="{width - pad_r}" y1="{pad_t + h * (1 - g / 100)}" y2="{pad_t + h * (1 - g / 100)}" class="grid"/><text x="{pad_l - 6}" y="{pad_t + h * (1 - g / 100) + 4}" text-anchor="end" class="axis">{g}</text>' for g in (0, 25, 50, 75, 100))
    path = " ".join(f"{x:.1f},{y:.1f}" for x, y in zip(xs, ys))
    dots = "".join(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="3.5" class="dot"><title>{esc(p["date"])} {p[key]}%</title></circle>' for x, y, p in zip(xs, ys, points))
    labels = f'<text x="{xs[0]:.1f}" y="{height - 8}" class="axis">{esc(points[0]["date"])}</text><text x="{xs[-1]:.1f}" y="{height - 8}" text-anchor="end" class="axis">{esc(points[-1]["date"])}</text>'
    return f'<svg viewBox="0 0 {width} {height}" role="img" aria-label="Code trust over time" class="chart">{grid}<polyline points="{path}" class="line"/>{dots}{labels}</svg>'
