#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of scripts/ci/coverage.py without a build: a test binary is a shell script here.

python3 -B scripts/ci/test_coverage.py
"""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import coverage as cov  # noqa: E402  (the path is set just above)


class Coverage(unittest.TestCase):
    def binary(self, folder: str, body: str) -> Path:
        exe = Path(folder) / "bin"
        exe.write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
        exe.chmod(0o755)
        return exe

    def test_the_environment_is_read_as_a_shell_would(self) -> None:
        env = cov.coverage_env("A='x y'\nB=1\nC='it'\\''s=2'\nno pair\nD=\n")
        self.assertEqual(env, {"A": "x y", "B": "1", "C": "it's=2", "D": ""})

    def test_it_builds_in_a_folder_of_its_own(self) -> None:
        self.assertEqual(cov.target_dir(None), cov.ROOT / "target" / "llvm-cov-target")
        self.assertEqual(cov.target_dir("/x"), Path("/x/llvm-cov-target"))

    def test_only_test_binaries_count(self) -> None:
        def line(**kw) -> str:
            return json.dumps(
                {"reason": "compiler-artifact", "manifest_path": "/r/c/Cargo.toml", **kw}
            )

        text = "\n".join(
            [
                "   Compiling x",
                line(executable=None, profile={"test": False}),
                line(executable="/t/build-script", profile={"test": False}),
                line(executable="/t/c-1", profile={"test": True}),
                json.dumps({"reason": "build-finished", "success": True}),
            ]
        )
        self.assertEqual(cov.test_binaries(text), [(Path("/t/c-1"), Path("/r/c"))])

    def test_every_name_is_in_one_batch_and_neighbours_part(self) -> None:
        names = cov.listed("a::t1: test\na::t2: test\nb: benchmark\n" + "z: test\n" * 0)
        self.assertEqual(names, ["a::t1", "a::t2"])
        many = [f"m::t{i:03}" for i in range(100)]
        dealt = cov.batches(many, 12)
        self.assertEqual(sorted(n for b in dealt for n in b), many)
        self.assertLessEqual(max(map(len, dealt)), 12)
        self.assertNotIn("m::t001", dealt[0])
        self.assertEqual(cov.batches([]), [])

    def test_a_batch_passes_only_when_all_its_tests_are_reported(self) -> None:
        ok = 'echo "test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 9 filtered out"'
        with tempfile.TemporaryDirectory() as d:
            exe = self.binary(d, f'[ "$1 $2 $3 $4" = "--test-threads=1 --exact a b" ] && {ok}')
            self.assertEqual(cov.run_batch(exe, Path(d), ["a", "b"]), (2, ""))
            # A test may print such a line itself; the harness's own is the last.
            noisy = f'echo "test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; "; {ok}'
            self.assertEqual(cov.run_batch(self.binary(d, noisy), Path(d), ["a", "b"]), (2, ""))
            for body, why in (
                (ok.replace("1 ignored", "0 ignored"), "1 of 2"),  # one was not run
                (ok + "; exit 101", "exit 101"),
                ("kill -9 $$", "exit -9"),
                ("echo nothing", "0 of 2"),
            ):
                trouble = cov.run_batch(self.binary(d, body), Path(d), ["a", "b"])[1]
                self.assertIn(why, trouble, body)


if __name__ == "__main__":
    unittest.main()
