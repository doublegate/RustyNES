#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""The one color palette for every generated figure in the RustyNES docs.

The rules are in docs/images/STYLE.md; this module is their single source.
Every plotting script imports it (``from palette import ...`` after putting
this directory on ``sys.path``) and calls :func:`apply_matplotlib_style`.

The base colors are picked BY EYE to evoke the Super Famicom and SNES
controller buttons, the SNES console grays and the Famicom's red, maroon
and gold. They are not official values and imitate no logo, font or
shape: color only.

Run ``python3 palette.py`` to print the ramps and the WCAG contrast table
that STYLE.md records (``python3 palette.py --markdown`` prints it as
Markdown tables).
"""

from __future__ import annotations

import functools
import sys

# ---------------------------------------------------------------------------
# Base colors (step 500 of each ramp), picked by eye.
# ---------------------------------------------------------------------------
BASE = {
    "red": "#D7263D",  # Super Famicom A button
    "yellow": "#F2B21C",  # Super Famicom B button
    "blue": "#2D5FC4",  # Super Famicom X button
    "green": "#17874A",  # Super Famicom Y button
    "purple": "#4F3C93",  # SNES (North America) A/B buttons
    "lavender": "#9C8FD6",  # SNES (North America) X/Y buttons
    "maroon": "#8E1F2F",  # Famicom red/maroon trim
    "gold": "#E3B341",  # Famicom gold lettering
    "vermilion": "#F26B2D",  # refused / failed (not a console color: an alert)
    "gray": "#8E8D98",  # SNES Start/Select and console grays
    "orange": "#F5891F",  # releases: the current one (a highlight, not a subject)
}

# Neutrals.
BLUEPRINT = "#0F2F57"  # blueprint ground: the agy blueprints' own blue, kept
BLUEPRINT_PANEL = "#163D6E"  # the lightest navy panel or header fill on a blueprint
# The blueprint blue ramp: boxes that carry no subject get lighter with nesting
# depth (ground, panel, box, leaf), so the structure reads at a glance.
BLUE_RAMP = {
    0: "#0F2F57",  # the ground (BLUEPRINT), unchanged
    1: "#1A4475",  # a panel on the ground
    2: "#2B5D96",  # a box inside a panel
    3: "#BFE3F7",  # a small leaf box, a title-block or table cell: sky baby blue
    4: "#E8F5FC",  # a leaf inside a leaf, an alternate table row
}
BLUEPRINT_GRID = "#E8EEF6"  # blueprint grid lines, drawn at 7 % and 14 % opacity (kept)
PAPER = "#F8F9FB"  # light figure background (a cool white)
WHITE = "#FFFFFF"  # primary text and lines on BLUEPRINT
INK = "#24242B"  # primary text on light backgrounds
INK_SOFT = "#55545E"  # secondary text on light backgrounds
LIGHT_SOFT = "#D3D8E0"  # secondary text on BLUEPRINT (a shade of white)
GITHUB_DARK = "#262C36"  # the dark page the figures match (2026-12-21), used only for checks
GITHUB_LIGHT = "#FFFFFF"  # GitHub light page, used only for checks

# What each subject is drawn in. One fixed color per subject in every figure.
SUBJECT = {
    "cpu": "red",
    "ppu": "blue",
    "apu": "green",
    "cartridge": "yellow",  # cartridge, mapper, CHR/PRG, expansion chips on the cart
    "bus": "lavender",  # bus, master clock, scheduler, timing
    "frontend": "purple",  # frontends, hosts and platforms (desktop, web, libretro, mobile)
    "service": "gold",  # hosted service, network, netplay peers
    "mister": "maroon",  # MiSTer, FPGA, RTL
    "refused": "vermilion",  # refused, failed, error paths (always dashed + an icon)
    "neutral": "gray",  # structure, tools, secondary items
}

# Ramp steps: 50 (lightest tint) .. 900 (darkest shade).
STEPS = (50, 200, 300, 500, 700, 900)
_DARK_MIX = "#141419"  # what step 900 is mixed toward


def _rgb(h: str) -> tuple[float, float, float]:
    h = h.lstrip("#")
    return tuple(int(h[i : i + 2], 16) / 255 for i in (0, 2, 4))  # type: ignore[return-value]


def _hex(c: tuple[float, float, float]) -> str:
    return "#" + "".join(f"{round(max(0.0, min(1.0, v)) * 255):02X}" for v in c)


def _mix(a: str, b: str, t: float) -> str:
    """Mix a toward b by t (0 = a, 1 = b)."""
    ra, rb = _rgb(a), _rgb(b)
    return _hex(tuple(x + (y - x) * t for x, y in zip(ra, rb)))  # type: ignore[arg-type]


def _ramp(base: str) -> dict[int, str]:
    return {
        50: _mix(base, "#FFFFFF", 0.86),
        200: _mix(base, "#FFFFFF", 0.58),
        300: _mix(base, "#FFFFFF", 0.30),
        500: base.upper(),
        700: _shade700(base),
        900: _mix(base, _DARK_MIX, 0.74),
    }


def _shade700(base: str) -> str:
    """Step 700: darken toward black (38 % at least) until WHITE text on it,
    it as text on PAPER, and it as a title on its own 200 tint all clear 4.5:1."""
    light = _mix(base, "#FFFFFF", 0.58)  # step 200
    # Integer steps, so the search reaches exactly 1.0 (black) with no float drift.
    for step in range(38, 101):
        c = _mix(base, "#000000", step / 100)
        if contrast(WHITE, c) >= 4.7 and contrast(c, PAPER) >= 4.7 and contrast(c, light) >= 4.6:
            return c
    # Black clears WHITE and PAPER at once, so only the third can fail here: a
    # base so dark that its own 200 tint cannot carry a title. Stop, rather
    # than loop for ever on a color no mix can fix.
    raise ValueError(f"no step 700 for {base}: no shade of it clears 4.6:1 on its 200 tint")


# Text that sits on step 500 (a header bar). Light text on the dark bases,
# ink on the light ones (yellow, gold, lavender, gray, vermilion).
ON_500 = {
    name: (
        INK if name in {"yellow", "gold", "lavender", "gray", "vermilion", "orange"} else "#FFFFFF"
    )
    for name in BASE
}


def subject(name: str, step: int = 500) -> str:
    """The color of a subject (see SUBJECT) at a ramp step."""
    return RAMP[SUBJECT[name]][step]


# ---------------------------------------------------------------------------
# How the steps are used (STYLE.md, "Ramps").
#   Light figures (plots, Graphviz on PAPER; Mermaid):
#     node fill 200 (Graphviz 50), border LIGHT_LINE, text INK or the 700
#     shade; series in 500, with 300/700 for a second step of one subject.
#   Blueprints (on the BLUEPRINT blue, kept):
#     a box drawn as a subject: fill 200, border 500, title 700, body INK;
#     a small group of such boxes: fill 50, border 500, title 700;
#     a large panel: its blue kept, DARK_LINE border, BLUE_TEXT header;
#     no 700 or 900 fill on the blue (darkened hues read as brown).
# ---------------------------------------------------------------------------


def _lum(h: str) -> float:
    def ch(v: float) -> float:
        return v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4

    r, g, b = (ch(v) for v in _rgb(h))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a: str, b: str) -> float:
    """WCAG 2.x contrast ratio of two opaque colors."""
    la, lb = sorted((_lum(a), _lum(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


RAMP: dict[str, dict[int, str]] = {name: _ramp(h) for name, h in BASE.items()}
# Orange's light steps as the art direction set them (its 700 reads brown: unused).
RAMP["orange"].update({50: "#FEEEE0", 200: "#FBCDA1", 300: "#F8AC62"})

# A box drawn as a subject (a chip, a tile, a crate): one step deeper than the
# 200 tint, chosen by eye on the blueprint blue so the hues look equally strong
# (ART-DIRECTION.md 2.4, maintainer 2026-12-20). Title color, body color and
# border go with each fill.
BOX = {
    "red": "#E98592",
    "blue": "#89A5DE",
    "green": "#7DBC9A",
    "yellow": "#F6C960",
    "lavender": "#BAB1E2",
    "purple": "#A092D3",
    "gold": "#EFD495",
    "maroon": "#A3334A",
    "orange": "#F9BD82",
    "vermilion": "#FDEAE2",
    "gray": "#D0CFD4",
}
BOX_TITLE = {
    "red": RAMP["red"][900],
    "blue": RAMP["blue"][900],
    "green": RAMP["green"][900],
    "lavender": RAMP["lavender"][900],
    "purple": RAMP["purple"][900],
    "maroon": "#FFFFFF",
}
BOX_BODY = {"maroon": "#FFFFFF"}
BOX_BORDER = {"maroon": RAMP["maroon"][200]}


def box_title(n: str) -> str:
    return BOX_TITLE.get(n, "#24242B")


def box_body(n: str) -> str:
    return BOX_BODY.get(n, "#24242B")


def box_border(n: str) -> str:
    return BOX_BORDER.get(n, RAMP[n][500])


# Lines and borders. A step-500 line that does not reach 3:1 on its
# background uses the next step out: 700 on light figures, 200 on dark ones.
LIGHT_LINE = {
    n: RAMP[n][500]
    if min(contrast(RAMP[n][500], PAPER), contrast(RAMP[n][500], RAMP[n][50])) >= 3.0
    else RAMP[n][700]
    for n in BASE
}


def _first_step(n: str, need: float, steps: tuple[int, ...] = (500, 300, 200)) -> str:
    """The most saturated step of n that reaches `need` on both blueprint blues."""
    for st in steps:
        c = RAMP[n][st]
        if min(contrast(c, BLUEPRINT), contrast(c, BLUEPRINT_PANEL)) >= need:
            return c
    return RAMP[n][50]


# Lines and borders on the blueprint blue: 500, else the 300 tint, else 200.
DARK_LINE = {n: _first_step(n, 3.0) for n in BASE}
LINE_EXCEPTIONS: set[tuple[str, str]] = set()


# Colored text on the blueprint blue: the most saturated of 500, 300, 200
# that reads at 4.5:1 on both blues.
BLUE_TEXT = {n: _first_step(n, 4.5) for n in BASE}


def blue_text(step: int) -> str:
    """Text on a blue-ramp fill: WHITE on the dark steps, INK on the light ones."""
    fill = BLUE_RAMP[step]
    return WHITE if contrast(WHITE, fill) >= contrast(INK, fill) else INK


def checked_pairs() -> list[tuple[str, str, str, str, float]]:
    """Every text/background and line/background pair the style allows.

    Returns (use, foreground name, fg hex, bg hex, minimum ratio).
    """
    pairs: list[tuple[str, str, str, str, float]] = []
    for name in BASE:
        r = RAMP[name]
        # Light figures.
        pairs.append((f"light: INK on {name}-50 fill", "INK", INK, r[50], 4.5))
        pairs.append(
            (f"light: {name}-900 text on {name}-50 fill", f"{name}-900", r[900], r[50], 4.5)
        )
        pairs.append(
            (f"light: ON_500 text on {name}-500 header", "ON_500", ON_500[name], r[500], 4.5)
        )
        pairs.append((f"light: {name}-700 text on PAPER", f"{name}-700", r[700], PAPER, 4.5))
        pairs.append((f"light: {name} line on PAPER", "LIGHT_LINE", LIGHT_LINE[name], PAPER, 3.0))
        pairs.append(
            (f"light: {name} border on {name}-50 fill", "LIGHT_LINE", LIGHT_LINE[name], r[50], 3.0)
        )
        # Blueprints (on the blueprint blue): 200 text and DARK_LINE lines on
        # the ground and on the lightest navy panel; saturated 500 fills on
        # small elements carry ON_500 text; 50 and 200 fills carry INK.
        for bg_name, bg in (("BLUEPRINT", BLUEPRINT), ("BLUEPRINT_PANEL", BLUEPRINT_PANEL)):
            pairs.append((f"blue: {name}-200 text on {bg_name}", f"{name}-200", r[200], bg, 4.5))
            pairs.append(
                (f"blue: {name} BLUE_TEXT on {bg_name}", "BLUE_TEXT", BLUE_TEXT[name], bg, 4.5)
            )
            pairs.append((f"blue: {name} line on {bg_name}", "DARK_LINE", DARK_LINE[name], bg, 3.0))
        pairs.append(
            (f"blue: ON_500 text on {name}-500 small fill", "ON_500", ON_500[name], r[500], 4.5)
        )
        pairs.append((f"blue: INK on {name}-200 fill", "INK", INK, r[200], 4.5))
        pairs.append(
            (f"blue: {name}-700 title on {name}-200 fill", f"{name}-700", r[700], r[200], 4.5)
        )
        pairs.append(
            (f"blue: {name}-700 title on {name}-50 group fill", f"{name}-700", r[700], r[50], 4.5)
        )
    for n, fill in BOX.items():
        pairs.append((f"box: {n} title on its box fill", "title", box_title(n), fill, 4.5))
        pairs.append((f"box: {n} body text on its box fill", "body", box_body(n), fill, 4.5))
    for step, fill in BLUE_RAMP.items():
        t = blue_text(step)
        name = "WHITE" if t == WHITE else "INK"
        pairs.append((f"blue ramp: {name} on step {step}", name, t, fill, 4.5))
        # On the light steps every text is INK (INK_SOFT is 4.2:1 on step 3).
        soft = LIGHT_SOFT if t == WHITE else INK
        pairs.append((f"blue ramp: secondary text on step {step}", "soft", soft, fill, 4.5))
    pairs += [
        ("light: INK on PAPER", "INK", INK, PAPER, 4.5),
        ("light: INK_SOFT on PAPER", "INK_SOFT", INK_SOFT, PAPER, 4.5),
        ("light: INK on GitHub light", "INK", INK, GITHUB_LIGHT, 4.5),
        ("blue: WHITE on BLUEPRINT", "WHITE", WHITE, BLUEPRINT, 4.5),
        ("blue: WHITE on BLUEPRINT_PANEL", "WHITE", WHITE, BLUEPRINT_PANEL, 4.5),
        ("blue: LIGHT_SOFT on BLUEPRINT", "LIGHT_SOFT", LIGHT_SOFT, BLUEPRINT, 4.5),
        ("blue: LIGHT_SOFT on BLUEPRINT_PANEL", "LIGHT_SOFT", LIGHT_SOFT, BLUEPRINT_PANEL, 4.5),
        ("page: PAPER figure edge on GitHub dark", "PAPER", PAPER, GITHUB_DARK, 3.0),
        ("page: BLUEPRINT figure edge on GitHub light", "BLUEPRINT", BLUEPRINT, GITHUB_LIGHT, 3.0),
        (
            "mermaid: gray-500 edge on GitHub light",
            "gray-500",
            RAMP["gray"][500],
            GITHUB_LIGHT,
            3.0,
        ),
        ("mermaid: gray-500 edge on GitHub dark", "gray-500", RAMP["gray"][500], GITHUB_DARK, 3.0),
    ]
    return pairs + dark_checked_pairs() + mermaid_dark_pairs()


# ---------------------------------------------------------------------------
# Typography (STYLE.md, "Typography"). Not embedded, not outlined: the
# stacks fall back to metric-compatible system fonts.
# ---------------------------------------------------------------------------
FONT_SANS = "'DejaVu Sans', Verdana, 'Bitstream Vera Sans', sans-serif"
FONT_SANS_CONDENSED = "'DejaVu Sans Condensed', 'Arial Narrow', 'DejaVu Sans', sans-serif"
FONT_MONO = "'DejaVu Sans Mono', Menlo, Consolas, 'Liberation Mono', monospace"

# Where the DejaVu TrueType files are looked for when a script measures text
# (chrome_fixes.py, check_alignment.py): $RUSTYNES_FONT_DIR first, then
# fontconfig (`fc-list`), then the folders the common distributions use.
FONT_DIRS = (
    "/usr/share/fonts/TTF",  # Arch, CachyOS
    "/usr/share/fonts/truetype/dejavu",  # Debian, Ubuntu
    "/usr/share/fonts/dejavu-sans-fonts",  # Fedora
    "/usr/share/fonts/dejavu-sans-mono-fonts",  # Fedora
    "/usr/share/fonts/dejavu",  # Alpine, openSUSE
    "/opt/homebrew/share/fonts",  # Homebrew (macOS)
    "/Library/Fonts",  # macOS
)


@functools.lru_cache(maxsize=1)
def _fc_files() -> tuple[str, ...]:
    """Every font file fontconfig knows, listed once per run (a measuring
    script asks for a font per size and weight)."""
    import subprocess

    try:
        out = subprocess.run(
            ["fc-list", "--format", "%{file}\\n"],
            capture_output=True,
            text=True,
            errors="surrogateescape",  # a font path need not be UTF-8; keep its bytes
            check=False,
        )
    except OSError:  # an fc-list that cannot run: fall back to the folders
        return ()
    if out.returncode != 0:  # a failed listing's partial output is not used
        return ()
    return tuple(out.stdout.splitlines())


def font_file(name: str) -> str:
    """The path of a font file such as ``DejaVuSansCondensed.ttf``.

    Raises FileNotFoundError naming every place looked in, rather than letting
    a measuring script fall back to a different font and silently move text.
    """
    import os
    import shutil
    from pathlib import Path

    tried: list[str] = []
    env = os.environ.get("RUSTYNES_FONT_DIR")
    if env:
        tried.append(env)
        if (Path(env) / name).is_file():
            return str(Path(env) / name)
    if shutil.which("fc-list"):
        tried.append("fc-list")
        for line in _fc_files():
            if Path(line).name == name and Path(line).is_file():
                return line
    for d in FONT_DIRS:
        tried.append(d)
        if (Path(d) / name).is_file():
            return str(Path(d) / name)
    raise FileNotFoundError(
        f"{name} not found (looked in: {', '.join(tried)}); install the DejaVu fonts "
        "or set RUSTYNES_FONT_DIR to the folder that holds them"
    )


# ---------------------------------------------------------------------------
# matplotlib
# ---------------------------------------------------------------------------
# Series order for plots that have no subject: blue, red, green, yellow,
# purple, gold, maroon, lavender (SFC X, A, Y, B first).
CYCLE = [
    RAMP["blue"][500],
    RAMP["red"][500],
    RAMP["green"][500],
    RAMP["yellow"][500],
    RAMP["purple"][500],
    RAMP["gold"][500],
    RAMP["maroon"][500],
    RAMP["lavender"][500],
]


def apply_matplotlib_style(hashsalt: str) -> None:
    """Set matplotlib's rcParams to the house style (opaque PAPER figure)."""
    import matplotlib.pyplot as plt
    from cycler import cycler

    plt.rcParams.update(
        {
            "font.family": "sans-serif",
            "font.sans-serif": ["DejaVu Sans", "Verdana", "Bitstream Vera Sans"],
            "font.monospace": ["DejaVu Sans Mono", "Menlo", "Consolas"],
            "axes.titleweight": "bold",
            "axes.labelweight": "normal",
            "svg.fonttype": "none",
            "svg.hashsalt": hashsalt,
            "figure.facecolor": PAPER,
            "axes.facecolor": PAPER,
            "savefig.facecolor": PAPER,
            "axes.edgecolor": INK_SOFT,
            "axes.labelcolor": INK,
            "axes.titlecolor": INK,
            "xtick.color": INK,
            "ytick.color": INK,
            "text.color": INK,
            "grid.color": RAMP["gray"][200],
            "legend.labelcolor": INK,
            "legend.facecolor": PAPER,
            "legend.edgecolor": RAMP["gray"][200],
            "axes.prop_cycle": cycler(color=CYCLE),
            "axes.spines.top": False,
            "axes.spines.right": False,
        }
    )


# ---------------------------------------------------------------------------
# Dark theme (STYLE.md, "Light and dark versions"). Every figure that is not
# a blueprint ships twice, as <name>-light.svg and <name>-dark.svg, both from
# the same script: the script draws the light figure, and write_dark() maps
# each palette color to its dark-theme counterpart. One drawing, two themes,
# so the two cannot drift apart.
# ---------------------------------------------------------------------------
# The dark ground is #262C36 (maintainer, 2026-12-21), so a dark figure blends
# into the GitHub dark page around it, where v3.8.0's figures sat on GitHub's
# darkest page color. The panel and the grid keep the lift they had then: the
# panel at least 1.09:1 against the ground, the grid at least 1.55:1 (they land
# at 1.11:1 and 1.57:1 on the 0.5 % mixing step), each found by mixing the
# ground toward white until it reaches that ratio.
DARK_PAPER = "#262C36"  # the figure ground
DARK_PANEL = "#2E333D"  # a lifted panel (legend, table cell, card)
DARK_INK = "#E6EDF3"  # primary text on DARK_PAPER
DARK_INK_SOFT = "#9DA7B3"  # secondary text on DARK_PAPER
DARK_GRID = "#444A52"  # grid lines and quiet rules


def _toward(base: str, other: str, test, t0: float = 0.0, step: float = 0.01) -> str:
    """Mix base toward other from t0 until test(color) holds (or other is reached)."""
    t = t0
    while t < 1.0:
        c = _mix(base, other, t)
        if test(c):
            return c
        t += step
    return other.upper()


def _dark500(name: str) -> str:
    """Step 500 on the dark ground: the base, lightened until it is 3.1:1 on
    DARK_PAPER (a little over the 3:1 floor, so a thin line stands out).

    A hue whose 500 carries WHITE text (ON_500) is never lightened past 4.5:1
    for that text. On #262C36 each such hue still clears the 3:1 floor at its
    WHITE limit (green and maroon stop there at 3.08, the others reach 3.1);
    the 3.6:1 used on the darker v3.8.0 ground would have cost the text its
    contrast.
    """
    base = BASE[name]
    c = base.upper()
    for step in range(0, 101):
        nxt = _mix(base, "#FFFFFF", step / 100)
        if ON_500[name] == WHITE and contrast(WHITE, nxt) < 4.5:
            return c
        c = nxt
        if contrast(c, DARK_PAPER) >= 3.1:
            return c
    return c


def _dark_ramp(name: str) -> dict[int, str]:
    """Each step's role, kept on the dark paper.

    50 is a faint band behind plain text: a deep tint of the hue, so DARK_INK
    reads on it. 200 and 300 are areas that carry their own text in
    INK_ON_TINT: they stay the same pastel, as any mix of yellow, gold or
    orange toward the dark paper turns tan or brown. 500 is a line or a
    marker: the base, lightened to 3.1:1 on DARK_PAPER, never past 4.5:1 for
    the WHITE text a 500 fill carries (_dark500). 700
    and 900 are text and dark accents on the light paper; on the dark paper
    they become light shades at 4.5:1 and 7:1.
    """
    base = BASE[name]
    light = RAMP[name]
    return {
        50: _mix(base, DARK_PAPER, 0.88),  # a hint of the hue: deeper warm tints turn brown
        200: light[200],
        300: light[300],
        500: _dark500(name),
        700: _toward(base, "#FFFFFF", lambda c: contrast(c, DARK_PAPER) >= 4.6),
        900: _toward(base, "#FFFFFF", lambda c: contrast(c, DARK_PAPER) >= 7.0),
    }


# Text drawn ON a 200/300 tint or a light 500 fill (a label inside a bar): it
# stays dark in the dark version, where those areas stay pastel. Plain INK
# (text on the paper) turns light there. One step off INK, so it reads the same.
INK_ON_TINT = "#25252C"


DARK_RAMP: dict[str, dict[int, str]] = {name: _dark_ramp(name) for name in BASE}

# Light color -> dark color, for write_dark(). The neutrals come last so that
# a ramp step that happens to equal INK or PAPER maps as the neutral.
DARK_MAP: dict[str, str] = {}
for _name, _steps in RAMP.items():
    for _step, _hexv in _steps.items():
        DARK_MAP[_hexv.upper()] = DARK_RAMP[_name][_step]
for _name, _fill in BOX.items():
    DARK_MAP.setdefault(_fill.upper(), DARK_RAMP[_name][300])
DARK_MAP.update(
    {
        PAPER: DARK_PAPER,
        GITHUB_LIGHT: GITHUB_LIGHT,  # WHITE stays white: text on a 500 fill
        INK: DARK_INK,
        INK_ON_TINT: INK_ON_TINT,
        INK_SOFT: DARK_INK_SOFT,
        "#000000": DARK_INK,
        RAMP["gray"][50]: DARK_PANEL,
        RAMP["gray"][200]: DARK_GRID,
    }
)
DARK_MAP = {k.upper(): v.upper() for k, v in DARK_MAP.items()}


def to_dark(svg: str) -> tuple[str, set[str]]:
    """Map every palette color in an SVG (attribute, style or CSS) to the dark theme.

    Returns the new text and the set of colors that are not in DARK_MAP (left as
    they are; a figure script should use palette colors only).
    """
    import re

    unknown: set[str] = set()

    def sub(m: re.Match[str]) -> str:
        h = "#" + m.group(1).upper()
        if len(m.group(1)) == 3:
            h = "#" + "".join(ch * 2 for ch in m.group(1).upper())
        if h in DARK_MAP:
            return DARK_MAP[h]
        unknown.add(h)
        return m.group(0)

    # Only a color value (after ':', '=', a quote or ', '), never "#799" in text.
    out = re.sub(
        r"""(?:(?<=[:="'])|(?<=[:="'] )|(?<=, ))#([0-9A-Fa-f]{6}|[0-9A-Fa-f]{3})\b""", sub, svg
    )
    # Named colors matplotlib and Graphviz write.
    out = re.sub(r'(fill|stroke|color)(=")(white|black)(")', _named, out)
    out = re.sub(r"(fill|stroke|color)(:)(white|black)\b", _named, out)
    return out, unknown


def _named(m) -> str:  # noqa: ANN001
    value = {"white": GITHUB_LIGHT, "black": DARK_INK}[m.group(3)]
    return (
        m.group(1) + m.group(2) + value + (m.group(4) if m.lastindex and m.lastindex >= 4 else "")
    )


def write_dark(light_path, dark_path=None) -> set[str]:  # noqa: ANN001
    """Write the dark twin of a light SVG (``x-light.svg`` -> ``x-dark.svg``)."""
    from pathlib import Path

    light = Path(light_path)
    if dark_path is None:
        if not light.stem.endswith("-light"):
            # Without "-light" there is no twin name, and the dark text would
            # overwrite the light figure it was made from.
            raise ValueError(
                f"{light}: no '-light' in the name, so no dark twin name; pass dark_path"
            )
        dark = light.with_name(light.stem[: -len("-light")] + "-dark" + light.suffix)
    else:
        dark = Path(dark_path)
    if dark.resolve() == light.resolve():
        raise ValueError(f"{light}: the dark twin would overwrite the light figure")
    text, unknown = to_dark(light.read_text(encoding="utf-8"))
    # A figure with a color outside the palette gets no twin: the caller
    # refuses it, and a half-mapped -dark.svg must not be left behind.
    if not unknown:
        dark.write_text(text, encoding="utf-8")
    return unknown


def save_light_dark(fig, stem, **kwargs) -> None:  # noqa: ANN001
    """Save a matplotlib figure as ``<stem>-light.svg`` and its dark twin ``<stem>-dark.svg``.

    ``stem`` must be an absolute path (each script passes ``HERE / "<name>"``,
    ``HERE`` being its own folder), so a figure lands beside its script whatever
    the working directory. Exits with an error naming any color that is not in
    the palette, since such a color would not change between the two versions.
    """
    from pathlib import Path

    if not Path(stem).is_absolute():
        raise ValueError(f"save_light_dark: {stem!r} is relative; pass the script's folder / name")
    light = Path(f"{stem}-light.svg")
    fig.savefig(light, metadata={"Date": None}, **kwargs)
    # The repository's trailing-whitespace hook rewrites matplotlib's output;
    # strip it here, so a re-run reproduces the committed pair byte for byte.
    text = light.read_text(encoding="utf-8")
    light.write_text("\n".join(line.rstrip() for line in text.split("\n")), encoding="utf-8")
    unknown = write_dark(light)  # writes no twin when a color is refused
    if unknown:
        raise SystemExit(f"{light}: colors outside the palette: {sorted(unknown)}")


# ---------------------------------------------------------------------------
# Mermaid's dark version (STYLE.md, "Mermaid"; v3.8.1, T-DOCS-MERMAID-IMAGES).
# ---------------------------------------------------------------------------

# The Mermaid diagrams' dark ground is GitHub's darker gray, not the plots'
# DARK_PAPER: a deliberate exception for the diagrams only (maintainer,
# 2026-12-21). The plots stay on DARK_PAPER.
MERMAID_DARK = "#212830"

# Light color -> dark color for a Mermaid diagram's theme and its `style`,
# `classDef` and `linkStyle` lines. Unlike DARK_MAP, the box fills, the 200
# and 300 tints and WHITE are absent: a node drawn in one of them keeps its
# fill and text color (render_mermaid.py maps only its border, which sits on
# the ground), as the plots keep their tints. Everything that sits on the
# ground maps: PAPER to
# MERMAID_DARK, the 50 tints to the dark ramp's 50 bands (gray-50 to
# DARK_PANEL), INK to DARK_INK, the 500, 700 and 900 lines and texts to the
# dark ramp's.
MERMAID_DARK_MAP: dict[str, str] = {}
for _name, _steps in RAMP.items():
    for _step in (50, 500, 700, 900):
        MERMAID_DARK_MAP[_steps[_step].upper()] = DARK_RAMP[_name][_step].upper()
MERMAID_DARK_MAP.update(
    {
        PAPER: MERMAID_DARK,
        INK: DARK_INK,
        INK_SOFT: DARK_INK_SOFT,
        INK_ON_TINT: INK_ON_TINT,  # text on a pastel stays dark
        RAMP["gray"][50]: DARK_PANEL,
    }
)
MERMAID_DARK_MAP = {k.upper(): v.upper() for k, v in MERMAID_DARK_MAP.items()}

# A Mermaid line whose fill is one of these keeps its fill and text color in the
# dark version (a pastel box with dark text reads on both grounds); only its
# border maps, since the border sits against the ground.
MERMAID_KEEP_FILLS: set[str] = {
    *(f.upper() for f in BOX.values()),
    *(RAMP[n][s].upper() for n in RAMP for s in (200, 300)),
    *(RAMP[n][500].upper() for n in RAMP if ON_500[n] == INK),
    WHITE,
}


def mermaid_dark_pairs() -> list[tuple[str, str, str, str, float]]:
    """The pairs a dark Mermaid diagram draws on MERMAID_DARK."""
    g = MERMAID_DARK
    pairs = [
        ("mermaid dark: DARK_INK on the ground", "DARK_INK", DARK_INK, g, 4.5),
        ("mermaid dark: DARK_INK_SOFT on the ground", "DARK_INK_SOFT", DARK_INK_SOFT, g, 4.5),
        ("mermaid dark: DARK_INK on DARK_PANEL", "DARK_INK", DARK_INK, DARK_PANEL, 4.5),
        ("mermaid dark: gray-500 edge on the ground", "gray-500", DARK_RAMP["gray"][500], g, 3.0),
        ("mermaid light: gray-500 edge on PAPER", "gray-500", RAMP["gray"][500], PAPER, 3.0),
        # sequenceNumberColor: the autonumber digit on its gray-500 badge.
        (
            "mermaid: INK_ON_TINT on the gray-500 badge",
            "INK_ON_TINT",
            INK_ON_TINT,
            RAMP["gray"][500],
            4.5,
        ),
        (
            "mermaid dark: INK_ON_TINT on the dark gray-500 badge",
            "INK_ON_TINT",
            INK_ON_TINT,
            DARK_RAMP["gray"][500],
            4.5,
        ),
    ]
    for name in BASE:
        d = DARK_RAMP[name]
        pairs += [
            (f"mermaid dark: {name}-500 border on the ground", "500", d[500], g, 3.0),
            (f"mermaid dark: {name}-700 border on the ground", "700", d[700], g, 3.0),
            (f"mermaid dark: DARK_INK on {name}-50 area", "DARK_INK", DARK_INK, d[50], 4.5),
        ]
    return pairs


def dark_checked_pairs() -> list[tuple[str, str, str, str, float]]:
    pairs = [
        ("dark: DARK_INK on DARK_PAPER", "DARK_INK", DARK_INK, DARK_PAPER, 4.5),
        ("dark: DARK_INK_SOFT on DARK_PAPER", "DARK_INK_SOFT", DARK_INK_SOFT, DARK_PAPER, 4.5),
        ("dark: DARK_INK on DARK_PANEL", "DARK_INK", DARK_INK, DARK_PANEL, 4.5),
        ("dark: DARK_INK_SOFT on DARK_PANEL", "DARK_INK_SOFT", DARK_INK_SOFT, DARK_PANEL, 4.5),
    ]
    for name in BASE:
        d = DARK_RAMP[name]
        pairs += [
            (f"dark: {name}-500 line on DARK_PAPER", "500", d[500], DARK_PAPER, 3.0),
            (f"dark: {name}-700 text on DARK_PAPER", "700", d[700], DARK_PAPER, 4.5),
            (f"dark: DARK_INK on {name}-50 band", "DARK_INK", DARK_INK, d[50], 4.5),
            (f"dark: INK_ON_TINT on {name}-200 area", "INK", INK_ON_TINT, d[200], 4.5),
        ]
        if ON_500[name] == WHITE:
            pairs.append((f"dark: WHITE on {name}-500 fill", "WHITE", WHITE, d[500], 4.5))
    return pairs


# ---------------------------------------------------------------------------
# Report
# ---------------------------------------------------------------------------


def _main(argv: list[str]) -> int:
    md = "--markdown" in argv
    if md:
        print("| Color | 50 | 200 | 300 | 500 | 700 | 900 | text on 500 |")
        print("|---|---|---|---|---|---|---|---|")
        for name in BASE:
            r = RAMP[name]
            cells = " | ".join(f"`{r[s]}`" for s in STEPS)
            on = "INK" if ON_500[name] == INK else "white"
            print(f"| {name} | {cells} | {on} |")
        print()
        print("| Pair | Ratio | Needs | Result |")
        print("|---|---|---|---|")
    bad = 0
    for use, fg_name, fg, bg, need in checked_pairs():
        ratio = contrast(fg, bg)
        ok = ratio >= need
        exc = not ok and (fg_name, fg) in LINE_EXCEPTIONS
        bad += not ok and not exc
        word = "pass" if ok else ("exception" if exc else "FAIL")
        if md:
            print(f"| {use} (`{fg}` on `{bg}`) | {ratio:.2f} | {need:g} | {word} |")
        else:
            print(f"{word[:4]:4} {ratio:5.2f} >= {need:<3g} {use}  {fg} on {bg}")
    if not md:
        for name in BASE:
            print(name, " ".join(RAMP[name][s] for s in STEPS))
    print(f"\n{bad} failing pair(s)", file=sys.stderr)
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(_main(sys.argv[1:]))
