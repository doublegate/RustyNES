#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Check that every subject is drawn in its own colors (docs/images/STYLE.md).

Usage: python3 check_subject_colors.py [--markdown] FILE.svg [FILE.svg ...]

For each box whose title names a subject (the keywords and overrides of
recolor_blueprint.py), the box's fill and stroke are read from its inline
style and attributes. A box passes when every palette color it uses belongs
to its own subject's ramp (navy, white and gray structure are neutral). A box
drawn in another subject's ramp is flagged. Exit status 1 if any is flagged.
"""

from __future__ import annotations

import html
import importlib.util
import re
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


P = _load("palette")
RB = _load("recolor_blueprint")
OWNER = {v.upper(): n for n, ramp in P.RAMP.items() for v in ramp.values()}


def _paint(tag: str) -> dict[str, str]:
    out = dict(re.findall(r'\b(fill|stroke)="(#[0-9A-Fa-f]{6})"', tag))
    m = re.search(r'\sstyle="([^"]*)"', tag)
    if m:
        for k, v in re.findall(r"(fill|stroke)\s*:\s*(#[0-9A-Fa-f]{6})", m.group(1)):
            out[k] = v
    return out


def check(path: Path) -> tuple[list[tuple[str, str, str, str, str]], int]:
    src = path.read_text()
    parts = RB.TOKEN_RE.split(src)
    boxes: list[tuple[int, float, float, float, float, str]] = []
    texts: list[tuple[float, float, str]] = []
    in_defs = 0
    in_key = False
    cur: tuple[float, float] | None = None
    buf: list[str] = []
    for i, p in enumerate(parts):
        if i % 2 == 0:
            if cur is not None:
                buf.append(p)
            continue
        name = re.match(r"</?\s*([\w:-]+)", p)
        if not name or p.startswith(("<!--", "<?")):
            continue
        tag = name.group(1)
        if tag in ("defs", "pattern", "marker", "clipPath", "mask", "symbol", "g") and tag != "g":
            in_defs += -1 if p.startswith("</") else (0 if p.endswith("/>") else 1)
            continue
        if 'id="color-key"' in p:
            in_key = True
        if in_key:
            in_key = not (tag == "g" and p.startswith("</"))
            continue
        if in_defs:
            continue
        a = dict(RB.ATTR_RE.findall(p))
        if tag == "rect" and not p.startswith("</"):
            x, y, w, h = (RB._f(a.get(k)) for k in ("x", "y", "width", "height"))
            if w and h:
                boxes.append((i, x or 0.0, y or 0.0, w, h, p))
        elif tag == "text" and not p.startswith("</"):
            cur = (RB._f(a.get("x")) or 0.0, RB._f(a.get("y")) or 0.0)
            buf = []
        elif tag == "text" and p.startswith("</") and cur is not None:
            texts.append(
                (cur[0], cur[1], html.unescape(re.sub(r"<[^>]+>", "", "".join(buf))).strip())
            )
            cur = None
    canvas = max((b[3] * b[4] for b in boxes), default=1.0)
    ov = {**RB.OVERRIDES["*"], **RB.OVERRIDES.get(path.name, {})}
    rows = []
    bad = 0
    for i, x, y, w, h, tag in boxes:
        if w * h >= 0.6 * canvas:
            continue
        inside = [t for t in texts if x <= t[0] <= x + w and y <= t[1] - 3 <= y + h]
        # The box's own title: the top-most text no smaller box holds.
        own = [
            t
            for t in inside
            if not any(
                bx > x - 0.5
                and by > y - 0.5
                and bw * bh < w * h
                and bx <= t[0] <= bx + bw
                and by <= t[1] - 3 <= by + bh
                for _, bx, by, bw, bh, _ in boxes
            )
        ]
        if not own:
            continue
        title = min(own, key=lambda t: (t[1], t[0]))[2]
        # A box with a header bar is titled by its header.
        for _, hx, hy, hw, hh, _ in boxes:
            if abs(hx - x) < 3 and abs(hy - y) < 3 and abs(hw - w) < 3 and hh < 0.5 * h:
                head = [t for t in texts if hx <= t[0] <= hx + hw and hy <= t[1] - 3 <= hy + hh]
                if head:
                    title = min(head, key=lambda t: (t[1], t[0]))[2]
        subj = RB.classify(title, ov)
        if not subj:
            continue
        ramp = RB.SUBJ[subj]
        paint = _paint(tag)
        used = {k: OWNER.get(v.upper(), "-") for k, v in paint.items()}
        wrong = [k for k, n in used.items() if n not in ("-", ramp, "gray")]
        bad += bool(wrong)
        rows.append(
            (
                title[:48],
                subj,
                paint.get("fill", "(drawing's own)"),
                paint.get("stroke", "(drawing's own)"),
                "FLAG: " + ", ".join(f"{k} in {used[k]}" for k in wrong) if wrong else "ok",
            )
        )
    return rows, bad


def main(argv: list[str]) -> int:
    md = "--markdown" in argv
    total = 0
    for a in argv:
        if a.startswith("--"):
            continue
        rows, bad = check(Path(a))
        total += bad
        if md:
            print(
                f"\n#### `{a}`\n\n| Box title | Subject | Fill | Stroke | Result |\n|---|---|---|---|---|"
            )
            for r in rows:
                print("| " + " | ".join(c.replace("|", "\\|") for c in r) + " |")
        else:
            for r in rows:
                if not r[4].startswith("ok"):
                    print(a, *r)
            print(f"{a}: {len(rows)} subject boxes, {bad} flagged")
    return 1 if total else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
