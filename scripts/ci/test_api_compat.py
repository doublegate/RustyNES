#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of scripts/ci/api_compat.py without a build: the tool's answers are written here.

python3 -B scripts/ci/test_api_compat.py
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import sys
import tempfile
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
    def main(self, answers: dict[str, tuple[int, str]], accepted=(), had=None, other=()) -> tuple[int, str]:
        """`main` for the crates of `answers`, and what it printed. `other`: the signatures of
        each crate that changed, or the error in reading them."""

        def signed(crate: str, base: str, since: float) -> tuple[int, list[str]]:
            if isinstance(other, Exception):
                raise other
            return 9, list(other)

        out = io.StringIO()
        with (
            mock.patch.object(api, "libraries", lambda: list(answers)),
            mock.patch.object(api, "ACCEPTED", dict.fromkeys(accepted, "why")),
            contextlib.redirect_stdout(out),
        ):
            return api.main(
                ["--base", "v1"],
                run=lambda crate, base: answers[crate],
                had=lambda base: set(answers if had is None else had),
                signed=signed,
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
        self.assertIn("c: 235 checks and 9 signatures", said)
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

    def test_another_signature_is_a_break(self) -> None:
        # The tool passed #868 with `-> Self` made `-> Option<Self>`.
        line = "a::S::new: was `fn() -> Self`, is `fn() -> core::option::Option<Self>`"
        status, said = self.main({"a": (0, FINE)}, other=[line])
        self.assertEqual(status, 1)
        self.assertIn(line, said)
        self.assertEqual(self.main({"a": (0, FINE)}, [("v1", "a", line)], other=[line])[0], 0)
        # Accepted is that change, and no other to the same function.
        self.assertEqual(self.main({"a": (0, FINE)}, [("v1", "a", line)], other=[line + "!"])[0], 1)
        self.assertEqual(self.main({"a": (0, FINE)}, other=api.NotCompared("x"))[0], 2)

    def test_the_documentation_is_the_one_just_built(self) -> None:
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(api, "ROOT", Path(tmp)):
            for age, place in enumerate(("git-v1_0_0/local-a_b-1", "local-a_b-9", "local-a_b-2", "local-a_b_c-3")):
                folder = Path(tmp) / "target/semver-checks" / place
                (folder / "target/doc").mkdir(parents=True)
                (folder / "Cargo.toml").touch()
                os.utime(folder / "Cargo.toml", (age, age))
                for name in ("a_b", "a_b_c"):
                    (folder / f"target/doc/{name}.json").write_text(json.dumps({"of": place}))
            self.assertEqual(api.documentation("a-b", "v1.0.0"), {"of": "git-v1_0_0/local-a_b-1"})
            self.assertEqual(api.documentation("a-b", None), {"of": "local-a_b-2"})
            (Path(tmp) / "target/semver-checks/local-a_b-2/target/doc/a_b.json").write_text("{")
            for crate, base in (("a-b", None), ("a-b", "v2"), ("x", None)):
                with self.assertRaises(api.NotCompared):
                    api.documentation(crate, base)
            with self.assertRaises(api.NotCompared):
                api.signatures("a-b", "v1.0.0", 0)
            # The tool writes the manifest at each run: this one is of an earlier run.
            with self.assertRaises(api.NotCompared):
                api.documentation("a-b", "v1.0.0", since=10)

    def test_a_library_that_is_gone_is_a_break(self) -> None:
        status, said = self.main({"a": (0, FINE)}, had=["a", "b"])
        self.assertEqual(status, 1)
        self.assertIn("b: a library of v1, and not here", said)
        self.assertEqual(self.main({"a": (0, FINE)}, [("v1", "b", api.WHOLE)], had=["a", "b"])[0], 0)

    def test_a_new_library_has_nothing_to_compare(self) -> None:
        status, said = self.main({"a": (0, FINE), "b": (101, "error: not in the baseline")}, had=["a"])
        self.assertEqual((status, "new since v1, nothing to compare: b" in said), (0, True))

    def test_a_release_is_compared_with_the_one_before(self) -> None:
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(api, "ROOT", Path(tmp)):
            who = ["-c", "user.name=t", "-c", "user.email=t@invalid", "-c", "commit.gpgsign=false"]
            api.git("init", "-q")
            for tag in ("v1.0.0", "v1.0.1-rc1", "v1.0.1", None):
                crate = Path(tmp) / f"crates/{tag or 'last'}/src/lib.rs"
                crate.parent.mkdir(parents=True)
                crate.touch()
                api.git("add", "-A")
                api.git(*who, "commit", "-q", "--no-verify", "-m", "x")
                if tag:
                    api.git(*who, "-c", "tag.gpgsign=false", "tag", tag)
                if tag == "v1.0.0":
                    with self.assertRaises(api.NotCompared):
                        api.newest_tag()
                if tag == "v1.0.1-rc1":  # a candidate is no release, so HEAD itself is asked
                    with mock.patch.object(api, "git", wraps=api.git) as asked:
                        self.assertEqual(api.newest_tag(), "v1.0.0")
                    self.assertEqual(asked.call_args.args[-1], "HEAD")
                if tag == "v1.0.1":
                    self.assertEqual(api.newest_tag(), "v1.0.0")
            self.assertEqual(api.newest_tag(), "v1.0.1")
            self.assertEqual(api.libraries_at("v1.0.0"), {"v1.0.0"})
            with self.assertRaises(api.NotCompared):
                api.libraries_at("v9")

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
