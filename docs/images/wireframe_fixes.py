#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the objects in the frontend wireframes as the art direction asks.

Usage: python3 wireframe_fixes.py docs/images/frontend/src/<name>-layout.svg [...]

Runs after ``recolor_blueprint.py`` on the six UI wireframes in
``frontend/src/`` and rewrites the file in place. It changes drawing, never
wording: every text keeps its words, its class and its font size, and a text
that moves keeps its content. Running it twice gives the same file.

What it draws (docs/images/STYLE.md, "Wireframes"; ART-DIRECTION.md 2.7 and
4.2 of 2026-12-20):

- **The NES pad** at its real proportion (2.32 : 1): a gray-200 body with a
  gray-500 edge, a gray-900 faceplate, a d-pad drawn as one plus, three
  gray-500 stripes above a gray-300 well holding the Select and Start pills
  (gray-700), and B and A as red-500 circles, level, each on a gray-200
  rounded-square well, their letters below in WHITE on the faceplate. An
  app's own MENU pill stays where the facts put it.
- **The Power Pad** (side B) on the web page: the gray mat, a black stripe
  behind each row and twelve numbered circles, columns 1-2 blue and 3-4 red
  with black offset shadows. Those two hues are the mat's own and appear
  only there.
- **The window controls** of a desktop window: three 12 px circles in the
  macOS red, yellow and green with their rims.
- **The game picture** as a dark INK screen at the picture's shape (16 : 15,
  or 8 : 7 where the app crops the overscan, 4 : 3 on the MiSTer's TV), with
  the rest of its area in the surrounding blue: every wireframe draws the
  picture the same way.
- Small corrections: UI tabs and headers carry no subject color (WHITE text,
  the selected tab in the frontend purple), Netplay headers are neutral with
  gold leaves, a dash means only "refused" or "optional", and the MiSTer
  Define Buttons panel matches the panels beside it.

Colors only: no logos, lettering or trade dress of any product.
"""

from __future__ import annotations

import importlib.util
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("palette", HERE / "palette.py")
assert spec is not None and spec.loader is not None
P = importlib.util.module_from_spec(spec)
spec.loader.exec_module(P)

R = P.RAMP
INK = P.INK
WHITE = P.WHITE
SOFT = P.LIGHT_SOFT
STEP1, STEP2 = P.BLUE_RAMP[1], P.BLUE_RAMP[2]
GRAY200, GRAY300, GRAY500 = R["gray"][200], R["gray"][300], R["gray"][500]
GRAY700, GRAY900 = R["gray"][700], R["gray"][900]
RED500 = R["red"][500]
PURPLE_BOX, PURPLE500, PURPLE900 = P.BOX["purple"], R["purple"][500], R["purple"][900]
GOLD_BOX, GOLD500 = P.BOX["gold"], R["gold"][500]

# The Power Pad's mat and circle colors: the real mat's, used only here.
MAT, MAT_BLUE, MAT_RED, BLACK = "#A9A9A7", "#2192C6", "#CF302C", "#24242B"
# macOS window controls: fill and rim (close, minimize, zoom).
WINDOW_DOTS = (("#FF5F57", "#E0443E"), ("#FEBC2E", "#DEA123"), ("#28C840", "#1AAB29"))

TEXT_RE = re.compile(r"<text\b[^>]*>(?:(?!</text>).)*</text>", re.DOTALL)


def _f(v: float) -> str:
    return f"{v:.1f}".rstrip("0").rstrip(".")


def _set_attr(tag: str, name: str, value: str) -> str:
    """Set (or add) an attribute on a start tag."""
    m = re.search(rf'\s{name}="[^"]*"', tag)
    if m:
        return tag[: m.start()] + f' {name}="{value}"' + tag[m.end() :]
    return re.sub(r"\s*(/?)>", rf' {name}="{value}"\1>', tag, count=1)


def _set_style(tag: str, props: dict[str, str]) -> str:
    m = re.search(r'\sstyle="([^"]*)"', tag)
    items = [p.strip() for p in m.group(1).split(";") if p.strip()] if m else []
    keep = [p for p in items if p.split(":")[0].strip() not in props]
    new = ";".join(keep + [f"{k}:{v}" for k, v in props.items()])
    if m:
        return tag[: m.start(1)] + new + tag[m.end(1) :]
    return _set_attr(tag, "style", new)


def _text(block: str, content: str) -> str:
    """The first <text> element in ``block`` whose content is ``content``."""
    for m in TEXT_RE.finditer(block):
        inner = re.sub(r"<[^>]+>", "", m.group(0))
        inner = re.sub(r"^\s+|\s+$", "", inner)
        if inner == content:
            return m.group(0)
    raise ValueError(f"no text {content!r} in the block")


def _place(text: str, x: float, y: float, fill: str, anchor: str = "middle") -> str:
    """Move a text element and recolor it; its class, size and words stay."""
    start = re.match(r"<text\b[^>]*>", text)
    assert start is not None
    tag = start.group(0)
    tag = _set_attr(tag, "x", _f(x))
    tag = _set_attr(tag, "y", _f(y))
    tag = _set_attr(tag, "text-anchor", anchor)
    tag = re.sub(r'\sdominant-baseline="[^"]*"', "", tag)
    tag = _set_style(tag, {"fill": fill})
    return tag + text[start.end() :]


def _cut(svg: str, start: str, end: str) -> tuple[str, str, str]:
    """Split ``svg`` around the span from ``start`` to the end of ``end``."""
    i = svg.find(start)
    if i < 0:
        raise ValueError(f"start marker not found: {start!r}")
    j = svg.find(end, i)
    if j < 0:
        raise ValueError(f"end marker not found: {end!r}")
    j += len(end)
    return svg[:i], svg[i:j], svg[j:]


# --------------------------------------------------------------------------
# The NES pad
# --------------------------------------------------------------------------


def nes_pad(
    block: str,
    x: float,
    y: float,
    w: float,
    h: float,
    indent: str,
    keep: tuple[str, ...] = (),
    menu_red: bool = False,
) -> str:
    """Redraw a pad from the texts of the old drawing in ``block``.

    ``keep`` lists elements of the old block (the MENU pill) that stay
    where they are, drawn over the new pad.
    """
    k = h / 106.0
    fx, fy, fw, fh = x + 6 * k, y + 22 * k, w - 12 * k, h - 28 * k
    face_cy = fy + fh / 2
    out = [f"{indent}<!-- NES pad, 2.32 : 1 (docs/images/STYLE.md, Wireframes) -->"]
    out.append(f'{indent}<g class="nes-pad">')
    i2 = indent + "  "
    out.append(
        f'{i2}<rect x="{_f(x)}" y="{_f(y)}" width="{_f(w)}" height="{_f(h)}" rx="{_f(6 * k)}" '
        f'fill="{GRAY200}" stroke="{GRAY500}" stroke-width="1.2"/>'
    )
    out.append(
        f'{i2}<rect x="{_f(fx)}" y="{_f(fy)}" width="{_f(fw)}" height="{_f(fh)}" rx="{_f(3 * k)}" '
        f'fill="{GRAY900}"/>'
    )
    # D-pad: one plus, on the left of the faceplate.
    a = 16 * k
    cx, cy = fx + 6 * k + 1.5 * a, face_cy
    d = (
        f"M {_f(cx - a / 2)} {_f(cy - 1.5 * a)} H {_f(cx + a / 2)} V {_f(cy - a / 2)} "
        f"H {_f(cx + 1.5 * a)} V {_f(cy + a / 2)} H {_f(cx + a / 2)} V {_f(cy + 1.5 * a)} "
        f"H {_f(cx - a / 2)} V {_f(cy + a / 2)} H {_f(cx - 1.5 * a)} V {_f(cy - a / 2)} "
        f"H {_f(cx - a / 2)} Z"
    )
    out.append(f'{i2}<path d="{d}" fill="{BLACK}" stroke="{GRAY700}" stroke-width="1"/>')
    for glyph, gx, gy in (
        ("▲", cx, cy - a),
        ("◀", cx - a, cy),
        ("▶", cx + a, cy),
        ("▼", cx, cy + a),
    ):
        try:
            t = _text(block, glyph)
        except ValueError:
            continue
        out.append(i2 + _place(t, gx, gy + 4.5, WHITE))
    # B and A: red circles on gray wells, level; their letters below.
    dia = 0.26 * h
    side = 1.3 * dia
    gap = 6 * k
    c2 = fx + fw - 6 * k - side / 2
    c1 = c2 - side - gap
    wy = face_cy - 5 * k
    for letter, bx in (("B", c1), ("A", c2)):
        out.append(
            f'{i2}<rect x="{_f(bx - side / 2)}" y="{_f(wy - side / 2)}" width="{_f(side)}" '
            f'height="{_f(side)}" rx="4" fill="{GRAY200}"/>'
        )
        out.append(
            f'{i2}<circle cx="{_f(bx)}" cy="{_f(wy)}" r="{_f(dia / 2)}" fill="{RED500}" '
            f'stroke="{R["red"][700]}" stroke-width="0.8"/>'
        )
        t = _text(block, letter)
        out.append(i2 + _place(t, bx, wy + side / 2 + 13 * k, WHITE))
    # The middle: three stripes above the Select/Start well.
    mx0 = cx + 1.5 * a + 5 * k
    mx1 = c1 - side / 2 - 5 * k
    for n in range(3):
        sy = fy + (5 + 5 * n) * k
        out.append(
            f'{i2}<rect x="{_f(mx0)}" y="{_f(sy)}" width="{_f(mx1 - mx0)}" height="{_f(2.5 * k)}" '
            f'fill="{GRAY500}"/>'
        )
    wy0 = fy + 22 * k
    wh = fh - 28 * k
    out.append(
        f'{i2}<rect x="{_f(mx0)}" y="{_f(wy0)}" width="{_f(mx1 - mx0)}" height="{_f(wh)}" '
        f'rx="{_f(3 * k)}" fill="{GRAY300}"/>'
    )
    mw = mx1 - mx0
    pw = min(34 * k, mw / 2 - 8 * k)
    ph = 10 * k
    py = wy0 + wh - 7 * k - ph
    # Each label sits over its pill: Select from the well's left edge,
    # Start to its right edge, so the two words never meet.
    for name, px, lx, anchor in (
        (("SELECT", "Select"), mx0 + 0.27 * mw, mx0 + 3 * k, "start"),
        (("START", "Start"), mx0 + 0.73 * mw, mx1 - 3 * k, "end"),
    ):
        out.append(
            f'{i2}<rect x="{_f(px - pw / 2)}" y="{_f(py)}" width="{_f(pw)}" height="{_f(ph)}" '
            f'rx="{_f(ph / 2)}" fill="{GRAY700}"/>'
        )
        for word in name:
            try:
                t = _text(block, word)
            except ValueError:
                continue
            out.append(i2 + _place(t, lx, py - 5 * k, INK, anchor))
            break
    # The project's name (a label in the wireframe, not a mark) on the top band.
    try:
        t = _text(block, "RustyNES")
        out.append(i2 + _place(t, x + w * 0.42, y + 16 * k, INK))
    except ValueError:
        pass
    for el in keep:
        if menu_red and "<rect" in el:
            el = _set_style(el, {"fill": RED500, "fill-opacity": "1", "stroke": R["red"][700]})
        start = re.match(r"<text\b[^>]*>", el)
        if start is not None:
            el = _set_style(start.group(0), {"fill": WHITE}) + el[start.end() :]
        out.append(i2 + el.strip())
    out.append(f"{indent}</g>")
    return "\n".join(out) + "\n"


def _menu(block: str) -> tuple[str, ...]:
    """The MENU pill (its rect and its text) in a pad block."""
    t = _text(block, "M E N U")
    i = block.find(t)
    rects = list(re.finditer(r"<rect\b[^>]*/>", block[:i]))
    return (rects[-1].group(0), t)


def replace_pad(
    svg: str, start: str, end: str, geom: tuple[float, float, float, float], menu_red: bool = False
) -> str:
    if 'class="nes-pad"' in svg and start not in svg:
        return svg
    head, block, tail = _cut(svg, start, end)
    indent = re.search(r"([ \t]*)$", head).group(1)  # type: ignore[union-attr]
    keep = _menu(block) if "M E N U" in block else ()
    return (
        head.rstrip(" \t")
        + nes_pad(block, *geom, indent=indent, keep=keep, menu_red=menu_red)
        + tail.lstrip("\n")
    )


# --------------------------------------------------------------------------
# Game picture screens
# --------------------------------------------------------------------------


def screen(
    svg: str,
    area: str,
    label: str,
    sw: float,
    sh: float,
    rest: str | None,
    label_y: float | None = None,
) -> str:
    """Turn a game-picture area into an INK screen of ``sw`` x ``sh``, centred.

    ``area`` is the start of the area's <rect> tag (enough to find it);
    ``rest`` is the fill of the area around the screen (None: no fill).
    """
    if "game-screen" in svg and area not in svg:
        return svg
    i = svg.find(area)
    if i < 0:
        raise ValueError(f"picture area not found: {area!r}")
    j = svg.find("/>", i) + 2
    tag = svg[i:j]
    g: dict[str, float] = {}
    for k in ("x", "y", "width", "height"):
        m = re.search(rf'\s{k}="([\d.]+)"', tag)
        if m is None:
            raise ValueError(f"picture area {area!r} has no {k}: {tag!r}")
        g[k] = float(m.group(1))
    ax, ay, aw, ah = g["x"], g["y"], g["width"], g["height"]
    if rest is None:
        new_area = _set_style(tag, {"fill": "none", "stroke-dasharray": "none"})
    else:
        new_area = _set_style(tag, {"fill": rest, "fill-opacity": "1", "stroke-dasharray": "none"})
    new_area = new_area.replace("<rect ", '<rect data-role="game-area" ', 1)
    sx, sy = ax + (aw - sw) / 2, ay + (ah - sh) / 2
    scr = (
        f'<rect class="game-screen" x="{_f(sx)}" y="{_f(sy)}" width="{_f(sw)}" height="{_f(sh)}" '
        f'fill="{INK}" stroke="{GRAY500}" stroke-width="1"/>'
    )
    svg = svg[:i] + new_area + "\n" + " " * 4 + scr + svg[j:]
    # The label goes to the screen's centre, LIGHT_SOFT.
    k = svg.find(scr)
    m = None
    for mm in TEXT_RE.finditer(svg, k):
        if re.sub(r"<[^>]+>", "", mm.group(0)).strip() == label:
            m = mm
            break
    if m is None:
        raise ValueError(f"picture label not found after {area!r}")
    t = _place(m.group(0), sx + sw / 2, label_y if label_y else sy + sh / 2 + 5, SOFT)
    return svg[: m.start()] + t + svg[m.end() :]


# --------------------------------------------------------------------------
# Small helpers
# --------------------------------------------------------------------------


def window_dots(cx0: float, cy: float) -> str:
    parts = []
    for n, (fill, rim) in enumerate(WINDOW_DOTS):
        parts.append(
            f'<circle cx="{_f(cx0 + 20 * n)}" cy="{_f(cy)}" r="6" fill="{fill}" '
            f'stroke="{rim}" stroke-width="0.5"/>'
        )
    return "\n      ".join(parts)


def restyle_text(svg: str, content: str, props: dict[str, str], nth: int = 0) -> str:
    seen = 0
    for m in TEXT_RE.finditer(svg):
        if re.sub(r"<[^>]+>", "", m.group(0)).strip() == content:
            if seen == nth:
                start = re.match(r"<text\b[^>]*>", m.group(0))
                assert start is not None
                new = _set_style(start.group(0), props) + m.group(0)[start.end() :]
                return svg[: m.start()] + new + svg[m.end() :]
            seen += 1
    raise ValueError(f"text not found: {content!r}")


def restyle_rect(svg: str, prefix: str, props: dict[str, str]) -> str:
    i = svg.find(prefix)
    if i < 0:
        raise ValueError(f"rect not found: {prefix!r}")
    j = svg.find(">", i) + 1
    return svg[:i] + _set_style(svg[i:j], props) + svg[j:]


def purple_button(svg: str, rect: str, label: str) -> str:
    svg = restyle_rect(
        svg,
        rect,
        {"fill": PURPLE_BOX, "fill-opacity": "1", "stroke": PURPLE500, "stroke-width": "1.5"},
    )
    return restyle_text(svg, label, {"fill": PURPLE900})


# --------------------------------------------------------------------------
# Per-file fixes
# --------------------------------------------------------------------------


def fix_web(svg: str) -> str:
    # Window controls: filled, 12 px, 8 px apart.
    old = re.search(
        r'(<circle cx="54" cy="46" r="4.5"[^>]*/>\s*){1}<circle cx="70"[^>]*/>\s*<circle cx="86"[^>]*/>',
        svg,
    )
    if old:
        svg = svg[: old.start()] + window_dots(52, 46) + svg[old.end() :]
    svg = svg.replace(
        '<text x="106" y="51" font-size="14" font-weight="bold"',
        '<text x="108" y="51" font-size="14" font-weight="bold"',
    )
    # Game picture: 16 : 15, fitted to the height; the rest is the egui canvas.
    svg = screen(
        svg, '<rect x="64" y="194" width="888" height="238"', "game picture", 224, 210, STEP1
    )
    # The pad, at its real proportion.
    svg = replace_pad(
        svg,
        "<!-- Controller sub-panel -->",
        '<text x="525" y="583" font-size="14" text-anchor="middle" style="fill:#FFFFFF">A</text>',
        (64, 534, 246, 106),
    )
    # The Power Pad, side B.
    if 'class="power-pad"' not in svg:
        head, block, tail = _cut(
            svg,
            "<!-- Power Pad sub-panel",
            '<text x="898" y="624" font-size="13" text-anchor="middle">12</text>',
        )
        indent = "        "
        mx, my, mw, mh = 606, 531, 160, 112
        p = [
            '<!-- Power Pad, side B (shown when "Power Pad" is ticked); the mat\'s own colors -->',
            f'{indent}<rect x="598" y="530" width="354" height="114" rx="4" fill="none" stroke="#FFFFFF" '
            'stroke-opacity="0.6" stroke-width="1" stroke-dasharray="5 4"/>',
            f'{indent}<g class="power-pad">',
            f'{indent}  <rect x="{mx}" y="{my}" width="{mw}" height="{mh}" rx="6" fill="{MAT}" '
            f'stroke="{GRAY700}" stroke-width="1.2"/>',
        ]
        pitch_x, pitch_y, d = 34, 33, 24
        ox = mx + (mw - (3 * pitch_x + d)) / 2 + d / 2
        oy = my + (mh - (2 * pitch_y + d)) / 2 + d / 2
        for row in range(3):
            ry = oy + row * pitch_y
            p.append(
                f'{indent}  <rect x="{mx + 8}" y="{_f(ry - 2)}" width="{mw - 16}" height="4" fill="{BLACK}"/>'
            )
        nums = []
        for row in range(3):
            for col in range(4):
                n = row * 4 + col + 1
                ccx, ccy = ox + col * pitch_x, oy + row * pitch_y
                fill = MAT_BLUE if col < 2 else MAT_RED
                p.append(
                    f'{indent}  <circle cx="{_f(ccx + 2)}" cy="{_f(ccy + 2)}" r="{d / 2}" fill="{BLACK}"/>'
                )
                p.append(
                    f'{indent}  <circle cx="{_f(ccx)}" cy="{_f(ccy)}" r="{d / 2}" fill="{fill}"/>'
                )
                t = _text(block, str(n))
                nums.append(_place(t, ccx, ccy + 4.5, INK))
        for t in nums:
            start = re.match(r"<text\b[^>]*>", t)
            if start is None:
                raise ValueError(f"not a text element: {t!r}")
            t = _set_attr(start.group(0), "font-weight", "bold") + t[start.end() :]
            p.append(f"{indent}  {t}")
        p.append(f"{indent}</g>")
        p.append(f"{indent}" + _place(_text(block, "Power Pad"), 782, 556, WHITE, "start"))
        svg = head + "\n".join(p) + tail
    # Netplay: a neutral header; Host and Join take the frontend accent.
    svg = purple_button(svg, '<rect x="1076" y="303" width="98"', "Host (P1)")
    svg = purple_button(svg, '<rect x="1184" y="303" width="98"', "Join (P2)")
    svg = restyle_text(svg, "Netplay (browser)", {"fill": WHITE})
    # Settings tabs: UI tabs carry no subject color.
    for prefix, label in (
        ('<rect x="1096" y="494" width="62"', "Video"),
        ('<rect x="1246" y="494" width="62"', "Audio"),
    ):
        svg = restyle_rect(svg, prefix, {"stroke": WHITE})
        svg = restyle_text(svg, label, {"fill": WHITE})
    return svg


def fix_ios(svg: str) -> str:
    svg = screen(
        svg, '<rect x="350" y="250" width="290" height="178"', "game picture", 190, 178, None
    )
    svg = screen(
        svg, '<rect x="96" y="706" width="252" height="148"', "game picture", 158, 148, None, 746
    )  # the pad overlays the lower picture: the label sits in the part left in view
    # The RetroAchievements toast: a service pill, solid.
    svg = restyle_rect(
        svg,
        '<rect x="350" y="212" width="176" height="28" rx="14"',
        {
            "fill": GOLD_BOX,
            "fill-opacity": "1",
            "stroke": GOLD500,
            "stroke-width": "1.5",
            "stroke-dasharray": "none",
        },
    )
    svg = replace_pad(
        svg,
        "<!-- MultiTouchControlPad (bottom-anchored, 123:53 aspect: 332 x 143) -->",
        '<text x="656" y="596" text-anchor="middle" class="lbl-bold" style="fill:#24242B">A</text>',
        (350, 478, 332, 143),
        menu_red=True,
    )
    svg = replace_pad(
        svg,
        "<!-- MultiTouchControlPad (bottom-anchored, 123:53 aspect: 352 x 152, overlays lower picture) -->",
        '<text x="368" y="898" text-anchor="middle" class="lbl-bold" style="fill:#24242B">A</text>',
        (46, 776, 352, 152),
        menu_red=True,
    )
    return svg


def fix_android(svg: str) -> str:
    svg = screen(
        svg, '<rect x="44" y="126" width="296" height="259"', "game picture", 296, 259, None
    )
    svg = screen(
        svg, '<rect x="706" y="126" width="256" height="224"', "game picture", 256, 224, None
    )
    svg = replace_pad(
        svg,
        "<!-- On-screen NES controller (123:53 aspect) -->",
        '<text x="304" y="547" text-anchor="middle" class="btn-a" style="fill:#FFFFFF">A</text>',
        (44, 452, 296, 128),
    )
    svg = restyle_text(svg, "Netplay (ModalBottomSheet)", {"fill": WHITE})
    return svg


def fix_desktop(svg: str) -> str:
    if "#FF5F57" not in svg:
        svg = svg.replace(
            '<text x="50" y="104" dominant-baseline="central" class="win-title">Desktop app (egui shell)</text>',
            window_dots(54, 104)
            + '\n    <text x="112" y="104" dominant-baseline="central" class="win-title">Desktop app (egui shell)</text>',
        )
    svg = screen(
        svg, '<rect x="56" y="170" width="684" height="346"', "game picture", 370, 346, STEP1
    )
    # Settings tabs: no subject color on UI tabs; the selected tab in purple.
    if 'data-role="selected-tab"' not in svg:
        svg = svg.replace(
            "    <!-- Tab strip: Video | Shaders | Audio | Input | Emulation -->",
            "    <!-- Tab strip: Video | Shaders | Audio | Input | Emulation -->\n"
            f'    <rect data-role="selected-tab" x="36" y="622" width="62" height="30" fill="{PURPLE_BOX}" '
            f'stroke="{PURPLE500}" stroke-width="1.5"/>',
        )
    svg = restyle_text(svg, "Video", {"fill": PURPLE900})
    svg = restyle_text(svg, "Audio", {"fill": WHITE})
    svg = restyle_text(svg, "Netplay", {"fill": WHITE})
    return svg


def fix_libretro(svg: str) -> str:
    return restyle_rect(
        svg,
        '<rect x="1108" y="752" width="444" height="116" class="note-box"',
        {"stroke-dasharray": "none"},
    )


def fix_mister(svg: str) -> str:
    # Screen Output: an INK screen at the TV's 4 : 3.
    svg = screen(
        svg, '<rect x="617" y="156" width="380" height="296"', "game picture", 380, 285, None
    )
    # Define Buttons: a panel like the panels beside it.
    svg = restyle_rect(
        svg,
        '<rect x="584" y="686" width="446" height="160" class="frame"',
        {"fill": STEP1, "fill-opacity": "1", "stroke": WHITE},
    )
    svg = restyle_rect(
        svg,
        '<rect x="584" y="686" width="446" height="34" class="frame-hdr"',
        {"fill": STEP2, "fill-opacity": "1", "stroke": WHITE},
    )
    svg = restyle_text(svg, "Define Buttons", {"fill": WHITE})
    svg = restyle_text(svg, "pad button names, in order", {"fill": SOFT})
    for prefix in ('<rect x="600" y="738"', '<rect x="646" y="738"'):
        svg = restyle_rect(svg, prefix, {"fill": RED500, "stroke": R["red"][700]})
    for prefix in ('<rect x="692" y="738"', '<rect x="764" y="738"'):
        svg = restyle_rect(svg, prefix, {"fill": GRAY700, "stroke": GRAY700})
    svg = restyle_text(svg, "Default mapping: A, B, Select, Start", {"fill": WHITE})
    svg = restyle_text(svg, "Unmapped: Mic, Coin, Service", {"fill": SOFT})
    # Keyboard Shortcuts and Legend: panels like the others, with neutral step-2
    # headers (v3.8.1, ART-DIRECTION 2026-12 line 1488; they were light step 3/4
    # cards, the only light panels in the drawing).
    svg = restyle_rect(
        svg,
        '<rect x="584" y="866" width="446" height="98" class="frame"',
        {"fill": STEP1, "fill-opacity": "1", "stroke": WHITE},
    )
    for prefix in (
        '<rect x="584" y="866" width="446" height="34" class="frame-hdr"',
        '<rect x="1054" y="866" width="510" height="34" class="frame-hdr"',
    ):
        svg = restyle_rect(svg, prefix, {"fill": STEP2, "fill-opacity": "1", "stroke": WHITE})
    for text in (
        "Keyboard Shortcuts",
        "Legend",
        "Alt+F1-F4 : Save state",
        "F1-F4 : Load state",
        "Backspace : Rewind",
    ):
        svg = restyle_text(svg, text, {"fill": WHITE})
    return svg


# Disabled or muted items: LIGHT_SOFT at full opacity, never a lowered opacity,
# so they read the same in every wireframe (ART-DIRECTION 2.7).
MUTED_CSS = {
    "desktop-layout.svg": (
        ".muted      { fill: #FFFFFF; fill-opacity: 0.72; }",
        f".muted      {{ fill: {SOFT}; }}",
    ),
    "ios-layout.svg": (
        ".lbl-muted { font-size: 13px; font-weight: 400; opacity: 0.85; }",
        f".lbl-muted {{ font-size: 13px; font-weight: 400; fill: {SOFT}; }}",
    ),
    "libretro-layout.svg": (
        ".muted { font-size: 13px; font-weight: 400; fill-opacity: 0.82; }",
        f".muted {{ font-size: 13px; font-weight: 400; fill: {SOFT}; }}",
    ),
}


FIXES = {
    "web-layout.svg": fix_web,
    "ios-layout.svg": fix_ios,
    "android-layout.svg": fix_android,
    "desktop-layout.svg": fix_desktop,
    "libretro-layout.svg": fix_libretro,
    "mister-layout.svg": fix_mister,
}


def main(argv: list[str]) -> int:
    for a in argv:
        path = Path(a)
        fix = FIXES.get(path.name)
        if fix is None:
            continue  # not a wireframe: nothing to do
        src = path.read_text()
        out = fix(src)
        old_new = MUTED_CSS.get(path.name)
        if old_new:
            out = out.replace(*old_new)
        if out != src:
            path.write_text(out)
            print(f"{path}: wireframe objects redrawn")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
