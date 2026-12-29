#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of the rules of ``race_bench.py``: what it accepts as a build, when it gives a
verdict and which. No build, no window: run ``python3 -B scripts/perf/test_race_bench.py``.
"""

from __future__ import annotations

import argparse
import collections
import contextlib
import copy
import io
import json
import os
import random
import signal
import subprocess
import sys
import tempfile
import time
import tomllib
import unittest
from collections.abc import Iterator
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import race_bench as rb

RACE_OPS = "impl App {\n" + rb.HOOK_AT + "        let x = 1;\n    }\n}\n"


def phase(name: str, **other: object) -> dict:
    where = name.removesuffix("+load")
    got = dict(
        phase=name, seconds=10.0, frames=601, drops=0, bursts=0, underruns=0, audio=True,
        p50=16.6, p95=17.0, p99=18.0, max=20.0, samples=600, cost_p50=2.0, cost_p99=3.0,
        race=where != "plain", looks=50, window=50, racing=50 if where != "plain" else 0, late=0,
        docked=where in ("docked", "popped"), popped=where == "popped",
    )  # fmt: skip
    if "+load" not in name:
        got["others"] = 0.1
    return got | other


def run(**changes: dict) -> dict:
    """A run in which nothing went wrong, but for `changes` (`popped_load={...}`)."""
    phases = {}
    for name in rb.PLAN[1:]:
        phases[name] = phase(name, **changes.get(name.replace("+", "_"), {}))
    return {"phases": phases, "problems": [], "pacing": "?"}


SLOW = {"frames": 470, "drops": 40, "underruns": 19, "late": None}


def made(*phases: dict) -> list[dict]:
    """Runs from a few figures each: `{"plain_load": (fps, drops, gaps)}`."""
    runs = []
    for figures in phases:
        changes = {}
        for name, (speed, drops, gaps) in figures.items():
            changes[name] = {"frames": speed * 10, "drops": drops, "underruns": gaps}
        runs.append(run(**changes))
    return runs


OLD = [run(popped_load=SLOW)] * 2


class Verdict(unittest.TestCase):
    """The rule is above `verdict` and in docs/performance.md."""

    def check(self, word: str, says: str, base: list, head: list, known: bool = True) -> None:
        got, why = rb.verdict(base, head, known)
        self.assertEqual(got, word, why)
        self.assertIn(says, " ".join(why))

    def test_a_race_is_measured_by_the_plain_game_of_its_own_run(self) -> None:
        for says, word, runs in (
            # The three of the review of #837. A loss in the second run, that the first
            # run's plain game hid; a run that lost nothing, against the mean of two; and
            # a loss in both, that the mean hid in one.
            ("in 1 of 2 runs", rb.UNCLEAR, made(
                {"plain_load": (60, 10, 0), "popped_load": (60, 0, 0)},
                {"plain_load": (60, 0, 0), "popped_load": (60, 10, 0)},
            )),
            ("in 1 of 2 runs", rb.UNCLEAR, made(
                {"plain_load": (48.0, 0, 0), "popped_load": (48.0, 0, 0)},
                {"plain_load": (49.1, 0, 0), "popped_load": (47.0, 0, 0)},
            )),
            ("'popped+load'", rb.SLOWER, made(
                {"plain_load": (55.0, 0, 0), "popped_load": (54.0, 0, 0)},
                {"plain_load": (54.0, 0, 0), "popped_load": (53.0, 0, 0)},
            )),
            # A loss that is none of the mean.
            ("in 1 of 2 runs", rb.UNCLEAR, made({"closed": (59.4, 0, 0)}, {})),
            # The same with the sound, and on the idle machine.
            ("in 1 of 2 runs", rb.UNCLEAR, made(
                {"plain": (60, 0, 1), "closed": (60, 0, 0)}, {"closed": (60, 0, 2)},
            )),
            ("gaps in the sound", rb.SLOWER, made(
                {"plain": (60, 0, 1), "closed": (60, 0, 3)}, {"closed": (60, 0, 2)},
            )),
            # One more than the plain game is no loss; nor is a race that is even better.
            ("as fast", rb.PASS, made({"closed": (60, 1, 1)}, {"closed_load": (60, 1, 0)})),
        ):  # fmt: skip
            # The plain game of the base is like the head's, so that only the races count.
            plain = [{k: v for k, v in r["phases"].items() if k[:5] == "plain"} for r in runs]
            base = [{**r, "phases": r["phases"] | p} for r, p in zip(OLD, plain, strict=True)]
            for r in base:
                r["phases"]["popped+load"] = phase("popped+load")
                r["phases"]["docked+load"] = phase("docked+load", **SLOW | {"frames": 400})
            with self.subTest(runs=runs):
                self.check(word, says, base, runs)

    def test_what_is_no_difference(self) -> None:
        def lost(got: tuple, against: tuple) -> set:
            keys = ("frames", "drops", "underruns")
            a, b = (dict(zip(keys, one, strict=True), seconds=10.0) for one in (got, against))
            return set(rb.loss(a, b))

        self.assertEqual(lost((590, 1, 1), (595, 0, 0)), set())
        self.assertEqual(lost((589, 2, 2), (595, 0, 0)), {"fps", "drops", "underruns"})
        # The console runs at 60.1; 59.5 is as good, whatever the other did.
        self.assertEqual(lost((595, 0, 0), (610, 0, 0)), set())
        self.assertEqual(lost((594, 0, 0), (610, 0, 0)), {"fps"})
        self.assertEqual(lost((610, 0, 0), (500, 9, 9)), set())

    def test_a_loss_of_the_plain_game_is_seen_too(self) -> None:
        # All phases alike, so that no race loses against its own plain game.
        for figure in ({"frames": 500}, {"drops": 9}, {"underruns": 9}):
            for load in ("", "_load"):
                every = {f"{p}{load}": figure for p in ("plain", "closed", "docked", "popped")}
                self.check(rb.SLOWER, "compared with the base", OLD, [run(**every)] * 2)
                self.check(rb.UNCLEAR, "in 1 of 2 runs", OLD, [run(), run(**every)])
        # Slow in both builds: that is the load, and the measure of the races.
        slow = {f"{p}_load": {"frames": 500, "drops": 30, "underruns": 5}
                for p in ("plain", "closed", "docked", "popped")}  # fmt: skip
        base = [run(**(slow | {"popped_load": SLOW | {"frames": 440, "drops": 60}}))] * 2
        self.check(rb.PASS, "", base, [run(**slow)] * 2)
        # What one run of the base had too is not worse than the base.
        uneven = [run(popped_load=SLOW), run(plain_load={"drops": 5}, popped_load=SLOW)]
        self.check(rb.PASS, "", uneven, [run(), run(plain_load={"drops": 5})])

    def test_a_ghost_that_is_hardly_ever_shown_is_a_loss(self) -> None:
        self.check(rb.PASS, "", OLD, [run(popped_load={"late": 25})] * 2)
        self.check(rb.SLOWER, "ghost was hidden", OLD, [run(closed_load={"late": 26})] * 2)

    def test_a_race_that_was_slow_before_is_not_called_slower(self) -> None:
        self.check(rb.STILL_SLOW, "in the base too", OLD, OLD)
        self.check(rb.SLOWER, "", OLD, [run(popped_load=SLOW, closed_load=SLOW)] * 2)
        self.assertEqual(rb.STATUS[rb.STILL_SLOW], rb.BEHIND, "it does not keep up")

    def test_the_order_of_precedence(self) -> None:
        odd = {"drops": 9}
        void, slow = {"audio": False}, SLOW
        unclear = [run(docked=odd), run()]
        lost = [run(closed_load=slow)] * 2
        both = [run(closed_load=slow, docked=odd), run(closed_load=slow)]
        self.check(rb.PASS, "", OLD, [run()] * 2)
        self.check(rb.SLOWER, "", OLD, lost)
        self.check(rb.UNCLEAR, "", OLD, unclear)
        self.check(rb.UNCLEAR, "'closed+load'", OLD, both)
        self.check(rb.VOID, "no sound output", OLD, [both[0], run(closed_load=slow, plain=void)])
        self.assertEqual(
            [rb.STATUS[w] for w in (rb.VOID, rb.UNCLEAR, rb.SLOWER, rb.PASS)], [3, 3, rb.BEHIND, 0]
        )

    def test_load_that_does_not_slow_the_old_build_shows_nothing(self) -> None:
        self.check(rb.UNCLEAR, "shows nothing", [run()] * 2, [run()] * 2)
        self.check(rb.UNCLEAR, "shows nothing", [run(), run(popped_load=SLOW)], [run()] * 2)
        # On the idle machine it says nothing about the load.
        self.check(rb.UNCLEAR, "shows nothing", [run(closed=SLOW)] * 2, [run()] * 2)
        self.check(rb.PASS, "not known to slow", [run()] * 2, [run()] * 2, known=False)
        self.assertNotIn("not known", " ".join(rb.verdict(OLD, [run()] * 2, False)[1]))

    def test_a_machine_that_was_not_the_same_gives_no_verdict(self) -> None:
        # The plain game of one build, twice. A build that cannot keep up varies more.
        uneven = [run(), run(plain_load={"frames": 580})]
        self.check(rb.UNCLEAR, "head: the plain game", OLD, uneven)
        base = [run(popped_load=SLOW, plain_load={"frames": n}) for n in (400, 415)]
        self.check(rb.PASS, "", base, [run()] * 2)

    def test_a_game_that_is_not_sound_on_an_idle_machine_measures_nothing(self) -> None:
        for figure in ({"frames": 300}, {"drops": 5}, {"underruns": 5}):
            idle = {p: figure for p in ("plain", "closed", "docked", "popped")}
            base = [run(popped_load=SLOW, **idle)] * 2
            self.check(rb.UNCLEAR, "without load", base, [run(**idle)] * 2)

    def test_what_was_not_a_race_is_not_judged(self) -> None:
        for name, change, says in (
            ("closed", {"racing": 40}, "ghost was gone"),
            ("closed", {"race": False}, "no race running"),
            ("plain", {"race": True}, "a race running"),
            # Over again before the end.
            ("plain", {"racing": 5}, "a race running"),
            ("popped", {"popped": False}, "window was not"),
            ("docked", {"audio": False}, "no sound output"),
            # As it should be at the end, and closed for a while before.
            ("docked", {"window": 49}, "window was not"),
            ("closed", {"looks": 3, "racing": 3, "window": 3}, "hardly drawn"),
            ("plain", {"seconds": 31.0, "frames": 1800}, "hardly drawn"),
            ("plain", {"seconds": 0.0}, "no time"),
            ("plain", {"frames": 1200}, "too fast"),
            ("docked", {"frames": 1200}, "too fast"),
            # The game at speed and its window not: covered, or slow to draw.
            ("popped", {"looks": 25, "racing": 25, "window": 25}, "hardly drawn"),
            # A little slower is no excuse for it.
            ("popped", {"looks": 25, "racing": 25, "window": 25, "frames": 597}, "hardly drawn"),
        ):
            self.check(rb.VOID, says, OLD, [run(), run(**{name: change})])
        short = run()
        del short["phases"]["popped"]
        self.check(rb.VOID, "'popped' is missing", OLD, [run(), short])
        # A race that lost draws its window less often too: that is the finding.
        seldom = SLOW | {"looks": 22, "racing": 22, "window": 22}
        self.check(rb.PASS, "", [run(popped_load=seldom)] * 2, [run()] * 2)

    def test_one_run_of_a_build_gives_no_verdict(self) -> None:
        self.check(rb.UNCLEAR, "base: one run", OLD[:1], [run()] * 2)
        self.check(rb.UNCLEAR, "head: one run", OLD, [run()])

    def test_the_slow_release_is_known_without_its_tag(self) -> None:
        self.assertRegex(rb.KNOWN_SLOW, "^[0-9a-f]{40}$")
        # Where there is a tag, it is that commit. CI's checkout has none.
        with contextlib.suppress(rb.Refused):
            self.assertEqual(rb.resolve("refs/tags/v3.8.1"), rb.KNOWN_SLOW)

    def test_a_busy_idle_phase_gives_no_verdict(self) -> None:
        self.assertEqual(rb.not_idle({}), [])
        # Not known is not quiet.
        for unknown in ({"others": None}, {}):
            phases = run()["phases"]
            del phases["closed"]["others"]
            phases["closed"] |= unknown
            self.assertIn("'closed'", " ".join(rb.not_idle(phases)))
        quiet = run(closed={"others": 1.5}, docked={"others": 0.2})
        self.assertEqual(rb.not_idle(quiet["phases"]), [])
        busy = run(closed={"others": 5.0}, docked={"others": 3.0})
        busy["problems"] = rb.not_idle(busy["phases"])
        self.check(rb.VOID, "5.0 processors", OLD, [run(), busy])


class Properties(unittest.TestCase):
    """What holds of the verdict whatever the runs are."""

    def setUp(self) -> None:
        self.random = random.Random(837)

    def some_run(self, trouble: float) -> dict:
        """Figures near the limits of the rule, so that every outcome comes up."""
        pick, changes = self.random, {}
        for name in rb.PLAN[1:]:
            changes[name.replace("+", "_")] = one = {}
            if pick.random() < trouble:
                one["frames"] = pick.choice((601, 600, 595, 594, 590, 580, 480))
            if pick.random() < trouble:
                one["drops"] = pick.choice((0, 1, 2, 3, 10))
            if pick.random() < trouble:
                one["underruns"] = pick.choice((0, 1, 2, 3, 10))
            if pick.random() < trouble / 2:
                one["looks"] = one["window"] = looks = pick.choice((22, 29, 30, 50))
                one["racing"] = 0 if name.startswith("plain") else looks
                one["late"] = pick.choice((0, looks // 2, looks // 2 + 1, looks))
        return run(**changes)

    def cases(self, count: int = 2500) -> Iterator[tuple[list, list, bool]]:
        for _ in range(count):
            trouble = self.random.choice((0.02, 0.1, 0.4))
            runs = self.random.choice((2, 2, 3))
            base = [self.some_run(trouble) for _ in range(runs)]
            if self.random.random() < 0.5:
                for one in base:
                    one["phases"]["popped+load"] = phase("popped+load", **SLOW)
            head = [self.some_run(trouble) for _ in range(runs)]
            if self.random.random() < 0.1:
                for one in head:
                    one["phases"]["popped+load"] = phase("popped+load", **SLOW)
            if self.random.random() < 0.3:
                head = [copy.deepcopy(head[0]) for _ in range(runs)]
            yield base, head, self.random.random() < 0.5

    def test_every_outcome_comes_up(self) -> None:
        seen = collections.Counter(rb.verdict(*case)[0] for case in self.cases())
        for word in rb.STATUS:
            self.assertGreater(seen[word], 5, seen)

    def test_the_order_of_the_runs_does_not_matter(self) -> None:
        for base, head, known in self.cases():
            was = rb.verdict(base, head, known)[0]
            for _ in range(3):
                self.random.shuffle(base)
                self.random.shuffle(head)
                self.assertEqual(rb.verdict(base, head, known)[0], was)

    def test_a_worse_race_never_makes_a_pass(self) -> None:
        for base, head, known in self.cases():
            was = rb.verdict(base, head, known)[0]
            for _ in range(4):
                worse = copy.deepcopy(head)
                got = self.random.choice(worse)["phases"][self.random.choice(rb.PLAN[3:])]
                figure = self.random.choice(("frames", "drops", "underruns", "late"))
                by = self.random.choice((1, 2, 6, 15, 100))
                got[figure] = (
                    max(0, got[figure] - by) if figure == "frames" else (got[figure] or 0) + by
                )
                got["late"] = min(got["late"] or 0, got["looks"])
                now = rb.verdict(base, worse, known)[0]
                if was != rb.PASS:
                    self.assertNotEqual(now, rb.PASS, (figure, by, was))
                head, was = worse, now

    def test_a_worse_plain_game_never_makes_a_pass_of_a_loss(self) -> None:
        for base, head, known in self.cases():
            if rb.verdict(base, head, known)[0] != rb.SLOWER:
                continue
            # Everything under load is slower by the same amount, in all runs.
            for one in head:
                for name, got in one["phases"].items():
                    if name.endswith("+load"):
                        got["drops"] += 20
            self.assertNotEqual(rb.verdict(base, head, known)[0], rb.PASS)

    def test_a_build_is_never_slower_than_itself(self) -> None:
        for base, _, known in self.cases():
            same = copy.deepcopy(base)
            self.random.shuffle(same)
            self.assertNotEqual(rb.verdict(base, same, known)[0], rb.SLOWER)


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

    def test_an_option_is_not_a_commit(self) -> None:
        for option in ("--all", "--since=yesterday", "--git-dir"):
            with self.assertRaises(rb.Refused):
                rb.resolve(option)

    def test_only_a_hash_is_a_commit(self) -> None:
        for said in ("", "v3.8.1\n", "a" * 39, "a" * 40 + "\n" + "b" * 40):
            with mock.patch.object(rb, "git", return_value=said), self.assertRaises(rb.Refused):
                rb.resolve("x")

    def test_what_a_users_shell_says_about_builds_is_left_out(self) -> None:
        user = {
            "PATH": "/bin",
            "CARGO_HOME": "/c",
            "CARGO_ENCODED_RUSTFLAGS": "-Ctarget-cpu=native",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": "-Ctarget-cpu=native",
            "CARGO_PROFILE_RELEASE_LTO": "off",
            "RUSTUP_TOOLCHAIN": "nightly",
            "RUSTFLAGS": "-Copt-level=0",
        }
        user |= {"CFLAGS": "-O0", "CC_x86_64_unknown_linux_gnu": "tcc", "CARGO_INCREMENTAL": "1"}
        user |= {"RUSTC_WRAPPER": "/x", "GIT_DIR": "/elsewhere", "PKG_CONFIG_PATH": "/x"}
        user |= {"LIBRARY_PATH": "/x", "C_INCLUDE_PATH": "/x", "CPATH": "/x"}
        env = rb.build_env(user, Path("/h"), "abc", "-C target-cpu=x86-64", 2)
        self.assertEqual(
            env,
            {
                "PATH": "/bin",
                "CARGO_HOME": "/c",
                "CARGO_TARGET_DIR": "/h/target",
                "CARGO_BUILD_JOBS": "2",
                "RACE_BENCH_COMMIT": "abc",
                "RUSTFLAGS": "-C target-cpu=x86-64",
            },
        )

    def test_a_kept_program_is_the_one_its_recipe_built(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            home = Path(scratch)
            (home / "rustynes").write_text("program")
            self.assertFalse(rb.kept_build(home, "recipe"), "no record")
            record = {"recipe": "recipe", "sha256": rb.digest(home / "rustynes")}
            (home / "built.json").write_text(json.dumps(record))
            self.assertTrue(rb.kept_build(home, "recipe"))
            self.assertFalse(rb.kept_build(home, "another compiler"))
            (home / "rustynes").write_text("another program")
            self.assertFalse(rb.kept_build(home, "recipe"))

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


# Stands in for cargo and rustc. It notes how it was called, and "builds".
CARGO = """#!{python}
import json, os, pathlib, sys
args = sys.argv[1:]
if args[1:] in (["-vV"], ["-V"]):
    print("a compiler\\nhost: x86_64-unknown-linux-gnu")
    sys.exit()
with open({log!r}, "a") as log:
    print(json.dumps({{"cwd": os.getcwd(), "args": args}}), file=log)
out = pathlib.Path(os.environ["CARGO_TARGET_DIR"], args[args.index("--target") + 1], "release")
out.mkdir(parents=True)
(out / "rustynes").write_text("program of " + os.environ["RACE_BENCH_COMMIT"])
{then}
"""


class Building(unittest.TestCase):
    """`build` itself, of a repository with nothing in it, with a stand-in for cargo."""

    def setUp(self) -> None:
        # Not where TMPDIR says: that can be below a home folder with cargo settings.
        scratch = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(scratch.cleanup)
        self.top = Path(scratch.name).resolve()
        self.root, self.home, self.cache = (self.top / n for n in ("repo", "home", "cache"))
        for folder in (self.root, self.home, self.top / "bin"):
            folder.mkdir()
        files = {
            rb.HOST: RACE_OPS,
            "crates/rustynes-frontend/src/race/mod.rs": "",
            "rust-toolchain.toml": '[toolchain]\nchannel = "1.2.3"\n',
            ".cargo/config.toml": "[env]\n",
        }
        for name, text in files.items():
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / name).write_text(text)
        self.log = self.top / "log"
        self.log.touch()
        self.stand_in()
        env = {
            "PATH": f"{self.top / 'bin'}:{os.environ['PATH']}",
            "HOME": str(self.top),
            "CARGO_HOME": str(self.home),
            "XDG_CACHE_HOME": str(self.cache),
            "GIT_CONFIG_GLOBAL": str(self.top / "gitconfig"),
        }
        (self.top / "gitconfig").write_text(
            "[user]\nname = t\nemail = t@invalid\n[color]\nui = always\ndiff = always\n"
        )
        for patch in (mock.patch.dict(os.environ, env), mock.patch.object(rb, "ROOT", self.root)):
            patch.start()
            self.addCleanup(patch.stop)
        for command in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "it"]):
            subprocess.run(["git", *command], cwd=self.root, check=True, capture_output=True)
        self.sha = rb.resolve("HEAD")

    def stand_in(self, then: str = "") -> None:
        for name in ("cargo", "rustc"):
            text = CARGO.format(python=sys.executable, log=str(self.log), then=then)
            (self.top / "bin" / name).write_text(text)
            (self.top / "bin" / name).chmod(0o700)

    def build(self) -> Path:
        with contextlib.redirect_stdout(io.StringIO()):
            return rb.build("base", self.sha, self.root / "target/race-bench", 1)

    def calls(self) -> list[dict]:
        return [json.loads(line) for line in self.log.read_text().splitlines()]

    def test_it_is_built_away_from_the_checkout_and_kept_in_it(self) -> None:
        program = self.build()
        self.assertEqual(program.read_text(), f"program of {self.sha}")
        self.assertTrue(program.is_relative_to(self.root / "target"))
        call = self.calls()[0]
        self.assertTrue(Path(call["cwd"]).is_relative_to(self.cache), call["cwd"])
        # By name, or a `rustup override` of a folder above would choose another.
        self.assertEqual(call["args"][0], "+1.2.3")
        self.assertEqual(self.build(), program)
        self.assertEqual(len(self.calls()), 1, "used again")
        left = [p for p in self.cache.rglob("*") if p.is_file()]
        self.assertEqual(left, [], "the checkout and the build's output are gone")

    def test_a_cargo_setting_above_the_build_is_refused(self) -> None:
        for folder in (self.cache, self.top):
            for name in ("config", "config.toml"):
                setting = folder / ".cargo" / name
                setting.parent.mkdir(parents=True, exist_ok=True)
                setting.write_text("[profile.release]\nopt-level = 0\n")
                with self.assertRaisesRegex(rb.Refused, str(setting)):
                    self.build()
                setting.unlink()
        # The checkout's own, if the cache is somewhere in it.
        with mock.patch.dict(os.environ, {"XDG_CACHE_HOME": str(self.root / "target")}):
            self.assertRaisesRegex(rb.Refused, "repo/.cargo/config.toml", self.build)
        self.assertEqual(self.calls(), [])

    def test_either_file_of_the_users_own_settings_makes_another_build(self) -> None:
        programs = {self.build()}
        for name in ("config.toml", "config"):
            (self.home / name).write_text("[profile.release]\nopt-level = 1\n")
            programs.add(self.build())
        self.assertEqual(len(programs), 3)
        self.assertEqual(len(self.calls()), 3)
        # A file that names others is not all there is.
        (self.home / "config").write_text('include = ["more.toml"]\n')
        self.assertRaisesRegex(rb.Refused, "include", self.build)

    def test_settings_that_change_during_a_build_are_refused(self) -> None:
        self.stand_in(f"pathlib.Path({str(self.home / 'config')!r}).write_text('')")
        self.assertRaisesRegex(rb.Refused, "changed", self.build)
        self.assertEqual(list(self.root.glob("target/race-bench/*/built.json")), [])

    def test_what_a_killed_build_left_is_no_obstacle(self) -> None:
        with mock.patch.object(rb, "prove", side_effect=OSError):
            self.assertRaises(OSError, self.build)
        key = next(self.root.glob("target/race-bench/*")).name
        tree = rb.workshop() / key / "tree"
        # A folder git does not know, and one that it knows and that is gone.
        tree.mkdir(parents=True)
        (tree / "rest").touch()
        (tree.parent / "target").mkdir()
        (tree.parent / "target/old").touch()
        self.stand_in("sys.exit(out.parents[1].joinpath('old').exists())")
        self.build()
        next(self.root.glob("target/race-bench/*/built.json")).unlink()
        rb.git("worktree", "add", "--detach", str(tree), self.sha)
        rb.shutil.rmtree(tree)
        self.build()

    def test_a_git_hooks_variables_lead_nowhere_else(self) -> None:
        other = {n: str(self.top / "other") for n in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE")}
        with mock.patch.dict(os.environ, other):
            self.assertEqual(rb.resolve("HEAD"), self.sha)
            self.build()

    def test_a_missing_compiler_is_a_refusal(self) -> None:
        (self.top / "bin/rustc").write_text("#!/bin/sh\necho no such toolchain >&2\nexit 1\n")
        self.assertRaisesRegex(rb.Refused, "no such toolchain", self.build)
        with mock.patch.dict(os.environ, {"PATH": "/nowhere"}):
            self.assertRaisesRegex(rb.Refused, "rustc", rb.run_text, "rustc", "-V")


# Ways to write a login that a search for `[retroachievements]` does not see.
LOGINS = (
    '["retroachievements"]\ntoken = "hunter2"\n',
    "[ 'retroachievements' ]\ntoken = 'hunter2'\n",
    'retroachievements.token = "hunter2"\n',
    'retroachievements = { username = "u", token = "hunter2" }\n',
    '[retroachievements]\nnote = """\n[graphics]\n"""\ntoken = "hunter2"\n',
    '[graphics]\nnote = """\n[audio]\nntsc_filter = "hunter2"\n"""\n',
    '[audio]\nepsm_rhythm_rom = "/srv/hunter2"\ntoken = "hunter2"\n',
    # A section nobody has thought of yet, and a value that is not what its key says.
    '[cloud]\nkey = "hunter2"\n[audio]\nlatency_ms = { token = "hunter2" }\n',
    '[graphics.shader_stack]\ntoken = "hunter2"\npasses = [{ id = "crt", token = "hunter2",'
    ' params = { curve = 1.0, path = "hunter2" } }]\n',
    '[race]\ndisplay_name = "hunter2"\n[netplay.relay]\npassword = "hunter2"\n',
)


class Settings(unittest.TestCase):
    def test_no_way_to_write_a_login_gets_it_copied(self) -> None:
        for text in LOGINS:
            self.assertIn("hunter2", str(tomllib.loads(text)), "the example holds one")
            copy = rb.to_toml(rb.settings_from(text))
            self.assertNotIn("hunter2", copy, text)
            self.assertEqual(tomllib.loads(copy)["retroachievements"], {"hardcore": False})

    def test_what_bears_on_speed_is_taken_and_the_sound_is_off(self) -> None:
        got = rb.settings_from(
            '["graphics"]\npacing_mode = "vrr"\nntsc_filter = \'a "b" \\ c\'\n'
            '[graphics.shader_stack]\npasses = [{ id = "crt", params = { "k 1" = 0.5 } }]\n'
            "[audio]\nvolume = 0.8\nlatency_ms = 40\npan = [0.0, 1.0]\n"
            "[input]\nrun_ahead = 2\n[retroachievements]\nhardcore = true\n"
        )
        copy = tomllib.loads(rb.to_toml(got))
        self.assertEqual(copy, got)
        self.assertEqual(copy["graphics"]["pacing_mode"], "vrr")
        self.assertEqual(copy["graphics"]["ntsc_filter"], 'a "b" \\ c')
        passes = [{"id": "crt", "enabled": True, "params": {"k 1": 0.5}}]
        self.assertEqual(copy["graphics"]["shader_stack"]["passes"], passes)
        audio = {"sample_rate": 44100, "volume": 0.0, "latency_ms": 40, "pan": [0.0, 1.0]}
        self.assertEqual(copy["audio"], audio)
        self.assertEqual(copy["input"]["run_ahead"], 2)
        self.assertTrue(copy["welcome_shown"])
        self.assertFalse(copy["retroachievements"]["hardcore"])
        # Silent too if the file does not speak of sound, or there is none.
        self.assertEqual(rb.settings_from("")["audio"]["volume"], 0.0)

    def test_a_file_that_cannot_be_read_is_refused_without_its_content(self) -> None:
        for text in ('[a]\ntoken = "hunter2\n', "[hunter2]\n[hunter2]\n", "a = 1\nhunter2 = [\n"):
            with self.assertRaisesRegex(rb.Refused, "not a settings file") as refused:
                rb.settings_from(text)
            self.assertNotIn("hunter2", str(refused.exception))

    def test_the_code_lies_as_in_the_release(self) -> None:
        release = (rb.ROOT / ".github/workflows/release.yml").read_text()
        aligned = release.split("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS: \"", 1)[1]
        self.assertTrue(rb.FLAGS["x86_64-unknown-linux-gnu"].endswith(" " + aligned.split('"')[0]))

    def test_the_program_still_says_that_it_refuses_a_file(self) -> None:
        config = rb.ROOT / "crates/rustynes-frontend/src/config.rs"
        self.assertIn(rb.NOT_TAKEN[1], config.read_text())

    def test_a_missing_file_or_an_open_program_is_found_before_a_build(self) -> None:
        def never(*_: object) -> None:
            self.fail("it built first")

        args = argparse.Namespace(
            hidden=False, repeat=2, hogs=1, jobs=1, build_only=False, config=None,
            base=rb.KNOWN_SLOW, head="HEAD",
        )  # fmt: skip
        tools = mock.patch.object(rb.shutil, "which", return_value="/bin/true")
        with tools, mock.patch.object(rb, "build", never):
            with (
                mock.patch.object(rb, "others_running", return_value=["rustynes (1)"]),
                self.assertRaisesRegex(rb.Refused, "another RustyNES"),
            ):
                rb.prepare(args)
            with (
                mock.patch.object(rb, "others_running", return_value=[]),
                mock.patch.object(rb, "ROM", Path("/nowhere.nes")),
                self.assertRaisesRegex(rb.Refused, "nowhere.nes is missing"),
            ):
                rb.prepare(args)

    def test_cargo_settings_that_cannot_be_read_are_named(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder)
            (home / "config.toml").write_text('token = "hunter2\n')
            with (
                mock.patch.dict(os.environ, {"CARGO_HOME": folder}),
                self.assertRaisesRegex(rb.Refused, "cannot read .*config.toml") as refused,
            ):
                rb.settings_for(home / "build" / "tree")
            self.assertNotIn("hunter2", str(refused.exception))

    def test_control_characters_survive(self) -> None:
        odd = {"a": {"b": 'tab\t, line\n, bell\x07, del\x7f, quote", e\u0301, \U0001f3a7'}}
        self.assertEqual(tomllib.loads(rb.to_toml(odd)), odd)

    def test_the_plan_never_has_to_close_the_window(self) -> None:
        order = [p.removesuffix("+load") for p in rb.PLAN]
        self.assertEqual(order[:2], ["record", "plain"])
        rank = {"record": 0, "plain": 1, "closed": 2, "docked": 3, "popped": 4}
        self.assertEqual([rank[p] for p in order], sorted(rank[p] for p in order))


SHA = "c" * 40
# Stands in for the program: what it finds goes to a file beside it, then it does what
# its second part says.
PROGRAM = """#!{python}
import json, os, pathlib, stat, sys, time
config = pathlib.Path(os.environ["RUSTYNES_CONFIG_DIR"]) / "config.toml"
seen = {{"mode": stat.S_IMODE(config.stat().st_mode), "text": config.read_text(),
        "argv": sys.argv[1:], "pid": os.getpid()}}
(pathlib.Path(__file__).parent / "seen.json").write_text(json.dumps(seen))
def say(**what):
    print("RACE_BENCH " + json.dumps(what), flush=True)
def other(_):
    print("a line of a library", flush=True)
{first}
{then}
"""


class Run(unittest.TestCase):
    """One run, of a program that is a script, in a folder with an awkward name."""

    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.top = Path(scratch.name) / 'it\'s a $(touch x) "folder"'
        self.top.mkdir()
        self.config = self.top / "mine.toml"
        self.config.write_text(
            '[audio]\nlatency_ms = 40\n["retroachievements"]\ntoken = "hunter2"\n'
        )

    def go(self, then: str, first: str = f'say(commit="{SHA}")') -> dict:
        program = self.top / "rustynes-stand-in"
        program.write_text(PROGRAM.format(python=sys.executable, first=first, then=then))
        program.chmod(0o700)
        settings = rb.to_toml(rb.settings_from(self.config.read_text()))
        args = argparse.Namespace(settings=settings, hidden=False, hogs=1)
        return rb.run_once(program, SHA, self.top / "run", args)

    def seen(self) -> dict:
        return json.loads((self.top / "seen.json").read_text())

    def nothing_left(self) -> None:
        self.assertFalse((self.top / "run" / "config").exists(), "the settings are deleted")
        with self.assertRaises(ProcessLookupError):
            os.kill(self.seen()["pid"], 0)

    def test_a_run_is_followed_to_its_end(self) -> None:
        got = self.go(
            "print('{ \"a library\": says this')\n"
            "print('{}')\n"
            "say(begin='closed', said='line\\nand \"quote\"')\n"
            "say(phase='closed', looks=50)\n"
            "print('rustynes: pacing = Vsync', file=sys.stderr, flush=True)\n"
            "say(done=True)"
        )
        self.assertEqual(got["phases"]["closed"]["said"], 'line\nand "quote"')
        self.assertEqual(got["pacing"], "pacing = Vsync")
        seen = self.seen()
        self.assertEqual(seen["mode"], 0o600)
        self.assertEqual(seen["argv"], [str(rb.ROM)])
        self.assertIn("latency_ms = 40", seen["text"])
        self.assertNotIn("hunter2", seen["text"])
        self.nothing_left()

    def test_the_settings_are_the_owners_from_the_first_byte(self) -> None:
        was = os.umask(0)
        try:
            with mock.patch.object(rb.os, "fdopen", side_effect=self.look_at_the_mode):
                self.assertRaises(OSError, self.go, "say(done=True)")
        finally:
            os.umask(was)
        self.assertEqual(self.mode, 0o600)

    def look_at_the_mode(self, file: int, *_more: object, **_named: object) -> None:
        self.mode = os.fstat(file).st_mode & 0o777
        os.close(file)
        raise OSError

    def test_whatever_ends_a_run_the_settings_go(self) -> None:
        for n, (then, says) in enumerate(
            (
                ("sys.exit(5)", r"ended early \(5\)"),
                ("print('RACE_BENCH {not json', flush=True); time.sleep(60)", "no sense"),
                ("print('RACE_BENCH [1]', flush=True); time.sleep(60)", "no sense"),
                ("say(commit='other'); time.sleep(60)", "the program is other"),
                (
                    "print('rustynes: config x unusable, using defaults', file=sys.stderr, flush=True)\n"
                    f"say(commit='{SHA}'); time.sleep(60)",
                    "did not take the settings",
                ),
            )
        ):
            with (
                self.subTest(says),
                mock.patch.object(rb, "stop", lambda child, wait=0: STOP(child, 0)),
            ):
                with self.assertRaisesRegex(rb.Refused, says):
                    self.go(then)
                self.nothing_left()
                (self.top / "run").rename(self.top / str(n))

    def test_a_program_that_does_not_say_what_it_is_is_refused(self) -> None:
        with mock.patch.object(rb, "stop", lambda child, wait=0: STOP(child, 0)):
            for n, then in enumerate(("say(begin='plain')", "say(done=True)")):
                with self.assertRaisesRegex(rb.Refused, "which commit"):
                    self.go(then + "; time.sleep(60)", first="other(1)")
                (self.top / "run").rename(self.top / str(n))

    def test_load_that_ended_early_is_no_load(self) -> None:
        with (
            mock.patch.object(rb, "HOG", ["true"]),
            mock.patch.object(rb, "stop", lambda child, wait=0: STOP(child, 0)),
            self.assertRaisesRegex(rb.Refused, "load"),
        ):
            self.go(
                "say(begin='plain+load', said=''); time.sleep(1)\n"
                "say(phase='plain+load'); time.sleep(60)"
            )

    def test_a_script_in_the_background_can_end_a_program_too(self) -> None:
        # Where a shell has made its background jobs, and their children, ignore SIGINT.
        was = signal.signal(signal.SIGINT, signal.SIG_IGN)
        try:
            command = [sys.executable, "-c", "import time; time.sleep(60)"]
            child = subprocess.Popen(command, start_new_session=True)
        finally:
            signal.signal(signal.SIGINT, was)
        with child:
            rb.stop(child, 0)
        self.assertEqual(child.returncode, -signal.SIGTERM)

    def test_an_interrupt_in_mid_run_deletes_them_too(self) -> None:
        with (
            mock.patch.object(rb.Load, "set", side_effect=[KeyboardInterrupt, None]),
            mock.patch.object(rb, "stop", lambda child, wait=0: STOP(child, 0)),
            self.assertRaises(KeyboardInterrupt),
        ):
            self.go("say(begin='plain+load'); time.sleep(60)")
        self.nothing_left()

    def test_what_a_killed_script_started_ends_with_it(self) -> None:
        script = (
            f"import sys, time; sys.path.insert(0, {str(Path(rb.__file__).parent)!r})\n"
            "import race_bench as rb\nload = rb.Load(2)\nload.set(True)\n"
            "print(*[p.pid for p in load.running], flush=True)\ntime.sleep(60)\n"
        )
        command = [sys.executable, "-B", "-c", script]
        with subprocess.Popen(command, stdout=subprocess.PIPE, text=True) as runner:
            pids = [int(p) for p in runner.stdout.readline().split()]
            self.assertEqual(len(pids), 2)
            for pid in pids:
                self.addCleanup(self.kill, pid)
            # Until each is the load itself and no longer what starts it.
            self.until(lambda: all(self.name(p) == "sha256sum" for p in pids))
            runner.send_signal(signal.SIGKILL)
        self.until(lambda: not any(self.name(p) == "sha256sum" for p in pids))

    def until(self, true: object) -> None:
        limit = time.monotonic() + 20
        while not true():
            self.assertLess(time.monotonic(), limit)
            time.sleep(0.02)

    def kill(self, pid: int) -> None:
        if self.name(pid) == "sha256sum":
            os.kill(pid, signal.SIGKILL)

    @staticmethod
    def name(pid: int) -> str:
        try:
            return Path(f"/proc/{pid}/comm").read_text().strip()
        except OSError:
            return ""


STOP = rb.stop


class Machine(unittest.TestCase):
    def test_a_program_whose_file_is_hidden_from_us_is_seen_by_name(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            for pid, comm, exe in (
                ("11", "rustynes", None),
                ("12", "renamed", "/x/rustynes (deleted)"),
                ("13", "other", "/x/other"),
            ):
                (root / pid).mkdir()
                (root / pid / "comm").write_text(comm + "\n")
                if exe:
                    (root / pid / "exe").symlink_to(exe)
            self.assertEqual(sorted(rb.others_running(root)), ["renamed (12)", "rustynes (11)"])

    def test_a_watch_that_never_began_does_not_say_quiet(self) -> None:
        watch = rb.IdleWatch(os.getpid())
        watch.end()
        self.assertIsNone(watch.cores())
        watch.mark()
        self.assertGreaterEqual(watch.cores(), 0.0)

    def test_the_driver_has_one_way_to_speak(self) -> None:
        driver = rb.DRIVER.read_text()
        self.assertEqual(driver.count("println!"), 1)
        self.assertIn(f'println!("{rb.MARK}{{what}}");', driver)


class Status(unittest.TestCase):
    """What the command ends with. A result is `BEHIND` or 0, and nothing else ends so."""

    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.top = Path(scratch.name)
        self.said = io.StringIO()

    def command(self, *args: str, runs: object = None, **patches: object) -> int:
        """The exit status, with builds and runs that are made up."""
        kept = {
            "ROOT": self.top,
            "resolve": lambda name: {"HEAD": "a" * 40}.get(name, name),
            "build": lambda *_: Path("/x"),
            "busy_reasons": lambda _limit: [],
            "others_running": list,
            "run_once": runs or (lambda *_: run()),
            "user_config": lambda: self.top / "config.toml",
            "uncommitted": bool,
        } | patches
        (self.top / "target/race-bench").mkdir(parents=True, exist_ok=True)
        with (
            mock.patch.multiple(rb, **kept),
            mock.patch.object(sys, "argv", ["race_bench.py", *args]),
            mock.patch.object(sys, "stdout", io.TextIOWrapper(io.BytesIO())) as out,
            contextlib.redirect_stderr(self.said),
        ):
            status = rb.command()
            out.seek(0)
            self.said.write(out.read())
        return status

    @staticmethod
    def of(base: dict, head: dict) -> object:
        return lambda _program, sha, *_: base if sha == rb.KNOWN_SLOW else head

    def test_results(self) -> None:
        slow = run(popped_load=SLOW)
        self.assertEqual(self.command(runs=self.of(slow, run())), 0)
        self.assertEqual(self.command(runs=self.of(slow, slow)), rb.BEHIND)
        self.assertEqual(self.command(runs=self.of(run(), run())), 3, "nothing was slow")
        self.assertEqual(self.command("--repeat", "1", runs=self.of(slow, run())), 3)
        self.assertEqual(self.command("--build-only"), 0)
        self.assertIn("No race was run", self.said.getvalue())
        # Python ends with 1 by itself, for a crash or a file that is not there.
        self.assertNotIn(rb.BEHIND, (0, 1, 2, 3))

    def test_whatever_goes_wrong_before_a_run_is_a_refusal(self) -> None:
        def fails(error: Exception) -> object:
            return mock.Mock(side_effect=error)

        for error in (rb.Refused("no"), OSError("disk"), ValueError("odd"), KeyError("k")):
            for name in ("resolve", "build", "others_running", "busy_reasons"):
                with self.subTest(name, error=error):
                    self.assertEqual(self.command(**{name: fails(error)}), 2)
        for name in ("user_config", "tempfile"):
            broken = mock.Mock(side_effect=PermissionError)
            broken.mkdtemp = broken
            self.assertEqual(self.command(**{name: broken}), 2, name)
        bad = self.top / "bad.toml"
        for text in (b"\xff\xfe", b"[audio"):
            bad.write_bytes(text)
            build = mock.Mock()
            self.assertEqual(self.command("--config", str(bad), build=build), 2, text)
            build.assert_not_called()
        # What is taken is said, so that a value of the wrong kind is seen to be missing.
        bad.write_text('[audio]\nlatency_ms = "x"\ndrc = true\n')
        self.command("--config", str(bad), "--build-only")
        self.assertRegex(self.said.getvalue(), r"Settings taken.*: audio\.drc\n")
        # Nor is what every run gets anyway said to be the file's.
        bad.write_text(
            '[audio]\nvolume = 0.8\nsample_rate = "bad"\n[graphics]\nx = 1\n[input.player1]\n'
        )
        self.command("--config", str(bad), "--build-only")
        self.assertRegex(self.said.getvalue(), r"Settings taken.*: none\n")
        for limit in ("nan", "inf", "-1", "much"):
            with mock.patch.dict(os.environ, {"QUIET_LOAD": limit}):
                self.assertEqual(self.command(), 2, limit)
        for missing in ("setpriv", "sha256sum"):
            which = lambda name, gone=missing: None if name == gone else "/x"  # noqa: E731
            with mock.patch.object(rb.shutil, "which", which):
                self.assertEqual(self.command(), 2, missing)
                self.assertIn(missing, self.said.getvalue())
        with mock.patch.dict(os.environ, {"XDG_RUNTIME_DIR": ""}):
            self.assertEqual(self.command("--hidden"), 2)

    def test_whatever_goes_wrong_in_a_run_is_no_verdict(self) -> None:
        for error in (rb.Refused("ended early"), OSError("disk"), KeyError("p50"), TypeError()):
            ends = mock.Mock(side_effect=[run(), error])
            self.assertEqual(self.command(runs=ends), 3, error)
            self.assertIn("NO VERDICT", self.said.getvalue())
        # A figure that is missing, found only when it is judged.
        broken = run(docked={"drops": None})
        self.assertEqual(self.command(runs=lambda *_: broken), 3)
        # Another one opened while the last run was going on, of runs that would pass.
        good = self.of(run(popped_load=SLOW), run())
        opened = mock.Mock(side_effect=[[]] * 4 + [["another"]])
        self.assertEqual(self.command(others_running=opened, runs=good), 3)
        self.assertIn("another", self.said.getvalue())

    def test_a_busy_machine_gives_no_verdict(self) -> None:
        slow = self.of(run(popped_load=SLOW), run())
        self.assertEqual(self.command(busy_reasons=lambda _limit: ["busy"], runs=slow), 3)
        self.assertEqual(
            self.command("--allow-busy", busy_reasons=lambda _limit: ["busy"], runs=slow), 3
        )

    def test_an_interrupt_is_not_a_result(self) -> None:
        self.assertEqual(self.command(runs=mock.Mock(side_effect=KeyboardInterrupt)), 130)


if __name__ == "__main__":
    unittest.main()
