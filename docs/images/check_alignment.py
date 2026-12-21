#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Check that every text sits in its box by the rule for the box's role.

Usage: python3 check_alignment.py [--verbose] [FILE.svg ...]
       (no files: every blueprint, concept drawing and wireframe of the
       oracle; pass the sibling's SVG paths to check those too)

The rule (docs/images/STYLE.md, "Text alignment in boxes") gives every box
role exactly one alignment:

==========  =====================================================================
role        rule
==========  =====================================================================
header      a panel's header band: left, at INSET from the band's left edge,
            vertically centred on the band (optical centre, below)
leaf        a box holding a name and at most one short sub-line, whose text is
            at least LEAF_FILL of its width (or the box is at most LEAF_W wide):
            every line centred horizontally, the block centred vertically
row         a table row or memory-map cell (one line, two or more columns):
            first column left at INSET, the row vertically centred
block       every other box with text of its own (descriptions, lists, notes,
            code and address lines, long labels in wide boxes): left at INSET,
            the first line's cap top at TOP_PAD below the box's top edge
==========  =====================================================================

Optical centre: a line's visual extent runs from its cap top (baseline minus
CAP x font size) to its baseline; descenders are left out, as type designers
do when they centre a label. A block's extent runs from the first line's cap
top to the last line's baseline.

Boxes that are chrome or drawn by rule elsewhere are not checked: the title
block and title strip (chrome_fixes.py), the colour key, swatches, and boxes
with child boxes (groups and panels: only their header band and their own
free text, as a block, are checked).

A text belongs to the smallest box that holds its whole measured extent
(text-anchor and font taken into account, widths measured with the DejaVu
fonts that rsvg-convert renders). Tolerance: TOL px.
"""

from __future__ import annotations

import re
import sys
from dataclasses import dataclass, field
from functools import lru_cache
from pathlib import Path

from PIL import ImageFont

ROOT = Path(__file__).resolve().parents[2]


def _palette():
    import importlib.util

    spec = importlib.util.spec_from_file_location(
        "palette", Path(__file__).resolve().parent / "palette.py"
    )
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


P = _palette()
DEFAULT_FILES = [
    "docs/images/android/shared-core.svg",
    "docs/images/apu-2a03/src/apu-blueprint.svg",
    "docs/images/architecture/src/architecture-blueprint.svg",
    "docs/images/architecture/src/bus-blueprint.svg",
    "docs/images/architecture/src/datapaths-blueprint.svg",
    "docs/images/architecture/src/layers-blueprint.svg",
    "docs/images/cpu-6502/src/cpu-blueprint.svg",
    "docs/images/divergence-lens/divergence-lens-concept.svg",
    "docs/images/frontend/src/android-layout.svg",
    "docs/images/frontend/src/desktop-layout.svg",
    "docs/images/frontend/src/frontend-blueprint.svg",
    "docs/images/frontend/src/ios-layout.svg",
    "docs/images/frontend/src/libretro-layout.svg",
    "docs/images/frontend/src/mister-layout.svg",
    "docs/images/frontend/src/web-layout.svg",
    "docs/images/hazards/hazard-finder-concept.svg",
    "docs/images/mappers/src/mapper-blueprint.svg",
    "docs/images/mister/mister-blueprint.svg",
    "docs/images/modern-features/src/cosim-blueprint.svg",
    "docs/images/modern-features/src/ghost-blueprint.svg",
    "docs/images/modern-features/src/hosted-blueprint.svg",
    "docs/images/performance/src/performance-blueprint.svg",
    "docs/images/ppu-2c02/src/ppu-blueprint.svg",
    "docs/images/scheduler/src/scheduler-blueprint.svg",
    "docs/images/tool-paths/tool-paths-blueprint.svg",
    "images/src/RustyNES_Arch-Blueprint_1-v2.svg",
    "images/src/RustyNES_Arch-Blueprint_2-v2.svg",
    "docs/images/netplay-session/rollback-spectate.svg",
    "to-dos/images/src/release-lines-blueprint.svg",
]

# The rule's numbers (STYLE.md, "Text alignment in boxes").
INSET = 16.0  # left inset of header, row and block text
TOP_PAD = 12.0  # block: box top to the first line's cap top
CAP = 0.729  # DejaVu cap height, in em
LEAF_W = 200.0  # a box this narrow centres its name whatever its length
LEAF_FILL = 0.60  # or: its longest line fills this share of its width
LEAF_LINES = 2  # a leaf holds a name and at most one sub-line
HEADER_H = 44.0  # a header band is at most this tall
GROUP_LEFT = 40.0  # a group's own line starts within this of its left edge
TALL_H = 100.0  # a box taller than this, and TALL_X times its text,
TALL_X = 3.0  # is a block (text at the top), whatever it holds
TOL = 1.5

# A release entry (STYLE.md): version / "Codename" / date in italics at one
# pitch, then one blank line (one more pitch), then the description.
RELEASE_PITCH = 12.0
RELEASE_TOP = 7.0  # box top to the version's cap top
CENTRE_TOL = 1.0  # a centred line's measured centre against the box's centre
VERSION_RE = re.compile(r"^v\d+\.\d+(?:\.\d+)?\b")
DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")

NUM = r"-?\d+(?:\.\d+)?"


@dataclass
class Rect:
    x: float
    y: float
    w: float
    h: float
    idx: int  # the tag's index in the token list
    ident: str = ""  # its group's id, for chrome
    parent: Rect | None = None
    children: list[Rect] = field(default_factory=list)

    def holds(self, x0: float, y0: float, x1: float, y1: float, tol: float = 1.0) -> bool:
        return (
            self.x - tol <= x0
            and x1 <= self.x + self.w + tol
            and self.y - tol <= y0
            and y1 <= self.y + self.h + tol
        )

    @property
    def area(self) -> float:
        return self.w * self.h


@dataclass
class Text:
    x: float
    y: float
    anchor: str
    size: float
    bold: bool
    family: str
    body: str
    idx: int
    ident: str
    width: float = 0.0
    box: Rect | None = None
    yoff: float = 0.0  # baseline minus the y attribute (dominant-baseline)
    italic: bool = False

    @property
    def left(self) -> float:
        return {"middle": self.x - self.width / 2, "end": self.x - self.width}.get(
            self.anchor, self.x
        )

    @property
    def right(self) -> float:
        return self.left + self.width

    @property
    def top(self) -> float:
        return self.y - CAP * self.size


@dataclass
class Mark:
    """A small shape beside a text: a bullet, a check box, a dot, an arrow."""

    x0: float
    y0: float
    x1: float
    y1: float
    idx: int
    ident: str


MARKS: list[Mark] = []  # the marks of the last parse() call
RULES: list[tuple[float, float, float]] = []  # horizontal rules: (x0, x1, y)


def mark_box(tag: str) -> tuple[float, float, float, float] | None:
    """A mark's extent, or None when it cannot be moved by coordinates."""
    kind = re.match(r"<(\w+)", tag)
    kind = kind.group(1) if kind else ""

    def a(k: str) -> float | None:
        m = re.search(rf'\s{k}="([^"]*)"', tag)
        return _num(m.group(1)) if m else None

    if kind in ("circle", "ellipse"):
        cx, cy = a("cx"), a("cy")
        r = a("r") or a("rx") or 0.0
        return None if cx is None or cy is None else (cx - r, cy - r, cx + r, cy + r)
    if kind == "line":
        x1, y1, x2, y2 = a("x1"), a("y1"), a("x2"), a("y2")
        if x1 is None or y1 is None or x2 is None or y2 is None:
            return None
        return (min(x1, x2), min(y1, y2), max(x1, x2), max(y1, y2))
    if kind == "rect":
        x, y, w, h = a("x") or 0.0, a("y") or 0.0, a("width") or 0.0, a("height") or 0.0
        return (x, y, x + w, y + h)
    if kind in ("polygon", "polyline"):
        m = re.search(r'\spoints="([^"]*)"', tag)
        if not m:
            return None
        v = [float(n) for n in re.findall(NUM, m.group(1))]
        xs, ys = v[0::2], v[1::2]
        return (min(xs), min(ys), max(xs), max(ys)) if xs and ys else None
    m = re.search(r'\sd="([^"]*)"', tag)
    if not m or not set(re.findall(r"[A-Za-z]", m.group(1))) <= set("MLHVZ"):
        return None  # only absolute M/L/H/V/Z paths
    xs: list[float] = []
    ys: list[float] = []
    for cmd, args in re.findall(r"([MLHVZ])([^MLHVZ]*)", m.group(1)):
        v = [float(n) for n in re.findall(NUM, args)]
        if cmd in "ML":
            xs += v[0::2]
            ys += v[1::2]
        elif cmd == "H":
            xs += v
        elif cmd == "V":
            ys += v
    return (min(xs), min(ys), max(xs), max(ys)) if xs and ys else None


TOKEN_RE = re.compile(r"(<!--.*?-->|<style\b.*?</style>|<[^>]+>)", re.DOTALL)


@lru_cache(maxsize=64)
def _font(name: str, size: float) -> ImageFont.FreeTypeFont:
    return ImageFont.truetype(P.font_file(name), round(size * 8))


def measure(s: str, size: float, bold: bool, family: str, ls: float = 0.0) -> float:
    first = family.lower().split(",")[0].strip()
    if "mono" in first or first in ("monospace", "menlo", "consolas", "courier", "courier new"):
        name = "DejaVuSansMono-Bold.ttf" if bold else "DejaVuSansMono.ttf"
    elif "condensed" in first or "narrow" in first:
        name = "DejaVuSansCondensed-Bold.ttf" if bold else "DejaVuSansCondensed.ttf"
    else:
        name = "DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf"
    return _font(name, size).getlength(s) / 8 + ls * len(s)


def _css(svg: str) -> dict[str, dict[str, str]]:
    rules: dict[str, dict[str, str]] = {}
    for block in re.findall(r"<style\b[^>]*>(.*?)</style>", svg, re.DOTALL):
        block = re.sub(r"/\*.*?\*/", "", block, flags=re.DOTALL)
        for sel, body in re.findall(r"([^{}]+)\{([^{}]*)\}", block):
            props = {
                k.strip(): v.strip()
                for k, v in (p.split(":", 1) for p in body.split(";") if ":" in p)
            }
            for s in sel.split(","):
                rules.setdefault(s.strip(), {}).update(props)
    return rules


def _props(tag: str) -> dict[str, str]:
    out = {k: v for k, v in re.findall(r'\s([\w-]+)="([^"]*)"', tag)}
    st = out.pop("style", "")
    for p in st.split(";"):
        if ":" in p:
            k, v = p.split(":", 1)
            out[k.strip()] = v.strip()
    return out


def _num(v: str | None, default: float = 0.0) -> float:
    if v is None:
        return default
    m = re.match(NUM, v.strip())
    return float(m.group(0)) if m else default


INHERIT = (
    "font-size",
    "font-family",
    "font-weight",
    "font-style",
    "text-anchor",
    "letter-spacing",
    "dominant-baseline",
)

# Where the alphabetic baseline sits below y for a dominant-baseline, in em
# (DejaVu: ascender 0.928, descender 0.236, x-height 0.52).
BASELINE_SHIFT = {"central": 0.346, "middle": 0.26, "hanging": 0.729, "text-before-edge": 0.928}


def parse(svg: str) -> tuple[list[str], list[Rect], list[Text], float, float]:
    parts = TOKEN_RE.split(svg)
    css = _css(svg)
    vb = re.search(rf'viewBox="0 0 ({NUM}) ({NUM})"', svg)
    W, H = (float(vb.group(1)), float(vb.group(2))) if vb else (1600.0, 1000.0)
    stack: list[tuple[dict[str, str], str]] = [({}, "")]
    rects: list[Rect] = []
    texts: list[Text] = []
    marks: list[Mark] = []
    rules: list[tuple[float, float, float]] = []
    i = 0
    while i < len(parts):
        p = parts[i]
        if not p.startswith("<") or p.startswith("<!--") or p.startswith("<style"):
            i += 1
            continue
        if p.startswith("</g"):
            if len(stack) > 1:
                stack.pop()
        elif p.startswith("<g") or p.startswith("<svg"):
            props = _props(p)
            inh = dict(stack[-1][0])
            for cls in props.get("class", "").split():
                inh.update({k: v for k, v in css.get("." + cls, {}).items() if k in INHERIT})
            inh.update({k: v for k, v in props.items() if k in INHERIT})
            ident = props.get("id", props.get("class", stack[-1][1])) if p.startswith("<g") else ""
            if not p.endswith("/>"):
                stack.append((inh, ident))
        elif p.startswith("<rect"):
            pr = _props(p)
            w, h = _num(pr.get("width")), _num(pr.get("height"))
            if (w <= 14 and h <= 14) or w <= 6 or h <= 6:
                mb = mark_box(p)
                if mb:
                    marks.append(Mark(*mb, i, stack[-1][1]))
            elif "url(#" not in pr.get("fill", ""):
                rects.append(Rect(_num(pr.get("x")), _num(pr.get("y")), w, h, i, stack[-1][1]))
        elif re.match(r"<(circle|ellipse|line|polygon|polyline)\b", p):
            mb = mark_box(p)
            if mb:
                marks.append(Mark(*mb, i, stack[-1][1]))
                if p.startswith("<line") and mb[3] - mb[1] < 0.5 and mb[2] - mb[0] > 40:
                    rules.append((mb[0], mb[2], mb[1]))
        elif p.startswith("<path"):
            pr = _props(p)
            m = re.fullmatch(
                rf"M\s*({NUM})\s+({NUM})\s+h\s*({NUM})\s+v\s*({NUM})\s+h\s*{NUM}\s+z",
                pr.get("d", "").strip(),
            )
            if m:
                x, y, w, h = (float(g) for g in m.groups())
                rects.append(Rect(x, y, w, h, i, stack[-1][1]))
            else:
                mb = mark_box(p)
                if mb and mb[2] - mb[0] <= 40 and mb[3] - mb[1] <= 40:
                    marks.append(Mark(*mb, i, stack[-1][1]))
        elif p.startswith("<text"):
            j = i
            while j < len(parts) and not parts[j].startswith("</text"):
                j += 1
            body = re.sub(r"<[^>]+>", "", "".join(parts[i + 1 : j]))
            body = (
                body.replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", '"')
                .replace("&#160;", " ")
            )
            pr = dict(stack[-1][0])
            pr.update({k: v for k, v in css.get("text", {}).items()})
            for cls in _props(p).get("class", "").split():
                pr.update(css.get("." + cls, {}))
                pr.update(css.get("text." + cls, {}))
            pr.update(_props(p))
            size = _num(pr.get("font-size"), 16.0)
            bold = pr.get("font-weight", "400") in ("bold", "700", "600", "800", "900", "bolder")
            fam = pr.get("font-family", "DejaVu Sans").replace("'", "").replace('"', "")
            t = Text(
                _num(pr.get("x")),
                _num(pr.get("y")),
                pr.get("text-anchor", "start"),
                size,
                bold,
                fam,
                body.strip(),
                i,
                stack[-1][1],
            )
            t.italic = pr.get("font-style", "") in ("italic", "oblique")
            t.yoff = BASELINE_SHIFT.get(pr.get("dominant-baseline", ""), 0.0) * size
            t.y += t.yoff
            t.width = measure(body.strip(), size, bold, fam, _num(pr.get("letter-spacing")))
            if t.body:
                texts.append(t)
            i = j
        i += 1
    rects = [r for r in rects if r.area < 0.9 * W * H]
    # Containment tree.
    for r in rects:
        best = None
        for o in rects:
            if o is r or o.area <= r.area:
                continue
            if o.holds(r.x, r.y, r.x + r.w, r.y + r.h, 0.5) and (
                best is None or o.area < best.area
            ):
                best = o
        r.parent = best
        if best:
            best.children.append(r)
    for t in texts:
        best = None
        for r in rects:
            if r.holds(t.left, t.top, t.right, t.y + 0.236 * t.size, 2.0) and (
                best is None or r.area < best.area
            ):
                best = r
        # A text a little wider than its box (it overflows by a few px) still
        # belongs to the smallest box that holds its centre and its height.
        cx = (t.left + t.right) / 2
        for r in rects:
            if (
                r.holds(cx - 1, t.top, cx + 1, t.y + 0.236 * t.size, 2.0)
                and t.width <= r.w + 12
                and (best is None or r.area < best.area)
            ):
                best = r
        t.box = best
    global MARKS, RULES
    MARKS = [m for m in marks if not any(m.ident.startswith(c) for c in CHROME_IDS)]
    RULES = rules
    return parts, rects, texts, W, H


# Chrome and drawn objects (a pad's labels sit where the pad's art puts them).
CHROME_IDS = (
    "title-block-ref",
    "title-strip-ref",
    "color-key",
    "title-block",
    "title-strip",
    "nes-pad",
    "power-pad",
)


@dataclass
class Unit:
    """The texts one box holds, with the box's role."""

    box: Rect
    role: str
    texts: list[Text]
    marks: list[Mark] = field(default_factory=list)  # leading bullets and boxes
    ruled: bool = False  # a rule under its title: the lines keep their heights


def lines_of(texts: list[Text]) -> list[list[Text]]:
    rows: list[list[Text]] = []
    for t in sorted(texts, key=lambda t: (t.y, t.x)):
        if rows and abs(rows[-1][0].y - t.y) < 2.5:
            rows[-1].append(t)
        else:
            rows.append([t])
    return rows


def is_header(box: Rect) -> bool:
    p = box.parent
    return (
        p is not None
        and box.h <= HEADER_H
        and abs(box.y - p.y) < 2.5
        and abs(box.x - p.x) < 2.5
        and box.w > 0.9 * p.w
        and box.h < 0.6 * p.h
    )


def occluded(r: Rect, rects: list[Rect]) -> bool:
    """True when a later, unrelated shape covers the box's centre."""
    cx, cy = r.x + r.w / 2, r.y + r.h / 2
    anc = set()
    p = r.parent
    while p is not None:
        anc.add(id(p))
        p = p.parent
    for o in rects:
        if o.idx <= r.idx or id(o) in anc or o.parent is r:
            continue
        if o.holds(cx - 1, cy - 1, cx + 1, cy + 1, 0) and o.area > 0.15 * r.area:
            return True
    return False


def content_box(r: Rect) -> Rect:
    """The box, or the part right of an accent stripe drawn inside its left
    edge (a 4 px rule beside a note): text insets count from the stripe. A
    box with a header band counts from below the band, so its own first line
    is not pulled up into the header (a stacked panel's caption)."""
    hdr = [c for c in r.children if is_header(c)]
    if hdr:
        b = max(c.y + c.h for c in hdr)
        r = Rect(r.x, b, r.w, r.y + r.h - b, r.idx, r.ident, r.parent, r.children)
    for m in MARKS:
        if (
            m.x1 - m.x0 <= 6
            and m.y1 - m.y0 >= 0.4 * r.h
            and r.x + 2 < m.x0 < r.x + 24
            and r.holds(m.x0, m.y0, m.x1, m.y1, 0.5)
        ):
            return Rect(m.x1, r.y, r.x + r.w - m.x1, r.h, r.idx, r.ident, r.parent, r.children)
    return r


def units(rects: list[Rect], texts: list[Text]) -> list[Unit]:
    by: dict[int, list[Text]] = {}
    for t in texts:
        if t.box is not None and not any(t.ident.startswith(c) for c in CHROME_IDS):
            by.setdefault(id(t.box), []).append(t)
    out = []
    for r in rects:
        ts = by.get(id(r))
        if not ts or any(r.ident.startswith(c) for c in CHROME_IDS):
            continue
        if is_header(r):
            out.append(Unit(r, "header", ts))
            continue
        # Free text of a box with child boxes: only what sits above the
        # first child (the box's own title or caption) is checked, as a block.
        # A badge, pin or notch on the top edge is not a part below the title.
        parts = [c for c in r.children if not (c.h <= 22 and c.y - r.y < 6)]
        if parts:
            # The box's own text: what no part sits above in its column (a
            # title above the parts, a note left of them), not a caption below.
            # A label between parts (an arrow's label) has a part on its left
            # in its band and is not the box's own text.
            own = [
                t
                for t in ts
                if not any(c.x < t.right and t.left < c.x + c.w and c.y < t.y for c in parts)
                and not any(c.x + c.w <= t.left and c.y < t.y and t.top < c.y + c.h for c in parts)
            ]
            # Only lines that start at the box's left side are its own text
            # (a title, a note); a label in mid-panel (an annotation on a
            # chart line) belongs to the drawing. A line moves whole.
            lines = [ln for ln in lines_of(own) if min(t.left for t in ln) <= r.x + GROUP_LEFT]
            own = [t for ln in lines for t in ln]
            if own:
                out.append(Unit(content_box(r), "group", own))
            continue
        cb = content_box(r)
        dates = [t for t in ts if DATE_RE.match(t.body)]
        # A release cell (a roadmap box): the date on a line of its own. A
        # history row with the date at the right of the version line is a
        # list row, not a centred box.
        if (
            any(VERSION_RE.match(t.body) for t in ts)
            and dates
            and not any(o is not d and abs(o.y - d.y) < 2.5 for d in dates for o in ts)
        ):
            out.append(Unit(cb, "release", ts))
            continue
        if occluded(r, rects):
            continue  # a box drawn over by a later shape (a pad over a picture)
        rows = lines_of(ts)
        longest = max(max(t.width for t in row) for row in rows)
        top, bottom = extent(ts)
        tall = len(rows) > 1 and r.h > TALL_H and r.h > TALL_X * (bottom - top + 10)
        multi_col = any(len(row) > 1 for row in rows)
        if len(rows) == 1 and multi_col:
            out.append(Unit(cb, "row", ts))
        elif multi_col:
            out.append(Unit(cb, "table", ts))
        elif tall:
            out.append(Unit(cb, "block", ts))  # a tall box: its text starts at the top
        elif len(rows) <= LEAF_LINES and (
            r.w <= LEAF_W or any(t.anchor == "middle" for t in ts) or longest >= LEAF_FILL * r.w
        ):
            out.append(Unit(cb, "leaf", ts))
        else:
            # Left-aligned, and centred vertically (equal padding above and
            # below) unless the box is tall for its text (then a block).
            out.append(Unit(cb, "cell", ts))
    for u in out:
        u.marks = leading_marks(u)
        b = u.box
        u.ruled = u.role not in ("release",) and any(
            x1 - x0 >= 0.5 * b.w and b.x - 1 <= x0 and x1 <= b.x + b.w + 1 and b.y < y < b.y + b.h
            for x0, x1, y in RULES
        )
    return consistent(out)


def leading_marks(u: Unit) -> list[Mark]:
    """Bullets, check boxes and dots just left of the unit's lines."""
    lo = min(t.top for t in u.texts) - 4
    hi = max(t.y for t in u.texts) + 6
    left = min(t.left for t in u.texts)
    return [
        m
        for m in MARKS
        if u.box.holds(m.x0, m.y0, m.x1, m.y1, 0.5)
        and m.x0 > u.box.x + 2  # not an accent stripe or a pin on the edge
        and m.y1 - m.y0 <= 24
        and any(
            abs((m.y0 + m.y1) / 2 - (t.y - 0.36 * t.size)) <= 0.3 * t.size
            and t.left - 16 <= m.x1 <= t.left + 2
            for t in u.texts
        )
        and m.y1 >= lo
        and m.y0 <= hi
        and m.x1 <= left + 2
    ]


RANK = {"leaf": 0, "cell": 1, "block": 2}


def consistent(us: list[Unit]) -> list[Unit]:
    """Boxes of one size in one column or one row take one role.

    Three or more boxes of a parent that share x and width (a stack, such as
    a memory map) or y and height (a strip, such as a roadmap) are one kind
    of element: all take the most left-leaning role any of them needs (leaf,
    then cell, then block), so a column never mixes centred and left text.
    """

    def holder(r: Rect) -> int:
        # A thin wrapper (a chip's package around its die) is not the container.
        p = r.parent
        if p is not None and p.area < 2 * r.area and p.parent is not None:
            p = p.parent
        return id(p)

    for key in (
        lambda u: (holder(u.box), round(u.box.x), round(u.box.w)),
        lambda u: (holder(u.box), round(u.box.y), round(u.box.h)),
        # Wide boxes of one height in one panel (a grid of notes or rules).
        lambda u: (holder(u.box), round(u.box.h)) if u.box.w >= 250 else (id(u),),
    ):
        groups: dict[tuple, list[Unit]] = {}
        for u in us:
            if u.role in RANK:
                groups.setdefault(key(u), []).append(u)
        for g in groups.values():
            if len(g) < 3:
                continue
            role = max((u.role for u in g), key=RANK.__getitem__)
            for u in g:
                u.role = role
    return us


def solo(t: Text, u: Unit) -> bool:
    """True when no other text of the unit shares the text's line."""
    return not any(o is not t and abs(o.y - t.y) < 2.5 for o in u.texts)


def left_edge(u: Unit) -> float:
    """Where a left-aligned unit starts: its first column, or its bullets.

    A centred text alone on its line counts at the edge it will move to (the
    fixer makes it left-aligned), so it does not set the edge.
    """
    if u.role in ("row", "table"):
        first = min(u.texts, key=lambda t: t.left)
        return min([first.left] + [m.x0 for m in u.marks])
    keep = [t for t in u.texts if t.anchor == "start" or (t.anchor == "middle" and not solo(t, u))]
    lefts = [t.left for t in keep] + [m.x0 for m in u.marks]
    if not lefts:
        lefts = [t.left for t in u.texts if t.anchor != "end"] or [t.left for t in u.texts]
        return min(lefts) if not any(t.anchor == "middle" for t in u.texts) else u.box.x + inset(u)
    return min(lefts)


def inset(u: Unit) -> float:
    """INSET, or less where the block's widest line would come closer than
    that to the right edge: then the padding is equal on both sides."""
    starts = [t for t in u.texts if t.anchor == "start"]
    span = max((t.width for t in u.texts if t.anchor == "middle"), default=0.0)
    if starts:
        lo = min([t.left for t in starts] + [m.x0 for m in u.marks])
        span = max(span, max(t.right for t in starts) - lo)
    if u.role == "row":
        span = max(t.width for t in u.texts)
    return min(INSET, max(4.0, (u.box.w - span) / 2))


def top_pad(u: Unit) -> float:
    """TOP_PAD, or less in a box too short for it: then the padding above the
    cap top equals the padding below the last baseline."""
    top, bottom = extent(u.texts)
    pad = min(TOP_PAD, max(2.0, (u.box.h - (bottom - top)) / 2))
    # A mark in the top-left corner (a chip's pin-1 dot) keeps the text below it.
    b = u.box
    room = b.h - (bottom - top) - 2.0  # the most a pad can be without overflowing
    for m in MARKS:
        if m in u.marks:
            continue  # the unit's own bullet, beside its line
        if (
            b.holds(m.x0, m.y0, m.x1, m.y1, 0.5)
            and m.x0 < b.x + INSET + 6
            and m.y0 < b.y + pad + 4
            and m.x1 - m.x0 <= 10
            and m.y1 - m.y0 <= 10
        ):
            pad = max(pad, min(m.y1 - b.y + 3, room))
    return pad


def extent(ts: list[Text]) -> tuple[float, float]:
    top = min(t.top for t in ts)
    bottom = max(t.y for t in ts)
    return top, bottom


def badges(u: Unit) -> list[Rect]:
    """Tags on a box's top edge (a CURRENT badge)."""
    return [c for c in u.box.children if c.h <= 22 and c.y - u.box.y < 6]


def release_lines(u: Unit) -> tuple[list[Text], list[Text], list[Text], list[Text]]:
    """A release entry's version, codename, date and description texts."""
    rows = lines_of(u.texts)
    ver = next((r for r in rows if any(VERSION_RE.match(t.body) for t in r)), rows[0])
    code = next((r for r in rows if any(t.body.startswith('"') for t in r)), ver)
    date = next((r for r in rows if any(DATE_RE.match(t.body) for t in r)), [])
    used = {id(t) for r in (ver, code, date) for t in r}
    desc = [t for t in u.texts if id(t) not in used]
    return ver, code, date, desc


def release_plan(u: Unit) -> tuple[dict[int, float], bool]:
    """Each text's target baseline, and whether the blank line fits.

    The first line keeps its place for now (the block is then moved to the
    top padding as a whole); the rest stack at RELEASE_PITCH, with one more
    pitch before the description when the box has room for it.
    """
    ver, code, date, desc = release_lines(u)
    v0 = ver[0].y
    lines: list[list[Text]] = [ver]
    if code is not ver:
        lines.append(code)
    if date and date is not ver and date is not code:
        lines.append(date)
    drows = lines_of(desc)
    first_cap = CAP * max(t.size for t in ver)
    for gap in (1, 0):
        n = len(lines) - 1 + (len(drows) + gap if drows else 0)
        last = max(t.size for t in (drows[-1] if drows else lines[-1]))
        need = RELEASE_TOP + first_cap + n * RELEASE_PITCH + 0.236 * last + 4.0
        if need <= u.box.h + 0.5 or gap == 0:
            break
    target: dict[int, float] = {}
    y = v0
    for i, row in enumerate(lines):
        y = v0 + i * RELEASE_PITCH
        for t in row:
            target[id(t)] = y
    y += gap * RELEASE_PITCH
    for row in drows:
        y += RELEASE_PITCH
        for t in row:
            target[id(t)] = y
    # Then the whole stack sits at the top padding.
    top = v0 - first_cap
    # One top padding for every release box, so the versions of a strip
    # share a baseline (a badge reaches at most 4 px into the box: the fixer
    # lifts one that reaches further, and the checker flags it).
    pad = RELEASE_TOP
    shift = (u.box.y + pad) - top
    return {k: v + shift for k, v in target.items()}, gap == 1


def offsets(u: Unit) -> list[tuple[str, float]]:
    """(what, offset in px) for every way the unit departs from its rule."""
    b = u.box
    out: list[tuple[str, float]] = []
    top, bottom = extent(u.texts)
    vmid = (top + bottom) / 2 - (b.y + b.h / 2)
    if u.role == "leaf":
        # A centred box: every line's measured centre on the box's centre,
        # and every line middle-anchored at one shared x.
        for t in u.texts:
            d = (t.left + t.right) / 2 - (b.x + b.w / 2)
            if abs(d) > CENTRE_TOL:
                out.append((f"h-centre {t.body[:28]!r}", d))
            if t.anchor != "middle":
                out.append((f"start-anchored in a centred box {t.body[:28]!r}", d))
        xs = {round(t.x, 1) for t in u.texts}
        if len(xs) > 1:
            out.append(("lines at different anchor x", max(xs) - min(xs)))
        if abs(vmid) > TOL and not u.ruled:
            out.append(("v-centre", vmid))
    elif u.role in ("header", "row", "cell"):
        d = left_edge(u) - (b.x + inset(u))
        if abs(d) > TOL:
            out.append((f"inset {u.texts[0].body[:28]!r}", d))
        if abs(vmid) > TOL and not u.ruled:
            out.append(("v-centre", vmid))
    if u.role == "release":
        target, _ = release_plan(u)
        for t in u.texts:
            d = t.y - target[id(t)]
            if abs(d) > TOL:
                out.append((f"release pitch {t.body[:28]!r}", d))
        # A release entry is a centred box: every line at the box's centre,
        # middle-anchored, so all lines share one anchor x.
        for t in u.texts:
            d = (t.left + t.right) / 2 - (b.x + b.w / 2)
            if abs(d) > CENTRE_TOL or t.anchor != "middle":
                out.append((f"release centre {t.body[:28]!r}", d))
        for c in badges(u):
            if c.y + c.h > min(t.top for t in u.texts) - 1:
                out.append(("badge over the first line", c.y + c.h - min(t.top for t in u.texts)))
    if u.role in ("block", "cell", "group", "header"):
        for t in u.texts:
            if t.anchor == "middle" and solo(t, u):
                out.append((f"centred in a left role {t.body[:28]!r}", t.left - (b.x + inset(u))))
    if u.role in ("block", "table", "group"):
        d = left_edge(u) - (b.x + inset(u))
        if abs(d) > TOL:
            out.append((f"inset {u.texts[0].body[:28]!r}", d))
        dt = top - (b.y + top_pad(u))
        if abs(dt) > TOL and not u.ruled:
            out.append(("top", dt))
    return out


def check(path: Path, verbose: bool = False) -> tuple[int, dict[str, int]]:
    _, rects, texts, _, _ = parse(path.read_text())
    n = 0
    roles: dict[str, int] = {}
    for t in texts:
        if (
            DATE_RE.match(t.body)
            and not t.italic
            and not any(t.ident.startswith(c) for c in CHROME_IDS)
        ):
            n += 1
            if verbose:
                print(f"  date   ({t.x:g},{t.y:g}) not italic: {t.body}")
    for u in units(rects, texts):
        roles[u.role] = roles.get(u.role, 0) + 1
        for what, d in offsets(u):
            n += 1
            if verbose:
                print(
                    f"  {u.role:6} box ({u.box.x:g},{u.box.y:g} {u.box.w:g}x{u.box.h:g}) "
                    f"{what}: {d:+.1f}"
                )
    return n, roles


def main(argv: list[str]) -> int:
    verbose = "--verbose" in argv
    files = [a for a in argv if not a.startswith("--")] or [str(ROOT / f) for f in DEFAULT_FILES]
    total = 0
    for f in files:
        n, roles = check(Path(f), verbose)
        total += n
        rs = ", ".join(f"{k} {v}" for k, v in sorted(roles.items()))
        print(f"{Path(f).name}: {n} off-rule ({rs})")
    print(f"total: {total} off-rule (tolerance {TOL} px)")
    return 1 if total else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
