#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Render every Mermaid diagram to a light and a dark SVG (docs/images/STYLE.md, "Mermaid").

Usage (from anywhere):
    python3 docs/images/render_mermaid.py              render every docs/images/**/*.mmd
    python3 docs/images/render_mermaid.py --check      re-render into a scratch folder and
                                                       fail if a committed SVG differs, a
                                                       source has no pair or no <picture>, a
                                                       render is over 830 px wide or not in
                                                       REUSE.toml, or a living Markdown file
                                                       holds an inline ```mermaid block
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
  (``palette.MERMAID_KEEP_FILLS``): such a box keeps its fill and text, and
  only its border maps, since the border sits against the ground.
  The ground is ``palette.MERMAID_DARK`` (#212830), a deliberate exception to
  the plots' #262C36 (maintainer, 2026-12-21). A color outside both tables
  stops the run, as it would not change between the two versions.

The renderer is pinned: ``@mermaid-js/mermaid-cli`` and Mermaid itself in
``docs/images/mermaid-cli/package-lock.json``, and with them the headless
Chrome Puppeteer downloads. Install it once with
``npm ci --prefix docs/images/mermaid-cli --ignore-scripts`` and
``docs/images/mermaid-cli/node_modules/.bin/puppeteer browsers install chrome-headless-shell``
(CI does both), then ``pip install --require-hashes -r docs/images/requirements.txt`` and
``python3 docs/images/embed_font.py --fetch``. The text is measured in the
pinned DejaVu 2.37 faces that fetch puts in ``mermaid-cli/fonts/``, the only
fonts ``mermaid-cli/fonts.conf`` lets the renderer see, and each SVG then
embeds a subset of the same faces holding the glyphs it draws (v3.8.1,
T-DOCS-MERMAID-FONTS; ``embed_font.py``), so a label keeps its measured size in
any viewer. Two renders are byte-identical (the SVG id is fixed per file, the
subset is deterministic); post-processing sets a pixel width and height in
place of Mermaid's ``width="100%"`` (so GitHub shows the diagram at its size
instead of stretching it to the column), gives a sequence diagram's autonumber
digits the figure stack, embeds the font and strips trailing spaces. A render
wider than ``MAX_WIDTH`` (830 px, GitHub's content column) fails ``--check``,
as does one missing from ``REUSE.toml``'s embedded-font annotation.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import difflib
import html
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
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
FILL_RE = re.compile(r"(?:^|[\s,;])fill\s*:\s*(#[0-9A-Fa-f]{6})\b", re.IGNORECASE)
# Every color value on a style line: a value that is not a 6-digit hex (3- or
# 8-digit hex, rgb()/rgba(), a named color) is refused, since the dark mapping
# could not change it.
VALUE_RE = re.compile(r"(?:^|[\s,;])(?:fill|stroke|color)\s*:\s*([^,;\s]+)", re.IGNORECASE)
# A source carries neither: the theme and the classes are the render's.
SOURCE_FORBIDDEN_RE = re.compile(r"^\s*(%%\s*\{|classDef\s|---\s*$)")
SIX_HEX_RE = re.compile(r"#[0-9A-Fa-f]{6}")
STROKE_RE = re.compile(r"((?:^|[\s,;])stroke\s*:\s*)(#[0-9A-Fa-f]{6})\b", re.IGNORECASE)
# One render may take this long before it is given up (a wedged browser).
RENDER_TIMEOUT_S = 180
COLOR_LINE_RE = re.compile(r"^\s*(style|classDef|linkStyle)\s")
RECT_RE = re.compile(r"^\s*rect\s+(.+?)\s*$", re.IGNORECASE)


def _load(name: str):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


P = _load("palette")
AMS = _load("apply_mermaid_style")
EF = _load("embed_font")
# The widest a render may be: GitHub shows an image at its own size in its
# content column (about 830-880 px wide beside the repository's sidebar) and
# scales a wider one down, text and all (docs/images/STYLE.md, "Mermaid").
MAX_WIDTH = 830


def sources(only: str | None = None) -> list[Path]:
    found = sorted(p for p in HERE.rglob("*.mmd") if "node_modules" not in p.parts)
    return [p for p in found if only is None or only in p.as_posix()]


def _dark_hex(h: str, unknown: set[str]) -> str:
    key = h.upper()
    if key in P.MERMAID_DARK_MAP:
        return P.MERMAID_DARK_MAP[key]
    unknown.add(key)
    return h


def dark_source(text: str, unknown: set[str], kind: str = "sequenceDiagram") -> str:
    """The dark version of a diagram's source: its color lines mapped, pastel boxes kept."""
    out = []
    for ln in text.split("\n"):
        if COLOR_LINE_RE.match(ln):
            for v in VALUE_RE.findall(ln):
                if not SIX_HEX_RE.fullmatch(v) and v.lower() not in ("none", "transparent"):
                    unknown.add(v)
            fill = FILL_RE.search(ln)
            if not (fill and fill.group(1).upper() in P.MERMAID_KEEP_FILLS):
                ln = HEX_RE.sub(lambda m: _dark_hex(m.group(0), unknown), ln)
            else:
                for h in HEX_RE.findall(ln):
                    key = f"#{h}".upper()
                    if key not in P.MERMAID_KEEP_FILLS and key not in P.MERMAID_DARK_MAP:
                        unknown.add(key)
                # A pastel box keeps its fill and text, but its border sits against
                # the ground, so the border maps (the wine MiSTer box's maroon 700
                # would be 1.08:1 on the dark ground; its dark 700 is not).
                ln = STROKE_RE.sub(lambda m: m.group(1) + _dark_hex(m.group(2), unknown), ln)
        # `rect` opens a shaded region in a sequence diagram only; in a
        # flowchart it can be a node's name.
        elif kind == "sequenceDiagram" and RECT_RE.match(ln):

            def rgb(m: re.Match[str]) -> str:
                if any(int(g) > 255 for g in m.groups()):
                    unknown.add(m.group(0))
                    return m.group(0)
                h = "#" + "".join(f"{int(g):02X}" for g in m.groups())
                d = _dark_hex(h, unknown)
                return "rgb(" + ", ".join(str(int(d[k : k + 2], 16)) for k in (1, 3, 5)) + ")"

            color = RECT_RE.match(ln).group(1)  # type: ignore[union-attr]
            if not RGB_RE.fullmatch(color):  # rgba(), a hex, a name: refused
                unknown.add(color)
            ln = RGB_RE.sub(rgb, ln)
        out.append(ln)
    return "\n".join(out)


COLOR_KEY_RE = re.compile(r"(color|bkg|background|border|fill|line|stroke)", re.IGNORECASE)
COLOR_VALUE_RE = re.compile(r"^\s*(#|(rgb|rgba|hsl|hsla)\s*\()", re.IGNORECASE)


def _dark_theme_value(key: str, value: object, unknown: set[str]) -> object:
    if not isinstance(value, str):
        return value
    if HEX_RE.fullmatch(value):
        return _dark_hex(value, unknown)
    if COLOR_VALUE_RE.match(value) or COLOR_KEY_RE.search(key):
        unknown.add(f"{key}={value}")
    return value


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
    for n, ln in enumerate(text.split("\n"), 1):
        # One statement per line: `A; style A fill:...` would hide a style from the
        # color checks, which read a line's start.
        if re.search(r";\s*(style|classDef|linkStyle|class)\s", re.sub(r'"[^"]*"', "", ln)):
            raise SystemExit(f"{src}:{n}: one statement per line (a style after `;`)")
        if SOURCE_FORBIDDEN_RE.match(ln):
            raise SystemExit(
                f"{src}:{n}: a source carries no init directive, front matter or classDef "
                '(the render adds both: docs/images/STYLE.md, "Mermaid")'
            )
    own: dict = {}
    for ln in text.split("\n"):
        m = CONFIG_RE.match(ln.strip())
        if m:
            try:
                own = _merge(own, json.loads(m.group(1)))
            except json.JSONDecodeError as e:
                raise SystemExit(f"{src}: its %% config: line is not JSON ({e})") from None
    kind = diagram_kind(text)
    if kind in ("flowchart", "graph") or kind.startswith("stateDiagram"):
        text = text.rstrip("\n") + "\n" + "\n".join(f"  {c}" for c in AMS.classdefs()) + "\n"
    tv = {**AMS.THEME_VARIABLES, **own.pop("themeVariables", {})}
    background = P.PAPER
    if theme == "dark":
        unknown: set[str] = set()
        # Only color values map (a theme variable can be a size or a font); a
        # color written any other way than #RRGGBB is refused, not passed through.
        tv = {k: _dark_theme_value(k, v, unknown) for k, v in tv.items()}
        text = dark_source(text, unknown, kind)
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
    # Only the root <svg> tag: a <marker> has a viewBox of its own.
    root = re.search(r"<svg\b[^>]*>", svg)
    m = root and re.search(r'viewBox="[-\d.]+ [-\d.]+ ([\d.]+) ([\d.]+)"', root.group(0))
    if not root or not m or 'width="100%"' not in root.group(0):
        raise ValueError('not a Mermaid SVG: its <svg> has no viewBox or no width="100%"')
    w, h = (round(float(x)) for x in m.groups())
    tag = re.sub(r'\sheight="[^"]*"', "", root.group(0), count=1)  # never two heights
    tag = tag.replace('width="100%"', f'width="{w}" height="{h}"', 1)
    tag = re.sub(r"max-width: [\d.]+px;\s*", "", tag, count=1)
    return svg[: root.start()] + tag + svg[root.end() :]


def _visible_labels(svg: str) -> str:
    """Let a label run past its box rather than be cut off.

    Mermaid sizes each label's ``<foreignObject>`` to the text as DejaVu Sans
    measured it, and a foreignObject clips what overflows. The embedded subset
    (``embed_font.py``) makes the reader's face the measured one; this rule
    stays for a viewer that ignores ``@font-face`` in an SVG, which gets the
    next family in ``FONT_SANS``: one 6% wider cut the last characters off a
    label in a test, and with this rule they show (``docs/images/STYLE.md``,
    "Mermaid").
    """
    m = re.search(r'<svg\b[^>]*\bid="([^"]+)"', svg)
    if not m or "<style>" not in svg:
        raise ValueError("not a Mermaid SVG: no root id or no <style>")
    return svg.replace("<style>", f"<style>#{m.group(1)} foreignObject{{overflow:visible}}", 1)


def mmdc() -> list[str]:
    override = os.environ.get("RUSTYNES_MMDC")
    if override:
        return [override]
    local = CLI_DIR / "node_modules" / ".bin" / "mmdc"
    if not local.exists():
        raise SystemExit(
            f"{local} not found: run `npm ci --prefix docs/images/mermaid-cli --ignore-scripts` and "
            '`docs/images/mermaid-cli/node_modules/.bin/puppeteer browsers install chrome-headless-shell` (docs/images/STYLE.md, "Mermaid")'
        )
    manifest = json.loads((CLI_DIR / "package.json").read_text(encoding="utf-8"))
    lock = json.loads((CLI_DIR / "package-lock.json").read_text(encoding="utf-8"))
    for name, pinned in (
        ("mermaid", manifest["overrides"]["mermaid"]),
        ("@mermaid-js/mermaid-cli", manifest["dependencies"]["@mermaid-js/mermaid-cli"]),
        # Puppeteer pins the headless Chrome, which measures the text.
        ("puppeteer", lock["packages"]["node_modules/puppeteer"]["version"]),
    ):
        installed = CLI_DIR / "node_modules" / name / "package.json"
        if not installed.is_file():
            raise SystemExit(f"{name} is not installed: run `npm ci` (see above)")
        have = json.loads(installed.read_text(encoding="utf-8"))
        if have["version"] != pinned:
            raise SystemExit(f"{name} {have['version']} installed, {pinned} pinned: run npm ci")
    return [str(local)]


def render(src: Path, theme: str, out: Path, work: Path, cli: list[str]) -> None:
    text, config, background = build(src, theme)
    stem = f"{src.stem}-{theme}"
    tmp = work / src.parent.relative_to(HERE).as_posix().replace("/", "__")
    tmp.mkdir(parents=True, exist_ok=True)
    (tmp / f"{stem}.mmd").write_text(text, encoding="utf-8")
    (tmp / f"{stem}.json").write_text(json.dumps(config, indent=1), encoding="utf-8")
    raw = tmp / f"{stem}.svg"
    cmd = [
        *cli,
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
    # The font settings that change a text's measured box (hinting) come from
    # mermaid-cli/fonts.conf, not the machine: Ubuntu's hintslight made a
    # sequence diagram 14 px taller in CI than on a machine with hinting off.
    env = {**os.environ, "FONTCONFIG_FILE": str(CLI_DIR / "fonts.conf")}
    try:
        res = subprocess.run(
            cmd, capture_output=True, text=True, env=env, timeout=RENDER_TIMEOUT_S, check=False
        )
    except subprocess.TimeoutExpired:
        raise SystemExit(f"{src} ({theme}): mmdc gave no answer in {RENDER_TIMEOUT_S} s") from None
    if res.returncode != 0 or not raw.exists():
        raise SystemExit(f"{src} ({theme}): mmdc failed\n{res.stdout}\n{res.stderr}")
    if res.stderr.strip():
        print(f"{src.relative_to(ROOT)} ({theme}): {res.stderr.strip()}", file=sys.stderr)
    svg = _visible_labels(_svg_size(raw.read_text(encoding="utf-8")))
    # A sequence diagram's autonumber digits are drawn in a bare `sans-serif`
    # (a presentation attribute no CSS rule overrides): the renderer resolves it
    # to DejaVu Sans, a reader's browser to its own face. The figure stack puts
    # them in the embedded face too.
    stack = html.escape(P.FONT_SANS, quote=True)
    svg = svg.replace('font-family="sans-serif"', f'font-family="{stack}"')
    svg = "\n".join(ln.rstrip() for ln in svg.rstrip("\n").split("\n")) + "\n"
    out.write_text(svg, encoding="utf-8")


def glyphs(svgs: list[Path]) -> dict[str, dict]:
    """The characters each SVG draws, per face, read in the pinned Chrome (glyphs.mjs)."""
    if not svgs:
        return {}
    env = {**os.environ, "FONTCONFIG_FILE": str(CLI_DIR / "fonts.conf")}
    cmd = ["node", str(CLI_DIR / "glyphs.mjs"), *map(str, svgs)]
    # A browser launch, then one page per SVG: the limit grows with the batch.
    limit = RENDER_TIMEOUT_S + 10 * len(svgs)
    try:
        res = subprocess.run(
            cmd, capture_output=True, text=True, env=env, timeout=limit, check=False
        )
    except subprocess.TimeoutExpired:
        raise SystemExit(f"glyphs.mjs gave no answer in {limit} s") from None
    if res.returncode != 0:
        raise SystemExit(f"glyphs.mjs failed\n{res.stdout}\n{res.stderr}")
    return json.loads(res.stdout)


def embed_fonts(svgs: list[Path], jobs: int) -> None:
    """Embed in each SVG the subset of DejaVu Sans it draws (embed_font.py)."""
    found: dict[str, dict] = {}
    # One browser per batch: a launch costs more than reading a page.
    batch = max(1, -(-len(svgs) // max(1, jobs)))
    parts = [svgs[i : i + batch] for i in range(0, len(svgs), batch)]
    ex = concurrent.futures.ThreadPoolExecutor(max_workers=max(1, jobs))
    try:
        for res in ex.map(glyphs, parts):
            found.update(res)
    finally:
        ex.shutdown(wait=True, cancel_futures=True)
    for svg in svgs:
        try:
            embedded = EF.embed(svg.read_text(encoding="utf-8"), found[str(svg)])
        except (SystemExit, ValueError) as e:
            # The scratch path ends <document>__.../<name>-<theme>.svg: name both.
            raise SystemExit(f"{svg.parent.name}/{svg.name}: {e}") from None
        svg.write_text(embedded, encoding="utf-8")


def svg_width(svg: Path) -> int:
    """The root <svg>'s pixel width (``_svg_size`` writes it); refused when it is not one."""
    root = re.search(r"<svg\b[^>]*>", svg.read_text(encoding="utf-8"))
    m = root and re.search(r'\swidth="(\d+)"', root.group(0))
    if not m:
        raise SystemExit(f"{svg}: its <svg> has no pixel width")
    return int(m.group(1))


# A Mermaid fence at any indentation, inside a block quote too, in any case, with
# or without attributes after the info string.
FENCE_RE = re.compile(r"^[ \t]*(?:>[ \t]*)*(`{3,}|~{3,})[ \t]*\{?\.?mermaid\b", re.IGNORECASE)


def _living_markdown() -> list[str]:
    files = subprocess.run(
        ["git", "-C", str(ROOT), "ls-files", "*.md"], capture_output=True, text=True, check=True
    ).stdout.split("\n")
    return [f for f in files if f and not f.startswith(FROZEN) and (ROOT / f).is_file()]


OPEN_FENCE_RE = re.compile(r"^[ \t]*(?:>[ \t]*)*(`{3,}|~{3,})")


def _markdown_lines(text: str) -> list[tuple[int, str, bool]]:
    """(line number, line, opens a fence) for every line outside fenced code and comments.

    A fence's opening line is kept (it says what the block is); the lines inside it
    and its closing line are not, so a fence quoted inside a longer one is example
    text, not a diagram. HTML comments are recognized only outside fences (a `<!--`
    in a code example opens nothing) and are blanked, line by line.
    """
    out: list[tuple[int, str, bool]] = []
    fence: str | None = None
    in_comment = False
    for n, raw in enumerate(text.split("\n"), 1):
        if fence is not None:
            m = OPEN_FENCE_RE.match(raw)
            if (
                m
                and m.group(1)[0] == fence[0]
                and len(m.group(1)) >= len(fence)
                and not raw[m.end() :].strip()
            ):
                fence = None
            continue
        ln, rest = "", raw
        while rest:
            if in_comment:
                end = rest.find("-->")
                if end < 0:
                    rest = ""
                else:
                    in_comment, rest = False, rest[end + 3 :]
            else:
                start = rest.find("<!--")
                if start < 0:
                    ln, rest = ln + rest, ""
                else:
                    ln, rest, in_comment = ln + rest[:start], rest[start + 4 :], True
        m = OPEN_FENCE_RE.match(ln)
        # A backtick fence's info string holds no backtick (CommonMark).
        if m and m.group(1)[0] == "`" and "`" in ln[m.end() :]:
            m = None
        if m:
            fence = m.group(1)
        out.append((n, ln, bool(m)))
    return out


def _top_level_fences(f: str) -> set[int]:
    text = (ROOT / f).read_text(encoding="utf-8")
    return {n for n, _, opens in _markdown_lines(text) if opens}


def inline_blocks() -> list[str]:
    """Living Markdown files that still hold an inline ```mermaid block."""
    bad = []
    for f in _living_markdown():
        for n, ln in enumerate((ROOT / f).read_text(encoding="utf-8").split("\n"), 1):
            if FENCE_RE.match(ln) and n in _top_level_fences(f):
                bad.append(f"{f}:{n}: inline Mermaid block (move it to a .mmd source)")
    return bad


PICTURE_RE = re.compile(
    r'<picture><source media="\(prefers-color-scheme: dark\)" srcset="([^"]+)">'
    r'<img src="([^"]+)" alt="[^"]*"></picture>'
)


def embedded_pairs() -> set[tuple[Path, Path]]:
    """Every (dark, light) pair a living Markdown file embeds, resolved from that file."""
    pairs = set()
    for f in _living_markdown():
        doc = ROOT / f
        # A <picture> in an HTML comment or in fenced code embeds nothing.
        text = "\n".join(
            ln for _, ln, opens in _markdown_lines(doc.read_text(encoding="utf-8")) if not opens
        )
        for m in PICTURE_RE.finditer(text):
            dark, light = (Path(os.path.normpath(doc.parent / g)) for g in m.groups())
            pairs.add((dark, light))
    return pairs


def unembedded(srcs: list[Path]) -> list[str]:
    """Sources whose light/dark pair no living Markdown file embeds by a path that resolves."""
    pairs = embedded_pairs()
    bad = []
    for s in srcs:
        light = s.with_name(f"{s.stem}-light.svg")
        dark = s.with_name(f"{s.stem}-dark.svg")
        if (dark, light) not in pairs:
            bad.append(f"{s.relative_to(ROOT)}: no <picture> embeds {light.name} and {dark.name}")
    return bad


# The licence expression of a render: our drawing and the embedded font's two.
FONT_LICENSES = ("GPL-3.0-or-later", "Bitstream-Vera", "LicenseRef-Arev-Fonts")


def font_licensed(reuse_toml: str) -> set[str]:
    """The paths REUSE.toml labels with all of ``FONT_LICENSES``."""
    listed: set[str] = set()
    for ann in tomllib.loads(reuse_toml).get("annotations", []):
        expr = str(ann.get("SPDX-License-Identifier", ""))
        # Every licence joined by AND: an OR (or a missing term) is not the
        # licence of a drawing that embeds the font.
        terms = [s.strip() for s in expr.split(" AND ")]
        if set(FONT_LICENSES) <= set(terms) and not any(" " in s for s in terms):
            paths = ann.get("path", [])
            listed.update([paths] if isinstance(paths, str) else paths)
    return listed


def unlicensed(srcs: list[Path]) -> list[str]:
    """Renders REUSE.toml does not label with the embedded font's licences.

    Each render carries a subset of DejaVu Sans (embed_font.py), so it is
    GPL-3.0-or-later AND Bitstream-Vera AND LicenseRef-Arev-Fonts; the
    annotation lists every render by name, as a glob would also catch the
    plots, which embed no font.
    """
    listed = font_licensed((ROOT / "REUSE.toml").read_text(encoding="utf-8"))
    bad = []
    for s in srcs:
        for theme in ("light", "dark"):
            rel = s.with_name(f"{s.stem}-{theme}.svg").relative_to(ROOT).as_posix()
            if rel not in listed:
                bad.append(f"{rel}: not in REUSE.toml's embedded-font annotation")
    return bad


def orphans(srcs: list[Path]) -> list[str]:
    """Rendered pairs whose .mmd source is gone (a source deleted, its SVGs left)."""
    stems = {(s.parent, s.stem) for s in srcs}
    bad = []
    for theme in ("light", "dark"):
        for svg in sorted(HERE.rglob(f"*-{theme}.svg")):
            if "node_modules" in svg.parts:
                continue
            stem = svg.name[: -len(f"-{theme}.svg")]
            if (svg.parent, stem) not in stems and _is_mermaid(svg, stem, theme):
                bad.append(f"{svg.relative_to(ROOT)}: a Mermaid render with no {stem}.mmd")
    return bad


def _is_mermaid(svg: Path, stem: str, theme: str) -> bool:
    # Every render's root id is fixed by --svgId: <folder>-<name>-<theme>.
    head = svg.read_text(encoding="utf-8")[:600]
    return f'id="{svg.parent.name}-{stem}-{theme}"' in head


def _check_font() -> None:
    """Refuse to render unless text is measured in the pinned DejaVu Sans (fonts.conf)."""
    EF.verify()  # the fetched faces and the pinned fontTools and Brotli
    if shutil.which("fc-match") is None:
        # The check that fonts.conf is read at all (a malformed file is
        # silently ignored, and the machine's fonts measure the text).
        raise SystemExit("no fc-match (fontconfig): the pinned fonts could not be confirmed")
    env = {**os.environ, "FONTCONFIG_FILE": str(CLI_DIR / "fonts.conf")}
    res = subprocess.run(
        ["fc-match", "-f", "%{family}\t%{file}", "DejaVu Sans"],
        capture_output=True,
        text=True,
        env=env,
        check=False,
    )
    if res.returncode != 0:
        raise SystemExit(f"fc-match failed ({res.returncode}): {res.stderr.strip()}")
    got = res.stdout
    fam, _, file = got.partition("\t")
    pinned = (EF.FONT_DIR / "DejaVuSans.ttf").resolve()
    if fam.split(",")[0] != "DejaVu Sans" or not file or Path(file).resolve() != pinned:
        raise SystemExit(
            f"fontconfig gives {got!r}, not the pinned {EF.FONT_DIR / 'DejaVuSans.ttf'}: "
            "renders would not match CI"
        )


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--only")
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--out", type=Path, help="with --check: keep every fresh render here")
    args = ap.parse_args(argv)
    srcs = sources(args.only)
    if not srcs:
        raise SystemExit("no .mmd source matched")
    cli = mmdc()  # fails early on a missing or unpinned renderer
    _check_font()
    work = Path(tempfile.mkdtemp(prefix="rustynes-mermaid-"))
    problems: list[str] = []
    try:
        jobs = []
        for s in srcs:
            for theme in ("light", "dark"):
                final = s.with_name(f"{s.stem}-{theme}.svg")
                # Always into the scratch folder first: a committed SVG is
                # replaced only once its render and its font are both done.
                out = work / "out" / final.relative_to(HERE)
                out.parent.mkdir(parents=True, exist_ok=True)
                jobs.append((s, theme, out, final))
        ex = concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs)
        try:
            futures = [ex.submit(render, s, th, o, work / "tmp", cli) for s, th, o, _ in jobs]
            for f in concurrent.futures.as_completed(futures):
                f.result()
        finally:
            ex.shutdown(wait=True, cancel_futures=True)
        embed_fonts([o for _, _, o, _ in jobs], args.jobs)
        for s, theme, out, final in jobs:
            rel = final.relative_to(ROOT)
            width = svg_width(out)
            if width > MAX_WIDTH:
                problems.append(
                    f"{rel}: {width} px wide, over the {MAX_WIDTH} px a GitHub page shows "
                    'unscaled (re-lay it out: docs/images/STYLE.md, "Mermaid")'
                )
            if not args.check:
                shutil.copyfile(out, final)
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
            problems += inline_blocks() + unembedded(srcs) + orphans(srcs) + unlicensed(srcs)
    finally:
        try:
            if args.check and args.out is not None and (work / "out").exists():
                shutil.copytree(work / "out", args.out, dirs_exist_ok=True)
        finally:
            shutil.rmtree(work, ignore_errors=True)
    for p in problems:
        print(p, file=sys.stderr)
    if args.check:
        print(f"{len(srcs)} diagram(s), {2 * len(srcs)} SVG(s) checked, {len(problems)} problem(s)")
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
