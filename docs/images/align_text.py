#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Move every text to the place its box's role gives it (edits in place).

Usage: python3 align_text.py FILE.svg [FILE.svg ...]

The last step of the blueprint pipeline (recolor_blueprint.py, then
chrome_fixes.py and wireframe_fixes.py, then this). The rule and the role of
each box come from check_alignment.py, which checks the result; this script
only moves texts, so a second run changes nothing:

- leaf: each line centred on the box (``text-anchor: middle`` at the box's
  centre), the block centred vertically on its optical centre;
- header, cell: the texts moved together so the first starts at INSET, and
  the block centred vertically;
- row: the first column moved to INSET, the row centred vertically (the
  other columns keep their x, so a table's value column stays put);
- table: the first column moved to INSET, the table to TOP_PAD (the other
  columns keep their x);
- block, group: the texts moved together to INSET and TOP_PAD;
- release: as a block, with the lines restacked (see check_alignment.py).

Small marks inside the same box (bullets, check boxes, dots, short rules and
arrows drawn with absolute coordinates) move with a block that moves as a
whole, so a bullet stays beside its line. Sizes, weights and words never
change, and no text leaves its box.
"""

from __future__ import annotations

import importlib.util
import re
import sys
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("check_alignment", HERE / "check_alignment.py")
assert _spec is not None and _spec.loader is not None
C = importlib.util.module_from_spec(_spec)
sys.modules["check_alignment"] = C
_spec.loader.exec_module(C)
_pspec = importlib.util.spec_from_file_location("palette", HERE / "palette.py")
assert _pspec is not None and _pspec.loader is not None
P = importlib.util.module_from_spec(_pspec)
_pspec.loader.exec_module(P)

NUM = C.NUM


def _set(tag: str, name: str, value: float) -> str:
    v = f"{value:.2f}".rstrip("0").rstrip(".")
    if re.search(rf'\s{name}="', tag):
        return re.sub(rf'(\s{name}=")[^"]*(")', rf"\g<1>{v}\g<2>", tag, count=1)
    end = -2 if tag.endswith("/>") else -1
    return tag[:end] + f' {name}="{v}"' + tag[end:]


def _set_style(tag: str, prop: str, value: str) -> str:
    """Set one property in a start tag's style attribute."""
    m = re.search(r'\sstyle="([^"]*)"', tag)
    if m:
        items = [p for p in m.group(1).split(";") if p.strip() and not p.strip().startswith(prop)]
        return tag[: m.start(1)] + ";".join([*items, f"{prop}:{value}"]) + tag[m.end(1) :]
    return tag[:-1] + f' style="{prop}:{value}">'


def _set_anchor(tag: str, anchor: str) -> str:
    tag = re.sub(r'\stext-anchor="[^"]*"', "", tag)
    m = re.search(r'\sstyle="([^"]*)"', tag)
    if m:
        items = [
            p
            for p in m.group(1).split(";")
            if p.strip() and not p.strip().startswith("text-anchor")
        ]
        new = ";".join([*items, f"text-anchor:{anchor}"])
        return tag[: m.start(1)] + new + tag[m.end(1) :]
    return tag[:-1] + f' style="text-anchor:{anchor}">'


def _move_mark(tag: str, dx: float, dy: float) -> str:
    """Move a mark (as check_alignment.mark_box reads it) by (dx, dy)."""
    km = re.match(r"<(\w+)", tag)
    kind = km.group(1) if km else ""

    def shift(name: str, d: float, t: str) -> str:
        m = re.search(rf'\s{name}="([^"]*)"', t)
        return _set(t, name, C._num(m.group(1)) + d) if m else t

    if kind in ("circle", "ellipse"):
        return shift("cy", dy, shift("cx", dx, tag))
    if kind == "line":
        for k, d in (("x1", dx), ("x2", dx), ("y1", dy), ("y2", dy)):
            tag = shift(k, d, tag)
        return tag
    if kind == "rect":
        return shift("y", dy, shift("x", dx, tag))
    if kind in ("polygon", "polyline"):
        m = re.search(r'\spoints="([^"]*)"', tag)
        if m is None:
            return tag
        v = [float(n) for n in re.findall(NUM, m.group(1))]
        pts = " ".join(f"{v[i] + dx:g},{v[i + 1] + dy:g}" for i in range(0, len(v) - 1, 2))
        return tag[: m.start(1)] + pts + tag[m.end(1) :]
    m = re.search(r'\sd="([^"]*)"', tag)
    if m is None:
        return tag

    def seg(sm: re.Match[str]) -> str:
        cmd, args = sm.group(1), sm.group(2)
        v = [float(n) for n in re.findall(NUM, args)]
        if cmd in "ML":
            v = [n + (dx if i % 2 == 0 else dy) for i, n in enumerate(v)]
        elif cmd == "H":
            v = [n + dx for n in v]
        elif cmd == "V":
            v = [n + dy for n in v]
        return cmd + (" " + " ".join(f"{n:g}" for n in v) + " " if v else "")

    d = re.sub(r"([MLHVZ])([^MLHVZ]*)", seg, m.group(1)).strip()
    return tag[: m.start(1)] + d + tag[m.end(1) :]


Move = tuple[Any, float, float, "str | None"]  # (check_alignment.Text, dx, dy, anchor)


def plan(u) -> tuple[list[Move], float, float]:  # noqa: ANN001
    """The unit's text moves, and the (dx, dy) its leading marks take.

    Each move is (text, dx, dy, new anchor); ``dx`` moves the text's left
    edge (its centre, for a new middle anchor). In a left role a centred text
    alone on its line becomes a left-aligned one at the inset; centred texts
    sharing a line (a table's columns) and right-aligned texts (a value or a
    note at the right) keep their anchors and move with the block.
    """
    b = u.box
    top, bottom = C.extent(u.texts)
    vmid = (top + bottom) / 2 - (b.y + b.h / 2)
    moves: list[Move] = []
    if u.ruled:
        vmid = 0.0  # a box with a rule under its title: the lines keep their heights
    if u.role == "leaf":
        for t in u.texts:
            dx = (b.x + b.w / 2) - (t.left + t.right) / 2
            moves.append((t, dx, -vmid, "middle" if t.anchor != "middle" else None))
        return [m for m in moves if abs(m[1]) > 0.05 or abs(m[2]) > 0.05 or m[3]], 0.0, 0.0
    left = b.x + C.inset(u)
    dy = -vmid if u.role in ("header", "cell", "row") else (b.y + C.top_pad(u)) - top
    if u.ruled:
        dy = 0.0
    if u.role == "release":
        # A centred box: every line middle-anchored at the box's centre, the
        # lines restacked by the release-entry rule.
        target, _ = C.release_plan(u)
        cx = b.x + b.w / 2
        out: list[Move] = []
        for t in u.texts:
            dx = cx - (t.left + t.right) / 2
            out.append((t, dx, target[id(t)] - t.y, "middle" if t.anchor != "middle" else None))
        return [m for m in out if abs(m[1]) > 0.05 or abs(m[2]) > 0.05 or m[3]], 0.0, 0.0
    if u.role == "table":
        # A table keeps its value columns: only the first column moves to the
        # inset (as in a row), and the table moves to the top padding.
        first = min(u.texts, key=lambda t: t.left)
        mdx = left - C.left_edge(u)
        for t in u.texts:
            col = t.anchor == first.anchor and abs(t.x - first.x) < 2.0
            moves.append((t, mdx if col else 0.0, dy, None))
        return [m for m in moves if abs(m[1]) > 0.05 or abs(m[2]) > 0.05], mdx, dy
    if u.role == "row":
        first = min(u.texts, key=lambda t: t.left)
        dx = left - C.left_edge(u)
        for t in u.texts:
            moves.append((t, dx if t is first else 0.0, dy, None))
        mdx = dx
    else:
        convert = [t for t in u.texts if t.anchor == "middle" and C.solo(t, u)]
        rest = [t for t in u.texts if t not in convert]
        keep = [t for t in rest if t.anchor != "end"]
        edges = [t.left for t in keep] + [m.x0 for m in u.marks]
        mdx = left - min(edges) if edges else 0.0
        for t in u.texts:
            if t in convert:
                moves.append((t, left - t.left, dy, "start"))
            elif t.anchor == "end" and u.role != "table":
                moves.append((t, 0.0, dy, None))
            else:
                moves.append((t, mdx, dy, None))
    moves = [m for m in moves if abs(m[1]) > 0.05 or abs(m[2]) > 0.05 or m[3]]
    return moves, mdx, dy


def apply(path: Path) -> list[str]:
    svg = path.read_text()
    parts, rects, texts, _, _ = C.parse(svg)
    counts: dict[str, int] = {}
    marks_moved = 0
    badge_moves: list[tuple[int, list[int], float]] = []
    for u in C.units(rects, texts):
        moves, mdx, mdy = plan(u)
        if not moves:
            continue
        counts[u.role] = counts.get(u.role, 0) + len(moves)
        for t, dx, dy, anchor in moves:
            tag = parts[t.idx]
            if anchor == "middle":
                tag = _set_anchor(tag, "middle")
                tag = _set(tag, "x", (t.left + t.right) / 2 + dx)
            elif anchor == "start":
                tag = _set_anchor(tag, "start")
                tag = _set(tag, "x", t.left + dx)
            elif dx:
                tag = _set(tag, "x", t.x + dx)
            if dy:
                tag = _set(tag, "y", t.y - t.yoff + dy)
            parts[t.idx] = tag
        # A badge inside a release box's top edge straddles the edge instead,
        # so the centred first line is free (README blueprint 1's CURRENT).
        if u.role == "release":
            for c in C.badges(u):
                if c.y < u.box.y + 1:
                    continue
                # The badge keeps 4 px inside the box: its text clears the top line.
                bdy = (u.box.y - c.h + 4) - c.y
                badge_moves.append((c.idx, [t.idx for t in texts if t.box is c], bdy))
        # A rule across a release box (a divider under the title lines) sits
        # in the blank line between the date and the description.
        if u.role == "release":
            target, gap = C.release_plan(u)
            _, _, date, desc = C.release_lines(u)
            if gap and date and desc:
                dy0 = target[id(date[0])] + 0.236 * date[0].size
                dy1 = min(target[id(t)] - C.CAP * t.size for t in desc)
                mid = (dy0 + dy1) / 2
                for i, p in enumerate(parts):
                    if not p.startswith("<line"):
                        continue
                    mb = C.mark_box(p)
                    if (
                        mb is not None
                        and abs(mb[3] - mb[1]) < 0.5
                        and mb[2] - mb[0] >= 0.5 * u.box.w
                        and u.box.holds(mb[0], mb[1], mb[2], mb[3], 0.5)
                        and abs(mb[1] - mid) > 0.25
                    ):
                        parts[i] = _move_mark(p, 0.0, mid - mb[1])
        # The unit's bullets and check boxes move with its lines.
        if u.role != "leaf" and (mdx or mdy):
            for m in u.marks:
                parts[m.idx] = _move_mark(parts[m.idx], mdx, mdy)
                marks_moved += 1
    # Badges last, from the tags as they now stand (a badge's own text may
    # have been centred in it above).
    for ridx, tidxs, bdy in badge_moves:
        parts[ridx] = _move_mark(parts[ridx], 0.0, bdy)
        for ti in tidxs:
            parts[ti] = _move_mark(parts[ti].replace("<text", "<rect", 1), 0.0, bdy).replace(
                "<rect", "<text", 1
            )
    # Every release date is set in italics (STYLE.md, release entries).
    for t in texts:
        if (
            C.DATE_RE.match(t.body)
            and not t.italic
            and not any(t.ident.startswith(c) for c in C.CHROME_IDS)
        ):
            parts[t.idx] = _set_style(parts[t.idx], "font-style", "italic")
            counts["italic date"] = counts.get("italic date", 0) + 1
    path.write_text("".join(parts))
    if not counts:
        return [f"{path}: aligned (no moves)"]
    moved = ", ".join(f"{k} {v}" for k, v in sorted(counts.items()))
    return [f"{path}: aligned {moved}; marks {marks_moved}"]


def main(argv: list[str]) -> int:
    for a in argv:
        # A move can change what a box's first column is; a second pass
        # settles it (a third would change nothing: the step is idempotent).
        for _ in range(4):
            lines = apply(Path(a))
            print("\n".join(lines))
            if lines[-1].endswith("(no moves)"):
                break
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
