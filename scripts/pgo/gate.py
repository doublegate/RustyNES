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

Exit 0: yes. 1: no, with the reason. 2: nothing was decided. `speed` prints
`speedup_pct=N` on its last line, for the workflow.
"""

from __future__ import annotations

import argparse
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
from pathlib import Path

# The path every player runs: `nestest` renders, and decides. The other has rendering
# off; it must not pay for the first.
HEADLINE = "nestest"
ROWS = (HEADLINE, "flowing_palette")
MAX_LOSS_PCT = 1.0
CRATES = ("rustynes_cpu", "rustynes_ppu", "rustynes_apu", "rustynes_mappers", "rustynes_core")


def run(*cmd: str) -> str:
    done = subprocess.run(cmd, capture_output=True, text=True)
    if done.returncode != 0:
        raise SystemExit(f"gate.py: {cmd[0]} exited {done.returncode}: {done.stderr.strip()[-400:]}")
    return done.stdout


def parse_times(text: str) -> dict[str, int]:
    """`row nanoseconds` lines; every row once, and above zero, or it is not a result."""
    times: dict[str, int] = {}
    for line in text.splitlines():
        m = re.fullmatch(r"(\w+) (\d+)", line)
        if not m or m[1] in times or int(m[2]) == 0:
            raise ValueError(f"not a timing: {line!r}")
        times[m[1]] = int(m[2])
    if set(times) != set(ROWS):
        raise ValueError(f"rows {sorted(times)}, want {sorted(ROWS)}")
    return times


def judge_speed(
    plain: list[dict[str, int]], pgo: list[dict[str, int]], min_pct: float
) -> tuple[bool, float, list[str]]:
    """(ship it, speed-up of the headline row in per cent, what to say)."""
    gain = {
        row: (1 - statistics.median(t[row] for t in pgo) / statistics.median(t[row] for t in plain))
        * 100
        for row in ROWS
    }
    said = [f"{row}: {pct:+.2f}% faster" for row, pct in gain.items()]
    ship = gain[HEADLINE] > min_pct
    if not ship:
        said.append(f"NO: {HEADLINE} is not more than {min_pct}% faster")
    for row in ROWS:
        if gain[row] < -MAX_LOSS_PCT:
            ship = False
            said.append(f"NO: {row} is more than {MAX_LOSS_PCT}% slower")
    return ship, gain[HEADLINE], said


def speed(args: argparse.Namespace) -> int:
    times: dict[str, list[dict[str, int]]] = {args.plain: [], args.pgo: []}
    with tempfile.TemporaryDirectory() as tmp:
        for i in range(args.rounds):
            order = (args.plain, args.pgo) if i % 2 == 0 else (args.pgo, args.plain)
            for binary in order:
                copy = str(Path(tmp) / "trainer")
                shutil.copy(binary, copy)
                times[binary].append(parse_times(run(copy, "--time", str(args.frames))))
                Path(copy).unlink()
    ship, pct, said = judge_speed(times[args.plain], times[args.pgo], args.min_pct)
    print("\n".join(said))
    print(f"speedup_pct={pct:.2f}")
    return 0 if ship else 1


def judge_same(plain: str, pgo: str) -> list[str]:
    a, b = plain.splitlines(), pgo.splitlines()
    if len(a) < 300:
        return [f"only {len(a)} ROMs were run; the list is broken"]
    if len(a) != len(b):
        return [f"{len(a)} ROMs against {len(b)}"]
    return [f"differs: {x}  |  {y}" for x, y in zip(a, b) if x != y]


def same(args: argparse.Namespace) -> int:
    outputs = [run(binary, "--digest", str(args.frames)) for binary in (args.plain, args.pgo)]
    found = judge_same(*outputs)
    print("\n".join(found) or f"{len(outputs[0].splitlines())} ROMs, byte for byte the same")
    return 1 if found else 0


def emulator_symbols(text: str) -> set[str]:
    """Mangled names of functions of the emulator's crates, hash included.

    Both of rustc's schemes: `_ZN12rustynes_cpu...17h<hash>E` and `_RNv...rustynes_cpu`.
    """
    crates = "|".join(CRATES)
    return {
        m[0]
        for m in re.finditer(rf"\b_(?:ZN|R)[\w.$]*(?:{crates})[\w.$]*", text)
        if "llvm" not in m[0]
    }


def judge_profile(profiled: set[str], built: set[str]) -> str | None:
    """Why the profile did not reach the binary, or None."""
    if len(built) < 20:
        return f"only {len(built)} emulator functions in the binary; is it stripped?"
    known = built & profiled
    # Not a share of them: a generic function made in the frontend has a name of its own.
    if len(known) < 20:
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


def main() -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    modes = parser.add_subparsers(required=True)
    p = modes.add_parser("speed")
    p.add_argument("--min-pct", type=float, default=3.0)
    p.add_argument("--rounds", type=int, default=7)
    p.add_argument("--frames", type=int, default=600)
    p.set_defaults(run=speed)
    q = modes.add_parser("same")
    q.add_argument("--frames", type=int, default=120)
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
    except ValueError as e:
        print(f"gate.py: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
