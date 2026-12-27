# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for the API documentation's theme tooling (scripts/rustdoc_theme.py; T-DOCS-API-THEME).

Standard library only: ``python3 -B scripts/test_rustdoc_theme.py`` (web.yml
runs it before the theme check). The test that runs the real rustdoc is
skipped where no rustdoc is installed.
"""

from __future__ import annotations

import contextlib
import importlib.util
import io
import re
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent

_spec = importlib.util.spec_from_file_location("rustdoc_theme", HERE / "rustdoc_theme.py")
assert _spec is not None and _spec.loader is not None
THEME = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(THEME)

# A cut-down rustdoc stylesheet, minified as rustdoc writes it.
RUSTDOC_CSS = (
    ":root{--font-family:serif;--font-family-code:mono}"
    ":root.sans-serif-fonts{--font-family:sans}" + THEME.REQUIRED_SELECTORS[3] + "{font-family:x}"
    ':root[data-theme="light"],:root:not([data-theme]){--main-background-color:white;--link-color:#000}'
    ':root[data-theme="dark"]{--main-background-color:#333;--link-color:#fff}'
    ".sidebar-crate{display:flex}.sidebar-crate h2 a{display:block}"
    ".sidebar-crate h2 .version{display:block}.sidebar-crate .logo-container{margin:0}"
    "@media (max-width:700px){.sidebar-crate{display:block}}"
)


class Problems(unittest.TestCase):
    def test_a_theme_within_rustdocs_variables_passes(self) -> None:
        theme = (
            "/* --not-a-declaration: x */\n"
            ":root{--font-family:Inter;--rustynes-primary:#4051b5}\n"
            ':root[data-theme="dark"] { --link-color: #5488e8; }\n'
        )
        self.assertEqual(THEME.problems(theme, RUSTDOC_CSS), [])

    def test_a_renamed_variable_is_reported(self) -> None:
        theme = ':root[data-theme="light"]{--link-colour:#4051b5}'
        self.assertEqual(
            THEME.problems(theme, RUSTDOC_CSS),
            ["variable --link-colour is not one rustdoc defines"],
        )

    def test_a_vanished_selector_is_reported(self) -> None:
        dark = ':root[data-theme="dark"]'
        css = RUSTDOC_CSS.replace(dark, ':root[data-theme="night"]')
        self.assertEqual(
            THEME.problems("", css), [f"selector {dark!r} is gone from rustdoc's stylesheet"]
        )

    def test_a_misspelt_target_in_the_theme_is_reported(self) -> None:
        for theme, target in (
            (
                ':root[data-theme="dark"] .sidebar-crate-typo::before{content:""}',
                ".sidebar-crate-typo",
            ),
            ("#crate-search-typo,h1{font-family:x}", "#crate-search-typo"),
            ("rustdoc-topbar-typo{color:red}", "rustdoc-topbar-typo"),
            (".sidebar-crate:has(.logo-holder)::before{display:none}", ".logo-holder"),
        ):
            with self.subTest(target=target):
                self.assertEqual(
                    THEME.problems(theme, RUSTDOC_CSS),
                    [f"{target} (in the theme's selectors) is not in rustdoc's stylesheet"],
                )

    def test_a_misspelt_attribute_value_is_reported(self) -> None:
        theme = ':root[data-theme="dakr"] .sidebar-crate h2 a:hover{color:red}'
        self.assertEqual(
            THEME.problems(theme, RUSTDOC_CSS),
            ["[data-theme=\"dakr\"] (in the theme's selectors) is not in rustdoc's stylesheet"],
        )

    def test_at_rule_conditions_are_not_selectors(self) -> None:
        theme = (
            "@media(max-width:700px){.sidebar-crate{display:block}}"
            "@container sidebar-box (min-width:1px){.sidebar-crate{margin:0}}"
        )
        self.assertEqual(THEME.problems(theme, RUSTDOC_CSS), [])

    def test_a_custom_element_named_like_an_at_rule_is_still_checked(self) -> None:
        self.assertEqual(
            THEME.problems("page-header{color:red}", RUSTDOC_CSS),
            ["page-header (in the theme's selectors) is not in rustdoc's stylesheet"],
        )

    def test_a_target_only_in_a_comment_or_value_does_not_count(self) -> None:
        css = RUSTDOC_CSS + "/* .ghost-class */.sidebar{content:'.ghost-class'}"
        self.assertEqual(
            THEME.problems(".ghost-class{color:red}", css),
            [".ghost-class (in the theme's selectors) is not in rustdoc's stylesheet"],
        )

    def test_the_real_theme_targets(self) -> None:
        # What the shipped theme names, so a new target is a visible change.
        targets = THEME.theme_targets(THEME.THEME.read_text(encoding="utf-8"))
        self.assertIn("#crate-search", targets)
        self.assertIn("rustdoc-topbar", targets)
        self.assertIn(".logo-container", targets)
        self.assertIn(".sans-serif-fonts", targets)
        self.assertNotIn(".png", targets)

    def test_the_two_dark_blocks_are_equal(self) -> None:
        # The no-JavaScript dark block repeats the data-theme="dark" one.
        css = THEME.THEME.read_text(encoding="utf-8")
        dark = re.search(r':root\[data-theme="dark"\] \{(.*?)\}', css, re.S)
        nojs = re.search(
            r"@media \(prefers-color-scheme: dark\) \{\s*:root:not\(\[data-theme\]\) \{(.*?)\}",
            css,
            re.S,
        )
        light = re.search(
            r':root\[data-theme="light"\],:root:not\(\[data-theme\]\) \{(.*?)\}', css, re.S
        )
        self.assertIsNotNone(dark)
        self.assertIsNotNone(nojs)
        self.assertIsNotNone(light)
        decls = lambda body: [line.strip() for line in body.strip().splitlines()]  # noqa: E731
        self.assertEqual(decls(dark.group(1)), decls(nojs.group(1)))
        self.assertGreater(len(decls(dark.group(1))), 40)
        # Every variable the light block sets, the dark block sets too:
        # otherwise a light value would leak into the no-JavaScript dark look.
        names = lambda body: set(re.findall(r"(--[\w-]+)\s*:", body))  # noqa: E731
        self.assertLessEqual(names(light.group(1)), names(dark.group(1)))

    def test_the_real_themes_own_variables(self) -> None:
        # The variables the check exempts (not rustdoc's) are exactly these;
        # the rest are checked against the real rustdoc in
        # test_check_with_the_installed_rustdoc.
        theme = THEME.THEME.read_text(encoding="utf-8")
        own = {v for v in THEME.assigned_variables(theme) if v.startswith(THEME.OWN_PREFIX)}
        self.assertEqual(
            own, {"--rustynes-primary", "--rustynes-primary-dark", "--rustynes-accent"}
        )


class Assemble(unittest.TestCase):
    def test_places_logo_favicon_and_font_import(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            site = Path(t)
            (site / "api").mkdir()
            (site / "api" / "theme.css").write_text("x", encoding="utf-8")
            fonts = site / "docs" / "assets" / "external" / "fonts.googleapis.com"
            fonts.mkdir(parents=True)
            (fonts / "css.0123abcd.css").write_text("@font-face{}", encoding="utf-8")
            self.assertEqual(THEME.assemble(site), 0)
            self.assertEqual(
                (site / "api" / "rustynes-logo.png").read_bytes(), THEME.LOGO.read_bytes()
            )
            self.assertEqual(
                (site / "api" / "rustynes-favicon.png").read_bytes(), THEME.FAVICON.read_bytes()
            )
            self.assertIn(
                '@import url("../docs/assets/external/fonts.googleapis.com/css.0123abcd.css");',
                (site / "api" / "rustynes-fonts.css").read_text(encoding="utf-8"),
            )

    def test_refuses_without_the_themed_rustdoc(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            site = Path(t)
            (site / "api").mkdir()
            with self.assertRaises(SystemExit):
                THEME.assemble(site)  # no theme.css: the rustdoc ran without the flags

    def test_missing_fonts_only_warn(self) -> None:
        # The fonts are cosmetic: no handbook font stylesheet must not hold
        # back the Pages deploy, so the import is left out and the run warns.
        with tempfile.TemporaryDirectory() as t:
            site = Path(t)
            (site / "api").mkdir()
            (site / "api" / "theme.css").write_text("x", encoding="utf-8")
            self.assertEqual(THEME.assemble(site), 0)
            self.assertNotIn(
                "@import", (site / "api" / "rustynes-fonts.css").read_text(encoding="utf-8")
            )
            self.assertTrue((site / "api" / "rustynes-logo.png").is_file())

    def test_several_font_stylesheets_are_named_in_the_warning(self) -> None:
        # A local rebuild can leave an older one beside the new one.
        with tempfile.TemporaryDirectory() as t:
            site = Path(t)
            fonts = site / "docs" / "assets" / "external" / "fonts.googleapis.com"
            fonts.mkdir(parents=True)
            (site / "api").mkdir()
            (site / "api" / "theme.css").write_text("x", encoding="utf-8")
            for name in ("css.0123abcd.css", "css.4567cdef.css"):
                (fonts / name).write_text("@font-face{}", encoding="utf-8")
            with contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(THEME.assemble(site), 0)
            self.assertIn("css.0123abcd.css, ", out.getvalue())
            self.assertIn("css.4567cdef.css", out.getvalue())


class Flags(unittest.TestCase):
    def test_flags_name_both_files(self) -> None:
        self.assertEqual(THEME.flags(), f"--extend-css {THEME.THEME} --html-in-header {THEME.HEAD}")

    def test_a_path_with_a_space_is_refused(self) -> None:
        with mock.patch.object(THEME, "THEME", Path("/a dir/rustynes-theme.css")):
            with self.assertRaises(SystemExit):
                THEME.flags()


@unittest.skipUnless(shutil.which("rustdoc"), "no rustdoc installed")
class Check(unittest.TestCase):
    def test_check_with_the_installed_rustdoc(self) -> None:
        self.assertEqual(THEME.check(), 0)

    def test_a_rustdoc_with_another_layout_is_reported(self) -> None:
        # It ends well and writes its page elsewhere: a finding, not a traceback.
        with tempfile.TemporaryDirectory() as t:
            fake = Path(t) / "rustdoc"
            fake.write_text(
                '#!/bin/sh\n[ "$1" = --version ] && { echo "rustdoc 9.9.9"; exit; }\n'
                'rustdoc "$@" && while [ $# -gt 1 ]; do\n'
                '  [ "$1" = -o ] && mv "$2/theme_check" "$2/elsewhere"; shift\ndone\nexit 0\n',
                encoding="utf-8",
            )
            fake.chmod(0o755)
            with contextlib.redirect_stderr(io.StringIO()) as err:
                self.assertEqual(THEME.check(str(fake)), 1)
            self.assertIn("rustdoc 9.9.9", err.getvalue())
            self.assertIn("theme_check/index.html", err.getvalue())


if __name__ == "__main__":
    unittest.main(verbosity=2)
