#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Check that every title-role text in every figure is in title case.

Usage: python3 check_title_case.py [--csv OUT.csv]   (run from the repository root)

Walks every figure source: the agy blueprints, illustrations and wireframes
(their SVGs), the matplotlib scripts (titles, axis titles, legend labels),
the Graphviz files (labels) and the Mermaid blocks in the Markdown files
(node names and subgraph titles). Each text is classified as title-role,
title-sentence (a title slot holding a sentence), body, code, number or UI
string (wireframes); a title-role text fails when title_case.py would change
it. The ghost race concept drawing and images/archive/ are left out, as are
the documents' own Markdown headings. Exit status 1 on any failure.
"""

from __future__ import annotations

import csv
import importlib.util
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _load(name: str):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


TC = _load("title_case")
RB = _load("recolor_blueprint")
AMS = _load("apply_mermaid_style")

SKIP = ("ghost-race-concept.svg", "agy-original", "images/archive/")
PLOT_CALL = re.compile(
    r"\b(set_title|set_xlabel|set_ylabel|suptitle|title|label)\s*[(=]\s*f?(\"[^\"]*\"|'[^']*')"
)


def agy_svgs() -> list[Path]:
    files = subprocess.check_output(["git", "ls-files", "*.svg"], text=True).split()
    out = []
    for f in files:
        if any(s in f for s in SKIP) or f.startswith(("tests/", "crates/", "android/", "ios/")):
            continue
        if f.endswith("-agy.svg"):  # build inputs (blueprints.txt), not published figures
            continue
        head = Path(f).read_text(errors="replace")[:4000]
        if "agy" in head or "/src/" in f or f.startswith("images/src/"):
            out.append(Path(f))
    return out


def svg_rows() -> list[tuple[str, str, str, str]]:
    rows = []
    for f in agy_svgs():
        RB.ROLES.clear()
        try:
            RB.process(f, write=False, key=False)
        except SystemExit as e:  # a drawing the recolor cannot parse
            rows.append((str(f), "error", str(e), ""))
            continue
        rows += RB.ROLES
    return rows


def plot_rows() -> list[tuple[str, str, str, str]]:
    rows = []
    scripts = subprocess.check_output(
        ["git", "ls-files", "*plots.py", "*figures.py"], text=True
    ).split()
    scripts += [
        s
        for s in subprocess.check_output(["git", "ls-files", "*.py"], text=True).split()
        if "make_" in s and "figure" in s
    ]
    for f in sorted(set(scripts)):
        for m in PLOT_CALL.finditer(Path(f).read_text()):
            t = m.group(2)[1:-1]
            if not t.strip() or "{" in t:
                continue
            role = "title" if TC.is_title(t) else "title-sentence"
            first = t.split()[0]
            if re.search(r"[_/$#<>\[\]=*`]|::", first) or first.startswith("rustynes"):
                role = "code"
            rows.append((f"{f}:{m.group(1)}", role, t, TC.title_case(t) if role == "title" else t))
    return rows


def dot_rows() -> list[tuple[str, str, str, str]]:
    rows = []
    for f in subprocess.check_output(["git", "ls-files", "*.dot"], text=True).split():
        for m in re.finditer(r'\blabel\s*=\s*"((?:[^"\\]|\\.)*)"', Path(f).read_text()):
            first = " ".join(m.group(1).split("\\n"))  # the whole label, its lines joined
            if not first.strip():
                continue
            role = "title" if TC.is_title(first) else "title-sentence"
            if re.search(r"[_/$#<>\[\]=*`]|::", first.split()[0]) or first.startswith("rustynes"):
                role = "code"
            rows.append((f, role, first, TC.title_case(first) if role == "title" else first))
    return rows


def mermaid_rows() -> list[tuple[str, str, str, str]]:
    rows = []
    # The diagram sources (v3.8.1: one .mmd per diagram, T-DOCS-MERMAID-IMAGES), and
    # any Markdown file that still holds an inline block.
    sources = subprocess.check_output(["git", "ls-files", "*.mmd"], text=True).split()
    grep = subprocess.run(
        ["git", "grep", "-l", "```mermaid", "--", "*.md"],
        check=False,
        text=True,
        capture_output=True,
    )
    if grep.returncode not in (0, 1):  # 1 is git grep's "nothing matched"
        raise SystemExit(f"git grep failed: {grep.stderr.strip()}")
    inline = grep.stdout.split()
    for f in sources + [m for m in inline if not m.endswith("STYLE.md")]:
        inside = f.endswith(".mmd")
        for ln in Path(f).read_text(encoding="utf-8").split("\n"):
            if ln.strip() == "```mermaid":
                inside = True
                continue
            if inside and ln.strip() == "```":
                inside = False
            if not inside or ln.lstrip().startswith("%%"):
                continue
            labels = [m.group(2) for m in AMS.QUOTED_RE.finditer(ln)]
            sg = AMS.SUBGRAPH_RE.match(ln)
            if sg and sg.group(2):
                labels.append(sg.group(2))
            for lab in labels:
                plain = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", lab)).strip()
                new = AMS._title_label(lab)
                role = "title" if TC.is_title(plain) else "body"
                if re.search(
                    r"[_:/.$#<>\[\]=*`(){}]", plain.split()[0] if plain else ""
                ) or plain.startswith("rustynes"):
                    role = "code"
                rows.append(
                    (f, role, plain, re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", new)).strip())
                )
    AMS.CHANGES.clear()
    return rows


def csv_arg(argv: list[str], prog: str = "check_title_case") -> str | None:
    """The file named after ``--csv``, or None; SystemExit(2) when it names none
    (missing, empty, or another flag)."""
    if "--csv" not in argv:
        return None
    i = argv.index("--csv")
    if i + 1 >= len(argv) or not argv[i + 1] or argv[i + 1].startswith("-"):
        print(f"{prog}: --csv needs a file name", file=sys.stderr)
        raise SystemExit(2)
    return argv[i + 1]


def main(argv: list[str]) -> int:
    out = csv_arg(argv)  # before the scan, so a bad command line fails at once
    rows = svg_rows() + plot_rows() + dot_rows() + mermaid_rows()
    # A drawing the recolor cannot parse is a failure too, never a silent pass.
    fails = [r for r in rows if (r[1] == "title" and r[2] != r[3]) or r[1] == "error"]
    if out is not None:
        with open(out, "w", newline="") as fh:
            w = csv.writer(fh)
            w.writerow(["figure", "role", "text", "title case", "status"])
            for r in rows:
                w.writerow([*r, "FAIL" if r in fails else "ok"])
    counts: dict[str, dict[str, int]] = {}
    for r in rows:
        key = r[0].split(":")[0]
        counts.setdefault(key, {}).setdefault(r[1], 0)
        counts[key][r[1]] += 1
    for k in sorted(counts):
        print(k, dict(sorted(counts[k].items())))
    for r in fails:
        print("FAIL", r[0], repr(r[2]), "->", repr(r[3]))
    print(
        f"{len(rows)} texts, {sum(1 for r in rows if r[1] == 'title')} title-role, {len(fails)} failing"
    )
    return 1 if fails else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
