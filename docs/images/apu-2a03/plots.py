#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the frame-counter figure in docs/apu-2a03.md as SVG.

Run from this directory: python3 plots.py
Needs matplotlib. Nothing is measured here: the NTSC step positions are the
ones `crates/rustynes-apu/src/frame_counter.rs` clocks (its module docs and the
`tick` match arms: 7457, 14913, 22371, 29828-29830 in 4-step mode, wrapping at
29830; 7457, 14913, 22371, 37281, wrapping at 37282, in 5-step mode).
"""

import matplotlib

matplotlib.use("svg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.lines import Line2D  # noqa: E402

plt.rcParams.update(
    {
        "font.family": "DejaVu Sans",
        "font.size": 9,
        "svg.fonttype": "none",
        "svg.hashsalt": "rustynes-apu-2a03",
        "axes.spines.top": False,
        "axes.spines.right": False,
        "axes.spines.left": False,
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

ACCENT = R["green"][500]  # half frame: the APU
MUTED = R["gray"][300]
QUARTER = R["green"][300]  # quarter frame: the APU, a lighter step...
QUARTER_EDGE = R["green"][700]  # ...with a dark edge
IRQ = R["lavender"][500]  # the frame IRQ: a bus signal (not a failure)

# (CPU cycle, quarter frame, half frame, frame IRQ flag set)
FOUR_STEP = [
    (7457, True, False, False),
    (14913, True, True, False),
    (22371, True, False, False),
    (29828, False, False, True),
    (29829, True, True, True),
    (29830, False, False, True),
]
FIVE_STEP = [
    (7457, True, False, False),
    (14913, True, True, False),
    (22371, True, False, False),
    (37281, True, True, False),
]
WRAP = {0: 29830, 1: 37282}


def save(fig, stem):
    P.save_light_dark(fig, stem)
    plt.close(fig)
    # Strip the trailing spaces matplotlib leaves, so the pre-commit hook passes.
    for name in (f"{stem}-light.svg", f"{stem}-dark.svg"):
        with open(name, encoding="utf-8") as f:
            lines = [line.rstrip() for line in f]
        with open(name, "w", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")


def frame_counter():
    fig, ax = plt.subplots(figsize=(8.2, 3.1))
    rows = {1: ("$4017 bit 7 = 0: 4-step", FOUR_STEP), 0: ("$4017 bit 7 = 1: 5-step", FIVE_STEP)}
    for y, (label, steps) in rows.items():
        mode = 0 if y == 1 else 1
        ax.plot([0, WRAP[mode]], [y, y], color=MUTED, lw=2, solid_capstyle="butt")
        ax.plot([WRAP[mode]], [y], marker="|", ms=11, color=INK, mew=1.5)
        ax.text(
            WRAP[mode] + 900, y, f"wraps to 0 at {WRAP[mode]:,}", fontsize=7, color=INK, va="center"
        )
        ax.text(-600, y, label.replace("$", "\\$"), ha="right", va="center", fontsize=8, color=INK)
        for cyc, q, h, irq in steps:
            if h:
                ax.plot([cyc], [y], marker="s", ms=10, color=ACCENT, zorder=3)
            elif q:
                ax.plot([cyc], [y], marker="o", ms=7, color=QUARTER, mec=QUARTER_EDGE, zorder=3)
            if irq:
                ax.plot([cyc], [y - 0.28], marker="^", ms=6, color=IRQ, zorder=3)
        for cyc, *_ in steps:
            if cyc in (29828, 29830):
                continue
            ax.text(cyc, y + 0.24, f"{cyc:,}", ha="center", va="bottom", fontsize=7, color=INK)
    ax.text(
        29829, 1 - 0.5, "IRQ flag at\n29,828-29,830", ha="center", va="top", fontsize=7, color=INK
    )
    ax.set_ylim(-0.75, 1.6)
    ax.set_yticks([])
    ax.set_xlim(-200, 44500)
    ax.set_xticks([0, 7457, 14913, 22371, 29830, 37282], ["0", "", "", "", "", ""])
    ax.set_xlabel("CPU Cycles After the Sequencer Resets (NTSC and Dendy)")
    handles = [
        Line2D(
            [],
            [],
            marker="o",
            ls="",
            color=QUARTER,
            mec=QUARTER_EDGE,
            ms=7,
            label="Quarter Frame: Envelopes, Triangle Linear Counter",
        ),
        Line2D(
            [],
            [],
            marker="s",
            ls="",
            color=ACCENT,
            ms=9,
            label="Half Frame: Quarter + Length Counters, Sweeps",
        ),
        Line2D(
            [],
            [],
            marker="^",
            ls="",
            color=IRQ,
            ms=6,
            label="Frame IRQ Flag Set (unless $4017 bit 6 inhibits it)".replace("$", "\\$"),
        ),
    ]
    ax.legend(
        handles=handles,
        loc="upper center",
        bbox_to_anchor=(0.45, -0.28),
        ncol=2,
        frameon=False,
        fontsize=7.5,
    )
    ax.set_title("APU Frame Counter Sequence", color=INK, pad=4)
    fig.subplots_adjust(left=0.2, right=0.98, top=0.9, bottom=0.36)
    save(fig, "frame-counter")


if __name__ == "__main__":
    frame_counter()
