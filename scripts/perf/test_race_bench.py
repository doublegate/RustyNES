#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the rules of ``race_bench.py``: what it accepts as a build, when it gives a
verdict and which. No build, no window: run ``python3 -B scripts/perf/test_race_bench.py``.
"""

from __future__ import annotations

import copy
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import race_bench as rb

RACE_OPS = "impl App {\n" + rb.HOOK_AT + "        let x = 1;\n    }\n}\n"


def phase(name: str, **other: object) -> dict:
    where = name.removesuffix("+load")
    got = dict(
        phase=name, seconds=10.0, frames=601, drops=0, bursts=0, underruns=0, audio=True,
        p50=16.6, p95=17.0, p99=18.0, max=20.0, samples=600, cost_p50=2.0, cost_p99=3.0,
        race=where != "plain", looks=50, racing=50 if where != "plain" else 0, late=0,
        docked=where in ("docked", "popped"), popped=where == "popped",
    )  # fmt: skip
    return got | other


def run(**changes: dict) -> dict:
    """A run in which nothing went wrong, but for `changes` (`popped_load={...}`)."""
    phases = {}
    for name in rb.PLAN[1:]:
        phases[name] = phase(name, **changes.get(name.replace("+", "_"), {}))
    return {"phases": phases, "problems": [], "pacing": "?"}


SLOW = {"frames": 470, "drops": 40, "underruns": 19, "late": None}


class Verdict(unittest.TestCase):
    def check(self, status: int, says: str, base: list, head: list, needs: bool = True) -> None:
        got, why = rb.verdict(base, head, needs)
        self.assertEqual(got, status, why)
        self.assertIn(says, " ".join(why))

    def test_a_repaired_race_passes(self) -> None:
        self.check(0, "as fast", [run(popped_load=SLOW)] * 2, [run()] * 2)

    def test_a_slow_race_fails_and_says_which(self) -> None:
        base = [run(popped_load=SLOW)] * 2
        self.check(1, "'popped+load' lost", base, base)
        self.check(1, "gaps in the sound", base, [run(docked={"underruns": 3})] * 2)
        self.check(1, "time drops", base, [run(closed={"drops": 2})] * 2)

    def test_a_game_that_is_slow_without_a_race_is_the_measure(self) -> None:
        slow = {"frames": 500, "drops": 30, "underruns": 5}
        every = {f"{p}_load": slow for p in ("plain", "closed", "docked", "popped")}
        self.check(0, "", [run(popped_load=SLOW)] * 2, [run(**every)] * 2)

    def test_load_that_does_not_slow_the_old_build_shows_nothing(self) -> None:
        self.check(3, "shows nothing", [run()] * 2, [run()] * 2)
        self.check(0, "", [run()] * 2, [run()] * 2, needs=False)

    def test_runs_that_disagree_give_no_verdict(self) -> None:
        base = [run(popped_load=SLOW)] * 2
        head = [run(), run(closed={"frames": 560})]
        self.check(3, "head: the runs differ by 4.1", base, head)
        # One that cannot keep up varies more, and that is allowed for.
        uneven = [run(popped_load=SLOW), run(popped_load=SLOW | {"frames": 480})]
        self.check(0, "", uneven, [run()] * 2)

    def test_what_was_not_a_race_is_not_judged(self) -> None:
        base = [run(popped_load=SLOW)] * 2
        for name, change, says in (
            ("closed", {"racing": 40}, "ghost was gone"),
            ("closed", {"race": False}, "no race running"),
            ("plain", {"race": True}, "a race running"),
            ("popped", {"popped": False}, "window was not"),
            ("docked", {"audio": False}, "no sound output"),
            ("closed", {"looks": 3, "racing": 3}, "hardly drawn"),
            ("plain", {"seconds": 31.0, "frames": 1800}, "hardly drawn"),
        ):
            self.check(3, says, base, [run(), run(**{name: change})])
        short = run()
        del short["phases"]["popped"]
        self.check(3, "'popped' is missing", base, [run(), short])

    def test_a_busy_idle_phase_gives_no_verdict(self) -> None:
        quiet = run(closed={"others": 1.5}, docked={"others": 0.2})
        self.assertEqual(rb.not_idle(quiet["phases"]), [])
        busy = run(closed={"others": 5.0}, docked={"others": 3.0})
        busy["problems"] = rb.not_idle(busy["phases"])
        self.check(3, "5.0 processors", [run(popped_load=SLOW)] * 2, [run(), busy])


class Table(unittest.TestCase):
    def test_every_phase_and_figure_is_there(self) -> None:
        base = rb.together([run(popped_load=SLOW)] * 2)
        head = rb.together([run(), run(popped_load={"late": 5})])
        text = rb.table(base, head)
        lines = [line for line in text.splitlines() if " base " in line or " head " in line]
        self.assertEqual(len(lines), 2 * (len(rb.PLAN) - 1))
        popped = lines[lines.index(next(x for x in lines if x.startswith("popped+load"))) :]
        for figure in ("47.0", "40", "19", "n/a"):
            self.assertIn(figure, popped[0].split())
        self.assertIn("60.1", popped[1].split())
        self.assertIn("10 %", popped[1])


class Build(unittest.TestCase):
    def test_the_driver_is_told_what_the_build_knows(self) -> None:
        self.assertNotIn("Some(status.ghost_late)\n", rb.driver_for("pub struct RaceStatus {}"))
        new = rb.driver_for("    pub ghost_late: bool,\n")
        self.assertIn("    Some(status.ghost_late) // RACE_BENCH_LATE\n", new)
        self.assertEqual(len(new.splitlines()), len(rb.DRIVER.read_text().splitlines()))

    def test_a_commit_without_the_place_is_refused(self) -> None:
        with self.assertRaises(rb.Refused):
            rb.with_hook("impl App {}\n")

    def test_only_the_driver_may_differ_from_the_commit(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            tree = Path(scratch)

            def git(*args: str) -> None:
                name = ["-c", "user.name=t", "-c", "user.email=t@invalid"]
                name += ["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]
                subprocess.run(["git", *name, *args], cwd=tree, check=True, capture_output=True)

            host, guest, other = tree / rb.HOST, tree / rb.GUEST, tree / "Cargo.toml"
            host.parent.mkdir(parents=True)
            host.write_text(RACE_OPS)
            other.write_text("[workspace]\n")
            (tree / ".gitignore").write_text("*.cfg\n")
            git("init", "-q")
            git("add", "-A")
            git("commit", "-qm", "it")
            good = rb.with_hook(RACE_OPS)
            guest.parent.mkdir()

            def prepared() -> None:
                host.write_text(good)
                guest.write_text("driver")
                other.write_text("[workspace]\n")

            prepared()
            self.assertIn("+" + rb.HOOK, rb.prove(tree, "driver"))
            for path, text, says in (
                (other, "[workspace]\nx = 1\n", "other changes"),
                (tree / "extra.rs", "", "other changes"),
                (tree / "local.cfg", "", "ignored files"),
                (guest, "another", "not the one"),
                (host, good.replace("x = 1", "x = 2"), "more than two lines"),
                (host, good + "// more\n", "more than two lines"),
            ):
                with self.assertRaisesRegex(rb.Refused, says):
                    was = path.exists()
                    path.write_text(text)
                    rb.prove(tree, "driver")
                prepared() if was else path.unlink()
            rb.prove(tree, "driver")


class Settings(unittest.TestCase):
    def test_a_copy_of_the_users_settings_is_silent_and_private(self) -> None:
        text = (
            "welcome_shown = true\n[audio]\nvolume = 0.8\nmuted = false\n"
            '[retroachievements]\ntoken = "secret"\n[recent_roms]\npaths = ["/a"]\n'
            '[netplay.relay]\nhost = "x"\n[graphics]\npacing = "vrr"\n'
        )
        kept = rb.settings_from(text)
        self.assertIn("volume = 0.0\nmuted = false\n", kept)
        self.assertIn('[graphics]\npacing = "vrr"\n', kept)
        self.assertTrue(kept.endswith("\n[retroachievements]\nhardcore = false\n"))
        for gone in ("secret", "/a", "relay"):
            self.assertNotIn(gone, kept)

    def test_the_plan_never_has_to_close_the_window(self) -> None:
        order = [p.removesuffix("+load") for p in rb.PLAN]
        self.assertEqual(order[:2], ["record", "plain"])
        rank = {"record": 0, "plain": 1, "closed": 2, "docked": 3, "popped": 4}
        self.assertEqual([rank[p] for p in order], sorted(rank[p] for p in order))
        self.assertEqual(copy.copy(rb.GHOST_MAP).suffix, ".toml")


if __name__ == "__main__":
    unittest.main()
