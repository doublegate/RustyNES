#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Write the dark twin of a hand-drawn light SVG (docs/images/STYLE.md, "Light and dark versions").

Usage: python3 docs/images/dark_svg.py path/to/name-light.svg [...]   -> name-dark.svg beside each

The plots, charts and Graphviz graphs get their dark version from the script
that draws them (palette.save_light_dark / write_dark). A light illustration
drawn by hand has no such script, so this one maps it: every palette color
goes through palette.to_dark(), and in addition a white FILL on a shape (a
card's inner stage, an icon's face) becomes DARK_PANEL, while white TEXT (a
number on a colored badge) stays white. A color outside the palette stops
the run.
"""

from __future__ import annotations

import importlib.util
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _palette():
    spec = importlib.util.spec_from_file_location("palette", HERE / "palette.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


P = _palette()
WHITE_FILL = re.compile(r'fill="#(?:ffffff|FFFFFF|fff|FFF)"')


# A shape filled with a 700 step carries WHITE text (a badge). The dark theme
# turns 700 into a light shade for text on the dark paper, under which WHITE
# text falls below 4.5:1, so a 700 SHAPE fill keeps its light value instead
# (v3.8.1: play-session's sixth badge, gray-700, had WHITE text at 3.0:1).
FILL_700 = {P.RAMP[name][700].upper() for name in P.BASE}
KEEP = "KEEP700-"  # a placeholder to_dark leaves alone (it is not a hex color)


def convert(text: str) -> tuple[str, set[str]]:
    def keep_700(m: re.Match[str]) -> str:
        tag = m.group(0)
        # Badges only: a <circle> (the step badges are circles). A 700 path or
        # polygon is a line, arrowhead or icon and turns light like its stroke;
        # a <g> or <text> fill colors text, which must turn light too.
        if not re.match(r"<circle\b", tag):
            return tag
        return re.sub(
            r'(?<=\s)fill="#([0-9A-Fa-f]{6})"',
            lambda f: (
                f'fill="{KEEP}{f.group(1).upper()}"'
                if "#" + f.group(1).upper() in FILL_700
                else f.group(0)
            ),
            tag,
        )

    # After the palette map: a white fill on anything but <text> or <tspan> becomes the dark panel.
    def shape(m: re.Match[str]) -> str:
        tag = m.group(0)
        if re.match(r"<(text|tspan)\b", tag):
            return tag
        return WHITE_FILL.sub(f'fill="{P.DARK_PANEL}"', tag)

    text = re.sub(r"<[a-zA-Z][^>]*>", keep_700, text)
    text, unknown = P.to_dark(text)
    text = text.replace(f'fill="{KEEP}', 'fill="#')
    return re.sub(r"<[a-zA-Z][^>]*>", shape, text), unknown


def main(argv: list[str]) -> int:
    if not argv:
        print(__doc__)
        return 2
    for name in argv:
        light = Path(name)
        if "-light" not in light.name:
            raise SystemExit(f"{light}: expected a name ending in -light.svg")
        out, unknown = convert(light.read_text(encoding="utf-8"))
        if unknown:
            raise SystemExit(f"{light}: colors outside the palette: {sorted(unknown)}")
        dark = light.with_name(light.name.replace("-light", "-dark"))
        dark.write_text(out, encoding="utf-8")
        print(f"wrote {dark}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
