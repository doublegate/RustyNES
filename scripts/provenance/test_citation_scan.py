#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for `citation_scan.py`. Stdlib and git only; every citation here is invented:

python3 scripts/provenance/test_citation_scan.py
"""

from __future__ import annotations

import contextlib
import io
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import citation_scan as cs  # noqa: E402  (the path is set just above)

RECORD = """## 1. Derived

| File | Upstream | What |
| --- | --- | --- |
| `crates/x/src/row.rs`, `src/second.rs` | FCEUX | a table |
| `bare.rs` (a board) | GeraNES | consulted |
|`crates/x/src/tight.rs`|FCEUX|no spaces round the pipes|

## 7. Test ROMs

| File | Emulator |
| --- | --- |
| `crates/x/src/elsewhere.rs` | FCEUX, in a table that records no provenance |

## 9. Open attribution questions

### Resolved earlier

| File | Emulator | Decision |
| --- | --- | --- |
| `crates/x/src/half.rs` | MAME; FCEUX | re-derived in part |

### Still open

| File | Emulator | Why |
| --- | --- | --- |
| `crates/x/src/half.rs` (the other values) | MAME | no licence is established |

### Found by the wider scan (a question, last in the document)

| `crates/x/src/asked.rs` | puNES | a question |
"""


class Scan(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        self.put(cs.RECORD, RECORD)

    def put(self, name: str, text: str) -> None:
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        subprocess.run(["git", "-C", str(self.root), "add", "-f", name], check=True)

    def found(self) -> set[tuple[str, str]]:
        return {(f, emu) for f, _, emu, _, _ in cs.scan(self.root)}

    def check(self, reviewed: str) -> tuple[int, str]:
        path = self.root / "reviewed.tsv"
        path.write_text(reviewed, encoding="utf-8")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = cs.check(self.root, path)
        return rc, out.getvalue()

    def test_a_citation_split_across_lines_is_one_citation(self) -> None:
        self.put(
            "crates/x/src/a.rs", "// The order is ported\n// from the one in puNES.\nfn a() {}\n"
        )
        self.assertEqual(self.found(), {("crates/x/src/a.rs", "puNES")})

    def test_a_citation_that_names_no_emulator_is_found(self) -> None:
        self.put("crates/x/src/a.rs", "/// As `Core/Foo.cpp` does.\nfn a() {}\n")
        self.put("crates/x/src/b.rs", "let x = 1; // the `_needFoo` latch\n")
        self.assertEqual(
            self.found(), {("crates/x/src/a.rs", "unnamed"), ("crates/x/src/b.rs", "unnamed")}
        )

    def test_a_trailing_comment_is_found_however_it_is_spaced(self) -> None:
        for n, tail in enumerate((" // ", "\t// ", "\t//", " //", " /// ")):
            name = f"crates/x/src/t{n}.rs"
            self.put(name, f"let x = 1;{tail}ported from puNES\n")
            self.assertIn((name, "puNES"), self.found(), repr(tail))
        self.put("scripts/t.lua", "x = 1 --ported from puNES\n")
        self.put("scripts/u.lua", "--[[ The order\nis ported from puNES\n]]\n")
        self.assertLessEqual({("scripts/t.lua", "puNES"), ("scripts/u.lua", "puNES")}, self.found())

    def test_a_marker_inside_a_word_or_a_url_is_not_a_comment(self) -> None:
        self.put("crates/x/src/a.rs", 'let u = "https://x.example/ ported from puNES";\n')
        self.put("scripts/a.sh", "echo a#ported from puNES\n")
        self.assertEqual(self.found(), set())

    def test_a_name_is_found_at_the_start_of_a_sentence(self) -> None:
        for n, (word, emu) in enumerate(
            {"Ares": "higan/ares", "Higan": "higan/ares", "Bsnes": "higan/ares", "Punes": "puNES",
             "MESEN2": "Mesen", "Nestopia": "Nestopia"}.items()
        ):  # fmt: skip
            self.put(f"docs/n{n}.md", f"{word} is what `Core/Foo.cpp` follows.\n")
            self.assertIn((f"docs/n{n}.md", emu), self.found(), word)
        self.put(
            "docs/z.md", "The squares, flares and mame-like fares, ported from a shares list.\n"
        )
        self.assertNotIn("docs/z.md", {f for f, _ in self.found()})

    def test_a_provenance_line_settles_code_but_never_a_document(self) -> None:
        self.put(
            "docs/a.md", "# A\n\nProvenance: the idea is from Mesen2.\n\nPorted from Mesen2.\n"
        )
        self.assertIn(("docs/a.md", "Mesen"), self.found())

    def test_the_docs_tree_is_scanned_by_paragraph_and_row(self) -> None:
        self.put("docs/deep/a.md", "It follows the\n`FooBar::DoIt` of Mesen2.\n")
        self.put("docs/b.md", "| ported from | x |\n| Mesen2 | y |\n")
        self.assertEqual(self.found(), {("docs/deep/a.md", "Mesen")})

    def test_every_comment_syntax_is_read(self) -> None:
        for name, text in {
            "crates/x/a.wgsl": "// ported from Mesen2\n",
            "scripts/a.sh": "# ported from Mesen2\n",
            "scripts/a.lua": "-- ported from Mesen2\n",
            "scripts/a.py": '"""Title.\n\nported from\nMesen2\n"""\n',
            "android/a.kt": "/**\n * ported from\n * Mesen2\n */\n",
            "ios/a.swift": "/// ported from Mesen2\n",
            "crates/x/web/sw.js": "// ported from Mesen2\n",
            "scripts/a.mjs": "/* ported from\n * Mesen2 */\n",
            "services/hosted/src/a.ts": "// ported from Mesen2\n",
            "fuzz/fuzz_targets/a.rs": "// ported from Mesen2\n",
            "examples/scripts/a.lua": "-- ported from Mesen2\n",
            "tests/web/a.py": "# ported from Mesen2\n",
            "tests/roms/x/a.s": "; ported from Mesen2\n",
            ".github/workflows/a.yml": "# ported from Mesen2\n",
        }.items():
            self.put(name, text)
            self.assertIn((name, "Mesen"), self.found(), name)

    def test_a_comment_behind_code_is_read(self) -> None:
        for n, (ext, text) in enumerate((
            ("ts", "const a = 1; /* Ported from Mesen2. */\n"),
            ("c", "int a; /* The order is ported\n * from the one in\n * Mesen2. */\nint b;\n"),
            ("css", "a { color: red } /* ported from Mesen2 */\n"),
            ("js", "const u = 'https://x.example/'; /* ported from Mesen2 */\n"),
            ("rs", "fn a<'x>() {} /* ported from Mesen2 */\n"),
            ("rs", "fn a() {} /* note */ // Ported from Mesen2.\n"),
            ("rs", "fn a() {} /*\n * Ported from Mesen2.\n */\n"),
            ("rs", "fn a() {} /**\n * Ported from Mesen2.\n */\n"),
            ("rs", "const Q: char = '\"'; /* ported from Mesen2 */\n"),
            ("rs", "/* note */ fn a() {} /* the order is\n * ported from Mesen2 */\n"),
            ("rs", "fn a() {} /* note */// Ported from Mesen2.\n"),
            ("rs", "fn a() {} /* note */ fn b() {} /* ported from Mesen2 */\n"),
            ("c", "int a; /* note */ int b; /* ported\n * from Mesen2 */\n"),
            ("js", 'const s = "don\'t"; /* ported from Mesen2 */\n'),
            ("js", 'const s = "a \\" b"; /* ported from Mesen2 */\n'),
        )):  # fmt: skip
            name = f"crates/x/web/t{n}.{ext}"
            self.put(name, text)
            self.assertIn((name, "Mesen"), self.found(), text)

    def test_a_quoted_opener_does_not_join_two_citations(self) -> None:
        for n, first in enumerate((
            '/* Ported from Mesen2. */ const GLOB: &str = "/*";',
            '/*\n * Ported from Mesen2.\n */ const GLOB: &str = "/*";',
            "/* Ported from Mesen2. */ fn x() {} // see /*",
            '/* Ported from Mesen2. */ const GLOB: &str = "src/**/*.rs";',
        )):  # fmt: skip
            text = f"{first}\nfn a() {{}}\n// Copied from Mesen2.\nfn b() {{}}\n"
            self.assertEqual(sum("Mesen" in b for _, b in cs.blocks(f"q{n}.rs", text)), 2, text)

    def test_what_only_looks_like_a_comment_behind_code(self) -> None:
        for n, (ext, text) in enumerate((
            ("ts", 'const g = "src/**/*.ts, ported from Mesen2 */";\n'),
            ("css", "a { background: url(https://x.example/ported from Mesen2) }\n"),
            ("c", "int a; /* one */ int ported_from_Mesen2;\n"),
            ("js", "const s = 'it\\'s /* ported from Mesen2 */';\n"),
            ("js", 'f(/* one */ "a // ported from Mesen2");\n'),
        )):  # fmt: skip
            self.put(f"crates/x/web/u{n}.{ext}", text)
        self.assertEqual(self.found(), set())

    def test_ordinary_text_is_not_a_citation(self) -> None:
        self.put(
            "crates/x/src/a.rs",
            "pub struct Ppu;\n"
            "// Matches Mesen2's output; horizontal mirroring, as `Ppu::Tick` and `libretro.h`.\n"
            "\n// We share a share. The wares are ready.\n"
            "fn a(_needFoo: u8) { self.v.c(1) }\n",
        )
        self.assertEqual(self.found(), set())

    def test_a_header_settles_only_the_emulator_it_names(self) -> None:
        self.put(
            "crates/x/src/a.rs",
            "// A title.\n//\n// Provenance: the table is derived from\n"
            "// Mesen2.\n\nfn a() {}\n// Ported from Mesen2.\nfn b() {}\n// Ported from puNES.\n",
        )
        self.assertEqual(self.found(), {("crates/x/src/a.rs", "puNES")})

    def test_a_module_doc_under_the_header_is_not_the_header(self) -> None:
        self.put(
            "crates/x/src/a.rs",
            "// Provenance: the table is derived from Mesen2.\n//! Not like puNES.\n\n"
            "// Ported from puNES.\nfn b() {}\n",
        )
        self.put(
            "crates/x/src/b.rs", "//! See the `Provenance:` headers.\n\n// ported from puNES\n"
        )
        self.assertEqual(
            self.found(), {("crates/x/src/a.rs", "puNES"), ("crates/x/src/b.rs", "puNES")}
        )

    def test_the_text_of_a_header(self) -> None:
        cases = tomllib.loads(
            Path(__file__).with_name("header_cases.toml").read_text(encoding="utf-8")
        )
        for case in cases["case"]:
            with self.subTest(case["name"]):
                self.assertEqual(cs.header_text("a.rs", case["source"]), case["header"])
                hashed = case["source"].replace("//", "#")
                self.assertEqual(cs.header_text("a.sh", hashed), case["header"].replace("//", "#"))

    def test_every_way_a_credit_can_be_written_or_lost(self) -> None:
        """The credit check, one row a case. A gap found later is a new row here.

        (case, the header after "// Provenance: ", what section 1 credits, what is reported:
        "-X" where section 1 credits X and the header does not, "+X" the other way round)
        """
        gpl2, gpl3 = "(GPL-2.0-or-later)", "(GPL-3.0-or-later)"
        for case, header, credited, reported in [
            ("present", f"derived from FCEUX {gpl2}.", "FCEUX", []),
            ("present, licence elsewhere", "FCEUX's `a.cpp` (GPL).", "FCEUX", []),
            ("missing from the header", "our own.", "FCEUX", ["-FCEUX"]),
            ("missing from section 1", f"derived from FCEUX {gpl2}.", "", ["+FCEUX"]),
            ("another one credited", f"from puNES {gpl2}.", "FCEUX", ["-FCEUX", "+puNES"]),
            ("two words", f"from Nestopia UE {gpl2}.", "", ["+Nestopia"]),
            ("possessive", "Mesen2's (GPL) table.", "", ["+Mesen"]),
            ("list with a slash", f"from Mesen2 / puNES {gpl2}.", "", ["+Mesen", "+puNES"]),
            ("list with and", f"from Mesen2, puNES and FCEUX {gpl2}.", "Mesen2; FCEUX", ["+puNES"]),
            ("wrapped before the licence", f"from FCEUX\n// {gpl2}.", "", ["+FCEUX"]),
            ("wrapped in the list", f"from Mesen2 and\n// FCEUX {gpl2}.", "", ["+FCEUX", "+Mesen"]),
            ("wrapped at the comma", f"from Mesen2,\n// FCEUX {gpl2}.", "", ["+FCEUX", "+Mesen"]),
            ("wrapped in the name", f"from Nestopia\n// UE {gpl2}.", "", ["+Nestopia"]),
            ("after a bare marker", f"see below.\n//\n// From FCEUX {gpl2}.", "", ["+FCEUX"]),
            ("disclaimed", "our own, not from FCEUX.", "FCEUX", ["-FCEUX"]),
            ("disclaimed with a licence", f"not from FCEUX {gpl2}.", "FCEUX", ["-FCEUX"]),
            ("disclaimed, and rightly unrecorded", f"not from FCEUX {gpl2}.", "", []),
            ("disclaimed list", f"not derived from FCEUX or Mesen2 {gpl2}.", "Mesen2", ["-Mesen"]),
            ("neither and nor", "neither FCEUX nor Mesen2.", "FCEUX; Mesen2", ["-FCEUX", "-Mesen"]),
            ("wrapped disclaimer", f"not\n// from FCEUX\n// {gpl2}.", "FCEUX", ["-FCEUX"]),
            ("not this but that", f"not from FCEUX {gpl2} but from Mesen2 {gpl3}.", "", ["+Mesen"]),
            ("a not about something else", f"not recorded which. From FCEUX {gpl2}.", "", ["+FCEUX"]),
            ("disclaimed and credited", f"not from FCEUX. The rest from FCEUX {gpl2}.", "FCEUX", []),
            ("compound licence", "from TriCNES (MIT) and Mesen2 (GPL).", "TriCNES", ["+Mesen"]),
        ]:  # fmt: skip
            with self.subTest(case):
                self.put("crates/x/src/a.rs", f"// Provenance: {header}\nfn a() {{}}\n")
                self.put(
                    cs.RECORD, f"## 1. Derived\n\n| `crates/x/src/a.rs` | {credited} | a table |\n"
                )
                want = [
                    f"crates/x/src/a.rs: section 1 credits {e[1:]}, its header does not"
                    if e[0] == "-"
                    else f"crates/x/src/a.rs: its header credits {e[1:]}, section 1 does not"
                    for e in reported
                ]
                self.assertEqual(sorted(cs.miscredited(self.root)), sorted(want))
                self.assertEqual(self.check("# nothing\n")[0], 1 if want else 0)

    def test_every_way_section_1_can_name_a_file(self) -> None:
        """(case, the first cell, a heading above the table, what is reported)"""
        here = "crates/x/src/a.rs"
        lost = "section 1 credits FCEUX, its header does not"
        gone = "section 1 names it, and no one file has that name"
        self.put(here, "fn a() {}\n")
        self.put("tests/tool.py", "x = 1\n")
        for name in ("one", "two"):
            self.put(f"crates/{name}/src/same.rs", "fn a() {}\n")
        for case, cell, heading, reported in [
            ("whole path", f"`{here}`", "", [f"{here}: {lost}"]),
            ("base name", "`a.rs`", "", [f"{here}: {lost}"]),
            ("under a subheading", f"`{here}`", "### A part\n\n", [f"{here}: {lost}"]),
            ("renamed, whole path", "`crates/x/src/b.rs`", "", [f"crates/x/src/b.rs: {gone}"]),
            ("renamed, base name", "`b.rs`", "", [f"b.rs: {gone}"]),
            ("a base name two files have", "`same.rs`", "", [f"same.rs: {gone}"]),
            ("a file the scan does not walk", "`tests/tool.py`", "", [f"tests/tool.py: {lost}"]),
            ("a document", f"`{cs.RECORD}`", "", []),
            ("a label", "the `JV001` chip", "", []),
        ]:
            with self.subTest(case):
                self.put(cs.RECORD, f"## 1. Derived\n\n{heading}| {cell} | FCEUX | a table |\n")
                self.assertEqual(cs.miscredited(self.root), reported)

    def test_a_data_row_with_a_hash_is_not_a_comment(self) -> None:
        self.put("crates/x/src/t.txt", "1, Game #2 ported from Mesen2\n# Vendored from puNES\n")
        self.assertEqual(self.found(), {("crates/x/src/t.txt", "puNES")})

    def test_an_open_row_may_name_its_file_by_base_name(self) -> None:
        self.put("crates/x/src/bare.rs", "// ported from GeraNES\n")
        self.assertEqual(self.found(), set())
        self.put(
            cs.RECORD,
            RECORD.replace("| `crates/x/src/asked.rs` | puNES |", "| `bare.rs` | GeraNES |"),
        )
        self.assertEqual(self.found(), {("crates/x/src/bare.rs", "GeraNES")})

    def test_a_name_inside_a_camel_case_word_is_found(self) -> None:
        for n, (word, emu) in enumerate(
            {"GeraNESWindow": "GeraNES", "Mesen2Core": "Mesen", "mesen2": "Mesen"}.items()
        ):
            self.put(f"docs/w{n}.md", f"Ported from {word}.\n")
            self.assertIn((f"docs/w{n}.md", emu), self.found(), word)
        self.put("docs/x.md", "Ported from `scripts/mesen2_irq_trace.lua`, with softwares.\n")
        self.assertNotIn("docs/x.md", {f for f, _ in self.found()})

    def test_a_disclaimer_in_the_header_settles_nothing(self) -> None:
        self.put(
            "crates/x/src/a.rs",
            "// Provenance: our own, not from FCEUX (GPL).\n\n// Ported from FCEUX.\nfn a() {}\n",
        )
        self.assertEqual(self.found(), {("crates/x/src/a.rs", "FCEUX")})

    def test_a_record_row_settles_by_path_crate_path_and_base_name(self) -> None:
        for name in ("row", "second"):
            self.put(f"crates/x/src/{name}.rs", "// ported from FCEUX\n")
        self.put("crates/x/src/bare.rs", "// ported from GeraNES\n\n// ported from FCEUX\n")
        self.assertEqual(self.found(), {("crates/x/src/bare.rs", "FCEUX")})

    def test_only_a_provenance_table_settles_and_its_spacing_does_not_matter(self) -> None:
        for name in ("tight", "elsewhere"):
            self.put(f"crates/x/src/{name}.rs", "// ported from FCEUX\n")
        self.assertEqual(self.found(), {("crates/x/src/elsewhere.rs", "FCEUX")})

    def test_an_open_row_wins_over_a_resolved_one(self) -> None:
        # vs_db.rs: section 9 had both, so the scan called its MAME values settled.
        self.put("crates/x/src/half.rs", "//! Defaults: MAME `a/vsnes.cpp`, FCEUX `vsuni.cpp`.\n")
        self.assertEqual(self.found(), {("crates/x/src/half.rs", "MAME")})

    def test_a_table_whose_source_is_named_in_prose_is_found(self) -> None:
        for n, words in enumerate(
            ("values are taken from", "Vendored from", "defaults come from", "modelled on",
             "sourced from", "derives from", "based on")
        ):  # fmt: skip
            name = f"crates/x/src/w{n}.rs"
            self.put(name, f"/// The {words} `TetaNES`.\nconst T: [u8; 1] = [0];\n")
            self.assertIn((name, "TetaNES"), self.found(), words)
        self.put("crates/x/src/table.txt", "# Vendored from TetaNES\n00 mirrors\n")
        self.put("crates/x/src/table.tsv", "# Vendored from TetaNES\n00\tmirrors\n")
        self.assertLessEqual(
            {(f"crates/x/src/table.{e}", "TetaNES") for e in ("txt", "tsv")}, self.found()
        )

    def test_every_wording_that_says_whose_design_it_is(self) -> None:
        # A new gap is a new row: (found, the comment).
        cases = (
            # As `nsf.rs` puts it, which the first patterns all missed.
            ({"Mesen", "FCEUX", "rustico"}, "follows the Mesen2 / FCEUX / rustico approach: a"),
            ({"GeraNES"}, "Following `GeraNES`, the window has two rows."),
            ({"puNES"}, "The order of the writes followed puNES."),
            ({"GeraNES"}, "a panel in the style of the `GeraNES` emulator's"),
            ({"BizHawk"}, "a search in the spirit of `BizHawk`'s own"),
            ({"Mesen"}, "decays to a fixed value (à la Mesen2's option)"),
            ({"GeraNES"}, "GeraNES-inspired muted palette"),
            ({"Mesen"}, "Clean-room analogue of Mesen2's `RecordMovieFrom`."),
            ({"puNES"}, "extends the drive model, after `puNES`, in cycles"),
            ({"MAME"}, "Named after the MAME driver."),
            ({"BizHawk"}, "makes it programmable (the `BizHawk` `TAStudioLuaLibrary` model)"),
            ({"FCEUX", "BizHawk"}, "a frame at a time (the FCEUX / BizHawk model)"),
            ({"Mesen"}, 'its own settings, the Mesen2 "per-game config" idea'),
            ({"GeraNES"}, "Read = blue, write = red (`GeraNES` convention)."),
            ({"BizHawk"}, "the `BizHawk` atomic-edit pattern"),
            ({"GeraNES"}, "Reference: `GeraNESApp.EventViewerWindowUI.inl`"),
            # As `netplay_panel.rs` and `diagnostics.rs` put it: no `::`, and not "mirrors".
            ({"GeraNES"}, "the session's topology, mirroring `GeraNES`'s `DesyncMonitor`."),
            ({"GeraNES"}, "a `GeraNES`-style `DesyncMonitor` view"),
            ({"GeraNES"}, "a mirror of GeraNES' replay window"),
            ({"BizHawk"}, "A timeline (`BizHawk` `TasBranch`)."),
            ({"Mesen"}, "a Mesen2-`CallstackManager`-class engine"),
            ({"Mesen"}, "0 = Horizontal (Mesen2 TaitoX1005)"),
            ({"Mesen"}, "Mesen2's `HistoryViewer` runs a second emulator"),
            # At the start of a sentence, in a list, and in the other spelling.
            ({"GeraNES"}, "Mirroring GeraNES's menu gating."),
            ({"Mesen"}, "Copy of Mesen2's table."),
            ({"puNES"}, "After `puNES`, in cycles."),
            ({"GeraNES"}, "The GeraNES Convention for colours"),
            ({"Mesen", "FCEUX"}, "mirroring Mesen2 / FCEUX"),
            ({"BizHawk"}, "modeled on BizHawk's own"),
            ({"Mesen", "FCEUX", "puNES"}, "mirroring Mesen2, FCEUX, and puNES"),
            ({"Mesen", "FCEUX"}, "mirroring Mesen2's and `FCEUX`'s"),
            ({"Mesen", "FCEUX"}, "mirroring the Mesen2 and the FCEUX"),
            ({"Mesen", "FCEUX"}, "after `Mesen2`, and the `FCEUX`"),
            # An acronym or an underscore in the name.
            ({"BizHawk"}, "see BizHawk `TAStudioLuaLibrary`"),
            ({"Mesen"}, "(Mesen2 `NSFMapper`)"),
            ({"TriCNES"}, "TriCNES's `APU_ChannelTimer_DMC`"),
            ({"Mesen"}, "(Mesen2 `MMC3_250`)"),
            ({"GeraNES"}, "`GeraNES` `Mapper089` has it"),
            ({"GeraNES"}, "GeraNES's **DesyncMonitor** view"),
            ({"Mesen"}, "`Mesen2` `My.Mapper.cpp`"),
            # Not about whose design it is.
            (set(), "Mesen2 models the latch, and so does the console."),
            (set(), "After 150 ms Mesen2 declares the peer stalled."),
            (set(), "a follow-up compares it with Mesen2"),
            (set(), "The model is ours. Mesen2 was not asked."),
            (set(), "FCEUX agrees. The design is in the wiki."),
            (set(), "Does Mesen2 agree? Our model is independent."),
            (set(), "It passes on FCEUX! The design is in the wiki."),
            (set(), "header mirroring (Mesen2/puNES)"),
            (set(), "Vertical mirroring. Mesen2 agrees."),
            (set(), "Mesen2 AccuracyCoin results, puNES iNES 233, the MAME RustyNES run"),
            (set(), "`Mesen2` / `TetaNES` `Nes` agree"),
            (set(), "`Mesen2` PPUs, FCEUX ROMs and the MAME 2C02 agree"),
            (set(), "FCEUX reads cpu.p.c and self.reg.h"),
        )
        for n, (_, words) in enumerate(cases):
            self.put(f"crates/x/src/d{n}.rs", f"// {words}\n")
        found = self.found()
        for n, (want, words) in enumerate(cases):
            self.assertEqual({e for f, e in found if f == f"crates/x/src/d{n}.rs"}, want, words)

    def test_a_hyphenated_file_name_is_read_whole(self) -> None:
        for name in ("lua-engine.cpp", "src/ppu-core/line-buffer.hpp"):
            self.assertEqual(cs.signals(f"see {name} there"), {"unnamed": [f"path {name}"]})

    def test_a_long_word_does_not_stall_the_scan(self) -> None:
        # CodeQL on #792: a nested quantifier made this take 2 to the power of the length. The limit
        # is a minute, on a process that can be stopped: no slow runner needs that long, and the
        # nested pattern would not finish in a lifetime.
        code = (
            "import sys; sys.path.insert(0, sys.argv[1]); import citation_scan as cs\n"
            "for text in ('Mesen2 A0' + 'A' * 4000 + '$_', 'Mesen2 A0' + 'A' * 4000 + '_',\n"
            "             'Mesen2' + ' ' * 4000, '/' * 4000 + 'a', '-' * 4000 + 'a'):\n"
            "    cs.signals(text)\n"
            "print('read')"
        )
        done = subprocess.run(
            [sys.executable, "-B", "-c", code, str(Path(cs.__file__).parent)],
            capture_output=True, text=True, timeout=60, check=False,
        )  # fmt: skip
        self.assertEqual(done.stdout, "read\n", done.stderr)

    def test_a_type_named_only_in_a_comment_is_not_ours(self) -> None:
        self.put("crates/x/src/a.rs", "// like struct FooBar\n\n// Mesen2 `FooBar::DoIt`\n")
        self.assertEqual(self.found(), {("crates/x/src/a.rs", "Mesen")})

    def test_a_row_that_only_asks_settles_nothing(self) -> None:
        self.put("crates/x/src/asked.rs", "// ported from puNES\n")
        self.assertEqual(self.found(), {("crates/x/src/asked.rs", "puNES")})

    def test_check_fails_on_a_new_citation_and_says_not_to_delete_it(self) -> None:
        for name in ("row", "second", "tight"):  # the files section 1 names
            self.put(f"crates/x/src/{name}.rs", "// Provenance: from FCEUX (GPL).\nfn a() {}\n")
        self.put("crates/x/src/bare.rs", "// Provenance: from GeraNES (GPL).\nfn a() {}\n")
        self.put("crates/x/src/a.rs", "// ported from puNES\n")
        rc, out = self.check("# nothing\n")
        self.assertEqual(rc, 1)
        self.assertIn("crates/x/src/a.rs:1: [puNES]", out)
        self.assertIn("DO NOT reword or delete", out)
        self.assertEqual(self.check("crates/x/src/a.rs\tpuNES\t1\topen\twhy\n")[0], 0)

    def test_another_citation_in_a_reviewed_file_is_a_new_question(self) -> None:
        for name in ("row", "second", "tight"):  # the files section 1 names
            self.put(f"crates/x/src/{name}.rs", "// Provenance: from FCEUX (GPL).\nfn a() {}\n")
        self.put("bare.rs", "// Provenance: from GeraNES (GPL).\nfn a() {}\n")
        one = "// Ported from puNES.\nfn a() {}\n"
        self.put("crates/x/src/a.rs", one)
        line = "crates/x/src/a.rs\tpuNES\t1\tcomparison\twhy\n"
        self.assertEqual(self.check(line)[0], 0)
        self.put("crates/x/src/a.rs", one + "// The table is copied from puNES.\nfn b() {}\n")
        rc, out = self.check(line)
        self.assertEqual(rc, 1)
        self.assertIn("2 citation(s) of puNES now, and 1 were reviewed", out)
        self.assertIn("The table is copied from puNES", out)
        self.assertEqual(self.check(line.replace("\t1\t", "\t2\t"))[0], 0)
        self.put("crates/x/src/a.rs", one)
        self.assertEqual(self.check(line.replace("\t1\t", "\t2\t"))[0], 1, "one went away")

    def test_check_fails_when_a_listed_citation_disappears(self) -> None:
        rc, out = self.check("crates/x/src/a.rs\tpuNES\t1\topen\twhy\n")
        self.assertEqual(rc, 1)
        self.assertIn("never launder", out)

    def test_a_malformed_or_repeated_line_is_refused(self) -> None:
        line = "a.rs\tpuNES\t1\topen\twhy\n"
        for text in (
            "a.rs\tpuNES\t1\tfine\twhy\n",
            "a.rs\tpuNES\t1\topen\t \n",
            "a.rs\tpuNES\topen\twhy\n",
            "a.rs\tpuNES\tx\topen\twhy\n",
            "a.rs\tpuNES\t0\topen\twhy\n",
            "a.rs\tpuNES\t²\topen\twhy\n",
            line + line,
        ):
            with self.assertRaises(SystemExit):
                self.check(text)

    def test_every_open_line_is_in_section_9(self) -> None:
        record = (cs.ROOT / cs.RECORD).read_text(encoding="utf-8")
        asked = cs.open_rows(record)
        for (name, emu), (kind, _) in cs.read_reviewed(cs.REVIEWED).items():
            if kind == "open":
                self.assertIn((name, emu), asked)

    def test_an_open_row_names_both_the_file_and_the_emulator(self) -> None:
        self.assertEqual(
            cs.open_rows(RECORD + "\n## 10. Later\n\n| `b.rs` | FCEUX | not a question |\n"),
            {("crates/x/src/asked.rs", "puNES"), ("crates/x/src/half.rs", "MAME")},
        )


if __name__ == "__main__":
    unittest.main()
