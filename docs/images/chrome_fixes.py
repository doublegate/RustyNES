#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Give a recolored blueprint the reference chrome and one title block.

Usage: python3 chrome_fixes.py FILE.svg [FILE.svg ...]   (edits in place)

Runs after ``recolor_blueprint.py``. The rules are the art-direction
addendum of 2026-12-20 (docs/images/STYLE.md, "Blueprint chrome" and "Title
block"):

- the ground is BLUEPRINT (``#0F2F57``); the grid is a 20 px minor and a
  100 px major pattern of ``#E8EEF6`` lines at 7 % and 14 % opacity, 0.5 and
  0.8 px wide; corner registration and crop marks are removed;
- every drawing has exactly one title block, in the style of
  mister/mister-blueprint.svg: a step-1 frame with a 2 px WHITE border, a
  step-2 header bar reading TITLE BLOCK, and step-1 cells parted by WHITE
  rules, with UPPERCASE LIGHT_SOFT labels and bold WHITE values (the style
  of the README blueprint 1 title strip, the maintainer's reference). Where a drawing has no room at the bottom
  right, the compact variant (one row of cells) sits at the right end of the
  title band, and the colour key moves left to make room;
- the drawing number appears once, in the title block.

Each figure's entry in ``FIGURES`` says where its block goes and what it
replaces. Only the drawing's chrome is touched: no content is removed (an old
title block or a duplicate drawing-number cell is chrome), and no text is
shrunk.
"""

from __future__ import annotations

import importlib.util
import re
import sys
from html import escape
from pathlib import Path

from PIL import ImageFont

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("palette", HERE / "palette.py")
assert _spec is not None and _spec.loader is not None
P = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(P)

STEP1, STEP2, STEP3 = P.BLUE_RAMP[1], P.BLUE_RAMP[2], P.BLUE_RAMP[3]
WHITE, INK, SOFT = "#FFFFFF", P.INK, P.LIGHT_SOFT
COND = P.FONT_SANS_CONDENSED
MONO = P.FONT_MONO

VERSION = 'v3.8.0 "Slipstream"'
DATE = "2026-12-20"
LICENSE = "GPL-3.0-only"
PROJECT = "RustyNES"


def _font(bold: bool, size: float, mono: bool = False) -> ImageFont.FreeTypeFont:
    name = (
        ("DejaVuSansMono-Bold.ttf" if bold else "DejaVuSansMono.ttf")
        if mono
        else ("DejaVuSansCondensed-Bold.ttf" if bold else "DejaVuSansCondensed.ttf")
    )
    return ImageFont.truetype(P.font_file(name), round(size * 4))


def text_width(s: str, size: float, bold: bool = False, mono: bool = False, ls: float = 0) -> float:
    return _font(bold, size, mono).getlength(s) / 4 + ls * len(s)


# --- the figures ------------------------------------------------------------
#
# tb: ("band", x, y, w, h)        compact block at the right end of this band
#     ("replace", "anchor text")  full block in the lower-half box holding it
#     ("at", x, y, w, h)          full block here (the area is cleared first)
# clear: boxes whose contents are chrome to remove (x, y, w, h), and
# drop_text: regexes for single chrome texts to remove (a second number).

FIGURES: dict[str, dict] = {
    "shared-core.svg": {
        "no": "RNE-MOB-001",
        "title": "One Core, Two Phone Apps",
        "clear": [(1290, 26, 284, 44)],
        "tb": ("band", 26, 26, 1548, 44),
    },
    "apu-blueprint.svg": {
        "no": "RNE-APU-001",
        "title": "2A03 APU: Channels, Frame Counter and Mixer",
        "tb": ("replace", "TITLE"),
    },
    "architecture-blueprint.svg": {
        "no": "RNE-ARCH-003",
        "title": "RustyNES at Run Time",
        "tb": ("band", 40, 40, 1520, 72),
    },
    "bus-blueprint.svg": {
        "no": "RNE-BUS-001",
        "title": "The System Bus",
        "clear": [(1110, 22, 468, 78)],
        "tb": ("band", 22, 22, 1556, 78),
    },
    "datapaths-blueprint.svg": {
        "no": "RNE-DATA-001",
        "title": "States, Movies, Netplay and the Epoch",
        "tb": ("band", 44, 40, 1208, 76),  # left of the EMULATION_EPOCH cell (x 1260)
    },
    "layers-blueprint.svg": {
        "no": "RNE-ARCH-004",
        "title": "One Core, Every Platform",
        "tb": ("band", 40, 38, 1520, 76),
        "key_y": 90,
    },
    "cpu-blueprint.svg": {
        "no": "RNE-CPU-001",
        "title": "2A03 CPU: Registers, Memory Map and the Bus Cycle",
        "tb": ("replace", "DWG NO."),
    },
    "divergence-lens-concept.svg": {
        "no": "RNE-LENS-001",
        "title": "The Divergence Lens",
        "type": "Concept Drawing",
        "drop_text": [r"^CONCEPT DRAWING$"],
        "tb": ("replace", "DRAWING NUMBER", 20),
    },
    "hazard-finder-concept.svg": {
        "no": "RNE-HAZ-001",
        "title": "Power-On Hazard Finder",
        "type": "Concept Drawing",
        "tb": ("replace", "DRAWING TYPE"),
    },
    "mapper-blueprint.svg": {
        "no": "RNE-MAP-001",
        "title": "Mappers: Banking, Nametables and IRQ Paths",
        "tb": ("replace", "SCALE"),
    },
    "mister-blueprint.svg": {
        "no": "RNE-MISTER-001",
        "drop_text": [r"^RNE-MISTER-001\s+\|"],
        "tb": None,  # the reference block stays
    },
    "cosim-blueprint.svg": {
        "no": "RNE-COSIM-001",
        "title": "The MiSTer Core, Checked Against the Emulator",
        "tb": ("band", 44, 42, 1512, 92),
        "key_y": 108,
    },
    "ghost-blueprint.svg": {
        "no": "RNE-GHOST-001",
        "title": "Ghost Racing",
        "clear": [(1250, 46, 304, 80)],
        "tb": ("band", 46, 46, 1508, 80),
    },
    "hosted-blueprint.svg": {
        "no": "RNE-HOST-001",
        "title": "The Hosted Service",
        "tb": ("band", 50, 50, 1500, 92),
    },
    "performance-blueprint.svg": {
        "no": "RNE-PERF-001",
        "title": "Measure, Then Decide",
        "tb": ("band", 50, 48, 1500, 92),
        "key_y": 110,
    },
    "frontend-blueprint.svg": {
        "no": "RNE-FE-001",
        "title": "A Frame's Path",
        "tb": ("band", 52, 48, 1496, 84),
    },
    "ppu-blueprint.svg": {
        "no": "RNE-PPU-001",
        "title": "2C02 PPU: Registers, Address Space and Frame Timing",
        "drop_text": [r"^RNE-PPU-001\s+\|"],
        "tb": ("replace", "Not to scale"),
    },
    "tool-paths-blueprint.svg": {
        "no": "RNE-TOOLS-001",
        "title": "Tool Paths: MCP, DAP and GDB",
        "tb": ("replace", "DRAWING TITLE", 14),
    },
    "rollback-spectate.svg": {
        "no": "RNE-NET-001",
        "title": "Netplay: Rollback and Edge Spectating",
        "tb": ("replace", "DRAWING NO:"),
    },
    "RustyNES_Arch-Blueprint_2-v2.svg": {
        "no": "RNE-ARCH-002",
        "title": "RustyNES: System Architecture and Release History",
        "drop_text": [r"^RNE-ARCH-002\s+\|"],
        "tb": ("replace", "RNE-ARCH-002"),
    },
    "release-lines-blueprint.svg": {
        "no": "RNE-REL-001",
        "title": "RustyNES Release Lines",
        "tb": ("band", 36, 32, 1528, 82),
    },
    "desktop-layout.svg": {
        "no": "RNE-UI-002",
        "title": "Desktop App (egui Shell)",
        "type": "UI Wireframe",
        "clear": [(1240, 22, 338, 48)],
        "tb": ("band", 20, 20, 1560, 52),
    },
}

STATUS = {
    "Concept Drawing": "Concept: not built",
}


# --- SVG token helpers ------------------------------------------------------

NUM = r"(-?\d+(?:\.\d+)?)"


def _attr(tag: str, name: str) -> float | None:
    m = re.search(rf'\s{name}="{NUM}"', tag)
    return float(m.group(1)) if m else None


def _inside(x: float, y: float, r: tuple[float, float, float, float], tol: float = 1.5) -> bool:
    return r[0] - tol <= x <= r[0] + r[2] + tol and r[1] - tol <= y <= r[1] + r[3] + tol


ELEM_RE = re.compile(
    r"<text\b[^>]*>.*?</text>|<(?:rect|line|circle|ellipse)\b[^>]*/>",
    re.DOTALL,
)


def clear_area(svg: str, r: tuple[float, float, float, float]) -> tuple[str, int]:
    """Remove every rect, line, circle and text lying wholly inside ``r``."""
    n = 0

    def drop(m: re.Match[str]) -> str:
        nonlocal n
        t = m.group(0)
        head = t.split(">", 1)[0]
        if head.startswith("<text"):
            x, y = _attr(head, "x"), _attr(head, "y")
            ok = x is not None and y is not None and _inside(x, y, r)
        elif head.startswith("<rect"):
            x, y = _attr(head, "x") or 0.0, _attr(head, "y") or 0.0
            w, h = _attr(head, "width") or 0.0, _attr(head, "height") or 0.0
            ok = _inside(x, y, r) and _inside(x + w, y + h, r) and "url(#" not in head
        elif head.startswith("<line"):
            pts = [_attr(head, k) for k in ("x1", "y1", "x2", "y2")]
            x1, y1, x2, y2 = pts
            ok = (
                x1 is not None
                and y1 is not None
                and x2 is not None
                and y2 is not None
                and _inside(x1, y1, r)
                and _inside(x2, y2, r)
            )
        else:
            x, y = _attr(head, "cx"), _attr(head, "cy")
            ok = x is not None and y is not None and _inside(x, y, r)
        if ok:
            n += 1
            return ""
        return t

    return ELEM_RE.sub(drop, svg), n


def drop_texts(svg: str, patterns: list[str]) -> str:
    def drop(m: re.Match[str]) -> str:
        t = m.group(0)
        body = re.sub(r"<[^>]+>", "", t).strip()
        return "" if any(re.search(p, body) for p in patterns) else t

    return re.sub(r"<text\b[^>]*>.*?</text>", drop, svg, flags=re.DOTALL)


def find_box_with_text(svg: str, anchor: str) -> tuple[float, float, float, float]:
    """The outermost rect in the lower half that holds the anchor text."""
    m = None
    for t in re.finditer(r"<text\b[^>]*>(.*?)</text>", svg, re.DOTALL):
        if re.sub(r"<[^>]+>", "", t.group(1)).strip().lower().startswith(anchor.lower()):
            m = t
            break
    if m is None:
        raise SystemExit(f"anchor text {anchor!r} not found")
    head = m.group(0).split(">", 1)[0]
    tx, ty = _attr(head, "x"), _attr(head, "y")
    if tx is None or ty is None:
        raise SystemExit(f"anchor text {anchor!r} has no x/y")
    vb = re.search(rf'viewBox="0 0 {NUM} {NUM}"', svg)
    if vb is None:
        raise SystemExit("no viewBox")
    W, H = float(vb.group(1)), float(vb.group(2))
    best = None
    for r in re.finditer(r"<rect\b[^>]*>", svg):
        h = r.group(0)
        x, y = _attr(h, "x") or 0.0, _attr(h, "y") or 0.0
        w, hh = _attr(h, "width") or 0.0, _attr(h, "height") or 0.0
        if w > 0.5 * W or hh > 0.5 * H or y < 0.4 * H:
            continue
        if x <= tx <= x + w and y <= ty <= y + hh and (best is None or w * hh > best[2] * best[3]):
            best = (x, y, w, hh)
    if best is None:
        raise SystemExit(f"no box holds {anchor!r}")
    return best


# --- chrome -----------------------------------------------------------------


def normalize_grid(svg: str) -> str:
    def fix(m: re.Match[str]) -> str:
        pat = m.group(0)
        w = _attr(pat.split(">", 1)[0], "width")
        if w not in (20.0, 100.0) or "<path" not in pat:
            return pat
        op, sw = ("0.07", "0.5") if w == 20.0 else ("0.14", "0.8")

        def path(p: re.Match[str]) -> str:
            t = p.group(0)
            t = re.sub(r'\s(stroke|stroke-opacity|stroke-width|opacity)="[^"]*"', "", t)
            return t.replace(
                "<path",
                f'<path stroke="#E8EEF6" stroke-opacity="{op}" stroke-width="{sw}"',
                1,
            )

        return re.sub(r"<path\b[^>]*/>", path, pat)

    return re.sub(r"<pattern\b[^>]*>.*?</pattern>", fix, svg, flags=re.DOTALL)


def normalize_ground(svg: str) -> str:
    return re.sub(r"#0[Bb]2(444|[Aa]4[Aa])\b", P.BLUEPRINT, svg)


def drop_registration_marks(svg: str) -> str:
    """Remove corner registration and crop marks (a commented group or run)."""
    rx = re.compile(
        r"[ \t]*<!--[^>]*?(?:[Rr]egistration|[Cc]rop marks)[^>]*?-->\s*"
        r"(?:<g\b[^>]*>.*?</g>|(?:[ \t]*<(?:line|path)\b[^>]*/>\s*)+)",
        re.DOTALL,
    )
    return rx.sub("", svg)


# --- title blocks -----------------------------------------------------------


def _sty(**kw: str) -> str:
    """Inline style: a drawing's CSS (``text { fill: ... }``) beats attributes."""
    return ' style="' + ";".join(f"{k.replace('_', '-')}:{v}" for k, v in kw.items()) + '"'


def _rect(x: float, y: float, w: float, h: float, fill: str, sw: float) -> str:
    return (
        f'<rect x="{x:.1f}" y="{y:.1f}" width="{w:.1f}" height="{h:.1f}"'
        + _sty(
            fill=fill,
            fill_opacity="1",
            stroke=WHITE,
            stroke_width=f"{sw:g}",
            stroke_dasharray="none",
        )
        + "/>"
    )


def _txt(
    x: float, y: float, s: str, size: float, bold: bool, mono: bool, fill: str, ls: float
) -> str:
    fam = MONO if mono else COND
    return (
        f'<text x="{x:.1f}" y="{y:.1f}"'
        + _sty(
            font_family=fam.replace('"', "'"),
            font_size=f"{size:g}px",
            font_weight="700" if bold else "400",
            letter_spacing=f"{ls:g}px",
            fill=fill,
            opacity="1",
        )
        + f">{escape(s)}</text>"
    )


def _cell(x, y, w, h, label, lines, *, lsize, vsize, mono=False) -> list[str]:
    out = [
        _rect(x, y, w, h, STEP1, 1.1),
        _txt(x + 11, y + lsize + 6, label, lsize, False, False, SOFT, 1),
    ]
    for i, v in enumerate(lines):
        out.append(
            _txt(x + 11, y + lsize + 8 + vsize * (i + 1) + 3 * i, v, vsize, True, mono, WHITE, 0)
        )
    return out


def _wrap(s: str, width: float, size: float) -> list[str]:
    words, lines, cur = s.split(), [], ""
    for w in words:
        t = f"{cur} {w}".strip()
        if cur and text_width(t, size, True) > width:
            lines.append(cur)
            cur = w
        else:
            cur = t
    return [*lines, cur] if cur else lines


def _need(label: str, value: str, size: float, mono: bool, lsize: float) -> float:
    return max(text_width(label, lsize, ls=1), text_width(value, size, True, mono)) + 22


def full_block(x, y, w, h, fig: dict) -> list[str]:
    """The reference block, laid out to fit ``w`` x ``h`` (header + rows).

    Tries the reference layout first (title, project and number, version
    with date and licence, status), then fewer rows, then smaller type.
    """
    hdr = 24
    kind = fig.get("type")
    status = STATUS.get(kind or "", "Current release")
    title = fig["title"]
    proj = ("PROJECT", PROJECT, False)
    no = ("DRAWING NO", fig["no"], True)
    ver, date, lic = ("VERSION", VERSION, False), ("DATE", DATE, True), ("LICENSE", LICENSE, False)
    stat = [("STATUS", status, False)] + ([("TYPE", kind, False)] if kind else [])
    T = ("DRAWING", title, False)
    layouts = [
        [[T], [proj, no], [ver, date, lic], stat],
        [[T], [proj, no], [ver, date, lic]],
        [[T, no], [proj, ver, date, lic]],
        # No room for a project cell: the drawing names the project.
        [
            [(T[0], title if title.startswith(PROJECT) else f"{PROJECT}: {title}", False), no],
            [ver, date, lic],
        ],
    ]
    tries = [(rows, vs, ls) for vs, ls in ((14, 11), (13, 10), (12, 9.5)) for rows in layouts]
    plan: list = []
    VS, LS = 14.0, 11.0
    for rows, VS, LS in tries:
        plan = []
        ok = True
        for row in rows:
            fixed = [
                _need(lab, v, VS + 2 if lab == "DRAWING NO" else VS, m, LS)
                if lab != "DRAWING"
                else 0.0
                for lab, v, m in row
            ]
            free = w - sum(fixed)
            if free < 0 or (any(lab == "DRAWING" for lab, _, _ in row) and free < 150):
                ok = False
                break
            n_title = 0
            widths = []
            for (lab, v, _m), fw in zip(row, fixed):
                if lab == "DRAWING":
                    widths.append(free)
                    n_title = len(_wrap(v, free - 22, VS))
                else:
                    widths.append(fw)
            if n_title == 0:  # no title cell: spread the slack evenly
                widths = [wd + free / len(row) for wd in widths]
            rh = LS + 14 + (VS + 3) * n_title if n_title else LS + VS + 20
            plan.append((row, widths, rh))
        if ok and hdr + sum(p[2] for p in plan) <= h + 0.5:
            break
    else:
        raise SystemExit(f"title block {w:g}x{h:g} too small for {fig['no']}")
    extra = (h - hdr - sum(p[2] for p in plan)) / len(plan)
    out = [
        _rect(x, y, w, h, STEP1, 2),
        _rect(x, y, w, hdr, STEP2, 1.2),
        _txt(x + 12, y + 16.5, "TITLE BLOCK", 12.5, True, False, WHITE, 1),
    ]
    cy = y + hdr
    for row, widths, rh in plan:
        rh += extra
        cx = x
        for (lab, v, m), cw in zip(row, widths):
            lines = _wrap(v, cw - 22, VS) if lab == "DRAWING" else [v]
            vs = VS + 2 if lab == "DRAWING NO" else VS
            out += _cell(cx, cy, cw, rh, lab, lines, lsize=LS, vsize=vs, mono=m)
            cx += cw
        cy += rh
    return out


def compact_block(right: float, y: float, h: float, fig: dict) -> tuple[list[str], float]:
    """One row of cells ending at ``right``; returns the elements and its x."""
    cells = [
        ("PROJECT", PROJECT, False),
        ("DRAWING NO", fig["no"], True),
        ("VERSION", VERSION, False),
        ("DATE", DATE, True),
        ("LICENSE", LICENSE, False),
    ]
    lsize, vsize = (9.5, 12.5) if h >= 40 else (8.5, 11.5)
    widths = [
        max(text_width(lab, lsize, ls=1), text_width(v, vsize, True, mono, ls=0.5 if mono else 0))
        + 18
        for lab, v, mono in cells
    ]
    x = right - sum(widths)
    out = [_rect(x, y, sum(widths), h, STEP1, 2)]
    cx = x
    ly = y + (h - lsize - vsize - 6) / 2 + lsize
    for (lab, v, mono), cw in zip(cells, widths):
        out.append(_rect(cx, y, cw, h, STEP1, 1.1))
        out.append(_txt(cx + 9, ly, lab, lsize, False, False, SOFT, 1))
        out.append(_txt(cx + 9, ly + vsize + 6, v, vsize, True, mono, WHITE, 0.5 if mono else 0))
        cx += cw
    return out, x


def _key_extent(svg: str) -> tuple[re.Match[str] | None, float, float]:
    m = re.search(r'<g id="color-key"[^>]*>.*?</g>', svg, re.DOTALL)
    if not m:
        return None, 0.0, 0.0
    xs = [float(v) for v in re.findall(r'<rect x="([\d.]+)"', m.group(0))]
    fs = re.search(r'font-size="([\d.]+)"', m.group(0).split(">", 1)[0])
    size = float(fs.group(1)) if fs else 11.0
    ends = [
        float(x) + text_width(t, size, True)
        for x, t in re.findall(r'<text x="([\d.]+)"[^>]*>([^<]*)</text>', m.group(0))
    ]
    return m, min(xs, default=0.0), max(ends, default=0.0)


# --- per-figure helpers -----------------------------------------------------


def _find_rect(svg: str, x: float, y: float) -> re.Match[str] | None:
    for m in re.finditer(r"<rect\b[^>]*>", svg):
        if _attr(m.group(0), "x") == x and _attr(m.group(0), "y") == y:
            return m
    return None


def restyle_rect(svg: str, x: float, y: float, **style: str) -> str:
    m = _find_rect(svg, x, y)
    if m is None:
        raise SystemExit(f"no rect at ({x}, {y})")
    t = re.sub(r'\sstyle="[^"]*"', "", m.group(0))
    end = -2 if t.endswith("/>") else -1
    return svg[: m.start()] + t[:end].rstrip() + _sty(**style) + t[end:] + svg[m.end() :]


def insert_after_rect(svg: str, x: float, y: float, elems: list[str]) -> str:
    m = _find_rect(svg, x, y)
    if m is None:
        raise SystemExit(f"no rect at ({x}, {y})")
    return svg[: m.end()] + "\n    " + "\n    ".join(elems) + svg[m.end() :]


def ink_texts(svg: str, r: tuple[float, float, float, float], fill: str = INK) -> str:
    """Give every text (and its spans) inside ``r`` the fill ``fill``."""

    def fix(m: re.Match[str]) -> str:
        t = m.group(0)
        head = t.split(">", 1)[0]
        x, y = _attr(head, "x"), _attr(head, "y")
        if x is None or y is None or not _inside(x, y, r):
            return t

        def tag(tm: re.Match[str]) -> str:
            g = re.sub(r"\s(fill|style)=\"[^\"]*\"", "", tm.group(0))
            return g[:-1] + _sty(fill=fill, opacity="1") + ">"

        return re.sub(r"<(?:text|tspan)\b[^>]*>", tag, t)

    return re.sub(r"<text\b[^>]*>.*?</text>", fix, svg, flags=re.DOTALL)


def strip_block(
    x: float, y: float, w: float, h: float, cells: list[tuple[str, str, float, float]]
) -> list[str]:
    """The README blueprint 1 title strip: cells parted by WHITE rules."""
    out = [
        f'<rect x="{x:g}" y="{y:g}" width="{w:g}" height="{h:g}"'
        + _sty(fill=STEP1, fill_opacity="1", stroke=WHITE, stroke_width="1.4")
        + "/>"
    ]
    cx = x
    for i, (label, value, cw, size) in enumerate(cells):
        if i:
            out.append(
                f'<line x1="{cx:g}" y1="{y:g}" x2="{cx:g}" y2="{y + h:g}"'
                + _sty(stroke=WHITE, stroke_width="1.1")
                + "/>"
            )
        out.append(_txt(cx + 12, y + 14, label, 11, False, False, SOFT, 1))
        out.append(
            _txt(cx + 12, y + h - 8, value, size, True, False, WHITE, 0.5 if size >= 18 else 0)
        )
        cx += cw
    return out


# README blueprint 1's outer frame (the maintainer's reference): two rules and
# short corner marks.
ARCH1_FRAME = [
    '<rect x="12" y="12" width="1575" height="960" fill="none" stroke="#FFFFFF" stroke-width="2"/>',
    '<rect x="18" y="18" width="1563" height="948" fill="none" stroke="#FFFFFF" '
    'stroke-width="0.8" stroke-opacity="0.7"/>',
    '<g stroke="#FFFFFF" stroke-width="1.2" opacity="0.8">'
    '<line x1="12" y1="36" x2="24" y2="36"/><line x1="36" y1="12" x2="36" y2="24"/>'
    '<line x1="1587" y1="36" x2="1575" y2="36"/><line x1="1563" y1="12" x2="1563" y2="24"/>'
    '<line x1="12" y1="948" x2="24" y2="948"/><line x1="36" y1="972" x2="36" y2="960"/>'
    '<line x1="1587" y1="948" x2="1575" y2="948"/><line x1="1563" y1="972" x2="1563" y2="960"/>'
    "</g>",
]


# The current release, in every roadmap, ladder and history (STYLE.md).
CURRENT_BADGE = {
    "fill": P.BOX["orange"],
    "fill_opacity": "1",
    "stroke": P.RAMP["orange"][500],
    "stroke_width": "1.5",
}


def current_cell(svg: str, x: float, y: float, w: float, h: float) -> str:
    svg = restyle_rect(svg, x, y, fill=STEP2, fill_opacity="1", stroke=WHITE, stroke_width="2")
    return ink_texts(svg, (x, y, w, h), WHITE)


def arch2(svg: str) -> str:
    """README blueprint 2, matched to blueprint 1 (maintainer, 2026-12-20)."""
    # The frame: blueprint 1's, in place of the ruler-tick strips and rules.
    svg = re.sub(r'\s*<rect\b[^>]*fill="url\(#ticks-[^"]*\)"[^>]*/>', "", svg)
    svg = re.sub(r'\s*<rect\b[^>]*class="frame-(?:outer|inner)"[^>]*/>', "", svg)
    svg = re.sub(r'\s*<line\b[^>]*class="frame-inner"[^>]*/>', "", svg)
    svg = svg.replace(
        '<rect x="28" y="28" width="1543" height="928" fill="url(#grid-major)"/>',
        '<rect width="1599" height="984" fill="url(#grid-major)"/>\n  ' + "\n  ".join(ARCH1_FRAME),
        1,
    )
    # The header: blueprint 1's strip (small-caps labels over bold values).
    svg, _ = clear_area(svg, (28, 28, 1543, 44))
    strip = strip_block(
        28,
        28,
        1543,
        44,
        [
            ("PROJECT", PROJECT, 300, 20),
            ("VERSION", VERSION, 330, 18),
            ("DESCRIPTION", "Cycle-accurate NES emulation in Rust.", 380, 15),
            ("STATUS", "Current release", 200, 15),
            ("LICENSE", LICENSE, 170, 15),
            ("DATE", DATE, 163, 15),
        ],
    )
    svg = svg.replace(
        "</svg>", '  <g id="title-strip-ref">\n    ' + "\n    ".join(strip) + "\n  </g>\n</svg>", 1
    )

    # The memory maps: rows tinted by subject, as blueprint 1's stacked cells.
    def row(y0: float, y1: float, subj: str | None) -> str:
        fill = STEP3 if subj is None else P.BOX[P.SUBJECT[subj]]
        stroke = WHITE if subj is None else P.box_border(P.SUBJECT[subj])
        # A path, not a rect: the row is a band behind a table row, not a box
        # whose first text would read as a title (check_title_case.py).
        return (
            f'<path d="M 1191 {y0:g} h 358 v {y1 - y0:g} h -358 z"'
            + _sty(fill=fill, fill_opacity="1", stroke=stroke, stroke_width="1")
            + "/>"
        )

    cpu = [
        (130, 154, None),
        (154, 178, "ppu"),
        (178, 202, "apu"),
        (202, 226, None),
        (226, 262, "cartridge"),
    ]
    ppu = [(287, 309, "cartridge"), (309, 331, "ppu"), (331, 353, "ppu")]
    svg = insert_after_rect(svg, 1190, 130, [row(*r) for r in cpu])
    svg = insert_after_rect(svg, 1190, 287, [row(*r) for r in ppu])
    svg = ink_texts(svg, (1190, 130, 360, 132))
    svg = ink_texts(svg, (1190, 287, 360, 66))
    # The roadmap's codenames: quoted and bold, as blueprint 1 writes them.
    svg = re.sub(
        r'(<text x="\d+" y="877" text-anchor="middle" class="body(?:-bold)?")([^>]*)>([A-Z][A-Za-z-]+)</text>',
        r'\1\2><tspan style="font-weight:700">"\3"</tspan></text>',
        svg,
    )
    # The current release, as blueprint 1 draws it (maintainer, 2026-12-20):
    # a step-2 cell with a 2 px WHITE border and light text, against the
    # light cells around it; the CURRENT badge in the release orange.
    svg = current_cell(svg, 1084, 844, 102, 86)
    svg = restyle_rect(svg, 1100, 824, **CURRENT_BADGE)
    svg = ink_texts(svg, (1100, 824, 70, 17))
    svg = current_cell(svg, 43, 742, 362, 36)
    o = P.RAMP["orange"]
    svg = insert_after_rect(
        svg, 43, 742, ['<rect x="43" y="742" width="4" height="36"' + _sty(fill=o[500]) + "/>"]
    )
    return svg


def shift_area(svg: str, r: tuple[float, float, float, float], dx: float, dy: float) -> str:
    """Move every rect, text, line and circle inside ``r`` by (dx, dy)."""

    def mv(m: re.Match[str]) -> str:
        t = m.group(0)
        head, rest = t.split(">", 1) if ">" in t else (t, "")
        if head.startswith("<text") or head.startswith("<rect"):
            x, y = _attr(head, "x"), _attr(head, "y")
            if x is None or y is None or not _inside(x, y, r):
                return t
            head = re.sub(r'\sx="[^"]*"', f' x="{x + dx:g}"', head, count=1)
            head = re.sub(r'\sy="[^"]*"', f' y="{y + dy:g}"', head, count=1)
            return head + ">" + rest
        return t

    return ELEM_RE.sub(mv, svg)


def release_lines(svg: str) -> str:
    """The release-line legend: one hue per line, moved clear of the title block."""
    swatch = {1106: "blue", 1186: "green", 1266: "red", 1346: "maroon"}
    for x, hue in swatch.items():
        svg = restyle_rect(
            svg,
            x,
            64,
            fill=P.BOX[hue],
            fill_opacity="1",
            stroke=P.box_border(hue),
            stroke_width="1.5",
        )
    o = P.RAMP["orange"]
    # The "current" swatch and the current release: blueprint 1's current cell.
    svg = restyle_rect(svg, 1448, 64, fill=STEP2, fill_opacity="1", stroke=WHITE, stroke_width="2")
    svg = current_cell(svg, 796, 490, 336, 148)
    return svg.replace(
        'fill="#E3CF9B" font-weight="bold">Current<', f'fill="{o[300]}" font-weight="bold">Current<'
    )


def ppu(svg: str) -> str:
    return svg.replace(
        ">2C02 PPU: registers, address space and frame timing<",
        ">2C02 PPU: Registers, Address Space and Frame Timing<",
    )


def rollback(svg: str) -> str:
    """Green was the APU's: confirmed frames go WHITE, spectate arrows gold (4.1)."""
    gold = P.RAMP["gold"][500]
    mint = "#9ECDB3"

    def confirmed(m: re.Match[str]) -> str:
        return m.group(0).replace(mint, WHITE)

    # The confirmed-frame bracket and cells (x 82-390): structure, WHITE.
    svg = re.sub(r'<path d="M 82 270 [^>]*>', confirmed, svg)
    svg = re.sub(r'<rect x="(?:82|160|238|316)"\s+y="276"[^>]*>', confirmed, svg)
    svg = svg.replace(f".mint {{ fill: {mint}; }}", f".mint {{ fill: {WHITE}; }}")
    svg = svg.replace(
        f'<tspan font-weight="700" fill="{mint}">', f'<tspan font-weight="700" fill="{WHITE}">'
    )
    # What is left of the mint is the relay and spectate path: the service's gold.
    return svg.replace(mint, gold)


# --- v3.8.1 (S5.9, S5.10): the ART-DIRECTION rows the v3.8.0 pass left ----------


def architecture(svg: str) -> str:
    """EmuHandle: one step-2 box with a solid WHITE 1.2 border; the inner rule
    (an inset rect leaving a white ring) goes (ART-DIRECTION line 970)."""
    svg = restyle_rect(svg, 64, 520, fill=STEP2, fill_opacity="1", stroke=WHITE, stroke_width="1.2")
    return restyle_rect(svg, 70, 526, fill="none", stroke="none")


def datapaths(svg: str) -> str:
    """A refused box is never filled: vermilion 6 3 dash on the ground (line 1007)."""
    for x, y in ((976, 275), (1194, 436), (664, 588)):
        svg = restyle_rect(
            svg,
            x,
            y,
            stroke=P.RAMP["vermilion"][500],
            fill="none",
            stroke_dasharray="6 3",
        )
    return svg


def performance(svg: str) -> str:
    """ "std inlined" has no subject: a gray-300 bar with a gray-500 edge (line 1152)."""
    return restyle_rect(
        svg,
        1070,
        384,
        fill=P.RAMP["gray"][300],
        fill_opacity="1",
        stroke=P.RAMP["gray"][500],
        stroke_width="1.5",
    )


def frontend(svg: str) -> str:
    """The release comparison (STYLE "Plots"): v3.7.6 orange-200, v3.8.0
    orange-500, each with an INK edge (line 1171)."""
    for y, fill in ((776, P.RAMP["orange"][200]), (802, P.RAMP["orange"][500])):
        svg = restyle_rect(
            svg, 1152, y, fill=fill, fill_opacity="1", stroke=INK, stroke_width="0.6"
        )
    return svg


def ghost(svg: str) -> str:
    """Ghost racing is a frontend feature: both cost bars purple-200; the frame
    budget an unfilled WHITE 5 4 outline (lines 1207-1208)."""
    for y in (708, 754):
        svg = restyle_rect(
            svg,
            1236,
            y,
            fill=P.RAMP["purple"][200],
            fill_opacity="1",
            stroke=P.RAMP["purple"][500],
            stroke_width="1.2",
        )
    return restyle_rect(
        svg, 1236, 800, fill="none", stroke=WHITE, stroke_width="1.2", stroke_dasharray="5 4"
    )


def cosim(svg: str) -> str:
    """The two oracle-side boxes are boxes in a panel: step 2, WHITE border and
    text (line 1187), like the RTL-side boxes below them."""
    for y in (208, 308):
        svg = restyle_rect(
            svg, 64, y, fill=STEP2, fill_opacity="1", stroke=WHITE, stroke_width="1.1"
        )
        svg = ink_texts(svg, (64, y, 466, 62), WHITE)
    return svg


def tool_paths(svg: str) -> str:
    """Lock and isolation: one WHITE 5 4 dash (STYLE "Lines"); the legend rebuilt
    from the fills the drawing uses (lines 1317-1318)."""
    for pat in (
        r'<line x1="1112" y1="194" x2="1022" y2="194"[^>]*>',
        r'<rect x="1112" y="138" width="236" height="112"[^>]*>',
        r'<rect x="36" y="780" width="570" height="92"[^>]*>',
        r'<line x1="796" y1="850" x2="814" y2="850"[^>]*>',
    ):
        m = re.search(pat, svg)
        if m is None:
            raise SystemExit(f"tool-paths: no {pat!r}")
        tag = re.sub(r'\sstroke-dasharray="[^"]*"', "", m.group(0))
        tag = re.sub(r'\sstroke="[^"]*"', "", tag)
        style = re.search(r'\sstyle="([^"]*)"', tag)
        extra = "stroke:#FFFFFF;stroke-dasharray:5 4"
        if style:
            kept = [
                d.strip()
                for d in style.group(1).split(";")
                if d.strip() and not d.strip().startswith(("stroke:", "stroke-dasharray"))
            ]
            tag = tag.replace(style.group(0), f' style="{";".join([*kept, extra])}"')
        else:
            end = -2 if tag.endswith("/>") else -1
            tag = tag[:end].rstrip() + f' style="{extra}"' + tag[end:]
        svg = svg[: m.start()] + tag + svg[m.end() :]
    # Legend swatches: a process, client or engine is a step-2 box with a WHITE
    # border; a thread, channel or session a step-3 leaf. "Owned NES" had a
    # swatch of its own that matched nothing drawn: the engines that own one are
    # step-2 boxes, so it goes, and the lock entry takes its row.
    svg = restyle_rect(
        svg, 638, 818, fill=STEP2, fill_opacity="1", stroke=WHITE, stroke_width="1.5"
    )
    svg = restyle_rect(svg, 638, 844, fill=STEP3, fill_opacity="1", stroke=WHITE, stroke_width="1")
    # Each of these must hit exactly once: a changed original stops the build
    # here instead of leaving the legend half rebuilt.
    for pat, new in (
        (r'\s*<rect x="796" y="818" width="18" height="12"[^>]*>', ""),
        (r'\s*<text x="824" y="829"[^>]*>Owned NES</text>', ""),
        (r'<line x1="796" y1="850" x2="814" y2="850"', '<line x1="796" y1="824" x2="814" y2="824"'),
        (
            r'<text x="824" y="855" font-size="13" fill="#FFFFFF">Lock / Isolation</text>',
            '<text x="824" y="829" font-size="13" fill="#FFFFFF">Lock / Isolation</text>',
        ),
    ):
        svg, n = re.subn(pat, new, svg)
        if n != 1:
            raise SystemExit(f"tool-paths: {pat!r} matched {n} times, expected 1")
    return svg


EXTRA = {
    "RustyNES_Arch-Blueprint_2-v2.svg": arch2,
    "release-lines-blueprint.svg": release_lines,
    "ppu-blueprint.svg": ppu,
    "rollback-spectate.svg": rollback,
    "architecture-blueprint.svg": architecture,
    "datapaths-blueprint.svg": datapaths,
    "performance-blueprint.svg": performance,
    "frontend-blueprint.svg": frontend,
    "ghost-blueprint.svg": ghost,
    "cosim-blueprint.svg": cosim,
    "tool-paths-blueprint.svg": tool_paths,
}


def bold_checks(svg: str) -> str:
    """A checked box: a green 500 square with a bold WHITE check (STYLE.md).

    The drawings' thin light checks on light boxes could not be read at
    README width (maintainer, 2026-12-20). The box grows from 9 to 11 px
    about its centre; an unchecked box is left as drawn.
    """
    g = P.RAMP["green"]
    rx = re.compile(r'<rect\b[^>]*class="chk-box"[^>]*/>(\s*)<path\b[^>]*class="chk-mark"[^>]*/>')

    def fix(m: re.Match[str]) -> str:
        head = m.group(0)
        x, y = _attr(head, "x"), _attr(head, "y")
        w = _attr(head, "width") or 9.0
        if x is None or y is None:
            return head
        cx, cy = x + w / 2, y + w / 2
        bx, by = cx - 5.5, cy - 5.5
        box = (
            f'<rect x="{bx:g}" y="{by:g}" width="11" height="11" rx="1.5"'
            + _sty(fill=g[500], fill_opacity="1", stroke=g[300], stroke_width="1")
            + "/>"
        )
        tick = (
            f'<path d="M {bx + 2.6:g} {by + 5.9:g} L {bx + 4.7:g} {by + 8.1:g} L {bx + 8.6:g} {by + 3.1:g}"'
            + _sty(
                fill="none",
                stroke=WHITE,
                stroke_width="2.2",
                stroke_linecap="round",
                stroke_linejoin="round",
            )
            + "/>"
        )
        return box + m.group(1) + tick

    return rx.sub(fix, svg)


# Title Case for headers the recolor pass cannot tell from body text
# (UPPERCASE panel headers, a parenthetical after a title), per figure.
TEXT_FIX: dict[str, list[tuple[str, str]]] = {
    "mister-blueprint.svg": [
        ("PANEL A: THE TWO BUILDS (ONE RTL TREE)", "Panel A: The Two Builds (One RTL Tree)"),
        ("PANEL B: THE CO-SIMULATION LOOP", "Panel B: The Co-Simulation Loop"),
        (
            "PANEL C: THE VERIFICATION LADDER (RUNGS, BOTTOM TO TOP)",
            "Panel C: The Verification Ladder (Rungs, Bottom to Top)",
        ),
        ("mappers + SDRAM:", "Mappers + SDRAM:"),
    ],
    "tool-paths-blueprint.svg": [
        ("1. MCP SERVER", "1. MCP Server"),
        ("2. DAP DEBUGGER", "2. DAP Debugger"),
        ("3. GDB STUB", "3. GDB Stub"),
    ],
    "performance-blueprint.svg": [
        ("Where a frame goes (v2.3.1, nestest)", "Where a Frame Goes (v2.3.1, nestest)"),
    ],
    "scheduler-blueprint.svg": [
        ("One CPU Cycle (NTSC, 12 master clocks)", "One CPU Cycle (NTSC, 12 Master Clocks)"),
    ],
}


def text_fix(svg: str, name: str) -> str:
    for old, new in TEXT_FIX.get(name, []):
        svg = svg.replace(f">{escape(old, quote=False)}<", f">{escape(new, quote=False)}<")
    return svg


def _codenames() -> set[str]:
    """Release codenames, from CHANGELOG.md's version headings."""
    log = HERE.parent.parent / "CHANGELOG.md"
    if not log.exists():
        return set()
    names = re.findall(r'^## \[[0-9.]+\][^"\n]*"([^"\n]+)"', log.read_text(), re.MULTILINE)
    generic = {"Android", "Cartridge", "Input", "Candidate", "Patch", "Link"}  # not only codenames
    return {n for n in names if re.fullmatch(r"[A-Z][A-Za-z-]+(?: II)?", n)} - generic


CODENAMES = _codenames()


def bold_codenames(svg: str) -> str:
    """A release codename is bold and in straight quotes, as README blueprint 1
    writes it (v3.8.0 then "Slipstream"); the version number keeps its weight."""
    if not CODENAMES:
        return svg
    alt = "|".join(sorted(map(re.escape, CODENAMES), key=len, reverse=True))
    q = r'(?:"|&quot;)'
    name_rx = re.compile(rf"{q}({alt}){q}")

    def text(m: re.Match[str]) -> str:
        t = m.group(0)
        head = t.split(">", 1)[0]
        if re.search(
            r'font-weight="(?:bold|700)"|font-weight:\s*(?:bold|700)|class="[^"]*bold', head
        ):
            return t  # the whole line is bold already

        def body(b: re.Match[str]) -> str:
            seg = b.group(1)
            return (
                ">"
                + name_rx.sub(
                    lambda n: f'<tspan style="font-weight:700">"{n.group(1)}"</tspan>', seg
                )
                + "<"
            )

        inner = re.sub(r">([^<>]*)<", body, t[len(head) :])
        return head + inner

    return re.sub(r"<text\b[^>]*>.*?</text>", text, svg, flags=re.DOTALL)


# --- arrowheads take their line's color ---------------------------------------

_TAG_RE = re.compile(r"<(/?)([a-zA-Z][\w:-]*)\b([^>]*?)(/?)>", re.DOTALL)
_HEX = r"#[0-9A-Fa-f]{6}|#[0-9A-Fa-f]{3}\b"


def _css_strokes(svg: str) -> dict[str, str]:
    """``.class { stroke: #hex }`` rules from the drawing's <style>."""
    out: dict[str, str] = {}
    for sel, body in re.findall(
        r"([^{}]+)\{([^}]*)\}", " ".join(re.findall(r"<style\b[^>]*>(.*?)</style>", svg, re.DOTALL))
    ):
        m = re.search(rf"(?<![-\w])stroke\s*:\s*({_HEX})", body)
        if not m:
            continue
        for part in sel.split(","):
            c = re.fullmatch(r"\s*\.([\w-]+)\s*", part)
            if c:
                out[c.group(1)] = m.group(1).upper()
    return out


def _own_stroke(attrs: str, css: dict[str, str]) -> str | None:
    m = re.search(rf'style="[^"]*?(?<![-\w])stroke\s*:\s*({_HEX})', attrs)
    if m:
        return m.group(1).upper()
    m = re.search(rf'\sstroke="({_HEX})"', attrs)
    if m:
        return m.group(1).upper()
    for cls in re.findall(r'class="([^"]*)"', attrs):
        for c in cls.split():
            if c in css:
                return css[c]
    return None


def marker_uses(svg: str) -> list[tuple[int, int, str, str | None]]:
    """Every marker reference: (start, end) of its tag, the marker id and the
    line's effective stroke (its own, a class rule's or an ancestor group's)."""
    css = _css_strokes(svg)
    stack: list[str | None] = []
    uses = []
    for m in _TAG_RE.finditer(svg):
        closing, name, attrs, selfclose = m.groups()
        if closing:
            if stack:
                stack.pop()
            continue
        stroke = _own_stroke(attrs, css) or (stack[-1] if stack else None)
        for ref in re.findall(r"marker-(?:end|start|mid)\s*[:=]\s*\"?url\(#([^)]+)\)", attrs):
            uses.append((m.start(), m.end(), ref, stroke))
        if not selfclose and name not in ("marker",):
            stack.append(stroke)
        elif not selfclose:
            stack.append(None)
    return uses


def marker_fill(svg: str, mid: str) -> str | None:
    m = re.search(rf'<marker\b[^>]*\sid="{re.escape(mid)}"[^>]*>(.*?)</marker>', svg, re.DOTALL)
    if not m:
        return None
    f = re.search(rf'fill[=:]\s*"?({_HEX})', m.group(1))
    s = re.search(rf'stroke[=:]\s*"?({_HEX})', m.group(1))
    hit = f or s
    return hit.group(1).upper() if hit is not None else None


def match_markers(svg: str) -> tuple[str, int]:
    """Give each line an arrowhead in its own stroke color (STYLE.md): one
    marker per (marker, color), cloned from the drawn marker."""
    made: dict[tuple[str, str], str] = {}
    edits: list[tuple[int, int, str, str]] = []
    for start, end, ref, stroke in marker_uses(svg):
        if stroke is None or (marker_fill(svg, ref) or "") == stroke:
            continue
        base = ref.split("--")[0]
        new_id = f"{base}--{stroke[1:]}"
        made[(base, stroke)] = new_id
        edits.append((start, end, f"url(#{ref})", f"url(#{new_id})"))
    tags: dict[tuple[int, int], str] = {}
    for start, end, old, new in edits:  # a line may carry a start and an end marker
        tags[(start, end)] = tags.get((start, end), svg[start:end]).replace(old, new)
    for (start, end), tag in sorted(tags.items(), reverse=True):
        svg = svg[:start] + tag + svg[end:]
    for (base, color), new_id in made.items():
        m = re.search(rf'<marker\b[^>]*\sid="{re.escape(base)}"[^>]*>.*?</marker>', svg, re.DOTALL)
        if m is None or f'id="{new_id}"' in svg:
            continue
        clone = m.group(0).replace(f'id="{base}"', f'id="{new_id}"', 1)
        head, rest = clone.split(">", 1)

        def recolor(t: re.Match[str], color: str = color) -> str:
            g = t.group(0)
            if not re.search(rf"(?:fill|stroke)[=:]\s*\"?(?:{_HEX})", g) and 'fill="none"' not in g:
                end = -2 if g.endswith("/>") else -1
                return g[:end].rstrip() + f' fill="{color}"' + g[end:]
            g = re.sub(rf'(fill[=:]\s*"?)({_HEX})', lambda a, c=color: a.group(1) + c, g)
            return re.sub(rf'(stroke[=:]\s*"?)({_HEX})', lambda a, c=color: a.group(1) + c, g)

        rest = re.sub(r"<(?:path|polygon|polyline|circle|rect|line)\b[^>]*>", recolor, rest)
        svg = svg[: m.end()] + "\n    " + head + ">" + rest + svg[m.end() :]
    return svg, len(edits)


def apply(path: Path) -> list[str]:
    svg = path.read_text()
    log: list[str] = []
    svg = normalize_ground(svg)
    svg = normalize_grid(svg)
    svg = drop_registration_marks(svg)
    svg = bold_checks(svg)
    svg = text_fix(svg, path.name)
    # The concept drawings' Inter becomes the blueprints' condensed stack (2.1).
    svg = svg.replace('font-family="Inter, Helvetica, Arial, sans-serif"', f'font-family="{COND}"')
    fig = FIGURES.get(path.name)
    if fig is None:
        svg = bold_codenames(svg)
        svg, n = match_markers(svg)
        path.write_text(svg)
        return [f"{path}: chrome only (no title-block entry); {n} arrowheads recolored"]
    if fig.get("drop_text"):
        svg = drop_texts(svg, fig["drop_text"])
    for r in fig.get("clear", []):
        svg, n = clear_area(svg, r)
        log.append(f"  cleared {n} elements in {r}")
    if path.name in EXTRA:
        svg = EXTRA[path.name](svg)
        log.append("  figure-specific fixes applied")
    tb = fig.get("tb")
    block: list[str] = []
    if tb and tb[0] == "replace":
        r = find_box_with_text(svg, tb[1])
        if len(tb) > 2:  # grow the block upward into free space
            r = (r[0], r[1] - tb[2], r[2], r[3] + tb[2])
        svg, n = clear_area(svg, r)
        log.append(f"  replaced the old title block {r} ({n} elements)")
        # Inside the frame: 8 px clear of a frame at 20 px on the right and
        # bottom (2.3 asks 16; the agy drawings leave no more room there).
        vb = re.search(rf'viewBox="0 0 {NUM} {NUM}"', svg)
        if vb:
            W, H = float(vb.group(1)), float(vb.group(2))
            r = (r[0], r[1], min(r[2], W - 28 - r[0]), min(r[3], H - 28 - r[1]))
        block = full_block(r[0], r[1], r[2], r[3], fig)
    elif tb and tb[0] == "at":
        r = tb[1:5]
        svg, n = clear_area(svg, r)
        block = full_block(r[0], r[1], r[2], r[3], fig)
    elif tb and tb[0] == "band":
        bx, by, bw, bh = tb[1:5]
        h = min(56.0, bh - 8)
        block, x = compact_block(bx + bw - 8, by + (bh - h) / 2, h, fig)
        log.append(f"  compact title block at x={x:.0f} in the band")
        km, kx0, kx1 = _key_extent(svg)
        if km and kx1 > x - 12:
            dx = (x - 16) - kx1
            # "key_y": the key's new top, where its old row would run into the
            # title (it then sits on the subtitle's line instead).
            ky = re.search(r'<rect x="[\d.]+" y="([\d.]+)"', km.group(0))
            dy = fig["key_y"] - float(ky.group(1)) if ("key_y" in fig and ky) else 0.0
            # Move the key by rewriting its coordinates (recolor_blueprint.py
            # refuses transforms, so the drawing stays re-runnable).
            moved = re.sub(
                r'(\s)(x|y)="(-?[\d.]+)"',
                lambda a: (
                    f'{a.group(1)}{a.group(2)}="{float(a.group(3)) + (dx if a.group(2) == "x" else dy):.1f}"'
                ),
                km.group(0),
            )
            svg = svg[: km.start()] + moved + svg[km.end() :]
            log.append(f"  color key moved {dx:.0f} px left (now from x={kx0 + dx:.0f})")
    svg = bold_codenames(svg)
    svg, n = match_markers(svg)
    if n:
        log.append(f"  {n} arrowheads recolored to their line's stroke")
    if block:
        g = (
            f'  <g id="title-block-ref" font-family="{COND}">\n    '
            + "\n    ".join(block)
            + "\n  </g>\n"
        )
        svg = svg.replace("</svg>", g + "</svg>", 1)
    path.write_text(svg)
    return [f"{path}: title block {fig['no']}", *log]


def main(argv: list[str]) -> int:
    for a in argv:
        for line in apply(Path(a)):
            print(line)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
