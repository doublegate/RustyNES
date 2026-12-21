# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""MkDocs hook: let a figure's light and dark versions follow the site's palette toggle.

Every figure that is not a blueprint ships twice, ``<name>-light.svg`` and
``<name>-dark.svg`` (docs/images/STYLE.md, "Light and dark versions"). The
sources embed the pair the way GitHub reads it:

    <picture><source media="(prefers-color-scheme: dark)" srcset="X-dark.svg"><img src="X-light.svg" alt="..."></picture>

GitHub picks by the reader's system theme. The handbook has its own light and
dark toggle, which a ``prefers-color-scheme`` media query cannot see, and MkDocs
does not rewrite the relative paths inside raw HTML. So at build time each such
<picture> becomes the two Markdown images Material for MkDocs switches with its
toggle (the ``#only-light`` and ``#only-dark`` URL fragments), and MkDocs then
resolves and checks both paths like any other image.

Enabled by ``hooks:`` in ``mkdocs.yml``.
"""

from __future__ import annotations

import html
import re

_PICTURE = re.compile(
    r'<picture><source media="\(prefers-color-scheme: dark\)" srcset="(?P<dark>[^"]+)">'
    r'<img src="(?P<light>[^"]+)" alt="(?P<alt>[^"]*)"></picture>'
)


def _images(m: re.Match[str]) -> str:
    alt = html.unescape(m.group("alt")).replace("]", "\\]")
    return f"![{alt}]({m.group('light')}#only-light)![{alt}]({m.group('dark')}#only-dark)"


def on_page_markdown(markdown: str, **kwargs: object) -> str:
    """Rewrite each light/dark <picture> into Material's #only-light / #only-dark pair."""
    del kwargs  # MkDocs passes page, config and files by keyword; none is needed here
    return _PICTURE.sub(_images, markdown)
