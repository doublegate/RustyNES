#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the two figures in docs/scheduler.md as SVG.

Run from this directory: python3 figures.py   (needs matplotlib)

Every number comes from the code, not from measurement:
- dividers: NTSC 12/4, PAL 16/5, Dendy 15/5 (SystemBus cpu_div_cached /
  ppu_div_cached, crates/rustynes-core/src/bus.rs);
- the read and write splits: read_split / write_split in
  crates/rustynes-cpu/src/cpu.rs (pre = div/2 - 1 for a read, div/2 + 1 for a
  write), and the catch-up target master_clock - PPU_OFFSET (PPU_OFFSET = 1);
- a frame: 341 dots, 262 lines NTSC and 312 PAL/Dendy (PpuRegion), one dot
  fewer on an NTSC odd frame with rendering on.
"""

import matplotlib

matplotlib.use("svg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.patches import Rectangle  # noqa: E402
from matplotlib.ticker import FuncFormatter  # noqa: E402

plt.rcParams.update(
    {
        "font.family": "DejaVu Sans",
        "font.size": 9,
        "svg.fonttype": "none",
        "svg.hashsalt": "rustynes-scheduler",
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

ACCENT = P.LIGHT_LINE["lavender"]  # bus access: the bus
MUTED = R["gray"][300]
BLUE = R["red"][500]  # the CPU cycle

PPU_OFFSET = 1
REGIONS = {"NTSC": (12, 4), "PAL": (16, 5)}


def split(div, write):
    pre = div // 2 + PPU_OFFSET if write else div // 2 - PPU_OFFSET
    return pre, div - pre


def square(ax, y, period, end, label):
    xs, ys = [], []
    t, hi = 0, True
    while t < end:
        xs += [t, min(t + period / 2, end)]
        ys += [y + (0.3 if hi else 0)] * 2
        t += period / 2
        hi = not hi
    ax.step(xs, ys, where="post", color=INK, lw=0.8)
    ax.text(-0.6, y + 0.15, label, ha="right", va="center", fontsize=8, color=INK)


def timing():
    fig, axes = plt.subplots(1, 2, figsize=(10.0, 3.6), sharey=True)
    for ax, (name, (div, pdiv)) in zip(axes, REGIONS.items()):
        end = 2 * div
        # Rows, top to bottom.
        y_mc, y_cpu, y_acc, y_ppu, y_tgt = 4.0, 3.0, 2.2, 1.2, 0.3
        square(ax, y_mc, 1, end, "master clock")
        for i, write in enumerate([False, True]):
            x0 = i * div
            pre, _ = split(div, write)
            kind = "write" if write else "read"
            ax.add_patch(Rectangle((x0, y_cpu), div, 0.5, fc=R["red"][50], ec=BLUE, lw=1.2))
            ax.text(
                x0 + div / 2,
                y_cpu + 0.25,
                f"CPU {kind} cycle ({div} mc)",
                ha="center",
                va="center",
                fontsize=8,
                color=R["red"][700],  # red text on the red-50 tint
            )
            ax.plot([x0 + pre] * 2, [y_acc, y_acc + 0.45], color=ACCENT, lw=2)
            ax.text(
                x0 + pre, y_acc + 0.55, f"{kind} at {pre}", ha="center", fontsize=8, color=ACCENT
            )
            for t in (x0 + pre - PPU_OFFSET, x0 + div - PPU_OFFSET):
                ax.plot([t, t], [y_tgt, y_tgt + 0.4], color=INK, ls="--", lw=0.8)
                ax.plot(t, y_tgt + 0.4, "v", color=INK, ms=4)
        ax.text(-0.6, y_cpu + 0.25, "CPU", ha="right", va="center", fontsize=8, color=INK)
        ax.text(-0.6, y_acc + 0.2, "bus access", ha="right", va="center", fontsize=8, color=INK)
        ax.text(
            -0.6,
            y_tgt + 0.2,
            "PPU catch-up\nto mc - 1",
            ha="right",
            va="center",
            fontsize=8,
            color=INK,
        )
        # PPU dots: one box per dot.
        d = 0
        while d * pdiv < end:
            ax.add_patch(
                Rectangle(
                    (d * pdiv, y_ppu),
                    pdiv,
                    0.45,
                    fc=R["blue"][50] if d % 2 else R["blue"][200],
                    ec=MUTED,
                    lw=0.6,
                )
            )
            d += 1
        ax.text(
            -0.6,
            y_ppu + 0.22,
            f"PPU dots ({pdiv} mc)",
            ha="right",
            va="center",
            fontsize=8,
            color=INK,
        )
        ax.set_xlim(-0.2, end + 0.2)
        ax.set_ylim(0, 4.6)
        ax.set_yticks([])
        ax.spines["left"].set_visible(False)
        ax.set_xticks(range(0, end + 1, 2 if div == 12 else 4))
        ax.set_xlabel("Master Clocks from the Start of the Read Cycle")
        ratio = div / pdiv
        ax.set_title(
            f"{name}: CPU / {div}, PPU / {pdiv}  ({ratio:g} Dots per CPU Cycle)",
            color=INK,
            fontsize=9,
        )
    fig.tight_layout(w_pad=6)
    fig.subplots_adjust(left=0.11, wspace=0.32)
    P.save_light_dark(fig, HERE / "cycle-timing")
    plt.close(fig)


def frame_length():
    dots = 341
    rows = [
        ("NTSC, even frame", 262 * dots * 4, 12),
        ("NTSC, odd frame\n(2C02, rendering on)", (262 * dots - 1) * 4, 12),
        ("PAL", 312 * dots * 5, 16),
        ("Dendy", 312 * dots * 5, 15),
    ]
    fig, ax = plt.subplots(figsize=(7.2, 2.6))
    names = [r[0] for r in rows]
    mcs = [r[1] for r in rows]
    ax.barh(
        names,
        mcs,
        color=[R["lavender"][500]] * 2 + [R["lavender"][300]] * 2,  # timing: the bus
        height=0.55,
    )
    for i, (_, mc, div) in enumerate(rows):
        cpu = mc / div
        cpu_txt = f"{cpu:,.2f}".rstrip("0").rstrip(".")
        ax.text(
            mc + 6000, i, f"{mc:,} mc = {cpu_txt} CPU cycles", va="center", fontsize=8, color=INK
        )
    ax.invert_yaxis()
    ax.set_xlim(0, 830_000)
    ax.set_xlabel("Master Clocks per Frame")
    ax.set_title("A Frame's Length per Region and Parity", color=INK)
    ax.xaxis.set_major_formatter(FuncFormatter(lambda v, _: f"{int(v):,}"))
    fig.tight_layout()
    P.save_light_dark(fig, HERE / "frame-length")
    plt.close(fig)


if __name__ == "__main__":
    timing()
    frame_length()
