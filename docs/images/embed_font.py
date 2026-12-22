#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Embed a subset of DejaVu Sans in each Mermaid SVG (docs/images/STYLE.md, "Mermaid").

Usage:
    python3 docs/images/embed_font.py --fetch    download the pinned DejaVu 2.37
                                                 release into mermaid-cli/fonts/
    python3 docs/images/embed_font.py --verify   check the fetched files and the
                                                 pinned fontTools and Brotli

A diagram's labels are laid out in DejaVu Sans: Mermaid sizes every box to the
text as the renderer measured it. A reader whose browser has no DejaVu Sans
gets another face, and a wider one overruns its boxes. So every render carries
the font itself (v3.8.1, T-DOCS-MERMAID-FONTS): ``render_mermaid.py`` calls
``embed()`` on each SVG, which adds one ``@font-face`` rule per face the
diagram draws, a WOFF2 subset holding only the glyphs it uses, as a base64
``data:`` URL at the head of the SVG's ``<style>``.

The face is declared under the family name every label already asks for
first, ``DejaVu Sans`` (``palette.FONT_SANS``). A font defined by ``@font-face``
is matched before an installed font of the same name (CSS Fonts 4, "Font
matching algorithm"), so each rule that names the stack, Mermaid's CSS, its
``style`` attributes and the ``font-family`` attributes of a sequence
diagram's ``<text>``, draws with the embedded subset, installed DejaVu or not;
nothing in the SVG is rewritten but the ``<style>`` head. A character outside
the subset would fall back to the next family, so the subset holds every
character the diagram draws: ``mermaid-cli/glyphs.mjs`` reads them, per face,
from the computed style of every text node in the pinned headless Chrome (a
``<b>`` label, or a state diagram's bold state title, needs the bold face).
Bold and oblique faces are added only where a diagram draws them.

The font is the upstream DejaVu 2.37 release, fetched by ``--fetch`` and
checked against the SHA-256 sums below, not the machine's own copy: Arch's
package is a later snapshot (2.37+18) whose bytes differ from Ubuntu's, and
the subset is compared byte for byte in CI. ``mermaid-cli/fonts.conf`` makes
the same four files the ONLY fonts the renderer sees, so the text is measured
in exactly the outlines it is then drawn with.

Deterministic: the same characters give the same bytes (checked by two
renders compared byte for byte). fontTools and Brotli are pinned in
``requirements.txt`` and checked here; the subset keeps the source's own
``head`` dates (``recalc_timestamp`` off), drops the hinting and the FontForge
timestamp table (``FFTM``), and keeps glyphs in the source's order.

Licence: the Bitstream Vera licence (with its Arev twin for the glyphs DejaVu
took from Arev; DejaVu's own changes are public domain) allows copying,
modifying and distributing the fonts, embedded in a document included, on two
conditions met here: the copyright, trademark and permission notices go with
every copy, so the subset keeps the ``name`` table's copyright (ID 0) and
licence (IDs 13 and 14) records; and a modified font must not be named with
"Bitstream", "Vera", "Arev" or "Tavmjong Bah", which "DejaVu Sans" is not.
``REUSE.toml`` labels the SVGs with both licences; their texts are in
``LICENSES/``.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import io
import re
import sys
import tarfile
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
FONT_DIR = HERE / "mermaid-cli" / "fonts"
FAMILY = "DejaVu Sans"
RELEASE_URL = (
    "https://github.com/dejavu-fonts/dejavu-fonts/releases/download/"
    "version_2_37/dejavu-fonts-ttf-2.37.tar.bz2"
)
RELEASE_SHA256 = "fa9ca4d13871dd122f61258a80d01751d603b4d3ee14095d65453b4e846e17d7"
# face -> (file in the release, SHA-256, CSS font-weight, CSS font-style)
FACES = {
    "regular": (
        "DejaVuSans.ttf",
        "7da195a74c55bef988d0d48f9508bd5d849425c1770dba5d7bfc6ce9ed848954",
        400,
        "normal",
    ),
    "bold": (
        "DejaVuSans-Bold.ttf",
        "e6476c1b80502924294eed40894c5b18e06c181444ca953e5334262df9c27724",
        700,
        "normal",
    ),
    "oblique": (
        "DejaVuSans-Oblique.ttf",
        "4af75fa16ee6d3ad43e1ecec41862c24954af26a55c6bb1ebb27bd486a50f5f4",
        400,
        "oblique",
    ),
    "bold-oblique": (
        "DejaVuSans-BoldOblique.ttf",
        "eb436dca0c2594b73d8b603b892e374fdfd8d885d25ffb4f18df4c4c0b49e50f",
        700,
        "oblique",
    ),
}
LICENSE_FILE = ("LICENSE", "7a083b136e64d064794c3419751e5c7dd10d2f64c108fe5ba161eae5e5958a93")
# The name records kept: family and style (1-6) plus the notices the licence
# requires in every copy (0 copyright, 13 licence, 14 licence URL).
NAME_IDS = [0, 1, 2, 3, 4, 5, 6, 13, 14]
# The first family of every computed font-family stack a diagram may use.
STACK_RE = re.compile(r"""^\s*["']?DejaVu Sans["']?\s*(,|$)""")
FONT_FACE_RE = re.compile(r"@font-face\{")


def _sha256(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def fetch() -> None:
    """Download the pinned release and unpack the four faces and the LICENSE."""
    FONT_DIR.mkdir(parents=True, exist_ok=True)
    with urllib.request.urlopen(RELEASE_URL, timeout=120) as r:  # a pinned https URL
        data = r.read()
    got = hashlib.sha256(data).hexdigest()
    if got != RELEASE_SHA256:
        raise SystemExit(f"{RELEASE_URL}: SHA-256 {got}, pinned {RELEASE_SHA256}")
    wanted = {name: sha for name, sha, *_ in FACES.values()}
    wanted[LICENSE_FILE[0]] = LICENSE_FILE[1]
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:bz2") as tar:
        for member in tar.getmembers():
            name = member.name.rsplit("/", 1)[-1]
            if name in wanted and member.isfile():
                blob = tar.extractfile(member)
                assert blob is not None
                body = blob.read()
                if hashlib.sha256(body).hexdigest() != wanted[name]:
                    raise SystemExit(f"{member.name}: SHA-256 differs from the pin")
                (FONT_DIR / name).write_bytes(body)
                del wanted[name]
    if wanted:
        raise SystemExit(f"not in the release: {sorted(wanted)}")


def verify() -> None:
    """Refuse to subset with a font file or a package other than the pinned ones."""
    for name, sha in [(n, s) for n, s, *_ in FACES.values()] + [LICENSE_FILE]:
        p = FONT_DIR / name
        if not p.is_file():
            raise SystemExit(
                f"{p} not found: run `python3 docs/images/embed_font.py --fetch` "
                '(docs/images/STYLE.md, "Mermaid")'
            )
        if _sha256(p) != sha:
            raise SystemExit(f"{p}: SHA-256 differs from the pin (run --fetch again)")
    pins = {}
    for ln in (HERE / "requirements.txt").read_text(encoding="utf-8").split("\n"):
        m = re.match(r"^([A-Za-z0-9_.-]+)==(\S+)$", ln.strip())
        if m:
            pins[m.group(1).lower()] = m.group(2)
    try:
        import brotli
        import fontTools
    except ImportError as e:
        raise SystemExit(
            f"{e.name} is not installed: pip install -r docs/images/requirements.txt"
        ) from None
    for name, have in (("fonttools", fontTools.version), ("brotli", brotli.__version__)):
        if have != pins.get(name):
            raise SystemExit(
                f"{name} {have} installed, {pins.get(name)} pinned "
                "(pip install -r docs/images/requirements.txt)"
            )


def subset(face: str, chars: str) -> bytes:
    """A WOFF2 subset of one face holding the glyphs for ``chars``, deterministically."""
    from fontTools import subset as ftsubset
    from fontTools.ttLib import TTFont

    opts = ftsubset.Options()
    opts.flavor = "woff2"
    opts.hinting = False
    opts.name_IDs = NAME_IDS
    opts.name_languages = [0x409]
    opts.notdef_outline = True  # a missing glyph shows as a box, not as nothing
    opts.recalc_timestamp = False
    opts.drop_tables = [*opts.drop_tables, "FFTM"]
    font = TTFont(FONT_DIR / FACES[face][0], recalcTimestamp=False)
    sub = ftsubset.Subsetter(options=opts)
    sub.populate(unicodes=sorted({ord(c) for c in chars if c.isprintable() or c == "\u00a0"}))
    sub.subset(font)
    font.flavor = "woff2"
    buf = io.BytesIO()
    font.save(buf, reorderTables=True)
    return buf.getvalue()


def font_face_css(faces: dict[str, str]) -> str:
    """The ``@font-face`` rules for the faces a diagram draws, in a fixed order."""
    rules = []
    for face, (_, _, weight, style) in FACES.items():  # regular, bold, oblique, bold-oblique
        chars = faces.get(face, "")
        if not chars.strip():
            continue
        data = base64.b64encode(subset(face, chars)).decode("ascii")
        rules.append(
            f'@font-face{{font-family:"{FAMILY}";font-style:{style};font-weight:{weight};'
            f'src:url(data:font/woff2;base64,{data}) format("woff2")}}'
        )
    return "".join(rules)


def embed(svg: str, faces: dict[str, str | list[str]]) -> str:
    """``svg`` with its fonts embedded; ``faces`` as ``glyphs.mjs`` reports them."""
    for fam in faces.get("families", []):
        if not STACK_RE.match(fam):
            raise SystemExit(f"a label is drawn in {fam!r}, not in {FAMILY} (palette.FONT_SANS)")
    if FONT_FACE_RE.search(svg):
        raise ValueError("this SVG already carries an @font-face")
    if "<style>" not in svg:
        raise ValueError("not a Mermaid SVG: no <style>")
    css = font_face_css({k: v for k, v in faces.items() if isinstance(v, str)})
    return svg.replace("<style>", "<style>" + css, 1)


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--fetch", action="store_true")
    ap.add_argument("--verify", action="store_true")
    args = ap.parse_args(argv)
    if args.fetch:
        fetch()
    if args.fetch or args.verify:
        verify()
        print(f"{FONT_DIR}: the pinned DejaVu 2.37 faces; fontTools and Brotli as pinned")
        return 0
    ap.print_help()
    return 2


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
