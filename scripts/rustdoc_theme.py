# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""The API documentation's theme (T-DOCS-API-THEME, v3.8.1): check it, and place its files.

Usage::

    python3 scripts/rustdoc_theme.py flags
    python3 scripts/rustdoc_theme.py check
    python3 scripts/rustdoc_theme.py assemble SITE

The Pages build (web.yml) runs ``cargo doc`` with two extra rustdoc flags,
which ``flags`` prints (absolute paths, for ``RUSTDOCFLAGS``):

- ``--extend-css assets/rustdoc/rustynes-theme.css``: the handbook's colours
  and fonts, laid over rustdoc's built-in ``light`` and ``dark`` themes
  (rustdoc writes it to ``api/theme.css``; the file's header says why these
  two themes are re-coloured rather than replaced);
- ``--html-in-header assets/rustdoc/rustynes-head.html``: the handbook's
  favicon in place of rustdoc's.

The stylesheet names rustdoc's CSS variables and selectors, which are not a
stable interface. ``check`` documents a one-line crate with the pinned
rustdoc and the same flags (under a second, no compilation), then fails if a
variable the theme sets is not one rustdoc defines, if a selector the theme
relies on is gone from rustdoc's stylesheet, or if the two files did not
reach the output. A toolchain move that breaks the theme then fails on its
pull request instead of silently un-theming the site; web.yml runs it on
every build, pull requests included.

``assemble SITE`` runs after the Pages site is put together (``SITE/api`` the
rustdoc, ``SITE/docs`` the handbook) and places what the stylesheet refers
to beside it in ``SITE/api``: the handbook's header logo, its favicon, and
``rustynes-fonts.css``, which imports the handbook's self-hosted font
stylesheet (the privacy plugin names it by a content hash, so it is found
here rather than written into the theme). Nothing is fetched from another
host.
"""

from __future__ import annotations

import argparse
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
THEME = ROOT / "assets" / "rustdoc" / "rustynes-theme.css"
HEAD = ROOT / "assets" / "rustdoc" / "rustynes-head.html"
LOGO = ROOT / "docs" / "assets" / "branding" / "rustynes-logo-header.png"
FAVICON = ROOT / "docs" / "assets" / "branding" / "favicon-32x32.png"

# Selectors the theme's rules hang on, as rustdoc writes them. Each must stay
# in rustdoc's own stylesheet, or the matching rule here no longer applies.
REQUIRED_SELECTORS = [
    ':root[data-theme="light"],:root:not([data-theme])',
    ':root[data-theme="dark"]',
    ":root.sans-serif-fonts",
    "#crate-search,h1,h2,h3,h4,h5,h6,.sidebar,rustdoc-topbar,.search-input,"
    ".search-results .result-name,.item-table dt>a,.out-of-band,.sub-heading,span.since,"
    "a.src,rustdoc-toolbar,summary.hideme,.scraped-example-list,.rustdoc-breadcrumbs,"
    ".search-switcher,ul.all-items,.deprecated-count",
    ".sidebar-crate",
    ".sidebar-crate h2 a",
    ".sidebar-crate h2 .version",
    ".sidebar-crate .logo-container",
]

# The theme's own variables (not rustdoc's), which rustdoc need not define.
OWN_PREFIX = "--rustynes-"


def flags() -> str:
    # RUSTDOCFLAGS is split on whitespace, so a path holding a space would be
    # cut in two; refuse rather than pass rustdoc a wrong file.
    for path in (THEME, HEAD):
        if re.search(r"\s", str(path)):
            raise SystemExit(f"{path}: a path with whitespace cannot go in RUSTDOCFLAGS")
    return f"--extend-css {THEME} --html-in-header {HEAD}"


def assigned_variables(css: str) -> set[str]:
    """Every custom property the stylesheet assigns (``--x:`` in a declaration)."""
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    return set(re.findall(r"(?<![\w-])(--[\w-]+)\s*:", css))


def rule_selectors(css: str) -> set[str]:
    """The selector lists of a stylesheet's rules, whitespace removed after commas."""
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    out = set()
    for m in re.finditer(r"(@?[^{}@;]+)\{", css):
        sel = re.sub(r"\s*,\s*", ",", m.group(1).strip())
        out.add(re.sub(r"\s+", " ", sel))
    return out


def problems(theme_css: str, rustdoc_css: str) -> list[str]:
    """What in the theme no longer matches this rustdoc's stylesheet."""
    found = []
    defined = assigned_variables(rustdoc_css)
    for var in sorted(assigned_variables(theme_css)):
        if not var.startswith(OWN_PREFIX) and var not in defined:
            found.append(f"variable {var} is not one rustdoc defines")
    selectors = rule_selectors(rustdoc_css)
    for sel in REQUIRED_SELECTORS:
        if sel not in selectors:
            found.append(f"selector {sel!r} is gone from rustdoc's stylesheet")
    # Every class, id and custom element the theme's own rules name must be
    # one rustdoc's stylesheet names too, so a misspelt or renamed target in
    # the theme is caught as well as one renamed in rustdoc. Plain HTML
    # elements (h1, a, ...) and attribute selectors (`[data-theme=...]`,
    # which REQUIRED_SELECTORS pins) are not checked here.
    # Searched in rustdoc's selectors only, so a token in a comment or a
    # declaration cannot stand in for one.
    rustdoc_selectors = "\n".join(s for s in selectors if not _at_rule(s))
    for target in sorted(theme_targets(theme_css)):
        # `.x` / `#x` carry their own boundary on the left (`:root.x`,
        # `span.x` are fine); a custom element must not be part of a longer name.
        before = "" if target[0] in ".#" else r"(?<![\w.#-])"
        if not re.search(before + re.escape(target) + r"(?![\w-])", rustdoc_selectors):
            found.append(f"{target} (in the theme's selectors) is not in rustdoc's stylesheet")
    # Attribute selectors (`[data-theme="dark"]`) must be ones rustdoc writes,
    # value included: a misspelt value would silently switch a rule off.
    rustdoc_attrs = set(re.findall(r"\[[^\]]*\]", rustdoc_selectors))
    for attr in sorted(theme_attributes(theme_css)):
        if attr not in rustdoc_attrs:
            found.append(f"{attr} (in the theme's selectors) is not in rustdoc's stylesheet")
    return found


def _at_rule(sel: str) -> bool:
    """An at-rule's prelude (``@media ...``), which rule_selectors() also returns."""
    return sel.startswith("@")


def theme_attributes(css: str) -> set[str]:
    """The attribute selectors (``[x="y"]``) in a stylesheet's selectors, as written.

    Compared as text with rustdoc's, which writes them double-quoted and
    without spaces; the theme follows that spelling."""
    out = set()
    for sel in rule_selectors(css):
        if not _at_rule(sel):
            out.update(re.findall(r"\[[^\]]*\]", sel))
    return out


def theme_targets(css: str) -> set[str]:
    """The classes (``.x``), ids (``#x``) and custom elements (``x-y``) a stylesheet's
    selectors name, including inside ``:not()`` / ``:has()``."""
    out = set()
    for sel in rule_selectors(css):
        if _at_rule(sel):
            continue  # an at-rule's condition, not a selector
        sel = re.sub(r"\[[^\]]*\]", "", sel)  # attribute selectors
        sel = re.sub(r"::?[\w-]+", " ", sel)  # pseudo-class and pseudo-element names
        out.update(re.findall(r"[.#]-?[A-Za-z_][\w-]*", sel))
        out.update(re.findall(r"(?<![\w.#-])[a-z]+(?:-[a-z]+)+(?![\w-])", sel))
    return out


def report(found: list[str], rustdoc: str) -> int:
    """Print the check's findings, or that there are none, with the rustdoc they are about."""
    ver = subprocess.run([rustdoc, "--version"], capture_output=True, text=True, check=False)
    version = ver.stdout.strip() if ver.returncode == 0 else f"{rustdoc} (version unknown)"
    if not found:
        print(f"API theme matches {version}")
        return 0
    print(f"API theme against {version}:", file=sys.stderr)
    for f in found:
        print(f"  {f}", file=sys.stderr)
    return 1


def check(rustdoc: str = "rustdoc") -> int:
    with tempfile.TemporaryDirectory(prefix="rustdoc-theme-") as t:
        tmp = Path(t)
        src = tmp / "lib.rs"
        src.write_text("//! Theme check.\n/// An item.\npub struct Item;\n", encoding="utf-8")
        out = tmp / "doc"
        cmd = [
            rustdoc,
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            "theme_check",
            "-D",
            "warnings",
            "--extend-css",
            str(THEME),
            "--html-in-header",
            str(HEAD),
            "-o",
            str(out),
            str(src),
        ]
        run = subprocess.run(cmd, capture_output=True, text=True, check=False)
        if run.returncode != 0:
            print(run.stderr, file=sys.stderr)
            print("rustdoc failed with the theme's flags", file=sys.stderr)
            return 1
        found = []
        sheets = sorted((out / "static.files").glob("rustdoc-*.css"))
        if len(sheets) != 1:
            found.append(f"expected one static.files/rustdoc-*.css, found {len(sheets)}")
        else:
            found += problems(
                THEME.read_text(encoding="utf-8"), sheets[0].read_text(encoding="utf-8")
            )
        theme_out = out / "theme.css"
        if not theme_out.is_file() or theme_out.read_bytes() != THEME.read_bytes():
            found.append("theme.css in the output is missing or differs from the theme")
        crate_page = out / "theme_check" / "index.html"
        if not crate_page.is_file():
            found.append("rustdoc wrote no theme_check/index.html: its output layout has changed")
            return report(found, rustdoc)
        page = crate_page.read_text(encoding="utf-8")
        if 'href="../theme.css"' not in page:
            found.append("the crate page does not link theme.css")
        if "rustynes-favicon.png" not in page:
            found.append("the crate page does not carry the html-in-header icon script")
        # What the head script and the theme's rules read from rustdoc's page.
        for needle, what in (
            ('<meta name="rustdoc-vars"', "the rustdoc-vars meta (the favicon script's root)"),
            ('data-root-path="', "the data-root-path attribute (the favicon script's root)"),
            ('class="sidebar-crate"', "the sidebar's crate block (the emblem band)"),
            ('class="docblock', "a docblock (the link hover colour)"),
        ):
            if needle not in page:
                found.append(f"the crate page lacks {what}")
        # The head script runs where rustdoc puts `--html-in-header` (the end
        # of <head>), and needs the meta and rustdoc's icon links before it,
        # and the crate page's root to be "../".
        script = page.find("rustynes-favicon.png")
        meta = page.find('<meta name="rustdoc-vars"')
        icons = [m.start() for m in re.finditer(r'<link[^>]*\brel="[^"]*\bicon\b', page)]
        if meta < 0 or script < 0 or meta > script:
            found.append("the rustdoc-vars meta no longer comes before the html-in-header script")
        if not icons or script < 0 or icons[-1] > script:
            found.append("rustdoc's icon links no longer all come before the html-in-header script")
        if 'data-root-path="../"' not in page:
            found.append('the crate page\'s data-root-path is not "../"')
        return report(found, rustdoc)


def assemble(site: Path) -> int:
    api = site / "api"
    fonts = sorted(
        (site / "docs" / "assets" / "external" / "fonts.googleapis.com").glob("css.*.css")
    )
    if not (api / "theme.css").is_file():
        raise SystemExit(f"{api}/theme.css not found: build the rustdoc with `flags` first")
    shutil.copyfile(LOGO, api / "rustynes-logo.png")
    shutil.copyfile(FAVICON, api / "rustynes-favicon.png")
    head = "/* The handbook's self-hosted fonts (scripts/rustdoc_theme.py assemble). */\n"
    if len(fonts) != 1:
        # Not fatal: the fonts are cosmetic, and failing here would hold back
        # the whole Pages deploy (demo, handbook, policy). The theme falls
        # back to rustdoc's own fonts; the warning shows in the run.
        print(
            f"::warning::expected the handbook's one self-hosted font stylesheet, found "
            f"{len(fonts)}{': ' if fonts else ''}{', '.join(f.name for f in fonts)}; "
            "the API pages keep rustdoc's fonts"
        )
        (api / "rustynes-fonts.css").write_text(head, encoding="utf-8")
        return 0
    rel = fonts[0].relative_to(site).as_posix()
    (api / "rustynes-fonts.css").write_text(head + f'@import url("../{rel}");\n', encoding="utf-8")
    print(f"API theme files placed in {api} (fonts: {rel})")
    return 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("flags", help="print the RUSTDOCFLAGS the Pages build adds")
    c = sub.add_parser("check", help="check the theme against the installed rustdoc")
    c.add_argument("--rustdoc", default="rustdoc")
    a = sub.add_parser("assemble", help="place the theme's files in SITE/api")
    a.add_argument("site", type=Path)
    args = ap.parse_args(argv)
    if args.cmd == "flags":
        print(flags())
        return 0
    if args.cmd == "check":
        return check(args.rustdoc)
    return assemble(args.site)


if __name__ == "__main__":
    sys.exit(main())
