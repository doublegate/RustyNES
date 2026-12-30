#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of scripts/ci/api_compat.py without a build: the tool's answers are written here.

python3 -B scripts/ci/test_api_compat.py
"""

from __future__ import annotations

import contextlib
import io
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import api_compat as api  # noqa: E402  (the path is set just above)

FINE = "     Checked [   0.150s] 235 checks: 235 pass, 44 skip\n     Summary no semver update required\n"
# As cargo-semver-checks 0.52.0 writes it.
BREAK = """     Checked [   0.243s] 208 checks: 206 pass, 2 fail, 0 warn, 71 skip

--- failure feature_missing: package feature removed or renamed ---

Description:
A feature has been removed.

Failed in:
  feature old in the package's Cargo.toml

--- failure function_parameter_count_changed: pub fn parameter count changed ---

Description:
A function has another number of parameters.

Failed in:
  a::one now takes 6 parameters instead of 5, in /somewhere/src/a.rs:185
  a::two now takes 7 parameters instead of 6, in /somewhere/src/a.rs:557
  field A.b in /somewhere/src/a.rs:69

     Summary semver requires new major version: 2 major and 0 minor checks failed
"""
GONE = [
    "feature old in the package's Cargo.toml",
    "a::one now takes 6 parameters instead of 5",
    "a::two now takes 7 parameters instead of 6",
    "field A.b",
]


class ApiCompat(unittest.TestCase):
    def main(self, answers: dict[str, tuple[int, str]], accepted=()) -> tuple[int, str]:
        """`main` for the crates of `answers`, and what it printed."""
        out = io.StringIO()
        with (
            mock.patch.object(api, "libraries", lambda: list(answers)),
            mock.patch.object(api, "ACCEPTED", dict.fromkeys(accepted, "why")),
            contextlib.redirect_stdout(out),
        ):
            return api.main(
                ["--base", "v1"], run=lambda crate, base: answers[crate]
            ), out.getvalue()

    def test_what_the_tool_writes_is_read(self) -> None:
        self.assertEqual(api.read_report(0, FINE), (235, []))
        self.assertEqual(api.read_report(100, BREAK), (208, GONE))

    def test_an_answer_that_is_none_is_no_success(self) -> None:
        for status, report in [
            (0, ""),
            (101, "error: could not compile `a`\n"),
            (0, FINE.replace("235", "0")),
            (1, FINE),
            (0, BREAK),
            (1, BREAK.replace("Failed in", "Found in")),
        ]:
            with (
                self.subTest(status=status, report=report[:30]),
                self.assertRaises(api.NotCompared),
            ):
                api.read_report(status, report)

    def test_the_exit_status_says_the_worst(self) -> None:
        self.assertEqual(self.main({"a": (0, FINE), "b": (0, FINE)})[0], 0)
        self.assertEqual(self.main({"a": (1, BREAK), "b": (0, FINE)})[0], 1)
        status, said = self.main(
            {"a": (1, BREAK), "b": (101, "error: no such tag"), "c": (0, FINE)}
        )
        self.assertEqual(status, 2)
        # The one that failed does not keep the next from being compared, and says why.
        self.assertIn("c: 235 checks", said)
        self.assertIn("error: no such tag", said)
        self.assertIn("3 crates: 2 compared, 1 with a break", said)

    def test_an_accepted_break_is_for_one_release_and_has_to_be_there(self) -> None:
        accepted = [("v1", "a", item) for item in GONE]
        self.assertEqual(self.main({"a": (1, BREAK)}, accepted)[0], 0)
        self.assertEqual(self.main({"a": (1, BREAK)}, accepted[1:])[0], 1)
        self.assertEqual(self.main({"a": (1, BREAK)}, [("v2", "a", item) for item in GONE])[0], 1)
        status, said = self.main({"a": (0, FINE)}, accepted[:1])
        self.assertEqual(status, 1)
        self.assertIn("not gone: feature old", said)

    def test_every_library_crate_is_checked(self) -> None:
        crates = api.libraries()
        self.assertIn("rustynes-core", crates)
        self.assertIn("rustynes-netplay", crates)
        self.assertNotIn("rustynes-frontend", crates)
        accepted = {crate for _, crate, _ in api.ACCEPTED}
        self.assertLessEqual(accepted, set(crates))

    def test_a_crate_that_is_none_is_refused(self) -> None:
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(api.main(["--base", "v1", "rustynes-nothing"]), 2)


if __name__ == "__main__":
    unittest.main()
