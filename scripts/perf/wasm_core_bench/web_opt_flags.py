#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Print the wasm-opt flags the web build passes, one a line, from its index.html.

Trunk takes them from the ``<link data-trunk rel="rust">``: ``data-wasm-opt`` is the level,
``data-wasm-opt-params`` the rest. ``build.sh`` reads them here, so that this benchmark cannot go
on measuring a module the page no longer ships.

usage: web_opt_flags.py <crates/rustynes-frontend/web/index.html>
"""

from __future__ import annotations

import shlex
import sys
from html.parser import HTMLParser
from pathlib import Path


class _RustLink(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.attrs: dict[str, str | None] | None = None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        a = dict(attrs)
        if tag == "link" and "data-trunk" in a and a.get("rel") == "rust":
            self.attrs = a


def flags(html: str) -> list[str]:
    """``["-O4", "--enable-simd", ...]``; stops when the page has no such link or no level."""
    page = _RustLink()
    page.feed(html)
    if page.attrs is None or not page.attrs.get("data-wasm-opt"):
        raise SystemExit('no <link data-trunk rel="rust" data-wasm-opt="..."> in the page')
    return [
        f"-O{page.attrs['data-wasm-opt']}",
        *shlex.split(page.attrs.get("data-wasm-opt-params") or ""),
    ]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: web_opt_flags.py INDEX_HTML")
    print("\n".join(flags(Path(sys.argv[1]).read_text(encoding="utf-8"))))
