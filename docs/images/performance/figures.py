#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the figures in docs/performance.md as SVG from the CSV files beside it.

Run from this directory: python3 figures.py   (needs matplotlib)

Each CSV names the section of docs/performance.md (or the commit) its numbers
come from. Nothing is measured or interpolated here. A frame-time-per-release
plot is deliberately not drawn: the document has one full like-for-like table
(the v2.7.0 core) and otherwise figures from different paths, builds and hosts.
"""

import csv

import matplotlib

matplotlib.use("svg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.ticker import FuncFormatter  # noqa: E402

plt.rcParams.update(
    {
        "font.family": "DejaVu Sans",
        "font.size": 9,
        "svg.fonttype": "none",
        "svg.hashsalt": "rustynes-performance",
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

ACCENT = R["gold"][500]  # the current release (STYLE.md, "Status marks")
MUTED = R["gray"][300]
BLUE = R["blue"][500]


def rows(name):
    with open(name, newline="") as f:
        return list(csv.DictReader(line for line in f if not line.startswith("#")))


def save(fig, name):
    fig.tight_layout()
    fig.savefig(name, metadata={"Date": None})
    plt.close(fig)


def breakdown():
    data = rows("frame-breakdown.csv")
    names = [r["subsystem"] for r in data]
    pct = [float(r["percent_of_frame"]) for r in data]
    fig, ax = plt.subplots(figsize=(7.2, 2.8))
    # Each row in its subject's color (STYLE.md); "std inlined" has none.
    subject = {"PPU": "blue", "APU": "green", "CPU": "red", "Bus": "lavender", "Mappers": "yellow"}
    colors = [R[subject.get(n.split()[0], "gray")][500] for n in names]
    ax.barh(names, pct, color=colors, height=0.55)
    for i, p in enumerate(pct):
        ax.text(p + 0.8, i, f"{p:g}%", va="center", fontsize=8, color=INK)
    ax.invert_yaxis()
    ax.set_xlim(0, 60)
    ax.set_xlabel("share of a frame (%), by source file")
    ax.set_title("Where a frame goes (v2.3.1, nestest, 1500 frames)", color=INK)
    save(fig, "frame-breakdown.svg")


def counters():
    data = rows("counters-v380.csv")
    names = [r["workload"] for r in data]
    old = [int(r["v3.7.6"]) / 1e6 for r in data]
    new = [int(r["v3.8.0"]) / 1e6 for r in data]
    chg = [float(r["change_percent"]) for r in data]
    fig, ax = plt.subplots(figsize=(7.2, 3.0))
    y = range(len(names))
    h = 0.38
    ax.barh([i - h / 2 for i in y], old, height=h, color=MUTED, label="v3.7.6")
    ax.barh([i + h / 2 for i in y], new, height=h, color=ACCENT, label="v3.8.0")
    for i, (n, c) in enumerate(zip(new, chg)):
        ax.text(n + 0.4, i + h / 2, f"+{c:.2f}%", va="center", fontsize=8, color=INK)
    ax.set_yticks(list(y), names)
    ax.invert_yaxis()
    ax.set_xlim(0, 60)
    ax.set_xlabel("user-mode instructions per frame (millions)")
    ax.set_title("v3.8.0 against v3.7.6: instructions per frame", color=INK)
    ax.legend(loc="upper center", bbox_to_anchor=(0.5, -0.22), ncol=2, frameon=False, fontsize=8)
    save(fig, "counters-v380.svg")


def lock_waits():
    data = rows("lock-waits-799.csv")
    names = [r["case"] for r in data]
    lo = [float(r["low_seconds"]) for r in data]
    hi = [float(r["high_seconds"]) for r in data]
    fig, ax = plt.subplots(figsize=(7.2, 2.9))
    colors = [MUTED] * (len(data) - 1) + [ACCENT]
    ax.barh(names, hi, color=colors, height=0.55, log=True)
    for i, (a, b) in enumerate(zip(lo, hi)):
        if b < 0.1:
            txt = f"{a * 1000:.2f} to {b * 1000:.1f} ms"
        elif a != b:
            txt = f"{a:.1f} to {b:.1f} s"
        else:
            txt = f"{b:.1f} s"
        ax.text(b * 1.25, i, txt, va="center", fontsize=8, color=INK)
    ax.invert_yaxis()
    ax.set_xlim(0.001, 200)
    ax.xaxis.set_major_formatter(FuncFormatter(lambda v, _: f"{v:g} s"))
    ax.set_xlabel("longest wait for one emulator lock (log scale)")
    ax.set_title("The window's wait for the emulator lock (#799)", color=INK)
    save(fig, "lock-waits-799.svg")


if __name__ == "__main__":
    breakdown()
    counters()
    lock_waits()
