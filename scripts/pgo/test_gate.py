#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for gate.py, which decides whether a release's Linux file is replaced. No build."""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gate  # noqa: E402

GATE = str(Path(__file__).resolve().parent / "gate.py")


def rounds(nestest: int, flowing: int, n: int = 7) -> list[dict[str, int]]:
    return [{"nestest": nestest, "flowing_palette": flowing} for _ in range(n)]


class Speed(unittest.TestCase):
    def ship(self, plain, pgo) -> bool:
        return gate.judge_speed(plain, pgo, 3.0)[0]

    def test_a_gain_on_the_shipped_path_ships(self) -> None:
        self.assertTrue(self.ship(rounds(1000, 1000), rounds(950, 1000)))

    def test_a_gain_below_the_bar_does_not(self) -> None:
        self.assertFalse(self.ship(rounds(1000, 1000), rounds(980, 900)))

    def test_a_loss_on_either_row_refuses(self) -> None:
        self.assertFalse(self.ship(rounds(1000, 1000), rounds(950, 1050)))
        self.assertFalse(self.ship(rounds(1000, 1000), rounds(1050, 900)))

    def test_one_slow_copy_decides_nothing(self) -> None:
        slow = rounds(950, 1000)
        slow[3] = {"nestest": 5000, "flowing_palette": 5000}
        self.assertTrue(self.ship(rounds(1000, 1000), slow))

    def test_only_a_whole_result_counts(self) -> None:
        good = "nestest 5\nflowing_palette 6\n"
        self.assertEqual(gate.parse_times(good), {"nestest": 5, "flowing_palette": 6})
        for bad in ("", "nestest 5\n", good + "nestest 5\n", "nestest 0\nflowing_palette 6\n",
                    good + "oops\n", "nestest -5\nflowing_palette 6\n"):
            with self.assertRaises(ValueError, msg=repr(bad)):
                gate.parse_times(bad)

    def run_speed(self, plain_ns: int, pgo_ns: int) -> tuple[int, str]:
        with tempfile.TemporaryDirectory() as tmp:
            for name, ns in (("plain", plain_ns), ("pgo", pgo_ns)):
                path = Path(tmp) / name
                path.write_text(f'#!/bin/sh\necho "nestest {ns}"\necho "flowing_palette {ns}"\n')
                path.chmod(0o755)
            done = subprocess.run(
                [sys.executable, "-B", GATE, "speed", "--plain", f"{tmp}/plain", "--pgo", f"{tmp}/pgo"],
                capture_output=True, text=True,
            )
            return done.returncode, done.stdout

    def test_the_command_says_which_is_faster(self) -> None:
        code, out = self.run_speed(1000, 900)
        self.assertEqual((code, out.splitlines()[-1]), (0, "speedup_pct=10.00"))
        code, out = self.run_speed(900, 1000)
        self.assertEqual(code, 1)
        self.assertIn("slower", out)


class Same(unittest.TestCase):
    def test_a_difference_names_the_rom(self) -> None:
        a = "".join(f"rom{i} {i:016x}\n" for i in range(361))
        self.assertEqual(gate.judge_same(a, a), [])
        found = gate.judge_same(a, a.replace("rom7 0000000000000007", "rom7 0000000000000008"))
        self.assertEqual(len(found), 1)
        self.assertIn("rom7", found[0])
        self.assertTrue(gate.judge_same(a, a[:200]))
        self.assertTrue(gate.judge_same("", ""), "nothing was run")


class Profile(unittest.TestCase):
    NAME = "_ZN12rustynes_cpu3cpu3Cpu{}17h{}E"

    def names(self, crate_hash: str, n: int = 40) -> set[str]:
        return gate.emulator_symbols(
            "\n".join(f"00 T {self.NAME.format(i, crate_hash)}" for i in range(n))
        )

    def test_the_profile_must_know_the_binarys_functions(self) -> None:
        trained = self.names("aaaa")
        self.assertEqual(len(trained), 40)
        self.assertIsNone(gate.judge_profile(trained, self.names("aaaa")))
        # The same functions of a crate built another way: every release until v3.8.3.
        self.assertIn("0 of the binary's 40", gate.judge_profile(trained, self.names("bbbb")))

    def test_a_stripped_binary_is_not_an_answer(self) -> None:
        self.assertIn("stripped", gate.judge_profile(self.names("aaaa"), set()))

    def test_only_the_emulators_functions_count(self) -> None:
        text = "00 T _ZN4core3fmt17h0E\n00 T main\n00 t _RNvNtCs1_12rustynes_ppu3ppu4tick"
        self.assertEqual(gate.emulator_symbols(text), {"_RNvNtCs1_12rustynes_ppu3ppu4tick"})


if __name__ == "__main__":
    unittest.main()
