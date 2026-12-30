#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the to-dos/ roadmap figures from the repository's own files.

Run from the repository root:

    python3 to-dos/images/make_roadmap_figures.py

Every number comes from a file in the tree, never from this script:

* release-timeline-{light,dark}.svg: every `## [X.Y.Z] - YYYY-MM-DD` heading in CHANGELOG.md
  from v1.0.0 on (the release date and codename are the heading's).
  The planned releases are drawn without dates, because no plan gives one.
* ticket-slots-{light,dark}.svg: every ticket row (`| `T-...` |`) of to-dos/ROADMAP.md from
  its Status section on (the summary table above it repeats tickets),
  grouped by the release its last column (the slot) names first, and split by
  whether that cell or the row says the ticket is done/closed/fixed/refuted;
  "done but for ..." in the cell counts as open.
* release-timeline.csv and ticket-slots.csv: the extracted data, committed
  beside the figures so a reader can check them without running anything.

Colors and type come from docs/images/palette.py (the project style,
docs/images/STYLE.md).
"""

from __future__ import annotations

import csv
import importlib.util
import datetime as dt
import re
from collections import OrderedDict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(__file__).resolve().parent

import matplotlib  # noqa: E402

matplotlib.use("svg")
import matplotlib.dates as mdates  # noqa: E402
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib.lines import Line2D
from matplotlib.offsetbox import AnnotationBbox, TextArea, VPacker  # noqa: E402
from matplotlib.patches import Rectangle  # noqa: E402


def _load_palette():
    """docs/images/palette.py, loaded by path (it is a script, not a package)."""
    path = ROOT / "docs" / "images" / "palette.py"
    spec = importlib.util.spec_from_file_location("palette", path)
    if spec is None or spec.loader is None:
        raise SystemExit(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


palette = _load_palette()

HEAD = re.compile(r'^## \[(\d+)\.(\d+)\.(\d+)\] - (\d{4}-\d{2}-\d{2})(?: - "([^"]+)")?', re.M)


def releases() -> list[tuple[str, int, int, int, dt.date, str]]:
    text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    rows = []
    for m in HEAD.finditer(text):
        ma, mi, pa = int(m.group(1)), int(m.group(2)), int(m.group(3))
        if ma < 1:
            continue
        rows.append(
            (f"v{ma}.{mi}.{pa}", ma, mi, pa, dt.date.fromisoformat(m.group(4)), m.group(5) or "")
        )
    rows.sort(key=lambda r: (r[1], r[2], r[3]))
    return rows


DONE = re.compile(
    r"(?i)\*\*(done|fixed|closed|shipped|refuted|retired|released)\b|\((done|closed)\b|\bdone in (v|#)|\*\*done\*\*"
)
# A slot that says "**done** but for ..." has work left.
PARTLY = re.compile(r"(?i)\*\*done\*\*,? but\b")
VER = re.compile(r"v(\d+)\.(\d+)(?:\.(\d+|x))?")


def ticket_slots() -> list[tuple[str, str, bool]]:
    rows = []
    text = (ROOT / "to-dos" / "ROADMAP.md").read_text(encoding="utf-8")
    # Skip the "At a glance" summary on top: its table repeats tickets.
    text = text[text.index("\n## Status\n") :]
    for line in text.splitlines():
        m = re.match(r"\| `(T-[A-Z0-9-]+)` \|", line)
        if not m:
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        slot = cells[-1]
        # A slot that starts "unscheduled" stays so, whatever release its
        # note goes on to name ("unscheduled. **Gate (written v3.8.1):** ...").
        v = None if slot.lower().startswith("unscheduled") else VER.search(slot)
        if v:
            key = f"v{v.group(1)}.{v.group(2)}"
        elif re.search(r"(?i)hardware", slot):
            key = "HW"
        else:
            key = "unscheduled"
        rows.append((m.group(1), key, bool(DONE.search(line)) and not PARTLY.search(slot)))
    return rows


def save_svg(fig, stem: Path) -> None:
    """Save <stem>-light.svg and its dark twin <stem>-dark.svg (docs/images/STYLE.md),
    without trailing whitespace, so the repository's hooks leave them alone."""
    palette.save_light_dark(fig, stem, bbox_inches="tight")
    for path in (Path(f"{stem}-light.svg"), Path(f"{stem}-dark.svg")):
        text = path.read_text(encoding="utf-8")
        path.write_text(
            "\n".join(line.rstrip() for line in text.splitlines()) + "\n", encoding="utf-8"
        )


def write_csv(path: Path, header: list[str], rows: list[tuple]) -> None:
    with path.open("w", newline="", encoding="utf-8") as fh:
        w = csv.writer(fh, lineterminator="\n")
        w.writerow(header)
        w.writerows(rows)


def timeline(rel) -> None:
    write_csv(
        OUT / "release-timeline.csv",
        ["version", "date", "codename"],
        [(r[0], r[4].isoformat(), r[5]) for r in rel],
    )
    lines = OrderedDict()
    for r in rel:
        lines.setdefault((r[1], r[2]), []).append(r)
    keys = list(lines)
    ypos = {k: i for i, k in enumerate(keys)}
    # One color per major line, in release order; a later major (v4, v5, ...)
    # takes the next hue rather than raising a KeyError.
    hues = ("blue", "green", "red", "purple", "lavender", "gold")
    majors = sorted({r[1] for r in rel})
    major_color = {m: palette.RAMP[hues[i % len(hues)]][500] for i, m in enumerate(majors)}
    palette.apply_matplotlib_style("rustynes-roadmap-timeline")
    fig, (ax, axp) = plt.subplots(
        1,
        2,
        figsize=(11.5, 9.6),
        sharey=False,
        gridspec_kw={"width_ratios": [5.0, 1.35], "wspace": 0.04},
    )
    for k, rs in lines.items():
        y = ypos[k]
        xs = [r[4] for r in rs]
        ax.plot(
            [min(xs), max(xs)],
            [y, y],
            color=palette.RAMP["gray"][200],
            lw=2.2,
            zorder=1,
            solid_capstyle="round",
        )
        ax.scatter(xs, [y] * len(xs), s=16, color=major_color[k[0]], zorder=3, edgecolors="none")
        ax.annotate(
            f"{len(rs)}",
            (max(xs), y),
            xytext=(9 if k == keys[-1] else 5, 0),
            textcoords="offset points",
            va="center",
            ha="left",
            fontsize=6.5,
            color=palette.INK_SOFT,
        )
    ax.set_yticks(range(len(keys)))
    ax.set_yticklabels([f"v{a}.{b}" for a, b in keys], fontsize=6.5)
    ax.set_ylim(-0.8, len(keys) - 0.2)
    ax.invert_yaxis()
    ax.xaxis.set_major_locator(mdates.MonthLocator())
    ax.xaxis.set_major_formatter(mdates.DateFormatter("%Y-%m"))
    ax.set_xlabel("Release Date (CHANGELOG Heading)")
    ax.set_ylabel("Release Line (major.minor); the number is the releases in it")
    ax.grid(axis="x", color=palette.RAMP["gray"][50], lw=0.8)
    ax.set_axisbelow(True)
    ax.set_title(
        f"RustyNES Releases v1.0.0 to {rel[-1][0]}: {len(rel)} Versions with a CHANGELOG.md Heading",
        loc="left",
        fontsize=10.5,
        color=palette.INK,
    )
    cur = rel[-1]
    ax.scatter(
        [cur[4]],
        [ypos[(cur[1], cur[2])]],
        s=70,
        facecolors="none",
        edgecolors=palette.RAMP["orange"][500],  # the current release: orange (STYLE.md)
        linewidths=1.8,
        zorder=4,
    )
    # The release entry (STYLE.md): version bold, "Codename" bold and quoted,
    # the date in italics right under it, one blank line, then the note.
    fp = {"fontsize": 8, "color": palette.INK, "family": "DejaVu Sans"}
    entry = VPacker(
        children=[
            TextArea(cur[0], textprops={**fp, "fontweight": "bold"}),
            TextArea(f'"{cur[5]}"', textprops={**fp, "fontweight": "bold"}),
            TextArea(cur[4].isoformat(), textprops={**fp, "fontstyle": "italic"}),
            TextArea(" ", textprops=fp),
            TextArea("Current Release", textprops=fp),
        ],
        align="right",
        pad=0,
        sep=1.5,
    )
    ax.add_artist(
        AnnotationBbox(
            entry,
            (cur[4], ypos[(cur[1], cur[2])]),
            # Four days left of the current release's point, from its own date.
            xybox=(
                float(mdates.date2num(cur[4] - dt.timedelta(days=4))),
                ypos[(cur[1], cur[2])] - 3.4,
            ),
            xycoords="data",
            boxcoords="data",
            box_alignment=(1.0, 0.5),
            bboxprops={
                "boxstyle": "round,pad=0.35",
                "fc": palette.PAPER,
                "ec": palette.RAMP["orange"][500],
            },
            arrowprops={"arrowstyle": "-", "color": palette.RAMP["orange"][500], "lw": 0.8},
            zorder=5,
        )
    )
    handles = [
        Line2D([], [], marker="o", ls="", color=major_color[m], label=f"v{m}.x Release")
        for m in majors
    ]
    ax.legend(
        handles=handles,
        loc="lower left",
        fontsize=7.5,
        frameon=True,
        facecolor=palette.PAPER,
        edgecolor=palette.RAMP["gray"][200],
    )

    planned = [
        ("v3.8.4", "a new audit, known\nissues, the rest of\nthe Vs. System"),
        ("v3.9.x", "the RTL freeze,\ndistribution, v4.0.0\npreparation"),
        ("HW", "the hardware release\n(the last v3.9.x)"),
        ("v4.0.0", "the API major,\nMiSTer parity"),
        ("v4.1-v4.5", "the power-user line\n(D33)"),
        ("v4.6-v4.9", "the agents-and-scale\nline (D34)"),
    ]
    axp.set_xlim(0, 1)
    axp.set_ylim(len(planned) - 0.4, -0.6)
    for i, (name, what) in enumerate(planned):
        axp.add_patch(
            Rectangle(
                (0.06, i - 0.34),
                0.88,
                0.68,
                fill=True,
                fc=palette.RAMP["gray"][50],
                ec=palette.RAMP["gray"][500],
                ls=(0, (4, 2)),
                lw=1.0,
            )
        )
        axp.text(
            0.5,
            i - 0.16,
            name,
            ha="center",
            va="center",
            fontsize=8.5,
            fontweight="bold",
            color=palette.INK,
        )
        axp.text(
            0.5, i + 0.12, what, ha="center", va="center", fontsize=6.3, color=palette.INK_SOFT
        )
    axp.set_title("Planned, Undated\n(to-dos/plans/)", fontsize=8.5, color=palette.INK)
    axp.axis("off")
    save_svg(fig, OUT / "release-timeline")
    plt.close(fig)


def slots(rows) -> None:
    write_csv(OUT / "ticket-slots.csv", ["ticket", "slot", "done"], rows)
    order = OrderedDict()

    def sk(k: str):
        if k == "HW":
            return (3, 9.5)
        if k == "unscheduled":
            return (99, 0)
        a, b = k[1:].split(".")
        return (int(a), int(b) if b.isdigit() else 0)

    for k in sorted({r[1] for r in rows}, key=sk):
        done = sum(1 for r in rows if r[1] == k and r[2])
        open_ = sum(1 for r in rows if r[1] == k and not r[2])
        order[k] = (done, open_)
    palette.apply_matplotlib_style("rustynes-roadmap-slots")
    fig, ax = plt.subplots(figsize=(11.5, 4.6))
    xs = range(len(order))
    d = [v[0] for v in order.values()]
    o = [v[1] for v in order.values()]
    ax.bar(xs, d, color=palette.RAMP["green"][500], label="Done, Fixed or Closed (the row says so)")
    ax.bar(
        xs,
        o,
        bottom=d,
        color=palette.RAMP["gray"][200],
        edgecolor=palette.RAMP["gray"][700],
        hatch="///",
        lw=0.6,
        label="Open, Built or Planned",
    )
    for x, (a, b) in zip(xs, order.values()):
        ax.text(
            x,
            a + b + 0.6,
            f"{a}/{a + b}",
            ha="center",
            va="bottom",
            fontsize=6.5,
            color=palette.INK_SOFT,
        )
    ax.set_xticks(list(xs))
    ax.set_xticklabels(list(order), rotation=60, ha="right", fontsize=7)
    ax.set_ylabel("Tickets")
    ax.set_xlabel("Slot Named First in the Ticket's Last Column in to-dos/ROADMAP.md")
    ax.set_ylim(0, max(a + b for a, b in order.values()) * 1.18)
    ax.set_title(
        f"to-dos/ROADMAP.md: {len(rows)} Ticket Rows by Release Slot (Label: Done/Total)",
        loc="left",
        fontsize=10.5,
    )
    ax.legend(
        loc="upper left",
        fontsize=7.5,
        frameon=True,
        facecolor=palette.PAPER,
        edgecolor=palette.RAMP["gray"][200],
    )
    ax.grid(axis="y", color=palette.RAMP["gray"][50], lw=0.8)
    ax.set_axisbelow(True)
    save_svg(fig, OUT / "ticket-slots")
    plt.close(fig)


def main() -> int:
    rel = releases()
    timeline(rel)
    rows = ticket_slots()
    slots(rows)
    print(f"{len(rel)} releases, {len(rows)} tickets")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
