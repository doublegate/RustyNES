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


P = _palette()
P.apply_matplotlib_style(plt.rcParams["svg.hashsalt"])
R = P.RAMP

INK = P.INK

ACCENT = R["maroon"][500]  # on-die: the MiSTer core
MUTED = R["gray"][300]
SECOND = R["maroon"][300]  # off-die

# The release's bar: at least +0.20 ns setup and +0.10 ns hold on every clock,
# worst of the four timing corners. Sibling RustyNES.qsf, v3.8.0 seed table
# (commit 1037223, "pin seed 3 on the die and seed 8 off it for v3.8.0").
SETUP_BAR = 0.20
HOLD_BAR = 0.10

# The v3.8.0 release sweep, RTL 29cb60f, build date 261220, same source.
# (build, seed, setup ns, hold ns)
RELEASE_SWEEP = [
    ("on-die", 1, 0.368, 0.061),
    ("on-die", 11, -0.057, 0.107),
    ("on-die", 2, 0.216, 0.080),
    ("on-die", 3, 0.400, 0.108),
    ("off-die", 8, 0.240, 0.101),
]
PINNED = {("on-die", 3), ("off-die", 8)}
# Where each label sits, so none covers a study point.
# The two pinned labels sit in clear space, in data coordinates, joined to their
# point by a leader line that stops short of both the marker and the text.
PINNED_LABEL_AT = {
    ("on-die", 3): (0.60, 0.118),
    ("off-die", 8): (0.58, 0.093),
}
LABEL_AT = {
    ("on-die", 1): ((7, 5), "left"),
    ("on-die", 11): ((-8, -3), "right"),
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

# Fitter resources. v3.7.4/v3.7.5 builds: sibling README.md, the v3.7.4 bitstream
# table (v3.7.5 reused them). v3.8.0: sibling RustyNES.qsf seed table (ALMs,
# "M10K 476 on the die and 197 off it; DSP 37 and 52"). Device totals for the
# Cyclone V 5CSEBA6: 41,910 ALMs and 553 M10K blocks (sibling README.md and
# docs/rtl-subset-policy.md). No DSP total is recorded there, so DSP is a count.
DEVICE = {"ALMs": 41910, "M10K blocks": 553}
RESOURCES = {
    # build: {release: (ALMs, M10K, DSP)}
    "RustyNES (off-die)": {"v3.7.5": (33536, 184, 47), "v3.8.0": (29245, 197, 52)},
    "RustyNES_Lite (on-die)": {"v3.7.5": (30126, 470, 35), "v3.8.0": (24730, 476, 37)},
}


def save(fig, name):
    fig.tight_layout()
    fig.savefig(name, metadata={"Date": None})
    plt.close(fig)


def seed_sweep():
    fig, ax = plt.subplots(figsize=(7.2, 3.6))
    ax.fill_between([SETUP_BAR, 0.9], HOLD_BAR, 0.125, color=ACCENT, alpha=0.08, lw=0)
    ax.axvline(SETUP_BAR, color=MUTED, lw=1, ls="--")
    ax.axhline(HOLD_BAR, color=MUTED, lw=1, ls="--")
    ax.axvline(0.0, color=INK, lw=0.6)
    ax.scatter(
        [s for s, _ in STUDY_ON],
        [h for _, h in STUDY_ON],
        marker="o",
        facecolors="none",
        edgecolors=MUTED,
        s=28,
        label="Earlier Study, On-Die (RTL 3be4462)",
    )
    ax.scatter(
        [s for s, _ in STUDY_OFF],
        [h for _, h in STUDY_OFF],
        marker="s",
        facecolors="none",
        edgecolors=MUTED,
        s=26,
        label="Earlier Study, Off-Die",
    )
    for build, seed, setup, hold in RELEASE_SWEEP:
        marker = "o" if build == "on-die" else "s"
        color = ACCENT if build == "on-die" else SECOND
        pinned = (build, seed) in PINNED
        ax.scatter(
            [setup],
            [hold],
            marker=marker,
            color=color,
            s=70 if pinned else 36,
            edgecolors=INK if pinned else color,
            linewidths=1.4 if pinned else 0.5,
            zorder=3,
        )
        text = f"{build} seed {seed}" + (" (pinned)" if pinned else "")
        if pinned:
            ax.annotate(
                text,
                (setup, hold),
                textcoords="data",
                xytext=PINNED_LABEL_AT[(build, seed)],
                ha="left",
                va="center",
                arrowprops={
                    "arrowstyle": "-",
                    "color": MUTED,
                    "lw": 0.8,
                    "shrinkA": 4,
                    "shrinkB": 7,
                },
                fontsize=8,
                color=INK,
                fontweight="bold",
            )
            continue
        offset, align = LABEL_AT.get((build, seed), ((7, -3), "left"))
        ax.annotate(
            text,
            (setup, hold),
            textcoords="offset points",
            xytext=offset,
            ha=align,
            fontsize=8,
            color=INK,
            fontweight="bold" if pinned else "normal",
        )
    # Legend proxies for the release sweep.
    ax.scatter([], [], marker="o", color=ACCENT, s=36, label="v3.8.0 Sweep, On-Die")
    ax.scatter([], [], marker="s", color=SECOND, s=36, label="v3.8.0 Sweep, Off-Die")
    ax.text(
        0.215, 0.040, "release bar: setup +0.20 ns, hold +0.10 ns", fontsize=7, color=P.INK_SOFT
    )
    ax.set_xlim(-0.4, 0.9)
    ax.set_ylim(0.035, 0.125)
    ax.set_xlabel("Worst Setup Slack, Four Corners (ns)")
    ax.set_ylabel("Worst Hold Slack (ns)")
    ax.set_title("MiSTer core fitter seeds: timing slack per seed", color=INK)
    ax.legend(loc="lower left", bbox_to_anchor=(0.0, 0.14), fontsize=7, frameon=False)
    save(fig, "seed-sweep.svg")


def builds():
    fig, axes = plt.subplots(1, 3, figsize=(7.2, 2.9))
    metrics = [("ALMs", 0), ("M10K blocks", 1), ("DSP blocks", 2)]
    builds_ = list(RESOURCES)
    width = 0.36
    for ax, (name, idx) in zip(axes, metrics):
        for j, release in enumerate(("v3.7.5", "v3.8.0")):
            values = [RESOURCES[b][release][idx] for b in builds_]
            xs = [i + (j - 0.5) * width for i in range(len(builds_))]
            ax.bar(
                xs,
                values,
                width,
                color=MUTED if release == "v3.7.5" else ACCENT,
                label=release,
            )
            for x, v in zip(xs, values):
                # Inside the bar, upright to the bar, so neighbouring values
                # cannot run into each other whatever the font's width.
                ax.annotate(
                    f"{v:,}",
                    (x, v),
                    textcoords="offset points",
                    xytext=(0, -3),
                    ha="center",
                    va="top",
                    rotation=90,
                    fontsize=7,
                    color="white" if release == "v3.8.0" else INK,
                )
        if name in DEVICE:
            ax.axhline(DEVICE[name], color=INK, lw=0.8, ls=":")
            ax.text(
                1.5,
                DEVICE[name] * 1.015,
                f"device: {DEVICE[name]:,}",
                ha="right",
                va="bottom",
                fontsize=6.5,
                color=INK,
            )
            ax.set_ylim(0, DEVICE[name] * 1.12)
        else:
            ax.set_ylim(0, 62)
        ax.set_xticks(range(len(builds_)), ["off-die", "on-die\n(Lite)"])
        ax.set_title(name, color=INK, fontsize=9)
    handles, labels = axes[0].get_legend_handles_labels()
    fig.suptitle(
        "MiSTer Core: The Two Builds' Fitter Resources", color=INK, fontsize=10, x=0.02, ha="left"
    )
    fig.legend(handles, labels, loc="upper right", ncol=2, fontsize=7.5, frameon=False)
    save(fig, "builds.svg")


if __name__ == "__main__":
    seed_sweep()
    builds()
