#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the two figures in docs/ppu-2c02.md as SVG.

Run from this directory: python3 plots.py
Needs matplotlib. Nothing is measured here: every dot and scanline number is
copied from docs/ppu-2c02.md ("Frame structure", "Per-dot fetch sequencing",
"Sprite evaluation", "Loopy v / t / x / w"), which follows
crates/rustynes-ppu/src/ppu.rs ($2005 / $2006 writes at `cpu_write_register`).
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
        "svg.hashsalt": "rustynes-ppu-2c02",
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

# All PPU, all blue (STYLE.md): long spans take the 200 tint with dark text,
# short strong marks (vblank, the sprite slots) the 500 with white text. No 700 fills.
ACCENT = R["blue"][500]  # short strong spans: vblank, the sprite fetch slots
AREA = R["blue"][200]  # long spans: visible lines, pixels out, background fetches
EVAL = R["blue"][300]  # sprite evaluation and its OAMADDR reset
MUTED = R["gray"][300]
BLUE = R["blue"][500]  # coarse X increments (thin marks)
TEXT_BLUE = R["blue"][700]  # blue text on the paper
PALE = R["gray"][50]
ON_TINT = P.INK_ON_TINT  # text on a tint keeps dark in the dark version


def save(fig, stem):
    P.save_light_dark(fig, stem)
    plt.close(fig)
    # Strip the trailing spaces matplotlib leaves, so the pre-commit hook passes.
    for name in (f"{stem}-light.svg", f"{stem}-dark.svg"):
        with open(name, encoding="utf-8") as f:
            lines = [line.rstrip() for line in f]
        with open(name, "w", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")


def bar(ax, y, x0, x1, color, label, h=0.62, text_color="white", fs=7.5):
    """One labelled span covering dots x0..=x1 on lane y."""
    ax.add_patch(Rectangle((x0 - 0.5, y - h / 2), x1 - x0 + 1, h, color=color, lw=0))
    if label:
        ax.text(
            (x0 + x1) / 2,
            y,
            label,
            ha="center",
            va="center",
            fontsize=fs,
            color=text_color,
        )


def frame_timing():
    fig, (top, bot) = plt.subplots(
        2,
        1,
        figsize=(8.2, 5.4),
        gridspec_kw={"height_ratios": [1.0, 2.3], "hspace": 0.55},
    )

    # Panel A: the NTSC frame, scanline by scanline (to scale on x).
    # docs/ppu-2c02.md, "Frame structure".
    top.set_xlim(-2, 264)
    top.set_yticks([])
    top.spines["left"].set_visible(False)
    bar(top, 0, 0, 239, AREA, "visible lines 0-239: pixels out", h=0.8, text_color=ON_TINT)
    bar(top, 0, 240, 240, MUTED, "", h=0.8)
    bar(top, 0, 241, 260, ACCENT, "vblank", h=0.8, fs=7)
    bar(top, 0, 261, 261, EVAL, "", h=0.8)
    for x, txt, tx, ty in [
        (240, "240: post-render (idle)", 212, 0.95),
        (261, "261: pre-render", 266, 0.95),
        (241, "241, dot 1: VBL flag set (this model raises /NMI at dot 3)", 236, -0.95),
    ]:
        top.annotate(
            txt,
            (x, 0.42 if ty > 0 else -0.42),
            xytext=(tx, ty),
            ha="right",
            va="center",
            fontsize=7.5,
            color=INK,
            arrowprops={"arrowstyle": "-", "color": INK, "lw": 0.6, "shrinkA": 5, "shrinkB": 2},
        )
    top.set_ylim(-1.25, 1.25)
    top.set_xticks([0, 60, 120, 180, 240, 261])
    top.set_xlabel("Scanline (NTSC: 262 lines of 341 dots; PAL and Dendy: 312)")
    top.set_title(
        "A. One NTSC Frame: The Pre-Render Line Drops Dot 340 on Every Second Frame"
        " with Rendering On",
        color=INK,
        fontsize=8.4,
        loc="left",
    )

    # Panel B: one rendered line, dot by dot (visible lines and pre-render).
    # docs/ppu-2c02.md, "Per-dot fetch sequencing" and "Sprite evaluation".
    lanes = {
        "pixels out": 3,
        "PPU bus fetches": 2,
        "sprite evaluation": 1,
        "v register": 0,
    }
    bot.set_xlim(-6, 346)
    bot.set_ylim(-0.7, 3.6)
    bot.set_yticks(list(lanes.values()), list(lanes.keys()))
    bot.tick_params(axis="y", length=0)
    bot.spines["left"].set_visible(False)

    bar(
        bot,
        3,
        1,
        256,
        AREA,
        "dots 1-256: one pixel per dot (not on pre-render)",
        text_color=ON_TINT,
    )

    bar(bot, 2, 0, 0, MUTED, "")
    bar(
        bot,
        2,
        1,
        256,
        AREA,
        "32 tiles x (NT, AT, pattern lo, pattern hi), 2 dots each",
        text_color=ON_TINT,
    )
    bar(bot, 2, 257, 320, ACCENT, "8 sprite slots")
    bar(bot, 2, 321, 336, AREA, "")
    bar(bot, 2, 337, 340, MUTED, "", fs=6)

    bar(bot, 1, 1, 64, MUTED, "clear OAM2", text_color=ON_TINT, fs=7)
    bar(
        bot,
        1,
        65,
        256,
        EVAL,
        "evaluate the next line's sprites (OAMADDR seeds at 65)",
        text_color=ON_TINT,
    )
    bar(bot, 1, 257, 320, EVAL, "OAMADDR = 0", text_color=ON_TINT, fs=7)

    # v updates: coarse X every 8 dots of the fetch windows, fine/coarse Y at
    # 256, horizontal bits from t at 257, vertical bits 280-304 (pre-render).
    for d in list(range(8, 257, 8)) + [328, 336]:
        bot.plot([d, d], [-0.28, 0.28], color=BLUE, lw=0.9)
    bot.plot([256, 256], [-0.38, 0.38], color=INK, lw=1.6)
    bot.plot([257, 257], [-0.38, 0.38], color=R["blue"][300], lw=1.6)
    bar(bot, 0, 280, 304, PALE, "", h=0.5)
    bot.text(
        292,
        0.0,
        "280-304\npre-render:\nvert(v)=vert(t)",
        ha="center",
        va="center",
        fontsize=6,
        color=INK,  # on the gray-50 band, which turns dark in the dark version
    )

    note_y = -0.62
    bot.text(128, note_y, "coarse X +1 every 8 dots", ha="center", fontsize=7, color=TEXT_BLUE)
    bot.text(250, note_y, "Y +1 at 256;  hori(v)=hori(t) at 257", ha="left", fontsize=7, color=INK)
    bot.text(
        342,
        2.45,
        "321-336: the next line's first 2 tiles\n337-340: 2 nametable reads",
        ha="right",
        va="bottom",
        fontsize=6.5,
        color=INK,
    )

    bot.set_xticks([0, 64, 128, 192, 256, 320, 340])
    bot.tick_params(axis="x", labelsize=7)
    bot.set_xlabel("Dot (PPU Clock) Within the Line")
    bot.set_title(
        "B. One Rendered Line: What the PPU Does on Each Dot",
        color=INK,
        fontsize=9,
        loc="left",
    )
    fig.subplots_adjust(left=0.15, right=0.98, top=0.93, bottom=0.10)
    save(fig, "frame-timing")


def loopy_registers():
    """The 15-bit v / t layout and which register writes fill which bits."""
    fig, ax = plt.subplots(figsize=(8.2, 3.3))
    ax.set_xlim(-3.2, 15.4)
    ax.set_ylim(-3.3, 2.2)
    ax.axis("off")

    fields = [  # (high bit, low bit, name, colour) for v and t
        (14, 12, "fine Y", EVAL),
        (11, 10, "nametable", ACCENT),
        (9, 5, "coarse Y", AREA),
        (4, 0, "coarse X", ACCENT),
    ]

    def col(bit):  # bit 14 on the left
        return 14 - bit

    for hi, lo, name, colour in fields:
        x0 = col(hi)
        w = hi - lo + 1
        ax.add_patch(Rectangle((x0, 0), w, 1, facecolor=colour, edgecolor=P.PAPER, lw=1.5))
        ax.text(
            x0 + w / 2,
            0.5,
            name,
            ha="center",
            va="center",
            color=ON_TINT if colour in (AREA, EVAL) else "white",
            fontsize=8,
        )
    for b in range(15):
        ax.text(
            col(b) + 0.5, 1.15, str(b), ha="center", va="bottom", fontsize=6.5, color=P.INK_SOFT
        )
    ax.text(-0.3, 0.5, "v and t\n(15 bits)", ha="right", va="center", fontsize=8, color=INK)

    # x and w beside them.
    ax.add_patch(Rectangle((0, -1.15), 3, 0.7, facecolor=ACCENT, edgecolor=P.PAPER))
    ax.text(1.5, -0.8, "x: fine X (3 bits)", ha="center", va="center", color="white", fontsize=7.5)
    ax.add_patch(Rectangle((3.4, -1.15), 1, 0.7, facecolor=MUTED, edgecolor=P.PAPER))
    ax.text(3.9, -0.8, "w", ha="center", va="center", color=ON_TINT, fontsize=8)
    ax.text(
        4.6,
        -0.8,
        "write toggle: 0 = first write next, 1 = second; a \\$2002 read clears it",
        ha="left",
        va="center",
        fontsize=7.5,
        color=INK,
    )

    rows = [
        "\\$2005 first write (w = 0):  t bits 4-0 = X[7:3], x = X[2:0], then w = 1",
        "\\$2005 second write (w = 1): t bits 14-12 = Y[2:0], bits 9-5 = Y[7:3], then w = 0",
        "\\$2006 first write (w = 0):  t bits 13-8 = value & \\$3F, bit 14 = 0, then w = 1",
        "\\$2006 second write (w = 1): t bits 7-0 = value, v = t after a short delay, then w = 0",
    ]
    for i, r in enumerate(rows):
        ax.text(
            0,
            -1.65 - 0.42 * i,
            r,
            ha="left",
            va="center",
            fontsize=7.5,
            color=INK,
            family="DejaVu Sans Mono",
        )
    fig.subplots_adjust(left=0.01, right=0.99, top=0.98, bottom=0.02)
    save(fig, "loopy-registers")


if __name__ == "__main__":
    frame_timing()
    loopy_registers()
