#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Give every Mermaid diagram in the given Markdown files the figure style.

Usage: python3 apply_mermaid_style.py FILE.md [FILE.md ...]      (rewrites in place)
       python3 apply_mermaid_style.py --check FILE.md ...          (report only)

For each ```mermaid block (docs/images/STYLE.md, "Mermaid"):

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
    "wrappingWidth": 220,
    "curve": "basis",
}


MARK = "%% style:"  # Mermaid comments must stand on their own line
CLASSES = f"{MARK} subject classes (docs/images/STYLE.md)"
RECT = f"{MARK} PAPER behind the messages (docs/images/STYLE.md)"
INIT_RE = re.compile(r"^\s*%%\{\s*init\s*:\s*(\{.*\})\s*\}%%\s*$")
NODE_RE = re.compile(
    r"(?<![\w-])([A-Za-z_]\w*)\s*(?:\[\[|\[\(|\(\[|\(\(|\[/|\[\\|\[|\(|\{\{|\{|>)\s*\"?(.*?)\"?\s*"
    r"(?:\]\]|\)\]|\]\)|\)\)|/\]|\\\]|\]|\)|\}\}|\})"
)
SUBGRAPH_RE = re.compile(r"^\s*subgraph\s+([A-Za-z_]\w*)\s*(?:\[\s*\"?(.*?)\"?\s*\])?\s*$")
OVERRIDES = {**RB.OVERRIDES["*"]}
# Per-diagram decisions the keywords get wrong: {(file name, node id): subject or None}.
# "file.md#n" scopes a decision to the file's n-th diagram (counted from 0).
NODE_OVERRIDES: dict[tuple[str, str], str | None] = {
    ("apu-2a03.md", "SUM"): "apu",  # the mixer's sum: the APU's, not the CPU's
    ("mappers.md", "CPUIRQ"): "cpu",  # the CPU takes the IRQ
    ("performance.md", "REJ"): None,  # a decision, not a refusal
    ("menus.md", "V3"): None,  # menu entries are not subjects
    ("menus.md", "T3"): None,
    # ART-DIRECTION 4.5: every node with a subject takes a class.
    ("README.md", "CORE"): "bus",  # rustynes-core
    ("ci-and-release.md", "F"): "release",  # step 6 is the release itself
    **{("apu-2a03.md", n): "apu" for n in ("P", "T", "PT", "TT", "SUM", "BLEP", "FILT", "OUT")},
    ("apu-2a03.md", "EPSM"): "cartridge",  # the EPSM board's audio, like the cartridge's
    ("architecture.md", "NES"): "bus",  # Nes owns the CPU and the bus
    ("cpu-6502.md", "D"): "bus",  # the DMA runs on the bus
    ("modern-features.md#2", "RA"): "service",
    ("netplay-webrtc.md", "R"): "service",
    ("netplay-webrtc.md", "H"): "service",
    # Three hazard causes, one look (neutral) in both diagrams.
    **{("modern-features.md#5", n): "neutral" for n in ("V1", "V2", "V3")},
    **{("hazards.md", n): "neutral" for n in ("RAM", "OB", "AL")},
    **{("hazards.md", n): None for n in ("O2", "A1", "A2")},  # probes, not chips
    # Goldens stores: drawn maroon-50 by NODE_STYLES, not as a subject box.
    ("mister.md", "G"): None,
    ("modern-features.md#8", "G"): None,
    ("modern-features.md#9", "REL"): "release",
    # frontend.md: the video path is the frontend's (purple), the audio path the APU's.
    **{
        ("frontend.md#0", n): "frontend"
        for n in ("EV", "SI", "LATCH", "PACE", "COPY", "SH", "PRES", "IN", "VID")
    },
    **{("frontend.md#0", n): "apu" for n in ("RING", "CB", "AUD")},
    ("frontend.md#0", "RUN"): "bus",
    **{("frontend.md#1", n): "apu" for n in ("APU", "DR", "RS", "Q", "CB")},
    # The verification ladder (2.8): rung colors in both repositories.
    ("IMPLEMENTATION_PLAN.md", "R0"): "neutral",
    ("IMPLEMENTATION_PLAN.md", "R1"): "cpu",
    ("IMPLEMENTATION_PLAN.md", "R2"): "cpu",
    ("IMPLEMENTATION_PLAN.md", "R3"): "ppu",
    ("IMPLEMENTATION_PLAN.md", "R4"): "apu",
    ("IMPLEMENTATION_PLAN.md", "R5"): "cartridge",
    ("IMPLEMENTATION_PLAN.md", "R6"): "mister",
    ("IMPLEMENTATION_PLAN.md", "R7"): "cartridge",
    # ROADMAP.md: the classes its nodes name with ":::".
    ("ROADMAP.md", "A"): "release",
    ("ROADMAP.md", "B"): "mister",
    ("ROADMAP.md", "C"): "mister",
    ("ROADMAP.md", "D"): "frontend",
    ("ROADMAP.md", "E"): "neutral",
    ("ROADMAP.md", "F"): "bus",
    ("ROADMAP.md", "G"): "frontend",
    ("ROADMAP.md", "H"): "service",
}


# Per-node styles that no class covers: {(file name, node id): CSS}. A goldens
# store is MiSTer data, drawn maroon-50 (ART-DIRECTION 4.5), not a subject box.
GOLDENS = f"fill:{R['maroon'][50]},stroke:{R['maroon'][500]},stroke-width:1.5px,color:{P.INK}"
NODE_STYLES: dict[tuple[str, str], str] = {
    ("mister.md", "G"): GOLDENS,
    ("modern-features.md#8", "G"): GOLDENS,
    # An open hardware rung: MiSTer, a heavier border, never dashed (2.8).
    ("IMPLEMENTATION_PLAN.md", "R6"): "stroke-width:2.5px",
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
    lines: list[str], fname: str = "", bidx: int = 0
) -> tuple[list[str], dict[str, list[str]]]:
    # Undo a previous run: our marked lines and the sequence rect indentation.
    body: list[str] = []
    inner = False
    skip_next = False
    for ln in lines:
        if skip_next:
            skip_next = False
            continue
        if CLASSES in ln:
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
    out = [head, *body]
    if kind in ("flowchart", "graph") or kind.startswith("stateDiagram"):
        out += [f"  {CLASSES}"] + [f"  {c}" for c in classdefs()]
        out += [f"  class {','.join(ids)} {subj}" for subj, ids in found.items()]
        out += [f"  style {ident} {subgraph_style(subj)}" for ident, subj in subgraphs.items()]
        out += [
            f"  style {ident} {css}"
            for (fn, ident), css in NODE_STYLES.items()
            if fn in (fname, f"{fname}#{bidx}")
        ]
    elif kind == "sequenceDiagram":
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


def process(path: Path, write: bool) -> list[str]:
    text = path.read_text()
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
        path.write_text(res)
    return notes


def main(argv: list[str]) -> int:
    write = "--check" not in argv
    for a in argv:
        if not a.startswith("--"):
            for n in process(Path(a), write):
                print(n)
    for c in CHANGES:
        print("    title:", c)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
