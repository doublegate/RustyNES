# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""The example RetroAchievements proxy sends requests to its upstream's one address only.

Raw requests, since a browser or urllib would tidy the address first. Nothing leaves the machine:
every host name resolves to a local server here, and each name asked for is noted.

    python3 -B scripts/cheevos/test_auth_proxy_stub.py
"""

from __future__ import annotations

import http.client
import json
import socket
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

# Without a developer's http_proxy, which urllib would read here.
with mock.patch.dict("os.environ", clear=True):
    import auth_proxy_stub as stub  # noqa: E402  (the path is set just above)

UPSTREAM = "upstream.example"
ORIGIN = "https://page.example"
MAX_BODY = 64 * 1024  # as services/hosted/src/ra.ts
FORM = b"r=login2&u=someone"


class Proxy(unittest.TestCase):
    def setUp(self) -> None:
        test = self
        self.names: list[str] = []  # the hosts looked up
        self.seen: list[tuple] = []  # what arrived there
        self.answer: tuple[int, dict, bytes] = (200, {}, b'{"Success":true}')

        class Everywhere(BaseHTTPRequestHandler):
            def do_POST(self) -> None:
                body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
                test.seen.append((self.headers["Host"], self.path, self.headers, body))
                status, headers, payload = test.answer
                self.send_response(status)
                for name, value in headers.items():
                    self.send_header(name, value)
                self.end_headers()
                self.wfile.write(payload)

            do_GET = do_POST

            def log_message(self, *_args) -> None:
                pass

        self.elsewhere = self.serve(Everywhere)
        real = socket.getaddrinfo

        def lookup(host, port, *args, **kw):
            if host == "127.0.0.1":
                return real(host, port, *args, **kw)
            test.names.append(host)
            return real("127.0.0.1", self.elsewhere, *args, **kw)

        with mock.patch.dict("os.environ", clear=True):
            cfg = stub.Config(
                {"proxy": {"upstream": f"http://{UPSTREAM}/", "allowed_origins": [ORIGIN]}}
            )
        patch = mock.patch("socket.getaddrinfo", lookup)
        patch.start()
        self.addCleanup(patch.stop)
        self.port = self.serve(stub.make_handler(cfg))

    def serve(self, handler) -> int:
        server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
        server.daemon_threads = True
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, args=(0.02,), daemon=True).start()
        return server.server_address[1]

    def ask(self, target: str, body: bytes = FORM, method: str = "POST", **headers) -> tuple:
        # The target as it stands: http.client refuses some of these.
        head = {"Host": "proxy", "Origin": ORIGIN, "Content-Length": len(body), **headers}
        lines = [f"{method} {target} HTTP/1.1", *(f"{k}: {v}" for k, v in head.items()), "", ""]
        with socket.socket() as s:
            s.settimeout(10)
            s.connect(("127.0.0.1", self.port))
            s.sendall("\r\n".join(lines).encode() + body)
            r = http.client.HTTPResponse(s, method=method)
            r.begin()
            return r.status, r.headers, r.read()

    def test_a_normal_request_is_forwarded_with_our_name(self) -> None:
        status, headers, body = self.ask(
            "/dorequest.php", **{"Content-Type": "application/x-www-form-urlencoded"}
        )
        self.assertEqual((status, body), (200, b'{"Success":true}'))
        self.assertEqual(headers["Access-Control-Allow-Origin"], ORIGIN)
        [(host, path, sent, form)] = self.seen
        self.assertEqual((host, path, form), (UPSTREAM, "/dorequest.php", FORM))
        self.assertTrue(sent["User-Agent"].startswith("RustyNES/"))
        self.assertEqual(sent["Content-Type"], "application/x-www-form-urlencoded")

    def test_no_other_target_is_forwarded(self) -> None:
        for target in (
            ".evil.example/x",
            "@evil.example/x",
            ":x@evil.example/dorequest.php",
            "//evil.example/x",
            "http://evil.example/dorequest.php",
            f"http://{UPSTREAM}/dorequest.php",
            "/",
            "/dorequest.php/../x",
            "/dorequest.php/",
            "/%64orequest.php",
            "/ra/dorequest.php",
            "/dorequest.php#x",
        ):
            with self.subTest(target=target):
                self.assertEqual(self.ask(target)[0], 404)
                self.assertEqual((self.names, self.seen), ([], []))

    def test_parameters_belong_in_the_body(self) -> None:
        self.assertEqual(self.ask("/dorequest.php?r=login2")[0], 400)
        self.assertEqual(self.names, [])

    def test_a_redirect_is_not_followed(self) -> None:
        for status in (301, 302, 303, 307, 308):
            with self.subTest(status=status):
                self.names.clear()
                self.answer = (status, {"Location": "http://evil.example/x"}, b"moved")
                got, headers, _ = self.ask("/dorequest.php")
                self.assertEqual((got, headers["Location"]), (status, None))
                self.assertEqual(self.names, [UPSTREAM])

    def test_an_error_of_the_upstream_is_passed_on(self) -> None:
        self.answer = (401, {"Set-Cookie": "a=b"}, b'{"Success":false}')
        status, headers, body = self.ask("/dorequest.php")
        self.assertEqual((status, body, headers["Set-Cookie"]), (401, b'{"Success":false}', None))

    def test_an_answer_cut_short_is_a_failed_connection(self) -> None:
        for status in (200, 302, 401):
            with self.subTest(status=status), mock.patch("sys.stderr"):
                self.answer = (status, {"Content-Length": "5"}, b"x")
                got, headers, _ = self.ask("/dorequest.php")
                self.assertEqual((got, headers["Access-Control-Allow-Origin"]), (502, ORIGIN))

    def test_a_failed_connection_says_no_more_than_that(self) -> None:
        with (
            mock.patch("socket.create_connection", side_effect=OSError('"inner" detail')),
            mock.patch("sys.stderr"),
        ):
            status, _, body = self.ask("/dorequest.php")
        self.assertEqual(status, 502)
        self.assertIsInstance(json.loads(body)["error"], str)
        self.assertNotIn(b"inner", body)

    def test_the_body_is_bounded(self) -> None:
        for length, status in ((MAX_BODY + 1, 413), (-1, 400), ("x", 400)):
            with self.subTest(length=length):
                got = self.ask("/dorequest.php", b"", **{"Content-Length": length})[0]
                self.assertEqual(got, status)
        self.assertEqual(self.names, [])
        full = b"a" * MAX_BODY
        self.assertEqual(self.ask("/dorequest.php", full)[0], 200)
        self.assertEqual(self.seen[0][3], full)

    def test_a_hardcore_award_is_refused(self) -> None:
        self.assertEqual(self.ask("/dorequest.php", b"r=awardachievement&h=1")[0], 403)
        self.assertEqual(self.names, [])

    def test_the_documented_check_of_a_deployment_works(self) -> None:
        for target in ("/", "/dorequest.php"):
            status, headers, _ = self.ask(target, b"", "OPTIONS")
            self.assertEqual((status, headers["Access-Control-Allow-Origin"]), (204, ORIGIN))


if __name__ == "__main__":
    unittest.main()
