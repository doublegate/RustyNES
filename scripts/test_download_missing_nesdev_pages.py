#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests for `download_missing_nesdev_pages.py` and `process_raw_nesdev_pages.py`.

Stdlib only, no network (``fetch`` is replaced), so this runs anywhere the
tool does:

    python3 scripts/test_download_missing_nesdev_pages.py

Each refusal case is one the PR #704 review found the first draft got wrong:
a retry into the same backup directory overwrote the original stale copy,
two titles naming the same file crashed after writing, and a backup
directory equal to the mirror destroyed the only copy.
"""

from __future__ import annotations

import contextlib
import datetime
import io
import json
import os
import sys
import tempfile
import unittest
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import download_missing_nesdev_pages as dl  # noqa: E402
import process_raw_nesdev_pages as raw  # noqa: E402
import restore_nesdev_wiki_image_links as links  # noqa: E402


def wiki_page(title: str, content: str = "NEW", redirect: str | None = None, **config: object) -> bytes:
    """A page as the live wiki sends it, reduced to what the scripts read."""
    values: dict[str, object] = {
        "wgCanonicalSpecialPageName": False,
        "wgPageName": title.replace(" ", "_"),
        "wgRevisionId": 24507,
        "wgArticleId": 45,
        "wgIsArticle": True,
        **config,
    }
    if redirect:
        values |= {"wgRedirectedFrom": title, "wgInternalRedirectTargetUrl": redirect}
    return (
        f"<!DOCTYPE html>\n<html><head><title>{title} - NESdev Wiki</title>"
        f"<script>RLCONF={json.dumps(values, separators=(',', ':'))};</script>"
        f'<meta property="og:url" content="https://www.nesdev.org/wiki/{title}"></head><body>'
        f'<div id="mw-content-text" class="mw-body-content">{content}'
        '<div class="printfooter">Retrieved</div></div>'
        '<div id="mw-normal-catlinks" class="mw-normal-catlinks"><a href="/wiki/Special:Categories">'
        'Categories</a>: <ul><li><a href="/wiki/Category:APU">APU</a></li></ul></div>'
        "<li> This page was last edited on 24 October 2026, at 17:36.</li></body></html>\n"
    ).encode()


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
            return self.responses.get(url, (200, wiki_page(url.rsplit("/", 1)[1])))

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
        self.assertTrue((self.mirror / "RAMBO_1.xhtml").read_bytes().startswith(b"<!DOCTYPE html>"))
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
        self.assertTrue((self.mirror / "CNROM.xhtml").read_bytes().startswith(b"<!DOCTYPE html>"))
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

    def test_a_200_that_is_no_page_keeps_the_old_copy(self) -> None:
        good = wiki_page("CNROM")
        for name, body in {
            "login or error page": b"<!DOCTYPE html><html><body>Please log in</body></html>",
            "cut off": good[: len(good) // 2],
            "special page": wiki_page("CNROM", wgIsArticle=False),
            "no such page": wiki_page("CNROM", wgArticleId=0),
        }.items():
            with self.subTest(name):
                (self.mirror / "CNROM.xhtml").write_bytes(b"OLDC")
                self.responses[f"{dl.NESDEV_BASE}/wiki/CNROM"] = (200, body)
                rc = self.run_main("--pages", "CNROM", "--backup-dir", str(self.backup))
                self.assertEqual(rc, 1)
                self.assertEqual((self.mirror / "CNROM.xhtml").read_bytes(), b"OLDC")

    def test_a_redirect_becomes_the_crawlers_small_page(self) -> None:
        url = f"{dl.NESDEV_BASE}/wiki/INES_Mapper_185"
        self.responses[url] = (200, wiki_page("INES Mapper 185", redirect="/wiki/CNROM#CHR_disable"))
        self.assertEqual(self.run_main("--pages", "INES Mapper 185"), 0)
        text = (self.mirror / "INES_Mapper_185.xhtml").read_text()
        self.assertIn('See <a href="CNROM.xhtml#CHR_disable">CNROM</a>.', text)
        self.assertEqual(dl.STUB_RE.search(text).group(1), "CNROM.xhtml")
        ET.fromstring(text)

    def test_a_redirect_to_a_redirect_names_its_target(self) -> None:
        body = wiki_page("Huang-1 pinout", redirect="/w/index.php?title=Huang_pinout&redirect=no")
        stub = dl.redirect_stub("Huang-1 pinout", body).decode()
        self.assertIn('See <a href="Huang_pinout.xhtml">Huang pinout</a>.', stub)

    def test_a_refusal_ends_the_run(self) -> None:
        def refuse(url: str) -> tuple[int, bytes]:
            self.calls.append(url)
            raise dl.StopFetching(f"HTTP 403 from {url}")

        dl.fetch = refuse
        self.assertEqual(self.run_main("--pages", "CNROM", "RAMBO-1"), 3)
        self.assertEqual(len(self.calls), 1)
        self.assertEqual(list(self.mirror.iterdir()), [])


class FetchTest(unittest.TestCase):
    """The real ``fetch`` over a fake opener and a fake clock."""

    URL = f"{dl.NESDEV_BASE}/wiki/CNROM"

    def setUp(self) -> None:
        self.saved = (dl._opener, dl.time, dl._last_request, dl._interval)
        self.now = 1000.0
        self.sent: list[tuple[float, str, str]] = []
        self.answers: list[tuple[int, dict[str, str]]] = []
        self.refuser = ""
        test = self

        class Clock:
            @staticmethod
            def monotonic() -> float:
                return test.now

            @staticmethod
            def sleep(seconds: float) -> None:
                test.now += seconds

        class Response(io.BytesIO):
            status = 200
            headers: dict[str, str] = {}

            def geturl(self) -> str:
                return test.sent[-1][1]

        class Opener:
            @staticmethod
            def open(req, timeout):  # noqa: ANN001, ANN205
                test.sent.append((test.now, req.full_url, req.get_header("User-agent")))
                status, headers = test.answers.pop(0) if test.answers else (200, {})
                if status != 200:
                    raise urllib.error.HTTPError(test.refuser or req.full_url, status, "", headers, io.BytesIO(b"no"))
                return Response(b"body")

        dl._opener, dl.time, dl._last_request = Opener, Clock, float("-inf")
        self.quiet = contextlib.redirect_stderr(io.StringIO())
        self.quiet.__enter__()

    def tearDown(self) -> None:
        self.quiet.__exit__(None, None, None)
        dl._opener, dl.time, dl._last_request, dl._interval = self.saved

    def test_a_redirect_off_the_allowed_addresses_is_not_a_network_error(self) -> None:
        class Opener:
            @staticmethod
            def open(req, timeout):  # noqa: ANN001, ANN205
                dl._CheckedRedirects().redirect_request(req, None, 302, "", {}, f"{dl.NESDEV_BASE}/w/index.php")

        dl._opener = Opener
        with self.assertRaisesRegex(dl.StopFetching, "redirects to an address"):
            dl.fetch(self.URL)

    def test_another_fault_of_an_answer_is_not_called_a_redirect(self) -> None:
        class Opener:
            @staticmethod
            def open(req, timeout):  # noqa: ANN001, ANN205
                raise ValueError("a header that cannot be read")

        dl._opener = Opener
        self.assertEqual(dl.fetch(self.URL), (0, b""))

    def test_only_page_addresses_are_requested(self) -> None:
        base = dl.NESDEV_BASE
        for url in (
            f"{base}/w/api.php?action=opensearch",
            f"{base}/w/index.php?title=CNROM",
            f"{base}/w/images/default/7/72/A.jpg",
            f"{base}/wiki/../w/api.php",
            f"{base}/wiki/%2e%2e/w/api.php",
            "http://www.nesdev.org/wiki/CNROM",
            "https://example.org/wiki/CNROM",
        ):
            with self.subTest(url), self.assertRaises(ValueError):
                dl.fetch(url)
        self.assertEqual(self.sent, [])

    def test_requests_are_paced_and_name_nobody(self) -> None:
        for _ in range(3):
            self.assertEqual(dl.fetch(self.URL), (200, b"body"))
        times = [t for t, _, _ in self.sent]
        self.assertEqual([b - a for a, b in zip(times, times[1:])], [1.5, 1.5])
        agent = self.sent[0][2]
        self.assertEqual(agent, "wiki-mirror-refresh/1.0 (personal offline copy; one request at a time)")

    def test_a_redirect_waits_like_any_request(self) -> None:
        handler = dl._CheckedRedirects()
        before = self.now
        request = urllib.request.Request(self.URL)
        handler.redirect_request(request, None, 302, "", {}, f"{dl.NESDEV_BASE}/wiki/Other")
        self.assertEqual(self.now - before, dl.MIN_INTERVAL)
        with self.assertRaises(ValueError):
            handler.redirect_request(request, None, 302, "", {}, "https://example.org/wiki/Other")

    def test_the_first_refusal_stops(self) -> None:
        for status in (401, 403, 429):
            with self.subTest(status):
                self.sent.clear()
                self.answers = [(status, {"Server": "x"})]
                with self.assertRaisesRegex(dl.StopFetching, f"HTTP {status} from {self.URL}") as cm:
                    dl.fetch(self.URL)
                self.assertIn("Server: x\n\nno", cm.exception.evidence)
                self.assertEqual(len(self.sent), 1)

    def test_a_refusal_names_the_address_that_refused(self) -> None:
        self.refuser = f"{dl.NESDEV_BASE}/wiki/Final"
        self.answers = [(403, {})]
        with self.assertRaises(dl.StopFetching) as cm:
            dl.fetch(self.URL)
        for text in (str(cm.exception), cm.exception.evidence):
            self.assertIn(f"{self.refuser} (redirected from {self.URL})", text)

    def test_an_overloaded_site_is_waited_for_then_left_alone(self) -> None:
        self.answers = [(503, {}), (503, {"Retry-After": "300"})]
        self.assertEqual(dl.fetch(self.URL), (200, b"body"))
        times = [t for t, _, _ in self.sent]
        self.assertEqual([b - a for a, b in zip(times, times[1:])], [60.0, 300.0])

        self.sent.clear()
        self.answers = [(503, {})] * 9
        with self.assertRaises(dl.StopFetching):
            dl.fetch(self.URL)
        self.assertEqual(len(self.sent), len(dl.BACKOFF_SECONDS) + 1)

    def test_a_very_long_retry_after_stops_at_once(self) -> None:
        self.answers = [(503, {"Retry-After": "86400"})]
        with self.assertRaises(dl.StopFetching):
            dl.fetch(self.URL)
        self.assertEqual(len(self.sent), 1)


class FakeWiki:
    """Listings and pages in the wiki's markup, two rows to a listing page."""

    def __init__(self) -> None:
        self.articles = {
            "New page": "10:00, 1 June 2026",
            "CNROM": "08:55, 8 December 2026",
            "Old page": "10:00, 1 January 2020",
        }
        self.redirects = {"INES Mapper 185": "CNROM", "INES Mapper 003": "CNROM"}
        self.others = ["Talk:MMC5", "User:A/B.c"]
        self.recent = ["Talk:MMC5"]
        self.files = {"Here it is.png": "10:00, 1 July 2026", "New.png": "11:00, 2 July 2026"}
        self.calls: list[str] = []
        self.refuse_after: int | None = None

    def fetch(self, url: str) -> tuple[int, bytes]:
        dl.check_allowed(url)
        if self.refuse_after is not None and len(self.calls) >= self.refuse_after:
            raise dl.StopFetching("HTTP 403")
        self.calls.append(url)
        path = dl.urllib.parse.unquote_plus(url.split("/wiki/")[1])
        name, _, query = path.partition("?")
        params = dict(p.split("=", 1) for p in query.split("&") if p)
        if not name.startswith("Special:"):
            title = name.replace("_", " ")
            goal = self.redirects.get(title)
            return 200, wiki_page(title, redirect=f"/wiki/{goal}" if goal else None)
        body = getattr(self, name.removeprefix("Special:"))(params)
        return 200, wiki_page(name, body, wgCanonicalSpecialPageName=name, wgIsArticle=False)

    def AncientPages(self, p: dict[str, str]) -> str:
        rows = list(self.articles.items())[int(p["offset"]) :][:2]
        return "".join(
            f'<li><bdi dir="ltr"><a href="/wiki/{t}" title="{t}">{t}</a></bdi> ({when})</li>'
            for t, when in rows
        )

    def AllPages(self, p: dict[str, str]) -> str:
        namespace = int(p["namespace"])
        titles = sorted(
            t
            for t in [*self.articles, *self.redirects, *self.others]
            if dl.namespace_of(t) == namespace and t >= p.get("from", "")
        )
        nav = ""
        if len(titles) > 2:
            start = titles[2].replace(" ", "+")
            nav = (
                f'<div class="mw-allpages-nav"><a href="/w/index.php?title=Special:AllPages&amp;'
                f'from={start}" title="Special:AllPages">Next page ({titles[2]})</a></div>'
            )
        return nav + "".join(
            '<li class="allpagesredirect"><a href="/wiki/x" class="mw-redirect" '
            f'title="{t}">{t}</a></li>'
            if t in self.redirects
            else f'<li><a href="/wiki/x" title="{t}">{t}</a></li>'
            for t in titles[:2]
        )

    def ListRedirects(self, p: dict[str, str]) -> str:
        return "".join(
            f'<li><bdi><a href="/w/index.php?title={a}&amp;redirect=no" title="{a}">{a}</a></bdi> → '
            f'<bdi><a href="/wiki/{b}" title="{b}">{b}</a></bdi></li>'
            for a, b in list(self.redirects.items())[int(p["offset"]) :][:2]
        )

    def RecentChanges(self, p: dict[str, str]) -> str:
        return "".join(f'<table data-target-page="{t}"></table>' for t in self.recent)

    def ListFiles(self, p: dict[str, str]) -> str:
        return "".join(
            f'<td class="TablePager_col_img_timestamp">{when}</td>\n'
            f'<td class="TablePager_col_img_name"><a href="/wiki/x" title="File:{t}">{t}</a></td>'
            for t, when in self.files.items()
        )


class ChangedSinceTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        root = Path(self._tmp.name)
        self.mirror = root / "nesdev_wiki"
        self.mirror.mkdir()
        self.backup = root / "backup"
        for name in ("CNROM", "Old_page", "Talk_MMC5", "User_A_B_c", "Deleted_page"):
            (self.mirror / f"{name}.xhtml").write_text(f"OLD {name}")
        stub = dl.redirect_stub("INES Mapper 185", wiki_page("INES Mapper 185", redirect="/wiki/CNROM"))
        (self.mirror / "INES_Mapper_185.xhtml").write_bytes(stub)
        (self.mirror / "Here_it_is.png").write_bytes(b"PNG")
        (self.mirror / "Special_AllPages.xhtml").write_text(
            '<nav class="allpages"><ul><li id="CNROM"><a href="CNROM.xhtml" title="CNROM">CNROM</a></li>'
            '<li id="Old_page"><a href="Old_page.xhtml" title="Old page">Old page</a></li></ul></nav>'
        )
        self.wiki = FakeWiki()
        self.saved = (dl.fetch, dl.LISTING_ROWS)
        dl.fetch, dl.LISTING_ROWS = self.wiki.fetch, 2

    def tearDown(self) -> None:
        dl.fetch, dl.LISTING_ROWS = self.saved
        self._tmp.cleanup()

    def run_main(self, *extra: str, since: str = "2026-05-22") -> tuple[int, str]:
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            rc = dl.main(
                ["--target", str(self.mirror), "--backup-dir", str(self.backup)]
                + ["--changed-since", since, *extra]
            )
        return rc, out.getvalue()

    def pages_fetched(self) -> set[str]:
        return {u.split("/wiki/")[1] for u in self.wiki.calls if "Special:" not in u}

    def test_what_changed_is_replaced_and_what_is_missing_is_added(self) -> None:
        rc, out = self.run_main()
        self.assertEqual(rc, 0, out)
        self.assertEqual(
            self.pages_fetched(),
            # INES Mapper 185 leads where it did, and nothing says whether to the same section.
            {"CNROM", "New_page", "INES_Mapper_003", "INES_Mapper_185", "Talk:MMC5", "User:A/B.c"},
        )
        self.assertEqual((self.backup / "CNROM.xhtml").read_text(), "OLD CNROM")
        self.assertIn("NEW", (self.mirror / "CNROM.xhtml").read_text())
        self.assertEqual((self.mirror / "Old_page.xhtml").read_text(), "OLD Old_page")
        self.assertEqual((self.mirror / "Deleted_page.xhtml").read_text(), "OLD Deleted_page")
        self.assertTrue(dl.STUB_RE.search((self.mirror / "INES_Mapper_003.xhtml").read_text()))
        index = (self.mirror / "Special_AllPages.xhtml").read_text()
        self.assertLess(index.index('id="New_page"'), index.index('id="Old_page"'))
        self.assertNotIn("Mapper_003", index)
        record = (self.mirror / "REFRESHED.md").read_text()
        self.assertIn("- `Deleted_page.xhtml`", record)
        self.assertIn("| CNROM | `CNROM.xhtml` | 2026-10-24 | refreshed |", record)
        self.assertIn("| Old page | `Old_page.xhtml` | 2020-01-01 | unchanged |", record)
        self.assertIn("- New.png (2026-07-02)", record)
        self.assertIn("## Images uploaded again since (1)\n\n- Here it is.png (2026-07-01)", record)

    def test_a_refusal_changes_nothing_and_the_next_run_goes_on(self) -> None:
        before = {p.name: p.read_bytes() for p in self.mirror.iterdir()}
        listings = len([1 for _ in self._listing_calls()])
        self.wiki.calls.clear()
        self.wiki.refuse_after = listings + 2
        rc, out = self.run_main()
        self.assertEqual(rc, 3)
        self.assertIn("HTTP 403", out)
        self.assertEqual({p.name: p.read_bytes() for p in self.mirror.iterdir()}, before)
        first = self.pages_fetched()
        self.assertEqual(len(first), 2)

        self.wiki.calls.clear()
        self.wiki.refuse_after = None
        self.assertEqual(self.run_main()[0], 0)
        self.assertFalse(first & self.pages_fetched())
        self.assertIn("NEW", (self.mirror / "CNROM.xhtml").read_text())

    def _listing_calls(self) -> list[str]:
        self.run_main("--dry-run")
        return list(self.wiki.calls)

    def test_a_refused_listing_changes_nothing(self) -> None:
        self.wiki.refuse_after = 0
        rc, _ = self.run_main()
        self.assertEqual(rc, 3)
        self.assertFalse(self.backup.exists())

    def test_half_a_listing_decides_nothing(self) -> None:
        whole = self.wiki.fetch
        for what, damage in {
            "cut off": lambda body: body[: len(body) // 2],
            "no content": lambda body: body.replace(b'id="mw-content-text"', b'id="x"'),
            "other markup": lambda body: body.replace(b"<li><", b"<li data-x><").replace(b"<li>", b"<li data-x>"),
        }.items():
            for special in ("AncientPages", "AllPages", "ListRedirects"):
                def fetch(url: str) -> tuple[int, bytes]:
                    status, body = whole(url)
                    return status, damage(body) if f"Special:{special}" in url else body
                dl.fetch = fetch
                with self.subTest(what, special=special):
                    rc, out = self.run_main("--dry-run")
                    self.assertEqual(rc, 3, out)

    def test_an_edited_redirect_is_fetched_for_its_section(self) -> None:
        # The listing says that it leads to the same page as before.
        self.assertNotIn("INES_Mapper_185", self.pages_wanted())
        self.wiki.recent = ["INES Mapper 185"]
        today = datetime.datetime.now(datetime.timezone.utc).date()
        dl.LISTING_ROWS = 3
        self.run_main(since=(today - datetime.timedelta(days=10)).isoformat())
        self.assertIn("INES_Mapper_185", self.pages_fetched())

    def pages_wanted(self) -> str:
        return self.run_main("--dry-run", "--refetch-limit", "1")[1]

    def test_a_staged_page_of_another_title_is_not_taken(self) -> None:
        listings = len([1 for _ in self._listing_calls()])
        self.wiki.calls.clear()
        self.wiki.refuse_after = listings + 2
        self.assertEqual(self.run_main()[0], 3)
        first = sorted(self.pages_fetched())
        (self.backup / "staged-titles" / f"{first[0]}.xhtml").write_text("Another title")
        self.wiki.calls.clear()
        self.wiki.refuse_after = None
        self.assertEqual(self.run_main()[0], 0)
        self.assertIn(first[0], self.pages_fetched())
        self.assertNotIn(first[1], self.pages_fetched())

    def test_the_words_of_the_footer_in_an_article_are_no_date(self) -> None:
        for text in (b"<p>last edited on 1 Foo 2020</p>", b"<li>last edited on 1 May 2020</li>"):
            self.assertIsNone(dl.last_edited(text.decode()))
        page = wiki_page("X", "<p>It was last edited on 1 Foo 2020.</p>").decode()
        self.assertEqual(dl.last_edited(page), "2026-10-24")

    def test_a_refused_listing_names_its_address(self) -> None:
        self.wiki.refuse_after = 0
        real = self.wiki.fetch

        def refuse(url: str) -> tuple[int, bytes]:
            try:
                return real(url)
            except dl.StopFetching:
                raise dl.StopFetching(f"HTTP 403 from {url}", "cf-ray: 1") from None

        dl.fetch = refuse
        rc, out = self.run_main()
        self.assertEqual(rc, 3)
        self.assertIn("HTTP 403 from https://www.nesdev.org/wiki/Special:AncientPages?", out)
        self.assertIn("cf-ray: 1", out)
        self.assertIn("--listing", out)

    def test_a_saved_listing_needs_no_special_page(self) -> None:
        listing = self.backup.parent / "listing.json"
        listing.write_text(
            json.dumps(
                {
                    "edits": {"New page": "2026-06-01T10:00:00", "Old page": "2020-01-01T10:00:00"},
                    "redirects": {"INES Mapper 003": "CNROM", "INES Mapper 185": "CNROM"},
                    "recent": ["Talk:MMC5"],
                }
            )
        )
        rc, out = self.run_main("--listing", str(listing))
        self.assertEqual(rc, 0, out)
        self.assertFalse([u for u in self.wiki.calls if "Special:" in u])
        self.assertEqual(self.pages_fetched(), {"New_page", "INES_Mapper_003", "Talk:MMC5"})
        record = (self.mirror / "REFRESHED.md").read_text()
        self.assertIn("## Not compared with the wiki", record)
        self.assertIn("- `CNROM.xhtml`", record)
        self.assertNotIn("no longer (or never) listed", record)

    def test_the_listings_a_run_read_can_be_given_to_the_next(self) -> None:
        self.assertEqual(self.run_main()[0], 0)
        first = self.pages_fetched()
        self.wiki.calls.clear()
        rc, out = self.run_main("--listing", str(self.backup / "listing.json"), "--dry-run")
        self.assertEqual((rc, self.wiki.calls), (0, []), out)
        self.assertIn("The wiki names", out)
        self.assertEqual(len(first), 6)

    def test_a_redirect_that_only_respells_a_title_leaves_the_page_alone(self) -> None:
        listing = self.backup.parent / "listing.json"
        listing.write_text(json.dumps({"redirects": {"Old-page": "Old page"}}))
        self.assertEqual(self.run_main("--listing", str(listing))[0], 0)
        self.assertEqual(self.pages_fetched(), set())

    def test_a_listing_that_does_not_say_what_changed_says_nothing(self) -> None:
        (self.mirror / "Talk_MMC5.xhtml").write_bytes(wiki_page("Talk:MMC5"))
        listing = self.backup.parent / "listing.json"
        for text, want in (('{"titles": {"Talk:MMC5": false}, "recent": []}', set()),
                           ('{"titles": {"Talk:MMC5": false}}', {"Talk:MMC5"})):  # fmt: skip
            listing.write_text(text)
            self.assertEqual(self.run_main("--listing", str(listing))[0], 0)
            self.assertEqual(self.pages_fetched(), want, text)

    def test_the_list_of_files_is_read_to_its_end(self) -> None:
        row = ('<td class="TablePager_col_img_timestamp">10:00, 1 July 2026</td>\n'
               '<td class="TablePager_col_img_name"><a href="/wiki/x" title="File:{}">x</a></td>')
        saved = dl.fetch_listing
        self.addCleanup(setattr, dl, "fetch_listing", saved)
        for quote in "'\"":
            pages = [row.format("A.png") + f"<a href={quote}/w/i?a=b&amp;offset=2026{quote} rel=next><b>Next page</b></a>",
                     row.format("B.png")]  # fmt: skip
            dl.fetch_listing = lambda *_a, **_k: pages.pop(0)  # noqa: B023
            self.assertEqual(set(dl.list_uploads()), {"A.png", "B.png"})
        for text in ('<div id="mw-content-text"><td class="TablePager_col_x">new markup</td>',
                     row.format("A.png") + "<a data-to='2'>Next page</a>"):  # fmt: skip
            dl.fetch_listing = lambda *_a, **_k: text  # noqa: B023
            with self.assertRaises(dl.StopFetching):
                dl.list_uploads()

    def test_a_bad_listing_is_refused(self) -> None:
        listing = self.backup.parent / "listing.json"
        for text in ("no json", "[]", '{"edits": []}', '{"edits": {"A": 1}}', '{"recent": ["Special:X"]}',
                     '{"titles": {" Special:AncientPages": false}}', '{"titles": {"special_:X": false}}',
                     '{"titles": {":Special:X": false}}', '{"recent": "Talk:A"}',
                     '{"edits": {"A": "May"}}', '{"redirects": {"A?b": "C"}}'):
            with self.subTest(text):
                listing.write_text(text)
                self.assertEqual(self.run_main("--listing", str(listing))[0], 2)
        self.assertEqual(self.wiki.calls, [])

    def test_a_challenge_page_ends_the_run_and_is_kept(self) -> None:
        real = self.wiki.fetch
        challenge = b"<!DOCTYPE html><html><title>Just a moment...</title></html>"
        dl.fetch = lambda url: real(url) if "Special:" in url else (200, challenge)
        rc, _ = self.run_main()
        self.assertEqual(rc, 3)
        self.assertIn("Just a moment", (self.backup / "refused.txt").read_text())
        self.assertEqual((self.mirror / "CNROM.xhtml").read_text(), "OLD CNROM")

    def test_dry_run_reads_only_listings(self) -> None:
        rc, out = self.run_main("--dry-run")
        self.assertEqual(rc, 0)
        self.assertEqual(self.pages_fetched(), set())
        self.assertIn("New_page.xhtml", out)
        self.assertFalse(self.backup.exists())

    def test_recent_changes_narrow_the_other_namespaces(self) -> None:
        today = datetime.datetime.now(datetime.timezone.utc).date()
        dl.LISTING_ROWS = 3
        rc, _ = self.run_main(since=(today - datetime.timedelta(days=10)).isoformat())
        self.assertEqual(rc, 0)
        self.assertIn("Talk:MMC5", self.pages_fetched())
        self.assertNotIn("User:A/B.c", self.pages_fetched())

    def test_a_large_namespace_is_reported_not_fetched(self) -> None:
        rc, _ = self.run_main("--refetch-limit", "0")
        self.assertEqual(rc, 0)
        self.assertNotIn("Talk:MMC5", self.pages_fetched())
        record = (self.mirror / "REFRESHED.md").read_text()
        self.assertIn("Not covered: Talk, User (too many pages", record)
        self.assertIn("## Not compared with the wiki (3)", record)  # with Deleted_page
        self.assertIn("- `Talk_MMC5.xhtml`\n", record)

    def test_an_old_backup_is_never_overwritten(self) -> None:
        self.backup.mkdir()
        (self.backup / "CNROM.xhtml").write_text("EARLIER")
        self.assertEqual(self.run_main()[0], 1)
        self.assertEqual((self.backup / "CNROM.xhtml").read_text(), "EARLIER")
        self.assertEqual((self.mirror / "CNROM.xhtml").read_text(), "OLD CNROM")

    def test_two_titles_with_one_filename_keep_the_page_already_held(self) -> None:
        (self.mirror / "A_B.xhtml").write_text(
            '<link rel="canonical" href="https://www.nesdev.org/wiki/A-B"/>'
        )
        names, left_out = dl.pick_filenames({"A B": False, "A-B": False, "A.B": True}, self.mirror)
        self.assertEqual(names, {"A_B.xhtml": "A-B"})
        self.assertEqual(left_out, [("A B", "A_B.xhtml"), ("A.B", "A_B.xhtml")])

    def test_usage_errors(self) -> None:
        for argv in (["--changed-since", "2026-05-22"], ["--changed-since", "May"]):
            with self.subTest(argv), self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                dl.main(["--target", str(self.mirror), *argv])
        self.assertEqual(self.run_main(since="2999-01-01")[0], 2)
        self.assertEqual(self.wiki.calls, [])


def crawled(title: str, content: str, revision: int | None) -> str:
    """A page as the first crawl left it: the revision id only in a cache comment."""
    cache = (
        f"\n<!-- Saved in parser cache with key nesdev_db-wiki_:pcache:idhash:1-0!canonical and "
        f"timestamp 20250407023236 and revision id {revision}.\n -->\n"
    )
    return (
        f'<?xml version="1.0" ?><html><head><link rel="canonical" '
        f'href="{dl.NESDEV_BASE}/wiki/{dl.urllib.parse.quote(title.replace(" ", "_"))}"/></head><body>'
        f'<h1>{title}</h1><div class="article">\n{content}{cache if revision else ""}</div></body></html>'
    )


class CompareHeldTest(unittest.TestCase):
    """``--compare-held``: no listing, the copy's own titles."""

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        root = Path(self._tmp.name)
        self.mirror = root / "nesdev_wiki"
        self.mirror.mkdir()
        self.backup = root / "backup"
        for title, content, revision in (
            ("Talk:Same", "<p>OLD same</p>", 24507),
            ("Talk:Edited", "<p>OLD words (revision id 24507).</p>", 100),
            ("Talk:No id", "<p>OLD</p>", None),
            ("User:A/B.c", "<p>OLD</p>", 100),
            ("File:Gone.png", "<p>OLD</p>", 100),
            ("CNROM", "<p>OLD</p>", 100),
            *((f"User:Left {i}", "<p>OLD</p>", 100) for i in range(dl.MAX_FAILURES_IN_A_ROW)),
        ):
            name = dl.title_to_local_filename(title)
            (self.mirror / name).write_text(crawled(title, content, revision))
        (self.mirror / "mediawikiwiki_Help_Contents.xhtml").write_text("another wiki's")
        (self.mirror / "Special_AllPages.xhtml").write_text("the copy's own")
        self.calls: list[str] = []
        self.refuse: str | None = None
        self.redirects: dict[str, str] = {}
        saved = dl.fetch
        self.addCleanup(setattr, dl, "fetch", saved)
        self.addCleanup(self._tmp.cleanup)
        dl.fetch = self.fetch

    def fetch(self, url: str) -> tuple[int, bytes]:
        title = dl.urllib.parse.unquote(url.split("/wiki/")[1]).replace("_", " ")
        if title == self.refuse:
            raise dl.StopFetching(f"HTTP 403 from {url}", "evidence")
        self.calls.append(title)
        if title == "File:Gone.png":
            return 404, b'"wgPageName"'
        if title.startswith("User:Left"):  # no error status, and no revision either
            why = "The user account is not registered." if title[-1] == "0" else dl.NO_PAGE_TEXT
            return 200, wiki_page(title, why, wgArticleId=0, wgRevisionId=0)
        # A page that only grew: the old words stand in it, unchanged.
        content = "<p>OLD</p><p>A new reply.</p>" if title == "Talk:No id" else "NEW"
        return 200, wiki_page(title, content, redirect=self.redirects.get(title))

    def run_main(self, *extra: str) -> tuple[int, str]:
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            rc = dl.main(["--target", str(self.mirror), "--backup-dir", str(self.backup), *extra])
        return rc, out.getvalue()

    def record(self) -> str:
        return (self.mirror / "REFRESHED.md").read_text()

    def test_each_page_is_told_apart(self) -> None:
        before = {p.name: p.read_bytes() for p in self.mirror.iterdir()}
        rc, out = self.run_main("--compare-held")
        self.assertEqual(rc, 0, out)
        self.assertEqual(len(self.calls), 11)
        self.assertFalse([t for t in self.calls if t.startswith("Special:")])
        changed = {n for n, b in before.items() if (self.mirror / n).read_bytes() != b}
        want = {"Talk_Edited.xhtml", "Talk_No_id.xhtml", "User_A_B_c.xhtml", "CNROM.xhtml"}
        self.assertEqual(changed, want)
        for name in want:
            self.assertEqual((self.backup / name).read_bytes(), before[name])
        today = datetime.datetime.now(datetime.timezone.utc).date()
        for row in (
            f"| Talk:Same | `Talk_Same.xhtml` | 2026-10-24 | unchanged | {today} |",
            f"| Talk:Edited | `Talk_Edited.xhtml` | 2026-10-24 | refreshed | {today} |",
            f"| File:Gone.png | `File_Gone_png.xhtml` | not known | gone | {today} |",
            f"| User:Left 0 | `User_Left_0.xhtml` | not known | gone | {today} |",
        ):
            self.assertIn(row, self.record())
        self.assertIn("## No longer on the wiki; kept (6)", self.record())
        self.assertNotIn("mediawikiwiki", self.record())

    def test_only_the_namespaces_asked_for(self) -> None:
        self.assertEqual(self.run_main("--compare-held", "User", "File")[0], 0)
        self.assertEqual(sorted(self.calls)[:2], ["File:Gone.png", "User:A/B.c"])
        self.assertEqual(len(self.calls), 7)
        self.assertIn("## Not compared with the wiki (4)", self.record())
        self.assertEqual(self.run_main("--compare-held", "Usr")[0], 2)

    def test_the_next_run_takes_what_was_left_and_what_is_old(self) -> None:
        self.run_main("--compare-held", "User", "File", "Article")
        self.calls.clear()
        self.run_main("--compare-held")
        self.assertEqual({t.partition(":")[0] for t in self.calls}, {"Talk"})
        self.assertIn("| User:A/B.c |", self.record())  # an earlier run's row stays
        self.calls.clear()
        self.run_main("--compare-held", "--compared-before", "2020-01-01")
        self.assertEqual(self.calls, [])
        self.backup = self.backup.with_name("later")
        self.run_main("--compare-held", "--compared-before", "2999-01-01")
        self.assertEqual(len(self.calls), 11)

    def test_a_record_without_days_is_dated_by_its_first_line(self) -> None:
        (self.mirror / "REFRESHED.md").write_text(
            "# When this copy was refreshed\n\n2026-12-29, by `x`.\n\n## Images the copy lacks (1)\n\n"
            "- A.pal (2026-07-07)\n\n## Every page\n\n| Page | File | Last edit | This refresh |\n"
            "|---|---|---|---|\n| CNROM | `CNROM.xhtml` | 2026-10-24 | refreshed |\n\n"
            "## Not compared with the wiki (1)\n\n- `Talk_Same.xhtml`\n"
        )
        self.assertEqual(self.run_main("--compare-held")[0], 0)
        self.assertNotIn("CNROM", self.calls)
        self.assertEqual(len(self.calls), 10)
        self.assertIn("| CNROM | `CNROM.xhtml` | 2026-10-24 | refreshed | 2026-12-29 |", self.record())
        self.assertIn("- A.pal (2026-07-07)", self.record())
        self.assertEqual(self.record().count("## Every page"), 1)
        self.assertIn("This refresh", (self.backup / "REFRESHED.md").read_text())

    def test_a_refusal_changes_nothing_and_the_next_run_goes_on(self) -> None:
        before = {p.name: p.read_bytes() for p in self.mirror.iterdir()}
        self.refuse = "Talk:Edited"
        self.assertEqual(self.run_main("--compare-held")[0], 3)
        self.assertEqual({p.name: p.read_bytes() for p in self.mirror.iterdir()}, before)
        self.assertEqual((self.backup / "refused.txt").read_text(), "evidence")
        self.refuse = None
        self.assertEqual(self.run_main("--compare-held")[0], 0)
        self.assertEqual(self.calls.count("CNROM"), 1)

    def test_a_page_whose_link_names_another_file_is_left_out(self) -> None:
        (self.mirror / "Odd.xhtml").write_text(crawled("Other", "x", 1))
        (self.mirror / "Bare.xhtml").write_text("no link")
        self.assertEqual(self.run_main("--compare-held")[0], 0)
        self.assertNotIn("Other", self.calls)
        self.assertIn("left out (2)\n\n- `Bare.xhtml`\n- `Odd.xhtml`", self.record())

    def test_a_palette_is_written_from_its_table(self) -> None:
        colours = [(i * 7919) & 0xFFFFFF for i in range(512)]
        table = "".join(
            f'<td style="border:0px;background-color:#{c:06X};color:#fff">${i % 64:02X}\n</td>'
            for i, c in enumerate(colours)
        )
        want = b"".join(c.to_bytes(3, "big") for c in colours)
        for title, content in (("File:New one.pal", table), ("File:Old.pal", table),
                               ("File:Short.pal", table[:-90]), ("File:Gone.pal", "")):  # fmt: skip
            (self.mirror / dl.title_to_local_filename(title)).write_text(crawled(title, content, 24507))
        (self.mirror / "Old.pal").write_bytes(b"old")
        self.assertEqual(self.run_main("--compare-held", "File")[0], 0)
        self.assertEqual((self.mirror / "New_one.pal").read_bytes(), want)
        self.assertEqual((self.mirror / "Old.pal").read_bytes(), want)
        self.assertEqual((self.backup / "Old.pal").read_bytes(), b"old")
        self.assertFalse((self.mirror / "Short.pal").exists())
        self.assertIn("- New_one.pal (added, 1536 bytes)", self.record())

    def test_the_revision_is_read_from_all_three_formats(self) -> None:
        live = wiki_page("CNROM").decode()
        for text in (live, raw.to_offline_page(live, "CNROM.xhtml"), crawled("CNROM", "x", 24507)):
            self.assertEqual(dl.held_revision(text), 24507)
        self.assertIsNone(dl.held_revision(crawled("CNROM", "(revision id 7)", None)))

    def test_a_saved_listing_keeps_what_was_compared_before(self) -> None:
        self.assertEqual(self.run_main("--compare-held", "User", "File")[0], 0)
        listing = self.backup.parent / "listing.json"
        listing.write_text('{"edits": {"CNROM": "2026-12-01T10:00:00"}, "recent": ["Talk:Gone"]}')
        self.assertEqual(self.run_main("--changed-since", "2026-11-01", "--listing", str(listing))[0], 0)
        self.assertIn("| User:A/B.c | `User_A_B_c.xhtml` | 2026-10-24 | refreshed |", self.record())
        self.assertIn("| CNROM | `CNROM.xhtml` | 2026-10-24 | refreshed |", self.record())
        self.assertIn("## Not compared with the wiki (3)", self.record())

    def test_a_page_without_a_revision_id_is_fetched_once(self) -> None:
        self.run_main("--compare-held", "Talk")
        self.assertIn("A new reply", (self.mirror / "Talk_No_id.xhtml").read_text())
        self.assertIn("| `Talk_No_id.xhtml` | 2026-10-24 | refreshed |", self.record())
        self.backup = self.backup.with_name("later")
        self.run_main("--compare-held", "Talk", "--compared-before", "2999-01-01")
        self.assertIn("| `Talk_No_id.xhtml` | 2026-10-24 | unchanged |", self.record())

    def test_an_old_row_that_says_nothing_is_no_comparison(self) -> None:
        """The old record called a page "unchanged" that failed, or that no list covered."""
        rows = "".join(f"| {t} | `{dl.title_to_local_filename(t)}` | not known | unchanged |\n"
                       for t in ("CNROM", "User:A/B.c", "Talk:Same", "Talk:Edited"))  # fmt: skip
        (self.mirror / "REFRESHED.md").write_text(
            "# When this copy was refreshed\n\n2026-12-29, by `x`.\n\n"
            "- Not covered: User, File (too many pages, no list of last edits).\n\n"
            "## Failed (1)\n\n- Talk_Edited.xhtml (HTTP 500) from https://x\n\n"
            "## Every page\n\n| Page | File | Last edit | This refresh |\n|---|---|---|---|\n" + rows
        )
        _, known = dl.read_record(self.mirror)
        self.assertEqual(set(known), {"CNROM.xhtml", "Talk_Same.xhtml"})
        self.run_main("--compare-held", "Talk", "User", "Article")
        self.assertTrue({"Talk:Edited", "User:A/B.c"} <= set(self.calls))
        self.assertFalse({"Talk:Same", "CNROM"} & set(self.calls))

    def test_a_page_that_became_a_redirect(self) -> None:
        self.redirects["Talk:Edited"] = "/wiki/Talk:Same"
        self.assertEqual(self.run_main("--compare-held", "Talk")[0], 0)
        self.assertTrue(dl.STUB_RE.search((self.mirror / "Talk_Edited.xhtml").read_text()))
        self.assertIn("| `Talk_Edited.xhtml` | redirect | refreshed |", self.record())

    def test_a_dry_run_and_a_run_with_nothing_to_do_write_nothing(self) -> None:
        before = {p.name: p.read_bytes() for p in self.mirror.iterdir()}
        rc, out = self.run_main("--compare-held", "User", "--dry-run")
        self.assertEqual((rc, self.calls), (0, []))
        self.assertIn("User_A_B_c.xhtml", out)
        self.assertEqual({p.name: p.read_bytes() for p in self.mirror.iterdir()}, before)
        self.assertEqual(self.run_main("--compare-held", "User")[0], 0)
        record = self.record()
        self.assertEqual(self.run_main("--compare-held", "User")[0], 0)
        self.assertEqual(self.record(), record)

    def test_an_old_copy_in_the_way_does_not_lose_the_record(self) -> None:
        """A page's and a palette's: what was done is recorded, and the rest is a failure."""
        table = "".join(f'<td style="background-color:#102030">${i % 64:02X}</td>' for i in range(512))
        (self.mirror / "File_Old_pal.xhtml").write_text(crawled("File:Old.pal", table, 24507))
        (self.mirror / "Old.pal").write_bytes(b"old")
        self.backup.mkdir()
        (self.backup / "Old.pal").write_bytes(b"older")
        (self.backup / "Talk_Edited.xhtml").write_text("older")
        rc, out = self.run_main("--compare-held")
        self.assertEqual(rc, 1, out)
        self.assertEqual((self.mirror / "Old.pal").read_bytes(), b"old")
        self.assertEqual((self.backup / "Old.pal").read_bytes(), b"older")
        self.assertIn("## Failed (2)", self.record())
        self.assertIn("- Old.pal (", self.record())
        self.assertIn("| CNROM | `CNROM.xhtml` | 2026-10-24 | refreshed |", self.record())
        self.assertIn("## Not compared with the wiki (1)\n\n- `Talk_Edited.xhtml`", self.record())

    def test_a_palette_is_a_file_page_and_its_namespace_was_asked_for(self) -> None:
        table = "".join(f'<td style="background-color:#102030">${i % 64:02X}</td>' for i in range(512))
        (self.mirror / "File_X_pal.xhtml").write_text(crawled("File X.pal", table, 24507))
        (self.mirror / "File_Y_pal.xhtml").write_text(crawled("File:Y.pal", table, 24507))
        self.assertEqual(self.run_main("--compare-held", "Talk")[0], 0)
        self.assertEqual(list(self.mirror.glob("*.pal")), [])
        self.assertEqual(self.run_main("--compare-held")[0], 0)
        self.assertEqual([p.name for p in self.mirror.glob("*.pal")], ["Y.pal"])

    def test_a_palette_just_written_is_not_called_missing(self) -> None:
        table = "".join(f'<td style="background-color:#102030">${i % 64:02X}</td>' for i in range(512))
        (self.mirror / "File_Y_pal.xhtml").write_text(crawled("File:Y.pal", table, 24507))
        listing = self.backup.parent / "listing.json"
        listing.write_text('{"recent": [], "uploads": {"Y.pal": "2026-07-07T10:00:00", "Z.png": "2026-07-07T10:00:00"}}')
        self.assertEqual(self.run_main("--changed-since", "2026-11-01", "--listing", str(listing))[0], 0)
        self.assertIn("## Images the copy lacks (1)\n\n- Z.png", self.record())
        self.assertIn("- Y.pal (added, 1536 bytes)", self.record())

    def test_usage_errors(self) -> None:
        for extra in (["--compare-held", "--pages", "CNROM"], ["--compared-before", "2026-01-01"],
                      ["--compare-held", "--report", "r.md"]):  # fmt: skip
            with self.subTest(extra), self.assertRaises(SystemExit):
                self.run_main(*extra)
        self.assertEqual(self.calls, [])


class OfflinePageTest(unittest.TestCase):
    CONTENT = (
        '<p>One<br>two &amp; &nbsp;three<p>four</i> <img src="/w/images/default/thumb/a/ab/Pic(1).png/300px-Pic(1).png"'
        ' srcset="/w/images/default/thumb/a/ab/Pic(1).png/600px-Pic(1).png 2x" alt="x">'
        '<img src="/w/images/default/a/ab/Absent.png"><a href="/wiki/Old_page#S">old</a>'
        '<a href="/wiki/Nowhere">new</a><script>track("</p>")</script><!-- a -- b --><pre>a < b\n  c</pre>'
    )

    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.mirror = Path(self._tmp.name)
        (self.mirror / "Pic(1).png").write_bytes(b"PNG")
        (self.mirror / "Old_page.xhtml").write_text('<?xml version="1.0" ?><html/>')
        self.page = self.mirror / "APU_DMC.xhtml"
        self.page.write_bytes(wiki_page("APU DMC", self.CONTENT))

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def process(self) -> int:
        with contextlib.redirect_stdout(io.StringIO()):
            return raw.main(["--target", str(self.mirror)])

    def test_the_page_opens_offline(self) -> None:
        with self.assertRaises(ET.ParseError):
            ET.parse(self.page)
        self.assertEqual(self.process(), 0)
        text = self.page.read_text()
        root = ET.fromstring(text)
        self.assertNotIn("srcset", text)
        self.assertNotIn("track(", text)
        self.assertNotIn("load.php", text)
        self.assertIn('src="Pic%281%29.png"', text)
        self.assertIn('src="https://www.nesdev.org/w/images/default/a/ab/Absent.png"', text)
        self.assertIn('href="Old_page.xhtml#S"', text)
        self.assertIn('href="https://www.nesdev.org/wiki/Nowhere"', text)
        self.assertIn("<h1>APU DMC</h1>", text)
        self.assertIn("24 October 2026, at 17:36 (revision id 24507)", text)
        self.assertIn("Categories: ", text)
        self.assertIn("a < b\n  c", "".join(root.itertext()))

    def test_an_entity_in_the_footer_does_not_break_the_page(self) -> None:
        text = self.page.read_text().replace("24 October 2026, at", "24&nbsp;October 2026 &amp; at")
        self.page.write_text(text)
        self.assertEqual(self.process(), 0)
        self.assertIn("24\xa0October 2026 & at", "".join(ET.fromstring(self.page.read_text()).itertext()))

    def test_a_picture_added_later_is_linked(self) -> None:
        self.process()
        before = self.page.read_text()
        (self.mirror / "Absent.png").write_bytes(b"PNG")
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(links.main(["--target", str(self.mirror), "--no-backup"]), 0)
        text = self.page.read_text()
        self.assertIn('src="Absent.png"', text)
        self.assertEqual(
            text, before.replace("https://www.nesdev.org/w/images/default/a/ab/Absent.png", "Absent.png")
        )

    def test_a_second_run_changes_nothing(self) -> None:
        self.process()
        once = self.page.read_bytes()
        self.assertEqual(self.process(), 0)
        self.assertEqual(self.page.read_bytes(), once)

    def test_a_page_without_an_article_is_reported(self) -> None:
        self.page.write_text("<!DOCTYPE html><html><head><title>x</title></head><body></body></html>")
        self.assertEqual(self.process(), 1)
        self.assertIn("<title>x</title>", self.page.read_text())


if __name__ == "__main__":
    unittest.main()
