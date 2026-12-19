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
        }.items():
            self.put(name, text)
            self.assertIn((name, "Mesen"), self.found(), name)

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

    def test_a_credit_missing_from_the_header_or_from_section_1_is_reported(self) -> None:
        header = "// Provenance: the table is derived from FCEUX (GPL-2.0-or-later).\nfn a() {}\n"
        for name in ("row", "second", "tight"):
            self.put(f"crates/x/src/{name}.rs", header)
        rc, out = self.check("# nothing\n")
        self.assertEqual((rc, cs.miscredited(self.root)), (0, []), out)
        # The header credit is removed.
        self.put("crates/x/src/row.rs", "fn a() {}\n")
        rc, out = self.check("# nothing\n")
        self.assertEqual(rc, 1)
        self.assertIn("crates/x/src/row.rs: section 1 credits FCEUX, its header does not", out)
        self.put("crates/x/src/row.rs", header)
        # The section 1 credit is removed.
        self.put(cs.RECORD, RECORD.replace("| FCEUX | a table |", "| puNES | a table |"))
        self.assertIn(
            "crates/x/src/row.rs: its header credits FCEUX, section 1 does not",
            self.check("# nothing\n")[1],
        )

    def test_a_credit_of_two_words_or_of_two_emulators_is_read_whole(self) -> None:
        for n, (credit, missing) in enumerate(
            {
                "Nestopia UE (GPL-2.0-or-later)": ["Nestopia"],
                "Mesen2 / puNES (GPL-2.0-or-later)": ["Mesen", "puNES"],
                "Mesen2, puNES and Nestopia UE (GPL)": ["Mesen", "Nestopia", "puNES"],
                "Mesen2 (MIT), unlike puNES": ["Mesen"],
            }.items()
        ):
            name = f"crates/x/src/c{n}.rs"
            self.put(name, f"// Provenance: the table is derived from {credit}.\nfn a() {{}}\n")
            self.assertEqual(
                [x for x in cs.miscredited(self.root) if x.startswith(f"{name}:")],
                [f"{name}: its header credits {e}, section 1 does not" for e in missing],
            )

    def test_a_disclaimer_in_the_header_is_not_the_credit_of_section_1(self) -> None:
        self.put(
            "crates/x/src/row.rs",
            "// Provenance: derived from puNES (GPL-2.0-or-later), not from FCEUX.\nfn a() {}\n",
        )
        self.assertIn(
            "crates/x/src/row.rs: section 1 credits FCEUX, its header does not",
            cs.miscredited(self.root),
        )

    def test_a_section_1_row_for_a_file_that_is_gone_is_reported(self) -> None:
        self.put("crates/x/src/row.rs", "// Provenance: from FCEUX (GPL).\nfn a() {}\n")
        self.assertIn(
            "crates/x/src/second.rs: section 1 names it, and there is no such file",
            cs.miscredited(self.root),
        )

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

    def test_a_type_named_only_in_a_comment_is_not_ours(self) -> None:
        self.put("crates/x/src/a.rs", "// like struct FooBar\n\n// Mesen2 `FooBar::DoIt`\n")
        self.assertEqual(self.found(), {("crates/x/src/a.rs", "Mesen")})

    def test_a_row_that_only_asks_settles_nothing(self) -> None:
        self.put("crates/x/src/asked.rs", "// ported from puNES\n")
        self.assertEqual(self.found(), {("crates/x/src/asked.rs", "puNES")})

    def test_check_fails_on_a_new_citation_and_says_not_to_delete_it(self) -> None:
        for name in ("row", "second", "tight"):  # the files section 1 names
            self.put(f"crates/x/src/{name}.rs", "// Provenance: from FCEUX (GPL).\nfn a() {}\n")
        self.put("crates/x/src/a.rs", "// ported from puNES\n")
        rc, out = self.check("# nothing\n")
        self.assertEqual(rc, 1)
        self.assertIn("crates/x/src/a.rs:1: [puNES]", out)
        self.assertIn("DO NOT reword or delete", out)
        self.assertEqual(self.check("crates/x/src/a.rs\tpuNES\topen\twhy\n")[0], 0)

    def test_check_fails_when_a_listed_citation_disappears(self) -> None:
        rc, out = self.check("crates/x/src/a.rs\tpuNES\topen\twhy\n")
        self.assertEqual(rc, 1)
        self.assertIn("never launder", out)

    def test_a_malformed_or_repeated_line_is_refused(self) -> None:
        line = "a.rs\tpuNES\topen\twhy\n"
        for text in ("a.rs\tpuNES\tfine\twhy\n", "a.rs\tpuNES\topen\t \n", line + line):
            with self.assertRaises(SystemExit):
                self.check(text)

    def test_every_open_line_is_in_section_9(self) -> None:
        record = (cs.ROOT / cs.RECORD).read_text(encoding="utf-8")
        asked = cs.open_rows(record)
        for (name, emu), kind in cs.read_reviewed(cs.REVIEWED).items():
            if kind == "open":
                self.assertIn((name, emu), asked)

    def test_an_open_row_names_both_the_file_and_the_emulator(self) -> None:
        self.assertEqual(
            cs.open_rows(RECORD + "\n## 10. Later\n\n| `b.rs` | FCEUX | not a question |\n"),
            {("crates/x/src/asked.rs", "puNES"), ("crates/x/src/half.rs", "MAME")},
        )


if __name__ == "__main__":
    unittest.main()
