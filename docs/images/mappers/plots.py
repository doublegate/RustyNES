#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the two figures in docs/mappers.md as SVG.

Run from this directory: python3 plots.py
Needs matplotlib. Nothing is measured here.

- tiers-light.svg / tiers-dark.svg: the lengths of `CORE_IDS`, `CURATED_IDS` and `BEST_EFFORT_IDS` in
  `crates/rustynes-mappers/src/tier.rs` at v3.8.0 (51, 130 and 84; the
  "Current split" paragraph of docs/mappers.md says the same).
- nametables-light.svg / nametables-dark.svg: which page each of the four logical nametables reaches,
  from `Mirroring::physical_bank` in `crates/rustynes-mappers/src/cartridge.rs`
  and, for four screens, `SystemBus::four_screen_ram` in
  `crates/rustynes-core/src/bus.rs` ($2800-$2FFF).
"""

import matplotlib

matplotlib.use("svg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.patches import Rectangle  # noqa: E402

plt.rcParams.update(
    {
        "font.family": "DejaVu Sans",
        "font.size": 9,
        "svg.fonttype": "none",
        "svg.hashsalt": "rustynes-mappers",
        "axes.spines.top": False,
        "axes.spines.right": False,
    }
)
import importlib.util  # noqa: E402
from pathlib import Path  # noqa: E402


def _palette():
    """docs/images/palette.py: the one palette every figure uses (docs/images/STYLE.md)."""
    spec = importlib.util.spec_from_file_location(
        "palette", Path(__file__).resolve().parent.parent / "palette.py"
    )
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


P = _palette()
P.apply_matplotlib_style(plt.rcParams["svg.hashsalt"])
R = P.RAMP

INK = P.INK

ACCENT = R["yellow"][500]  # Core: the cartridge, saturated
MUTED = R["yellow"][200]  # BestEffort
BLUE = R["blue"][300]  # CIRAM page B: the console's PPU RAM
AMBER = R["yellow"][500]  # four-screen RAM on the cartridge
PALE_GREEN = R["yellow"][300]  # Curated

TIERS = [
    # Text on a fill stays dark in the dark version too (INK_ON_TINT).
    ("Core", 51, ACCENT, P.INK_ON_TINT),
    ("Curated", 130, PALE_GREEN, P.INK_ON_TINT),
    ("BestEffort", 84, MUTED, P.INK_ON_TINT),
]


def save(fig, stem):
    P.save_light_dark(fig, stem)
    plt.close(fig)
    # Strip the trailing spaces matplotlib leaves, so the pre-commit hook passes.
    for name in (f"{stem}-light.svg", f"{stem}-dark.svg"):
        with open(name, encoding="utf-8") as f:
            lines = [line.rstrip() for line in f]
        with open(name, "w", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")


def tiers():
    fig, ax = plt.subplots(figsize=(7.6, 1.9))
    left = 0
    for name, n, colour, text in TIERS:
        ax.barh(0, n, left=left, color=colour, edgecolor=P.PAPER, lw=1.5)
        ax.text(left + n / 2, 0, f"{name}\n{n}", ha="center", va="center", color=text, fontsize=8.5)
        left += n
    total = left
    ax.annotate(
        "",
        xy=(0, 0.62),
        xytext=(181, 0.62),
        arrowprops={"arrowstyle": "<->", "color": INK, "lw": 0.8},
    )
    ax.text(
        90.5,
        0.76,
        "181 accuracy-gated (commercial-ROM or test-ROM oracle)",
        ha="center",
        va="bottom",
        fontsize=7.5,
        color=INK,
    )
    ax.text(
        181 + 84 / 2,
        0.62,
        "register decode +\nsave-state round trip",
        ha="center",
        va="bottom",
        fontsize=7.5,
        color=INK,
    )
    ax.set_xlim(0, total)
    ax.set_ylim(-0.6, 1.35)
    ax.set_yticks([])
    ax.spines["left"].set_visible(False)
    ax.set_xticks([0, 51, 181, 265])
    ax.set_xlabel(f"Mapper Families at v3.8.0 ({total} in All)")
    fig.subplots_adjust(left=0.03, right=0.97, top=0.97, bottom=0.27)
    save(fig, "tiers")


# Logical tables $2000, $2400, $2800, $2C00 -> the page each one shows.
ARRANGEMENTS = [
    ("Horizontal", ["A", "A", "B", "B"]),
    ("Vertical", ["A", "B", "A", "B"]),
    ("Single-Screen A", ["A", "A", "A", "A"]),
    ("Single-Screen B", ["B", "B", "B", "B"]),
    ("Four Screens (v3.8.0)", ["A", "B", "C", "D"]),
]
PAGE_STYLE = {
    "A": (R["blue"][500], "white", "CIRAM\npage A"),
    "B": (BLUE, P.INK_ON_TINT, "CIRAM\npage B"),
    "C": (AMBER, P.INK_ON_TINT, "four-screen\nRAM, 1st KiB"),
    "D": (R["yellow"][200], P.INK_ON_TINT, "four-screen\nRAM, 2nd KiB"),
}
ADDR = ["$2000", "$2400", "$2800", "$2C00"]


def nametables():
    fig, axes = plt.subplots(1, 5, figsize=(9.2, 2.6))
    for ax, (title, pages) in zip(axes, ARRANGEMENTS):
        ax.set_xlim(0, 2)
        ax.set_ylim(0, 2.55)
        ax.axis("off")
        ax.set_aspect("equal")
        for i, page in enumerate(pages):
            col, row = i % 2, 1 - i // 2
            colour, text, label = PAGE_STYLE[page]
            ax.add_patch(Rectangle((col, row), 1, 1, facecolor=colour, edgecolor=P.PAPER, lw=2))
            ax.text(
                col + 0.5,
                row + 0.62,
                ADDR[i].replace("$", "\\$"),
                ha="center",
                va="center",
                fontsize=7.5,
                color=text,
            )
            ax.text(
                col + 0.5,
                row + 0.32,
                label.replace("$", "\\$"),
                ha="center",
                va="center",
                fontsize=6.2,
                color=text,
            )
        ax.text(1, 2.18, title, ha="center", va="center", fontsize=8, color=INK)
    fig.text(
        0.5,
        0.03,
        "Each square is one logical nametable; its colour and label name the 1 KiB"
        " page it reaches. CIRAM is the console's 2 KiB.",
        ha="center",
        fontsize=7.5,
        color=INK,
    )
    fig.subplots_adjust(left=0.01, right=0.99, top=0.98, bottom=0.1, wspace=0.12)
    save(fig, "nametables")


if __name__ == "__main__":
    tiers()
    nametables()
