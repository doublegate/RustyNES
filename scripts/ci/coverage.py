#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Line coverage of the workspace's lib tests, each few tests in a process of their own.

    python3 scripts/ci/coverage.py --fail-under-lines 70 [-p PACKAGE]... [--jobs N]

What ``cargo llvm-cov --workspace --lib`` does, but for how the tests are run. A build with
coverage counts every region it runs in memory, and all threads of a process count in the SAME
memory: an emulated frame took 38 ms with one test thread and 240 ms with four (2026-12-19). What
that costs depends on the processor, and the hosted runners are of several kinds, so the job took
about 30 minutes on some and 63 to 90 on others for the same code (T-CI-COVERAGE-SLOW). Two
processes share no counters. So the test binaries are built as usual, asked for their tests, and
run several at a time, one thread each, a batch of tests per process.

``cargo llvm-cov nextest`` would do the same, but it asks Cargo for the workspace with all
features on, and two of ours exclude each other (the Lua backends of rustynes-script).

Every test the binaries list has to be accounted for in what they report, or the run fails: a
batch that ran nothing must not pass for one that passed. Needs cargo-llvm-cov.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BATCH = 12  # small enough that no process holds several long tests while others stand idle
RESULT = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;", re.MULTILINE)


def coverage_env(listing: str) -> dict[str, str]:
    """The variables of ``cargo llvm-cov show-env``: ``NAME=value`` lines, some values quoted."""
    out = {}
    for line in listing.splitlines():
        name, sep, value = line.partition("=")
        if sep:
            quoted = len(value) > 1 and value[0] == value[-1] == "'"
            out[name] = value[1:-1].replace("'\\''", "'") if quoted else value
    return out


def target_dir(given: str | None) -> Path:
    """The folder `cargo llvm-cov` itself builds in. CI's cache holds the dependencies built there,
    and cleaning it leaves an ordinary build alone."""
    return ROOT / (given or "target") / "llvm-cov-target"


def test_binaries(messages: str) -> list[tuple[Path, Path]]:
    """(executable, its package's directory) of each test binary cargo built, in order."""
    out = []
    for line in messages.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"]:
            out.append((Path(m["executable"]), Path(m["manifest_path"]).parent))
    return out


def listed(text: str) -> list[str]:
    """The test names in the output of ``BINARY --list --format terse``."""
    return [line.removesuffix(": test") for line in text.splitlines() if line.endswith(": test")]


def batches(names: list[str], size: int = BATCH) -> list[list[str]]:
    """The names dealt out like cards, so that neighbours (one module's long tests) part."""
    count = -(-len(names) // size)
    return [names[i::count] for i in range(count)]


def run_batch(exe: Path, cwd: Path, names: list[str]) -> tuple[int, str]:
    """How many of the tests are accounted for, and what to print when something is wrong."""
    cmd = [str(exe), "--test-threads=1", "--exact", *names]
    env = {**os.environ, "CARGO_MANIFEST_DIR": str(cwd)}
    done = subprocess.run(
        cmd, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False
    )
    text = done.stdout.decode("utf-8", errors="replace")
    # The last one: a test may print such a line itself.
    results = RESULT.findall(text)
    seen = sum(map(int, results[-1])) if results else 0
    if done.returncode == 0 and seen == len(names):
        return seen, ""
    return (
        seen,
        f"{exe.name}: exit {done.returncode}, {seen} of {len(names)} tests reported\n{text}",
    )


def main() -> int:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    ap.add_argument("-p", "--package", action="append", default=[], help="instead of the workspace")
    ap.add_argument("--fail-under-lines", default="0", help="percent of lines; below it, exit 1")
    ap.add_argument("--jobs", type=int, default=os.cpu_count() or 1, help="processes at a time")
    a = ap.parse_args()
    what = [x for p in a.package for x in ("-p", p)] or ["--workspace"]

    def cargo(*args: str, **kw) -> subprocess.CompletedProcess:
        return subprocess.run(["cargo", *args], cwd=ROOT, text=True, check=True, **kw)

    os.environ["CARGO_TARGET_DIR"] = str(target_dir(os.environ.get("CARGO_TARGET_DIR")))
    os.environ.update(coverage_env(cargo("llvm-cov", "show-env", stdout=subprocess.PIPE).stdout))
    # An earlier run's counts would be added to this one's, and the report counts every test
    # binary it finds: one that is no longer built would stand there as code no test runs.
    cargo("llvm-cov", "clean", "--workspace")
    built = cargo(
        "test", *what, "--lib", "--no-run", "--message-format=json-render-diagnostics",
        stdout=subprocess.PIPE,
    ).stdout  # fmt: skip
    started, total, seen, failures = time.monotonic(), 0, 0, []
    with ThreadPoolExecutor(max_workers=max(1, a.jobs)) as pool:
        work = []
        for exe, cwd in test_binaries(built):
            names = listed(
                subprocess.run(
                    [str(exe), "--list", "--format", "terse"],
                    cwd=cwd, check=True, capture_output=True, text=True,
                ).stdout
            )  # fmt: skip
            total += len(names)
            work += [pool.submit(run_batch, exe, cwd, b) for b in batches(names)]
        for n, done in enumerate(as_completed(work), 1):
            ran, trouble = done.result()
            seen += ran
            if trouble:
                failures.append(trouble)
                print(trouble, flush=True)
            if n % 25 == 0 or n == len(work):
                took = time.monotonic() - started
                print(f"[{took:6.0f} s] {n} of {len(work)} batches, {seen} tests", flush=True)
    if not total or failures or seen != total:
        print(f"coverage: {len(failures)} batch(es) failed; {seen} of {total} tests reported")
        return 1
    print(f"coverage: {total} tests, none failed")
    report = ["llvm-cov", "report", "--summary-only", "--fail-under-lines", a.fail_under_lines]
    return subprocess.run(["cargo", *report], cwd=ROOT, check=False).returncode


if __name__ == "__main__":
    sys.exit(main())
