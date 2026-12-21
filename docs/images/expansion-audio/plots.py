#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the expansion-audio level chart in docs/expansion-audio.md as SVG.

Run from this directory: python3 plots.py
Needs matplotlib. Nothing is measured here. "Page" is the default of each
device in nesdev_wiki/NSFe.xhtml, "mixe" chunk (millibels / 100). "RustyNES"
is the target `crates/rustynes-test-harness/tests/audio_expansion.rs` asserts,
as docs/apu-2a03.md tabulates it ("Expansion-audio levels", the Page / Here
table): VRC6 and MMC5 a peak ratio of 1.0 (0 dB), Namco 163 a peak ratio of
6.02 (+15.59 dB), the VRC7, the FDS and the Sunsoft 5B RMS decibels.
The EPSM has no documented level and is not drawn.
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
        "svg.hashsalt": "rustynes-expansion-audio",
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

ACCENT = R["green"][500]  # ours: expansion audio is mixed with the APU
MUTED = R["gray"][300]
ACCENT_TEXT = R["green"][700]  # green labels on paper need the darker step for 4.5:1
# The documented level is context (STYLE.md, "Plots"): gray-300 with a gray-500 edge.
DOC = R["gray"][300]
DOC_EDGE = R["gray"][500]

# (device, page dB or (low, high) when the page gives two, RustyNES dB)
LEVELS = [
    ("VRC6", 0.0, 0.0),
    ("MMC5", 0.0, 0.0),
    ("Sunsoft 5B\n(volume 12)", -1.30, -1.30),
    ("FDS", 7.00, 7.00),
    ("VRC7", 11.00, 11.00),
    ("Namco 163\n(1 channel)", (11.00, 19.00), 15.59),
    ("APU triangle", -0.20, 0.48),
]


def save(fig, stem):
    fig.tight_layout()
    P.save_light_dark(fig, stem)
    plt.close(fig)
    # Strip the trailing spaces matplotlib leaves, so the pre-commit hook passes.
    for name in (f"{stem}-light.svg", f"{stem}-dark.svg"):
        with open(name, encoding="utf-8") as f:
            lines = [line.rstrip() for line in f]
        with open(name, "w", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")


def levels():
    fig, ax = plt.subplots(figsize=(8.6, 3.6))
    n = len(LEVELS)
    w = 0.36
    for i, (name, page, here) in enumerate(LEVELS):
        if isinstance(page, tuple):
            lo, hi = page
            # The page's range: hatched gray above the lower figure.
            ax.bar(i - w / 2, hi, w, color=P.PAPER, edgecolor=DOC_EDGE, hatch="///", lw=1)
            ax.bar(i - w / 2, lo, w, color=DOC, edgecolor=DOC_EDGE, lw=0.6)
            ax.text(
                i - w / 2,
                hi + 0.6,
                "+11 or +19\nby game",
                ha="center",
                va="bottom",
                fontsize=7,
                color=P.INK_SOFT,
            )
        else:
            ax.bar(i - w / 2, page, w, color=DOC, edgecolor=DOC_EDGE, lw=0.6)
            ax.text(
                i - w / 2,
                page + (0.4 if page >= 0 else -0.4),
                f"{page:+.1f}",
                ha="center",
                va="bottom" if page >= 0 else "top",
                fontsize=6.5,
                color=P.INK_SOFT,
            )
        ax.bar(i + w / 2, here, w, color=ACCENT)
        ax.text(
            i + w / 2,
            here + (0.4 if here >= 0 else -0.4),
            f"{here:+.1f}",
            ha="center",
            va="bottom" if here >= 0 else "top",
            fontsize=6.5,
            color=ACCENT_TEXT,
        )
    ax.axhline(0, color=INK, lw=0.8)
    ax.set_xticks(range(n), [n_ for n_, _, _ in LEVELS], fontsize=8)
    ax.set_ylabel("dB Against the 2A03 Square\n(one channel, full volume)")
    ax.set_ylim(-4, 24)
    handles = [
        Rectangle(
            (0, 0),
            1,
            1,
            facecolor=DOC,
            edgecolor=DOC_EDGE,
            label="Left Bar: NESdev NSFe Page, Default",
        ),
        Rectangle((0, 0), 1, 1, color=ACCENT, label="Right Bar: RustyNES v3.8.0, Asserted"),
    ]
    ax.legend(handles=handles, loc="upper left", frameon=False, fontsize=8)
    ax.set_title("Expansion-Chip Loudness: The Documented Level and Ours", color=INK, fontsize=9)
    save(fig, "levels")


if __name__ == "__main__":
    levels()
