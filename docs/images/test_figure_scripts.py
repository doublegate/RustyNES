# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for the figure toolchain's guard rails (v3.8.1, T-FIG-SCRIPT-ROBUSTNESS).

Standard library only, no network, no matplotlib: run with
``python3 -IB docs/images/test_figure_scripts.py`` (CI does, in the `ci` job).
Each test pins one review finding from #800 that the scripts used to get wrong:

- ``palette._shade700`` looped for ever when no shade cleared its checks;
- ``palette.write_dark`` overwrote the light SVG when the name had no ``-light``;
- ``palette.save_light_dark`` wrote into the working directory, not beside the
  script that drew the figure;
- ``check_title_case.py --csv`` with no file name raised ``IndexError``;
- the fonts were looked for only in Arch's ``/usr/share/fonts/TTF``;
- the handbook's picture rewrite (an MkDocs hook until T-DOCS-ZENSICAL, now
  ``scripts/site_theme_images.py``, run by ``scripts/build_docs_site.py``)
  rewrote a ``<picture>`` shown as code, and did not escape the alt text.
"""

from __future__ import annotations

import importlib.util
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True  # before the loads below: no __pycache__ in the tree
HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


P = _load("palette", HERE / "palette.py")
PICTURES = _load("site_theme_images", ROOT / "scripts" / "site_theme_images.py")
DARK_SVG = _load("dark_svg", HERE / "dark_svg.py")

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

    def test_replaces_only_the_last_light(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            light = Path(d) / "a-lightning-light.svg"
            light.write_text("<svg/>", encoding="utf-8")
            P.write_dark(light)
            self.assertTrue((Path(d) / "a-lightning-dark.svg").exists())

    def test_refuses_light_inside_a_word(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            light = Path(d) / "foo-lightning.svg"
            light.write_text("<svg/>", encoding="utf-8")
            with self.assertRaises(ValueError):
                P.write_dark(light)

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


class SaveRefusesOffPalette(unittest.TestCase):
    def test_no_dark_twin_is_left_behind(self) -> None:
        class Fig:  # stands in for a matplotlib figure: savefig writes an SVG
            def savefig(self, path, **_kw) -> None:  # noqa: ANN001
                Path(path).write_text('<svg><rect fill="#123456"/></svg>', encoding="utf-8")

        with tempfile.TemporaryDirectory() as d:
            with self.assertRaises(SystemExit):
                P.save_light_dark(Fig(), Path(d) / "fig")
            self.assertFalse((Path(d) / "fig-dark.svg").exists())


class DarkGround(unittest.TestCase):
    def test_the_dark_ground_is_the_maintainers(self) -> None:
        self.assertEqual(P.DARK_PAPER, "#262C36")
        self.assertEqual(P.DARK_MAP[P.PAPER.upper()], "#262C36")

    def test_white_text_keeps_its_contrast_on_a_dark_500(self) -> None:
        # #810's review: lightening the 500s for #262C36 took WHITE text on
        # them under 4.5:1. Every hue that carries WHITE on its 500 keeps it.
        for name in P.BASE:
            d500 = P.DARK_RAMP[name][500]
            self.assertGreaterEqual(P.contrast(d500, P.DARK_PAPER), 3.0, name)
            if P.ON_500[name] == P.WHITE:
                self.assertGreaterEqual(P.contrast(P.WHITE, d500), 4.5, name)

    def test_a_700_badge_keeps_its_fill_in_the_dark_twin(self) -> None:
        gray700 = P.RAMP["gray"][700]
        light = (
            f'<svg><circle r="8" fill="{gray700}"/><text fill="{gray700}">a 700 text</text></svg>'
        )
        out, unknown = DARK_SVG.convert(light)
        self.assertEqual(unknown, set())
        self.assertIn(f'<circle r="8" fill="{gray700.upper()}"/>', out)
        # A 700 arrowhead path is a line, not a badge: it turns light.
        arrow, _ = DARK_SVG.convert(f'<svg><path d="M0 0" fill="{gray700}"/></svg>')
        self.assertIn(f'fill="{P.DARK_RAMP["gray"][700]}"', arrow)
        self.assertIn(f'<text fill="{P.DARK_RAMP["gray"][700]}">', out)


class TitleCaseCsv(unittest.TestCase):
    def test_csv_without_a_file_name_exits_2(self) -> None:
        tc = _load("check_title_case", HERE / "check_title_case.py")
        for argv in (["--csv"], ["--csv", "--other"], ["--csv", ""]):
            with self.assertRaises(SystemExit) as cm, mock.patch("sys.stderr"):
                tc.csv_arg(argv)
            self.assertEqual(cm.exception.code, 2)
        self.assertEqual(tc.csv_arg(["--csv", "out.csv"]), "out.csv")
        self.assertIsNone(tc.csv_arg([]))


class FontFile(unittest.TestCase):
    def setUp(self) -> None:
        P._fc_files.cache_clear()

    def tearDown(self) -> None:
        P._fc_files.cache_clear()

    def test_fontconfig_is_asked_once(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            font = Path(d) / "Probe.ttf"
            font.write_bytes(b"")
            fake = mock.Mock(stdout=f"{font}\n/elsewhere/Other.ttf\n", returncode=0)
            env = {k: v for k, v in os.environ.items() if k != "RUSTYNES_FONT_DIR"}
            with (
                mock.patch.dict(os.environ, env, clear=True),
                mock.patch("shutil.which", return_value="/usr/bin/fc-list"),
                mock.patch("subprocess.run", return_value=fake) as run,
            ):
                self.assertEqual(P.font_file("Probe.ttf"), str(font))
                self.assertEqual(P.font_file("Probe.ttf"), str(font))
            self.assertEqual(run.call_count, 1)

    def test_falls_back_to_the_known_folders(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "Probe.ttf").write_bytes(b"")
            env = {k: v for k, v in os.environ.items() if k != "RUSTYNES_FONT_DIR"}
            with (
                mock.patch.dict(os.environ, env, clear=True),
                mock.patch("shutil.which", return_value=None),
                mock.patch.object(P, "FONT_DIRS", ("/nonexistent-v381", d)),
            ):
                self.assertEqual(P.font_file("Probe.ttf"), str(Path(d) / "Probe.ttf"))

    def test_env_folder_wins(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "Probe.ttf").write_bytes(b"")
            with mock.patch.dict(os.environ, {"RUSTYNES_FONT_DIR": d}):
                self.assertEqual(P.font_file("Probe.ttf"), str(Path(d) / "Probe.ttf"))

    def test_missing_font_names_where_it_looked(self) -> None:
        with (
            mock.patch.dict(os.environ, {"RUSTYNES_FONT_DIR": "/nonexistent-font-dir"}),
            mock.patch("shutil.which", return_value=None),
        ):
            with self.assertRaises(FileNotFoundError) as cm:
                P.font_file("No-Such-Font-v381.ttf")
        self.assertIn("/nonexistent-font-dir", str(cm.exception))


class PictureRewrite(unittest.TestCase):
    def test_rewrites_a_picture_in_prose(self) -> None:
        out = PICTURES.rewrite(PICTURE.format(alt="A chart"))
        self.assertEqual(out, "![A chart](x-light.svg#only-light)![A chart](x-dark.svg#only-dark)")

    def test_leaves_an_inline_code_span_alone(self) -> None:
        md = "Embed it as `" + PICTURE.format(alt="a") + "`, on one line."
        self.assertEqual(PICTURES.rewrite(md), md)

    def test_leaves_a_fenced_block_alone(self) -> None:
        for fence in ("```", "~~~~"):
            md = f"{fence}html\n{PICTURE.format(alt='a')}\n{fence}\n"
            self.assertEqual(PICTURES.rewrite(md), md)

    def test_a_backtick_line_with_a_code_span_is_no_fence(self) -> None:
        md = "```foo``` is inline\n" + PICTURE.format(alt="c")
        self.assertTrue(PICTURES.rewrite(md).endswith("(x-dark.svg#only-dark)"))

    def test_a_fence_with_an_info_string_does_not_close_one(self) -> None:
        md = f"````md\n```html\n{PICTURE.format(alt='d')}\n```\n````\n"
        self.assertEqual(PICTURES.rewrite(md), md)

    def test_backticks_in_the_alt_text_do_not_split_the_picture(self) -> None:
        out = PICTURES.rewrite(PICTURE.format(alt="The `rustynes-core` crate"))
        self.assertTrue(out.startswith("![The `rustynes-core` crate](x-light.svg#only-light)"))

    def test_an_unequal_backtick_run_does_not_open_a_span(self) -> None:
        md = "Use `` here, then `" + PICTURE.format(alt="e") + "` as code."
        self.assertEqual(PICTURES.rewrite(md), md)

    def test_rewrites_after_a_closed_fence(self) -> None:
        md = "```\ncode\n```\n" + PICTURE.format(alt="b")
        self.assertTrue(PICTURES.rewrite(md).endswith("(x-dark.svg#only-dark)"))

    def test_escapes_the_alt_text(self) -> None:
        out = PICTURES.rewrite(PICTURE.format(alt="a ] b [ c \\ d &lt;script&gt;"))
        self.assertIn("![a \\] b \\[ c \\\\ d &lt;script&gt;](x-light.svg#only-light)", out)
        self.assertNotIn("<script>", out)


class MermaidDark(unittest.TestCase):
    """v3.8.1 (T-DOCS-MERMAID-IMAGES): the dark version of a Mermaid source."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.RM = _load("render_mermaid", HERE / "render_mermaid.py")

    def test_an_area_maps_to_the_dark_ground_and_band(self) -> None:
        unknown: set[str] = set()
        line = "style X fill:#F9E1E4,stroke:#D7263D,color:#24242B"
        out = self.RM.dark_source(line, unknown)
        self.assertEqual(
            out,
            f"style X fill:{P.DARK_RAMP['red'][50]},stroke:{P.DARK_RAMP['red'][500]},"
            f"color:{P.DARK_INK}",
        )
        self.assertFalse(unknown)

    def test_a_pastel_box_keeps_its_fill_and_text_and_maps_its_border(self) -> None:
        line = "classDef cpu fill:#E98592,stroke:#D7263D,stroke-width:1.5px,color:#471922"
        want = line.replace("#D7263D", P.DARK_RAMP["red"][500])
        self.assertEqual(self.RM.dark_source(line, set()), want)
        # The wine MiSTer box: its maroon 700 border would vanish on the dark ground.
        line = "classDef mister fill:#A3334A,stroke:#58131D,stroke-width:1.5px,color:#FFFFFF"
        out = self.RM.dark_source(line, set())
        self.assertIn("fill:#A3334A", out)
        self.assertIn("color:#FFFFFF", out)
        self.assertGreaterEqual(P.contrast(P.DARK_RAMP["maroon"][700], P.MERMAID_DARK), 3.0)
        self.assertIn(f"stroke:{P.DARK_RAMP['maroon'][700]}", out)

    def test_paper_becomes_the_mermaid_ground_not_the_plots(self) -> None:
        out = self.RM.dark_source("style W fill:#F8F9FB,stroke:#F8F9FB", set())
        self.assertEqual(out, f"style W fill:{P.MERMAID_DARK},stroke:{P.MERMAID_DARK}")
        self.assertEqual(P.MERMAID_DARK, "#212830")
        self.assertNotEqual(P.MERMAID_DARK, P.DARK_PAPER)

    def test_a_color_outside_the_palette_is_reported(self) -> None:
        unknown: set[str] = set()
        self.RM.dark_source("style X fill:#123456", unknown)
        self.assertEqual(unknown, {"#123456"})

    def test_every_theme_variable_has_a_dark_value(self) -> None:
        for name, value in self.RM.AMS.THEME_VARIABLES.items():
            with self.subTest(name=name):
                self.assertIn(value.upper(), P.MERMAID_DARK_MAP)

    def test_a_sequence_rect_maps_to_the_ground(self) -> None:
        out = self.RM.dark_source("rect rgb(248, 249, 251)", set())
        g = P.MERMAID_DARK
        self.assertEqual(out, f"rect rgb({int(g[1:3], 16)}, {int(g[3:5], 16)}, {int(g[5:7], 16)})")

    def test_a_color_the_mapping_cannot_change_is_refused(self) -> None:
        for line in (
            "style X fill:#abc",
            "style X fill:rgba(1,2,3,0.5)",
            "style X stroke:red",
            "classDef x FILL:#F9E1E4,stroke:#D7263D80",
            "rect rgba(248, 249, 251, 0.5)",
            "rect #F8F9FB",
            "classDef cpu fill:#E98592,stroke:#D7263D,color:#123456",  # off-palette text
        ):
            with self.subTest(line=line):
                unknown: set[str] = set()
                self.RM.dark_source(line, unknown)
                self.assertTrue(unknown)

    def test_a_sources_own_theme_variables_are_mapped_too(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            src = Path(t) / "x.mmd"
            src.write_text(
                '%% config: {"themeVariables": {"lineColor": "#F8F9FB"}, '
                '"flowchart": {"wrappingWidth": 400}}\nflowchart TB\n  A --> B\n',
                encoding="utf-8",
            )
            text, cfg, bg = self.RM.build(src, "dark")
            self.assertEqual(cfg["themeVariables"]["lineColor"], P.MERMAID_DARK)
            self.assertEqual(cfg["flowchart"]["wrappingWidth"], 400)
            self.assertEqual(cfg["flowchart"]["nodeSpacing"], 40)  # the default kept
            self.assertEqual(bg, P.MERMAID_DARK)
            self.assertIn("classDef cpu", text)  # the classes are added at render time
            src.write_text(
                '%% config: {"themeVariables": {"lineColor": "#123456"}}\nflowchart TB\n',
                encoding="utf-8",
            )
            with self.assertRaises(SystemExit):
                self.RM.build(src, "dark")

    def test_a_source_with_an_init_directive_or_a_classdef_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            src = Path(t) / "x.mmd"
            for body in (
                '%%{init: {"theme": "dark"}}%%\nflowchart TB\n',
                "flowchart TB\n  classDef a fill:#FFFFFF\n",
            ):
                with self.subTest(body=body):
                    src.write_text(body, encoding="utf-8")
                    with self.assertRaises(SystemExit):
                        self.RM.build(src, "light")

    def test_background_color_is_not_read_as_color(self) -> None:
        self.assertEqual(self.RM.VALUE_RE.findall("style X background-color:red"), [])

    def test_inline_fences_in_every_spelling_are_found(self) -> None:
        for ln in ("```mermaid", "    ```mermaid", "> ```Mermaid", "~~~ mermaid", "```{.mermaid}"):
            with self.subTest(ln=ln):
                self.assertTrue(self.RM.FENCE_RE.match(ln))
        for ln in ("```text", "a ```mermaid in prose`", "```mermaidish"):
            with self.subTest(ln=ln):
                self.assertFalse(self.RM.FENCE_RE.match(ln))

    def test_a_picture_counts_only_where_its_paths_resolve(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            (root / "docs" / "images" / "d").mkdir(parents=True)
            src = root / "docs" / "images" / "d" / "x.mmd"
            pic = (
                '<picture><source media="(prefers-color-scheme: dark)" '
                'srcset="{p}/d/x-dark.svg"><img src="{p}/d/x-light.svg" alt="X"></picture>'
            )
            (root / "docs" / "good.md").write_text(pic.format(p="images"), encoding="utf-8")
            (root / "README.md").write_text(pic.format(p="images"), encoding="utf-8")  # wrong
            with (
                mock.patch.object(self.RM, "ROOT", root),
                mock.patch.object(self.RM, "_living_markdown", return_value=["README.md"]),
            ):
                self.assertTrue(self.RM.unembedded([src]))
            with (
                mock.patch.object(self.RM, "ROOT", root),
                mock.patch.object(self.RM, "_living_markdown", return_value=["docs/good.md"]),
            ):
                self.assertEqual(self.RM.unembedded([src]), [])
            (root / "docs" / "good.md").write_text(
                "<!-- " + pic.format(p="images") + " -->", encoding="utf-8"
            )
            with (
                mock.patch.object(self.RM, "ROOT", root),
                mock.patch.object(self.RM, "_living_markdown", return_value=["docs/good.md"]),
            ):
                self.assertTrue(self.RM.unembedded([src]))  # commented out: not embedded

    def test_the_style_script_reads_past_a_blank_header_line_and_refuses_init(self) -> None:
        ams = self.RM.AMS
        with tempfile.TemporaryDirectory() as t, mock.patch.object(ams, "HERE", Path(t)):
            src = Path(t) / "x.mmd"
            src.write_text('%% SPDX\n\nflowchart TB\n  A["CPU"] --> B\n', encoding="utf-8")
            _, changed = ams.process_mmd(src, True)
            self.assertTrue(changed)
            self.assertIn("class A cpu", src.read_text(encoding="utf-8"))
            src.write_text('%%{init: {"theme": "base"}}%%\nflowchart TB\n', encoding="utf-8")
            with self.assertRaises(SystemExit):
                ams.process_mmd(src, True)

    def test_the_svg_gets_its_pixel_size(self) -> None:
        svg = '<svg id="x" width="100%" style="max-width: 168px; " viewBox="4 4 168.4 167">'
        out = self.RM._svg_size(svg)
        self.assertIn('width="168" height="167"', out)
        self.assertEqual(
            self.RM._svg_size(svg.replace(' width="100%"', ' height="9" width="100%"', 1)).count(
                "height="
            ),
            1,
        )
        self.assertNotIn("100%", out)
        self.assertNotIn("max-width", out)
        with self.assertRaises(ValueError):
            self.RM._svg_size('<svg width="300">')
        # A marker's viewBox is not the drawing's.
        with self.assertRaises(ValueError):
            self.RM._svg_size('<svg width="100%"><marker viewBox="0 0 10 10"/></svg>')

    def test_a_non_color_theme_variable_and_bad_config_json(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            src = Path(t) / "x.mmd"
            src.write_text(
                '%% config: {"themeVariables": {"fontSize": "18px"}}\nflowchart TB\n',
                encoding="utf-8",
            )
            _, cfg, _ = self.RM.build(src, "dark")
            self.assertEqual(cfg["themeVariables"]["fontSize"], "18px")
            for bad in ('"textColor": "#000"', '"lineColor": "red"', '"textColor": "rgb(0, 0, 0)"'):
                src.write_text(
                    '%% config: {"themeVariables": {' + bad + "}}\nflowchart TB\n", encoding="utf-8"
                )
                with self.subTest(bad=bad), self.assertRaises(SystemExit):
                    self.RM.build(src, "dark")
            src.write_text("%% config: {nope}\nflowchart TB\n", encoding="utf-8")
            with self.assertRaises(SystemExit):
                self.RM.build(src, "light")

    def test_fenced_examples_and_comments_are_not_diagrams_or_embeds(self) -> None:
        text = "\n".join(
            [
                "````markdown",
                "```mermaid",
                "flowchart TB",
                "```",
                "````",
                "<!--",
                "```mermaid",
                "-->",
                "```mermaid",
            ]
        )
        opens = [n for n, _, o in self.RM._markdown_lines(text) if o and self.RM.FENCE_RE.match(_)]
        self.assertEqual(opens, [9])
        # A `<!--` inside a code example opens no comment: the live block after it counts.
        text2 = "\n".join(
            ["```text", "<!-- not a comment", "```", "```mermaid", "A --> B", "```", "-->"]
        )
        live = [
            n for n, ln, o in self.RM._markdown_lines(text2) if o and self.RM.FENCE_RE.match(ln)
        ]
        self.assertEqual(live, [4])
        # A prose line starting with inline code opens no fence.
        self.assertFalse(any(o for _, _, o in self.RM._markdown_lines("```mermaid``` in prose")))
        pic = '<picture><source media="(prefers-color-scheme: dark)" srcset="a-dark.svg"><img src="a-light.svg" alt=""></picture>'
        inside = "\n".join(
            ln for _, ln, o in self.RM._markdown_lines(f"```html\n{pic}\n```") if not o
        )
        self.assertNotIn("<picture>", inside)

    def test_a_style_after_a_semicolon_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as t:
            src = Path(t) / "x.mmd"
            src.write_text("flowchart TB\n  A; style A fill:#123456\n", encoding="utf-8")
            with self.assertRaises(SystemExit):
                self.RM.build(src, "dark")
            src.write_text('flowchart TB\n  A["a; style b"]\n', encoding="utf-8")
            self.RM.build(src, "light")  # inside a label it is text

    def test_labels_may_overflow_their_box(self) -> None:
        svg = '<svg id="d-x-light" width="10"><style>#d-x-light{}</style></svg>'
        out = self.RM._visible_labels(svg)
        self.assertIn("<style>#d-x-light foreignObject{overflow:visible}#d-x-light{}", out)

    def test_a_render_left_without_its_source_is_reported(self) -> None:
        with tempfile.TemporaryDirectory() as root:
            d = Path(root) / "figs"
            d.mkdir()
            patch_here = mock.patch.object(self.RM, "HERE", Path(root))
            patch_root = mock.patch.object(self.RM, "ROOT", Path(root))
            patch_here.start()
            patch_root.start()
            self.addCleanup(patch_here.stop)
            self.addCleanup(patch_root.stop)
            (d / "x-light.svg").write_text(f'<svg id="{d.name}-x-light">', encoding="utf-8")
            (d / "plot-light.svg").write_text('<svg id="plot">', encoding="utf-8")  # a plot
            (d / "y-dark.svg").write_text(f'<svg id="{d.name}-y-dark">', encoding="utf-8")
            bad = self.RM.orphans([])
            self.assertTrue(any("x-light.svg" in b for b in bad))
            self.assertFalse(any("plot-light.svg" in b for b in bad))
            self.assertTrue(any("y-dark.svg" in b for b in bad))  # a dark one alone
            (d / "x.mmd").write_text("flowchart TB\n", encoding="utf-8")
            (d / "y.mmd").write_text("flowchart TB\n", encoding="utf-8")
            srcs = [d / "x.mmd", d / "y.mmd"]
            self.assertFalse(any(d.name in b for b in self.RM.orphans(srcs)))

    def test_a_flowchart_node_named_rect_is_not_a_shaded_region(self) -> None:
        unknown: set[str] = set()
        self.assertEqual(
            self.RM.dark_source("  rect --> next", unknown, "flowchart"), "  rect --> next"
        )
        self.assertFalse(unknown)


class EmbeddedFont(unittest.TestCase):
    """embed_font.py and the checks render_mermaid.py adds with it (T-DOCS-MERMAID-FONTS)."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.RM = _load("render_mermaid", HERE / "render_mermaid.py")
        cls.EF = cls.RM.EF

    SVG = '<svg id="d-x-light" width="10"><style>#d-x-light{}</style><p>Ab</p></svg>'

    def test_a_face_is_embedded_only_where_the_diagram_draws_it(self) -> None:
        calls = []

        def fake(face: str, chars: str) -> bytes:
            calls.append((face, "".join(sorted(set(chars)))))
            return face.encode()

        with mock.patch.object(self.EF, "subset", fake):
            out = self.EF.embed(
                self.SVG, {"regular": "Ab", "bold": "b", "families": ['"DejaVu Sans", Verdana']}
            )
        self.assertEqual(calls, [("regular", "Ab"), ("bold", "b")])  # fixed order
        self.assertTrue(out.startswith('<svg id="d-x-light" width="10"><style>@font-face{'))
        self.assertEqual(out.count("@font-face{"), 2)
        self.assertIn('font-family:"DejaVu Sans";font-style:normal;font-weight:700', out)
        self.assertIn("data:font/woff2;base64,", out)

    def test_a_label_in_another_family_or_a_second_embed_is_refused(self) -> None:
        with self.assertRaises(SystemExit):
            self.EF.embed(self.SVG, {"regular": "A", "families": ["sans-serif"]})
        with mock.patch.object(self.EF, "subset", lambda f, c: b"x"):
            once = self.EF.embed(self.SVG, {"regular": "A", "families": ['"DejaVu Sans", Verdana']})
            with self.assertRaises(ValueError):
                self.EF.embed(once, {"regular": "A", "families": ['"DejaVu Sans"']})

    def test_a_label_that_says_font_face_is_only_text(self) -> None:
        # CodeRabbit on #823: only a rule inside a <style> means a font is already there.
        ok = {"regular": "@font-face", "families": ['"DejaVu Sans", Verdana']}
        with mock.patch.object(self.EF, "subset", lambda f, c: b"x"):
            out = self.EF.embed(self.SVG.replace("Ab", "@font-face"), ok)
            self.assertEqual(out.count("@font-face{"), 1)
            for head in ("<style>", "<style type='text/css'>", "<STYLE>"):
                second = self.SVG.replace("</svg>", f"{head}@Font-Face {{}}</style></svg>")
                with self.assertRaises(ValueError, msg=head):
                    self.EF.embed(second, ok)

    def test_a_face_the_embedder_does_not_know_is_refused(self) -> None:
        # Dropped without a word, its characters would be drawn in the reader's own font.
        with mock.patch.object(self.EF, "subset", lambda f, c: b"x"):
            with self.assertRaises(ValueError):
                self.EF.embed(
                    self.SVG, {"regular": "A", "italic": "b", "families": ['"DejaVu Sans"']}
                )

    def test_every_package_is_pinned_by_hash_and_ci_requires_it(self) -> None:
        # T-FIG-PIP-HASHES: a version alone can be served with other bytes.
        text = (HERE / "requirements.txt").read_text(encoding="utf-8")
        entries = re.split(
            r"\n(?=\w)", "\n".join(re.sub(r"#.*", "", ln) for ln in text.split("\n"))
        )
        entries = [e for e in entries if "==" in e]
        pins = self.EF.requirement_pins(text)
        self.assertEqual(set(pins), {"fonttools", "brotli"})
        for version in pins.values():
            self.assertRegex(version, r"^\d+(\.\d+)+$")  # not the line's trailing backslash
        self.assertEqual(len(entries), 2)
        for entry in entries:
            self.assertRegex(entry, r"--hash=sha256:[0-9a-f]{64}")
        ci = (HERE.parents[1] / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        self.assertIn("pip install --require-hashes -r docs/images/requirements.txt", ci)

    @unittest.skipUnless(
        importlib.util.find_spec("fontTools")
        and importlib.util.find_spec("brotli")
        and (HERE / "mermaid-cli/fonts/DejaVuSans.ttf").is_file(),
        "needs fontTools and embed_font.py --fetch",
    )
    def test_the_subset_is_deterministic_and_keeps_the_notices(self) -> None:
        with self.assertRaises(SystemExit):
            self.EF.subset("regular", "\u4e00")  # a CJK ideograph: no glyph, refused
        import io

        from fontTools.ttLib import TTFont

        a = self.EF.subset("regular", "Hello, NES")
        self.assertEqual(a, self.EF.subset("regular", "NES ,olleH"))
        font = TTFont(io.BytesIO(a))
        names = {r.nameID for r in font["name"].names}
        self.assertTrue({0, 1, 13, 14} <= names)
        self.assertNotIn("FFTM", font)
        self.assertEqual(str(font["name"].getDebugName(1)), "DejaVu Sans")

    def test_a_stray_or_changed_font_file_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            fonts = Path(d)
            for name, *_ in self.EF.FACES.values():
                (fonts / name).write_bytes(b"not the font")
            (fonts / "LICENSE").write_bytes(b"x")
            with mock.patch.object(self.EF, "FONT_DIR", fonts):
                with self.assertRaises(SystemExit) as e:
                    self.EF.verify_fonts()
                self.assertIn("SHA-256", str(e.exception))
                (fonts / "Stray.ttf").write_bytes(b"x")
                with self.assertRaises(SystemExit) as e:
                    self.EF.verify_fonts()
                self.assertIn("Stray.ttf", str(e.exception))

    def test_the_renderer_sees_only_the_pinned_fonts(self) -> None:
        # A parse error (a `--` in a comment, say) makes fontconfig fall back to
        # the machine's fonts without a word: the file must stay well-formed.
        import xml.etree.ElementTree as ET

        root = ET.parse(HERE / "mermaid-cli" / "fonts.conf").getroot()
        self.assertEqual([d.text for d in root.iter("dir")], ["fonts"])
        self.assertEqual(list(root.iter("include")), [])

    def test_spaces_are_always_kept_and_collapsed_white_space_is_not_a_glyph(self) -> None:
        self.assertEqual(self.EF.codepoints("ab"), [0x20, ord("a"), ord("b")])
        self.assertEqual(self.EF.codepoints("a\nb\t"), [0x20, ord("a"), ord("b")])
        self.assertIn(0x202F, self.EF.codepoints("1\u202f000"))  # a narrow no-break space

    def test_no_text_is_refused_and_pins_ignore_comments(self) -> None:
        with self.assertRaises(SystemExit):
            self.EF.embed(self.SVG, {"regular": "   ", "families": ['"DejaVu Sans"']})
        with self.assertRaises(SystemExit):
            self.EF.embed(self.SVG, {"regular": "Ab", "families": []})
        pins = self.EF.requirement_pins("# x\nfonttools==4.69.1  # pinned\nbrotli==1.2.1 \\\n")
        self.assertEqual(pins, {"fonttools": "4.69.1", "brotli": "1.2.1"})

    def test_a_render_wider_than_the_column_or_unlicensed_is_found(self) -> None:
        with tempfile.TemporaryDirectory() as d:
            svg = Path(d) / "x.svg"
            svg.write_text(
                '<svg id="a" width="831" height="5" viewBox="0 0 831 5">', encoding="utf-8"
            )
            self.assertGreater(self.RM.svg_width(svg), self.RM.MAX_WIDTH)
            svg.write_text('<svg id="a" width="100%" viewBox="0 0 831 5">', encoding="utf-8")
            with self.assertRaises(SystemExit):
                self.RM.svg_width(svg)  # a width it cannot read is not a pass
        toml = (
            '[[annotations]]\npath = [\n  "docs/images/a/b-dark.svg",\n]\n'
            'SPDX-License-Identifier = "GPL-3.0-or-later AND Bitstream-Vera"\n'
        )
        self.assertEqual(self.RM.font_licensed(toml), set())  # no Arev licence
        full = toml.replace("Bitstream-Vera", "Bitstream-Vera AND LicenseRef-Arev-Fonts")
        self.assertEqual(self.RM.font_licensed(full), {"docs/images/a/b-dark.svg"})
        self.assertEqual(self.RM.font_licensed(full.replace(" AND ", " OR ")), set())


if __name__ == "__main__":
    unittest.main(verbosity=2)
