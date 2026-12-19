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

import os
import sys
import unittest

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

    def test_every_table_key_is_reachable(self) -> None:
        for board, mapper in coverage.UNIF_BOARD_MAP.items():
            self.assertEqual(coverage.unif_mapper(board), mapper, board)


if __name__ == "__main__":
    unittest.main()
