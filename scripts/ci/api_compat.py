#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Does the public Rust API of the library crates still have everything a release had?

A patch or minor release may add to it and not take away (VERSION-PLAN.md, "Version
number components"). This runs `cargo semver-checks` (0.52.0) for each library crate against a tag:

    python3 -B scripts/ci/api_compat.py [--base v3.8.2] [crate ...]

Without `--base` it is the newest tag before HEAD, so that a release's own commit is compared
with the release before and not with itself. It builds each crate's documentation twice,
so it takes minutes. Exit status: 0 nothing is gone, 1 something is, 2 a crate was not
compared, which includes a tool that did not run or ran no checks. Its predecessor, a
script by hand, ended in the middle of the crates and was read as a success (v3.8.3).

The tool has no lint for a parameter or a return value of another type, so the signatures
are compared here too, from the two JSON files it builds (`api_signatures.py` says what that
does not see).

A break somebody decided on goes into ACCEPTED with its reason, for the release it is in.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import api_signatures  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]

# Programs, bridges to other languages and test helpers. Every other crate with a library is
# checked, so a new one is too.
NOT_LIBRARIES = {
    "rustynes-android": "the app's bridge",
    "rustynes-cosim": "the C interface for an HDL test bench",
    "rustynes-dap": "a program",
    "rustynes-frontend": "a program",
    "rustynes-gfx-shaders": "the program's shaders",
    "rustynes-ios": "the app's bridge",
    "rustynes-libretro": "a plug-in with the libretro C interface",
    "rustynes-mcp": "a program",
    "rustynes-mobile": "the apps' bridge",
    "rustynes-probe": "a program's protocol",
    "rustynes-test-harness": "test helpers",
}

# (base tag, crate, what the tool names, or the whole line on a signature): why it is accepted.
_PROBE = "a measuring probe without a consumer, removed on purpose (ADR 0002)"
_FEATURE = "feature mmc3-a12-phase-probe in the package's Cargo.toml"
ACCEPTED = {
    ("v3.8.2", "rustynes-mappers", _FEATURE): _PROBE,
    ("v3.8.2", "rustynes-core", _FEATURE): _PROBE,
}

_CHECKED = re.compile(r"^\s*Checked \[.*?\] (\d+) checks: (\d+) pass(?:, (\d+) fail)?", re.M)


# What stands for a whole library that is gone, in a report and in ACCEPTED.
WHOLE = "the whole crate"


class NotCompared(Exception):
    """The tool did not say what it found."""


def libraries(root: Path = ROOT) -> list[str]:
    """The crates whose API is promised."""
    crates = {lib.parents[1].name for lib in root.glob("crates/*/src/lib.rs")}
    if gone := NOT_LIBRARIES.keys() - crates:
        raise NotCompared(f"NOT_LIBRARIES names crates that are not there: {sorted(gone)}")
    if found := sorted(crates - NOT_LIBRARIES.keys()):
        return found
    raise NotCompared("no library crate found")


def git(*args: str) -> str:
    done = subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True, check=False)
    if done.returncode:
        raise NotCompared(f"git {args[0]}: {done.stderr.strip()}")
    return done.stdout


def libraries_at(base: str) -> set[str]:
    """The libraries the release had. The tree of today cannot name one that is gone."""
    files = git("ls-tree", "-r", "--name-only", f"{base}^{{commit}}", "--", "crates")
    found = set(re.findall(r"^crates/([^/]+)/src/lib\.rs$", files, re.M)) - NOT_LIBRARIES.keys()
    if not found:
        raise NotCompared(f"{base} has no library crate")
    return found


def read_report(status: int, report: str) -> tuple[int, list[str]]:
    """How many checks ran, and what is gone."""
    checked = _CHECKED.search(report)
    if checked is None:
        raise NotCompared(f"the tool ended with {status} and compared nothing")
    checks, failed = int(checked[1]), int(checked[3] or 0)
    if checks == 0:
        raise NotCompared("the tool ran no checks")
    gone = [
        re.sub(r",? (?:previously )?in (?:file )?/.*", "", line.strip())
        for block in report.split("\nFailed in:\n")[1:]
        for line in block.split("\n\n")[0].splitlines()
        if line.strip()
    ]
    if (status != 0) != bool(failed) or bool(failed) != bool(gone):
        raise NotCompared(
            f"the tool ended with {status}, {failed} failed checks and {len(gone)} items"
        )
    return checks, gone


def judge(base: str, crate: str, gone: list[str]) -> list[str]:
    """What is gone and was not accepted, and what was accepted and is still there."""
    accepted = {item for tag, name, item in ACCEPTED if (tag, name) == (base, crate)}
    return [f"gone or changed: {item}" for item in gone if item not in accepted] + [
        f"in ACCEPTED, and not gone: {item}" for item in sorted(accepted - set(gone))
    ]


def compare(crate: str, base: str) -> tuple[int, str]:
    """Run the tool: its exit status and all it wrote."""
    tool = ["cargo", "semver-checks", "-p", crate, "--baseline-rev", base]
    try:
        run = subprocess.run(
            [*tool, "--release-type", "minor", "--color", "never"],
            cwd=ROOT,
            # In one shared folder the second JSON file would be written over the first.
            env={k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"},
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            check=False,
        )
    except OSError as e:
        raise NotCompared(f"cargo did not start: {e}") from e
    return run.returncode, run.stdout


def documentation(crate: str, base: str | None, since: float = 0) -> dict:
    """rustdoc's JSON that the tool has just built: of the release, or of this tree. `since`:
    when it was started, so that what an earlier run left is not taken for its work."""
    name = crate.replace("-", "_")
    place = ROOT / "target/semver-checks"
    if base:
        place /= "git-" + re.sub(r"[^0-9A-Za-z]", "_", base)
    # One folder for each version and set of features. The tool writes the manifest in it anew.
    manifests = sorted(place.glob(f"local-{name}-*/Cargo.toml"), key=lambda p: p.stat().st_mtime_ns)
    if not manifests:
        raise NotCompared(f"no documentation of {crate} below {place}")
    if manifests[-1].stat().st_mtime < since - 1:  # a file's time may lag by a tick
        raise NotCompared(f"the documentation of {crate} below {place} is of an earlier run")
    try:
        text = (manifests[-1].parent / f"target/doc/{name}.json").read_text(encoding="utf-8")
        return json.loads(text)
    except (OSError, ValueError) as e:
        raise NotCompared(f"no documentation of {crate}: {e}") from e


def signatures(crate: str, base: str, since: float) -> tuple[int, list[str]]:
    """How many public functions both have, and those with another signature."""
    try:
        both, other = api_signatures.changed(documentation(crate, base, since), documentation(crate, None, since))
    except (api_signatures.Unreadable, AttributeError, KeyError, TypeError, ValueError) as e:
        raise NotCompared(f"rustdoc's JSON is not read: {e!r}") from e
    if not both:
        raise NotCompared("no public function was compared")
    return both, other


def newest_tag() -> str:
    """The newest release before HEAD. HEAD itself can be one: the check is run again after
    a release, and until v3.8.4 it then compared the release with itself."""
    match = ("--match", "v[0-9]*", "--exclude", "*-*")
    at_head = [t for t in git("tag", "--points-at", "HEAD", "--list", "v[0-9]*").split() if "-" not in t]
    try:
        return git("describe", "--tags", "--abbrev=0", *match, "HEAD^" if at_head else "HEAD").strip()
    except NotCompared as e:
        raise NotCompared(f"no release tag here; name one with --base ({e})") from e


def main(argv: list[str], run=compare, had=libraries_at, signed=signatures) -> int:
    args = argparse.ArgumentParser(description="What the library crates' public API has lost.")
    args.add_argument("--base", help="the release's tag (default: the newest one HEAD contains)")
    args.add_argument("crates", nargs="*", help="only these")
    opts = args.parse_args(argv)
    try:
        base = opts.base or newest_tag()
        known = libraries()
        if wrong := sorted(set(opts.crates) - set(known)):
            raise NotCompared(f"not a library crate: {', '.join(wrong)}")
        before = had(base)
    except NotCompared as e:
        print(f"api_compat: {e}", file=sys.stderr)
        return 2
    crates = opts.crates or known
    broken = missed = 0
    for crate in sorted(before - set(known)) if not opts.crates else ():
        if complaints := judge(base, crate, [WHOLE]):
            broken += 1
            print(f"{crate}: a library of {base}, and not here")
            print("\n".join(f"    {line}" for line in complaints))
    if new := [crate for crate in crates if crate not in before]:
        print(f"new since {base}, nothing to compare: {', '.join(new)}")
        crates = [crate for crate in crates if crate in before]
    for crate in crates:
        report, since = "", time.time()
        try:
            status, report = run(crate, base)
            checks, gone = read_report(status, report)
            functions, other = signed(crate, base, since)
        except NotCompared as e:
            missed += 1
            print(f"{crate}: NOT COMPARED: {e}")
            print("\n".join(f"    {line}" for line in report.splitlines()[-15:]))
            continue
        complaints = judge(base, crate, gone + other)
        broken += bool(complaints)
        print(
            f"{crate}: {checks} checks and {functions} signatures against {base}, "
            f"{len(gone)} gone, {len(other)} changed, {len(complaints)} to mend"
        )
        for line in complaints:
            print(f"    {line}")
    print(f"{len(crates)} crates: {len(crates) - missed} compared, {broken} with a break")
    return 2 if missed else 1 if broken else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
