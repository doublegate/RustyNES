# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Build the documentation handbook (the /docs/ part of the Pages site) with Zensical.

Usage::

    python3 scripts/build_docs_site.py [--site-dir DIR] [--stage-dir DIR] [--no-strict]

The handbook is ``mkdocs.yml`` plus the repository's own ``docs/`` tree, read
by Zensical (T-DOCS-ZENSICAL, v3.8.1; Material for MkDocs before that, which
reaches end of life on 2027-05-05 and names Zensical as its successor).

The sources are written for GitHub first, and two things in them are wrong for
the handbook: relative links that leave ``docs/`` (or point at an excluded
file such as an ADR), and the ``<picture>`` light/dark figure pairs, which
follow the reader's system theme rather than the site's palette toggle. Under
MkDocs two ``hooks:`` fixed them while the pages were read. Zensical runs no
hooks and no third-party plugins, so this script does the same two rewrites on
a STAGED COPY of ``docs/`` and then builds that copy:

1. copy ``docs/`` and ``mkdocs.yml`` into ``--stage-dir`` (the tree in the
   repository is never written);
2. run ``site_repo_links.rewrite`` and then ``site_theme_images.rewrite`` (the
   order the hooks ran in) over every Markdown page of the copy;
3. run ``zensical build --strict`` on the staged config (the only flags
   Zensical's build takes are ``--config-file``, ``--clean`` and ``--strict``;
   the output goes to the config's ``site_dir``, ``site`` beside the staged
   ``mkdocs.yml``);
4. move the result to ``--site-dir``.

The stage keeps its ``.cache/`` between runs (the social cards and the fonts
the privacy plugin downloads), so a second local build is fast; CI starts
clean. Exit status is Zensical's: with ``--strict`` (the default) any warning,
such as a broken link or a missing image, is an error.
"""

from __future__ import annotations

import argparse
import importlib.util
import os
import re
import shutil
import subprocess
import sys
from html.parser import HTMLParser
from pathlib import Path

import pathspec
import yaml

ROOT = Path(__file__).resolve().parents[1]

# Zensical's default exclusions, applied before the configured patterns:
# dotfiles, files inside dot directories, and a top-level templates/.
_DEFAULT_EXCLUDES = [".*", "/templates/"]


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class _ConfigLoader(yaml.SafeLoader):
    """A safe loader that reads ``!!python/name:x`` tags as the string ``x``.

    ``mkdocs.yml`` names the emoji index and generator that way (Zensical's
    documented setup). Nothing here needs them, and constructing them would
    import code, so they stay strings.
    """


def _python_name(loader: yaml.SafeLoader, suffix: str, node: yaml.Node) -> str:
    del loader, node
    return suffix


_ConfigLoader.add_multi_constructor("tag:yaml.org,2002:python/name:", _python_name)


def read_config(path: Path) -> dict:
    with path.open(encoding="utf-8") as f:
        config = yaml.load(f, Loader=_ConfigLoader)  # noqa: S506 - SafeLoader subclass
    if not isinstance(config, dict):
        raise SystemExit(f"{path}: not a mapping")
    return config


def exclusion_check(docs_dir: Path, exclude_docs: str):
    """Return ``excluded(rel)``: None if docs_dir/rel does not exist, else whether
    the build excludes it. ``.gitignore`` semantics, as Zensical documents for
    ``exclude_docs`` (and as MkDocs had)."""
    spec = pathspec.GitIgnoreSpec.from_lines([*_DEFAULT_EXCLUDES, *exclude_docs.splitlines()])

    def excluded(rel: str) -> bool | None:
        if not (docs_dir / rel).is_file():
            return None
        return spec.match_file(rel)

    return excluded


def _overlaps(a: Path, b: Path) -> bool:
    """True when one path is the other or contains it."""
    return a == b or a in b.parents or b in a.parents


def _check_stage(config_path: Path, docs_name: str, stage_dir: Path) -> Path:
    """Validate docs_dir and the stage before anything is removed; return src docs."""
    rel = Path(docs_name)
    if rel.is_absolute() or ".." in rel.parts or rel in (Path(""), Path(".")):
        raise SystemExit(
            f"docs_dir must be a subdirectory of the config's directory: {docs_name!r}"
        )
    # Every comparison on resolved paths: a symlink (macOS's /var ->
    # /private/var temp dirs, a symlinked checkout) must not hide an overlap.
    config_dir = config_path.resolve().parent
    stage_dir = stage_dir.resolve()
    src_docs = (config_dir / rel).resolve()
    if _overlaps(stage_dir, src_docs) or stage_dir in (config_dir, ROOT):
        raise SystemExit(
            f"refusing --stage-dir {stage_dir}: it must not be, hold or sit inside "
            f"{src_docs}, nor be the repository root itself"
        )
    return src_docs


def stage(config_path: Path, stage_dir: Path) -> tuple[Path, int, int]:
    """Copy the config and docs into ``stage_dir`` and rewrite the copy's pages.

    Returns the staged config path, the number of pages and the number changed.
    """
    links = _load("site_repo_links", ROOT / "scripts" / "site_repo_links.py")
    images = _load("site_theme_images", ROOT / "scripts" / "site_theme_images.py")
    config_path = config_path.resolve()
    stage_dir = stage_dir.resolve()
    config = read_config(config_path)
    docs_name = config.get("docs_dir") or "docs"
    if "site_dir" in config:
        raise SystemExit("mkdocs.yml must not set site_dir: this script places the output")
    src_docs = _check_stage(config_path, docs_name, stage_dir)
    excluded = exclusion_check(src_docs, config.get("exclude_docs", "") or "")
    repo_url = config.get("repo_url", "")

    stage_dir.mkdir(parents=True, exist_ok=True)
    staged_docs = stage_dir / docs_name
    for old in (staged_docs, stage_dir / "site"):
        if old.exists():
            shutil.rmtree(old)
    # `node_modules` is the Mermaid renderer's install (docs/images/mermaid-cli/,
    # untracked): hundreds of megabytes of third-party files, none of them a page.
    shutil.copytree(src_docs, staged_docs, ignore=shutil.ignore_patterns("node_modules"))
    staged_config = stage_dir / config_path.name
    shutil.copyfile(config_path, staged_config)

    pages = changed = 0
    for page in sorted(staged_docs.rglob("*.md")):
        if not page.is_file():
            continue
        rel = page.relative_to(staged_docs).as_posix()
        if excluded(rel):
            continue  # not built, so not rewritten
        pages += 1
        text = page.read_text(encoding="utf-8")
        new = images.rewrite(
            links.rewrite(text, rel, repo_url, excluded, docs_name, config_path.parent)
        )
        if new != text:
            page.write_text(new, encoding="utf-8")
            changed += 1
    return staged_config, pages, changed


def _tracked_files_under(path: Path) -> bool:
    """True when git tracks any file at or under ``path`` (inside this repository).

    Fails closed: if git cannot answer (not installed, or refusing the
    repository as "dubious ownership" in a container), the path counts as
    tracked, so nothing inside the repository is removed on a guess.
    """
    path = path.resolve()
    if ROOT not in [path, *path.parents]:
        return False
    try:
        out = subprocess.run(
            ["git", "-C", str(ROOT), "ls-files", "--", str(path.relative_to(ROOT))],
            capture_output=True,
            text=True,
            check=False,
        )
    except FileNotFoundError:
        return True
    if out.returncode != 0:
        return True
    return bool(out.stdout.strip())


def _safe_output(site_dir: Path, stage_dir: Path) -> Path:
    """The output directory is replaced wholesale, so it must be one of its own."""
    site_dir = site_dir.resolve()
    stage_dir = stage_dir.resolve()
    if (
        site_dir == ROOT
        or site_dir in ROOT.parents
        or _overlaps(site_dir, ROOT / "docs")
        or _overlaps(site_dir, ROOT / ".git")
        or _overlaps(site_dir, stage_dir)
        or _tracked_files_under(site_dir)
    ):
        raise SystemExit(
            f"refusing to replace {site_dir}: choose an output directory of its own "
            "(not the repository, docs/, the stage, or anything git tracks)"
        )
    return site_dir


# An element that makes the browser fetch something: a script, an image, a
# frame, a media source, or a stylesheet / preload / icon link.
_ASSET_TAG = re.compile(
    r'<(script|img|link|iframe|source|video|audio|embed)\b[^>]*?(?<![-\w])(?:src|href|srcset)="(?:https?:)?//([^/"]+)[^"]*"[^>]*>',
    re.IGNORECASE,
)
_FETCHING_LINK = re.compile(
    r'\brel="[^"]*\b(?:stylesheet|preload|modulepreload|prefetch|icon|manifest)\b[^"]*"',
    re.IGNORECASE,
)


# Any remote URL naming GLightbox (its script or its stylesheet, on any host).
_REMOTE_GLIGHTBOX = re.compile(r"""(?:https?:)?//[^"'`\s)]*glightbox""", re.IGNORECASE)


class _ClassFinder(HTMLParser):
    def __init__(self, name: str) -> None:
        super().__init__(convert_charrefs=True)
        self.name = name
        self.found = False

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        for key, value in attrs:
            if key == "class" and value and self.name in value.split():
                self.found = True


def _has_class(html: str, name: str) -> bool:
    """True when some element's class attribute holds the token ``name``.

    Parsed as HTML, so any quoting counts, and markup shown as text (a code
    block's escaped ``&lt;a class=...&gt;``, a comment) does not."""
    finder = _ClassFinder(name)
    finder.feed(html)
    finder.close()
    return finder.found


def third_party_assets(site: Path) -> list[str]:
    """Every asset a built page would fetch from another host, as ``page: host``.

    The privacy plugin self-hosts only what `assets_include` names (mkdocs.yml)
    and passes anything else through silently, so the build checks the result:
    no page may load a script, stylesheet, image or frame from another origin,
    and the theme bundle's Mermaid must be the self-hosted copy. An ordinary
    `<a href>` to another site is a link, not an asset, and is not reported.
    """
    found = []
    for page in sorted(site.rglob("*.html")):
        for m in _ASSET_TAG.finditer(page.read_text(encoding="utf-8", errors="replace")):
            if m.group(1).lower() == "link" and not _FETCHING_LINK.search(m.group(0)):
                continue
            found.append(f"{page.relative_to(site).as_posix()}: {m.group(2)}")
    bundles = sorted((site / "assets" / "javascripts").glob("bundle.*.js"))
    if not bundles and any(
        'class="mermaid"' in p.read_text(encoding="utf-8", errors="replace")
        for p in site.rglob("*.html")
    ):
        found.append("assets/javascripts: no theme bundle found to check Mermaid in")
    # The theme bundle also loads GLightbox from unpkg.com at run time, on any
    # page holding a `.glightbox` anchor (Zensical's `glightbox` extension
    # writes them). The handbook's figure viewer is its own
    # (docs/javascripts/figure-zoom.js), so such an anchor means the extension
    # was switched on, and the fetch would not show in any page's HTML.
    lightbox = [
        p.relative_to(site).as_posix()
        for p in sorted(site.rglob("*.html"))
        if _has_class(p.read_text(encoding="utf-8", errors="replace"), "glightbox")
    ]
    for bundle in bundles:
        rel = bundle.relative_to(site).as_posix()
        text = bundle.read_text(encoding="utf-8", errors="replace")
        if "mermaid.min.js" in text and "assets/external/unpkg.com/mermaid" not in text:
            found.append(f"{rel}: Mermaid not self-hosted")
        # Its script and its stylesheet are two URLs, each localized or not.
        if lightbox and _REMOTE_GLIGHTBOX.search(text):
            found.append(f"{rel}: GLightbox not self-hosted (used by {lightbox[0]})")
    if lightbox and not bundles:
        found.append(f"assets/javascripts: no theme bundle found to check GLightbox in ({lightbox[0]})")
    return found


def _zensical(name: str) -> str:
    """The zensical beside this interpreter (a venv run without PATH), else ``name``."""
    if name == "zensical":
        for exe in ("zensical", "zensical.exe"):  # a Windows venv has the .exe
            beside = Path(sys.executable).with_name(exe)
            if beside.is_file():
                return str(beside)
    return name


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--config", type=Path, default=ROOT / "mkdocs.yml")
    ap.add_argument("--site-dir", type=Path, default=ROOT / "site")
    ap.add_argument("--stage-dir", type=Path, default=ROOT / ".cache" / "docs-site")
    ap.add_argument("--no-strict", action="store_true", help="report warnings without failing")
    ap.add_argument("--clean", action="store_true", help="pass --clean (drop the build cache)")
    ap.add_argument("--zensical", default="zensical", help="the zensical executable")
    args = ap.parse_args(argv)

    stage_dir = args.stage_dir.resolve()
    site_dir = _safe_output(args.site_dir, stage_dir)
    staged_config, pages, changed = stage(args.config.resolve(), stage_dir)
    print(f"staged {pages} pages in {stage_dir} ({changed} rewritten)", flush=True)

    cmd = [_zensical(args.zensical), "build", "--config-file", str(staged_config)]
    if not args.no_strict:
        cmd.append("--strict")
    if args.clean:
        cmd.append("--clean")
    env = dict(os.environ, NO_COLOR="1")
    try:
        status = subprocess.run(cmd, cwd=staged_config.parent, env=env, check=False).returncode
    except FileNotFoundError:
        raise SystemExit(
            f"{cmd[0]} not found: install scripts/docs-site-requirements.txt, or pass --zensical"
        ) from None
    if status != 0:
        return status

    built = staged_config.parent / "site"
    if not built.is_dir():
        raise SystemExit(f"zensical reported success but wrote no {built}")
    leaks = third_party_assets(built)
    if leaks:
        print(
            "third-party assets in the built site (add their hosts to the privacy", file=sys.stderr
        )
        print("plugin's assets_include in mkdocs.yml, or remove them):", file=sys.stderr)
        for leak in leaks:
            print(f"  {leak}", file=sys.stderr)
        return 1
    if site_dir.exists():
        shutil.rmtree(site_dir)
    site_dir.parent.mkdir(parents=True, exist_ok=True)
    shutil.move(str(built), site_dir)
    print(f"handbook written to {site_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
