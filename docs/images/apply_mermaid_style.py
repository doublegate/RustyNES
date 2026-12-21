#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Give every Mermaid diagram in the given Markdown files the figure style.

Usage: python3 apply_mermaid_style.py FILE.md [FILE.md ...]      (rewrites in place)
       python3 apply_mermaid_style.py --check FILE.md ...          (report only)

For each ```mermaid block (docs/images/STYLE.md, "Mermaid"):

1. The first line becomes the one init directive: theme "base" with the
   palette's themeVariables; options the diagram already set (such as
   "flowchart": {"wrappingWidth": 420}) are kept beside them.
2. Flowcharts and state diagrams get the ten subject classDef lines, copied
   identically into every diagram, and one ``class`` line per subject naming
   the nodes, subgraphs or states whose label names that subject (the same
   keywords and crate overrides recolor_blueprint.py uses for the blueprints).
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
    "clusterBorder": P.LIGHT_LINE["gray"],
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


def classdefs() -> list[str]:
    """The ten subject classes: a 200 tint, the subject's line color, its 700 shade for text."""
    out = []
    for subj, ramp in P.SUBJECT.items():
        extra = ",stroke-dasharray:6 3" if subj == "refused" else ""
        fill = R[ramp][50] if subj in ("refused", "neutral") else R[ramp][200]
        out.append(
            f"classDef {subj} fill:{fill},stroke:{P.LIGHT_LINE[ramp]},"
            f"stroke-width:1.5px,color:{R[ramp][700] if subj not in ('refused', 'neutral') else P.INK}{extra}"
        )
    return out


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
NODE_OVERRIDES: dict[tuple[str, str], str | None] = {
    ("apu-2a03.md", "SUM"): "apu",  # the mixer's sum: the APU's, not the CPU's
    ("mappers.md", "CPUIRQ"): "cpu",  # the CPU takes the IRQ
    ("performance.md", "REJ"): None,  # a decision, not a refusal
    ("menus.md", "V3"): None,  # menu entries are not subjects
    ("menus.md", "T3"): None,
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


def style_block(lines: list[str], fname: str = "") -> tuple[list[str], dict[str, list[str]]]:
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
    init = {"theme": "base", "themeVariables": THEME_VARIABLES, **extra}
    head = "%%{init: " + json.dumps(init, separators=(", ", ": ")) + "}%%"
    kind = next(
        (ln.split()[0] for ln in body if ln.strip() and not ln.strip().startswith("%%")), ""
    )
    found: dict[str, list[str]] = {}
    seen: set[str] = set()

    def add(subj: str | None, ident: str) -> None:
        subj = NODE_OVERRIDES.get((fname, ident), subj)
        if subj and ident not in seen:
            seen.add(ident)
            found.setdefault(subj, []).append(ident)

    if kind in ("flowchart", "graph"):
        body = [body[0]] + [_title_line(ln) for ln in body[1:]] if body else body
        out = [head, *body]
        for ln in body[1:]:
            m = SUBGRAPH_RE.match(ln)
            if m:
                add(_classify(m.group(2) or m.group(1)), m.group(1))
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
                new, found = style_block(lines[i + 1 : j], path.name)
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
