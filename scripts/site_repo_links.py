# SPDX-License-Identifier: GPL-3.0-or-later
"""Handbook build step: point links that leave ``docs/`` at the repository instead.

The documents under ``docs/`` are the project's specs, read in two places: on
GitHub, where a relative link such as ``../to-dos/plans/x.md`` or
``../crates/rustynes-core/src/save_state.rs`` resolves to the file beside the
document, and in the handbook, where anything outside ``docs_dir`` does not
exist. The site generator reports every such link as a warning (13 of them on
2026-09-23 under MkDocs, 82 under Zensical's stricter checks on 2026-12-21),
and on the published site each one would be a dead link.

Rewriting the source would break the GitHub reading, which is the primary one.
So the rewrite happens at build time instead, on the staged copy of ``docs/``
that ``scripts/build_docs_site.py`` builds from: a relative link whose target
resolves OUTSIDE ``docs_dir`` -- or to a docs file the build excludes, such as
an ADR -- becomes ``<repo_url>/blob/main/<path>`` (``tree`` for a directory),
keeping any ``#fragment``.
Links to published pages, links to files that do not exist (in docs/ or, when
the repository root is given, anywhere), absolute URLs, anchors and mail links
are untouched, so the strict build still validates and reports every one of
them. Links shown as code (in a fenced block or an inline code span) are text,
not links, and are left exactly as written.

Until v3.8.1 this was an MkDocs ``hooks:`` entry. Zensical runs no hooks
(T-DOCS-ZENSICAL), so the same rewrite now runs before the build; the logic is
the same except that "is this file excluded" is answered from the
``exclude_docs`` patterns instead of MkDocs' file collection, and that code
and missing targets outside docs/ are now left alone (Antigravity on #814).
"""

from __future__ import annotations

import posixpath
import re
from collections.abc import Callable
from pathlib import Path

# `[text](target)` and `[text](target "title")`, excluding images' leading `!`
# only in the sense that images are rewritten too: an image outside docs/ is
# equally absent from the site. Nested brackets in link text are not supported,
# which matches the corpus.
_LINK = re.compile(r"(\]\()(?P<target>[^)\s]+)(?P<rest>(?:\s+\"[^\"]*\")?\))")
# A fenced code block's opening or closing line (CommonMark: three or more
# backticks or tildes, indented at most three spaces).
_FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
# An inline code span: a run of N backticks, then the next run of exactly N.
_CODE_SPAN = re.compile(r"(?<!`)(`+)(?!`).*?(?<!`)\1(?!`)")

_SKIP_PREFIXES = ("http://", "https://", "mailto:", "#", "/")

# Answers, for a path relative to docs_dir: None when no such file exists (or it
# is a directory the build does not exclude as a whole), True when it exists but
# the build excludes it, False when it is published.
Excluded = Callable[[str], "bool | None"]


def _rewrite(
    target: str,
    page_dir: str,
    repo_url: str,
    excluded: Excluded,
    docs_name: str = "docs",
    repo_root: Path | None = None,
) -> str | None:
    """Return the repository URL for ``target``, or None to leave it alone."""
    if target.startswith(_SKIP_PREFIXES) or "://" in target:
        return None
    path, sep, fragment = target.partition("#")
    if not path:
        return None
    docs_name = posixpath.normpath(docs_name)  # "docs/", "./docs" -> "docs"
    # `page_dir` is relative to docs_dir; resolve against the repository root.
    resolved = posixpath.normpath(posixpath.join(docs_name, page_dir, path))
    if resolved == ".." or resolved.startswith("../"):
        return None  # escapes the repository too; leave it for the build to report
    if resolved == ".":
        return None  # the site root above the handbook (the demo), not a file
    if resolved.startswith(docs_name + "/"):
        # Inside docs/: leave it for the build to validate UNLESS the target is
        # a file the build excludes (`exclude_docs` keeps the ADRs, audit logs
        # and archives out of the handbook), which is as absent from the site as
        # a file outside docs/ -- 16 such links to ADRs on 2026-09-23.
        # A target that does not exist at all is left alone too: rewriting it
        # would turn a broken link the build reports into a dead GitHub URL
        # that nothing reports.
        if not excluded(resolved[len(docs_name) + 1 :]):
            return None
    elif resolved == docs_name:
        return None
    elif repo_root is not None and not (repo_root / resolved).exists():
        return None  # outside docs/ and missing: the same reasoning
    # GitHub shows a file as a blob and a directory as a tree.
    kind = "tree" if repo_root is not None and (repo_root / resolved).is_dir() else "blob"
    return f"{repo_url.rstrip('/')}/{kind}/main/{resolved}{sep}{fragment}"


def rewrite(
    markdown: str,
    src_uri: str,
    repo_url: str,
    excluded: Excluded,
    docs_name: str = "docs",
    repo_root: Path | None = None,
) -> str:
    """Rewrite the out-of-site links of one page, outside code.

    ``src_uri`` is the page's path relative to docs_dir (``libretro/x.md``);
    ``docs_name`` is docs_dir relative to the repository root, and
    ``repo_root`` (when given) lets a missing target outside docs/ be left
    for the build to report.
    """
    if not repo_url:
        return markdown
    page_dir = posixpath.dirname(src_uri)

    def sub(match: re.Match[str]) -> str:
        new = _rewrite(match.group("target"), page_dir, repo_url, excluded, docs_name, repo_root)
        if new is None:
            return match.group(0)
        return f"{match.group(1)}{new}{match.group('rest')}"

    def outside_spans(line: str) -> str:
        out, last = [], 0
        for span in _CODE_SPAN.finditer(line):
            out.append(_LINK.sub(sub, line[last : span.start()]))
            out.append(span.group(0))
            last = span.end()
        out.append(_LINK.sub(sub, line[last:]))
        return "".join(out)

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
        lines[i] = outside_spans(line)
    return "\n".join(lines)
