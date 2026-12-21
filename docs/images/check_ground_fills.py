#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Flag boxes filled in the blueprint ground color (docs/images/STYLE.md).

Usage: python3 check_ground_fills.py FILE.svg [FILE.svg ...]

A box drawn in the ground color (``#0F2F57``, or within CIE76 ΔE 6 of it)
disappears into the grid: panels take blue-ramp step 1, boxes inside them
step 2, leaves the lighter steps. Every rect is checked except the ground
itself (90 % or more of the canvas in both dimensions), unfilled rects,
pattern fills and fills under 50 % opacity. The effective fill is the inline
style's, else a CSS class rule's, else the attribute's. Exits 1 on any hit.
"""

from __future__ import annotations

import importlib.util
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("palette", HERE / "palette.py")
assert _spec is not None and _spec.loader is not None
P = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(P)

HEX = r"#[0-9A-Fa-f]{6}"
LIMIT = 6.0


def _lab(h: str) -> tuple[float, float, float]:
    rgb = [int(h[i : i + 2], 16) / 255 for i in (1, 3, 5)]
    lin = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in rgb]
    x = (0.4124 * lin[0] + 0.3576 * lin[1] + 0.1805 * lin[2]) / 0.95047
    y = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
    z = (0.0193 * lin[0] + 0.1192 * lin[1] + 0.9505 * lin[2]) / 1.08883

    def f(t: float) -> float:
        return t ** (1 / 3) if t > 0.008856 else 7.787 * t + 16 / 116

    return 116 * f(y) - 16, 500 * (f(x) - f(y)), 200 * (f(y) - f(z))


def delta_e(a: str, b: str) -> float:
    la, lb = _lab(a), _lab(b)
    return sum((p - q) ** 2 for p, q in zip(la, lb)) ** 0.5


def _num(tag: str, k: str) -> float:
    m = re.search(rf'\s{k}="(-?[\d.]+)"', tag)
    return float(m.group(1)) if m else 0.0


def hits(svg: str) -> list[str]:
    css: dict[str, str] = {}
    styles = " ".join(re.findall(r"<style\b[^>]*>(.*?)</style>", svg, re.DOTALL))
    for sel, body in re.findall(r"([^{}]+)\{([^}]*)\}", styles):
        m = re.search(rf"(?<![-\w])fill\s*:\s*({HEX})", body)
        if m:
            for part in sel.split(","):
                c = re.fullmatch(r"\s*\.([\w-]+)\s*", part)
                if c:
                    css[c.group(1)] = m.group(1)
    vb = re.search(r'viewBox="0 0 ([\d.]+) ([\d.]+)"', svg)
    W, H = (float(vb.group(1)), float(vb.group(2))) if vb else (1600.0, 1000.0)
    out = []
    for m in re.finditer(r"<rect\b[^>]*>", svg):
        t = m.group(0)
        w, h = _num(t, "width"), _num(t, "height")
        if w >= 0.9 * W and h >= 0.9 * H:
            continue
        st = re.search(r'style="([^"]*)"', t)
        sty = st.group(1) if st else ""
        fill = None
        f1 = re.search(rf"(?<![-\w])fill\s*:\s*({HEX}|none|url)", sty)
        if f1:
            fill = f1.group(1)
        else:
            cm = re.search(r'class="([^"]*)"', t)
            for c in (cm.group(1) if cm else "").split():
                fill = css.get(c, fill)
            if fill is None:
                f2 = re.search(rf'\sfill="({HEX}|none|url)', t)
                fill = f2.group(1) if f2 else None
        if fill is None or not fill.startswith("#"):
            continue
        op = re.search(r"fill-opacity\s*[:=]\s*\"?([\d.]+)", t)
        if op and float(op.group(1)) < 0.5:
            continue
        if delta_e(fill.upper(), P.BLUEPRINT) < LIMIT:
            out.append(f"rect x={_num(t, 'x'):g} y={_num(t, 'y'):g} {w:g}x{h:g} fill {fill}")
    return out


def main(argv: list[str]) -> int:
    total = 0
    for a in argv:
        found = hits(Path(a).read_text())
        for line in found:
            print(f"  {a}: {line}")
        print(f"{a}: {len(found)} box(es) in the ground color")
        total += len(found)
    print(f"total: {total}")
    return 1 if total else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
