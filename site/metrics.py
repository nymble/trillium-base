# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""Security Assurance metrics, computed from the checked-out tree and the GitHub API.

Nothing here is typed by hand. Every number comes from one of:
  * git ls-files and the files themselves (languages, unsafe, tests, units, workflows,
    assurance tables, deny.toml, Cargo.lock),
  * cargo-deny output (a JSON-lines file passed with --deny-json; produced by CI),
  * the GitHub API through the gh CLI (branch rules, commit signatures, releases, CI runs).

A value that cannot be measured is reported as null with a reason, never guessed. The
composite "code trust" score counts an unmeasured component as 0 and says so.

Standard library only (Python 3.9+).
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import re
import subprocess
import urllib.request
from pathlib import Path

SCHEMA = 1
DEFAULT_REPO = "nymble/trillium-base"

# Component id -> weight. Weights sum to 100. They are a judgement, shown on the page next
# to the formula, and change only through a reviewed pull request.
WEIGHTS = {
    "rust_share": 15,
    "unsafe_hygiene": 5,
    "dep_advisories": 15,
    "dep_vetted": 10,
    "sandboxed_surface": 20,
    "requirement_evidence": 15,
    "signing": 10,
    "process_controls": 10,
}

LANG_BY_EXT = {
    ".rs": "Rust",
    ".sh": "Shell",
    ".bash": "Shell",
    ".py": "Python",
    ".js": "JavaScript",
    ".mjs": "JavaScript",
    ".c": "C/C++",
    ".h": "C/C++",
    ".cc": "C/C++",
    ".cpp": "C/C++",
    ".hpp": "C/C++",
}
SIGNATURE_ASSET = re.compile(r"\.(minisig|sig|asc|pem)$|sigstore|intoto", re.I)


# ----------------------------------------------------------------------------------------
# helpers


def run(cmd, cwd=None, check=True):
    return subprocess.run(cmd, cwd=cwd, check=check, capture_output=True, text=True).stdout


def gh_json(path, repo_root=None):
    """GET a GitHub API path with the gh CLI. Returns parsed JSON or None on any failure."""
    try:
        out = subprocess.run(["gh", "api", path], capture_output=True, text=True, timeout=60, cwd=repo_root)
    except (OSError, subprocess.SubprocessError):
        return None
    if out.returncode != 0:
        return None
    try:
        return json.loads(out.stdout)
    except ValueError:
        return None


def git_files(root: Path):
    out = run(["git", "ls-files", "-z"], cwd=root)
    return [f for f in out.split("\0") if f]


def read_text(root: Path, rel: str) -> str:
    try:
        return (root / rel).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""


def blank_keep_newlines(s: str) -> str:
    return re.sub(r"[^\n]", " ", s)


def strip_rust(src: str) -> str:
    """Blank out comments, string and char literals but keep every newline, so line numbers
    and column positions of the code that remains are unchanged."""
    out = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        nx = src[i + 1] if i + 1 < n else ""
        if c == "/" and nx == "/":
            j = src.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i))
            i = j
        elif c == "/" and nx == "*":
            depth, j = 1, i + 2
            while j < n and depth:
                if src.startswith("/*", j):
                    depth += 1
                    j += 2
                elif src.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            out.append(blank_keep_newlines(src[i:j]))
            i = j
        elif c == "r" and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")) and re.match(r'r#*"', src[i : i + 12]):
            m = re.match(r'r(#*)"', src[i:])
            end = '"' + m.group(1)
            j = src.find(end, i + len(m.group(0)))
            j = n if j < 0 else j + len(end)
            out.append(blank_keep_newlines(src[i:j]))
            i = j
        elif c == '"':
            j = i + 1
            while j < n and src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            j = min(j + 1, n)
            out.append(blank_keep_newlines(src[i:j]))
            i = j
        elif c == "'":
            m = re.match(r"'(\\[^']*|[^\\'])'", src[i : i + 14])
            if m:
                out.append(" " * len(m.group(0)))
                i += len(m.group(0))
            else:  # a lifetime
                out.append(c)
                i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


def md_tables(text: str):
    """Yield (header_cells, rows) for each pipe table in a markdown text."""
    lines = text.splitlines()
    i = 0
    while i < len(lines):
        if lines[i].lstrip().startswith("|") and i + 1 < len(lines) and re.match(r"^\s*\|[\s:|-]+\|\s*$", lines[i + 1]):
            header = [c.strip() for c in lines[i].strip().strip("|").split("|")]
            rows = []
            j = i + 2
            while j < len(lines) and lines[j].lstrip().startswith("|"):
                rows.append([c.strip() for c in lines[j].strip().strip("|").split("|")])
                j += 1
            yield header, rows
            i = j
        else:
            i += 1


# ----------------------------------------------------------------------------------------
# component measurements


def has_safety_comment(lines, ln):
    """True when the unsafe site on line index ln has a SAFETY comment on its own line or in
    the comment/attribute block directly above it (a doc "# Safety" section also counts)."""
    if "SAFETY" in lines[ln]:
        return True
    i = ln - 1
    while i >= 0:
        t = lines[i].strip()
        if t.startswith(("//", "/*", "*", "#[")):
            if "SAFETY" in t or "# Safety" in t:
                return True
            i -= 1
        else:
            break
    return False


def measure_code(root: Path, files):
    """Lines of first-party code per language, unsafe sites, tests."""
    loc = {}
    unsafe_sites = []
    safety_commented = 0
    forbid_crates = 0
    rust_files = 0
    tests = 0
    ignored = 0
    for rel in files:
        p = root / rel
        if not p.is_file() or p.is_symlink():
            continue
        ext = p.suffix.lower()
        lang = LANG_BY_EXT.get(ext)
        if lang is None and ext == "":
            try:
                with p.open("rb") as fh:
                    head = fh.read(64).split(b"\n", 1)[0]
            except OSError:
                continue
            if head.startswith(b"#!"):
                h = head.decode("utf-8", "replace")
                if re.search(r"\b(ba|z|da)?sh\b", h):
                    lang = "Shell"
                elif "python" in h:
                    lang = "Python"
        if lang is None:
            continue
        text = read_text(root, rel)
        if lang == "Rust":
            rust_files += 1
            clean = strip_rust(text)
            lines = text.splitlines()
            n = sum(1 for l in clean.splitlines() if l.strip())
            for m in re.finditer(r"\bunsafe\b\s*(\{|fn\b|impl\b|trait\b|extern\b)", clean):
                ln = clean.count("\n", 0, m.start())
                ok = has_safety_comment(lines, ln)
                unsafe_sites.append({"file": rel, "line": ln + 1, "safety_comment": ok})
                safety_commented += 1 if ok else 0
            if re.search(r"#!\[\s*forbid\(\s*unsafe_code\s*\)\s*\]", clean) and rel.endswith(("lib.rs", "main.rs")):
                forbid_crates += 1
            tests += len(re.findall(r"#\[\s*(?:\w+::)*test\s*[\](]", clean))
            ignored += len(re.findall(r"#\[\s*ignore\b", clean))
        else:
            comment = "//" if lang in ("JavaScript", "C/C++") else "#"
            n = 0
            for l in text.splitlines():
                s = l.strip()
                if s and not s.startswith(comment):
                    n += 1
        loc[lang] = loc.get(lang, 0) + n
    return {
        "loc": loc,
        "unsafe_sites": unsafe_sites,
        "unsafe_with_safety_comment": safety_commented,
        "forbid_unsafe_crates": forbid_crates,
        "rust_files": rust_files,
        "test_functions": tests,
        "ignored_tests": ignored,
    }


def parse_deny(path):
    """Parse cargo-deny JSON lines. Returns (open_advisories, yanked_crates) or None."""
    open_adv, yanked = [], set()
    saw_summary = False
    for line in Path(path).read_text(encoding="utf-8", errors="replace").splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            d = json.loads(line)
        except ValueError:
            continue
        f = d.get("fields", {})
        if d.get("type") == "summary":
            saw_summary = True
        if d.get("type") != "diagnostic":
            continue
        code = f.get("code", "")
        labels = f.get("labels") or []
        span = (labels[0].get("span") if labels else "") or ""
        crate = " ".join(span.split()[:2])
        if code == "yanked":
            yanked.add(crate)
        elif f.get("severity") in ("error", "warning"):
            open_adv.append({"code": code, "crate": crate, "message": f.get("message", "")[:120]})
    return (open_adv, sorted(yanked)) if saw_summary else None


def measure_deps(root: Path, deny_json):
    lock = read_text(root, "rust/Cargo.lock")
    pkgs = re.findall(r"\[\[package\]\]\n(.*?)(?=\n\[\[package\]\]|\Z)", lock, re.S)
    third = 0
    for b in pkgs:
        if re.search(r'^name = "', b, re.M) and re.search(r'^source = "', b, re.M):
            third += 1
    deny_toml = read_text(root, "rust/deny.toml")
    adv_part = deny_toml.split("\n[licenses]")[0]
    code_lines = "\n".join(l for l in adv_part.splitlines() if not l.lstrip().startswith("#"))
    ignored = []
    for m in re.finditer(r'(RUSTSEC-\d{4}-\d{4})(?:"[^}\n]*reason\s*=\s*"([^"]*)")?', code_lines):
        ignored.append({"id": m.group(1), "reason": m.group(2) or ""})
    result = {
        "third_party_packages": third,
        "deny_config_present": bool(deny_toml),
        "ignored_advisories": ignored,
        "measured": False,
        "open_advisories": None,
        "yanked": None,
    }
    if deny_json and Path(deny_json).is_file():
        parsed = parse_deny(deny_json)
        if parsed is not None:
            result.update({"measured": True, "open_advisories": parsed[0], "yanked": parsed[1]})
    return result


def check_unit_text(text: str, rel: str, is_user_unit: bool):
    """Does a systemd unit sandbox its process? Returns (passed, facts)."""
    svc = text.split("[Service]", 1)[1] if "[Service]" in text else text
    kv = {}
    for l in svc.splitlines():
        l = l.strip()
        if l and not l.startswith("#") and "=" in l:
            k, v = l.split("=", 1)
            kv.setdefault(k.strip(), v.strip())
    nnp = kv.get("NoNewPrivileges", "").lower() in ("yes", "true", "1")
    protect = kv.get("ProtectSystem", "").lower() in ("strict", "full", "yes", "true")
    user = kv.get("User", "")
    unprivileged = is_user_unit or (user not in ("", "root"))
    extras = [k for k in ("PrivateTmp", "PrivateDevices", "RestrictAddressFamilies", "SystemCallFilter", "CapabilityBoundingSet", "MemoryDenyWriteExecute", "ProtectHome", "ProtectKernelModules", "RestrictNamespaces", "IPAddressDeny") if k in kv]
    facts = {"unit": rel, "no_new_privileges": nnp, "protect_system": protect, "unprivileged_account": unprivileged, "extra_directives": extras}
    return nnp and protect and unprivileged, facts


def rust_fn_body(text: str, name: str):
    m = re.search(r"fn " + re.escape(name) + r"\b.*?\n\}\n", text, re.S)
    return m.group(0) if m else None


def measure_surface(root: Path, files, inventory):
    """A component is sandboxed when every unit file for it passes, or when a unit that
    Rust code renders at install time (listed under 'rendered') passes."""
    items = []
    for comp in inventory["components"]:
        matches = []
        for pat in comp["units"]:
            matches += [f for f in files if Path(f).match(pat)]
        matches = sorted(set(matches))
        file_results = [check_unit_text(read_text(root, m), m, "/systemd/user/" in m) for m in matches]
        rendered_results = []
        for r in comp.get("rendered", []):
            body = rust_fn_body(read_text(root, r["file"]), r["fn"])
            if body:
                rendered_results.append(check_unit_text(body, r["file"] + "::" + r["fn"], False))
        ok_files = bool(file_results) and all(x[0] for x in file_results)
        ok_rendered = bool(rendered_results) and all(x[0] for x in rendered_results)
        ok = ok_files or ok_rendered
        if not file_results and not rendered_results:
            reason = "no unit file for it in the repository (started by the distribution package or by hand)"
        elif ok:
            reason = "unit sets NoNewPrivileges, ProtectSystem and a non-root account"
        else:
            reason = "unit lacks NoNewPrivileges and/or ProtectSystem, or runs as root"
        items.append({**comp, "sandboxed": ok, "reason": reason, "facts": [x[1] for x in file_results + rendered_results]})
    return items


def measure_requirements(root: Path):
    req = root / "docs/assurance/requirements.md"
    source = "docs/assurance/requirements.md" if req.is_file() else "docs/assurance/README.md"
    text = read_text(root, source)
    counts = {"met": 0, "partial": 0, "planned": 0}
    for header, rows in md_tables(text):
        col = None
        for want in ("Status", "Hostile"):
            if want in header:
                col = header.index(want)
                break
        if col is None or header[0] not in ("#", "ID"):
            continue
        for r in rows:
            if len(r) <= col:
                continue
            word = re.sub(r"[*_\x60]", "", r[col]).strip().lower().split(" ")[0]
            if word in counts:
                counts[word] += 1
    total = sum(counts.values())
    return {"source": source, "kind": "requirements" if source.endswith("requirements.md") else "claims", **counts, "total": total}


def measure_process(root: Path, files, repo):
    checks = []

    def add(cid, label, passed, detail=""):
        checks.append({"id": cid, "label": label, "pass": passed, "detail": detail})

    rules = gh_json(f"repos/{repo}/rules/branches/main", root)
    types = {r.get("type") for r in rules} if isinstance(rules, list) else None
    strict = None
    if isinstance(rules, list):
        for r in rules:
            if r.get("type") == "required_status_checks":
                strict = bool((r.get("parameters") or {}).get("strict_required_status_checks_policy"))
    for cid, label, t in (
        ("pr_required", "Changes to main need a pull request", "pull_request"),
        ("checks_required", "Required status checks on main", "required_status_checks"),
        ("no_force_push", "Force-push to main blocked", "non_fast_forward"),
        ("no_delete", "Deleting main blocked", "deletion"),
    ):
        add(cid, label, None if types is None else (t in types), "" if types is not None else "GitHub API not reachable")
    add("up_to_date", "Branch must be up to date before merge", strict, "" if strict is not None else "no required-checks rule, or API not reachable")

    wf_files = [f for f in files if f.startswith(".github/workflows/") and f.endswith((".yml", ".yaml"))]
    wf_text = {f: read_text(root, f) for f in wf_files}
    all_wf = "\n".join(wf_text.values())
    for cid, label, pat in (
        ("ci_fmt", "CI runs cargo fmt --check", r"cargo fmt\b.*--check"),
        ("ci_clippy", "CI runs clippy with warnings denied", r"cargo clippy\b.*-D warnings"),
        ("ci_test", "CI runs the test suite", r"cargo test\b"),
        ("ci_deny", "CI runs cargo-deny (advisories, licences, bans, sources)", r"cargo deny\b"),
    ):
        add(cid, label, bool(re.search(pat, all_wf)))
    uses = re.findall(r"^\s*-?\s*uses:\s*(\S+)", all_wf, re.M)
    external = [u for u in uses if not u.startswith("./")]
    unpinned = [u for u in external if not re.search(r"@[0-9a-f]{40}$", u)]
    add("actions_pinned", "Every GitHub Action is pinned by full commit SHA", not unpinned, f"{len(external) - len(unpinned)} of {len(external)} pinned")
    no_perm = [f for f, t in wf_text.items() if not re.search(r"^permissions:", t, re.M)]
    add("least_privilege", "Every workflow declares top-level permissions", (not no_perm) and bool(wf_text), ", ".join(no_perm))
    runs = gh_json(f"repos/{repo}/actions/workflows/ci.yml/runs?branch=main&status=completed&per_page=1", root)
    concl = None
    if isinstance(runs, dict) and runs.get("workflow_runs"):
        concl = runs["workflow_runs"][0].get("conclusion")
    add("ci_green", "Latest completed CI run on main succeeded", None if concl is None else concl == "success", concl or "no completed run, or API not reachable")
    passed = sum(1 for c in checks if c["pass"])
    unmeasured = sum(1 for c in checks if c["pass"] is None)
    return {"checks": checks, "passed": passed, "total": len(checks), "unmeasured": unmeasured, "latest_ci": concl}


def measure_signing(root: Path, repo):
    commits = gh_json(f"repos/{repo}/commits?sha=main&per_page=30", root)
    rel = gh_json(f"repos/{repo}/releases?per_page=30", root)
    out = {"commits_checked": None, "commits_verified": None, "releases": None, "releases_signed": None, "release_detail": []}
    if isinstance(commits, list) and commits:
        out["commits_checked"] = len(commits)
        out["commits_verified"] = sum(1 for c in commits if (c.get("commit", {}).get("verification") or {}).get("verified"))
    if isinstance(rel, list):
        out["releases"] = len(rel)
        for r in rel:
            names = [a["name"] for a in r.get("assets", [])]
            sigs = [n for n in names if SIGNATURE_ASSET.search(n)]
            out["release_detail"].append({"tag": r.get("tag_name"), "signature_assets": sigs})
        out["releases_signed"] = sum(1 for d in out["release_detail"] if d["signature_assets"])
    return out


def pr_state(d):
    st = "merged" if d.get("merged_at") else d.get("state")
    if st == "open" and d.get("draft"):
        st = "draft"
    return st


def measure_prs(root: Path, repo, numbers, branches):
    prs = {}
    for n in numbers:
        d = gh_json(f"repos/{repo}/pulls/{n}", root)
        if d:
            prs[str(n)] = {"number": n, "title": d.get("title"), "state": pr_state(d), "url": d.get("html_url"), "head": d["head"]["ref"]}
    owner = repo.split("/")[0]
    br = {}
    for b in branches:
        found = gh_json(f"repos/{repo}/pulls?head={owner}:{b}&state=all", root)
        ref = gh_json(f"repos/{repo}/branches/{b.replace('/', '%2F')}", root)
        entry = {"name": b, "pr": None, "head": None}
        if isinstance(found, list) and found:
            f0 = found[0]
            entry["pr"] = {"number": f0["number"], "state": pr_state(f0), "url": f0["html_url"]}
        if isinstance(ref, dict) and ref.get("commit"):
            entry["head"] = ref["commit"]["sha"][:7]
        br[b] = entry
    return prs, br


# ----------------------------------------------------------------------------------------
# scoring


def score_components(code, deps, surface, reqs, signing, process):
    comps = {}
    loc = code["loc"]
    total_loc = sum(loc.values())
    rust = loc.get("Rust", 0)
    comps["rust_share"] = {
        "score": rust / total_loc if total_loc else None,
        "formula": "Rust lines / (Rust + Shell + Python + JavaScript + C/C++ lines); non-blank, non-comment lines of tracked files",
        "detail": {"loc": loc, "total": total_loc, "c_cpp_first_party_lines": loc.get("C/C++", 0)},
    }
    sites = code["unsafe_sites"]
    comps["unsafe_hygiene"] = {
        "score": (code["unsafe_with_safety_comment"] / len(sites)) if sites else 1.0,
        "formula": "unsafe sites with a SAFETY comment on the same line or in the comment block directly above / all unsafe sites (1.0 when there are none)",
        "detail": {"unsafe_sites": len(sites), "with_safety_comment": code["unsafe_with_safety_comment"], "per_1000_rust_lines": round(1000 * len(sites) / rust, 2) if rust else None, "crates_forbidding_unsafe": code["forbid_unsafe_crates"]},
    }
    t = deps["third_party_packages"]
    if deps["measured"] and t:
        flagged = len(deps["open_advisories"]) + len(deps["yanked"]) + len(deps["ignored_advisories"])
        adv_score = max(0.0, 1.0 - flagged / t)
    else:
        adv_score = None
    comps["dep_advisories"] = {
        "score": adv_score,
        "formula": "1 - (open advisories + yanked crates + ignored advisories) / third-party packages in Cargo.lock; cargo-deny covers the whole lockfile on every pull request",
        "detail": {"third_party_packages": t, "open_advisories": None if not deps["measured"] else len(deps["open_advisories"]), "yanked": deps["yanked"], "ignored_advisories": deps["ignored_advisories"], "cargo_deny_measured": deps["measured"]},
    }
    comps["dep_vetted"] = {
        "score": 0.0 if t else None,
        "formula": "dependencies with a cargo-vet audit or import / third-party packages; 0 while cargo-vet is not set up",
        "detail": {"cargo_vet_configured": deps.get("vet_configured", False), "vetted": 0, "third_party_packages": t},
    }
    n = len(surface)
    sb = sum(1 for s in surface if s["sandboxed"])
    comps["sandboxed_surface"] = {
        "score": sb / n if n else None,
        "formula": "components that take network or untrusted-media input and run under a unit with NoNewPrivileges, ProtectSystem and a non-root account / all such components (equal weight; list in site/data/attack-surface.json)",
        "detail": {"sandboxed": sb, "components": n, "items": [{"id": s["id"], "name": s["name"], "sandboxed": s["sandboxed"], "reason": s["reason"]} for s in surface]},
    }
    rt = reqs["total"]
    comps["requirement_evidence"] = {
        "score": (reqs["met"] + 0.5 * reqs["partial"]) / rt if rt else None,
        "formula": "(met + 0.5 x partial) / (met + partial + planned) over " + reqs["source"] + "; met means the repository or a recorded measurement shows it",
        "detail": reqs,
    }
    cc, cv, rr, rs = signing["commits_checked"], signing["commits_verified"], signing["releases"], signing["releases_signed"]
    parts = []
    if cc:
        parts.append(cv / cc)
    if rr:
        parts.append(rs / rr)
    comps["signing"] = {
        "score": (sum(parts) / 2) if len(parts) == 2 else None,
        "formula": "mean of (GitHub-verified commits among the last 30 on main / 30) and (releases with a signature asset / all releases)",
        "detail": signing,
    }
    pt = process["total"]
    comps["process_controls"] = {
        "score": process["passed"] / pt if pt else None,
        "formula": "process checks passed / checks defined (a check that cannot be measured counts as not passed)",
        "detail": process,
    }
    for k, c in comps.items():
        c["weight"] = WEIGHTS[k]
    return comps


def composite(comps):
    num = sum((c["score"] or 0.0) * c["weight"] for c in comps.values())
    den = sum(c["weight"] for c in comps.values())
    unmeasured = [k for k, c in comps.items() if c["score"] is None]
    return {"score": num / den, "unmeasured": unmeasured, "formula": "sum(weight x score) / sum(weight); an unmeasured component counts as 0"}


def compute(root: Path, repo: str, deny_json=None):
    root = Path(root)
    files = git_files(root)
    data = root / "site/data"
    inventory = json.loads((data / "attack-surface.json").read_text())
    gaps = json.loads((data / "gaps.json").read_text())
    code = measure_code(root, files)
    deps = measure_deps(root, deny_json)
    deps["vet_configured"] = any(f.startswith("supply-chain/") for f in files)
    surface = measure_surface(root, files, inventory)
    reqs = measure_requirements(root)
    signing = measure_signing(root, repo)
    process = measure_process(root, files, repo)
    numbers = sorted({n for g in gaps["gaps"] for n in g.get("prs", [])} | set(gaps.get("extra_prs", [])))
    branches = sorted({b for g in gaps["gaps"] for b in g.get("branches", [])})
    prs, brs = measure_prs(root, repo, numbers, branches)
    comps = score_components(code, deps, surface, reqs, signing, process)
    comp = composite(comps)
    try:
        sha = run(["git", "rev-parse", "HEAD"], cwd=root).strip()
    except subprocess.CalledProcessError:
        sha = "unknown"
    now = dt.datetime.now(dt.timezone.utc).replace(microsecond=0)
    code_info = {k: v for k, v in code.items() if k != "unsafe_sites"}
    code_info["unsafe_site_list"] = [f"{s['file']}:{s['line']}" for s in code["unsafe_sites"]]
    return {
        "schema": SCHEMA,
        "generated_at": now.isoformat().replace("+00:00", "Z"),
        "date": now.date().isoformat(),
        "repo": repo,
        "commit": sha[:12],
        "components": comps,
        "composite": comp,
        "info": {
            "code": code_info,
            "dependencies": deps,
            "attack_surface": surface,
            "tests": {"static_test_functions": code["test_functions"], "ignored": code["ignored_tests"], "coverage": None, "coverage_note": "not measured: no coverage tool runs in CI yet"},
            "prs": prs,
            "branches": brs,
        },
    }


def load_history(sources):
    for src in sources:
        try:
            if src.startswith("http"):
                with urllib.request.urlopen(src, timeout=20) as r:
                    h = json.loads(r.read().decode())
            else:
                h = json.loads(Path(src).read_text())
            if isinstance(h, dict) and h.get("points"):
                return h["points"]
        except (OSError, ValueError):
            continue
    return []


def slim(snap):
    return {
        "date": snap["date"],
        "generated_at": snap["generated_at"],
        "commit": snap["commit"],
        "composite": round(snap["composite"]["score"] * 100, 1),
        "components": {k: (None if v["score"] is None else round(v["score"] * 100, 1)) for k, v in snap["components"].items()},
        "weights": {k: v["weight"] for k, v in snap["components"].items()},
        "tests": snap["info"]["tests"]["static_test_functions"],
        "unsafe_sites": snap["components"]["unsafe_hygiene"]["detail"]["unsafe_sites"],
    }


def add_point(points, snap):
    key = (snap["date"], snap["commit"])
    points = [p for p in points if (p["date"], p["commit"]) != key]
    points.append(slim(snap))
    points.sort(key=lambda p: p["generated_at"])
    return points


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(Path(__file__).resolve().parents[1]))
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY", DEFAULT_REPO))
    ap.add_argument("--deny-json", default=None, help="cargo deny --format json output (JSON lines)")
    ap.add_argument("--out", default="_site/data")
    ap.add_argument("--history-url", default=None, help="previously published history.json")
    ap.add_argument("--history-file", action="append", default=[], help="fallback history files, in order")
    args = ap.parse_args()
    snap = compute(Path(args.root), args.repo, args.deny_json)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    owner, name = args.repo.split("/")
    url = args.history_url or f"https://{owner}.github.io/{name}/data/history.json"
    points = add_point(load_history([url] + args.history_file), snap)
    (out / "metrics.json").write_text(json.dumps(snap, indent=2) + "\n")
    (out / "history.json").write_text(json.dumps({"schema": SCHEMA, "points": points}, indent=2) + "\n")
    print(f"composite {snap['composite']['score'] * 100:.1f}%  points {len(points)}")


if __name__ == "__main__":
    main()
