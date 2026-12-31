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

    def test_a_gain_of_the_bar_itself_is_not_more_than_it(self) -> None:
        self.assertFalse(self.ship(rounds(1000, 1000), rounds(970, 1000)))
        self.assertTrue(self.ship(rounds(100000, 1000), rounds(96999, 1000)))
        self.assertTrue(self.ship(rounds(1000, 1000), rounds(950, 1010)))
        self.assertFalse(self.ship(rounds(1000, 100000), rounds(950, 101001)))

    def test_copies_at_two_speeds_are_no_gain(self) -> None:
        # The same program twice; four of seven copies of the one were the slow kind.
        plain = rounds(1000, 1000, 3) + rounds(1400, 1400, 4)
        pgo = rounds(1000, 1000, 4) + rounds(1400, 1400, 3)
        self.assertFalse(self.ship(plain, pgo))

    def test_a_busy_machine_decides_nothing(self) -> None:
        # Measured at a load of 47 on 20 processors: "33% slower" for a program that takes
        # 11% fewer cycles.
        quiet = rounds(1000, 1000, 6) + rounds(5000, 5000, 1)
        busy = rounds(1000, 1000, 3) + rounds(1300, 1000, 4)
        self.assertEqual(gate.undecided({"plain": quiet, "pgo": quiet}), [])
        self.assertEqual(len(gate.undecided({"plain": quiet, "pgo": busy})), 1)

    def test_a_spread_of_exactly_the_limit_is_allowed(self) -> None:
        copies = rounds(1_000_000, 1000, 3) + rounds(1_100_000, 1000, 4)
        self.assertEqual(gate.undecided({"plain": copies}), [])
        copies = rounds(1_000_000, 1000, 3) + rounds(1_100_001, 1000, 4)
        self.assertEqual(len(gate.undecided({"plain": copies})), 1)

    def test_a_program_can_be_compared_with_itself(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "trainer"
            path.write_text(f'#!/bin/sh\necho "$0" >> {tmp}/runs\necho "nestest 5"\necho "flowing_palette 5"\n')
            path.chmod(0o755)
            done = subprocess.run(
                [sys.executable, "-B", GATE, "speed", "--rounds", "3", "--plain", path, "--pgo", path],
                capture_output=True, text=True,
            )  # fmt: skip
            self.assertEqual((done.returncode, done.stderr), (1, ""))
            self.assertEqual(len(set((Path(tmp) / "runs").read_text().split())), 6, "a copy each")

    def test_nothing_run_is_no_answer(self) -> None:
        for mode in (["same", "--frames", "0"], ["speed", "--frames", "0"], ["speed", "--rounds", "0"]):
            done = subprocess.run(
                [sys.executable, "-B", GATE, *mode, "--plain", "/bin/true", "--pgo", "/bin/true"],
                capture_output=True, text=True,
            )  # fmt: skip
            self.assertEqual(done.returncode, 2, (mode, done.stderr))

    def test_only_a_whole_result_counts(self) -> None:
        good = "nestest 5\nflowing_palette 6\n"
        self.assertEqual(gate.parse_times(good), {"nestest": 5, "flowing_palette": 6})
        for bad in ("", "nestest 5\n", good + "nestest 5\n", "nestest 0\nflowing_palette 6\n",
                    good + "oops\n", "nestest -5\nflowing_palette 6\n"):
            with self.assertRaises(gate.Broken, msg=repr(bad)):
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
    ROMS = sorted(gate.committed_roms())

    def digest(self) -> str:
        return "".join(f"{rom} {i:016x}\n" for i, rom in enumerate(self.ROMS))

    def answer(self, plain: str, pgo: str) -> tuple[int, str]:
        """The command's, for two programs that print these texts."""
        with tempfile.TemporaryDirectory() as tmp:
            for name, text in (("plain", plain), ("pgo", pgo)):
                (Path(tmp) / f"{name}.txt").write_text(text)
                (Path(tmp) / name).write_text(f"#!/bin/sh\nexec cat {tmp}/{name}.txt\n")
                (Path(tmp) / name).chmod(0o755)
            done = subprocess.run(
                [sys.executable, "-B", GATE, "same", "--plain", f"{tmp}/plain", "--pgo", f"{tmp}/pgo"],
                capture_output=True, text=True,
            )  # fmt: skip
            return done.returncode, done.stdout + done.stderr

    def test_a_difference_names_the_rom(self) -> None:
        good = self.digest()
        self.assertEqual(self.answer(good, good), (0, f"{len(self.ROMS)} ROMs, byte for byte the same\n"))
        code, said = self.answer(good, good.replace(f"{7:016x}", f"{8:016x}"))
        self.assertEqual((code, said.count("differs")), (1, 1))
        self.assertIn(self.ROMS[7], said)
        self.assertEqual(self.answer(good, good + f"tests/roms/mine/x.nes {1:016x}\n")[0], 1)

    def test_two_programs_that_agree_on_nonsense_are_no_match(self) -> None:
        good = self.digest()
        lines = good.splitlines(keepends=True)
        for name, nonsense in {
            "nothing": "",
            "the same omissions": "".join(lines[:300]),
            "one ROM 361 times": lines[0] * 361,
            "a ROM twice": good + lines[0],
            "a hash that is none": good.replace(f"{7:016x}", "7"),
            "messages": "loading the corpus\n" * 361,
            "refusals": "".join(f"{rom} refused no such mapper\n" for rom in self.ROMS),
        }.items():
            self.assertEqual(self.answer(nonsense, nonsense)[0], 2, name)

    def test_a_program_that_crashes_is_not_a_no(self) -> None:
        for mode in ("same", "speed"):
            for program in ("/bin/false", "/nowhere/trainer"):
                done = subprocess.run(
                    [sys.executable, "-B", GATE, mode, "--plain", program, "--pgo", program],
                    capture_output=True, text=True,
                )  # fmt: skip
                self.assertEqual(done.returncode, 2, (mode, program, done.stderr))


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

    def test_a_small_part_of_them_is_not_enough(self) -> None:
        part = self.names("aaaa", 19) | self.names("bbbb")
        self.assertIn("19 of the binary's 40", gate.judge_profile(part, self.names("aaaa")))
        self.assertIsNone(gate.judge_profile(self.names("aaaa", 20), self.names("aaaa")))

    def test_the_number_that_lto_adds_is_no_part_of_the_name(self) -> None:
        name = self.NAME.format(1, "aaaa")
        self.assertEqual(gate.emulator_symbols(f"00 t {name}.llvm.12345"), {name})

    def test_a_stripped_binary_is_not_an_answer(self) -> None:
        self.assertIn("stripped", gate.judge_profile(self.names("aaaa"), set()))

    def test_only_the_emulators_functions_count(self) -> None:
        text = "00 T _ZN4core3fmt17h0E\n00 T main\n00 t _RNvNtCs1_12rustynes_ppu3ppu4tick"
        self.assertEqual(gate.emulator_symbols(text), {"_RNvNtCs1_12rustynes_ppu3ppu4tick"})


if __name__ == "__main__":
    unittest.main()
