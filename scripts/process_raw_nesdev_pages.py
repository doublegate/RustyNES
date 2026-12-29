#!/usr/bin/env python3
"""
process_raw_nesdev_pages.py — clean up wiki-infrastructure references
introduced by raw HTML downloads from
`download_missing_nesdev_pages.py`.

The 32 newly-downloaded `.xhtml` files contain raw MediaWiki output with
in-page references to wiki chrome that the original crawler-processed
files have stripped:

* `/wiki/PageName` — wiki article navigation links
* `/w/index.php?...` — MediaWiki action endpoints (edit/history/log/feed)
* `/w/load.php?...` — Resource Loader entrypoints (CSS/JS bundles)
* `/w/rest.php/...` — MediaWiki REST API
* Protocol-relative `//host/path` — third-party scripts (rare)

This script rewrites those references so the local mirror's verifier
no longer reports them as "unresolved local refs":

1. ``/wiki/PageName`` → ``PageName.xhtml`` when the locally-named file
   exists (using the same filename transform the crawler used:
   replace every non-`[A-Za-z0-9_]` char with ``_``). Otherwise
   rewrite to the absolute upstream URL so the browser can fetch
   the live wiki page.
2. ``/w/...`` → absolute upstream URL (this is the live wiki's
   action endpoint; clicking it goes off-site to the wiki, which
   is the natural behaviour for "edit this page" links).
3. ``//host/...`` → ``https://host/...``.
4. Any other ``/...`` absolute reference → upstream-absolute URL.

The upstream base is read from each file's ``<link rel="canonical">``
header, so ``mediawikiwiki_*.xhtml`` files (interwiki to mediawiki.org)
are rewritten against the right host automatically.

5. ``/w/images/...`` (step 2's exception) → the image file in the mirror
   when it is there, whatever thumbnail size was asked for; ``srcset``
   goes, because its sizes are not in the mirror.

Then the page is rebuilt in the crawler's own format (v3.8.3): title,
local ``fd.css`` and ``w.js``, the article, its categories and its "last
edited" line. A raw page saved as ``.xhtml`` does not open at all: a
browser reads that extension as XML, and HTML5 is not well-formed XML. It
would also load the live site's scripts and an analytics beacon. The
result is checked with an XML parser before it replaces the raw page.

Detection: this script only touches HTML5 files (those starting with
``<!DOCTYPE html>``). The 2,769 crawler-processed XHTML 1.0 files start
with ``<?xml version="1.0" ?>`` and are skipped untouched.

Usage::

    python3 scripts/process_raw_nesdev_pages.py
    python3 scripts/process_raw_nesdev_pages.py --dry-run
    python3 scripts/process_raw_nesdev_pages.py --report PATH
"""

from __future__ import annotations

import argparse
import html
import os
import re
import sys
import tempfile
import urllib.parse
import xml.etree.ElementTree as ET
from collections import Counter
from html.parser import HTMLParser
from pathlib import Path


CANONICAL_RE = re.compile(
    r'<link\s+rel="canonical"\s+href="([^"]+)"', re.IGNORECASE
)
ATTR_RE = re.compile(r'\b(src|href)="([^"]*)"')

# Drop upstream DNS prefetch / preconnect hints — these are performance
# optimizations meaningful only on the live wiki; in the mirror they
# render as malformed `<link href="host.tld">` tags (no scheme) that
# the browser ignores and the verifier reports as unresolved file refs.
DNS_HINT_RE = re.compile(
    r'<link\s+rel="(?:dns-prefetch|preconnect)"[^>]*>\s*', re.IGNORECASE
)

# Prefixes we do NOT touch (already off-site, in-page anchors, or
# special wiki schemes).
EXTERNAL_PREFIXES = (
    "http://",
    "https://",
    "data:",
    "mailto:",
    "tel:",
    "ftp://",
    "javascript:",
    "irc://",
    "ircs://",
    "gopher://",
    "magnet:",
    "ssh://",
    "git://",
    "mw-data:",  # MediaWiki virtual scheme for inline TemplateStyles
    "blob:",
)


def is_raw_html5(text: str) -> bool:
    """Return True iff the document looks like a raw MediaWiki HTML5
    download (vs. the crawler-processed XHTML 1.0 Transitional)."""
    head = text[:400].lstrip()
    return head.lower().startswith("<!doctype html>")


def derive_upstream_base(text: str) -> str:
    """Read the upstream base URL from the document's
    ``<link rel="canonical">`` header. Falls back to nesdev.org."""
    m = CANONICAL_RE.search(text)
    if m:
        parts = urllib.parse.urlparse(m.group(1))
        if parts.scheme and parts.netloc:
            return f"{parts.scheme}://{parts.netloc}"
    return "https://www.nesdev.org"


def page_path_to_local_filename(page_part: str) -> str:
    """Apply the crawler's filename transform:

    1. URL-decode (%2C → ``,`` etc.)
    2. Replace every non-``[A-Za-z0-9_]`` char with ``_``
    3. Append ``.xhtml``

    This is the inverse of looking at the existing local filenames'
    `<link rel="canonical">` values: the upstream URL's path part
    after `/wiki/` is run through the same regex to derive the
    crawler-generated filename.
    """
    decoded = urllib.parse.unquote(page_part)
    return re.sub(r"[^A-Za-z0-9_]", "_", decoded) + ".xhtml"


def rewrite_attribute_value(
    value: str, upstream_base: str, local_files: set[str], stats: Counter
) -> str:
    """Rewrite one attribute value per the rules in the module docstring.
    Returns the new value (possibly unchanged)."""
    if not value or value.startswith("#"):
        return value
    # An image address an earlier version of this script made absolute.
    if value.startswith(f"{upstream_base}/w/images/"):
        value = value.removeprefix(upstream_base)
    if value.startswith(EXTERNAL_PREFIXES):
        return value
    # Protocol-relative
    if value.startswith("//"):
        stats["proto_relative"] += 1
        return "https:" + value
    # /wiki/PageName  (possibly with query/fragment)
    if value.startswith("/wiki/"):
        rest = value[len("/wiki/") :]
        # Split fragment + query
        base_path, has_frag, frag = rest.partition("#")
        base_path, has_q, query = base_path.partition("?")
        # If there's a query string, this is a wiki-side action (rare on
        # /wiki/ paths but possible) — always send off-site.
        if has_q:
            stats["wiki_query_offsite"] += 1
            return f"{upstream_base}{value}"
        local = page_path_to_local_filename(base_path)
        if local in local_files:
            new_val = local
            if has_frag:
                new_val += "#" + frag
            stats["wiki_local"] += 1
            return new_val
        # Falls back to upstream — the page isn't in the mirror.
        stats["wiki_offsite"] += 1
        return f"{upstream_base}{value}"
    # Images: the mirror's own file, by the name of the full-size image.
    if value.startswith("/w/images/"):
        parts = urllib.parse.unquote(value.partition("?")[0]).split("/")
        name = parts[-2] if "thumb" in parts[:-2] else parts[-1]
        if name in local_files:
            stats["image_local"] += 1
            return urllib.parse.quote(name)
        stats["image_offsite"] += 1
        return f"{upstream_base}{value}"
    # /w/* backend URLs (index.php, load.php, rest.php, ...)
    if value.startswith("/w/"):
        stats["w_backend"] += 1
        return f"{upstream_base}{value}"
    # Any other site-absolute path (resources, special slots, etc.)
    if value.startswith("/"):
        stats["other_absolute"] += 1
        return f"{upstream_base}{value}"
    return value


def rewrite_text(
    text: str, upstream_base: str, local_files: set[str]
) -> tuple[str, Counter]:
    """Apply tag-stripping and attribute-value rewriting to a full
    document."""
    stats: Counter[str] = Counter()

    # 1) Drop DNS-prefetch / preconnect link tags entirely.
    def drop_hint(match: re.Match[str]) -> str:
        stats["dns_hint_dropped"] += 1
        return ""

    text = DNS_HINT_RE.sub(drop_hint, text)

    # 2) Rewrite attribute values.
    def repl(match: re.Match[str]) -> str:
        attr, value = match.group(1), match.group(2)
        new_value = rewrite_attribute_value(value, upstream_base, local_files, stats)
        if new_value == value:
            return match.group(0)
        return f'{attr}="{new_value}"'

    return ATTR_RE.sub(repl, text), stats


VOID_TAGS = frozenset(
    "area base br col embed hr img input link meta param source track wbr".split()
)
# Characters XML 1.0 has no way to write.
NOT_XML = dict.fromkeys([*range(0x09), 0x0B, 0x0C, *range(0x0E, 0x20), 0xFFFE, 0xFFFF])
NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_.-]*")


class _ToXhtml(HTMLParser):
    """Write HTML5 markup out again as well-formed XML.

    Tags are closed where HTML leaves that to the browser, an end tag
    nothing opened is dropped, and scripts and comments are left out.
    """

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.out: list[str] = []
        self.open: list[str] = []
        self.in_script = False

    def _attrs(self, attrs: list[tuple[str, str | None]]) -> str:
        seen: dict[str, str] = {}
        for key, value in attrs:
            if NAME.fullmatch(key) and key != "srcset" and not key.startswith("on"):
                seen.setdefault(key, value if value is not None else key)
        return "".join(f' {k}="{html.escape(v.translate(NOT_XML))}"' for k, v in seen.items())

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == "script":
            self.in_script = True
        elif not NAME.fullmatch(tag):
            return
        elif tag in VOID_TAGS:
            self.out.append(f"<{tag}{self._attrs(attrs)}/>")
        else:
            self.out.append(f"<{tag}{self._attrs(attrs)}>")
            self.open.append(tag)

    def handle_startendtag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        self.handle_starttag(tag, attrs)
        if tag == "script":
            self.in_script = False
        elif self.open and self.open[-1] == tag and tag not in VOID_TAGS:
            self.handle_endtag(tag)

    def handle_endtag(self, tag: str) -> None:
        if tag == "script":
            self.in_script = False
        elif tag in self.open:
            while True:
                last = self.open.pop()
                self.out.append(f"</{last}>")
                if last == tag:
                    break

    def handle_data(self, data: str) -> None:
        if not self.in_script:
            self.out.append(html.escape(data.translate(NOT_XML), quote=False))

    def finish(self) -> str:
        self.close()
        while self.open:
            self.out.append(f"</{self.open.pop()}>")
        return "".join(self.out)


def to_xhtml(markup: str) -> str:
    parser = _ToXhtml()
    parser.feed(markup)
    return parser.finish()


def to_offline_page(text: str, file_name: str) -> str | None:
    """A raw wiki page, its links already rewritten, as a page of the mirror.

    None when the page has no article to take, or the result would not be
    well-formed; the caller then leaves the page as it was.
    """
    start = re.search(r'<div id="mw-content-text"[^>]*>', text)
    title = re.search(r"<title>(.*?)</title>", text, re.S)
    if not start or not title:
        return None
    stop = text.find('<div class="printfooter"', start.end())
    if stop < 0:
        stop = text.find("<!-- end content -->", start.end())
    if stop < 0:
        return None
    name = html.unescape(title.group(1)).strip()
    name = html.escape(re.sub(r" - (NESdev Wiki|MediaWiki)$", "", name))
    canonical = CANONICAL_RE.search(text) or re.search(
        r'<meta property="og:url" content="([^"]+)"', text
    )
    url = html.escape(html.unescape(canonical.group(1))) if canonical else ""
    head = f'<link rel="canonical" href="{url}"/>\n' if url else ""
    current = f'View <a class="canonical" href="{url}">current version</a> | ' if url else ""

    tail = ""
    revision = re.search(r'"wgRevisionId":(\d+)', text)
    edited = re.search(r"last edited on ([^<]+?)\.?\s*<", text)
    if edited:
        of = f" (revision id {revision.group(1)})" if revision else ""
        tail += f'<p class="lastmod">Last edited on {html.escape(html.unescape(edited.group(1)))}{of}.</p>'
    block = re.search(r'<div id="mw-normal-catlinks"[^>]*>(.*?)</div>', text, re.S)
    if block:
        links = re.findall(r"<li>(.*?)</li>", block.group(1), re.S)
        tail += f'<p class="categories">Categories: {", ".join(map(to_xhtml, links))}</p>'

    page = (
        "<?xml version=\"1.0\" ?><!DOCTYPE html  PUBLIC '-//W3C//DTD XHTML 1.0 Transitional//EN'"
        "  'http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd'>"
        f'<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{name}</title>'
        f'<script defer="defer" type="text/javascript" src="w.js"></script>{head}'
        '<meta name="viewport" content="width=display-width"/>\n'
        '<link rel="stylesheet" type="text/css" href="fd.css"/>\n'
        f'</head><body><h1>{name}</h1><nav class="fromwiki">\n'
        f'From <a href="Main_Page.xhtml">NesDev Wiki</a> | {current}View '
        f'<a href="Special_AllPages.xhtml#{html.escape(file_name.removesuffix(".xhtml"))}">other pages</a> | '
        'Switch to <a href="#" id="cssswitch" onclick="switchStyle(event)">Narrow Style</a>\n'
        f'</nav><div class="article">\n{to_xhtml(text[start.end() : stop])}{tail}'
        "</div></body></html>\n"
    )
    try:
        # The page was built here, with a fixed DOCTYPE and no entity
        # definitions: every `<!` and `&` of the wiki's was escaped or dropped.
        ET.fromstring(page.encode())
    except ET.ParseError:
        return None
    return page


def write_atomic(path: Path, text: str) -> None:
    """Replace ``path`` in one step, keeping its permission bits."""
    fd, tmp = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="") as out:
            out.write(text)
        os.chmod(tmp, path.stat().st_mode & 0o777)
        os.replace(tmp, path)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def discover_target(explicit: str | None) -> Path:
    if explicit:
        return Path(explicit).resolve()
    here = Path(__file__).resolve().parent.parent
    return here / "nesdev_wiki"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--target", help="Path to nesdev_wiki/")
    parser.add_argument("--dry-run", action="store_true",
                        help="Preview without writing.")
    parser.add_argument("--report", help="Write Markdown summary to PATH.")
    parser.add_argument("--verbose", "-v", action="store_true",
                        help="Print one line per modified file with per-rule counts.")
    args = parser.parse_args(argv)

    target = discover_target(args.target)
    if not target.is_dir():
        print(f"error: {target} is not a directory", file=sys.stderr)
        return 2

    local_files = {p.name for p in target.iterdir() if p.is_file()}
    total_seen = 0
    raw_seen = 0
    modified = 0
    total_stats: Counter[str] = Counter()
    per_file: dict[str, dict] = {}
    not_converted: list[str] = []

    for xhtml in sorted(target.glob("*.xhtml")):
        total_seen += 1
        try:
            text = xhtml.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        if not is_raw_html5(text):
            continue
        raw_seen += 1
        upstream = derive_upstream_base(text)
        new_text, stats = rewrite_text(text, upstream, local_files)
        page = to_offline_page(new_text, xhtml.name)
        if page is None:
            not_converted.append(xhtml.name)
        else:
            new_text = page
            stats["rebuilt"] += 1
        total_stats.update(stats)
        per_file[xhtml.name] = {"upstream": upstream, "stats": dict(stats)}

        if new_text != text:
            modified += 1
            if not args.dry_run:
                write_atomic(xhtml, new_text)
            if args.verbose:
                print(f"  {'(dry) ' if args.dry_run else ''}"
                      f"{xhtml.name:<60} upstream={upstream}  {dict(stats)}")

    print(f"\nScanned {total_seen} .xhtml files ({raw_seen} HTML5 raw, "
          f"{total_seen - raw_seen} XHTML 1.0 untouched)")
    print(f"Modified: {modified}" + (" (dry-run)" if args.dry_run else ""))
    if total_stats:
        print("\nTotal rewrites by rule:")
        for k in sorted(total_stats, key=lambda x: -total_stats[x]):
            print(f"  {k:>22}: {total_stats[k]}")

    if not_converted:
        print(f"\nNOT rebuilt, will not open in a browser ({len(not_converted)}):")
        for name in not_converted:
            print(f"  {name}")

    if args.report:
        lines = [
            "# Raw-HTML reference rewriter — report",
            "",
            f"Target: `{target}`",
            f"Files scanned: {total_seen} ({raw_seen} HTML5 raw)",
            f"Files modified: {modified}",
            "",
            "## Rewrites by rule",
            "",
        ]
        for k in sorted(total_stats, key=lambda x: -total_stats[x]):
            lines.append(f"- `{k}`: {total_stats[k]}")
        lines.append("")
        lines.append("## Per-file detail")
        lines.append("")
        for name in sorted(per_file):
            entry = per_file[name]
            if not entry["stats"]:
                continue
            lines.append(f"### `{name}`")
            lines.append("")
            lines.append(f"- Upstream base: `{entry['upstream']}`")
            for k in sorted(entry["stats"], key=lambda x: -entry["stats"][x]):
                lines.append(f"- `{k}`: {entry['stats'][k]}")
            lines.append("")
        Path(args.report).write_text("\n".join(lines) + "\n", encoding="utf-8")
        print(f"\nReport: {Path(args.report).resolve()}")

    return 1 if not_converted else 0


if __name__ == "__main__":
    sys.exit(main())
