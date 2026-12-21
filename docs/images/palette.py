#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""The one color palette for every generated figure in the RustyNES docs.

The rules are in docs/images/STYLE.md; this module is their single source.
Every plotting script imports it (``from palette import ...`` after putting
this directory on ``sys.path``) and calls :func:`apply_matplotlib_style`.

The base colors are picked BY EYE to evoke the Super Famicom and SNES
controller buttons, the SNES console grays and the Famicom's red, maroon,
cream and gold. They are not official values and imitate no logo, font or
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
    "gold": "#C59A2E",  # Famicom gold lettering
    "vermilion": "#F26B2D",  # refused / failed (not a console color: an alert)
    "gray": "#8E8D98",  # SNES Start/Select and console grays
}

# Neutrals.
CHARCOAL = "#1B1C22"  # dark blueprint background (deep SNES gray)
CHARCOAL_GRID = "#E9E4D6"  # grid lines on CHARCOAL, drawn at low opacity
PAPER = "#FBF8F1"  # light figure background (Famicom cream, very light)
CREAM = "#EFE6D2"  # Famicom cream: primary text on CHARCOAL
INK = "#24242B"  # primary text on light backgrounds
INK_SOFT = "#55545E"  # secondary text on light backgrounds
LIGHT_SOFT = "#B8B7C2"  # secondary text on CHARCOAL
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
STEPS = (50, 200, 500, 700, 900)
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
        200: _mix(base, "#FFFFFF", 0.52),
        500: base.upper(),
        700: _shade700(base),
        900: _mix(base, _DARK_MIX, 0.74),
    }


def _shade700(base: str) -> str:
    """Step 700: darken toward black (38 % at least) until CREAM text on it
    and it as text on PAPER both clear 4.5:1 with a small margin."""
    t = 0.38
    while True:
        c = _mix(base, "#000000", t)
        if contrast(CREAM, c) >= 4.7 and contrast(c, PAPER) >= 4.7:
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
#   Light figures (plots, Mermaid, Graphviz on PAPER):
#     group fill 50, border 500, header fill 500 with ON_500 text,
#     text on fill 50 is INK (or step 700/900 for a colored label).
#   Dark blueprints (on CHARCOAL):
#     group fill 900, border 500 (200 where the line must read at 900 px),
#     header fill 700 with CREAM text, colored labels and lines step 200.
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
DARK_LINE = {
    n: RAMP[n][500]
    if min(contrast(RAMP[n][500], CHARCOAL), contrast(RAMP[n][500], RAMP[n][900])) >= 3.0
    else RAMP[n][200]
    for n in BASE
}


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
        # Dark blueprints.
        pairs.append((f"dark: CREAM on {name}-900 fill", "CREAM", CREAM, r[900], 4.5))
        pairs.append((f"dark: CREAM on {name}-700 header", "CREAM", CREAM, r[700], 4.5))
        pairs.append(
            (f"dark: {name}-200 text on {name}-900 fill", f"{name}-200", r[200], r[900], 4.5)
        )
        pairs.append((f"dark: {name}-200 text on CHARCOAL", f"{name}-200", r[200], CHARCOAL, 4.5))
        pairs.append(
            (f"dark: {name} border on CHARCOAL", "DARK_LINE", DARK_LINE[name], CHARCOAL, 3.0)
        )
        pairs.append(
            (f"dark: {name} border on {name}-900 fill", "DARK_LINE", DARK_LINE[name], r[900], 3.0)
        )
        pairs.append(
            (f"dark: {name}-200 line on {name}-900 fill", f"{name}-200", r[200], r[900], 3.0)
        )
    pairs += [
        ("light: INK on PAPER", "INK", INK, PAPER, 4.5),
        ("light: INK_SOFT on PAPER", "INK_SOFT", INK_SOFT, PAPER, 4.5),
        ("light: INK on GitHub light", "INK", INK, GITHUB_LIGHT, 4.5),
        ("dark: CREAM on CHARCOAL", "CREAM", CREAM, CHARCOAL, 4.5),
        ("dark: LIGHT_SOFT on CHARCOAL", "LIGHT_SOFT", LIGHT_SOFT, CHARCOAL, 4.5),
        ("page: PAPER figure edge on GitHub dark", "PAPER", PAPER, GITHUB_DARK, 3.0),
        ("page: CHARCOAL figure edge on GitHub light", "CHARCOAL", CHARCOAL, GITHUB_LIGHT, 3.0),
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
        print("| Color | 50 | 200 | 500 | 700 | 900 | text on 500 |")
        print("|---|---|---|---|---|---|---|")
        for name in BASE:
            r = RAMP[name]
            cells = " | ".join(f"`{r[s]}`" for s in STEPS)
            on = "INK" if ON_500[name] == INK else "white"
            print(f"| {name} | {cells} | {on} |")
        print()
        print("| Pair | Ratio | Needs | Result |")
        print("|---|---|---|---|")
    bad = 0
    for use, _, fg, bg, need in checked_pairs():
        ratio = contrast(fg, bg)
        ok = ratio >= need
        bad += not ok
        if md:
            print(
                f"| {use} (`{fg}` on `{bg}`) | {ratio:.2f} | {need:g} | {'pass' if ok else 'FAIL'} |"
            )
        else:
            print(f"{'ok  ' if ok else 'FAIL'} {ratio:5.2f} >= {need:<3g} {use}  {fg} on {bg}")
    if not md:
        for name in BASE:
            print(name, " ".join(RAMP[name][s] for s in STEPS))
    print(f"\n{bad} failing pair(s)", file=sys.stderr)
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(_main(sys.argv[1:]))
