# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""The Security assurance topic page."""
from __future__ import annotations

from pathlib import Path

from common import doc_description, doc_title, esc, line_chart, pc

TITLES = {
    "rust_share": ("Memory-safe first-party code", "Share of first-party lines that are Rust rather than shell, Python, JavaScript or C/C++."),
    "unsafe_hygiene": ("Unsafe hygiene", "Share of Rust unsafe sites that carry a SAFETY comment. Count and density are shown too."),
    "dep_advisories": ("Dependencies without advisories", "Share of locked third-party crates with no open advisory, no yanked release and no ignored advisory (cargo-deny)."),
    "dep_vetted": ("Dependencies vetted", "Share of locked crates covered by a cargo-vet audit. Not set up yet, so 0."),
    "sandboxed_surface": ("Sandboxed attack surface", "Share of network-facing or media-parsing components that run under a hardened, non-root unit."),
    "requirement_evidence": ("Requirements with evidence", "Share of security requirements or claims whose status is met (partial counts half)."),
    "signing": ("Commit and release signing", "GitHub-verified commits on main and signed release assets."),
    "process_controls": ("Branch protection and CI", "Branch rules on main, CI gates, pinned actions, least-privilege workflows, and the latest CI result."),
}

GOALS = [
    ("Hostile LAN and Wi-Fi", "An active attacker on the home LAN, shared Ethernet or Wi-Fi cannot read or take the console, impersonate a unit, or move its clock.", "H1, H2, H5, H6", "Requirements N1 to N13 (PR #26)"),
    ("Internet fetches", "Every fetch is inventoried, approved by the owner, authenticated by signature or TLS, and off in offline mode.", "H4", "Fetch inventory (PR #26), NETWORK.md"),
    ("Adversarial libraries", "Untrusted media and third-party code cannot reach root: decoders run in a sandbox and dependencies are audited.", "H3, H8", "Metrics: sandboxed surface, advisories, vetted"),
    ("AI as an adversary", "Our own and other people's AI agents get task-scoped access, no standing release or merge rights, and never anchor trust.", "H7", "Supply chain and AI (PR #26), identity design (PR #29)"),
    ("Protocol, signature and attestation clarity", "Identities, signatures and attestations are specified well enough for a third party to interoperate. Planned: no console profile is accepted yet.", "H2", "Identity and access design (PR #29, draft)"),
    ("Tamper resilience", "Later phase: secure boot, sealed keys, encrypted data, port lockdown. Planned, not started.", "-", "Tamper resilience (PR #26, roadmap only)"),
]

LOOP = [
    ("Threat model", "Assets, trust boundaries and adversaries per configuration C0 to C4.", "threat-model.md"),
    ("Requirement IDs", "Numbered, testable requirements (N, A, U, P, D, F, G, R) with a target level per configuration.", "requirements.md"),
    ("Controls", "Each control is a repeatable Rust routine in the repository (a typed setting, a subcommand, a unit test or a build check), never a one-off shell change.", "hardening-plan.md"),
    ("Evidence", "A test, a CI check, a recorded measurement or an SBOM scan. Status is met only when the repository shows it.", "docs/assurance/*.md, sbom/"),
    ("Metrics", "This page: computed from the tree and the GitHub API on every push to main, with a dated snapshot per run.", "site/metrics.py"),
    ("Review", "Proposed cadence, owner to confirm: the gap table is updated in the same pull request that changes a gap; metrics rebuild weekly even without pushes; a monthly review of weights, gaps and the ignored advisory; the threat model is revisited whenever a listener, a fetch or a media parser is added.", "this page"),
]

STATUS_ORDER = {"closed": 0, "partly closed": 1, "in progress": 2, "design draft": 3, "planned": 4}


def comp_value(k, c, info):
    d = c["detail"]
    if k == "rust_share":
        return f"{d['loc'].get('Rust', 0):,} of {d['total']:,} lines are Rust; shell {d['loc'].get('Shell', 0):,}, Python {d['loc'].get('Python', 0):,}, JavaScript {d['loc'].get('JavaScript', 0):,}, C/C++ {d['c_cpp_first_party_lines']:,}"
    if k == "unsafe_hygiene":
        return f"{d['unsafe_sites']} unsafe sites ({d['per_1000_rust_lines']} per 1000 Rust lines); {d['with_safety_comment']} have a SAFETY comment; {d['crates_forbidding_unsafe']} crates forbid unsafe"
    if k == "dep_advisories":
        if not d["cargo_deny_measured"]:
            return "cargo-deny output was not supplied to this run"
        return f"{d['third_party_packages']} third-party packages; {d['open_advisories']} open advisories, {len(d['yanked'])} yanked, {len(d['ignored_advisories'])} ignored"
    if k == "dep_vetted":
        return f"cargo-vet configured: {'yes' if d['cargo_vet_configured'] else 'no'}; 0 of {d['third_party_packages']} audited"
    if k == "sandboxed_surface":
        return f"{d['sandboxed']} of {d['components']} components sandboxed"
    if k == "requirement_evidence":
        return f"{d['met']} met, {d['partial']} partial, {d['planned']} planned of {d['total']} ({'requirements' if d['kind'] == 'requirements' else 'assurance claims'})"
    if k == "signing":
        cv = f"{d['commits_verified']} of {d['commits_checked']} recent commits verified" if d["commits_checked"] else "commits not measured"
        rl = f"{d['releases_signed']} of {d['releases']} releases carry a signature asset" if d["releases"] is not None else "releases not measured"
        return cv + "; " + rl
    if k == "process_controls":
        extra = f" ({d['unmeasured']} not measurable)" if d["unmeasured"] else ""
        return f"{d['passed']} of {d['total']} checks pass{extra}"
    return ""


def render(ctx):
    snap, points, gaps, repo = ctx["snap"], ctx["points"], ctx["gaps"], ctx["repo"]
    comps, comp, info = snap["components"], snap["composite"], snap["info"]
    h = []
    h.append("<h1>Security assurance</h1>")
    h.append(
        "<p class='lead'>How secure Trillium Base is, what we are doing about it, and how we know. "
        "Status comes from the repository and its pull requests; anything not yet merged is labelled planned, draft or in progress.</p>"
    )
    h.append(f"<p class='meta'>Snapshot of <code>{esc(snap['commit'])}</code> at {esc(snap['generated_at'])} (UTC). Gap statuses last reviewed {esc(gaps['reviewed'])}. Data: <a href='../../data/metrics.json'>metrics.json</a>, <a href='../../data/history.json'>history.json</a>.</p>")

    h.append("<nav class='toc'><a href='#goals'>Goals</a><a href='#trust'>Code trust</a><a href='#gaps'>Gaps H1 to H8</a><a href='#process'>Process</a><a href='#trend'>Trend</a><a href='#docs'>Documents</a><a href='#limits'>Open items and limits</a></nav>")

    # Goals
    h.append("<h2 id='goals'>Goals</h2><p>Target (owner, December 2026): a highly secure, deployable system that works on a hostile network, with several deployment configurations and tamper resilience later.</p>")
    h.append("<table><thead><tr><th>Target</th><th>What it means</th><th>Gaps</th><th>Where it is tracked</th></tr></thead><tbody>")
    for t, what, g, where in GOALS:
        h.append(f"<tr><td><b>{esc(t)}</b></td><td>{esc(what)}</td><td>{esc(g)}</td><td>{esc(where)}</td></tr>")
    h.append("</tbody></table>")

    # Code trust
    score = comp["score"]
    h.append("<h2 id='trust'>Code trust</h2>")
    h.append(f"<div class='hero'><div class='big'>{score * 100:.1f}%</div><div><b>Composite code trust</b> (heuristic)<br>{esc(comp['formula'])}.<br>"
             f"{'Unmeasured in this run: ' + esc(', '.join(comp['unmeasured'])) + '.' if comp['unmeasured'] else 'All eight components were measured in this run.'}</div></div>")
    h.append("<p class='note'><b>Read this number carefully.</b> It is a heuristic for tracking direction, not a security guarantee, and not a count of vulnerabilities. "
             "The weights are a judgement made visible below; changing them takes a reviewed pull request and shows in the history. A component can improve without the system being safer (and the reverse), "
             "so read the components, not just the total. Third-party C code that ships in the image (Debian packages such as ffmpeg) is not first-party code; it is represented through the sandboxed-surface component and the SBOM scans, not through the Rust share.</p>")
    h.append("<table><thead><tr><th>Component</th><th>Measured today</th><th>Score</th><th>Weight</th><th>Points</th></tr></thead><tbody>")
    for k, c in comps.items():
        title, what = TITLES[k]
        pts = (c["score"] or 0) * c["weight"]
        h.append(f"<tr><td><b>{esc(title)}</b><br><span class='small'>{esc(what)}</span></td><td>{esc(comp_value(k, c, info))}</td><td class='num'>{pc(c['score'])}</td><td class='num'>{c['weight']}</td><td class='num'>{pts:.1f}</td></tr>")
    h.append(f"</tbody><tfoot><tr><td colspan='3'><b>Composite</b></td><td class='num'>100</td><td class='num'><b>{score * 100:.1f}</b></td></tr></tfoot></table>")

    h.append("<h3>Formulas</h3><dl class='formulas'>")
    for k, c in comps.items():
        h.append(f"<dt>{esc(TITLES[k][0])} <span class='small'>(weight {c['weight']})</span></dt><dd>{esc(c['formula'])}</dd>")
    h.append("</dl>")

    surf = comps["sandboxed_surface"]["detail"]["items"]
    h.append("<details><summary>Sandboxed attack surface, component by component</summary><table><thead><tr><th>Component</th><th>Sandboxed</th><th>Why</th></tr></thead><tbody>")
    inv = {s["id"]: s for s in info["attack_surface"]}
    for s in surf:
        h.append(f"<tr><td>{esc(s['name'])}<br><span class='small'>{esc(inv[s['id']]['why'])}</span></td><td>{'yes' if s['sandboxed'] else 'no'}</td><td>{esc(s['reason'])}</td></tr>")
    h.append("</tbody></table></details>")
    pc_ = comps["process_controls"]["detail"]["checks"]
    h.append("<details><summary>Branch protection and CI checks</summary><table><thead><tr><th>Check</th><th>Result</th><th>Detail</th></tr></thead><tbody>")
    for c in pc_:
        res = "not measurable" if c["pass"] is None else ("pass" if c["pass"] else "fail")
        h.append(f"<tr><td>{esc(c['label'])}</td><td>{res}</td><td>{esc(c['detail'])}</td></tr>")
    h.append("</tbody></table></details>")
    sg = comps["signing"]["detail"]
    h.append("<details><summary>Release signing</summary><table><thead><tr><th>Release</th><th>Signature assets</th></tr></thead><tbody>")
    for r in sg["release_detail"]:
        h.append(f"<tr><td>{esc(str(r['tag']))}</td><td>{esc(', '.join(r['signature_assets']) or 'none (checksum only, if any)')}</td></tr>")
    h.append("</tbody></table></details>")
    sites = info["code"]["unsafe_site_list"]
    h.append(f"<details><summary>Unsafe sites ({len(sites)})</summary><p class='small'>{esc(', '.join(sites)) or 'none'}</p></details>")
    t = info["tests"]
    h.append(f"<p><b>Tests.</b> {t['static_test_functions']} test functions counted in the source ({t['ignored']} marked ignored). This is a static count of <code>#[test]</code>-style attributes; the number CI executes can differ (macros, parameterised tests). Coverage: {esc(t['coverage_note'])}.</p>")

    # Gaps
    h.append("<h2 id='gaps'>Gaps H1 to H8</h2>")
    h.append(f"<p>Defined in the hostile-network assurance review ({repo.pr_chip(26)}). {esc(gaps['rule'])}</p>")
    rows = sorted(gaps["gaps"], key=lambda g: g["id"])
    counts = {}
    for g in rows:
        counts[g["status"]] = counts.get(g["status"], 0) + 1
    h.append("<p class='small'>" + ", ".join(f"{n} {esc(s)}" for s, n in sorted(counts.items(), key=lambda kv: STATUS_ORDER[kv[0]])) + ".</p>")
    h.append("<table class='gaps'><thead><tr><th>Gap</th><th>Status</th><th>Owner documents</th><th>Pull requests</th><th>Next step</th></tr></thead><tbody>")
    for g in rows:
        docs = "<br>".join(repo.link_doc(d["path"], d["label"]) for d in g["docs"])
        chips = " ".join(repo.pr_chip(n) for n in g.get("prs", []))
        for b in g.get("branches", []):
            bi = info["branches"].get(b, {})
            if bi.get("pr"):
                chips += f" <a class='chip {esc(bi['pr']['state'])}' href='{esc(bi['pr']['url'])}'>#{bi['pr']['number']} {esc(bi['pr']['state'])}</a>"
            else:
                chips += f" <a class='chip branch' href='https://github.com/{esc(repo.slug)}/tree/{esc(b)}'>branch {esc(b)} @ {esc(bi.get('head') or '?')}, no PR yet</a>"
        h.append(
            f"<tr><td><b>{esc(g['id'])}</b> <span class='sev {esc(g['severity'].lower())}'>{esc(g['severity'])}</span><br>{esc(g['title'])}<br><span class='small'>{esc(g['detail'])}</span><br><span class='small'>Requirements: {esc(g['requirements'])}</span></td>"
            f"<td><span class='status s-{esc(g['status'].replace(' ', '-'))}'>{esc(g['status'])}</span></td><td class='small'>{docs}</td><td class='chips'>{chips}</td><td class='small'>{esc(g['next'])}</td></tr>"
        )
    h.append("</tbody></table>")

    # Process
    h.append("<h2 id='process'>Continuous improvement loop</h2><ol class='loop'>")
    for name, what, where in LOOP:
        h.append(f"<li><b>{esc(name)}.</b> {esc(what)} <span class='small'>Where: {esc(where)}</span></li>")
    h.append("</ol>")
    h.append("<p>To change a status: change the control in a pull request, add or update the test or check that fails when the control is removed, update <code>site/data/gaps.json</code> in the same pull request, and let the next build confirm it. "
             "Requirement and claim statuses live in the assurance documents; the evidence metric reads them, so editing a status without evidence is visible in review.</p>")

    # Trend
    h.append("<h2 id='trend'>Trend</h2>")
    if len(points) >= 2:
        h.append(line_chart(points))
    else:
        h.append("<p class='note'>One snapshot so far. The trend chart appears after the second. Each run on main stores a dated snapshot in <code>data/history.json</code>, which the next run reads from the published site and extends.</p>")
    h.append("<table><thead><tr><th>Date (UTC)</th><th>Commit</th><th>Composite</th>" + "".join(f"<th>{esc(TITLES[k][0])}</th>" for k in comps) + "</tr></thead><tbody>")
    for p in reversed(points[-12:]):
        cells = "".join(f"<td class='num'>{'-' if p['components'].get(k) is None else str(p['components'][k]) + '%'}</td>" for k in comps)
        h.append(f"<tr><td>{esc(p['date'])}</td><td><code>{esc(p['commit'])}</code></td><td class='num'><b>{p['composite']}%</b></td>{cells}</tr>")
    h.append("</tbody></table>")

    # Documents
    h.append("<h2 id='docs'>Audit and assurance documents</h2>")
    root = ctx["root"]
    for grp in ctx["library"]["groups"]:
        files = []
        for pat in grp.get("glob", []):
            files += sorted(f for f in ctx["tracked"] if Path(f).match(pat))
        files += [f for f in grp.get("files", []) if f in set(ctx["tracked"])]
        if not files:
            continue
        h.append(f"<h3>{esc(grp['title'])}</h3><ul class='docs'>")
        for f in files:
            text = (root / f).read_text(encoding="utf-8", errors="replace") if f.endswith(".md") else ""
            title = doc_title(text, f) if text else f
            desc = doc_description(text)
            h.append(f"<li>{repo.link_doc(f, title)} <span class='small'><code>{esc(f)}</code>{' · ' + esc(desc) if desc else ''}</span></li>")
        h.append("</ul>")
    if ctx["pending"]:
        h.append("<h3>In open pull requests (not on main yet)</h3><ul class='docs'>")
        for d in ctx["pending"]:
            h.append(f"<li>{repo.link_doc(d['path'], d['title'])} <span class='small'>{esc(d['what'])}</span></li>")
        h.append("</ul>")

    # Limits
    h.append("<h2 id='limits'>Open items and what is not measured</h2><ul>")
    dd = comps["dep_advisories"]["detail"]
    for a in dd["ignored_advisories"]:
        h.append(f"<li>Ignored advisory <code>{esc(a['id'])}</code>: {esc(a['reason'])}. It is counted against the advisory score.</li>")
    if dd["yanked"]:
        h.append(f"<li>Yanked crates in <code>Cargo.lock</code>: {esc(', '.join(dd['yanked']))}.</li>")
    sg_ = comps["signing"]["detail"]
    if sg_["commits_checked"]:
        h.append(f"<li>{sg_['commits_checked'] - sg_['commits_verified']} of the last {sg_['commits_checked']} commits on main are not GitHub-verified.</li>")
    h.append("<li>Dependency vetting (cargo-vet) is not set up, so that component is 0.</li>")
    h.append("<li>The decoder chain (MPD with about 20 C decoder plugins including ffmpeg) runs unsandboxed today; the count of plugins comes from the hardening plan (measured on the lab unit), not from this repository.</li>")
    if comps["requirement_evidence"]["detail"]["kind"] == "claims":
        h.append("<li>The evidence component currently reads the 24 assurance claims scored for a trusted LAN. When the hostile-network review (PR #26) merges it will read its 66 requirements, scored against a hostile network. Expect a step change in that component and in the composite on that day; the history will show it, and it reflects a stricter baseline, not a regression.</li>")
    h.append("<li>Test coverage is not measured. The test count is static.</li>")
    h.append("<li>The Debian packages in the image are scanned by the SBOM tooling (see <code>sbom/</code>), not by this page; those scans are dated and are not part of the composite.</li>")
    h.append("<li>The sandbox check reads unit files in the repository. It cannot see how a unit is installed on a particular unit of hardware.</li>")
    h.append("</ul>")
    return "\n".join(h)
