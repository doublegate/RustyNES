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
clean. Both folders get a mark when this script makes them, and a folder that
holds files and has none is refused, never emptied. Exit status is Zensical's: with ``--strict`` (the default) any warning,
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

DEFAULT_STAGE = ROOT / ".cache" / "docs-site"
DEFAULT_SITE = ROOT / "site"
# What this script writes into a folder it made. It empties and replaces only a folder that
# has it: names like docs/, site/ or index.html are in many a folder that is not ours.
STAGE_MARK = ".rustynes-docs-stage"
SITE_MARK = ".rustynes-docs-site"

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


def exclusion_check(docs_dir: Path, exclude_docs: str | list[str]):
    """Return ``excluded(rel)``: None if docs_dir/rel does not exist, else whether
    the build excludes it. ``.gitignore`` semantics, as Zensical documents for
    ``exclude_docs`` (and as MkDocs had). A directory is True when it is excluded
    as a whole and None otherwise: it is no page, so the build judges the link."""
    lines = exclude_docs.splitlines() if isinstance(exclude_docs, str) else exclude_docs
    spec = pathspec.GitIgnoreSpec.from_lines([*_DEFAULT_EXCLUDES, *lines])

    def excluded(rel: str) -> bool | None:
        if (docs_dir / rel).is_dir():
            return spec.match_file(f"{rel}/") or None
        if not (docs_dir / rel).is_file():
            return None
        return spec.match_file(rel)

    return excluded


def _is_ours(folder: Path, mark: str, default: Path) -> bool:
    """Whether what is in ``folder`` may go: nothing is, or this script made it. The two default
    folders are git-ignored for it alone, and those of before v3.8.4 have no mark."""
    return (
        not folder.exists()
        or folder == default
        or (folder / mark).is_file()
        or (folder.is_dir() and not any(folder.iterdir()))
    )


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
    # `stage` removes and overwrites files in it, so nothing of the repository's may be there.
    if (
        stage_dir in ROOT.parents
        or _overlaps(stage_dir, ROOT / ".git")
        or _tracked_files_under(stage_dir)
    ):
        raise SystemExit(f"refusing --stage-dir {stage_dir}: the repository has files there")
    if not _is_ours(stage_dir, STAGE_MARK, DEFAULT_STAGE):
        raise SystemExit(
            f"refusing --stage-dir {stage_dir}: it holds files and is not a stage of this script. "
            "Name a new or an empty folder"
        )
    return src_docs


def _source_docs(config_path: Path) -> Path:
    """The docs directory a config names, resolved."""
    config = read_config(config_path)
    return (config_path.resolve().parent / (config.get("docs_dir") or "docs")).resolve()


def _remove(path: Path) -> None:
    """Remove what is at ``path``: a tree, a file, or a symlink (never its target)."""
    if path.is_symlink() or path.is_file():
        path.unlink()
    elif path.exists():
        shutil.rmtree(path)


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
    (stage_dir / STAGE_MARK).touch()
    staged_docs = stage_dir / docs_name
    staged_config = stage_dir / config_path.name
    # `docs_dir: a/docs` with a link at <stage>/a would lead the removal and the copy elsewhere.
    if not staged_docs.parent.resolve().is_relative_to(stage_dir):
        raise SystemExit(f"refusing --stage-dir {stage_dir}: a link leads {staged_docs} out of it")
    for old in (staged_docs, stage_dir / "site", staged_config):
        _remove(old)
    # `node_modules` is the Mermaid renderer's install (docs/images/mermaid-cli/,
    # untracked): hundreds of megabytes of third-party files, none of them a page.
    shutil.copytree(src_docs, staged_docs, ignore=shutil.ignore_patterns("node_modules"))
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


def _safe_output(site_dir: Path, stage_dir: Path, src_docs: Path = ROOT / "docs") -> Path:
    """The output directory is replaced wholesale, so it must be one of its own."""
    # Before it is resolved: what is removed below would be the link's target, which may be
    # any folder on the machine (v3.8.3). A link further up the path is the caller's own.
    if site_dir.is_symlink():
        raise SystemExit(f"refusing to replace {site_dir}: it is a symlink to {site_dir.resolve()}")
    site_dir = site_dir.resolve()
    if site_dir.exists() and not site_dir.is_dir():
        raise SystemExit(f"refusing to replace {site_dir}: it is not a directory")
    stage_dir = stage_dir.resolve()
    if (
        site_dir == ROOT
        or site_dir in ROOT.parents
        or _overlaps(site_dir, ROOT / "docs")
        or _overlaps(site_dir, src_docs.resolve())
        or _overlaps(site_dir, ROOT / ".git")
        or _overlaps(site_dir, stage_dir)
        or _tracked_files_under(site_dir)
    ):
        raise SystemExit(
            f"refusing to replace {site_dir}: choose an output directory of its own "
            "(not the repository, docs/, the stage, or anything git tracks)"
        )
    if not _is_ours(site_dir, SITE_MARK, DEFAULT_SITE):
        raise SystemExit(
            f"refusing to replace {site_dir}: it holds something, and is no built handbook of this script. "
            "Remove it yourself, or choose another --site-dir"
        )
    return site_dir


# The attributes that make the browser fetch something, by element. An `<a href>` is a link, not
# an asset, and is not here.
_FETCHING_ATTRS = {
    "audio": ("src",),
    "embed": ("src",),
    "iframe": ("src",),
    "image": ("href", "xlink:href"),  # SVG
    "img": ("src", "srcset"),
    "input": ("src",),
    "link": ("href", "imagesrcset"),
    "object": ("data",),
    "script": ("src",),
    "source": ("src", "srcset"),
    "track": ("src",),
    "use": ("href", "xlink:href"),  # SVG
    "video": ("src", "poster"),
}
# The `<link rel>` words that fetch, or that open a connection to the host.
_FETCHING_RELS = frozenset(
    "stylesheet preload modulepreload prefetch icon apple-touch-icon manifest preconnect "
    "dns-prefetch".split()
)
_REMOTE_HOST = re.compile(r"\s*(?:https?:)?//([^/?#\s\"'),]+)", re.IGNORECASE)
# `url(x)` with or without quotes, `@import "x"`, and what only looks like them: a comment, and a
# string that stands anywhere else (`content: "url(...)"` fetches nothing).
# A comment can stand behind the string in `url("x" /* c */)`; before it, `url(/* c */ "x")`, it is
# the start of an unquoted address, which the quote then spoils: a browser fetches nothing.
_CSS_STRING = r"""(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)')"""
# To the FIRST `*/`, whatever follows: with `.*?` a run of comments can be cut in 2^n ways.
_CSS_COMMENT = r"/\*(?:[^*]|\*(?!/))*\*/"
_CSS_GAP = rf"(?:\s|{_CSS_COMMENT})*"
_CSS_URL = re.compile(
    rf"url\(\s*(?:{_CSS_STRING}{_CSS_GAP}|([^\"')\s]+)\s*)\)"
    rf"|@import{_CSS_GAP}{_CSS_STRING}"
    rf"|{_CSS_COMMENT}|{_CSS_STRING.replace('((', '(?:(')}",
    re.IGNORECASE | re.DOTALL,
)


def _remote_host(url: str | None) -> str | None:
    m = _REMOTE_HOST.match(url or "")
    return m.group(1) if m else None


def _srcset_urls(srcset: str) -> list[str]:
    """The URLs of `a.png 1x,https://host/b.png 2x`, as a browser reads it: a URL runs to the next
    white space, so it may hold commas (a data: URL does). One that ends in a comma stands alone;
    after any other, its width or density runs to the next comma."""
    urls, rest = [], srcset
    while rest := rest.lstrip(", \t\n\f\r"):
        url = re.split(r"[ \t\n\f\r]", rest, maxsplit=1)[0]  # HTML's white space alone
        rest = rest[len(url) :]
        if not url.endswith(","):
            rest = rest.partition(",")[2]
        urls.append(url.rstrip(","))
    return urls


def _css_hosts(css: str) -> list[str]:
    """The other hosts a stylesheet fetches from, comments aside."""
    urls = (
        next(filter(None, m.groups()), "") for m in _CSS_URL.finditer(css)
    )
    return [host for url in urls if (host := _remote_host(url))]


class _AssetFinder(HTMLParser):
    """Collects the hosts a page fetches from. Parsed as HTML, so any quoting counts, and markup
    shown as text or commented out does not."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.hosts: list[str] = []
        self.in_style = False

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        values = dict(reversed(attrs))  # of two equal attributes the first counts
        self.in_style = tag == "style"
        self.hosts += _css_hosts(values.get("style") or "")
        rels = set((values.get("rel") or "").lower().split())
        if tag == "link" and not rels & _FETCHING_RELS:
            return
        for name in _FETCHING_ATTRS.get(tag, ()):
            value = values.get(name) or ""
            for url in _srcset_urls(value) if name.endswith("srcset") else [value]:
                if host := _remote_host(url):
                    self.hosts.append(host)

    def handle_endtag(self, tag: str) -> None:
        self.in_style = False

    def handle_data(self, data: str) -> None:
        if self.in_style:
            self.hosts += _css_hosts(data)


# A script loading Mermaid from another host, whatever its file and the script's are called. A
# copy the privacy plugin made is under assets/external/, with or without our own host before it.
_REMOTE_MERMAID = re.compile(
    r"""["'`](?:https?:)?//(?![^"'`\s]*/assets/external/)[^"'`\s]*mermaid[^"'`\s]*\.m?js""",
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


def _files(folder: Path, pattern: str) -> list[Path]:
    """The files under it with such a name; a folder can have one too."""
    return sorted(p for p in folder.rglob(pattern) if p.is_file())


def third_party_assets(site: Path) -> list[str]:
    """Every asset a built page would fetch from another host, as ``page: host``.

    The privacy plugin self-hosts only what `assets_include` names (mkdocs.yml)
    and passes anything else through silently, so the build checks the result:
    no page or stylesheet may load anything from another origin, and a script's
    Mermaid must be the self-hosted copy. An ordinary
    `<a href>` to another site is a link, not an asset, and is not reported.
    """
    found = []
    for page in _files(site, "*.html"):
        finder = _AssetFinder()
        finder.feed(page.read_text(encoding="utf-8", errors="replace"))
        finder.close()
        found += [f"{page.relative_to(site).as_posix()}: {host}" for host in finder.hosts]
    for sheet in _files(site, "*.css"):
        hosts = _css_hosts(sheet.read_text(encoding="utf-8", errors="replace"))
        found += [f"{sheet.relative_to(site).as_posix()}: {host}" for host in hosts]
    scripts = _files(site / "assets" / "javascripts", "*")
    for script in (p for p in scripts if p.suffix in (".js", ".mjs")):
        if _REMOTE_MERMAID.search(script.read_text(encoding="utf-8", errors="replace")):
            found.append(f"{script.relative_to(site).as_posix()}: Mermaid not self-hosted")
    bundles = [p for p in scripts if re.fullmatch(r"bundle\..*\.js", p.name)]
    if not bundles and any(
        'class="mermaid"' in p.read_text(encoding="utf-8", errors="replace")
        for p in _files(site, "*.html")
    ):
        found.append("assets/javascripts: no theme bundle found to check Mermaid in")
    # The theme bundle also loads GLightbox from unpkg.com at run time, on any
    # page holding a `.glightbox` anchor (Zensical's `glightbox` extension
    # writes them). The handbook's figure viewer is its own
    # (docs/javascripts/figure-zoom.js), so such an anchor means the extension
    # was switched on, and the fetch would not show in any page's HTML.
    lightbox = [
        p.relative_to(site).as_posix()
        for p in _files(site, "*.html")
        if _has_class(p.read_text(encoding="utf-8", errors="replace"), "glightbox")
    ]
    for bundle in bundles:
        rel = bundle.relative_to(site).as_posix()
        text = bundle.read_text(encoding="utf-8", errors="replace")
        # Its script and its stylesheet are two URLs, each localized or not.
        if lightbox and _REMOTE_GLIGHTBOX.search(text):
            found.append(f"{rel}: GLightbox not self-hosted (used by {lightbox[0]})")
    if lightbox and not bundles:
        found.append(
            f"assets/javascripts: no theme bundle found to check GLightbox in ({lightbox[0]})"
        )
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
    ap.add_argument("--site-dir", type=Path, default=DEFAULT_SITE)
    ap.add_argument("--stage-dir", type=Path, default=DEFAULT_STAGE)
    ap.add_argument("--no-strict", action="store_true", help="report warnings without failing")
    ap.add_argument("--clean", action="store_true", help="pass --clean (drop the build cache)")
    ap.add_argument("--zensical", default="zensical", help="the zensical executable")
    args = ap.parse_args(argv)

    stage_dir = args.stage_dir.resolve()
    site_dir = _safe_output(args.site_dir, stage_dir, _source_docs(args.config))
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
    # Asked again: the build took a while.
    _safe_output(args.site_dir, stage_dir, _source_docs(args.config))
    if site_dir.exists():
        shutil.rmtree(site_dir)
    site_dir.parent.mkdir(parents=True, exist_ok=True)
    (built / SITE_MARK).touch()
    shutil.move(str(built), site_dir)
    print(f"handbook written to {site_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
