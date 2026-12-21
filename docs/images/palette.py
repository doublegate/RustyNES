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
    3: "#A9C6EA",  # a small leaf box: light baby blue
    4: "#D8E6F7",  # a leaf inside a leaf, the palest
}
BLUEPRINT_GRID = "#E8EEF6"  # blueprint grid lines, drawn at 7 % and 14 % opacity (kept)
PAPER = "#F8F9FB"  # light figure background (a cool white)
WHITE = "#FFFFFF"  # primary text and lines on BLUEPRINT
INK = "#24242B"  # primary text on light backgrounds
INK_SOFT = "#55545E"  # secondary text on light backgrounds
LIGHT_SOFT = "#D3D8E0"  # secondary text on BLUEPRINT (a shade of white)
GITHUB_DARK = "#0D1117"  # GitHub dark page, used only for checks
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
    t = 0.38
    while True:
        c = _mix(base, "#000000", t)
        light = _mix(base, "#FFFFFF", 0.58)  # step 200
        if contrast(WHITE, c) >= 4.7 and contrast(c, PAPER) >= 4.7 and contrast(c, light) >= 4.6:
            return c
        t += 0.01


# Text that sits on step 500 (a header bar). Light text on the dark bases,
# ink on the light ones (yellow, gold, lavender, gray, vermilion).
ON_500 = {
    name: (INK if name in {"yellow", "gold", "lavender", "gray", "vermilion"} else "#FFFFFF")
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
    return pairs


# ---------------------------------------------------------------------------
# Typography (STYLE.md, "Typography"). Not embedded, not outlined: the
# stacks fall back to metric-compatible system fonts.
# ---------------------------------------------------------------------------
FONT_SANS = "'DejaVu Sans', Verdana, 'Bitstream Vera Sans', sans-serif"
FONT_SANS_CONDENSED = "'DejaVu Sans Condensed', 'Arial Narrow', 'DejaVu Sans', sans-serif"
FONT_MONO = "'DejaVu Sans Mono', Menlo, Consolas, 'Liberation Mono', monospace"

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
