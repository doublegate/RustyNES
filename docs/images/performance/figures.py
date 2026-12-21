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
import re

import matplotlib

matplotlib.use("svg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.lines import Line2D  # noqa: E402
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


HERE = Path(__file__).resolve().parent  # figures and data sit beside this script
P = _palette()
P.apply_matplotlib_style(plt.rcParams["svg.hashsalt"])
R = P.RAMP

INK = P.INK

# Release comparisons (STYLE.md, "Plots"): the earlier release orange-200, the
# current one orange-500, each with a thin INK edge.
CURRENT = R["orange"][500]
PREVIOUS = R["orange"][200]
EDGE = {"edgecolor": INK, "linewidth": 0.6}


def rows(name):
    with open(HERE / name, newline="") as f:
        return list(csv.DictReader(line for line in f if not line.startswith("#")))


def save(fig, stem, tight=True):
    if tight:
        fig.tight_layout()
    P.save_light_dark(fig, HERE / stem)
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
    ax.set_xlabel("Share of a Frame (%), by Source File")
    ax.set_title("Where a Frame Goes (v2.3.1, nestest, 1500 frames)", color=INK)
    save(fig, "frame-breakdown")


def counters():
    data = rows("counters-v380.csv")
    names = [r["workload"] for r in data]
    old = [int(r["v3.7.6"]) / 1e6 for r in data]
    new = [int(r["v3.8.0"]) / 1e6 for r in data]
    chg = [float(r["change_percent"]) for r in data]
    fig, ax = plt.subplots(figsize=(7.2, 3.0))
    y = range(len(names))
    h = 0.38
    ax.barh([i - h / 2 for i in y], old, height=h, color=PREVIOUS, label="v3.7.6", **EDGE)
    ax.barh([i + h / 2 for i in y], new, height=h, color=CURRENT, label="v3.8.0", **EDGE)
    for i, (n, c) in enumerate(zip(new, chg)):
        ax.text(n + 0.4, i + h / 2, f"+{c:.2f}%", va="center", fontsize=8, color=INK)
    ax.set_yticks(list(y), names)
    ax.invert_yaxis()
    ax.set_xlim(0, 60)
    ax.set_xlabel("User-Mode Instructions per Frame (Millions)")
    ax.set_title("v3.8.0 Against v3.7.6: Instructions per Frame", color=INK)
    ax.legend(loc="upper center", bbox_to_anchor=(0.5, -0.22), ncol=2, frameon=False, fontsize=8)
    save(fig, "counters-v380")


def lock_waits():
    data = rows("lock-waits-799.csv")
    names = [r["case"] for r in data]
    lo = [float(r["low_seconds"]) for r in data]
    hi = [float(r["high_seconds"]) for r in data]
    fig, ax = plt.subplots(figsize=(7.2, 2.9))
    # Before the change orange-200; the hand-over (the change) orange-500.
    colors = [PREVIOUS] * (len(data) - 1) + [CURRENT]
    ax.barh(names, hi, color=colors, height=0.55, log=True, **EDGE)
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
    ax.set_xlabel("Longest Wait for One Emulator Lock (Log Scale)")
    # Centred over the whole figure: the case names on the left are long.
    fig.suptitle(
        "The Window's Wait for the Emulator Lock (#799)", color=INK, fontweight="bold", fontsize=10
    )
    save(fig, "lock-waits-799")


# Board names the sweep's extreme points may carry in their label; any other
# mapper is labelled by its number alone. The label itself comes from the data
# (the CSV's workload column), so a re-measured sweep labels its own extremes.
BOARD_NAMES = {1: "MMC1", 4: "MMC3", 5: "MMC5", 9: "MMC2", 10: "MMC4", 85: "VRC7"}


def workload_label(workload: str) -> str:
    """'m1.0' -> 'MMC1 (mapper 1)', 'm107.0' -> 'mapper 107', 'm4.1' -> 'mapper 4.1'."""
    m = re.fullmatch(r"m(\d+)\.(\d+)(.*)", workload)
    if not m:
        return workload
    number = m.group(1) + ("" if m.group(2) == "0" else f".{m.group(2)}") + m.group(3)
    # A board name only for submapper 0: a submapper can be another board
    # (mapper 4.1 is the MMC6), so it gets the number alone.
    name = BOARD_NAMES.get(int(m.group(1))) if m.group(2) == "0" and not m.group(3) else None
    return f"{name} (mapper {number})" if name else f"mapper {number}"


def mapper_sweep():
    """One dot per board workload, sorted: the v3.8.0 release tree's instruction change."""
    data = rows("mapper-sweep-v380.csv")
    pts = []
    for r in data:
        old, new = float(r["instructions_v3.7.6"]), float(r["instructions_v3.8.0"])
        if old < 10_000:  # halts at once in both builds: a percentage means nothing
            continue
        pts.append((100 * (new / old - 1), r["picture"], r["workload"]))
    pts.sort()
    fig, ax = plt.subplots(figsize=(7.2, 3.3))
    # The v3.8.0 change, point by point: orange-500 with an INK edge; a board
    # whose final picture differs is a hollow diamond with an orange-500 edge.
    for pic, marker, face, line, label in (
        ("same", "o", CURRENT, INK, "Same Final Picture in Both"),
        ("differs", "D", P.PAPER, CURRENT, "Different Final Picture"),
    ):
        xs = [i for i, p in enumerate(pts) if p[1] == pic]
        ax.scatter(
            xs,
            [pts[i][0] for i in xs],
            s=16 if pic == "same" else 22,
            marker=marker,
            facecolor=face,
            edgecolor=line,
            linewidth=0.5 if pic == "same" else 1.0,
            zorder=3,
            label=f"{label} ({len(xs)})",
        )
    med = sorted(p[0] for p in pts)[len(pts) // 2]
    ax.axhline(med, color=R["gray"][500], linewidth=0.8, linestyle="--", zorder=1)
    ax.text(
        2,
        med + 0.07,
        f"median +{med:.2f}%",
        fontsize=8,
        color=P.INK_SOFT,
        va="bottom",
        bbox={"boxstyle": "square,pad=0.15", "facecolor": P.PAPER, "edgecolor": "none"},
        zorder=2,
    )
    ax.axhline(0, color=P.INK_SOFT, linewidth=0.6, zorder=1)
    lo, hi = pts[0], pts[-1]
    ax.annotate(
        f"{workload_label(lo[2])} {lo[0]:+.2f}%",
        (0, lo[0]),
        xytext=(14, lo[0] + 0.02),
        fontsize=8,
        color=INK,
        va="center",
        arrowprops={
            "arrowstyle": "-",
            "color": R["gray"][500],
            "lw": 0.7,
            "shrinkA": 2,
            "shrinkB": 4,
        },
    )
    ax.annotate(
        f"{workload_label(hi[2])} {hi[0]:+.2f}%",
        (len(pts) - 1, hi[0]),
        xytext=(len(pts) - 62, hi[0] + 0.05),
        fontsize=8,
        color=INK,
        va="center",
        arrowprops={
            "arrowstyle": "-",
            "color": R["gray"][500],
            "lw": 0.7,
            "shrinkA": 2,
            "shrinkB": 4,
        },
    )
    ax.set_xlim(-4, len(pts) + 3)
    ax.set_ylim(-0.9, 1.5)
    ax.set_xticks([])
    ax.yaxis.set_major_formatter(FuncFormatter(lambda v, _: f"{v:+.1f}%"))
    ax.grid(axis="y", linewidth=0.5)
    ax.set_axisbelow(True)
    ax.set_xlabel(f"{len(pts)} Board Workloads, Sorted by Change")
    ax.set_ylabel("Change in Instructions per Frame")
    ax.set_title("v3.8.0 Against v3.7.6, One Dump per Mapper Key")
    ax.legend(loc="upper left", frameon=False, fontsize=8)
    save(fig, "mapper-sweep-v380")


def cycles_runs():
    """Every timed run, against the v3.7.6 median of the same pair: the spread hides the change."""
    data = rows("cycles-runs-v380.csv")
    work = ["nestest", "flowing_palette", "nestest_fast", "flowing_palette_fast"]
    pairs = [("v3.7.6", "v3.8.0", "plain"), ("v3.7.6 aligned", "v3.8.0 aligned", "aligned")]

    def runs(w, b, col):
        return [float(r[col]) for r in data if r["workload"] == w and r["build"] == b]

    def median(xs):
        s = sorted(xs)
        n = len(s)
        return s[n // 2] if n % 2 else (s[n // 2 - 1] + s[n // 2]) / 2

    fig, ax = plt.subplots(figsize=(7.2, 4.4))
    old_c, new_c = PREVIOUS, CURRENT
    change = R["purple"][500]  # the instruction change: a reference, not a release
    ticks, labels = [], []
    y = 0
    row = 0
    for w in work:
        for old_b, new_b, kind in pairs:
            if row % 2 == 0:  # faint bands, so each row's dots read as one row
                ax.axhspan(y - 0.5, y + 0.5, color=R["gray"][50], lw=0, zorder=0)
            row += 1
            ref = median(runs(w, old_b, "cycles"))
            o = [100 * (c / ref - 1) for c in runs(w, old_b, "cycles")]
            n = [100 * (c / ref - 1) for c in runs(w, new_b, "cycles")]
            ins = 100 * (
                median(runs(w, new_b, "instructions")) / median(runs(w, old_b, "instructions")) - 1
            )
            ax.scatter(
                o,
                [y + 0.17] * len(o),
                s=14,
                color=old_c,
                edgecolor=CURRENT,
                linewidth=0.5,
                zorder=3,
            )
            ax.scatter(
                n,
                [y - 0.17] * len(n),
                s=14,
                color=new_c,
                edgecolor=INK,
                linewidth=0.5,
                zorder=3,
            )
            ax.plot([median(n)] * 2, [y - 0.36, y + 0.02], color=INK, linewidth=2.0, zorder=4)
            ax.plot([ins] * 2, [y - 0.36, y + 0.36], color=change, linewidth=1.5, zorder=5)
            ticks.append(y)
            labels.append(f"{w}, {kind}")
            y += 1
        y += 0.4
    ax.axvline(0, color=P.INK_SOFT, linewidth=0.6, zorder=1)
    ax.set_yticks(ticks, labels, fontsize=8, family="monospace")
    ax.invert_yaxis()
    ax.set_xlim(-6, 15)
    ax.set_xticks([-5, 0, 5, 10, 15])
    ax.xaxis.set_major_formatter(FuncFormatter(lambda v, _: f"{v:+.0f}%"))
    ax.grid(axis="x", linewidth=0.5)
    ax.set_axisbelow(True)
    ax.set_xlabel("Cycles for 2,000 Frames, Against the v3.7.6 Median of the Same Pair")
    ax.set_title("Cycles, Ten Runs per Build at Load 4 to 8")
    handles = [
        Line2D(
            [],
            [],
            marker="o",
            linestyle="",
            color=old_c,
            markeredgecolor=CURRENT,
            label="v3.7.6 Runs",
        ),
        Line2D(
            [],
            [],
            marker="o",
            linestyle="",
            color=new_c,
            markeredgecolor=INK,
            label="v3.8.0 Runs",
        ),
        Line2D([], [], color=INK, linewidth=2.0, label="v3.8.0 Median"),
        Line2D([], [], color=change, linewidth=1.5, label="Instruction Change (Load-Free)"),
    ]
    ax.legend(
        handles=handles,
        loc="upper center",
        bbox_to_anchor=(0.35, -0.13),
        ncol=4,
        frameon=False,
        fontsize=8,
    )
    save(fig, "cycles-runs-v380")


if __name__ == "__main__":
    breakdown()
    counters()
    lock_waits()
    mapper_sweep()
    cycles_runs()
