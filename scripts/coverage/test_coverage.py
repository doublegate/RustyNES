#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for the UNIF board-name lookup of `coverage.py`.

Stdlib only; reads no ROM and writes nothing:

    python3 scripts/coverage/test_coverage.py

The table holds bare names, while a dump's `MAPR` chunk carries a
vendor prefix and any case. The PR #775 review found the scanner looked the raw
name up, so a file named exactly as the wiki writes it was reported as unknown.
"""

from __future__ import annotations

import contextlib
import io
import os
import re
import struct
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import coverage  # noqa: E402  (the path is set just above)


class UnifMapper(unittest.TestCase):
    def test_prefix_and_case_are_dropped(self) -> None:
        for board, mapper in [
            ("BMC-T-262", 265),
            ("T-262", 265),
            ("BMC-Ghostbusters63in1", 226),
            ("BTL-MARIO1-MALEE2", 55),
            ("UNL-8237A", 215),
            ("DREAMTECH01", 521),
            ("NES-NROM-128", 0),
            ("BMC-WS \0", 332),
        ]:
            self.assertEqual(coverage.unif_mapper(board), mapper, board)

    def test_unknown_names_stay_unknown(self) -> None:
        for board in ("", "BMC-", "BMC-NOT-A-BOARD", "XXX-T-262"):
            self.assertIsNone(coverage.unif_mapper(board), board)

    def test_the_table_is_the_emulators(self) -> None:
        """Every name and number is the one in `unif.rs`, and none is missing."""
        path = os.path.join(coverage.REPO, "crates/rustynes-mappers/src/unif.rs")
        with open(path, encoding="utf-8") as f:
            source = f.read()
        body = source.split("fn lookup_board(", 1)[1].split("\n}\n", 1)[0]
        body = re.sub(r"//.*", "", body)
        arms = re.findall(r'((?:"[^"]+"[\s|]*)+)=>\s*\{?\s*(\d+)', body)
        emulator = {
            name: int(mapper) for names, mapper in arms for name in re.findall(r'"([^"]+)"', names)
        }
        # Nothing in the function escaped the pattern above.
        self.assertEqual(len(emulator), body.count('"') // 2)
        tool = {name.upper(): mapper for name, mapper in coverage.UNIF_BOARD_MAP.items()}
        self.assertEqual(tool, emulator)

    def test_every_table_key_is_reachable(self) -> None:
        for board, mapper in coverage.UNIF_BOARD_MAP.items():
            self.assertEqual(coverage.unif_mapper(board), mapper, board)


def unif_image(board: str) -> bytes:
    """The smallest UNIF file that names `board`."""
    name = board.encode() + b"\0"
    return b"UNIF" + bytes(28) + b"MAPR" + struct.pack("<I", len(name)) + name


class StageOne(unittest.TestCase):
    """`_stage_one` reads the mapper number from the kind of file it was given."""

    def stage(self, file_name: str, data: bytes, mapper: int) -> tuple[bool, list[str]]:
        """Stage one file; the result and the names in the destination."""
        with tempfile.TemporaryDirectory() as tmp:
            src = os.path.join(tmp, file_name)
            dest = os.path.join(tmp, "dest")
            os.mkdir(dest)
            with open(src, "wb") as f:
                f.write(data)
            with (
                mock.patch.dict(coverage._PATH_CACHE, {file_name: src}, clear=True),
                contextlib.redirect_stdout(io.StringIO()),
            ):
                ok = coverage._stage_one({"name": file_name}, mapper, dest, True)
            for staged in os.listdir(dest):
                with open(os.path.join(dest, staged), "rb") as f:
                    self.assertEqual(f.read(), data, "copied as it is")
            return ok, os.listdir(dest)

    def test_a_unif_file_is_checked_by_its_board_name(self) -> None:
        image = unif_image("BMC-T-262")
        self.assertEqual(self.stage("a.unf", image, 265), (True, ["a.unf"]))
        self.assertEqual(self.stage("a.unif", image, 265), (True, ["a.unf"]))
        self.assertEqual(self.stage("a.unf", image, 264), (False, []))
        self.assertEqual(self.stage("a.unf", unif_image("NOT-A-BOARD"), 265), (False, []))

    def test_an_ines_file_is_checked_by_its_header(self) -> None:
        image = b"NES\x1a\x01\x01\x10\x00" + bytes(8)
        self.assertEqual(self.stage("a.nes", image, 1), (True, ["a.nes"]))
        self.assertEqual(self.stage("a.nes", image, 2), (False, []))

    def test_neither_kind_is_refused(self) -> None:
        self.assertEqual(self.stage("a.nes", bytes(64), 0), (False, []))


class UnifPicks(unittest.TestCase):
    def test_two_records_for_one_destination_count_once(self) -> None:
        records = [{"name": "Game.unf"}, {"name": "Game.unif"}, {"name": "Other.unf"}]
        index = {"unif": {"BMC-T-262": records[:2], "T-262": records[2:]}}
        picks = coverage._unif_picks_for(index, 265, 2)
        self.assertEqual([r["name"] for r in picks], ["Game.unf", "Other.unf"])
        self.assertEqual(len(coverage._unif_picks_for(index, 265, 3)), 2)


if __name__ == "__main__":
    unittest.main()
