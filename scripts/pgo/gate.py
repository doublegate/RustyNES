#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Decide whether the profile-guided build of a release is shipped (pgo.yml).

  gate.py profile --profile M.profdata --llvm-profdata TOOL --binary BIN
      The profile was used: symbols of the emulator's crates that are in the binary are
      in the profile too. A profile is applied by symbol name, and the name holds a hash
      of how the crate was built, so a training program built another way trains nothing,
      and rustc says so only where nobody reads it. Until v3.8.3 that was every release.
  gate.py speed --plain BIN --pgo BIN [--min-pct 3.0] [--rounds 7] [--frames 600]
      Both training programs time the same frames in turn. Each round runs fresh COPIES
      of the two files: on some processors the speed belongs to the memory pages a file
      was given (docs/performance.md, T-CI-BENCH-ZEN5-PLACEMENT).
  gate.py same --plain BIN --pgo BIN [--frames 120]
      Both programs print a hash of picture, sound and cycles of every committed ROM.

Exit 0: yes. 1: no, with the reason. 3: this machine was too busy to say (`speed`). 2: the
question could not be asked: a program that crashed, output that is no result, a wrong
argument. pgo.yml keeps the plain build on 1 and 3 and fails on 2 (v3.8.4; until then a
crashed training program read as "not faster"). `speed` prints `speedup_pct=N` on its last
line, for the workflow.
"""

from __future__ import annotations

import argparse
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import traceback
from fractions import Fraction
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# The path every player runs: `nestest` renders, and decides. The other has rendering
# off; it must not pay for the first.
HEADLINE = "nestest"
ROWS = (HEADLINE, "flowing_palette")
MAX_LOSS_PCT = 1
# How far the median copy of one program may lie behind its fastest. Beyond it the machine was
# busy, or has slow and fast copies, and the difference of two programs is not what is seen.
MAX_SPREAD_PCT = 10
CRATES = ("rustynes_cpu", "rustynes_ppu", "rustynes_apu", "rustynes_mappers", "rustynes_core")


class Broken(Exception):
    """The gate got no answer it could judge."""


def run(*cmd: str) -> str:
    done = subprocess.run(cmd, capture_output=True, text=True)
    if done.returncode != 0:
        raise Broken(f"{cmd[0]} exited {done.returncode}: {done.stderr.strip()[-400:]}")
    return done.stdout


def parse_times(text: str) -> dict[str, int]:
    """`row nanoseconds` lines; every row once, and above zero, or it is not a result."""
    times: dict[str, int] = {}
    for line in text.splitlines():
        m = re.fullmatch(r"(\w+) (\d+)", line)
        if not m or m[1] in times or int(m[2]) == 0:
            raise Broken(f"not a timing: {line!r}")
        times[m[1]] = int(m[2])
    if set(times) != set(ROWS):
        raise Broken(f"rows {sorted(times)}, want {sorted(ROWS)}")
    return times


def judge_speed(
    plain: list[dict[str, int]], pgo: list[dict[str, int]], min_pct: float
) -> tuple[bool, float, list[str]]:
    """(ship it, speed-up of the headline row in per cent, what to say).

    By the medians AND by the fastest copies, whichever says less: where the copies of one
    program run at two speeds, a median can fall on either, and by chance on the better one
    for the new build. Exact fractions, so that 3 % is not more than 3 %.
    """

    def gain(row: str, of) -> Fraction:
        new, old = (Fraction(of(t[row] for t in times)) for times in (pgo, plain))
        return (1 - new / old) * 100

    both = {row: (gain(row, statistics.median), gain(row, min)) for row in ROWS}
    said = [
        f"{row}: {float(median):+.2f}% faster by the medians, {float(best):+.2f}% by the fastest copies"
        for row, (median, best) in both.items()
    ]
    ship = min(both[HEADLINE]) > Fraction(str(min_pct))
    if not ship:
        said.append(f"NO: {HEADLINE} is not more than {min_pct}% faster by both")
    for row in ROWS:
        if min(both[row]) < -MAX_LOSS_PCT:
            ship = False
            said.append(f"NO: {row} is more than {MAX_LOSS_PCT}% slower")
    return ship, float(min(both[HEADLINE])), said


def undecided(times: dict[str, list[dict[str, int]]]) -> list[str]:
    """Why these times say nothing about the programs, or an empty list."""
    said = []
    for name, rounds in times.items():
        for row in ROWS:
            of = [t[row] for t in rounds]
            spread = (Fraction(statistics.median(of)) / min(of) - 1) * 100
            if spread > MAX_SPREAD_PCT:
                said.append(
                    f"NOT DECIDED: {name}, {row}: the median copy is {float(spread):.1f}% "
                    f"behind the fastest; {MAX_SPREAD_PCT}% is allowed"
                )
    return said


def speed(args: argparse.Namespace) -> int:
    # By what each is, not by its path: a program can be compared with itself.
    binaries = {"plain": args.plain, "pgo": args.pgo}
    times: dict[str, list[dict[str, int]]] = {name: [] for name in binaries}
    with tempfile.TemporaryDirectory() as tmp:
        for i in range(args.rounds):
            for name in ("plain", "pgo") if i % 2 == 0 else ("pgo", "plain"):
                # Kept to the end: a deleted copy's pages would be the next one's.
                copy = str(Path(tmp) / f"trainer-{name}-{i}")
                shutil.copy(binaries[name], copy)
                times[name].append(parse_times(run(copy, "--time", str(args.frames))))
    ship, pct, said = judge_speed(times["plain"], times["pgo"], args.min_pct)
    print("\n".join(said))
    if why := undecided(times):
        print("\n".join(why))
        return 3
    print(f"speedup_pct={pct:.2f}")
    return 0 if ship else 1


def committed_roms() -> set[str]:
    """Every test ROM that git tracks: asked of git, not of the program under test."""
    listed = run("git", "-C", str(ROOT), "ls-files", "-z", "--", "tests/roms/*.nes")
    if roms := set(listed.split("\0")) - {""}:
        return roms
    raise Broken("git names no test ROM")


def parse_digest(text: str, roms: set[str]) -> dict[str, str]:
    """`path hash` lines, one for each ROM. Both programs share the code that lists the ROMs
    and prints the lines, so what it leaves out is left out on both sides (v3.8.4)."""
    digest: dict[str, str] = {}
    for line in text.splitlines():
        m = re.fullmatch(r"(tests/roms/.+\.nes) ([0-9a-f]{16})", line)
        if not m or m[1] in digest:
            raise Broken(f"not the hash of one more ROM: {line!r}")
        digest[m[1]] = m[2]
    # More than git has is somebody's own folder of ROMs, and is compared too.
    if missing := sorted(roms - digest.keys()):
        raise Broken(f"{len(missing)} of {len(roms)} ROMs were not run, {missing[0]} among them")
    return digest


def judge_same(plain: dict[str, str], pgo: dict[str, str]) -> list[str]:
    return [
        f"differs: {rom}: {plain.get(rom)} | {pgo.get(rom)}"
        for rom in sorted(plain.keys() | pgo.keys())
        if plain.get(rom) != pgo.get(rom)
    ]


def same(args: argparse.Namespace) -> int:
    roms = committed_roms()
    digests = [
        parse_digest(run(binary, "--digest", str(args.frames)), roms)
        for binary in (args.plain, args.pgo)
    ]
    found = judge_same(*digests)
    print("\n".join(found) or f"{len(digests[0])} ROMs, byte for byte the same")
    return 1 if found else 0


def emulator_symbols(text: str) -> set[str]:
    """Mangled names of functions of the emulator's crates, hash included.

    Both of rustc's schemes: `_ZN12rustynes_cpu...17h<hash>E` and `_RNv...rustynes_cpu`.
    """
    crates = "|".join(CRATES)
    # LTO adds `.llvm.<number>` to a function it had to make visible, another one each time.
    return {
        re.sub(r"\.llvm\.\d+$", "", m[0])
        for m in re.finditer(rf"\b_(?:ZN|R)[\w.$]*(?:{crates})[\w.$]*", text)
    }


def judge_profile(profiled: set[str], built: set[str]) -> str | None:
    """Why the profile did not reach the binary, or None."""
    if len(built) < 20:
        return f"only {len(built)} emulator functions in the binary; is it stripped?"
    known = built & profiled
    # Most of them, not all: a generic function made in the frontend has a name of its own.
    # The release's build has 98 %, and one without LTO 85 %.
    if len(known) * 2 < len(built):
        return (
            f"{len(known)} of the binary's {len(built)} emulator functions are in the profile: "
            "the training program's crates were built another way (scripts/pgo/run.sh)"
        )
    return None


def profile(args: argparse.Namespace) -> int:
    profiled = emulator_symbols(run(args.llvm_profdata, "show", "--all-functions", args.profile))
    built = emulator_symbols(run("nm", args.binary))
    why = judge_profile(profiled, built)
    print(why or f"{len(built & profiled)} of {len(built)} emulator functions have a profile")
    return 1 if why else 0


def positive(text: str) -> int:
    n = int(text)
    if n < 1:
        raise ValueError(text)
    return n


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    modes = parser.add_subparsers(required=True)
    p = modes.add_parser("speed")
    p.add_argument("--min-pct", type=float, default=3.0)
    p.add_argument("--rounds", type=positive, default=7)
    p.add_argument("--frames", type=positive, default=600)
    p.set_defaults(run=speed)
    q = modes.add_parser("same")
    q.add_argument("--frames", type=positive, default=120)
    q.set_defaults(run=same)
    for mode in (p, q):
        mode.add_argument("--plain", required=True)
        mode.add_argument("--pgo", required=True)
    r = modes.add_parser("profile")
    for name in ("--profile", "--llvm-profdata", "--binary"):
        r.add_argument(name, required=True)
    r.set_defaults(run=profile)
    args = parser.parse_args()
    try:
        return args.run(args)
    except Broken as e:
        print(f"gate.py: {e}", file=sys.stderr)
    except Exception:  # Python's own status for it is 1, which here is an answer
        traceback.print_exc()
    return 2


if __name__ == "__main__":
    sys.exit(main())
