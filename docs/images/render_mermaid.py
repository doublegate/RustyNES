#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Render every Mermaid diagram to a light and a dark SVG (docs/images/STYLE.md, "Mermaid").

Usage (from anywhere):
    python3 docs/images/render_mermaid.py              render every docs/images/**/*.mmd
    python3 docs/images/render_mermaid.py --check      re-render into a scratch folder and
                                                       fail if a committed SVG differs, a
                                                       source has no pair or no <picture>, or
                                                       a living Markdown file holds an inline
                                                       ```mermaid block
    python3 docs/images/render_mermaid.py --only x     only sources whose path contains x

GitHub draws an inline ```mermaid block in its own frame and ignores the
diagram's background, so a diagram cannot follow the page theme the way the
plots do (v3.8.1, T-DOCS-MERMAID-IMAGES). Each diagram's source is therefore a
``<name>.mmd`` file beside its two renders, ``<name>-light.svg`` and
``<name>-dark.svg``, which the Markdown embeds with the same one-line
``<picture>`` element as the plots.

A source carries no ``%%{init}%%`` directive. This script gives it the theme:

- the configuration (``mmdc -c``): theme ``base``, the classic look (Mermaid 12
  defaults to ``neo``, with drop shadows), the palette's ``themeVariables``
  (``apply_mermaid_style.THEME_VARIABLES``), the figure font stack
  ``palette.FONT_SANS`` (a configuration file, unlike an init directive,
  accepts a stack with commas), the flowchart spacing of
  ``apply_mermaid_style.FLOWCHART``, and any ``%% config: {json}`` line the
  source sets (a diagram's own ``wrappingWidth``, say), which wins;
- the eleven subject classes (``apply_mermaid_style.classdefs()``), appended to
  a flowchart or a state diagram, so they are defined in one place;
- for the dark version, every color in the theme and in the source's
  ``style``, ``classDef``, ``linkStyle`` and ``rect rgb()`` lines goes through
  ``palette.MERMAID_DARK_MAP``, except on a line whose fill is a pastel box
  (``palette.MERMAID_KEEP_FILLS``): such a box keeps its light colors whole.
  The ground is ``palette.MERMAID_DARK`` (#212830), a deliberate exception to
  the plots' #262C36 (maintainer, 2026-12-21). A color outside both tables
  stops the run, as it would not change between the two versions.

The renderer is pinned: ``@mermaid-js/mermaid-cli`` and Mermaid itself in
``docs/images/mermaid-cli/package-lock.json``, and with them the headless
Chrome Puppeteer downloads. Install it once with
``npm ci --prefix docs/images/mermaid-cli`` and
``npx --prefix docs/images/mermaid-cli puppeteer browsers install chrome-headless-shell``
(CI does both). Text is measured in the font the browser finds for the stack,
so the fonts installed decide the layout: CI installs DejaVu (``fonts-dejavu-core``),
the stack's first face. Two renders on one machine are byte-identical (the
SVG id is fixed per file); post-processing only sets a pixel width and height
in place of Mermaid's ``width="100%"`` (so GitHub shows the diagram at its
size instead of stretching it to the column) and strips trailing spaces.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import difflib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CLI_DIR = HERE / "mermaid-cli"
# Trees kept exactly as authored (.markdownlintignore): their Markdown is not checked.
FROZEN = ("docs/archive/", "to-dos/archive/", "to-dos/plans/")
CONFIG_RE = re.compile(r"^%%\s*config:\s*(\{.*\})\s*$")
HEX_RE = re.compile(r"#([0-9A-Fa-f]{6})\b")
RGB_RE = re.compile(r"rgb\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*\)")
FILL_RE = re.compile(r"(?:^|[\s,])fill:\s*(#[0-9A-Fa-f]{6})\b")
COLOR_LINE_RE = re.compile(r"^\s*(style|classDef|linkStyle)\s")
RECT_RE = re.compile(r"^\s*rect\s+rgb")


def _load(name: str):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


P = _load("palette")
AMS = _load("apply_mermaid_style")


def sources(only: str | None = None) -> list[Path]:
    found = sorted(p for p in HERE.rglob("*.mmd") if "node_modules" not in p.parts)
    return [p for p in found if only is None or only in p.as_posix()]


def _dark_hex(h: str, unknown: set[str]) -> str:
    key = h.upper()
    if key in P.MERMAID_DARK_MAP:
        return P.MERMAID_DARK_MAP[key]
    unknown.add(key)
    return h


def dark_source(text: str, unknown: set[str]) -> str:
    """The dark version of a diagram's source: its color lines mapped, pastel boxes kept."""
    out = []
    for ln in text.split("\n"):
        if COLOR_LINE_RE.match(ln):
            fill = FILL_RE.search(ln)
            if not (fill and fill.group(1).upper() in P.MERMAID_KEEP_FILLS):
                ln = HEX_RE.sub(lambda m: _dark_hex(m.group(0), unknown), ln)
        elif RECT_RE.match(ln):

            def rgb(m: re.Match[str]) -> str:
                h = "#" + "".join(f"{int(g):02X}" for g in m.groups())
                d = _dark_hex(h, unknown)
                return "rgb(" + ", ".join(str(int(d[k : k + 2], 16)) for k in (1, 3, 5)) + ")"

            ln = RGB_RE.sub(rgb, ln)
        out.append(ln)
    return "\n".join(out)


def _merge(base: dict, extra: dict) -> dict:
    out = dict(base)
    for k, v in extra.items():
        out[k] = _merge(out[k], v) if isinstance(v, dict) and isinstance(out.get(k), dict) else v
    return out


def diagram_kind(text: str) -> str:
    for ln in text.split("\n"):
        s = ln.strip()
        if s and not s.startswith("%%"):
            return s.split()[0]
    return ""


def build(src: Path, theme: str) -> tuple[str, dict, str]:
    """(diagram text, mmdc configuration, background) for one theme of one source."""
    text = src.read_text(encoding="utf-8")
    own: dict = {}
    for ln in text.split("\n"):
        m = CONFIG_RE.match(ln.strip())
        if m:
            own = _merge(own, json.loads(m.group(1)))
    kind = diagram_kind(text)
    if kind in ("flowchart", "graph") or kind.startswith("stateDiagram"):
        text = text.rstrip("\n") + "\n" + "\n".join(f"  {c}" for c in AMS.classdefs()) + "\n"
    tv = dict(AMS.THEME_VARIABLES)
    background = P.PAPER
    if theme == "dark":
        unknown: set[str] = set()
        tv = {k: _dark_hex(v, unknown) for k, v in tv.items()}
        text = dark_source(text, unknown)
        if unknown:
            raise SystemExit(f"{src}: colors outside the palette: {sorted(unknown)}")
        background = P.MERMAID_DARK
    config = {
        "theme": "base",
        "look": "classic",
        # Mermaid 12 draws some shapes (the stadium) with rough.js, whose control
        # points are random unless seeded: a fixed seed keeps two renders identical.
        "handDrawnSeed": 1,
        "fontFamily": P.FONT_SANS,
        "themeVariables": {**tv, "fontFamily": P.FONT_SANS},
        "flowchart": dict(AMS.FLOWCHART),
    }
    return text, _merge(config, own), background


def _svg_size(svg: str) -> str:
    """Mermaid's ``width="100%"`` and max-width style -> a fixed pixel width and height."""
    m = re.search(r'viewBox="[-\d.]+ [-\d.]+ ([\d.]+) ([\d.]+)"', svg)
    if not m:
        return svg
    w, h = (round(float(x)) for x in m.groups())
    svg = svg.replace('width="100%"', f'width="{w}" height="{h}"', 1)
    return re.sub(r"max-width: [\d.]+px; ", "", svg, count=1)


def mmdc() -> list[str]:
    override = os.environ.get("RUSTYNES_MMDC")
    if override:
        return [override]
    local = CLI_DIR / "node_modules" / ".bin" / "mmdc"
    if not local.exists():
        raise SystemExit(
            f"{local} not found: run `npm ci --prefix {CLI_DIR.relative_to(ROOT)}` and "
            f"`npx --prefix {CLI_DIR.relative_to(ROOT)} puppeteer browsers install "
            'chrome-headless-shell` (docs/images/STYLE.md, "Mermaid")'
        )
    pinned = json.loads((CLI_DIR / "package.json").read_text())["overrides"]["mermaid"]
    have = json.loads((CLI_DIR / "node_modules" / "mermaid" / "package.json").read_text())
    if have["version"] != pinned:
        raise SystemExit(f"Mermaid {have['version']} installed, {pinned} pinned: run npm ci")
    return [str(local)]


def render(src: Path, theme: str, out: Path, work: Path) -> None:
    text, config, background = build(src, theme)
    stem = f"{src.stem}-{theme}"
    tmp = work / src.parent.relative_to(HERE).as_posix().replace("/", "__")
    tmp.mkdir(parents=True, exist_ok=True)
    (tmp / f"{stem}.mmd").write_text(text, encoding="utf-8")
    (tmp / f"{stem}.json").write_text(json.dumps(config, indent=1), encoding="utf-8")
    raw = tmp / f"{stem}.svg"
    cmd = [
        *mmdc(),
        "--quiet",
        "--input", str(tmp / f"{stem}.mmd"),
        "--output", str(raw),
        "--configFile", str(tmp / f"{stem}.json"),
        "--backgroundColor", background,
        "--svgId", f"{src.parent.name}-{stem}",
        "--no-font-embed",
    ]  # fmt: skip
    # CI sets a Puppeteer configuration (Chrome's sandbox off on hosted runners).
    if os.environ.get("RUSTYNES_MMDC_PUPPETEER"):
        cmd += ["--puppeteerConfigFile", os.environ["RUSTYNES_MMDC_PUPPETEER"]]
    res = subprocess.run(cmd, capture_output=True, text=True)
    if res.returncode != 0 or not raw.exists():
        raise SystemExit(f"{src} ({theme}): mmdc failed\n{res.stdout}\n{res.stderr}")
    if res.stderr.strip():
        print(f"{src.relative_to(ROOT)} ({theme}): {res.stderr.strip()}", file=sys.stderr)
    svg = _svg_size(raw.read_text(encoding="utf-8"))
    svg = "\n".join(ln.rstrip() for ln in svg.rstrip("\n").split("\n")) + "\n"
    out.write_text(svg, encoding="utf-8")


def inline_blocks() -> list[str]:
    """Living Markdown files that still hold an inline ```mermaid block."""
    files = subprocess.run(
        ["git", "-C", str(ROOT), "ls-files", "*.md"], capture_output=True, text=True, check=True
    ).stdout.split("\n")
    bad = []
    for f in files:
        if not f or f.startswith(FROZEN) or not (ROOT / f).is_file():
            continue
        for n, ln in enumerate((ROOT / f).read_text(encoding="utf-8").split("\n"), 1):
            if re.match(r"^ {0,3}(`{3,}|~{3,})\s*mermaid\s*$", ln):
                bad.append(f"{f}:{n}: inline Mermaid block (move it to a .mmd source)")
    return bad


def unembedded(srcs: list[Path]) -> list[str]:
    """Sources whose light/dark pair no Markdown file embeds."""
    md = "\n".join(
        (ROOT / f).read_text(encoding="utf-8")
        for f in subprocess.run(
            ["git", "-C", str(ROOT), "ls-files", "*.md"], capture_output=True, text=True, check=True
        ).stdout.split("\n")
        if f and (ROOT / f).is_file()
    )
    bad = []
    for s in srcs:
        light, dark = f"{s.stem}-light.svg", f"{s.stem}-dark.svg"
        pair = re.compile(
            rf'srcset="[^"]*{s.parent.name}/{re.escape(dark)}"><img src="[^"]*'
            rf'{s.parent.name}/{re.escape(light)}"'
        )
        if not pair.search(md):
            bad.append(f"{s.relative_to(ROOT)}: no <picture> embeds {light} and {dark}")
    return bad


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--only")
    ap.add_argument("--jobs", type=int, default=4)
    args = ap.parse_args(argv)
    srcs = sources(args.only)
    if not srcs:
        raise SystemExit("no .mmd source matched")
    mmdc()  # fail early on a missing or unpinned renderer
    work = Path(tempfile.mkdtemp(prefix="rustynes-mermaid-"))
    problems: list[str] = []
    try:
        jobs = []
        for s in srcs:
            for theme in ("light", "dark"):
                final = s.with_name(f"{s.stem}-{theme}.svg")
                out = (work / "out" / final.relative_to(HERE)) if args.check else final
                out.parent.mkdir(parents=True, exist_ok=True)
                jobs.append((s, theme, out, final))
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as ex:
            list(ex.map(lambda j: render(j[0], j[1], j[2], work / "tmp"), jobs))
        for s, theme, out, final in jobs:
            rel = final.relative_to(ROOT)
            if not args.check:
                print(f"wrote {rel}")
                continue
            if not final.exists():
                problems.append(f"{rel}: missing (run render_mermaid.py)")
            elif final.read_bytes() != out.read_bytes():
                diff = difflib.unified_diff(
                    final.read_text(encoding="utf-8").split(">"),
                    out.read_text(encoding="utf-8").split(">"),
                    "committed", "rendered", n=0, lineterm="",
                )  # fmt: skip
                problems.append(
                    f"{rel}: differs from a fresh render\n  " + "\n  ".join(list(diff)[:12])
                )
        if args.check and args.only is None:
            problems += inline_blocks() + unembedded(srcs)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    for p in problems:
        print(p, file=sys.stderr)
    if args.check:
        print(f"{len(srcs)} diagram(s), {2 * len(srcs)} SVG(s) checked, {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
