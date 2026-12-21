#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Render the Graphviz graphs as light and dark SVG (docs/images/STYLE.md).

Usage: python3 docs/images/render_graphs.py   (from anywhere; needs Graphviz `dot`)

Each .dot file below is drawn in the light palette; `dot` renders it to
<name>-light.svg beside it, and palette.write_dark() maps that file's colors to
<name>-dark.svg. A color outside the palette stops the run, since it would not
change between the two versions.
"""

from __future__ import annotations

import importlib.util
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
GRAPHS = [HERE / "modern-features" / "crates.dot", HERE / "android" / "mobile-bridge.dot"]


def _palette():
    spec = importlib.util.spec_from_file_location("palette", HERE / "palette.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def main() -> int:
    p = _palette()
    for dot in GRAPHS:
        light = dot.with_name(f"{dot.stem}-light.svg")
        svg = subprocess.run(
            ["dot", "-Tsvg", str(dot)], check=True, capture_output=True, text=True
        ).stdout
        # Graphviz writes trailing spaces on a few lines; the whitespace hook would strip them.
        light.write_text("\n".join(line.rstrip() for line in svg.splitlines()) + "\n")
        unknown = p.write_dark(light)
        if unknown:
            raise SystemExit(f"{light}: colors outside the palette: {sorted(unknown)}")
        print(f"wrote {light.name} and {light.name.replace('-light', '-dark')}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
