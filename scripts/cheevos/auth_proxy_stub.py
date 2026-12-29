#!/usr/bin/env python3
"""auth_proxy_stub.py — reference casual-mode browser RetroAchievements auth proxy.

v1.5.0 "Lens" Workstream G (ADR 0015). A minimal, dependency-free (stdlib-only)
reference implementation of the auth-proxy contract documented in
`auth-proxy.example.toml`. Its ONE job is to solve the browser-forbidden
`User-Agent` problem: it injects the RA identity header server-side on every
forwarded rcheevos request, so the browser frontend can be identified by RA.

It answers `POST /dorequest.php` alone, the one address rcheevos calls, and sends it
to that address of the configured upstream and nowhere else: nothing of the request's
own target goes into the upstream URL, and a redirect is passed back, not followed.

What it takes is what the hosted proxy takes (services/hosted/src/ra.ts; the rules
are explained there): a form body, sent from an allowed page origin, with a request
type that the casual browser runtime makes. The body is parsed, looked at, and written
anew for the upstream, so that what was looked at is what RetroAchievements reads. A
hardcore request is refused in every spelling of it.

This is a STUB for local development + as a deployable starting point. Production
hosting (TLS, a real domain, rate limiting) is the maintainer's step. Its own limits
are on size, time and the number of connections at once, not per address.

Two configuration sources, in precedence order (later wins):
  1. A TOML file passed via `--config` (optional).
  2. Environment variables (always applied last, so a container deploy needs NO
     committed config file — see `deploy/docker-compose.yml`). This satisfies the
     project's "config/credentials from env only, never committed" rule; note the
     proxy holds NO RA secret — it only injects the (non-secret) identity header
     and the user's own login credentials transit at request time.

Recognised environment variables:
    RA_PROXY_BIND        host:port to listen on   (default 127.0.0.1:8092)
    RA_USER_AGENT        the RA identity header    (keep the `RustyNES/` token)
    RA_UPSTREAM          upstream RA origin        (default https://retroachievements.org)
    RA_ALLOWED_ORIGINS   comma-separated page origins; only these are served
    RA_ENFORCE_CASUAL    "1"/"true" (default) to refuse hardcore awards

Usage:
    # File-driven (local dev):
    python3 scripts/cheevos/auth_proxy_stub.py --config scripts/cheevos/auth-proxy.example.toml
    # Env-driven (container / deploy):
    RA_PROXY_BIND=0.0.0.0:8092 RA_USER_AGENT='RustyNES/3.4.0 (Web wasm32) rcheevos/12.5.0' \
        RA_ALLOWED_ORIGINS='https://doublegate.github.io' \
        python3 scripts/cheevos/auth_proxy_stub.py

Then point `RA_PROXY_BASE` in `crates/rustynes-frontend/web/cheevos/ra_glue.js`
at this proxy's public origin (e.g. https://cheevos.example.com/ra).
"""

from __future__ import annotations

import argparse
import contextlib
import http.client
import json
import os
import re
import socket
import sys
import threading
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

try:  # Python 3.11+ has tomllib in the stdlib.
    import tomllib
except ModuleNotFoundError:  # pragma: no cover
    tomllib = None


RA_PATH = "/dorequest.php"
MAX_BODY = 64 * 1024  # as the hosted proxy, services/hosted/src/ra.ts
MAX_ANSWER = 8 * 1024 * 1024  # a game's whole achievement data is a few hundred KiB
MAX_CONNECTIONS = 64  # at once
UPSTREAM_SECONDS = 15
REQUEST_SECONDS = 45  # from the connection to the end of the answer, however it is spread
FORM = "application/x-www-form-urlencoded"
# The request types of rc_client's casual runtime, and a field name it sends.
ALLOWED_REQUESTS = frozenset(
    {
        "login2",
        "gameid",
        "achievementsets",
        "patch",
        "startsession",
        "ping",
        "awardachievement",
        "submitlbentry",
    }
)
FIELD_NAME = re.compile(r"[A-Za-z0-9_]+")


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_args) -> None:
        return None  # urllib raises the answer as an HTTPError then


# The upstream sockets of this thread's request, for `Server` to end them with it.
_REQUEST = threading.local()


def _end(sock: socket.socket) -> None:
    with contextlib.suppress(OSError):  # it is closed already
        sock.shutdown(socket.SHUT_RDWR)


def _connected(sock: socket.socket) -> None:
    _REQUEST.upstream.append(sock)
    if _REQUEST.expired.is_set():  # the time ran out while it was connecting
        _end(sock)


class _Http(http.client.HTTPConnection):
    def connect(self) -> None:
        super().connect()
        _connected(self.sock)


class _Https(http.client.HTTPSConnection):
    def connect(self) -> None:
        super().connect()
        _connected(self.sock)


class _HttpHandler(urllib.request.HTTPHandler):
    def http_open(self, req):
        return self.do_open(_Http, req)


class _HttpsHandler(urllib.request.HTTPSHandler):
    def https_open(self, req):
        return self.do_open(_Https, req, context=self._context)


_OPENER = urllib.request.build_opener(_NoRedirect, _HttpHandler, _HttpsHandler)


class Refused(Exception):
    """A request that is not forwarded: the status and the reason."""


def checked_form(body: bytes, enforce_casual_only: bool) -> bytes:
    """The form in `body`, written anew, if it may be forwarded.

    RetroAchievements reads a form as PHP does, where a repeated field keeps its last
    value and a name can be spelled in several ways. So names are plain, the two fields
    that decide are there at most once, and the upstream gets this reading of the body
    and not the bytes that came."""
    try:
        fields = urllib.parse.parse_qsl(
            body.decode("utf-8"),
            keep_blank_values=True,
            strict_parsing=True,
            errors="strict",
            max_num_fields=64,
        )
    except ValueError as exc:  # UnicodeDecodeError is one
        raise Refused(400, "not a form") from exc
    names = [name for name, _ in fields]
    if not all(FIELD_NAME.fullmatch(name) for name in names):
        raise Refused(400, "unexpected field name")
    if names.count("r") > 1 or names.count("h") > 1:
        raise Refused(400, "a field is repeated")
    # The value that is checked below is the one that is sent.
    fields = [(name, value.strip() if name == "h" else value) for name, value in fields]
    form = dict(fields)
    if form.get("r") not in ALLOWED_REQUESTS:
        raise Refused(403, "this request type is not available through the browser proxy")
    if enforce_casual_only and form.get("h", "0") not in {"0", ""}:
        raise Refused(403, "hardcore is not available in the browser")
    return urllib.parse.urlencode(fields).encode()


def _env_bool(value: str) -> bool:
    return value.strip().lower() in {"1", "true", "yes", "on"}


def _parse_port(value: str, default: int, source: str) -> int:
    # Fail fast with a clear, actionable message instead of an unhandled
    # `ValueError` traceback when a deploy `.env` / config carries a typo'd,
    # non-numeric, or out-of-range port. Container deployments surface a bad
    # config as a clean "exit + message", not a stack trace.
    text = value.strip()
    if not text:
        return default
    try:
        port = int(text)
    except ValueError:
        sys.exit(f"error: {source} port must be an integer, got {value!r}")
    if not (1 <= port <= 65535):
        sys.exit(f"error: {source} port {port} out of range (1-65535)")
    return port


class Config:
    def __init__(self, data: dict) -> None:
        proxy = data.get("proxy", {})
        host, _, port = proxy.get("bind", "127.0.0.1:8092").partition(":")
        self.host = host or "127.0.0.1"
        self.port = _parse_port(port, 8092, "config [proxy] bind")
        self.user_agent = proxy.get("user_agent", "RustyNES/0.0.0 (Web wasm32) rcheevos/0.0.0")
        self.upstream = proxy.get("upstream", "https://retroachievements.org").rstrip("/")
        self.allowed_origins = set(proxy.get("allowed_origins", []))
        self.enforce_casual_only = data.get("casual", {}).get("enforce_casual_only", True)
        # Environment overrides ALWAYS win (applied last) so a container deploy is
        # fully env-driven and needs no committed config file. Each var is optional;
        # an unset var leaves the file value (or the default) untouched.
        self._apply_env_overrides()

    def _apply_env_overrides(self) -> None:
        bind = os.environ.get("RA_PROXY_BIND")
        if bind:
            host, _, port = bind.partition(":")
            self.host = host or self.host
            self.port = _parse_port(port, self.port, "RA_PROXY_BIND")
        self.user_agent = os.environ.get("RA_USER_AGENT", self.user_agent)
        upstream = os.environ.get("RA_UPSTREAM")
        if upstream:
            self.upstream = upstream.rstrip("/")
        origins = os.environ.get("RA_ALLOWED_ORIGINS")
        if origins is not None:
            self.allowed_origins = {o.strip() for o in origins.split(",") if o.strip()}
        enforce = os.environ.get("RA_ENFORCE_CASUAL")
        if enforce is not None:
            self.enforce_casual_only = _env_bool(enforce)


def make_handler(cfg: Config):
    class Handler(BaseHTTPRequestHandler):
        server_version = "RustyNESRAProxy/0.2"
        timeout = REQUEST_SECONDS  # one read or write; Server ends the whole request

        def _cors(self, origin: str | None) -> None:
            # Echo ONLY a configured allowlist entry — and the config-sourced
            # copy of it, never the request-provided string — so no
            # request-tainted value can reach the response header. This defuses
            # HTTP response splitting (CodeQL py/http-response-splitting): the
            # value written below originates from `cfg.allowed_origins` (config),
            # not from the client's Origin header. The CR/LF reject is kept as a
            # belt-and-suspenders guard on the config value too.
            # O(1) allowlist gate first — fast-rejects the common disallowed /
            # no-Origin case without iterating the set.
            if not origin or origin not in cfg.allowed_origins:
                return
            # Matched: emit the config-sourced copy (not the request string), and
            # reject CR/LF on the value actually written.
            allowed = next(o for o in cfg.allowed_origins if o == origin)
            if "\r" in allowed or "\n" in allowed:
                return
            self.send_header("Access-Control-Allow-Origin", allowed)
            self.send_header("Access-Control-Allow-Methods", "POST, OPTIONS")
            self.send_header("Access-Control-Allow-Headers", "Content-Type")

        def do_OPTIONS(self) -> None:  # noqa: N802 (http.server API)
            self.send_response(204)
            self._cors(self.headers.get("Origin"))
            self.end_headers()

        def _refuse(self, status: int, message: str) -> None:
            self.send_response(status)
            self._cors(self.headers.get("Origin"))
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(json.dumps({"error": message}).encode())

        def do_POST(self) -> None:  # noqa: N802 (http.server API)
            try:
                self._forward(self._checked_body())
            except Refused as exc:
                self._refuse(*exc.args)

        def _checked_body(self) -> bytes:
            # The target is compared, never used: it is whatever a client wrote, and
            # `.evil.example/x` or `@evil.example/x` after the upstream's name is
            # another host.
            path, mark, _ = self.path.partition("?")
            if path != RA_PATH:
                raise Refused(404, f"only {RA_PATH} is served")
            if mark:
                raise Refused(400, "parameters belong in the body")
            # Before the body is read. A browser sends a page's form elsewhere without
            # asking first and only keeps the answer from the page, so leaving the CORS
            # headers out is not enough.
            if self.headers.get("Origin") not in cfg.allowed_origins:
                raise Refused(403, "this proxy serves the RustyNES web build only")
            kind = self.headers.get("Content-Type", "").partition(";")[0]
            if kind.strip().lower() != FORM:
                raise Refused(415, "expected a form body")
            text = ",".join(self.headers.get_all("Content-Length", [])) or None
            if text is None:
                raise Refused(411, "Content-Length is required")
            text = text.strip()
            if not (text.isascii() and text.isdigit()):
                raise Refused(400, "bad Content-Length")
            if len(text) > 9 or int(text) > MAX_BODY:
                raise Refused(413, "body too large")
            body = self.rfile.read(int(text))
            if len(body) != int(text):
                raise Refused(400, "the body ended early")
            return checked_form(body, cfg.enforce_casual_only)

        def _forward(self, body: bytes) -> None:
            # Forward to RA with the identifying User-Agent injected server-side.
            req = urllib.request.Request(
                cfg.upstream + RA_PATH,
                data=body,
                method="POST",
                headers={
                    "User-Agent": cfg.user_agent,
                    "Content-Type": FORM,
                },
            )
            try:
                try:
                    resp = _OPENER.open(req, timeout=UPSTREAM_SECONDS)
                except urllib.error.HTTPError as exc:
                    # Forward upstream HTTP errors (e.g. 401 for bad credentials) and
                    # redirects with their real status + body instead of masking as a 502.
                    resp = exc
                with resp:
                    payload, status = resp.read(MAX_ANSWER + 1), resp.status
                if len(payload) > MAX_ANSWER:
                    raise ValueError("the answer is too large")
                # A read with a limit does not say that the answer was cut short.
                told = resp.headers.get("Content-Length")
                if told is not None and int(told) != len(payload):
                    raise ValueError(f"{len(payload)} of {told} bytes")
            except Exception as exc:  # noqa: BLE001 (report any transport failure)
                # The operator gets the reason; the client may be anybody.
                print(f"upstream request failed: {exc!r}", file=sys.stderr, flush=True)
                raise Refused(502, "RetroAchievements could not be reached") from exc

            self.send_response(status)
            self._cors(self.headers.get("Origin"))
            self.send_header("Content-Type", "application/json")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(payload)

        def log_message(self, *_args) -> None:  # quiet by default
            pass

    return Handler


class Server(ThreadingHTTPServer):
    """One thread a connection, and no more than `MAX_CONNECTIONS`. A connection that has
    not had its answer after `REQUEST_SECONDS` is closed, whether it sends nothing or a
    byte now and then."""

    daemon_threads = True

    def __init__(self, *args) -> None:
        super().__init__(*args)
        self._free = threading.BoundedSemaphore(MAX_CONNECTIONS)

    def process_request(self, request, client_address) -> None:
        if not self._free.acquire(blocking=False):
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except BaseException:  # no thread to be had; the caller closes the connection
            self._free.release()
            raise

    def process_request_thread(self, request, client_address) -> None:
        # The upstream may be the slow one, and holds this place as well.
        sockets = [request]
        _REQUEST.upstream = sockets
        expired = _REQUEST.expired = threading.Event()

        def expire() -> None:
            expired.set()  # before the sockets: one that comes now ends itself
            for sock in tuple(sockets):
                _end(sock)

        end = threading.Timer(REQUEST_SECONDS, expire)
        end.daemon = True
        end.start()
        try:
            super().process_request_thread(request, client_address)
        finally:
            end.cancel()
            self._free.release()

    def handle_error(self, _request, _client_address) -> None:
        exc = sys.exc_info()[1]
        if not isinstance(exc, OSError):  # a client that went away is nothing to report
            print(f"request failed: {exc!r}", file=sys.stderr, flush=True)


def load_config(path: str | None) -> Config:
    # No file → env/defaults only (the container path). A file → parse it, then env
    # overrides are layered on top inside `Config.__init__`.
    if path is None:
        return Config({})
    if tomllib is None:
        sys.exit("error: Python 3.11+ (stdlib tomllib) required to parse the config")
    with open(path, "rb") as fh:
        return Config(tomllib.load(fh))


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--config",
        default=None,
        help="optional path to auth-proxy.example.toml; omit to configure purely from env vars",
    )
    args = ap.parse_args()
    cfg = load_config(args.config)
    httpd = Server((cfg.host, cfg.port), make_handler(cfg))
    print(f"RA casual-only auth proxy listening on http://{cfg.host}:{cfg.port}")
    print(f"  upstream   = {cfg.upstream}")
    print(f"  User-Agent = {cfg.user_agent}")
    print(f"  casual-only enforced = {cfg.enforce_casual_only}")
    print(
        f"  pages served = {', '.join(sorted(cfg.allowed_origins)) or 'none: set RA_ALLOWED_ORIGINS'}"
    )
    try:
        httpd.serve_forever()
    except KeyboardInterrupt:
        httpd.shutdown()


if __name__ == "__main__":
    main()
