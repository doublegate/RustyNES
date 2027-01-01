#!/usr/bin/env python3
"""
download_missing_nesdev_pages.py — fetch the upstream wiki pages whose
local `.xhtml` copies are absent from the `nesdev_wiki/` mirror, so
existing cross-page links resolve.

Background
==========

The mirror lives at the project's gitignored `nesdev_wiki/` dir and
contains 2,769 `.xhtml` pages produced by an earlier crawl. The
companion `restore_nesdev_wiki_image_links.py --verify` pass reports a
handful of `.xhtml` filenames that other pages link to but which were
never captured (Category pages, MediaWiki: namespace, the per-mapper
icon templates, mediawikiwiki interwiki links, etc.).

This script:

1. Enumerates the missing `.xhtml` filenames via the same verifier.
2. Maps each filename back to its upstream URL using the rules
   empirically derived from the existing mirror's `<link rel="canonical">`
   tags. The crawler collapsed the upstream chars ``: . - / $``
   (and Unicode like ``µ``) into ``_`` -- a many-to-one transform,
   so a guess that fails falls back to the wiki's own list of titles
   (`Special:AllPages`), which maps back to filenames exactly.
3. Downloads the HTML; saves it as `<filename>.xhtml`.
4. Reports successes / 404 / API misses.

After the download pass, run
``restore_nesdev_wiki_image_links.py`` once more on the corpus to
rewrite any `/w/images/...` or `../wiki-images/...` references in the
new pages, then the verifier again to confirm resolution.

`mediawikiwiki_*` filenames map to mediawiki.org (not nesdev.org)
because that interwiki prefix is the literal MediaWiki sister-wiki
reference. They share the same `Help:` / `Help_*` namespace handling.

Usage
=====

::

    python3 scripts/download_missing_nesdev_pages.py
    python3 scripts/download_missing_nesdev_pages.py --dry-run
    python3 scripts/download_missing_nesdev_pages.py --report PATH

Refreshing named pages (added 2026-12-10, v3.7.4 RS-3)
======================================================

The default mode only fills gaps: a page that is present but stale is
never re-fetched. ``--pages`` refreshes named pages instead, by their
upstream wiki title (``NES 2.0 Mapper 552``, ``User:TakuikaNinja/FDS
Registers``, ``RAMBO-1``). Each page is saved under the crawler's
filename transform (every non-``[A-Za-z0-9_]`` character becomes
``_``), so the refreshed copy replaces the old one and every existing
cross-reference keeps resolving. A page that already exists is copied
into ``--backup-dir`` first, and the run refuses to start without one
when any named page exists, so a stale copy is moved aside rather than
lost. It also refuses, before any request, two titles that name the
same file, a title that would leave ``/wiki/``, a backup directory
inside the mirror, and a backup
directory that already holds a copy of a named page (a retry goes into
a new directory, so the first run's stale copies survive). Only a
non-empty HTTP 200 body replaces a page, written to a temporary file
and renamed over the old one; a 404 or a fetch error leaves the old
copy in place. Run ``process_raw_nesdev_pages.py``
afterwards, as for any raw download::

    python3 scripts/download_missing_nesdev_pages.py \\
        --pages "RAMBO-1" "NES 2.0 Mapper 552" \\
        --backup-dir salvaged/nesdev-wiki-pre-refresh-2026-12-10

Refreshing everything that changed (added 2026-12-29, v3.8.3)
=============================================================

``--changed-since DATE`` finds out what to fetch from the wiki's own
listings instead of a list of titles::

    python3 scripts/download_missing_nesdev_pages.py \\
        --changed-since 2026-05-22 \\
        --backup-dir salvaged/nesdev-wiki-pre-refresh-2026-12-29

* Articles: ``Special:AncientPages`` gives every article's last edit; the
  ones edited on or after DATE are fetched.
* The other namespaces have no such list. ``Special:RecentChanges`` covers
  90 days; for an older DATE every page of a namespace is fetched when it
  has at most ``--refetch-limit`` pages, and otherwise the namespace is
  reported as not covered.
* Pages the wiki lists and the mirror lacks are added, redirects included
  (as the crawler's small "See X" page).
* Pages the mirror holds and the wiki no longer lists stay, and are listed.
* Images are never fetched (see below); new uploads are listed.

Every page is first fetched into ``<backup-dir>/staged`` and nothing in the
mirror changes until that is complete, so an interrupted run is continued
by giving the same command again. If the wiki refuses a listing, the run ends
and names the address; ``--listing FILE`` then takes the titles from a file
(``load_listings`` gives its form) and requests no ``Special:`` page. ``nesdev_wiki/REFRESHED.md`` records the
date, the counts and each page's last edit.

Comparing what the copy already holds (added 2027-01-01, v3.8.4)
================================================================

``--changed-since`` learns what changed from the wiki's listings. A page no
listing names is never compared, and with a saved listing that was most of
the Talk, User and File pages. ``--compare-held`` needs no listing: it takes
the titles from the pages of the copy themselves (their canonical links),
fetches each one and compares revision ids::

    python3 scripts/download_missing_nesdev_pages.py \\
        --compare-held Talk User "User talk" File \\
        --backup-dir salvaged/nesdev-wiki-pre-refresh-2027-01-01

* Without a namespace it takes all of them (``Article`` is the main one).
* ``REFRESHED.md`` says for every page when it was last compared. Pages
  never compared are taken, and with ``--compared-before DATE`` those
  compared before DATE too. So the next run finds what an earlier one left.
* A page with the same revision is left as it is. One without a revision id
  is taken from the wiki once, and has one then. A page the wiki no longer
  has stays, as "gone".
* No page is added: a page the copy lacks has no title here.
* An interrupted run is continued like one of ``--changed-since``.

Both modes keep what ``REFRESHED.md`` said of pages they did not look at.

A palette (``File:... .pal``) is an upload, so its own address is one this
script may not ask for. Its page may hold the same 512 colours as a table;
then the file is written from that table, and the record says so.

What the site allows
====================

``robots.txt`` (read 2026-12-29) allows ``/wiki/`` and disallows ``/w/``
except ``/w/load.php?``. So this script asks only for ``/wiki/`` addresses,
never for ``api.php``, ``index.php`` or ``/w/images/``, and ``fetch``
refuses any other. It sends one request at a time, at least 1.5 s apart,
waits on 503, and stops at the first 401, 403 or 429, keeping the answer in
``<backup-dir>/refused.txt``. On 2026-12-29 ``Special:AncientPages`` answered
403 while article pages were served as before. A template that changed
without an edit of the page using it is not noticed by any of the modes.
"""

from __future__ import annotations

import argparse
import datetime
import errno
import html
import json
import os
import re
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter
from pathlib import Path

# Known MediaWiki namespaces on nesdev.org. The crawler collapses the
# `:` separator into `_`, so filenames look like `<Namespace>_<Title>`.
NESDEV_NAMESPACES = {
    "Category",
    "User",
    "Talk",
    "Template",
    "Help",
    "File",
    "MediaWiki",
    "Special",
    "Project",
    "User_talk",
    "Category_talk",
    "Template_talk",
    "File_talk",
    "Help_talk",
    "MediaWiki_talk",
    "Project_talk",
}

# Interwiki prefixes — filenames carrying these point to a different
# wiki on a different host.
INTERWIKI_PREFIXES = {
    "mediawikiwiki": "https://www.mediawiki.org",
}

# MediaWiki namespaces on mediawiki.org we recognize for the
# interwiki path resolution.
MEDIAWIKI_NAMESPACES = {"Help", "Template", "Category", "MediaWiki", "Project"}

NESDEV_BASE = "https://www.nesdev.org"
# Generic on purpose: no project's or person's name goes to the site.
USER_AGENT = "wiki-mirror-refresh/1.0 (personal offline copy; one request at a time)"

# Seconds between two requests, whatever `--delay-ms` says.
MIN_INTERVAL = 1.5
# Waits after a 503 when the answer names none (`Retry-After`).
BACKOFF_SECONDS = (60.0, 180.0, 600.0)
# Answers that mean "no": the run ends at the first one.
REFUSALS = (401, 403, 429)


class StopFetching(Exception):
    """The site refused, or stayed overloaded: make no further request.

    ``evidence`` is the start of the answer that ended the run.
    """

    def __init__(self, message: str, evidence: str = "") -> None:
        super().__init__(message)
        self.evidence = evidence


def _evidence(url: str, status: int, headers: object, body: bytes) -> str:
    """What a refusal looked like: address, status, headers, first 1 KiB."""
    lines = [f"{url}", f"HTTP {status}", ""]
    lines += [f"{k}: {v}" for k, v in headers.items()] if hasattr(headers, "items") else []
    return "\n".join([*lines, "", body[:1024].decode("utf-8", errors="replace"), ""])


def split_namespace(stem: str) -> tuple[str | None, str]:
    """Try to split ``stem`` into (namespace, rest) where namespace is
    a recognized MediaWiki namespace. Returns (None, stem) on no match.
    Only the FIRST underscore boundary is considered.
    """
    # Try one-word namespaces.
    parts = stem.split("_", 1)
    if len(parts) == 2 and parts[0] in NESDEV_NAMESPACES:
        return parts[0], parts[1]
    # Try two-word talk namespaces (User_talk, Category_talk, ...).
    parts2 = stem.split("_", 2)
    if len(parts2) >= 2:
        two = f"{parts2[0]}_{parts2[1] if len(parts2) > 1 else ''}"
        if two in NESDEV_NAMESPACES:
            rest = parts2[2] if len(parts2) > 2 else ""
            return two, rest
    return None, stem


def candidate_url_nesdev(stem: str) -> str:
    """Build the most-likely upstream URL for a stem that targets
    nesdev.org. Underscores in the page TITLE portion are preserved
    (MediaWiki uses `_` for space; other punctuation in titles is
    literal in the URL).
    """
    namespace, title = split_namespace(stem)
    if namespace:
        path = f"{namespace}:{title}"
    else:
        path = stem
    return f"{NESDEV_BASE}/wiki/{urllib.parse.quote(path, safe=':/_')}"


def candidate_url_interwiki(stem: str) -> str | None:
    """If ``stem`` carries an interwiki prefix, build the corresponding
    URL. Returns None if no prefix matches.

    Example: ``mediawikiwiki_Help_Contents`` →
    ``https://www.mediawiki.org/wiki/Help:Contents``
    """
    for prefix, base in INTERWIKI_PREFIXES.items():
        marker = prefix + "_"
        if stem.startswith(marker):
            rest = stem[len(marker) :]
            # On the target wiki, split off a recognized namespace.
            parts = rest.split("_", 1)
            if len(parts) == 2 and parts[0] in MEDIAWIKI_NAMESPACES:
                page = f"{parts[0]}:{parts[1]}"
            else:
                page = rest
            return f"{base}/wiki/{urllib.parse.quote(page, safe=':/_')}"
    return None


class NotAllowed(ValueError):
    """An address that `robots.txt` does not allow, or that is not the wiki's."""


def check_allowed(url: str) -> None:
    """Raise ``ValueError`` for an address `robots.txt` does not allow.

    Only page addresses are ever needed, so this is an allowlist: https,
    one of the known wikis, and a path under ``/wiki/``.
    """
    parts = urllib.parse.urlsplit(url)
    hosts = {urllib.parse.urlsplit(b).netloc for b in (NESDEV_BASE, *INTERWIKI_PREFIXES.values())}
    path = urllib.parse.unquote(parts.path)
    if (
        parts.scheme != "https"
        or parts.netloc not in hosts
        or not path.startswith("/wiki/")
        or {".", ".."} & set(path.split("/"))
    ):
        raise NotAllowed(f"not an address this script may fetch: {url}")


class _CheckedRedirects(urllib.request.HTTPRedirectHandler):
    """Follow a redirect only to an address `check_allowed` accepts."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):  # noqa: ANN001, ANN201
        check_allowed(newurl)
        time.sleep(_interval)  # The next address is a request like any other.
        return super().redirect_request(req, fp, code, msg, headers, newurl)


_opener = urllib.request.build_opener(_CheckedRedirects)
_interval = MIN_INTERVAL
_last_request = float("-inf")


def _get_once(url: str) -> tuple[int, bytes, object, str]:
    """One paced HTTP GET: (status, body, headers, the address that answered)."""
    global _last_request
    wait = _last_request + _interval - time.monotonic()
    if wait > 0:
        time.sleep(wait)
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    try:
        with _opener.open(req, timeout=30) as resp:
            return resp.status, resp.read(), resp.headers, resp.geturl()
    except urllib.error.HTTPError as e:
        try:
            body = e.read()
        except Exception:
            body = b""
        return e.code, body, e.headers, e.url or url
    except NotAllowed as e:  # on a redirect; `fetch` has checked the address itself
        raise StopFetching(f"{url} redirects to an address that is not allowed: {e}") from e
    except Exception as e:
        print(f"  fetch error {url}: {e}", file=sys.stderr)
        return 0, b"", None, url
    finally:
        # From the END of a request, so a slow answer is not followed at once.
        _last_request = time.monotonic()


def fetch(url: str) -> tuple[int, bytes]:
    """HTTP GET. Returns (status_code, body_bytes).

    On 404 the body is preserved: MediaWiki's page for a redlink is a
    fully-rendered page that says "this page doesn't exist", which is the
    correct content for a missing-subpage placeholder.

    Paced to one request per `MIN_INTERVAL` at most. A refusal (401, 403,
    429) raises `StopFetching` at once: asking again, or asking in another
    way, would be getting round it. A 503 is waited out, up to a limit.
    """
    check_allowed(url)
    for pause in (*BACKOFF_SECONDS, None):
        status, body, headers, answered = _get_once(url)
        source = answered if answered == url else f"{answered} (redirected from {url})"
        if status in REFUSALS:
            raise StopFetching(
                f"HTTP {status} from {source}", _evidence(source, status, headers, body)
            )
        if status != 503:
            return status, body
        if pause is None:
            break
        asked_text = (headers.get("Retry-After") or "").strip() if headers else ""
        if asked_text.isdigit():
            asked = float(asked_text)
            if asked > BACKOFF_SECONDS[-1]:
                raise StopFetching(
                    f"HTTP 503 from {source}: asked to wait {asked:.0f} s",
                    _evidence(source, status, headers, body),
                )
            pause = max(pause, asked)
        print(f"  HTTP 503: waiting {pause:.0f} s", file=sys.stderr)
        time.sleep(pause)
    raise StopFetching(
        f"HTTP 503 from {url}, after {len(BACKOFF_SECONDS)} waits",
        _evidence(url, status, headers, body),
    )


# --- reading a page ---------------------------------------------------------


def page_config(text: str, key: str) -> object:
    """The value of one ``RLCONF`` entry in a page's head, or None."""
    m = re.search(rf'"{key}":("(?:[^"\\]|\\.)*"|-?\d+|true|false|null)', text)
    return json.loads(m.group(1)) if m else None


# What the wiki says with HTTP 200 of an account that has no user page.
NO_PAGE_TEXT = "There is currently no text in this page"
NO_PAGE_RE = re.compile(rf"{NO_PAGE_TEXT}|is not registered")
NO_SUCH_PAGE = "HTTP 200, no such page"


def page_problem(status: int, body: bytes) -> str | None:
    """Why this answer must not replace a page, or None if it is a page.

    A 200 is not enough: an error page, a login page or a cut-off body may
    come with one. A real page names its article and revision in the head
    and reaches its closing tag.
    """
    if status != 200:
        return f"HTTP {status}"
    if not body:
        return "HTTP 200, empty body"
    text = body.decode("utf-8", errors="replace")
    if not text.rstrip().endswith("</html>"):
        return "HTTP 200, cut off"
    if page_config(text, "wgArticleId") == 0 and NO_PAGE_RE.search(text):
        return NO_SUCH_PAGE
    if page_config(text, "wgIsArticle") is not True or not page_config(text, "wgArticleId"):
        return "HTTP 200, not a wiki page"
    if 'id="mw-content-text"' not in text:
        return "HTTP 200, no content"
    return None


def last_edited(text: str) -> str | None:
    """The page's own "last edited on" date as YYYY-MM-DD, or None."""
    # The footer's own line; an article may hold the words too.
    m = re.search(r"<li[^>]*>\s*This page was last edited on (\d{1,2} \w+ \d{4})", text)
    if not m:
        return None
    try:
        return datetime.datetime.strptime(m.group(1), "%d %B %Y").date().isoformat()
    except ValueError:
        return None


def redirect_stub(title: str, body: bytes) -> bytes | None:
    """The crawler's small page for a redirect, or None if this is none.

    The wiki answers a redirect with the target's whole page, which would
    be a second copy that goes stale on its own.
    """
    text = body.decode("utf-8", errors="replace")
    goal = page_config(text, "wgInternalRedirectTargetUrl")
    if page_config(text, "wgRedirectedFrom") is None or not isinstance(goal, str):
        return None
    path, _, fragment = goal.partition("#")
    if path.startswith("/w/index.php?"):
        # A redirect to a redirect names its target in the query.
        path = urllib.parse.parse_qs(path.partition("?")[2]).get("title", [""])[0]
    else:
        path = urllib.parse.unquote(path.removeprefix("/wiki/"))
    if not path:
        return None
    target_title = path.replace("_", " ")
    href = title_to_local_filename(target_title) + (f"#{fragment}" if fragment else "")
    title = title.strip().replace("_", " ")
    url = html.escape(page_url(title))
    anchor = title_to_local_filename(title).removesuffix(".xhtml")
    shown = html.escape(title)
    return (
        "<?xml version=\"1.0\" ?><!DOCTYPE html  PUBLIC '-//W3C//DTD XHTML 1.0 Transitional//EN'"
        "  'http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd'>"
        f'<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{shown}</title>'
        '<script defer="defer" type="text/javascript" src="w.js"></script>'
        f'<link rel="canonical" href="{url}"/>\n'
        '<meta name="viewport" content="width=display-width"/>\n'
        '<link rel="stylesheet" type="text/css" href="fd.css"/>\n'
        f'</head><body><h1>{shown}</h1><nav class="fromwiki">\n'
        'From <a href="Main_Page.xhtml">NesDev Wiki</a> | View '
        f'<a class="canonical" href="{url}">current version</a> | View '
        f'<a href="Special_AllPages.xhtml#{anchor}">other pages</a> | Switch to '
        '<a href="#" id="cssswitch" onclick="switchStyle(event)">Narrow Style</a>\n'
        '</nav><div class="article">\n'
        f'See <a href="{html.escape(href)}">{html.escape(target_title)}</a>.'
        "</div></body></html>\n"
    ).encode()


# --- the wiki's own listings ------------------------------------------------

# Namespace numbers on nesdev.org (the choices of `Special:AllPages`).
NAMESPACES = {
    0: "",
    1: "Talk",
    2: "User",
    3: "User talk",
    4: "Nesdev wiki",
    5: "Nesdev wiki talk",
    6: "File",
    7: "File talk",
    8: "MediaWiki",
    9: "MediaWiki talk",
    10: "Template",
    11: "Template talk",
    12: "Help",
    13: "Help talk",
    14: "Category",
    15: "Category talk",
}
LISTING_ROWS = 500
# How far back `Special:RecentChanges` reaches.
RECENT_DAYS = 90


def page_url(title: str) -> str:
    """The address of a page, by title."""
    path = urllib.parse.quote(title.strip().replace(" ", "_"), safe=":/_-.()")
    return f"{NESDEV_BASE}/wiki/{path}"


def namespace_of(title: str) -> int:
    prefix = title.partition(":")[0].replace("_", " ")
    return next((n for n, name in NAMESPACES.items() if name and name == prefix), 0)


def fetch_listing(special: str, **params: object) -> str:
    """One page of a listing, as text. Raises `StopFetching` if it fails:
    a run must not decide anything from half a listing."""
    url = f"{NESDEV_BASE}/wiki/Special:{special}"
    if params:
        url += "?" + urllib.parse.urlencode(params)
    status, body = fetch(url)
    text = body.decode("utf-8", errors="replace")
    if (
        status != 200
        or not page_config(text, "wgCanonicalSpecialPageName")
        or not text.rstrip().endswith("</html>")
        or 'id="mw-content-text"' not in text
    ):
        raise StopFetching(f"no whole listing from {url} (HTTP {status})")
    return text


def _some_rows(special: str, rows: list, text: str) -> None:
    """A listing without a row is an empty one only if it holds no list. Otherwise its markup is
    not what this script reads, and it would take every page for missing or unlisted."""
    content = text.partition('id="mw-content-text"')[2].partition("printfooter")[0]
    if not rows and re.search(r'<li[ >]|TablePager_col', content):
        raise StopFetching(f"Special:{special} has rows this script cannot read")


def _wiki_time(text: str) -> datetime.datetime:
    return datetime.datetime.strptime(text, "%H:%M, %d %B %Y")


def list_last_edits() -> dict[str, datetime.datetime]:
    """Every article (main namespace, no redirects) and its last edit."""
    edits: dict[str, datetime.datetime] = {}
    offset = 0
    while True:
        text = fetch_listing("AncientPages", limit=LISTING_ROWS, offset=offset)
        rows = re.findall(
            r'<li>(?:<bdi[^>]*>)?<a href="/wiki/[^"]+"[^>]*? title="([^"]+)"[^>]*>.*?</a>'
            r"(?:</bdi>)?[^(<]*\((\d\d:\d\d, \d{1,2} \w+ \d{4})\)</li>",
            text,
        )
        _some_rows("AncientPages", rows, text)
        for title, when in rows:
            edits[html.unescape(title)] = _wiki_time(when)
        if len(rows) < LISTING_ROWS:
            return edits
        offset += LISTING_ROWS


def list_titles(namespace: int) -> dict[str, bool]:
    """Every title of a namespace; the value says whether it is a redirect."""
    titles: dict[str, bool] = {}
    params: dict[str, object] = {"namespace": namespace}
    while True:
        text = fetch_listing("AllPages", **params)
        rows = re.findall(
            r'<li(?: class="([^"]*)")?><a href="/wiki/[^"]+"[^>]*? title="([^"]+)"', text
        )
        _some_rows("AllPages", rows, text)
        for css, title in rows:
            title = html.unescape(title)
            if namespace_of(title) == namespace:
                titles[title] = "redirect" in css
        nav = re.search(r'<div class="mw-allpages-nav">(.*?)</div>', text, re.S)
        # The link itself points at /w/index.php; only its `from` is used.
        following = nav and re.search(r'[?;&]from=([^"&]+)[^>]*>Next page', nav.group(1))
        if not following:
            return titles
        start = urllib.parse.unquote_plus(html.unescape(following.group(1)))
        if params.get("from") == start:
            raise StopFetching(f"the list of namespace {namespace} does not advance")
        params["from"] = start


def list_redirects() -> dict[str, str]:
    """Every redirect and the page it leads to (a section is not given)."""
    redirects: dict[str, str] = {}
    offset = 0
    while True:
        text = fetch_listing("ListRedirects", limit=LISTING_ROWS, offset=offset)
        rows = re.findall(r"<li>(?:<bdi[^>]*>)?<a [^>]*redirect=no.*?</li>", text, re.S)
        _some_rows("ListRedirects", rows, text)
        for row in rows:
            ends = re.findall(r'title="([^"]+)"', row)
            if len(ends) >= 2:
                redirects[html.unescape(ends[0])] = html.unescape(ends[1])
        if len(rows) < LISTING_ROWS:
            return redirects
        offset += LISTING_ROWS


def list_recent_changes() -> set[str] | None:
    """Pages of every namespace changed in the last `RECENT_DAYS` days, or
    None when the list is full and so may be cut short."""
    text = fetch_listing("RecentChanges", days=RECENT_DAYS, limit=LISTING_ROWS)
    rows = re.findall(r'data-target-page="([^"]+)"', text)
    if len(rows) >= LISTING_ROWS:
        return None
    return {html.unescape(r).replace("_", " ") for r in rows}


def list_uploads() -> dict[str, datetime.datetime]:
    """Every file on the wiki and when it was last uploaded."""
    uploads: dict[str, datetime.datetime] = {}
    params: dict[str, object] = {"limit": LISTING_ROWS}
    while True:
        text = fetch_listing("ListFiles", **params)
        rows = re.findall(
            r'img_timestamp">([^<]+)</td>\s*<td class="TablePager_col_img_name">'
            r'<a [^>]*?title="File:([^"]+)"',
            text,
        )
        _some_rows("ListFiles", rows, text)
        for when, title in rows:
            uploads[html.unescape(title)] = _wiki_time(when)
        link = re.search(r"<a ((?:(?!</a>).)*)Next page", text, re.S)
        following = link and re.search(r"""href=["'][^"']*?[?;&]offset=([^"'&]+)""", link.group(1))
        if link and not following:
            raise StopFetching("Special:ListFiles has a next page this script cannot read")
        if not following:
            return uploads
        start = urllib.parse.unquote_plus(html.unescape(following.group(1)))
        if params.get("offset") == start:
            raise StopFetching("the list of files does not advance")
        params["offset"] = start


def titles_by_filename() -> dict[str, str]:
    """The wiki's titles under the filename each one has in the mirror."""
    names: dict[str, str] = {}
    for namespace in NAMESPACES:
        for title in list_titles(namespace):
            names.setdefault(title_to_local_filename(title), title)
    return names


def digit_pair_dot_variants(url: str) -> list[str]:
    """Generate URL variants where each `_<d>_<d>_` digit pair becomes
    `_<d>.<d>_`. The crawler collapsed dots into underscores, so version
    numbers like ``4.0`` round-trip ambiguously. Returns the variants in
    "try first" order (more-specific first), excluding the original.
    """
    # Find all overlapping `_<digit>_<digit>_` boundaries that could be dots.
    # We apply one substitution at a time (the typical case is a single
    # version-number pair).
    pat = re.compile(r"_(\d)_(\d)_")
    variants = []
    for m in pat.finditer(url):
        candidate = url[: m.start()] + f"_{m.group(1)}.{m.group(2)}_" + url[m.end() :]
        if candidate != url:
            variants.append(candidate)
    return variants


def subpage_variants(url: str) -> list[str]:
    """Generate URL variants where the LAST underscore in the page title
    is treated as a subpage separator (``/``). MediaWiki subpages like
    ``INES_Mapper_074/Icon`` were collapsed by the crawler into
    ``INES_Mapper_074_Icon``.
    """
    # Operate only on the path portion. We don't replace underscores in
    # the namespace prefix (`Category:`, `User:` etc.) so we look at the
    # part AFTER the last `:` (if any).
    proto, _, rest = url.partition("://")
    host_and_path = rest
    last_slash = host_and_path.rfind("/")
    if last_slash < 0:
        return []
    title = host_and_path[last_slash + 1 :]
    prefix = host_and_path[: last_slash + 1]
    # Walk underscore positions from rightmost to leftmost — the rightmost
    # ones are most-likely subpage separators in practice.
    underscores = [i for i, ch in enumerate(title) if ch == "_"]
    variants = []
    for i in reversed(underscores):
        # Only flip if it's BELOW a colon-separator (don't break namespace).
        colon = title.rfind(":")
        if i <= colon:
            continue
        new_title = title[:i] + "/" + title[i + 1 :]
        variants.append(f"{proto}://{prefix}{new_title}")
    return variants


def list_missing(target: Path) -> Counter[str]:
    """Re-discover missing local-pointing .xhtml refs (filters out
    gopher://, anchors, non-extension refs). Mirrors the verifier's
    logic but is fully self-contained here so this script doesn't
    depend on the restorer module API surface.
    """
    attr_pat = re.compile(r'\b(src|href)="([^"]*)"')
    external_prefixes = (
        "http://",
        "https://",
        "//",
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
    )
    local_files = {p.name for p in target.iterdir() if p.is_file()}
    unresolved: Counter[str] = Counter()
    for xhtml in target.glob("*.xhtml"):
        try:
            text = xhtml.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        for m in attr_pat.finditer(text):
            value = m.group(2)
            if (
                not value
                or value.startswith("#")
                or value.startswith(external_prefixes)
            ):
                continue
            if value.startswith("/w/images/") or value.startswith("../wiki-images/"):
                continue
            local_path = value.split("#", 1)[0].split("?", 1)[0]
            if not local_path:
                continue
            decoded = urllib.parse.unquote(local_path)
            basename = Path(decoded).name
            if not basename or "." not in basename:
                # Non-file refs (e.g., bare identifiers in URL paths).
                continue
            if basename not in local_files:
                unresolved[basename] += 1
    return unresolved


def title_to_local_filename(title: str) -> str:
    """The crawler's filename transform applied to an upstream title.

    Spaces and underscores are the same thing in a MediaWiki title, and
    every other non-``[A-Za-z0-9_]`` character (``:`` ``/`` ``.`` ``-``)
    is replaced by ``_``, one for one (runs are not collapsed). The
    result is always a bare filename: it cannot contain a path
    separator, so a title can never write outside the mirror. The
    transform is many-to-one (``RAMBO-1`` and ``RAMBO 1`` give the same
    file), so ``refresh_pages`` refuses titles that collide.
    """
    return re.sub(r"[^A-Za-z0-9_]", "_", title.strip().replace(" ", "_")) + ".xhtml"


def exclusive_write(dest: Path, body: bytes) -> None:
    """Create ``dest`` and write ``body`` to it, refusing if anything exists there.

    ``O_CREAT | O_EXCL`` makes "does a backup already exist" and "create it"
    one step, so a backup that appears between a check and the write can
    never be replaced (a dangling symlink counts as existing). Raises
    ``FileExistsError`` in that case; a failed write removes the partial
    file. For the stale-copy backups, which must never overwrite an earlier
    run's copy (v3.7.4 audit of #719's Antigravity round).
    """
    # Mode "x" is O_CREAT | O_EXCL (with O_CLOEXEC and, on Windows, binary
    # mode); a FileExistsError from `open` leaves nothing to clean up.
    fh = open(dest, "xb")  # noqa: SIM115 - closed by the `with` below
    try:
        # The flush in `with`'s exit (a full disk, an I/O error) is inside
        # the `try` too, so a partial backup is never left behind.
        with fh:
            fh.write(body)
    except BaseException:
        # Best effort: a failing cleanup must not replace the original error.
        try:
            dest.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def atomic_write(dest: Path, body: bytes) -> None:
    """Write ``body`` to a temporary sibling, then rename it over ``dest``.

    An interruption or a full disk leaves either the old file or the new
    one, never a truncated page. The temporary name is unique per call
    (``mkstemp``), and it is removed if the write or the rename fails.
    """
    fd, tmp_name = tempfile.mkstemp(prefix=f".{dest.name}.", suffix=".tmp", dir=dest.parent)
    tmp = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as fh:
            fh.write(body)
        # mkstemp creates 0o600; give the page the mode a plain write would.
        umask = os.umask(0)
        os.umask(umask)
        os.chmod(tmp, 0o666 & ~umask)
        os.replace(tmp, dest)
    except BaseException:
        tmp.unlink(missing_ok=True)
        raise


def refresh_pages(target: Path, args: argparse.Namespace) -> int:
    """``--pages`` mode: re-fetch named pages, backing up stale copies.

    Every check that can refuse the run happens before the first request
    or write: an empty title, two titles naming the same file, a missing
    or unusable ``--backup-dir``, a backup directory that is the mirror
    itself, and a backup that already exists (a second run into the same
    directory would otherwise overwrite the original stale copy with the
    first run's fresh one).
    """
    plan: list[tuple[str, str, Path]] = []
    seen: dict[str, str] = {}
    for title in args.pages:
        if not title.strip():
            print("error: empty page title", file=sys.stderr)
            return 2
        name = title_to_local_filename(title)
        if name in seen:
            print(
                f"error: titles {seen[name]!r} and {title!r} both map to {name}",
                file=sys.stderr,
            )
            return 2
        seen[name] = title
        wiki_title = title.strip().replace(" ", "_")
        if (
            wiki_title.startswith("/")
            or {".", ".."} & set(wiki_title.split("/"))
            or re.search(r"[#?\\<>\[\]{}|]", wiki_title)
            # ASCII control characters (a pasted newline or tab included) are
            # no part of a page title either (v3.7.4 audit of #704). Checked
            # on the title AS GIVEN: `strip()` above would hide a leading or
            # trailing newline or tab (#719 review).
            or re.search(r"[\x00-\x1f\x7f]", title)
        ):
            print(f"error: title {title!r} is not a wiki page title", file=sys.stderr)
            return 2
        url = f"{NESDEV_BASE}/wiki/{urllib.parse.quote(wiki_title, safe=':/_-.()')}"
        plan.append((title, url, target / name))

    existing = [dest for _, _, dest in plan if dest.exists()]
    backup_dir: Path | None = None
    if existing and not args.backup_dir:
        print(
            f"error: {len(existing)} named page(s) already exist; pass "
            "--backup-dir so the stale copies are kept",
            file=sys.stderr,
        )
        return 2
    if args.backup_dir:
        # Validated whenever it is given, so a page that appears during the
        # run still has somewhere to go.
        backup_dir = Path(args.backup_dir).resolve()
        mirror = target.resolve()
        if backup_dir == mirror or backup_dir.is_relative_to(mirror):
            print("error: --backup-dir must be outside the mirror", file=sys.stderr)
            return 2
        if backup_dir.exists() and not backup_dir.is_dir():
            print(f"error: --backup-dir {backup_dir} is not a directory", file=sys.stderr)
            return 2
        # Over EVERY planned page, not only those on disk now: a page that
        # appears during the run is backed up too, and must not overwrite an
        # earlier run's stale copy either (v3.7.4 audit of #704). A dangling
        # symlink counts as taken.
        clashes = [
            dest.name
            for _, _, dest in plan
            if (backup_dir / dest.name).exists() or (backup_dir / dest.name).is_symlink()
        ]
        if clashes:
            print(
                f"error: {len(clashes)} backup(s) already exist in {backup_dir} "
                f"(first: {clashes[0]}); use a new --backup-dir so no earlier "
                "stale copy is overwritten",
                file=sys.stderr,
            )
            return 2

    if args.report:
        # Checked before any request, as every other refusal is: an
        # unwritable report used to fail only after every page had been
        # fetched and replaced (v3.7.4 audit of #704).
        given = Path(args.report).absolute()
        # The directory the report's own entry lives in, resolved the way the
        # OS will open it (symlinks first, then `..`): never `normpath`, which
        # collapses `..` lexically and so misreads `<link-into-mirror>/../r.md`
        # (#719 review). `<mirror>/../r.md` resolves outside and is accepted.
        # A symlink loop makes `resolve()` raise (RuntimeError before Python
        # 3.13, OSError after); refuse it here like any other bad path.
        try:
            report = given.resolve()
            mirror = target.resolve()
            entry_dir = given.parent.resolve()
        except (OSError, RuntimeError) as exc:
            print(f"error: --report {args.report} cannot be resolved: {exc}", file=sys.stderr)
            return 2
        # Newer Pythons resolve a symlink loop without raising; `stat` still
        # reports ELOOP, which the final write would hit after the fetches.
        if given.is_symlink():
            try:
                os.stat(given)
            except OSError as exc:
                if exc.errno == errno.ELOOP:
                    print(f"error: --report {args.report} is a symlink loop", file=sys.stderr)
                    return 2
        if report.is_dir():
            print(f"error: --report {report} is a directory", file=sys.stderr)
            return 2
        # A report inside the --backup-dir that this run creates (before any
        # request) is fine even though the directory does not exist yet; its
        # creation is checked when it happens (#719 review).
        in_new_backup_dir = (
            backup_dir is not None and not backup_dir.exists() and entry_dir == backup_dir
        )
        # `given.parent` too: `resolve()` collapses `..` across a directory
        # that does not exist, which the later open would not.
        if not in_new_backup_dir and (not given.parent.is_dir() or not report.parent.is_dir()):
            print(f"error: --report's directory {report.parent} does not exist", file=sys.stderr)
            return 2
        # Both where the write lands and where its entry lives: a symlink
        # inside the mirror that points outside it would otherwise pass, and
        # the write would then go through the mirror's own entry.
        if report.is_relative_to(mirror) or entry_dir.is_relative_to(mirror):
            print("error: --report must be outside the mirror", file=sys.stderr)
            return 2
        # Nor may it be the path of a stale copy this run keeps: the report
        # is written last and would overwrite that backup (#719 review).
        if backup_dir is not None and any(
            report == backup_dir / dest.name for _, _, dest in plan
        ):
            print(f"error: --report {report} is a backup this run writes", file=sys.stderr)
            return 2
        # An existing report is truncated in place, which needs only the
        # file to be writable; creating one needs its directory (#719 review).
        writable = (
            in_new_backup_dir
            or (
                os.access(report, os.W_OK)
                if report.exists()
                else os.access(report.parent, os.W_OK | os.X_OK)
            )
        )
        if not writable:
            print(f"error: --report {report} is not writable", file=sys.stderr)
            return 2

    if args.dry_run:
        for _, url, dest in plan:
            state = "replace" if dest.exists() else "add"
            print(f"  [dry] {dest.name:<45} <- {url} ({state})")
        print(f"\nPlanned: {len(plan)} ({len(existing)} replace, "
              f"{len(plan) - len(existing)} add)")
        return 0

    if backup_dir is not None:
        try:
            backup_dir.mkdir(parents=True, exist_ok=True)
        except OSError as exc:
            print(f"error: cannot create --backup-dir: {exc}", file=sys.stderr)
            return 2

    refreshed: list[str] = []
    added: list[str] = []
    failed: list[str] = []
    stopped = False
    for title, url, dest in plan:
        try:
            status, body = fetch(url)
        except StopFetching as exc:
            print(f"error: stopped: {exc}", file=sys.stderr)
            failed.append(f"{dest.name} and every later page: stopped, {exc}")
            stopped = True
            break
        why = page_problem(status, body)
        if why:
            kept = "old copy kept" if dest.exists() else "nothing written"
            failed.append(f"{dest.name} ({why}) from {url}")
            print(f"  FAIL {dest.name:<45} <- {url}  ({why}; {kept})")
            continue
        body = redirect_stub(title, body) or body
        try:
            if dest.exists():
                if backup_dir is None:
                    # Created by something else since the preflight check.
                    failed.append(f"{dest.name} (appeared during the run; no --backup-dir)")
                    print(f"  FAIL {dest.name:<45} appeared during the run; left untouched")
                    continue
                backup = backup_dir / dest.name
                try:
                    # Preflight found none; if one appeared since, refuse
                    # rather than overwrite a stale copy kept by an earlier run.
                    exclusive_write(backup, dest.read_bytes())
                except FileExistsError:
                    failed.append(f"{dest.name} (backup {backup} appeared during the run)")
                    print(
                        f"  FAIL {dest.name:<45} its backup appeared during the run; left untouched"
                    )
                    continue
                atomic_write(dest, body)
                refreshed.append(dest.name)
            else:
                atomic_write(dest, body)
                added.append(dest.name)
        except OSError as exc:
            failed.append(f"{dest.name} ({exc})")
            print(f"  FAIL {dest.name:<45} {exc}")
            continue
        print(f"  OK   {dest.name:<45} <- {url}  ({len(body):,} B)")

    print()
    print(f"Refreshed: {len(refreshed)}  Added: {len(added)}  Failed: {len(failed)}")
    if backup_dir is not None and refreshed:
        print(f"Stale copies kept in: {backup_dir}")
    if args.report:
        lines = ["# nesdev_wiki named-page refresh", "", f"Target: `{target}`", ""]
        lines += [f"- refreshed `{n}`" for n in refreshed]
        lines += [f"- added `{n}`" for n in added]
        lines += [f"- FAILED {n}" for n in failed]
        try:
            Path(args.report).write_text("\n".join(lines) + "\n", encoding="utf-8")
        except OSError as exc:
            print(f"error: cannot write --report: {exc}", file=sys.stderr)
            return 2
    if stopped:
        return 3
    return 0 if not failed else 1


# --- --changed-since --------------------------------------------------------

# Files of the mirror that are no page of the wiki's.
OWN_FILES = {"Special_AllPages.xhtml"}
# What the files of another wiki's pages begin with.
_INTERWIKI_FILES = tuple(f"{p}_" for p in INTERWIKI_PREFIXES)
STUB_RE = re.compile(r'<div class="article">\s*See <a href="([^"#]+)[^"]*">[^<]*</a>\.</div></body>')
# One failed request is a page's problem; this many in a row are the site's.
MAX_FAILURES_IN_A_ROW = 5


def pick_filenames(
    titles: dict[str, bool], target: Path
) -> tuple[dict[str, str], list[tuple[str, str]]]:
    """Give each title its file; of two titles with one file, keep one.

    The page the mirror already holds under that name wins (its canonical
    link says which it is), then an article over a redirect, then the first
    by title. Returns the mapping and the (title, file) pairs left out.
    """
    groups: dict[str, list[str]] = {}
    for title in titles:
        groups.setdefault(title_to_local_filename(title), []).append(title)
    names: dict[str, str] = {}
    left_out: list[tuple[str, str]] = []
    for name, group in groups.items():
        if len(group) > 1:
            held = ""
            if (target / name).exists():
                text = (target / name).read_text(encoding="utf-8", errors="replace")
                m = re.search(r'<link rel="canonical" href="[^"]*/wiki/([^"]+)"', text)
                held = urllib.parse.unquote(html.unescape(m.group(1))).replace("_", " ") if m else ""
            group.sort(key=lambda t: (t != held, titles[t], t))
            left_out += [(t, name) for t in group[1:]]
        names[name] = group[0]
    return names, sorted(left_out)


def plan_changes(
    target: Path,
    since: datetime.date,
    names: dict[str, str],
    titles: dict[str, bool],
    edits: dict[str, datetime.datetime],
    redirects: dict[str, str],
    recent: set[str] | None,
    refetch_limit: int,
) -> tuple[dict[str, str], list[int]]:
    """Which files to fetch and why, and the namespaces not covered."""
    sizes = Counter(namespace_of(t) for t in titles)
    uncovered = [
        n for n, size in sorted(sizes.items()) if n and recent is None and size > refetch_limit
    ]
    wanted: dict[str, str] = {}
    for name, title in names.items():
        dest = target / name
        if not dest.exists():
            wanted[name] = "missing"
            continue
        text = dest.read_text(encoding="utf-8", errors="replace")
        stub = STUB_RE.search(text)
        namespace = namespace_of(title)
        if titles[title] and title_to_local_filename(redirects.get(title, "")) == name:
            continue  # another spelling of the page this file already holds
        if titles[title]:
            goal = redirects.get(title)
            if goal is None:
                changed = stub is None or (recent is not None and title in recent)
            else:
                # The listing names the page a redirect leads to and not the section. So one that
                # was edited is fetched, and where that is not known, each of them, if they are
                # not too many.
                changed = (
                    stub is None
                    or html.unescape(stub.group(1)) != title_to_local_filename(goal)
                    or (title in recent if recent is not None else len(redirects) <= refetch_limit)
                )
            if changed:
                wanted[name] = "redirect changed"
        elif stub:
            wanted[name] = "no longer a redirect"
        elif NO_PAGE_TEXT in text:
            wanted[name] = "did not exist before"
        elif namespace == 0:
            edited = edits.get(title)
            if edited is None or edited.date() >= since:
                wanted[name] = "edited"
        elif recent is not None:
            if title in recent:
                wanted[name] = "edited"
        elif namespace not in uncovered:
            wanted[name] = "namespace re-fetched"
    return wanted, uncovered


def stage_pages(stage: Path, wanted: dict[str, str], names: dict[str, str]) -> list[str]:
    """Fetch every wanted page into ``stage``; returns the failures.

    A page staged by an earlier run is not fetched again, if it was the page
    of the same title: two titles can have one file, and which of them has it
    can change between two runs.
    """
    failed: list[str] = []
    in_a_row = 0
    of = stage.with_name(f"{stage.name}-titles")
    of.mkdir(exist_ok=True)
    todo = []
    for name in sorted(wanted):
        note = of / name
        if (stage / name).exists() and note.exists() and note.read_text(encoding="utf-8") == names[name]:
            continue
        (stage / name).unlink(missing_ok=True)
        todo.append(name)
    for i, name in enumerate(todo, 1):
        url = page_url(names[name])
        status, body = fetch(url)
        if status == 200 and b'"wgPageName"' not in body:
            # No page of this wiki at all: a challenge or a login wall.
            raise StopFetching(
                f"an answer from {url} that is no wiki page", _evidence(url, status, None, body)
            )
        why = page_problem(status, body)
        if why:
            failed.append(f"{name} ({why}) from {url}")
            print(f"  FAIL {name}  ({why})")
            in_a_row = 0 if status == 404 or why == NO_SUCH_PAGE else in_a_row + 1
            if in_a_row >= MAX_FAILURES_IN_A_ROW:
                raise StopFetching(f"{in_a_row} failures in a row, the last from {url}")
            continue
        in_a_row = 0
        # The title first: a page without one is fetched again.
        atomic_write(of / name, names[name].encode())
        atomic_write(stage / name, body)
        print(f"  [{i}/{len(todo)}] {name}", flush=True)
    return failed


def apply_page(target: Path, backup_dir: Path, name: str, title: str, raw: bytes) -> str:
    """Put one staged page into the mirror, keeping the old copy.

    Returns "refreshed", "added" or "already" (an interrupted run got this
    far). Raises ``FileExistsError`` when the backup directory holds a
    different old copy, which is never overwritten.
    """
    new = redirect_stub(title, raw) or raw
    dest = target / name
    if not dest.exists():
        atomic_write(dest, new)
        return "added"
    old = dest.read_bytes()
    if old == new:
        return "already"
    backup = backup_dir / name
    if not (backup.is_file() and backup.read_bytes() == old):
        exclusive_write(backup, old)
    atomic_write(dest, new)
    return "refreshed"


def update_index(target: Path, names: dict[str, str], titles: dict[str, bool]) -> int:
    """Add the pages `Special_AllPages.xhtml` lacks (redirects are not in it)."""
    index = target / "Special_AllPages.xhtml"
    if not index.is_file():
        return 0
    text = index.read_text(encoding="utf-8")
    nav = re.search(r'(<nav class="allpages"><ul>)(.*?)(</ul></nav>)', text, re.S)
    if not nav:
        return 0
    item = re.compile(r'<li id="[^"]*"><a href="([^"]+)" title="([^"]*)">.*?</a></li>', re.S)
    entries = {html.unescape(m.group(1)): (html.unescape(m.group(2)), m.group(0)) for m in item.finditer(nav.group(2))}
    before = len(entries)
    for name, title in names.items():
        if name in entries or titles[title] or not (target / name).exists():
            continue
        shown = html.escape(title)
        anchor = name.removesuffix(".xhtml")
        entries[name] = (title, f'<li id="{html.escape(anchor)}"><a href="{html.escape(name)}" title="{shown}">{shown}</a></li>')
    if len(entries) == before:
        return 0
    body = "".join(e[1] for e in sorted(entries.values(), key=lambda e: e[0].casefold()))
    text = text[: nav.start(2)] + body + text[nav.end(2) :]
    atomic_write(index, text.encode())
    return len(entries) - before


def _md(text: str) -> str:
    return text.replace("|", "\\|")


# --- the record, `REFRESHED.md` ----------------------------------------------

RECORD = "REFRESHED.md"
TABLE = "## Every page"


def read_record(target: Path) -> tuple[str, dict[str, tuple[str, str, str, str]]]:
    """The last run's record: its text before the table, and the table's rows as
    {file: (title, last edit, result, day of the comparison)}.

    Before v3.8.4 the rows had no day: then it is the day the record names.
    That record also called a page "unchanged" whose fetch had failed or whose
    namespace no list covered. Such a row is left out: the page was not compared.
    """
    path = target / RECORD
    if not path.is_file():
        return "", {}
    head, _, rest = path.read_text(encoding="utf-8").partition(f"{TABLE}\n")
    first = re.search(r"^(\d{4}-\d\d-\d\d), by ", head, re.M)
    day = first.group(1) if first else ""
    failed = set(re.findall(r"^- (\S+\.xhtml) \(", head.partition("\n## Failed")[2].partition("\n## ")[0], re.M))
    covered_not = re.search(r"^- Not covered: (.*) \(too many pages", head, re.M)
    uncovered = set(covered_not.group(1).split(", ")) if covered_not else set()
    rows = {}
    for line in rest.splitlines():
        cells = [c.strip().replace("\\|", "|") for c in re.split(r"(?<!\\)\|", line)[1:-1]]
        if len(cells) in (4, 5) and re.fullmatch(r"`[^`]+\.xhtml`", cells[1]):
            name = cells[1].strip("`")
            if len(cells) == 4 and (name in failed or NAMESPACES[namespace_of(cells[0])] in uncovered):
                continue
            rows[name] = (cells[0], cells[2], cells[3], cells[4] if len(cells) == 5 else day)
    return head, rows


def write_record(
    target: Path,
    lines: list[str],
    sections: list[tuple[str, list[str]]],
    rows: dict[str, tuple[str, str, str, str]],
) -> int:
    """Write the record of a run; returns how many pages were never compared.

    Rows of pages this run did not look at stay as they were, and so does the
    text of the last record (its own "earlier" part is in its backup).
    """
    old_head, old_rows = read_record(target)
    local = {p.name for p in target.glob("*.xhtml")}
    rows = {n: r for n, r in {**old_rows, **rows}.items() if n in local or n in rows}
    for heading, entries in sections:
        if entries:
            lines += [f"## {heading} ({len(entries)})", "", *entries, ""]
    earlier = old_head.partition("\n## The refresh before this one")[0].strip()
    if earlier:
        body = earlier.removeprefix("# When this copy was refreshed").strip()
        lines += ["## The refresh before this one", "", re.sub(r"^#", "##", body, flags=re.M), ""]
    lines += [TABLE, "", "| Page | File | Last edit | Result | Compared |", "|---|---|---|---|---|"]
    for name, (title, edited, result, day) in sorted(
        rows.items(), key=lambda kv: (kv[1][0].casefold(), kv[0])
    ):
        lines.append(f"| {_md(title)} | `{name}` | {edited} | {result} | {day} |")
    unnamed = sorted(
        n for n in local - set(rows) - OWN_FILES if not n.startswith(_INTERWIKI_FILES)
    )
    if unnamed:
        lines += ["", f"## Not compared with the wiki ({len(unnamed)})", ""]
        lines += [f"- `{n}`" for n in unnamed]
    atomic_write(target / RECORD, ("\n".join(lines) + "\n").encode())
    return len(unnamed)


# --- palettes ----------------------------------------------------------------

# The three emphasis bits times 64 colours, and how the pages write one.
PALETTE_COLOURS = 512
SWATCH_RE = re.compile(r"background-color:\s*#([0-9A-Fa-f]{6})[^>]*>\s*\$([0-9A-Fa-f]{2})")


def palette_of(text: str) -> bytes | None:
    """The .pal file a page's colour table stands for, or None if it holds no
    whole table: 512 colours, labelled $00 to $3F eight times over."""
    swatches = SWATCH_RE.findall(text)
    if [int(label, 16) for _, label in swatches] != [i % 64 for i in range(PALETTE_COLOURS)]:
        return None
    return bytes.fromhex("".join(colour for colour, _ in swatches))


def rebuild_palettes(target: Path, backup_dir: Path) -> tuple[list[str], list[str]]:
    """Write every .pal that is missing or differs from the table in its page.

    Returns what was written and what failed: the pages are in place by now, so
    nothing here may end the run before its record is written.
    """
    written, failed = [], []
    for page in sorted(target.glob("File_*_pal.xhtml")):
        text = page.read_text(encoding="utf-8", errors="replace")
        title = held_title(page.name, text)
        data = palette_of(text)
        if data is None or title is None or not re.fullmatch(r"File:[^/]+\.pal", title):
            continue
        name = title.removeprefix("File:").replace(" ", "_")
        dest = target / name
        state = "added"
        try:
            if dest.exists():
                old = dest.read_bytes()
                if old == data:
                    continue
                backup = backup_dir / name
                if not (backup.is_file() and backup.read_bytes() == old):
                    exclusive_write(backup, old)
                state = "replaced"
            atomic_write(dest, data)
        except OSError as exc:
            failed.append(f"{name} ({exc})")
            continue
        written.append(f"- {name} ({state}, {len(data)} bytes)")
    return written, failed


# --- --compare-held ----------------------------------------------------------


def held_title(name: str, text: str) -> str | None:
    """The title of a page of the copy, from its canonical link, or None if it
    has none of this wiki's or one that would not be stored under ``name``."""
    m = re.search(r'<link rel="canonical" href="([^"]*)"', text) or re.search(
        r'<meta property="og:url" content="([^"]*)"', text
    )
    base = f"{NESDEV_BASE}/wiki/"
    url = html.unescape(m.group(1)) if m else ""
    title = urllib.parse.unquote(url.removeprefix(base)).replace("_", " ")
    if not url.startswith(base) or title_to_local_filename(title) != name:
        return None
    return title


def held_revision(text: str) -> int | None:
    """The revision a page of the copy shows, in any of its three formats."""
    revision = page_config(text, "wgRevisionId")
    if isinstance(revision, int) and not isinstance(revision, bool) and revision:
        return revision
    m = re.search(r'<p class="lastmod">Last edited on [^<]*\(revision id (\d+)\)', text) or re.search(
        r"<!-- Saved in (?:(?!-->).)*? revision id (\d+)", text, re.S
    )
    return int(m.group(1)) if m else None


def same_page(old: str, new: str) -> bool:
    """Is the page of the copy the page the wiki sent? By revision id alone.

    The crawler left the id out of a few pages. Such a page is taken from the
    wiki once and has one from then on. Comparing words instead needs to know
    which words around the article are the wiki's own, and a page that only
    grew would pass for the same.
    """
    revision = held_revision(old)
    return revision is not None and revision == page_config(new, "wgRevisionId")


def compare_held(target: Path, args: argparse.Namespace) -> int:
    """``--compare-held`` mode; see the module docstring."""
    known = {name or "Article": n for n, name in NAMESPACES.items()}
    asked = {a.replace("_", " ") for a in args.compare_held} or set(known)
    if asked - set(known):
        print(f"error: no namespace {sorted(asked - set(known))[0]!r}; there are "
              f"{', '.join(known)}", file=sys.stderr)  # fmt: skip
        return 2
    backup_dir = usable_backup_dir(target, args.backup_dir)
    if backup_dir is None:
        return 2
    _, rows = read_record(target)
    before = args.compared_before
    names: dict[str, str] = {}
    untitled: list[str] = []
    for page in sorted(target.glob("*.xhtml")):
        if page.name in OWN_FILES or page.name.startswith(_INTERWIKI_FILES):
            continue
        day = rows[page.name][3] if page.name in rows else ""
        if day and not (before and day < before.isoformat()):
            continue
        title = held_title(page.name, page.read_text(encoding="utf-8", errors="replace"))
        if title is None:
            untitled.append(page.name)
        elif (NAMESPACES[namespace_of(title)] or "Article") in asked:
            names[page.name] = title
    count = Counter(NAMESPACES[namespace_of(t)] or "Article" for t in names.values())
    print(f"{len(names)} pages to compare:")
    for namespace, n in count.most_common():
        print(f"  {n:>5}  {namespace}")
    if untitled:
        print(f"  {len(untitled):>5}  without a title of this wiki, left out")
    if args.dry_run:
        for name, title in names.items():
            print(f"  [dry] {name:<45} <- {page_url(title)}")
        return 0
    if not names:
        print("Nothing to compare; nothing was changed.")
        return 0
    stage, failed = fetch_to_stage(backup_dir, dict.fromkeys(names, "compared"), names)
    if stage is None:
        return 3

    gone_marks = ("(HTTP 404)", f"({NO_SUCH_PAGE})")
    gone = {f.partition(" ")[0] for f in failed if any(m in f for m in gone_marks)}
    failed = [f for f in failed if f.partition(" ")[0] not in gone]
    today = datetime.datetime.now(datetime.timezone.utc).date().isoformat()
    done: dict[str, tuple[str, str, str, str]] = {}
    for name, title in names.items():
        if name in gone:
            done[name] = (title, rows[name][1] if name in rows else "not known", "gone", today)
            continue
        if not (stage / name).exists():
            continue
        raw = (stage / name).read_bytes()
        text = raw.decode("utf-8", errors="replace")
        redirect = redirect_stub(title, raw)
        edited = "redirect" if redirect else last_edited(text) or "not known"
        if redirect is None and same_page((target / name).read_text("utf-8", "replace"), text):
            result = "unchanged"
        else:
            try:
                result = apply_page(target, backup_dir, name, title, raw)
            except OSError as exc:
                failed.append(f"{name} ({exc})")
                continue
            result = "unchanged" if result == "already" else result
        done[name] = (title, edited, result, today)
    keep_record(target, backup_dir)
    palettes, not_written = rebuild_palettes(target, backup_dir) if "File" in asked else ([], [])
    failed += not_written
    results = Counter(row[2] for row in done.values())
    totals = (
        f"{results['unchanged']} unchanged, {results['refreshed']} refreshed, "
        f"{results['gone']} gone, {len(failed)} failed"
    )
    lines = [
        "# When this copy was refreshed",
        "",
        f"{today}, by `scripts/download_missing_nesdev_pages.py --compare-held`.",
        "",
        f"- Pages of the copy compared with the wiki: {len(names)} ("
        + ", ".join(f"{n} {namespace}" for namespace, n in count.most_common())
        + ").",
        f"- {totals}.",
        "- This mode adds no page, and images are not fetched.",
        "",
    ]
    sections = [
        ("Failed", [f"- {f}" for f in failed]),
        ("No longer on the wiki; kept", [f"- `{n}`" for n in sorted(gone)]),
        ("Palettes written from the table in their page", palettes),
        ("Without a title of this wiki, left out", [f"- `{n}`" for n in untitled]),
    ]
    left = write_record(target, lines, sections, done)
    print(f"\nPages: {totals}")
    for line in [*failed, *palettes]:
        print(f"  {line}")
    print(f"Never compared: {left}")
    print(f"Old copies: {backup_dir}  Raw pages: {stage}")
    print("Now run process_raw_nesdev_pages.py, then restore_nesdev_wiki_image_links.py --verify")
    return 0 if not failed else 1


def read_listings(since: datetime.date) -> dict:
    """Ask the wiki what it holds and what changed."""
    edits = list_last_edits()
    titles: dict[str, bool] = {}
    for namespace in NAMESPACES:
        titles.update(list_titles(namespace))
    redirects = list_redirects()
    recent = None
    today = datetime.datetime.now(datetime.timezone.utc).date()
    if since >= today - datetime.timedelta(days=RECENT_DAYS - 1):
        recent = list_recent_changes()
    return {
        "complete": True,
        "titles": titles,
        "edits": edits,
        "redirects": redirects,
        "recent": recent,
        "uploads": list_uploads(),
    }


def save_listings(path: Path, listings: dict) -> None:
    """Keep the listings, so that a later run need not ask for them."""
    data = {
        **listings,
        "edits": {t: d.isoformat() for t, d in listings["edits"].items()},
        "uploads": {t: d.isoformat() for t, d in listings["uploads"].items()},
        "recent": None if listings["recent"] is None else sorted(listings["recent"]),
    }
    atomic_write(path, json.dumps(data, ensure_ascii=False, indent=1).encode())


def load_listings(path: Path) -> dict:
    """Read a ``--listing`` file. Every key is optional.

    ``edits`` {title: ISO time of the last edit}, ``redirects`` {title:
    target}, ``recent`` [titles of other namespaces known to have changed;
    without it that is not known, which is not the same as none],
    ``uploads`` {file: ISO time}, ``titles`` {title: is it a redirect}.
    Without ``titles`` the file is a part of the wiki: only what it names
    is fetched, and nothing is said about pages it does not name.
    Raises ``ValueError`` if the file is no such thing.
    """
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict):
        raise ValueError("not a JSON object")
    try:
        edits = {t: datetime.datetime.fromisoformat(d) for t, d in data.get("edits", {}).items()}
        uploads = {t: datetime.datetime.fromisoformat(d) for t, d in data.get("uploads", {}).items()}
        redirects = {str(a): str(b) for a, b in data.get("redirects", {}).items()}
        recent = data.get("recent")
        if recent is not None:
            if not isinstance(recent, list):
                raise TypeError("`recent` is not a list")
            recent = {str(t) for t in recent}
        titles = {str(t): bool(r) for t, r in data.get("titles", {}).items()}
    except (AttributeError, TypeError) as exc:
        raise ValueError(str(exc)) from exc
    complete = bool(titles) and bool(data.get("complete"))
    if not complete:
        titles = {**dict.fromkeys(edits, False), **dict.fromkeys(recent or (), False), **titles}
        titles.update(dict.fromkeys(redirects, True))
    # As the wiki reads a title: white space and `_` around its parts, a leading colon and the
    # case of a namespace mean nothing.
    special = re.compile(r"[\s_:]*special[\s_]*:", re.I)
    bad = [t for t in titles if re.search(r"[#?<>\[\]{}|\x00-\x1f\x7f]", t) or special.match(t)]
    if bad:
        raise ValueError(f"not a page title: {bad[0]!r}")
    return {
        "complete": complete,
        "titles": titles,
        "edits": edits,
        "redirects": redirects,
        "recent": recent,
        "uploads": uploads,
    }


def usable_backup_dir(target: Path, given: str) -> Path | None:
    """The backup directory, or None (said on stderr) if it cannot be one."""
    backup_dir = Path(given).resolve()
    if backup_dir.is_relative_to(target.resolve()):
        print("error: --backup-dir must be outside the mirror", file=sys.stderr)
        return None
    if backup_dir.exists() and not backup_dir.is_dir():
        print(f"error: --backup-dir {backup_dir} is not a directory", file=sys.stderr)
        return None
    return backup_dir


def keep_record(target: Path, backup_dir: Path) -> None:
    """Copy the last record beside the old pages (the first one of this directory stays)."""
    record = target / RECORD
    if record.is_file() and not (backup_dir / RECORD).exists():
        exclusive_write(backup_dir / RECORD, record.read_bytes())


def fetch_to_stage(
    backup_dir: Path, wanted: dict[str, str], names: dict[str, str], listings: dict | None = None
) -> tuple[Path | None, list[str]]:
    """Fetch the wanted pages into ``<backup-dir>/staged``: (that directory, the
    failures), or None for the directory if the run has to end here."""
    stage = backup_dir / "staged"
    try:
        stage.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        print(f"error: cannot create {stage}: {exc}", file=sys.stderr)
        return None, []
    if listings is not None:
        save_listings(backup_dir / "listing.json", listings)
    try:
        return stage, stage_pages(stage, wanted, names)
    except StopFetching as exc:
        print(f"error: stopped: {exc}", file=sys.stderr)
        if exc.evidence:
            (backup_dir / "refused.txt").write_text(exc.evidence, encoding="utf-8")
            print(f"The answer is in {backup_dir / 'refused.txt'}", file=sys.stderr)
        print("Nothing in the mirror was changed; the same command goes on from here.")
        return None, []


def refresh_changed(target: Path, args: argparse.Namespace) -> int:
    """``--changed-since`` mode; see the module docstring."""
    since: datetime.date = args.changed_since
    today = datetime.datetime.now(datetime.timezone.utc).date()
    if since > today:
        print(f"error: {since} is in the future", file=sys.stderr)
        return 2
    backup_dir = usable_backup_dir(target, args.backup_dir)
    if backup_dir is None:
        return 2

    if args.listing:
        try:
            listings = load_listings(Path(args.listing))
        except (OSError, ValueError) as exc:
            print(f"error: --listing {args.listing}: {exc}", file=sys.stderr)
            return 2
    else:
        print("Reading the wiki's listings ...", flush=True)
        try:
            listings = read_listings(since)
        except StopFetching as exc:
            print(f"error: stopped: {exc}", file=sys.stderr)
            print(exc.evidence, file=sys.stderr)
            print(
                "The wiki would not give this listing; nothing was changed. If you have the "
                "titles from elsewhere, put them in a file and give it with --listing.",
                file=sys.stderr,
            )
            return 3
    titles: dict[str, bool] = listings["titles"]
    edits: dict[str, datetime.datetime] = listings["edits"]
    redirects: dict[str, str] = listings["redirects"]
    recent: set[str] | None = listings["recent"]
    uploads: dict[str, datetime.datetime] = listings["uploads"]
    complete: bool = listings["complete"]

    names, left_out = pick_filenames(titles, target)
    wanted, uncovered = plan_changes(
        target, since, names, titles, edits, redirects, recent, args.refetch_limit
    )
    local = {p.name for p in target.glob("*.xhtml")}
    kept = sorted(
        n
        for n in (local - set(names) - OWN_FILES if complete else ())
        if not n.startswith(_INTERWIKI_FILES)
    )
    files = {p.name.casefold() for p in target.iterdir() if p.is_file()}
    held = {t: t.replace(" ", "_").casefold() in files for t in uploads}
    new_images = sorted(t for t in uploads if not held[t])
    old_images = sorted(
        t for t, when in uploads.items() if held[t] and when.date() >= since
    )

    reasons = Counter(wanted.values())
    print(
        f"The {'wiki' if complete else 'saved listing'} names {len(titles)} pages; "
        f"the mirror holds {len(local)}."
    )
    for reason, count in reasons.most_common():
        print(f"  {count:>5}  {reason}")
    print(f"  {len(kept):>5}  in the mirror only (kept)")
    print(f"  {len(new_images):>5}  images the mirror lacks, {len(old_images)} uploaded again since")
    if args.dry_run:
        for name in sorted(wanted):
            print(f"  [dry] {name:<45} <- {page_url(names[name])} ({wanted[name]})")
        return 0

    stage, failed = fetch_to_stage(
        backup_dir, wanted, names, None if args.listing else listings
    )
    if stage is None:
        return 3

    outcome: dict[str, str] = {}
    dates: dict[str, str] = {t: d.date().isoformat() for t, d in edits.items()}
    for name in sorted(wanted):
        if not (stage / name).exists():
            continue
        raw = (stage / name).read_bytes()
        title = names[name]
        try:
            outcome[name] = apply_page(target, backup_dir, name, title, raw)
        except OSError as exc:
            failed.append(f"{name} ({exc})")
            continue
        if not titles[title]:
            edited = last_edited(raw.decode("utf-8", errors="replace"))
            if edited:
                dates[title] = edited
    indexed = update_index(target, names, titles)
    keep_record(target, backup_dir)
    palettes, not_written = rebuild_palettes(target, backup_dir)
    failed += not_written
    files = {p.name.casefold() for p in target.iterdir() if p.is_file()}
    new_images = [t for t in new_images if t.replace(" ", "_").casefold() not in files]

    count = Counter(outcome.values())
    totals = (
        f"{count['refreshed']} refreshed, {count['added']} added, "
        f"{count['already']} already up to date, {len(failed)} failed"
    )
    lines = [
        "# When this copy was refreshed",
        "",
        f"{today.isoformat()}, by `scripts/download_missing_nesdev_pages.py "
        f"--changed-since {since.isoformat()}`.",
        "",
        f"- Pages: {totals}.",
        *(f"  - {n} because: {reason}" for reason, n in reasons.most_common()),
        f"- New entries in `Special_AllPages.xhtml`: {indexed}.",
        "- Not covered: "
        + (
            (
                ", ".join(NAMESPACES[n] for n in uncovered)
                + (" (too many pages, no list of last edits)" if uncovered else "nothing")
            )
            if complete
            else "every page a saved listing did not name (see the end)"
        )
        + ".",
        "- Images are not fetched: the site's `robots.txt` disallows `/w/images/`.",
        "",
    ]
    sections = [
        ("Failed", [f"- {f}" for f in failed]),
        ("In the copy, no longer (or never) listed by the wiki; kept", [f"- `{n}`" for n in kept]),
        (
            "Not stored: another title has the same filename",
            [f"- {t} (`{n}` holds {names[n]})" for t, n in left_out],
        ),
        ("Images the copy lacks", [f"- {t} ({uploads[t].date()})" for t in new_images]),
        ("Images uploaded again since", [f"- {t} ({uploads[t].date()})" for t in old_images]),
        ("Palettes written from the table in their page", palettes),
    ]
    rows = {}
    _, old_rows = read_record(target)
    for name, title in names.items():
        if name in wanted and name not in outcome:
            # Asked for and not got. What an earlier run found stays, else it is not compared.
            continue
        if name not in wanted and namespace_of(title) in uncovered:
            continue  # nothing said whether it changed
        edited = "redirect" if titles[title] else dates.get(title)
        if edited is None:
            edited = old_rows[name][1] if name in old_rows else "not known"
        rows[name] = (title, edited, outcome.get(name, "unchanged"), today.isoformat())
    left = write_record(target, lines, sections, rows)

    print(f"\nPages: {totals}")
    for f in failed:
        print(f"  - {f}")
    if left:
        print(f"Never compared: {left}. `--compare-held` takes them, without a listing.")
    print(f"Old copies: {backup_dir}  Raw pages: {stage}")
    print("Now run process_raw_nesdev_pages.py, then restore_nesdev_wiki_image_links.py --verify")
    return 0 if not failed else 1

def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "--target",
        help="Path to the nesdev_wiki/ directory.",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Print the URL we'd fetch for each missing file, but don't fetch.",
    )
    parser.add_argument(
        "--report",
        help="Write a Markdown summary to this path after the run.",
    )
    parser.add_argument(
        "--delay-ms",
        type=int,
        default=0,
        help="Time between two requests in ms. Values below the 1.5 s this "
        "script always keeps have no effect.",
    )
    parser.add_argument(
        "--pages",
        nargs="+",
        metavar="TITLE",
        help="Refresh these pages by upstream wiki title instead of filling "
        "missing ones (see 'Refreshing named pages' above).",
    )
    parser.add_argument(
        "--backup-dir",
        help="With --pages, --changed-since or --compare-held: copy each existing local page "
        "here before replacing it. Required by --changed-since, and by "
        "--pages when any named page already exists.",
    )
    parser.add_argument(
        "--changed-since",
        type=datetime.date.fromisoformat,
        metavar="DATE",
        help="Refresh every page edited on or after DATE (YYYY-MM-DD) and add "
        "every page the mirror lacks (see 'Refreshing everything that changed').",
    )
    parser.add_argument(
        "--compare-held",
        nargs="*",
        metavar="NAMESPACE",
        help="Compare the pages the mirror holds and the record does not call "
        "compared with the wiki, without a listing; in these namespaces, or in "
        "all (see 'Comparing what the copy already holds').",
    )
    parser.add_argument(
        "--compared-before",
        type=datetime.date.fromisoformat,
        metavar="DATE",
        help="With --compare-held: also take pages last compared before DATE.",
    )
    parser.add_argument(
        "--listing",
        metavar="FILE",
        help="With --changed-since: take the titles and dates from this JSON file "
        "and request no Special: page. A run that read the listings leaves one "
        "in <backup-dir>/listing.json.",
    )
    parser.add_argument(
        "--refetch-limit",
        type=int,
        default=700,
        help="With --changed-since: re-fetch a whole namespace that has no "
        "list of last edits if it has at most this many pages (default: 700).",
    )
    args = parser.parse_args(argv)

    if args.target:
        target = Path(args.target).resolve()
    else:
        target = Path(__file__).resolve().parent.parent / "nesdev_wiki"
    if not target.is_dir():
        print(f"error: {target} not a directory", file=sys.stderr)
        return 2

    held = args.compare_held is not None
    if sum((bool(args.pages), bool(args.changed_since), held)) > 1:
        parser.error("--pages, --changed-since and --compare-held exclude each other")
    if args.backup_dir and not (args.pages or args.changed_since or held):
        parser.error("--backup-dir is only meaningful with --pages, --changed-since or --compare-held")
    if (args.changed_since or held) and not args.backup_dir:
        parser.error("--changed-since and --compare-held need --backup-dir")
    if args.compared_before and not held:
        parser.error("--compared-before is only meaningful with --compare-held")
    if args.listing and not args.changed_since:
        parser.error("--listing is only meaningful with --changed-since")
    if (args.changed_since or held) and args.report:
        parser.error("--changed-since and --compare-held write REFRESHED.md; --report is not used")
    global _interval
    _interval = max(MIN_INTERVAL, args.delay_ms / 1000.0)
    try:
        if args.changed_since:
            return refresh_changed(target, args)
        if held:
            return compare_held(target, args)
        if args.pages:
            return refresh_pages(target, args)
        return fill_missing(target, args)
    except StopFetching as exc:
        print(f"error: stopped: {exc}", file=sys.stderr)
        return 3


def fill_missing(target: Path, args: argparse.Namespace) -> int:
    """Default mode: fetch the pages others link to and the mirror lacks."""

    missing = list_missing(target)
    print(f"Found {len(missing)} unique missing .xhtml filenames "
          f"({sum(missing.values())} references)")

    if not missing:
        return 0

    results: dict[str, dict] = {}
    titles: dict[str, str] | None = None
    for stem_with_ext, ref_count in sorted(
        missing.items(), key=lambda kv: (-kv[1], kv[0])
    ):
        if not stem_with_ext.endswith(".xhtml"):
            continue
        stem = stem_with_ext[: -len(".xhtml")]

        # Strategy: try interwiki first (only matches if prefix present),
        # else build a candidate nesdev URL with the most-likely namespace.
        # On 404, fall back to the wiki's list of titles, which resolves the
        # underscore ambiguity exactly.
        url = candidate_url_interwiki(stem)
        on_nesdev = url is None
        if url is None:
            url = candidate_url_nesdev(stem)

        if args.dry_run:
            results[stem_with_ext] = {
                "url": url,
                "status": "dry-run",
                "refs": ref_count,
            }
            print(f"  [dry] {stem_with_ext:<60} -> {url}")
            continue

        original_url = url
        status, body = fetch(url)

        # Build the fallback URL chain — try in order until one returns 200.
        if status != 200:
            fallbacks: list[str] = []
            if on_nesdev:
                if titles is None:
                    titles = titles_by_filename()
                if stem_with_ext in titles:
                    fallbacks.append(page_url(titles[stem_with_ext]))
            else:
                # No title list for the other wiki: guess that a digit pair
                # was a version number, or the last underscore a subpage.
                fallbacks.extend(digit_pair_dot_variants(url))
                fallbacks.extend(subpage_variants(url))

            for fb in fallbacks:
                s2, b2 = fetch(fb)
                if page_problem(s2, b2) is None:
                    url = fb
                    status = s2
                    body = b2
                    break

        outcome: dict
        if page_problem(status, body) is None:
            dest = target / stem_with_ext
            dest.write_bytes(body)
            outcome = {
                "url": url,
                "status": 200,
                "bytes": len(body),
                "refs": ref_count,
            }
            print(
                f"  OK   {stem_with_ext:<60} -> {url}  ({len(body):,} B, "
                f"{ref_count} refs)"
            )
        elif status == 404 and body:
            # 404 WITH body — MediaWiki redlinks return a
            # useful "page doesn't exist" HTML page. Save it as the
            # local placeholder so the cross-reference resolves and
            # the user sees the wiki's official "create this page"
            # UI when they click through. Use the ORIGINAL natural
            # URL (the redlink target) for the recorded source.
            dest = target / stem_with_ext
            dest.write_bytes(body)
            outcome = {
                "url": original_url,
                "status": status,
                "bytes": len(body),
                "refs": ref_count,
                "redlink": True,
            }
            print(
                f"  RED  {stem_with_ext:<60} -> {original_url}  "
                f"(HTTP {status} redlink placeholder, {len(body):,} B, "
                f"{ref_count} refs)"
            )
        else:
            outcome = {
                "url": url,
                "status": status,
                "bytes": 0,
                "refs": ref_count,
            }
            print(f"  FAIL {stem_with_ext:<60} -> {url}  (HTTP {status})")

        results[stem_with_ext] = outcome

    # --- summary -------------------------------------------------------
    ok = [n for n, r in results.items() if r["status"] == 200]
    redlinks = [n for n, r in results.items() if r.get("redlink")]
    fail = [
        n
        for n, r in results.items()
        if r["status"] != 200 and not r.get("redlink") and r["status"] != "dry-run"
    ]
    total_bytes = sum(r.get("bytes", 0) for r in results.values())
    print()
    print(f"Downloaded: {len(ok)} pages, {total_bytes:,} bytes total")
    if redlinks:
        print(f"Redlinks:   {len(redlinks)} pages (saved as upstream's "
              f"`page does not exist` placeholder)")
        for n in redlinks:
            print(f"  - {n} (HTTP {results[n]['status']})")
    if fail:
        print(f"Failed:     {len(fail)} pages")
        for n in fail:
            print(f"  - {n} (HTTP {results[n]['status']})")

    if args.report:
        lines = [
            "# Missing nesdev_wiki pages — download report",
            "",
            f"Target: `{target}`",
            f"Unique missing filenames at start: {len(missing)}",
            f"References at start: {sum(missing.values())}",
            f"Downloaded: {len(ok)}",
            f"Failed: {len(fail)}",
            f"Total bytes downloaded: {total_bytes:,}",
            "",
            "## Downloaded",
            "",
        ]
        for n in sorted(ok):
            r = results[n]
            lines.append(f"- `{n}` ({r['refs']} refs) — {r['bytes']:,} B "
                         f"from `{r['url']}`")
        if fail:
            lines += ["", "## Failed", ""]
            for n in sorted(fail):
                r = results[n]
                lines.append(
                    f"- `{n}` ({r['refs']} refs) — HTTP {r['status']} "
                    f"from `{r['url']}`"
                )
        Path(args.report).write_text("\n".join(lines) + "\n", encoding="utf-8")
        print(f"\nReport: {Path(args.report).resolve()}")

    # Redlinks are an EXPECTED outcome for references to pages that
    # don't exist on upstream — the placeholder body still resolves the
    # local-cross-reference correctly. Only treat unrecoverable failures
    # as a non-zero exit.
    return 0 if not fail else 1


if __name__ == "__main__":
    sys.exit(main())
