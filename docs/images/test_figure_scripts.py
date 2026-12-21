# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for the figure toolchain's guard rails (v3.8.1, T-FIG-SCRIPT-ROBUSTNESS).

Standard library only, no network, no matplotlib: run with
``python3 -I docs/images/test_figure_scripts.py`` (CI does, in the `ci` job).
Each test pins one review finding from #800 that the scripts used to get wrong:

- ``palette._shade700`` looped for ever when no shade cleared its checks;
- ``palette.write_dark`` overwrote the light SVG when the name had no ``-light``;
- ``palette.save_light_dark`` wrote into the working directory, not beside the
  script that drew the figure;
- ``check_title_case.py --csv`` with no file name raised ``IndexError``;
- the fonts were looked for only in Arch's ``/usr/share/fonts/TTF``;
- the MkDocs hook rewrote a ``<picture>`` shown as code, and did not escape
  the alt text.
"""

from __future__ import annotations

import importlib.util
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


P = _load("palette", HERE / "palette.py")
HOOK = _load("mkdocs_theme_images", ROOT / "scripts" / "mkdocs_theme_images.py")

PICTURE = (
    '<picture><source media="(prefers-color-scheme: dark)" srcset="x-dark.svg">'
    '<img src="x-light.svg" alt="{alt}"></picture>'
)


class Shade700(unittest.TestCase):
    def test_a_palette_base_gets_a_shade(self) -> None:
        self.assertEqual(P._shade700(P.BASE["red"]), P.RAMP["red"][700])

    def test_no_shade_raises_instead_of_looping(self) -> None:
        # Every contrast check fails: the search must end at black and raise.
        with mock.patch.object(P, "contrast", return_value=0.0):
            with self.assertRaises(ValueError):
                P._shade700("#808080")


class WriteDark(unittest.TestCase):
    def test_writes_the_dark_twin(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            light = Path(d) / "fig-light.svg"
            light.write_text(f'<svg><rect fill="{P.PAPER}"/></svg>', encoding="utf-8")
            unknown = P.write_dark(light)
            self.assertEqual(unknown, set())
            dark = (Path(d) / "fig-dark.svg").read_text(encoding="utf-8")
            self.assertIn(P.DARK_PAPER, dark)
            self.assertIn(P.PAPER, light.read_text(encoding="utf-8"))

    def test_refuses_a_name_without_light(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            light = Path(d) / "fig.svg"
            light.write_text(f'<svg><rect fill="{P.PAPER}"/></svg>', encoding="utf-8")
            with self.assertRaises(ValueError):
                P.write_dark(light)
            self.assertIn(P.PAPER, light.read_text(encoding="utf-8"))

    def test_refuses_dark_path_equal_to_light(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            light = Path(d) / "fig-light.svg"
            light.write_text("<svg/>", encoding="utf-8")
            with self.assertRaises(ValueError):
                P.write_dark(light, light)


class SaveLightDark(unittest.TestCase):
    def test_refuses_a_relative_stem(self) -> None:
        # Refused before matplotlib is touched, so no figure is needed.
        with self.assertRaises(ValueError):
            P.save_light_dark(None, "relative-stem")


class DarkGround(unittest.TestCase):
    def test_the_dark_ground_is_the_maintainers(self) -> None:
        self.assertEqual(P.DARK_PAPER, "#262C36")
        self.assertEqual(P.DARK_MAP[P.PAPER.upper()], "#262C36")


class TitleCaseCsv(unittest.TestCase):
    def test_csv_without_a_file_name_exits_2(self) -> None:
        tc = _load("check_title_case", HERE / "check_title_case.py")
        for argv in (["--csv"], ["--csv", "--other"]):
            with self.assertRaises(SystemExit) as cm:
                tc.csv_arg(argv)
            self.assertEqual(cm.exception.code, 2)
        self.assertEqual(tc.csv_arg(["--csv", "out.csv"]), "out.csv")
        self.assertIsNone(tc.csv_arg([]))


class FontFile(unittest.TestCase):
    def test_env_folder_wins(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "Probe.ttf").write_bytes(b"")
            with mock.patch.dict(os.environ, {"RUSTYNES_FONT_DIR": d}):
                self.assertEqual(P.font_file("Probe.ttf"), str(Path(d) / "Probe.ttf"))

    def test_missing_font_names_where_it_looked(self) -> None:
        with mock.patch.dict(os.environ, {"RUSTYNES_FONT_DIR": "/nonexistent-font-dir"}):
            with self.assertRaises(FileNotFoundError) as cm:
                P.font_file("No-Such-Font-v381.ttf")
        self.assertIn("/nonexistent-font-dir", str(cm.exception))


class MkdocsHook(unittest.TestCase):
    def test_rewrites_a_picture_in_prose(self) -> None:
        out = HOOK.on_page_markdown(PICTURE.format(alt="A chart"))
        self.assertEqual(out, "![A chart](x-light.svg#only-light)![A chart](x-dark.svg#only-dark)")

    def test_leaves_an_inline_code_span_alone(self) -> None:
        md = "Embed it as `" + PICTURE.format(alt="a") + "`, on one line."
        self.assertEqual(HOOK.on_page_markdown(md), md)

    def test_leaves_a_fenced_block_alone(self) -> None:
        for fence in ("```", "~~~~"):
            md = f"{fence}html\n{PICTURE.format(alt='a')}\n{fence}\n"
            self.assertEqual(HOOK.on_page_markdown(md), md)

    def test_rewrites_after_a_closed_fence(self) -> None:
        md = "```\ncode\n```\n" + PICTURE.format(alt="b")
        self.assertTrue(HOOK.on_page_markdown(md).endswith("(x-dark.svg#only-dark)"))

    def test_escapes_the_alt_text(self) -> None:
        out = HOOK.on_page_markdown(PICTURE.format(alt="a ] b [ c \\ d &lt;script&gt;"))
        self.assertIn("![a \\] b \\[ c \\\\ d &lt;script&gt;](x-light.svg#only-light)", out)
        self.assertNotIn("<script>", out)


if __name__ == "__main__":
    sys.dont_write_bytecode = True
    unittest.main(verbosity=2)
