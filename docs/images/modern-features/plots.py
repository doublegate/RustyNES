#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the three plots in docs/modern-features.md as SVG.

Run from this directory: python3 plots.py
Needs matplotlib. The numbers are copied from the project's own records and
each list names its source; nothing is measured here.
"""

import matplotlib

matplotlib.use("svg")
import matplotlib.pyplot as plt  # noqa: E402

plt.rcParams.update(
    {
        "font.family": "DejaVu Sans",
        "font.size": 9,
        "svg.fonttype": "none",
        "svg.hashsalt": "rustynes-modern-features",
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


HERE = Path(__file__).resolve().parent  # figures and data sit beside this script
P = _palette()
P.apply_matplotlib_style(plt.rcParams["svg.hashsalt"])
R = P.RAMP

INK = P.INK

MUTED = R["gray"][300]
# A release-progress series (one count per release, ending in the current
# release's orange point) takes SNES purple, a measure of the whole emulator,
# even when it counts one subject: the mapper yellow may not sit next to orange
# (STYLE.md, "Plots"; S5.12, maintainer 2026-12-21). AccuracyCoin covers the
# whole emulator anyway.
NEUTRAL = R["purple"][500]
CURRENT = R["orange"][500]  # the current release's point (STYLE.md, "Plots")

# Mapper families by release: docs/STATUS.md, "Engine-lineage note".
MAPPERS = [
    ("v1.0.0", 51),
    ("v1.2.0", 87),
    ("v1.3.0", 101),
    ("v1.4.0", 113),
    ("v1.5.0", 123),
    ("v1.6.0", 150),
    ("v1.7.0", 168),
    ("v1.8.9", 172),
    ("v2.3.4", 174),
    ("v2.9.6", 191),
    ("v3.2.0", 208),
    ("v3.7.2", 217),
    ("v3.7.4", 222),
    ("v3.8.0", 265),
]

# Scored AccuracyCoin tests, all passing, where the count is recorded:
# crates/rustynes-test-harness/tests/accuracycoin.rs and docs/STATUS.md.
ACCURACYCOIN = [
    ("v1.0.0", 139),
    ("v2.0.3", 141),  # first shipped 141/141 (STATUS "v2.0.3 Harbor"; v2.0.1-v2.0.2: 139/141)
    ("v2.6.18", 144),
    ("v3.1.0", 146),
    ("v3.6.2", 147),
    ("v3.8.0", 147),
]

# Counts the older ROM overstated: its "Misaligned OAM behavior" fail path fell
# through to a pass, which the v3.1.0 re-sync showed (docs/STATUS.md, "Accuracy
# residuals"; CHANGELOG [3.1.0]: "every release that reported 144/144 (and
# 141/141 before it)"). v1.0.0's 139/139 ran the same older ROM, whose 139 tests
# already held "Misaligned OAM behavior" (v2.0.1 added only "ALE + Read" and
# "Hybrid Addresses"), so it is marked too. v3.1.0 is the first unmasked 100 %.
MASKED = {"v1.0.0", "v2.0.3", "v2.6.18"}

# Ghost race frame cost: docs/ghost-racing.md, "What it costs"
# (release build, Core i9-10850K, other work running).
RACE = [("Plain play", 4.4), ("Race with a ghost", 9.2)]
FRAME_BUDGET_MS = 16.6


def save(fig, stem):
    fig.tight_layout()
    P.save_light_dark(fig, HERE / stem)
    plt.close(fig)


def mark_current(ax, x, y):
    """The current release's point: orange-500, a size up, with an INK edge."""
    ax.plot([x], [y], "o", color=CURRENT, ms=7.5, mec=INK, mew=1.0, zorder=5)


def mapper_families():
    fig, ax = plt.subplots(figsize=(7.2, 3.0))
    labels = [v for v, _ in MAPPERS]
    counts = [c for _, c in MAPPERS]
    ax.step(range(len(counts)), counts, where="post", color=NEUTRAL, lw=2.6)
    ax.plot(range(len(counts)), counts, "o", color=NEUTRAL, ms=5)
    mark_current(ax, len(counts) - 1, counts[-1])
    for i, c in enumerate(counts):
        ax.annotate(
            str(c),
            (i, c),
            textcoords="offset points",
            xytext=(0, 6),
            ha="center",
            fontsize=8,
            color=INK,
        )
    ax.set_xticks(range(len(labels)), labels, rotation=45, ha="right")
    ax.set_ylabel("Mapper Families")
    ax.set_ylim(0, 300)
    ax.set_title("Mapper Families Supported, by Release", color=INK)
    save(fig, "mapper-families")


def accuracycoin():
    fig, ax = plt.subplots(figsize=(7.2, 2.6))
    labels = [v for v, _ in ACCURACYCOIN]
    counts = [c for _, c in ACCURACYCOIN]
    ax.step(range(len(counts)), counts, where="post", color=NEUTRAL, lw=2)
    ax.plot(range(len(counts)), counts, "o", color=NEUTRAL, ms=4)
    mark_current(ax, len(counts) - 1, counts[-1])
    for i, c in enumerate(counts):
        star = "*" if labels[i] in MASKED else ""
        ax.annotate(
            f"{c}/{c}{star}",
            (i, c),
            textcoords="offset points",
            xytext=(0, 6),
            ha="center",
            fontsize=8,
            color=INK,
        )
    ax.set_xticks(range(len(labels)), labels)
    ax.set_ylim(130, 152)
    ax.set_ylabel("Scored Tests\n(All Reported Passing)")
    ax.set_title("AccuracyCoin: Scored Tests Passing as the Catalog Grew", color=INK)
    ax.text(
        0.99,
        0.04,
        "* as reported then: the older ROM passed one failing test"
        " (Misaligned OAM behavior) by mistake.   y axis starts at 130",
        transform=ax.transAxes,
        ha="right",
        fontsize=7,
        color=P.INK_SOFT,
    )
    save(fig, "accuracycoin-catalog")


def race_cost():
    fig, ax = plt.subplots(figsize=(7.2, 1.9))
    names = [n for n, _ in RACE]
    ms = [m for _, m in RACE]
    ax.barh(names, ms, color=[MUTED, R["purple"][500]], height=0.5)  # the race: a frontend feature
    ax.axvline(FRAME_BUDGET_MS, color=R["gray"][700], ls="--", lw=1)  # a reference line
    ax.text(
        FRAME_BUDGET_MS - 0.2,
        0.5,
        "one NTSC frame:\n16.6 ms",
        ha="right",
        va="center",
        fontsize=8,
        color=INK,
    )
    for i, m in enumerate(ms):
        ax.text(m + 0.2, i, f"{m} ms", va="center", fontsize=8, color=INK)
    ax.set_xlim(0, 18)
    ax.set_xlabel("Processor Time per Frame (ms)")
    ax.set_title("A Ghost Is a Second Console: Processor Time per Frame", color=INK, pad=8)
    save(fig, "race-frame-cost")


if __name__ == "__main__":
    mapper_families()
    accuracycoin()
    race_cost()
