#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the two plots in docs/mister.md as SVG.

Run from this directory: python3 plots.py
Needs matplotlib. The numbers are copied from the MiSTer core's own records
(the sibling repository, doublegate/RustyNES_MiSTer) and each list names its
source; nothing is measured here. They are Quartus report figures, which
ADR 0040 places outside the HDL firewall.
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
        "svg.hashsalt": "rustynes-mister",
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

# Release comparisons take the orange ramp (STYLE.md, "Plots"): the earlier
# release orange-200, the current one orange-500, with thin INK edges. The
# earlier seed study is context: hollow gray-500.
CURRENT = R["orange"][500]
PREVIOUS = R["orange"][200]
REGION = R["orange"][50]  # where both halves of the release bar are met
MUTED = R["gray"][500]
RULE = R["gray"][700]  # reference lines: gray-700 dashed

# The release's bar: at least +0.20 ns setup and +0.10 ns hold on every clock,
# worst of the four timing corners. Sibling RustyNES.qsf, v3.8.2 seed table.
SETUP_BAR = 0.20
HOLD_BAR = 0.10

# The v3.8.2 release sweep, RTL 666a843, build date 261226, same source: seed 1,
# which v3.8.1 pinned, and on upwards until a build met the bar.
# (build, seed, setup ns, hold ns)
RELEASE_SWEEP = [
    ("on-die", 1, 0.155, 0.095),
    ("on-die", 2, 0.315, 0.098),
    ("on-die", 3, -0.231, 0.068),
    ("on-die", 4, 0.025, 0.098),
    ("on-die", 5, -0.094, 0.080),
    ("on-die", 6, 0.328, 0.069),
    ("on-die", 7, 0.419, 0.098),
    ("on-die", 8, 0.230, 0.079),
    ("on-die", 9, 0.022, 0.099),
    ("on-die", 10, 0.279, 0.117),
    ("off-die", 1, 0.009, 0.041),
    ("off-die", 2, 0.280, 0.078),
    ("off-die", 3, -0.019, 0.050),
    ("off-die", 4, -0.094, 0.062),
    ("off-die", 5, -0.270, 0.118),
    ("off-die", 6, 0.001, 0.095),
    ("off-die", 7, -0.478, 0.106),
    ("off-die", 8, 0.327, 0.116),
]
PINNED = {("on-die", 10), ("off-die", 8)}
# Labels that would touch a point or another label: offset points, alignment.
LABEL_OFFSET = {
    ("on-die", 1): (0, 7, "center"),
    ("on-die", 2): (0, -13, "center"),
    ("on-die", 4): (-7, -10, "right"),
    ("on-die", 5): (0, 7, "center"),
    ("on-die", 7): (0, 7, "center"),
    ("on-die", 8): (7, 3, "left"),
    ("on-die", 9): (-7, 4, "right"),
    ("off-die", 5): (7, -3, "left"),
    ("off-die", 7): (0, 7, "center"),
}
# The earlier eight-seed study of RTL 3be4462 (v3.8.0 entry item E1, superseded),
# seeds 1-8 in order, same source.
STUDY_ON = [
    (0.525, 0.078),
    (0.158, 0.083),
    (0.458, 0.090),
    (0.285, 0.114),
    (-0.007, 0.115),
    (0.027, 0.091),
    (0.442, 0.111),
    (0.441, 0.052),
]
STUDY_OFF = [
    (0.257, 0.090),
    (0.443, 0.104),
    (0.440, 0.113),
    (-0.337, 0.045),
    (0.401, 0.117),
    (0.241, 0.083),
    (0.082, 0.109),
    (0.447, 0.104),
]

# Fitter resources: the Fitter summaries of the two shipped compiles of each
# release. Device totals for the
# Cyclone V 5CSEBA6: 41,910 ALMs and 553 M10K blocks (sibling README.md and
# docs/rtl-subset-policy.md). No DSP total is recorded there, so DSP is a count.
DEVICE = {"ALMs": 41910, "M10K blocks": 553}
RESOURCES = {
    # build: {release: (ALMs, M10K, DSP)}
    "RustyNES (off-die)": {"v3.8.1": (27815, 197, 52), "v3.8.2": (28481, 197, 52)},
    "RustyNES_Lite (on-die)": {"v3.8.1": (24334, 476, 37), "v3.8.2": (24274, 476, 37)},
}


def save(fig, stem):
    fig.tight_layout()
    P.save_light_dark(fig, HERE / stem)
    plt.close(fig)


# Where each sweep label sits, so none covers a point (offset points, alignment);
# the pinned seed's label sits in clear space (data coordinates).
PANEL_LABEL_AT = {"on-die": (0.27, 0.131), "off-die": (0.32, 0.131)}


def seed_sweep():
    # Two panels, one per build, as the sibling's own seed-sweep figure draws them.
    fig, axes = plt.subplots(1, 2, figsize=(9.0, 4.6), sharey=True)
    panels = [
        (axes[0], "On-Die Build (RustyNES_Lite)", STUDY_ON, "on-die"),
        (axes[1], "Off-Die Build (RustyNES)", STUDY_OFF, "off-die"),
    ]
    for ax, title, study, build in panels:
        ax.fill_between([SETUP_BAR, 0.75], HOLD_BAR, 0.14, color=REGION, lw=0, zorder=0)
        ax.axhline(0, color=P.INK_SOFT, lw=0.6)
        ax.axvline(0, color=P.INK_SOFT, lw=0.6)
        ax.axvline(SETUP_BAR, color=RULE, lw=0.8, ls="--")
        ax.axhline(HOLD_BAR, color=RULE, lw=0.8, ls="--")
        ax.scatter(
            [s for s, _ in study],
            [h for _, h in study],
            s=30,
            facecolors=P.PAPER,
            edgecolors=MUTED,
            linewidths=1.2,
            zorder=3,
        )
        for b, seed, setup, hold in RELEASE_SWEEP:
            if b != build:
                continue
            pinned = (b, seed) in PINNED
            ax.scatter(
                [setup],
                [hold],
                s=82 if pinned else 40,
                color=CURRENT,
                edgecolors=INK,
                linewidths=1.5 if pinned else 0.6,
                zorder=4,
            )
            if pinned:
                ax.annotate(
                    f"Seed {seed} (Pinned)",
                    (setup, hold),
                    xytext=PANEL_LABEL_AT[build],
                    textcoords="data",
                    fontsize=9,
                    color=INK,
                    fontweight="bold",
                    arrowprops={
                        "arrowstyle": "-",
                        "color": MUTED,
                        "lw": 0.8,
                        "shrinkA": 2,
                        "shrinkB": 6,
                    },
                )
            else:
                left = setup < 0  # left of the zero line, so the label cannot cross it
                dx, dy, ha = LABEL_OFFSET.get(
                    (b, seed), (-8 if left else 7, -12, "right" if left else "left")
                )
                ax.annotate(
                    f"Seed {seed}",
                    (setup, hold),
                    xytext=(dx, dy),
                    textcoords="offset points",
                    fontsize=8,
                    color=P.INK_SOFT,
                    ha=ha,
                )
        ax.set_title(title, fontsize=10)
        ax.set_xlim(-0.60, 0.75)
        ax.set_ylim(0.0, 0.14)
        ax.set_xlabel("Worst Setup Slack, Four Corners (ns)")
    axes[0].set_ylabel("Worst Hold Slack (ns)")
    handles = [
        Line2D(
            [],
            [],
            ls="",
            marker="o",
            mfc=P.PAPER,
            mec=MUTED,
            mew=1.2,
            label="Earlier Study, RTL 3be4462, Seeds 1-8",
        ),
        Line2D(
            [],
            [],
            ls="",
            marker="o",
            mfc=CURRENT,
            mec=INK,
            mew=0.6,
            label="v3.8.2 Release Sweep, RTL 666a843",
        ),
        Line2D([], [], ls="", marker="o", ms=9, mfc=CURRENT, mec=INK, mew=1.5, label="Pinned Seed"),
        Line2D(
            [],
            [],
            ls="--",
            color=RULE,
            lw=0.8,
            label="Release Bar: Setup +0.20 ns, Hold +0.10 ns (Shaded: Both Met)",
        ),
    ]
    fig.legend(
        handles=handles,
        loc="lower center",
        ncol=2,
        frameon=False,
        fontsize=8,
        bbox_to_anchor=(0.5, -0.01),
    )
    fig.suptitle(
        "MiSTer Core Fitter Seeds: Worst Slack over Every Clock and Corner",
        fontsize=10.5,
        fontweight="bold",
        color=INK,
    )
    fig.tight_layout(rect=(0, 0.12, 1, 0.95))
    P.save_light_dark(fig, HERE / "seed-sweep")
    plt.close(fig)


def builds():
    fig, axes = plt.subplots(1, 3, figsize=(7.2, 3.0))
    metrics = [("ALMs", 0), ("M10K Blocks", 1), ("DSP Blocks", 2)]
    builds_ = list(RESOURCES)
    width = 0.36
    for ax, (name, idx) in zip(axes, metrics):
        key = {"M10K Blocks": "M10K blocks"}.get(name, name)
        top = DEVICE[key] * 1.16 if key in DEVICE else 64
        for j, release in enumerate(("v3.8.1", "v3.8.2")):
            values = [RESOURCES[b][release][idx] for b in builds_]
            xs = [i + (j - 0.5) * width for i in range(len(builds_))]
            ax.bar(
                xs,
                values,
                width,
                color=PREVIOUS if release == "v3.8.1" else CURRENT,
                edgecolor=INK,
                linewidth=0.6,
                label=release,
            )
            for x, v in zip(xs, values):
                # Above the bar, level, in INK.
                ax.annotate(
                    f"{v:,}",
                    (x, v),
                    textcoords="offset points",
                    xytext=(0, 2),
                    ha="center",
                    va="bottom",
                    fontsize=6.3,
                    color=INK,
                )
        if key in DEVICE:
            ax.axhline(DEVICE[key], color=P.INK_SOFT, lw=0.8, ls=":")
            ax.text(
                1.55,
                DEVICE[key] * 1.025,
                f"device: {DEVICE[key]:,}",
                ha="right",
                va="bottom",
                fontsize=6.5,
                color=P.INK_SOFT,
            )
        ax.set_ylim(0, top)
        ax.set_xticks(range(len(builds_)), ["Off-Die", "On-Die\n(Lite)"])
        ax.set_title(name, color=INK, fontsize=9)
    handles, labels = axes[0].get_legend_handles_labels()
    fig.suptitle(
        "MiSTer Core: The Two Builds' Fitter Resources",
        color=INK,
        fontsize=10,
        fontweight="bold",
    )
    fig.legend(handles, labels, loc="upper right", ncol=2, fontsize=7.5, frameon=False)
    save(fig, "builds")


if __name__ == "__main__":
    seed_sweep()
    builds()
