# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""The test server serves its build and nothing else on the machine.

Any local program, and any page open in a browser, can reach its port while a test runs. No
browser and no Playwright needed:

    python3 -B tests/web/test_harness.py
"""

from __future__ import annotations

import http.client
import tempfile
import unittest
from pathlib import Path

import harness

OUTSIDE = b"a file next to the build"


class ServesOnlyTheBuild(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="rustynes-web-")
        self.root = Path(self.tmp.name).resolve()
        self.outside = self.root / "outside.txt"
        self.outside.write_bytes(OUTSIDE)
        self.build = self.root / "build"
        (self.build / "sub").mkdir(parents=True)
        (self.build / "index.html").write_bytes(b"the page")
        (self.build / "sub" / "a b.txt").write_bytes(b"a file")
        (self.build / "link.txt").symlink_to(self.outside)
        for folder, index in (("one", "index.html"), ("two", "index.htm")):
            (self.build / folder).mkdir()
            (self.build / folder / index).symlink_to(self.outside)
        (self.build / "inside.txt").symlink_to(self.build / "index.html")
        self.sites: list[harness.Site] = []

    def tearDown(self) -> None:
        for site in self.sites:
            site.close()
        self.tmp.cleanup()

    def get(self, path: str, prefix: str = "/RustyNES/", host: str | None = None) -> tuple:
        """Status and body for `path` exactly as written: http.client sends it as it is, while
        urllib and browsers take `..` out first."""
        site = harness.Site(harness.Build(self.build, prefix, ""))
        self.sites.append(site)
        port = site.server.server_address[1]
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
        try:
            c.putrequest("GET", path, skip_host=True)
            if host != "":
                c.putheader("Host", (host or "127.0.0.1:{port}").format(port=port))
            c.endheaders()
            r = c.getresponse()
            return r.status, r.read()
        finally:
            c.close()

    def test_the_builds_files_are_served(self) -> None:
        for prefix in ("/RustyNES/", "/"):
            for name, body in (
                ("", b"the page"),
                ("index.html?x=1", b"the page"),
                ("sub/a%20b.txt", b"a file"),
                ("inside.txt", b"the page"),
            ):
                self.assertEqual(self.get(prefix + name, prefix), (200, body), prefix + name)

    def test_a_path_without_the_prefix_is_not_found(self) -> None:
        for path in (str(self.outside), "/index.html", "/", "/RustyNES", "/etc/passwd"):
            self.assertEqual(self.get(path)[0], 404, path)

    def test_no_path_leads_out_of_the_build(self) -> None:
        outside = str(self.outside)
        up = "../outside.txt"
        for prefix in ("/RustyNES/", "/"):
            for tail in (
                outside,  # after the prefix's own slash: a double one, an absolute path
                outside.replace("/", "%2f"),
                up,
                up.replace("../", "%2e%2e%2f"),
                f"sub/../{up}",
                f"sub/%2e%2e/%2e%2e/{self.outside.name}",
                "link.txt",  # a symlink that leaves the folder
                "one/",  # a folder whose index leaves it
                "two/",
                "index.html%00",
                "sub/",  # nor is a folder listed
            ):
                status, body = self.get(prefix + tail, prefix)
                self.assertEqual(status, 404, prefix + tail)
                self.assertNotIn(OUTSIDE, body, prefix + tail)

    def test_only_a_request_to_this_machine_by_name_is_answered(self) -> None:
        # A page elsewhere can point its own host name at 127.0.0.1 and read the answers as its own.
        page = "/RustyNES/index.html"
        for host in ("127.0.0.1:{port}", "localhost:{port}"):
            self.assertEqual(self.get(page, host=host)[0], 200, host)
        for host in (
            "example.com:{port}",
            "127.0.0.1",
            "localhost:1",
            "127.0.0.1.example:{port}",
            "",
        ):
            self.assertEqual(self.get(page, host=host)[0], 403, host)

    def test_it_listens_on_the_loopback_address_only(self) -> None:
        self.get("/RustyNES/")
        self.assertEqual(self.sites[0].server.server_address[0], "127.0.0.1")


if __name__ == "__main__":
    unittest.main(verbosity=2)
