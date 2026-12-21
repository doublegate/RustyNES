#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the plot in docs/benchmarks.md as SVG.

Run from this directory: python3 plots.py
Needs matplotlib. The numbers are copied from docs/benchmarks.md, section 8,
"Phase 4 — core optimization landings (2026-06-12)": the cumulative
`full_frame` table, measured on an Intel i9-10850K with rustc 1.86 under the
powersave governor. Nothing is measured here.
"""

import matplotlib

matplotlib.use("svg")
import matplotlib.pyplot as plt  # noqa: E402

plt.rcParams.update(
    {
        "font.family": "DejaVu Sans",
        "font.size": 9,
        "svg.fonttype": "none",
        "svg.hashsalt": "rustynes-benchmarks",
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

ACCENT = R["blue"][500]  # flowing_palette: a PPU palette test ROM (SFC X blue)
MUTED = R["red"][500]  # nestest: the CPU test ROM (SFC A red)

# docs/benchmarks.md section 8, "Phase 4", cumulative full_frame (ms per frame).
LANDINGS = [
    "Phase 0\nbaseline",
    "+ mapper\ncapability flags",
    "+ emit_pixel\nRGBA LUT",
    "+ fat LTO",
]
NESTEST = [3.988, 3.792, 3.731, 3.315]
FLOWING = [2.659, 2.379, 2.316, 1.958]


def landings() -> None:
    fig, ax = plt.subplots(figsize=(7.2, 3.4), dpi=100)
    fig.patch.set_facecolor(P.PAPER)
    ax.set_facecolor(P.PAPER)
    xs = range(len(LANDINGS))
    width = 0.38
    bars_n = ax.bar(
        [x - width / 2 for x in xs],
        NESTEST,
        width,
        color=MUTED,
        edgecolor=INK,
        linewidth=0.6,
        label="nes_run_frame_nestest",
    )
    bars_f = ax.bar(
        [x + width / 2 for x in xs],
        FLOWING,
        width,
        color=ACCENT,
        edgecolor=INK,
        linewidth=0.6,
        label="nes_run_frame_flowing_palette",
    )
    for bars in (bars_n, bars_f):
        for b in bars:
            ax.annotate(
                f"{b.get_height():.3f}",
                (b.get_x() + b.get_width() / 2, b.get_height()),
                xytext=(0, 2),
                textcoords="offset points",
                ha="center",
                va="bottom",
                fontsize=8,
                color=INK,
            )
    ax.set_xticks(list(xs))
    ax.set_xticklabels(LANDINGS, color=INK)
    ax.set_ylabel("ms per Frame (lower is faster)", color=INK)
    ax.set_ylim(0, 4.6)
    ax.tick_params(colors=INK)
    ax.set_title(
        "full_frame After Each Landing of the 2026-06-12 Performance Pass (Cumulative)",
        color=INK,
        fontsize=9.5,
    )
    ax.legend(frameon=False, loc="upper right", fontsize=8.5, labelcolor=INK)
    fig.text(
        0.01,
        0.01,
        "Source: docs/benchmarks.md section 8 (i9-10850K, rustc 1.86, powersave governor).",
        fontsize=7.5,
        color=INK,
    )
    fig.tight_layout(rect=(0, 0.04, 1, 1))
    P.save_light_dark(fig, "phase4-landings")
    plt.close(fig)
    # The repository's trailing-whitespace hook rewrites matplotlib's output;
    # strip it here so a re-run reproduces the committed files byte for byte.
    for name in ("phase4-landings-light.svg", "phase4-landings-dark.svg"):
        with open(name, encoding="utf-8") as f:
            lines = [line.rstrip() for line in f]
        with open(name, "w", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    landings()
