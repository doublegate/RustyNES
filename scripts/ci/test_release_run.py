#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of release_run.py, without a network.

python3 -B scripts/ci/test_release_run.py
"""

from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release_run as rel  # noqa: E402

SHA = "a" * 40
MANIFEST = '[package]\nversion = "9.9.9"\n[workspace.package]\nedition = "2024"\nversion = "3.8.4"\n[x]\n'


def answer(**conclusions: str) -> dict:
    """A run's jobs as GitHub lists them; `every_gate` is the one that counts."""
    jobs = [
        {"name": rel.EVIDENCE if name == "every_gate" else name, "conclusion": said, "head_sha": SHA}
        for name, said in conclusions.items()
    ]
    return {"total_count": len(jobs), "jobs": jobs}


class Evidence(unittest.TestCase):
    def ask(self, body: object) -> tuple[int, str]:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "jobs.json"
            path.write_text(body if isinstance(body, str) else json.dumps(body))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                return rel.main(["evidence", str(path), "--sha", SHA]), out.getvalue()

    def test_two_pushes_with_one_untagged_version(self) -> None:
        # The version bump: the ROM battery fails, so `every gate ran` is skipped.
        bump = answer(lint="success", roms="failure", every_gate="skipped")
        # A sentence corrected on top of it: green, and nothing was tested.
        sentence = answer(prose="success", lint="skipped", roms="skipped", every_gate="skipped")
        for run in (bump, sentence):
            status, said = self.ask(run)
            self.assertEqual(status, 1, said)
        self.assertIn("skipped: every gate ran, lint, roms", said)
        self.assertEqual(self.ask(answer(lint="success", every_gate="success"))[0], 0)

    def test_a_run_of_before_v384_is_no_evidence(self) -> None:
        self.assertEqual(self.ask(answer(lint="success", roms="success"))[0], 1)

    def test_what_is_no_list_of_this_commits_jobs_decides_nothing(self) -> None:
        good = answer(lint="success", every_gate="success")
        other = json.loads(json.dumps(good).replace(SHA, "b" * 40))
        for body in ("", "{}", "[]", "null", {"jobs": []}, {**good, "total_count": 101}, other):
            self.assertEqual(self.ask(body)[0], 2, body)


class Version(unittest.TestCase):
    def test_the_workspaces_version_and_no_other(self) -> None:
        self.assertEqual(rel.workspace_version(MANIFEST), "3.8.4")
        self.assertEqual(rel.workspace_version(MANIFEST.replace("\n", "\r\n")), "3.8.4")
        for form in ('[workspace.package] # why\nversion = "3.8.4"\n', "[workspace.package]\nversion = '3.8.4'\n",
                     '[workspace.package]\nabout = """\n[x]\n"""\nversion = "3.8.4"\n'):  # fmt: skip
            self.assertEqual(rel.workspace_version(form), "3.8.4")
        for bad in ("", '[package]\nversion = "1.0.0"\n', "[workspace.package]\n[x]\nversion = \"1.0.0\"\n"):
            with self.assertRaises(rel.Unknown):
                rel.workspace_version(bad)

    def test_a_tag_names_the_version_it_is_on(self) -> None:
        for tag in ("v3.8.4", "v3.8.4-rc1", "v3.8.4-rc.1"):
            self.assertIsNone(rel.tag_mismatch(tag, "3.8.4"), tag)
        for tag in ("v3.8.3", "v3.8.40", "v3.8", "3.8.4", "v3.8.4-", "v3.8.4 ", "v3.8.3-rc1",
                    "v3.8.4-rc1.", "v3.8.4-rc1..2", "v3.8.4-.a"):
            self.assertTrue(rel.tag_mismatch(tag, "3.8.4"), tag)
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            path = Path(tmp) / "Cargo.toml"
            path.write_text(MANIFEST)
            self.assertEqual(rel.main(["tag", "v3.8.4", "--manifest", str(path)]), 0)
            self.assertEqual(rel.main(["tag", "v3.8.5", "--manifest", str(path)]), 1)
            path.write_text("404: Not Found")
            self.assertEqual(rel.main(["tag", "v3.8.4", "--manifest", str(path)]), 2)

    def candidate(self, tags: str) -> str:
        done = mock.Mock(stdout=tags)
        out = io.StringIO()
        with mock.patch.object(rel.subprocess, "run", return_value=done), contextlib.redirect_stdout(out):
            self.assertEqual(rel.main(["candidate"]), 0)
        return out.getvalue()

    def test_a_version_without_a_tag_is_a_candidate(self) -> None:
        version = rel.workspace_version((rel.ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertEqual(self.candidate(f"v0.1.0\nv{version}\n"), "full=false\n")
        # `v3.8.40` or a candidate's tag is not the version's own; no tags at all is no "no".
        for tags in ("v0.1.0\n", f"v{version}0\nv{version}-rc1\n", ""):
            self.assertEqual(self.candidate(tags), "full=true\n")


if __name__ == "__main__":
    unittest.main()
