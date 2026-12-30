#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Give every Mermaid diagram source the figure style.

Usage: python3 apply_mermaid_style.py [--check] [SOURCE ...]
       (no SOURCE: every docs/images/**/*.mmd; --check reports and changes nothing,
       and exits 1 if a source would change)

Since v3.8.1 (T-DOCS-MERMAID-IMAGES) each diagram is a ``.mmd`` source beside
its light and dark SVG, and ``render_mermaid.py`` gives it the theme: the init
directive and the eleven classDef lines are added at render time, in light and
dark versions, and are no longer written into the source. This script keeps
the rest, step 2 below without the classDef lines. A Markdown file still holding
a ```mermaid block is styled the old way, all three steps (``render_mermaid.py
--check`` refuses such a block in a living document).

For each diagram (docs/images/STYLE.md, "Mermaid"):

1. The first line becomes the one init directive: theme "base" with the
   palette's themeVariables and the flowchart spacing of FLOWCHART; options
   the diagram already set (such as "flowchart": {"wrappingWidth": 420}) win.
2. Flowcharts and state diagrams get the eleven classDef lines (the ten
   subjects and ``release``), copied identically into every diagram, and one
   ``class`` line per subject naming the nodes or states whose label names
   that subject (the same keywords and crate overrides recolor_blueprint.py
   uses for the blueprints, plus NODE_OVERRIDES). A subgraph that names a
   subject gets a ``style`` line instead: the subject's 50 tint and 500
   border, never the box fill as a large area (ART-DIRECTION 2.8).
   NODE_STYLES adds per-node styles (goldens stores, an open hardware rung).
3. A sequence diagram's message text would sit on the page itself, so its
   body is wrapped in ``rect rgb(...)`` in PAPER ... ``end`` (PAPER).

Generated lines carry a ``%% style`` marker so a second run replaces them.
Labels and edges are never changed.
"""

from __future__ import annotations

import importlib.util
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _load(name: str):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


P = _load("palette")
TC = _load("title_case")
CHANGES: list[str] = []  # title-case changes, printed for review
TITLES_ONLY = "--titles-only" in sys.argv  # for blocks styled by hand
RB = _load("recolor_blueprint")
R = P.RAMP

THEME_VARIABLES = {
    # No "fontFamily": Mermaid refuses a comma-separated stack (it falls back to
    # a serif); its own default ("trebuchet ms", verdana, arial, sans-serif)
    # already ends in the same Verdana and sans-serif fallbacks as FONT_SANS.
    "background": P.PAPER,
    "primaryColor": R["gray"][50],
    "primaryBorderColor": P.LIGHT_LINE["gray"],
    "primaryTextColor": P.INK,
    "secondaryColor": R["lavender"][50],
    "secondaryBorderColor": P.LIGHT_LINE["lavender"],
    "tertiaryColor": R["yellow"][50],
    "tertiaryBorderColor": P.LIGHT_LINE["yellow"],
    "lineColor": R["gray"][500],
    "textColor": P.INK,
    "edgeLabelBackground": P.PAPER,
    "clusterBkg": P.PAPER,
    "clusterBorder": R["gray"][700],
    "titleColor": P.INK,
    "noteBkgColor": R["yellow"][50],
    "noteBorderColor": P.LIGHT_LINE["yellow"],
    "noteTextColor": P.INK,
    "actorBkg": R["purple"][50],
    "actorBorder": P.LIGHT_LINE["purple"],
    "actorTextColor": P.INK,
    "actorLineColor": R["gray"][500],
    "signalColor": R["gray"][500],
    "signalTextColor": P.INK,
    "labelBoxBkgColor": R["lavender"][50],
    "labelBoxBorderColor": P.LIGHT_LINE["lavender"],
    "labelTextColor": P.INK,
    "loopTextColor": P.INK,
    "activationBkgColor": R["lavender"][50],
    "activationBorderColor": P.LIGHT_LINE["lavender"],
    "labelBackgroundColor": P.PAPER,
    "stateLabelColor": P.INK,
    "compositeBackground": P.PAPER,
    "compositeTitleBackground": R["gray"][50],
    "altBackground": R["gray"][50],
    "stateBkg": R["gray"][50],
    "transitionColor": R["gray"][500],
    "transitionLabelColor": P.INK,
    # The autonumber disc is filled with signalColor (gray 500): its number is
    # INK_ON_TINT on both grounds (4.65:1 on the gray-500 badge), not the page
    # text, which would turn light on the dark version (2.77:1).
    "sequenceNumberColor": P.INK_ON_TINT,
}


# The node classes (ART-DIRECTION 2.8): the blueprints' subject box fill
# (palette BOX), a border that reads on PAPER, and the title color of the box.
# Yellow, gold and orange take an INK_SOFT border (their 500 is under 3:1 on
# PAPER and their 700 reads brown); lavender and maroon take their 700.
CLASS_ORDER = (*P.SUBJECT, "release")
CLASS_RAMP = {**P.SUBJECT, "release": "orange"}
SOFT_BORDER = {"yellow", "gold", "orange"}


def class_style(subj: str) -> str:
    ramp = CLASS_RAMP[subj]
    if subj == "refused":
        return (
            f"fill:{R[ramp][50]},stroke:{R[ramp][700]},stroke-width:1.5px,"
            f"color:{P.INK},stroke-dasharray:6 3"
        )
    if subj == "neutral":
        return f"fill:{R[ramp][50]},stroke:{R[ramp][700]},stroke-width:1.5px,color:{P.INK}"
    if ramp in SOFT_BORDER:
        stroke = P.INK_SOFT
    elif ramp in ("lavender", "maroon"):
        stroke = R[ramp][700]
    else:
        stroke = R[ramp][500]
    return f"fill:{P.BOX[ramp]},stroke:{stroke},stroke-width:1.5px,color:{P.box_title(ramp)}"


def classdefs() -> list[str]:
    """The eleven classes: ten subjects and the current release, identical in every diagram."""
    return [f"classDef {subj} {class_style(subj)}" for subj in CLASS_ORDER]


def subgraph_style(subj: str) -> str:
    """A subject subgraph: the 50 tint with the 500 border (never the box fill as an area)."""
    ramp = CLASS_RAMP[subj]
    if subj == "neutral":
        return f"fill:{P.PAPER},stroke:{R[ramp][700]}"
    return f"fill:{R[ramp][50]},stroke:{R[ramp][500]},color:{P.INK}"


# Flowchart spacing (2.8); a diagram's own "flowchart" options win.
FLOWCHART = {
    "nodeSpacing": 40,
    "rankSpacing": 48,
    "padding": 12,
    # 280, not the 220 of the inline blocks: the renders measure text in
    # DejaVu Sans (palette.FONT_SANS), about a quarter wider than the
    # "trebuchet ms" GitHub's renderer used, so a line written to fit kept
    # breaking in two (v3.8.1, T-DOCS-MERMAID-IMAGES).
    "wrappingWidth": 280,
    "curve": "basis",
}


MARK = "%% style:"  # Mermaid comments must stand on their own line
CLASSES = f"{MARK} subject classes and areas (docs/images/STYLE.md)"
OLD_CLASSES = f"{MARK} subject classes (docs/images/STYLE.md)"
RECT = f"{MARK} PAPER behind the messages (docs/images/STYLE.md)"
INIT_RE = re.compile(r"^\s*%%\{\s*init\s*:\s*(\{.*\})\s*\}%%\s*$")
NODE_RE = re.compile(
    r"(?<![\w-])([A-Za-z_]\w*)\s*(?:\[\[|\[\(|\(\[|\(\(|\[/|\[\\|\[|\(|\{\{|\{|>)\s*\"?(.*?)\"?\s*"
    r"(?:\]\]|\)\]|\]\)|\)\)|/\]|\\\]|\]|\)|\}\}|\})"
)
SUBGRAPH_RE = re.compile(r"^\s*subgraph\s+([A-Za-z_]\w*)\s*(?:\[\s*\"?(.*?)\"?\s*\])?\s*$")
OVERRIDES = {**RB.OVERRIDES["*"]}
# Per-diagram decisions the keywords get wrong: {(file name, node id): subject or None}.
# The file is the source's path under docs/images ("dir/name.mmd"); a Markdown
# file name, or "file.md#n" for its n-th inline block, still works for a block
# not yet moved to a source.
NODE_OVERRIDES: dict[tuple[str, str], str | None] = {
    ("apu-2a03/mixer-chain.mmd", "SUM"): "apu",  # the mixer's sum: the APU's, not the CPU's
    ("mappers/mapper-hooks.mmd", "CPUIRQ"): "cpu",  # the CPU takes the IRQ
    ("performance/measure-steps.mmd", "REJ"): None,  # a decision, not a refusal
    ("user-guide/menu-bar.mmd", "V3"): None,  # menu entries are not subjects
    ("user-guide/menu-bar.mmd", "T3"): None,
    # ART-DIRECTION 4.5: every node with a subject takes a class.
    ("readme/architecture.mmd", "CORE"): "bus",  # rustynes-core
    ("agents/release-sequence.mmd", "F"): "release",  # step 6 is the release itself
    **{
        ("apu-2a03/mixer-chain.mmd", n): "apu"
        for n in ("P", "T", "PT", "TT", "SUM", "BLEP", "FILT", "OUT")
    },
    (
        "apu-2a03/mixer-chain.mmd",
        "EPSM",
    ): "cartridge",  # the EPSM board's audio, like the cartridge's
    ("architecture/ownership.mmd", "NES"): "bus",  # Nes owns the CPU and the bus
    ("cpu-6502/cycle-execution.mmd", "D"): "bus",  # the DMA runs on the bus
    ("modern-features/hosted-service.mmd", "RA"): "service",
    ("netplay-webrtc/hosted-lobby.mmd", "R"): "service",
    ("netplay-webrtc/hosted-lobby.mmd", "H"): "service",
    # Three hazard causes, one look (neutral) in both diagrams.
    **{("modern-features/hazard-finder.mmd", n): "neutral" for n in ("V1", "V2", "V3")},
    **{("hazards/hazard-finder.mmd", n): "neutral" for n in ("RAM", "OB", "AL")},
    **{("hazards/hazard-finder.mmd", n): None for n in ("O2", "A1", "A2")},  # probes, not chips
    # Goldens stores: drawn maroon-50 by NODE_STYLES, not as a subject box.
    ("mister/golden-flow.mmd", "G"): None,
    ("modern-features/mister-cosim.mmd", "G"): None,
    ("modern-features/release-gates.mmd", "REL"): "release",
    # frontend.md: the video path is the frontend's (purple), the audio path the APU's.
    **{
        ("frontend/threading.mmd", n): "frontend"
        for n in ("EV", "SI", "LATCH", "PACE", "COPY", "SH", "PRES", "IN", "VID")
    },
    **{("frontend/threading.mmd", n): "apu" for n in ("RING", "CB", "AUD")},
    ("frontend/threading.mmd", "RUN"): "bus",
    **{("frontend/audio-path.mmd", n): "apu" for n in ("APU", "DR", "RS", "Q", "CB")},
    # The verification ladder (2.8): rung colors in both repositories.
    ("mister/verification-ladder.mmd", "R0"): "neutral",
    ("mister/verification-ladder.mmd", "R1"): "cpu",
    ("mister/verification-ladder.mmd", "R2"): "cpu",
    ("mister/verification-ladder.mmd", "R3"): "ppu",
    ("mister/verification-ladder.mmd", "R4"): "apu",
    ("mister/verification-ladder.mmd", "R5"): "cartridge",
    ("mister/verification-ladder.mmd", "R6"): "mister",
    ("mister/verification-ladder.mmd", "R7"): "cartridge",
    # ROADMAP.md: the classes its nodes name with ":::".
    ("roadmap/at-a-glance.mmd", "A"): "release",
    ("roadmap/at-a-glance.mmd", "B"): "mister",
    ("roadmap/at-a-glance.mmd", "C"): "mister",
    ("roadmap/at-a-glance.mmd", "D"): "frontend",
    ("roadmap/at-a-glance.mmd", "E"): "neutral",
    ("roadmap/at-a-glance.mmd", "F"): "bus",
    ("roadmap/at-a-glance.mmd", "G"): "frontend",
    ("roadmap/at-a-glance.mmd", "H"): "service",
    # v3.8.4, a release of both projects like E; "release" marks the current one.
    ("roadmap/at-a-glance.mmd", "I"): "neutral",
    ("roadmap/at-a-glance.mmd", "V"): "mister",  # v3.8.1, on the MiSTer line
    # v3.8.1 visual audit (T-DOCS-MERMAID-IMAGES): nodes the keywords missed.
    ("cpu-6502/cycle-execution.mmd", "S"): "bus",  # start_cycle: the clock and the bus
    **{("crt-composite/shader-ladder.mmd", n): "frontend" for n in ("RS", "RC", "RB", "RN", "BL")},
    ("netplay-webrtc/hosted-lobby.mmd", "CH"): "service",  # a Worker route like the others
    **{("pixel-provenance/question-flow.mmd", n): "cpu" for n in ("P1", "P2")},
    **{("pixel-provenance/question-flow.mmd", n): "ppu" for n in ("W", "F", "X")},
    **{("scheduler/frame.mmd", n): "ppu" for n in ("PR", "V", "PO", "VB")},  # PPU lines
    **{("modern-features/hosted-service.mmd", n): "service" for n in ("CH", "HZ")},
    ("architecture/concurrency.mmd", "N"): "frontend",  # the frontend's worker threads
    ("modern-features/release-gates.mmd", "WEB"): "frontend",  # the web build and site
    ("ios/app-layers.mmd", "IOS"): "frontend",  # a platform host, not the APU
    # An area that holds labelled edges stays PAPER: a label box on a tint shows as a patch.
    ("ios/app-layers.mmd", "APP"): None,
}


# Per-node styles that no class covers: {(file name, node id): CSS}. A goldens
# store is MiSTer data, drawn maroon-50 (ART-DIRECTION 4.5), not a subject box.
GOLDENS = f"fill:{R['maroon'][50]},stroke:{R['maroon'][500]},stroke-width:1.5px,color:{P.INK}"
WRAPPER = f"fill:{P.PAPER},stroke:{P.PAPER}"
NODE_STYLES: dict[tuple[str, str], str] = {
    ("mister/golden-flow.mmd", "G"): GOLDENS,
    ("modern-features/mister-cosim.mmd", "G"): GOLDENS,
    # An open hardware rung: MiSTer, a heavier border, never dashed (2.8).
    ("mister/verification-ladder.mmd", "R6"): "stroke-width:2.5px",
    # Layout-only wrappers (a row of boxes): drawn in the ground color, so invisible.
    **{
        (f, n): WRAPPER
        for f, ids in (
            ("user-guide/menu-bar.mmd", ("TOP", "BOTTOM")),
            ("performance/measure-steps.mmd", ("STEPS",)),
            ("modern-features/release-gates.mmd", ("ROW1", "ROW2", "ROW3")),
            ("modern-features/netplay.mmd", ("ROW",)),
        )
        for n in ids
    },
}


def _classify(label: str) -> str | None:
    plain = re.sub(r"<[^>]+>", " ", label).replace("&lt;", "<").replace("&gt;", ">").strip()
    plain = re.sub(r"\s+", " ", plain)
    return RB.classify(plain, OVERRIDES, 60)


def _front_matter_config(lines: list[str]) -> dict:
    """The "config:" mapping of a simple YAML front matter (nested keys, scalar values)."""
    root: dict = {}
    stack: list[tuple[int, dict]] = [(-1, root)]
    for ln in lines:
        if not ln.strip():
            continue
        ind = len(ln) - len(ln.lstrip())
        key, _, val = ln.strip().partition(":")
        while stack[-1][0] >= ind:
            stack.pop()
        cur = stack[-1][1]
        val = val.strip()
        if val:
            cur[key] = int(val) if val.isdigit() else val.strip('"')
        else:
            cur[key] = {}
            stack.append((ind, cur[key]))
    return root.get("config", {})


QUOTED_RE = re.compile(
    r"(?<![\w-])([A-Za-z_]\w*)\s*(?:\[\[|\[\(|\(\[|\(\(|\[/|\[|\(|\{\{|\{|>)\"(.*?)\""
)


def _title_label(label: str) -> str:
    """Title-case a node label that is a name (STYLE.md, "Roles"), line by line.

    A label that reads as a sentence, or starts with code or a crate name,
    keeps its case.
    """
    plain = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", label)).strip()
    if not plain:
        return label
    first = plain.split()[0]
    if (
        re.search(r"[_:/.$#<>\[\]=*`(){}]", first)
        or first.startswith("rustynes")
        or not TC.is_title(plain)
    ):
        return label
    parts = label.split("<br/>")
    new = "<br/>".join(TC.title_case(p, k == 0) if p.strip() else p for k, p in enumerate(parts))
    if new != label:
        CHANGES.append(f"{plain!r} -> {re.sub(r'<[^>]+>', ' ', new)!r}")
    return new


def _title_line(ln: str) -> str:
    m = SUBGRAPH_RE.match(ln)
    if m and m.group(2):
        a, b = m.span(2)
        return ln[:a] + _title_label(m.group(2)) + ln[b:]
    out, k = [], 0
    for m in QUOTED_RE.finditer(ln):
        a, b = m.span(2)
        out.append(ln[k:a] + _title_label(m.group(2)))
        k = b
    out.append(ln[k:])
    return "".join(out)


def _scoped(table: dict, fname: str, bidx: int, ident: str, default=None):
    for key in ((f"{fname}#{bidx}", ident), (fname, ident)):
        if key in table:
            return table[key]
    return default


def style_block(
    lines: list[str], fname: str = "", bidx: int = 0, mmd: bool = False
) -> tuple[list[str], dict[str, list[str]]]:
    # Undo a previous run: our marked lines and the sequence rect indentation.
    body: list[str] = []
    inner = False
    skip_next = False
    for ln in lines:
        if skip_next:
            skip_next = False
            continue
        if CLASSES in ln or OLD_CLASSES in ln:
            break  # everything after the marker was generated
        if RECT in ln:
            skip_next = True  # the rect line or its end
            inner = not inner
            continue
        body.append(ln[2:] if inner and ln.startswith("  ") else ln)
    extra: dict = {}
    # YAML front matter (mkdocs-material rejects it): its "config:" moves into the directive.
    if body and body[0].strip() == "---":
        end = body.index("---", 1)
        extra = _front_matter_config(body[1:end])
        body = body[end + 1 :]
    if body and INIT_RE.match(body[0]):
        old = json.loads(INIT_RE.match(body[0]).group(1))  # type: ignore[union-attr]
        extra = {k: v for k, v in old.items() if k not in ("theme", "themeVariables")}
        body = body[1:]
    kind0 = next(
        (ln.split()[0] for ln in body if ln.strip() and not ln.strip().startswith("%%")), ""
    )
    if kind0 in ("flowchart", "graph"):
        extra = {**extra, "flowchart": {**FLOWCHART, **extra.get("flowchart", {})}}
    init = {"theme": "base", "themeVariables": THEME_VARIABLES, **extra}
    head = "%%{init: " + json.dumps(init, separators=(", ", ": ")) + "}%%"
    kind = next(
        (ln.split()[0] for ln in body if ln.strip() and not ln.strip().startswith("%%")), ""
    )
    found: dict[str, list[str]] = {}
    seen: set[str] = set()
    subgraphs: dict[str, str] = {}

    def add(subj: str | None, ident: str, sub: bool = False) -> None:
        subj = _scoped(NODE_OVERRIDES, fname, bidx, ident, subj)
        if subj == "current":
            subj = "release"  # the current release: orange (coordinator, 2026-12-20)
        if subj and ident not in seen:
            seen.add(ident)
            if sub:
                subgraphs[ident] = subj
            else:
                found.setdefault(subj, []).append(ident)

    if kind in ("flowchart", "graph"):
        body = [body[0]] + [_title_line(ln) for ln in body[1:]] if body else body
        out = [head, *body]
        for ln in body[1:]:
            m = SUBGRAPH_RE.match(ln)
            if m:
                add(_classify(m.group(2) or m.group(1)), m.group(1), sub=True)
                continue
            for m in NODE_RE.finditer(ln):
                add(_classify(m.group(2)), m.group(1))
    elif kind.startswith("stateDiagram"):
        for ln in body[1:]:
            for m in re.finditer(r"(?:^\s*|-->\s*)([A-Za-z_]\w*)", ln):
                add(_classify(re.sub(r"(?<=[a-z])(?=[A-Z])", " ", m.group(1))), m.group(1))
    out = body if mmd else [head, *body]
    pad = "" if mmd else "  "
    if kind in ("flowchart", "graph") or kind.startswith("stateDiagram"):
        out += [f"{pad}{CLASSES}"] + ([] if mmd else [f"  {c}" for c in classdefs()])
        out += [f"{pad}class {','.join(ids)} {subj}" for subj, ids in found.items()]
        out += [f"{pad}style {ident} {subgraph_style(subj)}" for ident, subj in subgraphs.items()]
        out += [
            f"{pad}style {ident} {css}"
            for (fn, ident), css in NODE_STYLES.items()
            if fn in (fname, f"{fname}#{bidx}")
        ]
    elif kind == "sequenceDiagram" and not mmd:
        i = 2
        while i < len(out) and re.match(r"\s*(participant|actor|autonumber)\b", out[i]):
            i += 1
        out = (
            out[:i]
            + [
                f"  {RECT}",
                f"  rect rgb({', '.join(str(int(P.PAPER[k : k + 2], 16)) for k in (1, 3, 5))})",
            ]
            + ["  " + ln for ln in out[i:]]
            + [f"  {RECT}", "  end"]
        )
    return out, found


def process_mmd(path: Path, write: bool) -> tuple[list[str], bool]:
    """Style one .mmd source in place; its leading %% header lines are kept."""
    text = path.read_text(encoding="utf-8")
    lines = text.rstrip("\n").split("\n")
    if any(INIT_RE.match(ln) for ln in lines):
        raise SystemExit(f"{path}: a source carries no %%{{init}}%% (render_mermaid.py adds it)")
    k = 0
    while k < len(lines) and (lines[k].lstrip().startswith("%%") or not lines[k].strip()):
        k += 1
    try:
        key = path.resolve().relative_to(HERE.resolve()).as_posix()
    except ValueError:
        raise SystemExit(f"{path}: a Mermaid source lives under {HERE}") from None
    if k == len(lines):
        raise SystemExit(f"{path}: no diagram after the header comments")
    new, found = style_block(lines[k:], key, 0, mmd=True)
    res = "\n".join(lines[:k] + new) + "\n"
    changed = res != text
    if write and changed:
        path.write_text(res, encoding="utf-8")
    return [f"{key}: {dict(found) or '-'}{' (changed)' if changed else ''}"], changed


def process(path: Path, write: bool) -> tuple[list[str], bool]:
    """Style the inline blocks of a Markdown file: (notes, whether it changed)."""
    text = path.read_text(encoding="utf-8")
    lines = text.split("\n")
    out: list[str] = []
    notes: list[str] = []
    i = 0
    bidx = 0
    while i < len(lines):
        out.append(lines[i])
        if lines[i].strip() == "```mermaid":
            j = i + 1
            while lines[j].strip() != "```":
                j += 1
            if TITLES_ONLY:
                # Hand-styled blocks: only the node titles change.
                block = lines[i + 1 : j]
                kind = next(
                    (
                        x.split()[0]
                        for x in block
                        if x.strip() and not x.strip().startswith(("%%", "---"))
                    ),
                    "",
                )
                new = [_title_line(x) if kind in ("flowchart", "graph") else x for x in block]
                found: dict[str, list[str]] = {}
            else:
                new, found = style_block(lines[i + 1 : j], path.name, bidx)
            bidx += 1
            out += new
            notes.append(f"{path}:{i + 1}: {dict(found) or '-'}")
            i = j
            out.append(lines[i])
        i += 1
    res = "\n".join(out)
    if write and res != text:
        path.write_text(res, encoding="utf-8")
    return notes, res != text


def main(argv: list[str]) -> int:
    write = "--check" not in argv
    paths = [Path(a) for a in argv if not a.startswith("--")]
    if not paths:
        paths = sorted(p for p in HERE.rglob("*.mmd") if "node_modules" not in p.parts)
    changed = False
    for path in paths:
        if path.suffix == ".mmd":
            notes, ch = process_mmd(path, write)
            changed |= ch and not write
        else:
            notes, ch = process(path, write)
            changed |= ch and not write
        for n in notes:
            print(n)
    for c in CHANGES:
        print("    title:", c)
    return 1 if changed else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
