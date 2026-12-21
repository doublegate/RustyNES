# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Handbook build step: let a figure's light and dark versions follow the site's palette toggle.

Every figure that is not a blueprint ships twice, ``<name>-light.svg`` and
``<name>-dark.svg`` (docs/images/STYLE.md, "Light and dark versions"). The
sources embed the pair the way GitHub reads it:

    <picture><source media="(prefers-color-scheme: dark)" srcset="X-dark.svg"><img src="X-light.svg" alt="..."></picture>

GitHub picks by the reader's system theme. The handbook has its own light and
dark toggle, which a ``prefers-color-scheme`` media query cannot see, and the
site generator does not rewrite the relative paths inside raw HTML. So at build
time each such <picture> becomes the two Markdown images the theme switches
with its toggle (the ``#only-light`` and ``#only-dark`` URL fragments, which
Zensical supports as Material for MkDocs did), and the strict build then
resolves and checks both paths like any other image.

Until v3.8.1 this was an MkDocs ``hooks:`` entry. Zensical runs no hooks
(T-DOCS-ZENSICAL), so ``scripts/build_docs_site.py`` applies it to a staged
copy of ``docs/`` before the build; the rewrite itself is unchanged.
"""

from __future__ import annotations

import html
import re

_PICTURE = re.compile(
    r'<picture><source media="\(prefers-color-scheme: dark\)" srcset="(?P<dark>[^"]+)">'
    r'<img src="(?P<light>[^"]+)" alt="(?P<alt>[^"]*)"></picture>'
)


# A fenced code block opens with three or more backticks or tildes (CommonMark);
# a backtick fence's info string holds no backtick (else the line is a code
# span), and a closing fence is the fence run alone on its line.
_FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
# An inline code span: a backtick run of exactly N, then the next run of
# exactly N (CommonMark). Scanned left to right together with <picture>, so
# whichever starts first is taken whole: a backtick pair inside a picture's
# alt text does not split the picture, and a picture inside a span stays code.
_TOKEN = re.compile(
    r"(?P<code>(?<!`)(?P<run>`+)(?!`).*?(?<!`)(?P=run)(?!`))|(?P<pic>" + _PICTURE.pattern + ")"
)


def _alt(raw: str) -> str:
    """The alt text as Markdown image text: HTML-escaped (so no markup gets in
    as raw HTML) and with the characters that would end or break ``![...]``
    escaped."""
    alt = html.escape(html.unescape(raw), quote=True)
    return alt.replace("\\", "\\\\").replace("[", "\\[").replace("]", "\\]")


def _images(m: re.Match[str]) -> str:
    alt = _alt(m.group("alt"))
    return f"![{alt}]({m.group('light')}#only-light)![{alt}]({m.group('dark')}#only-dark)"


def _outside_code_spans(line: str) -> str:
    def token(m: re.Match[str]) -> str:
        if m.group("code") is not None:
            return m.group(0)
        return _images(m)  # _TOKEN embeds _PICTURE's named groups

    return _TOKEN.sub(token, line)


def rewrite(markdown: str) -> str:
    """Rewrite each light/dark <picture> into the theme's #only-light / #only-dark pair.

    A <picture> shown as code (in a fenced block or an inline code span, as in
    docs/images/STYLE.md) is left as it is. The <picture> pattern is the
    one-line form STYLE.md prescribes, as it was before code was skipped, so
    working line by line loses no match.
    """
    lines = markdown.split("\n")
    fence: str | None = None
    for i, line in enumerate(lines):
        m = _FENCE.match(line)
        if fence is None and m and not (m.group(1)[0] == "`" and "`" in m.group(2)):
            fence = m.group(1)
            continue
        if fence is not None:
            if (
                m
                and m.group(1)[0] == fence[0]
                and len(m.group(1)) >= len(fence)
                and not m.group(2).strip()
            ):
                fence = None
            continue
        lines[i] = _outside_code_spans(line)
    return "\n".join(lines)
