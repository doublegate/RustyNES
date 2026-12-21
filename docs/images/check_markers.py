#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Check that every arrowhead has its line's color (docs/images/STYLE.md).

Usage: python3 check_markers.py FILE.svg [FILE.svg ...]

For each element that references a marker (``marker-end``, ``marker-start``
or ``marker-mid``), the line's effective stroke (its own, a CSS class rule's,
or an ancestor group's) must equal the marker's own fill (or, for an open
arrowhead, its stroke). Prints the mismatches and a count per file; exits 1 if
any. The resolver is chrome_fixes.py's, so the fixer and the check agree.
"""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("chrome_fixes", HERE / "chrome_fixes.py")
assert _spec is not None and _spec.loader is not None
CF = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(CF)


def main(argv: list[str]) -> int:
    bad_total = 0
    for a in argv:
        svg = Path(a).read_text()
        uses = CF.marker_uses(svg)
        bad = 0
        for _s, _e, ref, stroke in uses:
            head = CF.marker_fill(svg, ref)
            if stroke is not None and head != stroke:
                bad += 1
                print(f"  {a}: marker #{ref} is {head}, its line {stroke}")
        print(f"{a}: {len(uses)} arrowheads, {bad} off-color")
        bad_total += bad
    return 1 if bad_total else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
