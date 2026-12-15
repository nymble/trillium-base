# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
"""Unit tests for the metrics and site generator. Run: python3 -m unittest discover -s site/tests"""
import json
import sys
import tempfile
import unittest
from pathlib import Path

SITE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SITE))

import metrics  # noqa: E402
from common import Repo  # noqa: E402


class StripRust(unittest.TestCase):
    def test_comments_and_strings_are_blanked_but_lines_kept(self):
        src = 'let a = "unsafe {"; // unsafe {\n/* unsafe { */ let b = r#"unsafe fn"#;\nunsafe { x() }\n'
        clean = metrics.strip_rust(src)
        self.assertEqual(clean.count("\n"), src.count("\n"))
        self.assertEqual(len(metrics.re.findall(r"\bunsafe\b", clean)), 1)

    def test_lifetimes_and_char_literals(self):
        clean = metrics.strip_rust("fn f<'a>(x: &'a str) -> char { '{' }\n")
        self.assertIn("'a", clean)
        self.assertNotIn("'{'", clean)


class CodeMeasure(unittest.TestCase):
    def test_unsafe_and_tests_counted(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "rust").mkdir()
            (root / "rust/a.rs").write_text(
                "// SAFETY: fd is valid\nunsafe { libc::close(3) };\n\nunsafe fn bare() {}\n#[test]\nfn t() {}\n#[tokio::test]\n#[ignore]\nasync fn u() {}\n"
            )
            (root / "x.sh").write_text("#!/bin/sh\n# comment\necho hi\n")
            r = metrics.measure_code(root, ["rust/a.rs", "x.sh"])
            self.assertEqual(len(r["unsafe_sites"]), 2)
            self.assertEqual(r["unsafe_with_safety_comment"], 1)
            self.assertEqual(r["test_functions"], 2)
            self.assertEqual(r["ignored_tests"], 1)
            self.assertEqual(r["loc"]["Shell"], 1)


class Requirements(unittest.TestCase):
    def test_claims_and_requirement_tables(self):
        md = "| # | Claim | Evidence | Status |\n|---|---|---|---|\n| 1 | a | x | met |\n| 2 | b | x | **partial** |\n| 3 | c | x | planned |\n\n| Config | met | partial |\n|---|---|---|\n| C0 | 1 | 2 |\n"
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "docs/assurance").mkdir(parents=True)
            (root / "docs/assurance/README.md").write_text(md)
            r = metrics.measure_requirements(root)
            self.assertEqual((r["met"], r["partial"], r["planned"]), (1, 1, 1))
            self.assertEqual(r["kind"], "claims")


class Units(unittest.TestCase):
    def test_hardened_unit_passes(self):
        ok, _ = metrics.check_unit_text("[Service]\nUser=svc\nNoNewPrivileges=yes\nProtectSystem=strict\n", "u.service", False)
        self.assertTrue(ok)

    def test_root_or_plain_unit_fails(self):
        self.assertFalse(metrics.check_unit_text("[Service]\nExecStart=/bin/x\n", "u.service", False)[0])
        self.assertFalse(metrics.check_unit_text("[Service]\nUser=root\nNoNewPrivileges=yes\nProtectSystem=strict\n", "u.service", False)[0])

    def test_user_unit_needs_directives(self):
        self.assertFalse(metrics.check_unit_text("[Service]\nExecStart=/bin/x\n", "home/.config/systemd/user/u.service", True)[0])


class Deny(unittest.TestCase):
    def test_parse(self):
        lines = [
            {"type": "diagnostic", "fields": {"code": "yanked", "severity": "warning", "labels": [{"span": "serde 1.0.229 registry+x"}]}},
            {"type": "diagnostic", "fields": {"code": "vulnerability", "severity": "error", "labels": [{"span": "foo 0.1.0 registry+x"}], "message": "m"}},
            {"type": "summary", "fields": {"advisories": {}}},
        ]
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as f:
            f.write("\n".join(json.dumps(x) for x in lines))
        open_adv, yanked = metrics.parse_deny(f.name)
        self.assertEqual(yanked, ["serde 1.0.229"])
        self.assertEqual(open_adv[0]["crate"], "foo 0.1.0")

    def test_missing_summary_is_not_measured(self):
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as f:
            f.write("not json\n")
        self.assertIsNone(metrics.parse_deny(f.name))


class Scoring(unittest.TestCase):
    def test_weights_sum_to_100(self):
        self.assertEqual(sum(metrics.WEIGHTS.values()), 100)

    def test_unmeasured_counts_as_zero(self):
        comps = {"a": {"score": None, "weight": 50}, "b": {"score": 1.0, "weight": 50}}
        c = metrics.composite(comps)
        self.assertAlmostEqual(c["score"], 0.5)
        self.assertEqual(c["unmeasured"], ["a"])

    def test_history_replaces_same_commit_and_day(self):
        snap = {"date": "2026-12-15", "generated_at": "2026-12-15T00:00:00Z", "commit": "abc", "composite": {"score": 0.5},
                "components": {"x": {"score": 0.5, "weight": 100, "detail": {"unsafe_sites": 1}}, "unsafe_hygiene": {"score": 1.0, "weight": 5, "detail": {"unsafe_sites": 3}}},
                "info": {"tests": {"static_test_functions": 7}}}
        pts = metrics.add_point([], snap)
        pts = metrics.add_point(pts, snap)
        self.assertEqual(len(pts), 1)


class Links(unittest.TestCase):
    def test_doc_links(self):
        repo = Repo(Path("."), "o/r", ["docs/a.md"], [{"path": "docs/b.md", "ref": "br", "pr": 5}], {})
        self.assertIn("/blob/main/docs/a.md", repo.link_doc("docs/a.md"))
        self.assertIn("/blob/br/docs/b.md", repo.link_doc("docs/b.md"))
        self.assertIn("not on main", repo.link_doc("docs/b.md"))
        self.assertIn("not found", repo.link_doc("docs/c.md"))


class Data(unittest.TestCase):
    def test_gap_ids_complete_and_statuses_valid(self):
        gaps = json.loads((SITE / "data/gaps.json").read_text())
        self.assertEqual([g["id"] for g in gaps["gaps"]], [f"H{i}" for i in range(1, 9)])
        for g in gaps["gaps"]:
            self.assertIn(g["status"], gaps["status_labels"])
            self.assertTrue(g["next"] and g["docs"])


if __name__ == "__main__":
    unittest.main()
