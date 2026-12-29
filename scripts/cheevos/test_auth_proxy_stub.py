# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""The example RetroAchievements proxy: what it forwards, to where, and how much it takes on.

Raw requests, since a browser or urllib would tidy the address first. Nothing leaves the machine:
every host name resolves to a local server here, and each name asked for is noted.

    python3 -B scripts/cheevos/test_auth_proxy_stub.py
"""

from __future__ import annotations

import contextlib
import http.client
import json
import socket
import sys
import threading
import time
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
        self.port = self.serve(stub.make_handler(cfg), stub.Server)

    def serve(self, handler, kind=ThreadingHTTPServer) -> int:
        server = kind(("127.0.0.1", 0), handler)
        server.daemon_threads = True
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, args=(0.02,), daemon=True).start()
        return server.server_address[1]

    def ask(self, target: str, body: bytes = FORM, method: str = "POST", **headers) -> tuple:
        # The target as it stands: http.client refuses some of these.
        # A header that is None is left out.
        head = {"Host": "proxy", "Origin": ORIGIN, "Content-Length": len(body)}
        head |= {"Content-Type": stub.FORM, **headers}
        given = (f"{k}: {v}" for k, v in head.items() if v is not None)
        lines = [f"{method} {target} HTTP/1.1", *given, "", ""]
        with socket.socket() as s:
            s.settimeout(10)
            s.connect(("127.0.0.1", self.port))
            s.sendall("\r\n".join(lines).encode() + body)
            r = http.client.HTTPResponse(s, method=method)
            r.begin()
            return r.status, r.headers, r.read()

    def test_a_normal_request_is_forwarded_with_our_name(self) -> None:
        status, headers, body = self.ask("/dorequest.php")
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
        self.assertEqual(self.ask("/dorequest.php", **{"Content-Length": None})[0], 411)
        full = b"r=login2&u="
        full += b"a" * (MAX_BODY - len(full))
        self.assertEqual(self.ask("/dorequest.php", full)[0], 200)
        self.assertEqual(self.seen[0][3], full)

    def test_a_hardcore_request_is_refused_in_every_spelling(self) -> None:
        for h in ("h=1", "%68=1", "h=%31", "h=01", "h=+1", "h=true", "h=2", "h=0&h=1", "h=0&%68=1"):
            for body in (f"r=awardachievement&a=1&{h}", f"{h}&r=awardachievement"):
                with self.subTest(body=body):
                    self.assertIn(self.ask("/dorequest.php", body.encode())[0], (400, 403))
        self.assertEqual(self.names, [])
        # And a casual one is none for having these letters somewhere.
        casual = b"r=awardachievement&a=1&h=0&auth=1&m=h%3D1"
        self.assertEqual(self.ask("/dorequest.php", casual)[0], 200)
        self.assertEqual(self.seen[0][3], casual)
        # What was read as casual is sent on as that, and not as it was written.
        for h, sent in (
            ("+", ""),
            ("%0A", ""),
            ("+0", "0"),
            ("0%20", "0"),
            ("%090%0D", "0"),
            ("", ""),
        ):
            with self.subTest(h=h):
                self.seen.clear()
                body = f"r=ping&h={h}&u=me".encode()
                self.assertEqual(self.ask("/dorequest.php", body)[0], 200)
                self.assertEqual(self.seen[0][3], f"r=ping&h={sent}&u=me".encode())

    def test_only_what_the_runtime_asks_is_forwarded(self) -> None:
        for body, status in (
            (b"r=submitcodenote&m=0", 403),
            (b"r=uploadachievement", 403),
            (b"u=someone", 403),
            (b"", 403),
            (b"r=login2&r=submitcodenote", 400),
            (b"r=login2&%72=submitcodenote", 400),
            (b"r=login2&u[]=a", 400),
            (b"r=login2&a.b=1", 400),
            (b"r=login2&u=%ff", 400),
            (b"r=login2&u", 400),
            (b'{"r":"login2"}', 400),
        ):
            with self.subTest(body=body):
                self.assertEqual(self.ask("/dorequest.php", body)[0], status)
        self.assertEqual(self.names, [])
        # The upstream reads what was looked at, not how it was written.
        self.assertEqual(self.ask("/dorequest.php", b"%72=login%32&u=a%26b+c")[0], 200)
        self.assertEqual(self.seen[0][3], b"r=login2&u=a%26b+c")

    def test_only_a_page_of_ours_and_only_a_form(self) -> None:
        for headers, status in (
            ({"Origin": "https://evil.example"}, 403),
            ({"Origin": "null"}, 403),
            ({"Origin": None}, 403),
            ({"Content-Type": "text/plain"}, 415),
            ({"Content-Type": None}, 415),
        ):
            with self.subTest(headers=headers):
                self.assertEqual(self.ask("/dorequest.php", **headers)[0], status)
        self.assertEqual(self.names, [])
        form = {"Content-Type": "Application/X-WWW-Form-Urlencoded; charset=UTF-8"}
        self.assertEqual(self.ask("/dorequest.php", **form)[0], 200)

    def test_the_answer_is_bounded(self) -> None:
        with mock.patch.object(stub, "MAX_ANSWER", 10), mock.patch("sys.stderr"):
            self.answer = (200, {}, b"x" * 10)
            self.assertEqual(self.ask("/dorequest.php")[0], 200)
            self.answer = (200, {}, b"x" * 11)
            self.assertEqual(self.ask("/dorequest.php")[0], 502)

    def test_a_connection_that_stands_or_drips_is_ended(self) -> None:
        head = f"POST /dorequest.php HTTP/1.1\r\nOrigin: {ORIGIN}\r\n"
        head += f"Content-Type: {stub.FORM}\r\nContent-Length: 100\r\n\r\n"
        for start, drip in ((b"", b""), (head.encode(), b""), (head.encode(), b"a")):
            with (
                self.subTest(start=len(start), drip=drip),
                mock.patch.object(stub, "REQUEST_SECONDS", 1),
                socket.create_connection(("127.0.0.1", self.port)) as s,
            ):
                s.sendall(start)
                s.settimeout(0.1)
                began = time.monotonic()
                ended = False
                while not ended and time.monotonic() - began < 10:
                    try:
                        ended = s.recv(4096) == b""
                    except TimeoutError:
                        if drip:
                            s.sendall(drip)
                    except OSError:
                        ended = True
                self.assertTrue(ended)
                self.assertLess(time.monotonic() - began, 5)

    def test_a_slow_upstream_holds_no_place_after_the_time(self) -> None:
        class Drips(BaseHTTPRequestHandler):
            def do_POST(self) -> None:
                self.send_response(200)
                self.end_headers()
                with contextlib.suppress(OSError):
                    for _ in range(200):
                        self.wfile.write(b" ")
                        time.sleep(0.05)

            def log_message(self, *_args) -> None:
                pass

        whole, self.elsewhere = self.elsewhere, self.serve(Drips)
        with (
            mock.patch.object(stub, "REQUEST_SECONDS", 1),
            mock.patch.object(stub, "MAX_CONNECTIONS", 1),
            mock.patch("sys.stderr"),
        ):
            cfg = stub.Config(
                {"proxy": {"upstream": f"http://{UPSTREAM}", "allowed_origins": [ORIGIN]}}
            )
            self.port = self.serve(stub.make_handler(cfg), stub.Server)
            with self.assertRaises((OSError, http.client.HTTPException)):
                self.ask("/dorequest.php")
            time.sleep(0.5)
            self.elsewhere = whole
            self.assertEqual(self.ask("/dorequest.php")[0], 200, "the only place is free")

    def test_an_upstream_that_answers_too_late_to_be_ended_ends_itself(self) -> None:
        for expired in (False, True):
            ours, theirs = socket.socketpair()
            with self.subTest(expired=expired), ours, theirs:
                stub._REQUEST.upstream = []
                stub._REQUEST.expired = threading.Event()
                if expired:
                    stub._REQUEST.expired.set()
                stub._connected(ours)
                self.assertEqual(stub._REQUEST.upstream, [ours])
                theirs.settimeout(0.2)
                if expired:
                    self.assertEqual(theirs.recv(1), b"")
                else:
                    self.assertRaises(TimeoutError, theirs.recv, 1)

    def test_a_length_is_a_number(self) -> None:
        self.answer = (200, {"Content-Length": "0005"}, b"hello")
        self.assertEqual(self.ask("/dorequest.php")[::2], (200, b"hello"))

    def test_a_body_has_one_length(self) -> None:
        head = f"POST /dorequest.php HTTP/1.1\r\nOrigin: {ORIGIN}\r\nContent-Type: {stub.FORM}\r\n"
        with socket.create_connection(("127.0.0.1", self.port)) as s:
            s.sendall(f"{head}Content-Length: 6\r\nContent-Length: 6\r\n\r\nr=ping".encode())
            self.assertIn(b" 400 ", s.makefile("rb").readline())

    def test_there_is_a_limit_of_connections(self) -> None:
        with mock.patch.object(stub, "MAX_CONNECTIONS", 2):
            handler = stub.make_handler(stub.Config({}))
            port = self.serve(handler, stub.Server)
        held = [socket.create_connection(("127.0.0.1", port)) for _ in range(3)]
        self.addCleanup(lambda: [s.close() for s in held])
        held[2].settimeout(5)
        self.assertEqual(held[2].recv(1), b"", "one too many is closed at once")
        held[0].close()
        held[1].settimeout(0.3)
        with self.assertRaises(TimeoutError):
            held[1].recv(1)  # one of the two still has its place

    def test_a_thread_that_does_not_start_keeps_no_place(self) -> None:
        with mock.patch.object(stub, "MAX_CONNECTIONS", 2):
            port = self.serve(stub.make_handler(stub.Config({})), stub.Server)
        real = threading.Thread.start
        refused = 0

        def start(thread) -> None:
            nonlocal refused
            if refused < 4 and "process_request_thread" in repr(thread._target):
                refused += 1
                raise RuntimeError("can't start new thread")
            real(thread)

        with mock.patch.object(threading.Thread, "start", start), mock.patch("sys.stderr"):
            for _ in range(4):
                with socket.create_connection(("127.0.0.1", port)) as s:
                    s.settimeout(5)
                    self.assertEqual(s.recv(1), b"")
        self.port = port
        self.assertEqual(self.ask("/x")[0], 404)

    def test_the_documented_check_of_a_deployment_works(self) -> None:
        for target in ("/", "/dorequest.php"):
            status, headers, _ = self.ask(target, b"", "OPTIONS")
            self.assertEqual((status, headers["Access-Control-Allow-Origin"]), (204, ORIGIN))


if __name__ == "__main__":
    unittest.main()
