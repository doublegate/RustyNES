#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for the ``--pages`` refresh mode of `download_missing_nesdev_pages.py`.

Stdlib only, no network (``fetch`` is replaced), so this runs anywhere the
tool does:

    python3 scripts/test_download_missing_nesdev_pages.py

Each refusal case is one the PR #704 review found the first draft got wrong:
a retry into the same backup directory overwrote the original stale copy,
two titles naming the same file crashed after writing, and a backup
directory equal to the mirror destroyed the only copy.
"""

from __future__ import annotations

import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import download_missing_nesdev_pages as dl  # noqa: E402


class RefreshPagesTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        root = Path(self._tmp.name)
        self.mirror = root / "nesdev_wiki"
        self.mirror.mkdir()
        self.backup = root / "backup"
        self.calls: list[str] = []
        self.responses: dict[str, tuple[int, bytes]] = {}
        self._real_fetch = dl.fetch

        def fake_fetch(url: str) -> tuple[int, bytes]:
            self.calls.append(url)
            return self.responses.get(url, (200, b"NEW:" + url.encode()))

        dl.fetch = fake_fetch

    def tearDown(self) -> None:
        dl.fetch = self._real_fetch
        self._tmp.cleanup()

    def run_main(self, *extra: str) -> int:
        return dl.main(["--target", str(self.mirror), "--delay-ms", "0", *extra])

    def test_filename_transform_matches_the_crawler(self) -> None:
        self.assertEqual(dl.title_to_local_filename("NES 2.0 Mapper 552"), "NES_2_0_Mapper_552.xhtml")
        self.assertEqual(
            dl.title_to_local_filename("User:TakuikaNinja/FDS Registers"),
            "User_TakuikaNinja_FDS_Registers.xhtml",
        )
        self.assertEqual(dl.title_to_local_filename("../etc/passwd"), "___etc_passwd.xhtml")

    def test_refresh_backs_up_then_replaces(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        rc = self.run_main("--pages", "RAMBO-1", "--backup-dir", str(self.backup))
        self.assertEqual(rc, 0)
        self.assertEqual((self.backup / "RAMBO_1.xhtml").read_bytes(), b"OLD")
        self.assertTrue((self.mirror / "RAMBO_1.xhtml").read_bytes().startswith(b"NEW:"))
        self.assertFalse(list(self.mirror.glob(".*.tmp")))

    def test_existing_page_needs_a_backup_dir(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        self.assertEqual(self.run_main("--pages", "RAMBO-1"), 2)
        self.assertEqual(self.calls, [])

    def test_retry_into_same_backup_dir_is_refused(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        self.assertEqual(self.run_main("--pages", "RAMBO-1", "--backup-dir", str(self.backup)), 0)
        self.calls.clear()
        rc = self.run_main("--pages", "RAMBO-1", "--backup-dir", str(self.backup))
        self.assertEqual(rc, 2)
        self.assertEqual(self.calls, [])
        self.assertEqual((self.backup / "RAMBO_1.xhtml").read_bytes(), b"OLD")

    def test_colliding_titles_are_refused_before_any_write(self) -> None:
        rc = self.run_main("--pages", "RAMBO-1", "RAMBO 1")
        self.assertEqual(rc, 2)
        self.assertEqual(self.calls, [])
        self.assertFalse((self.mirror / "RAMBO_1.xhtml").exists())

    def test_backup_dir_equal_to_mirror_is_refused(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        rc = self.run_main("--pages", "RAMBO-1", "--backup-dir", str(self.mirror))
        self.assertEqual(rc, 2)
        self.assertEqual((self.mirror / "RAMBO_1.xhtml").read_bytes(), b"OLD")

    def test_backup_dir_that_is_a_file_is_refused(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        self.backup.write_text("not a directory")
        self.assertEqual(self.run_main("--pages", "RAMBO-1", "--backup-dir", str(self.backup)), 2)

    def test_non_200_and_empty_bodies_keep_the_old_copy(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        (self.mirror / "CNROM.xhtml").write_bytes(b"OLDC")
        self.responses[f"{dl.NESDEV_BASE}/wiki/RAMBO-1"] = (404, b"redlink")
        self.responses[f"{dl.NESDEV_BASE}/wiki/CNROM"] = (200, b"")
        rc = self.run_main("--pages", "RAMBO-1", "CNROM", "--backup-dir", str(self.backup))
        self.assertEqual(rc, 1)
        self.assertEqual((self.mirror / "RAMBO_1.xhtml").read_bytes(), b"OLD")
        self.assertEqual((self.mirror / "CNROM.xhtml").read_bytes(), b"OLDC")

    def test_new_page_needs_no_backup_dir(self) -> None:
        rc = self.run_main("--pages", "NES 2.0 Mapper 552")
        self.assertEqual(rc, 0)
        self.assertTrue((self.mirror / "NES_2_0_Mapper_552.xhtml").exists())
        self.assertEqual(self.calls, [f"{dl.NESDEV_BASE}/wiki/NES_2.0_Mapper_552"])

    def test_empty_and_traversing_titles_are_refused(self) -> None:
        for bad in ("   ", "../etc/passwd", "/w/index.php", "User:a/../b", ".", "A#b", "A?x=1"):
            with self.subTest(title=bad):
                self.assertEqual(self.run_main("--pages", bad), 2)
        self.assertEqual(self.calls, [])

    def test_backup_dir_inside_mirror_is_refused(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        rc = self.run_main("--pages", "RAMBO-1", "--backup-dir", str(self.mirror / "old"))
        self.assertEqual(rc, 2)
        self.assertEqual(self.calls, [])

    def test_backup_dir_is_validated_even_for_new_pages(self) -> None:
        rc = self.run_main("--pages", "CNROM", "--backup-dir", str(self.mirror / "old"))
        self.assertEqual(rc, 2)
        self.assertEqual(self.calls, [])

    @unittest.skipIf(sys.platform == "win32", "POSIX permission bits")
    def test_written_page_has_the_umask_mode(self) -> None:
        umask = os.umask(0o022)
        try:
            self.assertEqual(self.run_main("--pages", "CNROM"), 0)
        finally:
            os.umask(umask)
        self.assertEqual((self.mirror / "CNROM.xhtml").stat().st_mode & 0o777, 0o644)

    def test_backup_dir_without_pages_is_a_usage_error(self) -> None:
        with self.assertRaises(SystemExit) as cm:
            self.run_main("--backup-dir", str(self.backup))
        self.assertEqual(cm.exception.code, 2)

    def test_failures_write_no_backup(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        self.responses[f"{dl.NESDEV_BASE}/wiki/RAMBO-1"] = (500, b"")
        rc = self.run_main("--pages", "RAMBO-1", "--backup-dir", str(self.backup))
        self.assertEqual(rc, 1)
        self.assertEqual(list(self.backup.iterdir()), [])

    def test_report_is_written(self) -> None:
        report = self.backup.parent / "report.md"
        self.assertEqual(self.run_main("--pages", "CNROM", "--report", str(report)), 0)
        self.assertIn("added `CNROM.xhtml`", report.read_text())

    def test_dry_run_writes_nothing(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        rc = self.run_main("--pages", "RAMBO-1", "--backup-dir", str(self.backup), "--dry-run")
        self.assertEqual(rc, 0)
        self.assertEqual(self.calls, [])
        self.assertFalse(self.backup.exists())

    # v3.7.4 audit of #704's final Antigravity round.

    def test_control_characters_in_titles_are_refused(self) -> None:
        for bad in ("RAMBO\n1", "A\tB", "A\x00B", "A\x7fB", "CNROM\n", "\tCNROM"):
            with self.subTest(title=bad):
                self.assertEqual(self.run_main("--pages", bad), 2)
        self.assertEqual(self.calls, [])

    def test_a_backup_clash_for_a_page_not_yet_on_disk_is_refused(self) -> None:
        # The page is new now, but if it appeared during the run its backup
        # would overwrite this earlier stale copy.
        self.backup.mkdir()
        (self.backup / "CNROM.xhtml").write_bytes(b"EARLIER")
        rc = self.run_main("--pages", "CNROM", "--backup-dir", str(self.backup))
        self.assertEqual(rc, 2)
        self.assertEqual(self.calls, [])
        self.assertEqual((self.backup / "CNROM.xhtml").read_bytes(), b"EARLIER")

    def test_a_backup_that_appears_during_the_run_is_not_overwritten(self) -> None:
        (self.mirror / "RAMBO_1.xhtml").write_bytes(b"OLD")
        real = dl.fetch

        planted = False

        def racing_fetch(url: str) -> tuple[int, bytes]:
            # Something else writes the backup between preflight and write,
            # exactly once: a rewrite on a later fetch could hide an overwrite
            # or a deletion.
            nonlocal planted
            if not planted:
                (self.backup / "RAMBO_1.xhtml").write_bytes(b"RACE")
                planted = True
            return real(url)

        dl.fetch = racing_fetch
        (self.mirror / "CNROM.xhtml").write_bytes(b"OLDC")
        report = self.backup.parent / "report.md"
        rc = self.run_main(
            "--pages", "RAMBO-1", "CNROM", "--backup-dir", str(self.backup), "--report", str(report)
        )
        self.assertEqual(rc, 1)
        self.assertEqual((self.backup / "RAMBO_1.xhtml").read_bytes(), b"RACE")
        self.assertEqual((self.mirror / "RAMBO_1.xhtml").read_bytes(), b"OLD")
        # The run goes on past the clash, and the report is still written.
        self.assertTrue((self.mirror / "CNROM.xhtml").read_bytes().startswith(b"NEW:"))
        self.assertIn("FAILED RAMBO_1.xhtml", report.read_text())

    @unittest.skipIf(sys.platform == "win32", "symlinks need privileges on Windows")
    def test_a_report_symlink_loop_is_refused_before_any_request(self) -> None:
        loop = self.backup.parent / "loop.md"
        loop.symlink_to(loop)
        self.assertEqual(self.run_main("--pages", "CNROM", "--report", str(loop)), 2)
        self.assertEqual(self.calls, [])

    @unittest.skipIf(sys.platform == "win32", "symlinks need privileges on Windows")
    def test_a_dangling_symlink_backup_counts_as_taken(self) -> None:
        self.backup.mkdir()
        (self.backup / "CNROM.xhtml").symlink_to(self.backup / "nowhere")
        rc = self.run_main("--pages", "CNROM", "--backup-dir", str(self.backup))
        self.assertEqual(rc, 2)
        self.assertEqual(self.calls, [])

    @unittest.skipIf(sys.platform == "win32", "Win32 collapses `missing\\..` before the filesystem")
    def test_a_report_under_a_missing_directory_and_dotdot_is_refused(self) -> None:
        report = self.backup.parent / "missing" / ".." / "r.md"
        self.assertEqual(self.run_main("--pages", "CNROM", "--report", str(report)), 2)
        self.assertEqual(self.calls, [])

    def test_a_report_that_only_passes_through_the_mirror_is_accepted(self) -> None:
        report = self.mirror / ".." / "r.md"
        self.assertEqual(self.run_main("--pages", "CNROM", "--report", str(report)), 0)
        self.assertTrue((self.mirror.parent / "r.md").exists())

    @unittest.skipIf(sys.platform == "win32", "symlinks need privileges on Windows")
    def test_a_report_reached_through_a_link_into_the_mirror_is_refused(self) -> None:
        (self.mirror / "sub").mkdir()
        link = self.backup.parent / "into-mirror"
        link.symlink_to(self.mirror / "sub")
        rc = self.run_main("--pages", "CNROM", "--report", f"{link}/../r.md")
        self.assertEqual(rc, 2)
        self.assertEqual(self.calls, [])

    @unittest.skipIf(sys.platform == "win32", "symlinks need privileges on Windows")
    def test_a_report_symlink_inside_the_mirror_is_refused(self) -> None:
        outside = self.backup.parent / "elsewhere.md"
        link = self.mirror / "r.md"
        link.symlink_to(outside)
        self.assertEqual(self.run_main("--pages", "CNROM", "--report", str(link)), 2)
        self.assertEqual(self.calls, [])

    @unittest.skipIf(sys.platform == "win32" or os.geteuid() == 0, "POSIX permissions")
    def test_a_read_only_report_directory_is_refused(self) -> None:
        ro = self.backup.parent / "ro"
        ro.mkdir()
        ro.chmod(0o500)
        try:
            self.assertEqual(self.run_main("--pages", "CNROM", "--report", str(ro / "r.md")), 2)
        finally:
            ro.chmod(0o700)
        self.assertEqual(self.calls, [])

    @unittest.skipIf(sys.platform == "win32" or os.geteuid() == 0, "POSIX permissions")
    def test_a_writable_report_in_a_read_only_directory_is_accepted(self) -> None:
        ro = self.backup.parent / "ro2"
        ro.mkdir()
        report = ro / "r.md"
        report.write_text("old")
        ro.chmod(0o500)
        try:
            self.assertEqual(self.run_main("--pages", "CNROM", "--report", str(report)), 0)
            self.assertIn("added `CNROM.xhtml`", report.read_text())
        finally:
            ro.chmod(0o700)

    def test_a_report_in_the_backup_dir_this_run_creates_is_accepted(self) -> None:
        (self.mirror / "CNROM.xhtml").write_bytes(b"OLDC")
        report = self.backup / "report.md"
        rc = self.run_main(
            "--pages", "CNROM", "--backup-dir", str(self.backup), "--report", str(report)
        )
        self.assertEqual(rc, 0)
        self.assertEqual((self.backup / "CNROM.xhtml").read_bytes(), b"OLDC")
        self.assertIn("refreshed `CNROM.xhtml`", report.read_text())

    def test_a_report_named_like_a_planned_backup_is_refused(self) -> None:
        (self.mirror / "CNROM.xhtml").write_bytes(b"OLDC")
        report = self.backup / "CNROM.xhtml"
        rc = self.run_main(
            "--pages", "CNROM", "--backup-dir", str(self.backup), "--report", str(report)
        )
        self.assertEqual(rc, 2)
        self.assertEqual(self.calls, [])

    def test_an_unusable_report_path_is_refused_before_any_request(self) -> None:
        for report in (self.backup.parent / "missing" / "r.md", self.mirror / "r.md", self.mirror):
            with self.subTest(report=str(report)):
                self.assertEqual(self.run_main("--pages", "CNROM", "--report", str(report)), 2)
        self.assertEqual(self.calls, [])
        self.assertFalse((self.mirror / "CNROM.xhtml").exists())


if __name__ == "__main__":
    unittest.main()
