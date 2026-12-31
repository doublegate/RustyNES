# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for the handbook build's pre-build step (T-DOCS-ZENSICAL, v3.8.1).

``scripts/build_docs_site.py`` replaced two MkDocs hooks when the site moved to
Zensical, which runs no hooks. These tests pin what the hooks did, so the move
cannot quietly change it: which links point at GitHub, which files count as
excluded, and that the build never writes into the repository's ``docs/``.

Needs ``pathspec`` and ``pyyaml`` (both installed with Zensical): run with
``python3 -B scripts/test_build_docs_site.py`` in the docs-site environment
(web.yml does, before the build).
"""

from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


LINKS = _load("site_repo_links", HERE / "site_repo_links.py")
BUILD = _load("build_docs_site", HERE / "build_docs_site.py")
REPO = "https://github.com/doublegate/RustyNES"
BLOB = f"{REPO}/blob/main"


def _tree(root: Path, files: list[str]) -> None:
    for f in files:
        (root / f).parent.mkdir(parents=True, exist_ok=True)
        (root / f).write_text("# x\n", encoding="utf-8")


class RepoLinks(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.docs = Path(self.tmp.name) / "docs"
        _tree(self.docs, ["a.md", "adr/0001-x.md", "libretro/b.md", "images/fig/HOW-MADE.md"])
        self.excluded = BUILD.exclusion_check(self.docs, "adr/\nimages/**/*.md\n")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def rw(self, md: str, page: str = "a.md") -> str:
        return LINKS.rewrite(md, page, REPO, self.excluded)

    def test_outside_docs_goes_to_github_with_fragment(self) -> None:
        self.assertEqual(
            self.rw("[p](../to-dos/plans/x.md#row)"), f"[p]({BLOB}/to-dos/plans/x.md#row)"
        )

    def test_from_a_subdirectory(self) -> None:
        self.assertEqual(
            self.rw("[c](../../crates/x/src/lib.rs)", "libretro/b.md"),
            f"[c]({BLOB}/crates/x/src/lib.rs)",
        )

    def test_excluded_docs_file_goes_to_github(self) -> None:
        self.assertEqual(self.rw("[adr](adr/0001-x.md)"), f"[adr]({BLOB}/docs/adr/0001-x.md)")
        self.assertEqual(
            self.rw("[n](images/fig/HOW-MADE.md)"), f"[n]({BLOB}/docs/images/fig/HOW-MADE.md)"
        )

    def test_an_excluded_directory_goes_to_github_too(self) -> None:
        root = Path(self.tmp.name)
        (root / "crates").mkdir()

        def rw(md: str) -> str:
            return LINKS.rewrite(md, "a.md", REPO, self.excluded, "docs", root)

        # A directory is a tree on GitHub, inside docs/ and outside it.
        self.assertEqual(rw("[all](adr/)"), f"[all]({REPO}/tree/main/docs/adr)")
        self.assertEqual(rw("[src](../crates/)"), f"[src]({REPO}/tree/main/crates)")
        self.assertEqual(rw("[lib](libretro/)"), "[lib](libretro/)")  # published: for the build
        self.assertEqual(rw("[gone](nowhere/)"), "[gone](nowhere/)")

    def test_published_missing_and_absolute_links_are_left_for_the_build(self) -> None:
        for md in (
            "[b](libretro/b.md)",  # published: the build validates it
            "[gone](no-such.md)",  # missing: the strict build reports it
            "[w](https://example.com/x)",
            "[s](#section)",
            "[m](mailto:x@example.com)",
            "[r](/root.md)",
            "[up](../../../escapes.md)",  # leaves the repository
        ):
            self.assertEqual(self.rw(md), md, md)

    def test_another_docs_dir_name(self) -> None:
        out = LINKS.rewrite("[p](../x.md)", "a.md", REPO, self.excluded, "handbook")
        self.assertEqual(out, f"[p]({BLOB}/x.md)")
        self.assertEqual(
            LINKS.rewrite("[adr](adr/0001-x.md)", "a.md", REPO, self.excluded, "handbook"),
            f"[adr]({BLOB}/handbook/adr/0001-x.md)",
        )

    def test_links_shown_as_code_are_left_alone(self) -> None:
        md = (
            "See `[p](../to-dos/x.md)` and:\n"
            "```markdown\n[p](../to-dos/x.md)\n```\n"
            "but [p](../to-dos/x.md) is a link."
        )
        out = self.rw(md)
        self.assertEqual(out.count(f"{BLOB}/to-dos/x.md"), 1)
        self.assertTrue(out.endswith(f"but [p]({BLOB}/to-dos/x.md) is a link."))
        self.assertIn("`[p](../to-dos/x.md)`", out)
        self.assertIn("```markdown\n[p](../to-dos/x.md)\n```", out)

    def test_missing_target_outside_docs_is_left_for_the_build(self) -> None:
        root = Path(self.tmp.name)
        (root / "crates").mkdir()
        (root / "crates" / "lib.rs").write_text("", encoding="utf-8")
        ok = LINKS.rewrite("[c](../crates/lib.rs)", "a.md", REPO, self.excluded, "docs", root)
        self.assertEqual(ok, f"[c]({BLOB}/crates/lib.rs)")
        for md in ("[g](../crates/gone.rs)", "[api](../api/)", "[demo](../)"):
            self.assertEqual(LINKS.rewrite(md, "a.md", REPO, self.excluded, "docs", root), md)

    def test_docs_dir_spelled_with_a_slash_or_dot(self) -> None:
        for name in ("docs/", "./docs"):
            self.assertEqual(
                LINKS.rewrite("[b](libretro/b.md)", "a.md", REPO, self.excluded, name),
                "[b](libretro/b.md)",
                name,
            )

    def test_no_repo_url_changes_nothing(self) -> None:
        self.assertEqual(LINKS.rewrite("[p](../x.md)", "a.md", "", self.excluded), "[p](../x.md)")


class Exclusion(unittest.TestCase):
    def test_gitignore_semantics_and_defaults(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            docs = Path(t)
            _tree(
                docs,
                [
                    "a.md",
                    ".hidden.md",
                    ".dotdir/a.md",
                    "templates/t.md",
                    "x/templates/t.md",
                    "x/adr/y.md",
                ],
            )
            ex = BUILD.exclusion_check(docs, "adr/\n")
            self.assertIs(ex("a.md"), False)
            self.assertIs(ex(".hidden.md"), True)  # dotfiles, by default
            self.assertIs(ex(".dotdir/a.md"), True)  # and files in dot directories
            self.assertIs(ex("templates/t.md"), True)  # top-level templates/ only
            self.assertIs(ex("x/templates/t.md"), False)
            self.assertIs(ex("x/adr/y.md"), True)  # a bare `dir/` matches at any depth
            self.assertIsNone(ex("missing.md"))
            self.assertIs(ex("x/adr"), True)  # a directory that is excluded as a whole
            self.assertIsNone(ex("x/templates"))  # one that is not has no page to be

    def test_exclude_docs_may_be_a_list(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            _tree(Path(t), ["a.md", "adr/x.md"])
            ex = BUILD.exclusion_check(Path(t), ["adr/", "*.txt"])
            self.assertIs(ex("adr/x.md"), True)
            self.assertIs(ex("a.md"), False)


class Stage(unittest.TestCase):
    def test_rewrites_the_copy_only(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            docs = root / "docs"
            _tree(docs, ["adr/0001.md"])
            _tree(root, ["to-dos/x.md"])  # the link's target, outside docs/
            page = (
                "[p](../to-dos/x.md)\n"
                '<picture><source media="(prefers-color-scheme: dark)" srcset="f-dark.svg">'
                '<img src="f-light.svg" alt="F"></picture>\n'
            )
            (docs / "index.md").write_text(page, encoding="utf-8")
            (root / "mkdocs.yml").write_text(
                f"site_name: t\nrepo_url: {REPO}\nexclude_docs: |\n  adr/\n"
                "markdown_extensions:\n  - pymdownx.emoji:\n"
                "      emoji_index: !!python/name:zensical.extensions.emoji.twemoji\n",
                encoding="utf-8",
            )
            config, pages, changed = BUILD.stage(root / "mkdocs.yml", root / "stage")
            self.assertEqual((pages, changed), (1, 1))  # the ADR is excluded, not counted
            self.assertEqual((docs / "index.md").read_text(encoding="utf-8"), page)
            out = (root / "stage" / "docs" / "index.md").read_text(encoding="utf-8")
            self.assertIn(f"[p]({BLOB}/to-dos/x.md)", out)
            self.assertIn("![F](f-light.svg#only-light)![F](f-dark.svg#only-dark)", out)
            self.assertEqual(config.read_text(), (root / "mkdocs.yml").read_text())

    def test_the_renderers_node_modules_is_not_staged(self) -> None:
        # v3.8.1: `npm ci --prefix docs/images/mermaid-cli` installs the Mermaid
        # renderer under docs/; its demo pages fetch from CDNs and would fail the
        # third-party-asset check, and the copy alone was hundreds of megabytes.
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            docs = root / "docs"
            _tree(docs, ["index.md", "images/mermaid-cli/node_modules/x/demo.md"])
            (docs / "images/mermaid-cli/package.json").write_text("{}\n", encoding="utf-8")
            (root / "mkdocs.yml").write_text("site_name: t\n", encoding="utf-8")
            BUILD.stage(root / "mkdocs.yml", root / "stage")
            staged = root / "stage" / "docs" / "images" / "mermaid-cli"
            self.assertTrue((staged / "package.json").exists())
            self.assertFalse((staged / "node_modules").exists())

    def test_refuses_a_config_that_sets_site_dir(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            (root / "docs").mkdir()
            (root / "mkdocs.yml").write_text("site_name: t\nsite_dir: out\n", encoding="utf-8")
            with self.assertRaises(SystemExit):
                BUILD.stage(root / "mkdocs.yml", root / "stage")

    def test_refuses_a_stage_that_is_or_holds_the_sources(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            _tree(root / "docs", ["index.md"])
            (root / "mkdocs.yml").write_text("site_name: t\n", encoding="utf-8")
            for bad in (root, root / "docs", root / "docs" / "stage"):
                with self.assertRaises(SystemExit, msg=str(bad)):
                    BUILD.stage(root / "mkdocs.yml", bad)
            self.assertTrue((root / "docs" / "index.md").is_file())  # nothing removed

    def test_refuses_a_stage_over_the_repositorys_own_files(self) -> None:
        # `stage()` removes <stage>/docs and <stage>/site and overwrites <stage>/mkdocs.yml.
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            _tree(root / "docs", ["index.md"])
            (root / "mkdocs.yml").write_text("site_name: t\n", encoding="utf-8")
            for bad in (
                BUILD.ROOT / ".git",
                BUILD.ROOT / ".git" / "stage",
                BUILD.ROOT / "scripts",  # git tracks files there
                BUILD.ROOT.parent,
            ):
                with self.assertRaises(SystemExit, msg=str(bad)):
                    BUILD._check_stage(root / "mkdocs.yml", "docs", bad)

    def test_nothing_outside_the_stage_is_removed_or_written(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            _tree(root, ["nested/docs/index.md", "elsewhere/docs", "elsewhere/mkdocs.yml"])
            _tree(root, ["file/docs/index.md", "tree/docs/keep.md"])
            for where, docs in (("elsewhere", "nested/docs"), ("tree", "nested/docs")):
                _tree(root / f"stage-{where}", [BUILD.STAGE_MARK])
                before = {p: p.read_bytes() for p in (root / where).rglob("*") if p.is_file()}
                stage = root / f"stage-{where}"
                (stage / "nested").symlink_to(root / where)  # above what is removed
                (root / "mkdocs.yml").write_text(f"site_name: t\ndocs_dir: {docs}\n")
                with self.assertRaises(SystemExit):
                    BUILD.stage(root / "mkdocs.yml", stage)
                after = {p: p.read_bytes() for p in (root / where).rglob("*") if p.is_file()}
                self.assertEqual(after, before)
            # The config's copy replaces a link of its name and does not write through it.
            stage = root / "stage"
            _tree(stage, [BUILD.STAGE_MARK])
            kept = root / "elsewhere" / "mkdocs.yml"
            (stage / "mkdocs.yml").symlink_to(kept)
            before = kept.read_bytes()
            BUILD.stage(root / "mkdocs.yml", stage)
            self.assertEqual(kept.read_bytes(), before)
            self.assertTrue((stage / "nested" / "docs" / "index.md").is_file())

    def test_a_file_or_link_in_the_stages_way_is_replaced(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            _tree(root, ["docs/index.md", "elsewhere/keep.md", "stage/site"])
            _tree(root / "stage", [BUILD.STAGE_MARK])
            (root / "stage" / "docs").symlink_to(root / "elsewhere")
            (root / "mkdocs.yml").write_text("site_name: t\n", encoding="utf-8")
            BUILD.stage(root / "mkdocs.yml", root / "stage")
            self.assertTrue((root / "stage" / "docs" / "index.md").is_file())
            self.assertFalse((root / "stage" / "site").exists())
            self.assertTrue((root / "elsewhere" / "keep.md").is_file())  # the link's target

    def test_a_strangers_project_survives_as_the_stage(self) -> None:
        # Before v3.8.4 its docs/ and site/ were removed and its mkdocs.yml overwritten.
        with tempfile.TemporaryDirectory() as t:
            root = Path(t).resolve()
            _tree(root, ["docs/index.md", "theirs/docs/keep.md", "theirs/site/keep.html"])
            _tree(root, ["theirs/mkdocs.yml", "one-file/keep.md"])
            (root / "link").symlink_to(root / "theirs")
            (root / "mkdocs.yml").write_text("site_name: t\n", encoding="utf-8")
            before = {p: p.read_bytes() for p in root.rglob("*") if p.is_file()}
            for name in ("theirs", "link", "one-file"):
                with self.assertRaisesRegex(SystemExit, "not a stage of this script", msg=name):
                    BUILD.stage(root / "mkdocs.yml", root / name)
            self.assertEqual({p: p.read_bytes() for p in root.rglob("*") if p.is_file()}, before)
            # Its own, new or empty or used before, it takes.
            (root / "empty").mkdir()
            for name in ("new", "new", "empty"):
                BUILD.stage(root / "mkdocs.yml", root / name)
                self.assertTrue((root / name / "docs" / "index.md").is_file())

    def test_refuses_docs_dir_dot(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            (root / "mkdocs.yml").write_text("site_name: t\ndocs_dir: .\n", encoding="utf-8")
            with self.assertRaises(SystemExit):
                BUILD.stage(root / "mkdocs.yml", root / "stage")

    def test_refuses_to_replace_the_repository_docs_stage_or_tracked_files(self) -> None:
        stage = BUILD.ROOT / ".cache" / "docs-site"
        for bad in (
            BUILD.ROOT,
            BUILD.ROOT / "docs",
            BUILD.ROOT / "docs" / "x",
            BUILD.ROOT.parent,
            stage,
            stage / "site",
            BUILD.ROOT / ".cache",
            BUILD.ROOT / "scripts",  # git tracks files there
            BUILD.ROOT / ".git",  # git lists nothing there, but it is the repository
        ):
            with self.assertRaises(SystemExit, msg=str(bad)):
                BUILD._safe_output(bad, stage)
        self.assertEqual(
            BUILD._safe_output(BUILD.ROOT / "site", stage), (BUILD.ROOT / "site").resolve()
        )

    def built(self, root: Path, site: Path) -> int:
        """A build that succeeds, with a stand-in for zensical, into `site`."""
        _tree(root, ["docs/index.md"])
        (root / "mkdocs.yml").write_text("site_name: t\n", encoding="utf-8")
        stand_in = root / "zensical"
        stand_in.write_text(
            "#!/bin/sh\nmkdir -p site/assets/javascripts\n"
            "for f in index.html 404.html assets/javascripts/bundle.0.js; do echo new > site/$f; done\n",
            encoding="utf-8",
        )
        stand_in.chmod(0o755)
        return BUILD.main(
            ["--config", str(root / "mkdocs.yml"), "--stage-dir", str(root / "stage"),
             "--site-dir", str(site), "--zensical", str(stand_in)]
        )  # fmt: skip

    def test_a_link_as_the_output_does_not_lose_its_target(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t).resolve()
            _tree(root, ["elsewhere/keep.md"])
            (root / "out").symlink_to(root / "elsewhere")
            with self.assertRaisesRegex(SystemExit, "symlink"):
                self.built(root, root / "out")
            self.assertTrue((root / "elsewhere" / "keep.md").is_file())

    @unittest.skipIf(sys.platform == "win32", "the stub is a shell script")
    def test_replaces_a_handbook_and_nothing_else(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t).resolve()
            _tree(root, ["mine/keep.md"])
            with self.assertRaisesRegex(SystemExit, "no built handbook"):
                self.built(root, root / "mine")
            self.assertTrue((root / "mine" / "keep.md").is_file())
            (root / "empty").mkdir()
            for site in ("new", "new", "empty"):  # the second one replaces the first
                self.assertEqual(self.built(root, root / site), 0, site)
                self.assertTrue((root / site / "index.html").is_file())
            # Any generated site has files of these names; it is not one of ours for that.
            theirs = [f"theirs/{name}" for name in ("index.html", "404.html", "assets/javascripts/a.js")]
            _tree(root, theirs)
            with self.assertRaisesRegex(SystemExit, "no built handbook"):
                self.built(root, root / "theirs")
            self.assertEqual([f for f in theirs if (root / f).read_text() != "# x\n"], [])

    def test_refuses_an_output_over_the_configs_own_docs_or_a_file(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t).resolve()
            _tree(root, ["handbook/index.md", "a-file"])
            (root / "mkdocs.yml").write_text("site_name: t\ndocs_dir: handbook\n", encoding="utf-8")
            for bad in ("handbook", "handbook/out", ".", "a-file"):
                with self.assertRaises(SystemExit, msg=bad):
                    BUILD.main(
                        ["--config", str(root / "mkdocs.yml"), "--stage-dir", str(root / "stage"),
                         "--site-dir", str(root / bad), "--zensical", str(root / "none")]
                    )  # fmt: skip
                self.assertFalse((root / "stage").exists(), bad)  # refused before anything ran
            self.assertTrue((root / "handbook" / "index.md").is_file())


class ThirdPartyAssets(unittest.TestCase):
    def hosts(self, files: dict[str, str]) -> list[str]:
        with tempfile.TemporaryDirectory() as t:
            site = Path(t)
            for name, text in files.items():
                (site / name).parent.mkdir(parents=True, exist_ok=True)
                (site / name).write_text(text, encoding="utf-8")
            return BUILD.third_party_assets(site)

    def test_a_folder_named_like_a_script_is_none(self) -> None:
        for name in ("assets/javascripts/a.js", "assets/javascripts/bundle.1.js", "a.css", "a.html"):
            self.assertEqual(self.hosts({f"{name}/x.txt": "", "p.html": ""}), [], name)

    def test_a_srcset_is_read_as_a_browser_reads_it(self):
        for srcset, urls in (
            ("a.png", ["a.png"]),
            ("a.png, b.png", ["a.png", "b.png"]),
            ("a.png 1x,b.png 2x", ["a.png", "b.png"]),
            ("a,b.png 1x,c 2x", ["a,b.png", "c"]),
            ("a.png,,\n b.png 2x ,c", ["a.png", "b.png", "c"]),
            ("data:x,y;AA==, z 2x", ["data:x,y;AA==", "z"]),
            (" ,, ", []),
            ("\u00a0", ["\u00a0"]),  # no white space in HTML
            ("a.png\u20031x, b.png", ["a.png\u20031x", "b.png"]),
        ):
            self.assertEqual(BUILD._srcset_urls(srcset), urls, srcset)

    def test_every_way_a_page_can_fetch(self) -> None:
        for html in (
            "<img src='https://x.example/a.png'>",
            "<img src=https://x.example/a.png>",
            '<img src="https://x.example/a.png" src="a.png">',  # the first one counts
            '<img src="a.png" srcset="a.png 1x, https://x.example/2.png 2x">',
            '<source srcset="//x.example/2.png">',
            '<img srcset="a.png 1x,https://x.example/2.png 2x">',
            '<img srcset="data:image/png;base64,AA//BB== 1x, https://x.example/2.png 2x">',
            '<video poster="https://x.example/p.jpg"></video>',
            '<object data="https://x.example/o.svg"></object>',
            '<svg><image href="https://x.example/i.png"/></svg>',
            '<svg><use xlink:href="https://x.example/i.svg#a"/></svg>',
            '<link rel="preconnect" href="https://x.example">',
            '<link rel="preload" as="image" href="a.png"'
            ' imagesrcset="a.png 1x, https://x.example/2.png 2x">',
            "<link rel=dns-prefetch href=//x.example>",
            '<p style="background: url(https://x.example/b.png)">',
            "<style>@import 'https://x.example/c.css';</style>",
        ):
            self.assertEqual(self.hosts({"p.html": html}), ["p.html: x.example"], html)

    def test_what_only_looks_like_a_fetch(self) -> None:
        for html in (
            '<a href="https://x.example/a.png">a</a>',
            '<link rel="alternate" href="https://x.example/feed">',
            '<link rel="preload" as="image" imagesrcset="a.png 1x, b.png 2x">',
            '<svg xmlns="http://www.w3.org/2000/svg"><use href="#a"/></svg>',
            "<code>&lt;img src=&quot;https://x.example/a.png&quot;&gt;</code>",
            '<!-- <img src="https://x.example/a.png"> -->',
            '<img src="a.png" src="https://x.example/a.png">',
            '<img srcset="a.png,https://x.example/2.png">',  # to a browser one name, of our own
            '<img srcset="data:image/png;base64,AA//x.example/BB== 1x, b.png 2x">',
            '<img src="data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22">',
        ):
            self.assertEqual(self.hosts({"p.html": html}), [], html)

    def test_stylesheets_are_read(self) -> None:
        css = "assets/stylesheets/a.css"
        for text in (
            '@import "https://x.example/f.css";',
            "@import url(//x.example/f.css);",
            '@import/* the font */"https://x.example/f.css";',
            '@import /**/ /* a */ /* b */ "https://x.example/f.css";',
            'a{background:url( "https://x.example/f.png" /* c */ )}',
            "a{background:url(https://x.example/f.png )}",
            "a{background:url(data:,/*)} b{background:url(https://x.example/b.png)} /* */",
            "a::before{content:'/*'} b{background:url(https://x.example/b.png)} /* */",
            "@font-face{src:url( 'https://x.example/f.woff2' )}",
        ):
            self.assertEqual(self.hosts({css: text}), [f"{css}: x.example"], text)
        for text in (
            "/* from https://x.example/ */ a{color:red}",
            "/* url(https://x.example/a.png) */",
            'a::before{content:"/* url(https://x.example/x.png) */"}',
            "a::before{content:'@import \"https://x.example/f.css\"'}",
            # As a browser reads it: an unquoted address with a quote in it, which is none.
            'a{background:url(/* c */ "https://x.example/f.png")}',
            # 2^40 ways to cut the comments would never end.
            "@import" + "/**/" * 40 + "url(local.css);",
            "a{background:url(../x.png)}",
            "a{background:url('data:image/svg+xml,%3Csvg xmlns=\"http://www.w3.org/2000/svg\"/%3E')}",
        ):
            self.assertEqual(self.hosts({css: text}), [], text)

    def test_mermaid_in_any_script_under_any_name(self) -> None:
        for name in ("bundle.1.min.js", "chunks/2.js"):
            for url in ("mermaid@12/dist/mermaid.min.js", "mermaid@13/dist/mermaid.esm.min.mjs"):
                js = f"assets/javascripts/{name}"
                self.assertEqual(
                    self.hosts({js: f'load("https://unpkg.com/{url}")'}),
                    [f"{js}: Mermaid not self-hosted"],
                )
                local = f'load("https://doublegate.github.io/x/assets/external/unpkg.com/{url}")'
                self.assertEqual(self.hosts({js: local}), [])

    def test_reports_fetched_assets_not_links(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            site = Path(t)
            (site / "assets" / "javascripts").mkdir(parents=True)
            (site / "index.html").write_text(
                '<a href="https://example.com/">a link</a>'
                '<link rel="canonical" href="https://example.com/x">'
                '<img src="assets/x.png">'
                '<div data-src="https://example.com/lazy.png"></div>',
                encoding="utf-8",
            )
            self.assertEqual(BUILD.third_party_assets(site), [])
            (site / "p.html").write_text(
                '<script src="https://cdn.example.com/x.js"></script>'
                '<link rel="stylesheet" href="//fonts.example.com/css">',
                encoding="utf-8",
            )
            (site / "assets" / "javascripts" / "bundle.1.min.js").write_text(
                'load("https://unpkg.com/mermaid@12/dist/mermaid.min.js")', encoding="utf-8"
            )
            self.assertEqual(
                BUILD.third_party_assets(site),
                [
                    "p.html: cdn.example.com",
                    "p.html: fonts.example.com",
                    "assets/javascripts/bundle.1.min.js: Mermaid not self-hosted",
                ],
            )

    def test_glightbox_counts_only_where_a_page_uses_it(self) -> None:
        # The theme bundle names unpkg's GLightbox whether or not any page uses
        # it; the run-time fetch happens only on a page with a .glightbox
        # anchor, so only then is it a third-party asset.
        with tempfile.TemporaryDirectory() as t:
            site = Path(t)
            (site / "assets" / "javascripts").mkdir(parents=True)
            bundle = site / "assets" / "javascripts" / "bundle.1.min.js"
            bundle.write_text(
                'pt("https://unpkg.com/glightbox@3/dist/js/glightbox.min.js")', encoding="utf-8"
            )
            (site / "index.html").write_text(
                '<img src="images/x.svg" data-rn-zoom>', encoding="utf-8"
            )
            self.assertEqual(BUILD.third_party_assets(site), [])
            (site / "fig.html").write_text(
                '<a class="glightbox" href="images/x.svg"><img src="images/x.svg"></a>',
                encoding="utf-8",
            )
            self.assertEqual(
                BUILD.third_party_assets(site),
                [
                    "assets/javascripts/bundle.1.min.js: GLightbox not self-hosted"
                    " (used by fig.html)"
                ],
            )
            # The script localized, the stylesheet still remote: still a leak.
            bundle.write_text(
                'pt("assets/external/unpkg.com/glightbox@3/dist/js/glightbox.min.js");'
                'ta("https://unpkg.com/glightbox@3/dist/css/glightbox.min.css")',
                encoding="utf-8",
            )
            self.assertEqual(len(BUILD.third_party_assets(site)), 1)
            bundle.write_text(
                'pt("assets/external/unpkg.com/glightbox@3/dist/js/glightbox.min.js");'
                'ta("assets/external/unpkg.com/glightbox@3/dist/css/glightbox.min.css")',
                encoding="utf-8",
            )
            self.assertEqual(BUILD.third_party_assets(site), [])
            # No bundle at all, with a page using it: reported, not passed.
            bundle.unlink()
            self.assertEqual(
                BUILD.third_party_assets(site),
                ["assets/javascripts: no theme bundle found to check GLightbox in (fig.html)"],
            )

    def test_glightbox_class_is_matched_as_a_token(self) -> None:
        self.assertTrue(BUILD._has_class("<a class='glightbox' href=x>", "glightbox"))
        self.assertTrue(BUILD._has_class('<a class="x glightbox y">', "glightbox"))
        self.assertTrue(BUILD._has_class("<a class=glightbox>", "glightbox"))
        self.assertFalse(BUILD._has_class('<p class="glightbox-caption">', "glightbox"))
        self.assertFalse(BUILD._has_class('<p data-class="glightbox">', "glightbox"))
        # Markup shown as text, as a code block renders it, is not markup.
        self.assertFalse(
            BUILD._has_class("<code>&lt;a class=&quot;glightbox&quot;&gt;</code>", "glightbox")
        )
        self.assertFalse(BUILD._has_class('<!-- <a class="glightbox"> -->', "glightbox"))


class Main(unittest.TestCase):
    @unittest.skipIf(sys.platform == "win32", "the stub is a shell script")
    def test_builds_with_a_stub_zensical(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            _tree(root / "docs", ["index.md"])
            (root / "mkdocs.yml").write_text("site_name: t\n", encoding="utf-8")
            stub = root / "zensical-stub"
            # Writes site/index.html beside the staged config, as zensical does.
            stub.write_text(
                "#!/bin/sh\nmkdir -p site && echo ok > site/index.html\n", encoding="utf-8"
            )
            stub.chmod(0o755)
            out = root / "out"
            status = BUILD.main(
                [
                    "--config",
                    str(root / "mkdocs.yml"),
                    "--stage-dir",
                    str(root / "stage"),
                    "--site-dir",
                    str(out),
                    "--zensical",
                    str(stub),
                ]
            )
            self.assertEqual(status, 0)
            self.assertEqual((out / "index.html").read_text().strip(), "ok")

    def test_a_missing_zensical_is_reported(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            _tree(root / "docs", ["index.md"])
            (root / "mkdocs.yml").write_text("site_name: t\n", encoding="utf-8")
            with self.assertRaises(SystemExit):
                BUILD.main(
                    [
                        "--config",
                        str(root / "mkdocs.yml"),
                        "--stage-dir",
                        str(root / "stage"),
                        "--site-dir",
                        str(root / "out"),
                        "--zensical",
                        str(root / "no-such-zensical"),
                    ]
                )


if __name__ == "__main__":
    unittest.main(verbosity=2)
