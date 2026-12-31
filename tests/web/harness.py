# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""What the browser tests share: a server with faults to order, two versions of one build, a ROM.

The tests drive a real browser against a real `trunk build` of the web version. A mocked cache or
fetch would not do: the fault that mattered most in #795 came from a browser's own memory cache.

Environment:
  RUSTYNES_WEB_DIST     the built site (default: crates/rustynes-frontend/web/dist)
  RUSTYNES_WEB_BROWSER  chromium (default) or firefox; Playwright's own build of it
  RUSTYNES_WEB_EXE      another executable of that browser
  RUSTYNES_WEB_SW       another sw.js to test in place of the build's (for mutants)

Each test has its own browser context, so nothing is shared with a user's profile or another test.
A page that asks for another host gets no answer: Chromium finds no other name or address, and
Firefox looks no name up and sends the rest to a proxy that is not there.
"""

from __future__ import annotations

import gzip
import http.server
import os
import re
import shutil
import sys
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DIST = Path(os.environ.get("RUSTYNES_WEB_DIST", ROOT / "crates/rustynes-frontend/web/dist"))
BROWSER = os.environ.get("RUSTYNES_WEB_BROWSER", "chromium")

# Chromium draws through its software WebGPU and WebGL here, so the page runs on a machine
# without a graphics card. Timers and drawing go on in a tab that is not in front.
CHROMIUM_ARGS = [
    "--enable-unsafe-webgpu",
    "--use-webgpu-adapter=swiftshader",
    "--use-angle=swiftshader",
    "--ignore-gpu-blocklist",
    "--disable-renderer-backgrounding",
    "--disable-backgrounding-occluded-windows",
    "--disable-background-timer-throttling",
    "--disable-features=WebRtcHideLocalIpsWithMdns",
    "--autoplay-policy=no-user-gesture-required",
    "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE localhost , EXCLUDE 127.0.0.1",
]
FIREFOX_PREFS = {
    "network.proxy.type": 1,
    **{f"network.proxy.{kind}": "127.0.0.1" for kind in ("http", "ssl", "socks")},
    **{f"network.proxy.{kind}_port": 9 for kind in ("http", "ssl", "socks")},
    "network.proxy.no_proxies_on": "localhost, 127.0.0.1",
    "network.dns.disabled": True,
    "media.autoplay.default": 0,
    "media.peerconnection.ice.obfuscate_host_addresses": False,
    "media.peerconnection.ice.loopback": True,
    "webgl.force-enabled": True,
}


def launch(playwright):
    """The browser under test."""
    if BROWSER not in ("chromium", "firefox"):
        raise SystemExit(f"RUSTYNES_WEB_BROWSER is {BROWSER!r}: chromium or firefox")
    options = {"headless": True}
    if exe := os.environ.get("RUSTYNES_WEB_EXE"):
        options["executable_path"] = exe
    if BROWSER == "firefox":
        return playwright.firefox.launch(firefox_user_prefs=FIREFOX_PREFS, **options)
    return playwright.chromium.launch(args=CHROMIUM_ARGS, **options)


# `import init from '/RustyNES/rustynes-frontend-<hash>.js'`: where the build expects to be served.
_SCRIPT = re.compile(r"""from\s+['"]([^'"]*/)rustynes-frontend-([0-9a-f]+)\.js['"]""")


@dataclass
class Build:
    """One version of the site, in a folder of its own."""

    path: Path
    prefix: str
    script: str  # the script's hash, which tells the versions apart in the page


def read_build(path: Path) -> Build:
    m = _SCRIPT.search((path / "index.html").read_text(encoding="utf-8"))
    if not m:
        raise SystemExit(f"{path}/index.html names no rustynes-frontend script: run `trunk build`")
    return Build(path, m.group(1), m.group(2))


def version(base: Build, to: Path, *, script: str | None = None, both: str | None = None) -> Build:
    """A copy of `base` as another deploy would have it: new content hashes in the file names.

    `both` renames the script and the wasm, `script` the script alone (a deploy that changed only
    the glue). The contents may be the same: nothing in the page or the worker looks at them.
    """
    shutil.copytree(base.path, to)
    if sw := os.environ.get("RUSTYNES_WEB_SW"):
        shutil.copyfile(sw, to / "sw.js")
    new = script or both or base.script
    renames = {f"rustynes-frontend-{base.script}.js": f"rustynes-frontend-{new}.js"}
    wasm = next(to.glob("rustynes-frontend-*_bg.wasm")).name
    if both:
        renames[wasm] = f"rustynes-frontend-{both}_bg.wasm"
    for old, name in renames.items():
        if old != name:
            (to / old).rename(to / name)
    for f in (to / "index.html", to / renames[f"rustynes-frontend-{base.script}.js"]):
        text = f.read_text(encoding="utf-8")
        for old, name in renames.items():
            text = text.replace(old, name)
        f.write_text(text, encoding="utf-8")
    return Build(to, base.prefix, new)


@dataclass
class Faults:
    """What the server does wrong until told otherwise."""

    down: bool = False  # closes every connection
    no_wasm: bool = False
    wasm_delay: float = 0.0  # seconds before the wasm is sent
    no_script: bool = False
    no_index: bool = False  # index.html by its own name, not as the bare address
    index_status: int = 200  # the same
    index_delay: float = 0.0  # the same; seconds before it is sent
    index_stall: float = 0.0  # the same; seconds between its headers and the page
    shell_delay: float = 0.0  # seconds before the page is sent
    shell_held: bool = False  # with the delay: the page as it was when it was asked for
    shell_status: int = 200
    redirect_to: str | None = None  # the bare address redirects to this name
    # {"times": n, "status": .., "type": .., "body": ..}, taken by `next_odd_wasm`.
    odd_wasm: dict = field(default_factory=dict)
    lock: threading.Lock = field(default_factory=threading.Lock)

    def next_odd_wasm(self) -> dict | None:
        """The wrong answer to this request for the wasm, if one is still due. Requests are
        answered in threads of their own, and a test may end the fault meanwhile."""
        with self.lock:
            odd = self.odd_wasm
            if odd.get("times", 0) <= 0:
                return None
            odd["times"] -= 1
            return odd


class Site:
    """Serves one version at a time as GitHub Pages does: the browser may keep a file for ten minutes."""

    def __init__(self, build: Build, extra: dict[str, str] | None = None) -> None:
        self.build = build
        self.faults = Faults()
        self.extra = extra or {}
        self.requests: list[str] = []
        self.headers: dict[str, str] = {}  # sent with every answer
        self.gzip = False  # index.html by its own name is sent compressed
        self.max_age = 600  # as GitHub Pages; 0 is a visit after that time
        site = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            timeout = 30

            def log_message(self, *_args) -> None:
                pass

            # Any program on the machine and any page in a browser can reach this port, so it
            # answers for the build and for nothing else (test_harness.py).
            def parse_request(self) -> bool:
                if not super().parse_request():
                    return False
                port = self.server.server_address[1]
                if self.headers.get("Host") not in (f"127.0.0.1:{port}", f"localhost:{port}"):
                    # A page elsewhere can give this address a name of its own and read along.
                    self.send_error(403)
                    return False
                if not self.path.startswith(site.build.prefix):
                    self.send_error(404)
                    return False
                return True

            def translate_path(self, path: str) -> str:
                """The file for a path under the prefix, or "" (which no file has: 404)."""
                root = site.build.path.resolve()
                self.directory = str(root)
                # The library's own reading: it decodes %xx and drops every `..`.
                file = super().translate_path("/" + path.removeprefix(site.build.prefix))
                try:
                    # And a symlink in the build must not lead out of it, nor one that a folder
                    # has for its index, which the library opens without asking here again.
                    opened = [Path(file, name) for name in ("", "index.html", "index.htm")]
                    inside = all(p.resolve().is_relative_to(root) for p in opened)
                    return file if inside else ""
                except (ValueError, RuntimeError):  # a NUL in the name; links in a ring
                    return ""

            def list_directory(self, path) -> None:
                self.send_error(404)

            def end_headers(self) -> None:
                self.send_header("Cache-Control", f"max-age={site.max_age}")
                for name, value in site.headers.items():
                    self.send_header(name, value)
                super().end_headers()

            def reply(self, status: int, headers: dict[str, str], body: bytes = b"") -> None:
                self.send_response(status)
                for k, v in headers.items():
                    self.send_header(k, v)
                if status != 204:
                    self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                if status != 204:
                    self.wfile.write(body)

            def do_GET(self) -> None:
                try:
                    self.answer()
                except OSError:
                    pass  # the browser went away

            def answer(self) -> None:
                f, path = site.faults, self.path.split("?")[0]
                held = site.build if f.shell_held else None
                site.requests.append(self.path)
                del self.headers["If-Modified-Since"]  # our copies share a time stamp
                if (
                    f.down
                    or (f.no_index and path.endswith("/index.html"))
                    or (f.no_wasm and path.endswith(".wasm"))
                    or (f.no_script and "rustynes-frontend" in path and path.endswith(".js"))
                ):
                    self.close_connection = True
                    self.connection.close()
                    return
                if path.endswith(".wasm"):
                    time.sleep(f.wasm_delay)
                if path.endswith(".wasm") and (odd := f.next_odd_wasm()):
                    self.reply(odd["status"], {"Content-Type": odd["type"]}, odd.get("body", b""))
                    return
                if f.index_status != 200 and path.endswith("/index.html"):
                    self.reply(f.index_status, {"Content-Type": "text/html"}, b"<p>error</p>")
                    return
                if path.endswith("/index.html"):
                    time.sleep(f.index_delay)
                    if f.index_stall:
                        self.send_response(200)
                        self.send_header("Content-Type", "text/html")
                        self.send_header("Content-Length", "9999")
                        self.end_headers()
                        time.sleep(f.index_stall)
                        return
                    if site.gzip:
                        head = {"Content-Type": "text/html", "Content-Encoding": "gzip"}
                        page = (site.build.path / "index.html").read_bytes()
                        self.reply(200, head, gzip.compress(page))
                        return
                name = path.removeprefix(site.build.prefix)
                if name in site.extra:
                    self.reply(200, {"Content-Type": "text/html"}, site.extra[name].encode())
                    return
                if name == "":
                    time.sleep(f.shell_delay)
                    if held:
                        page = (held.path / "index.html").read_bytes()
                        self.reply(200, {"Content-Type": "text/html"}, page)
                        return
                    if f.redirect_to is not None:
                        self.reply(302, {"Location": site.build.prefix + f.redirect_to})
                        return
                    if f.shell_status != 200:
                        self.reply(f.shell_status, {"Content-Type": "text/html"}, b"<p>error</p>")
                        return
                super().do_GET()

        class Server(http.server.ThreadingHTTPServer):
            def handle_error(self, request, client_address) -> None:
                # A closed page or a fault above cuts connections: that is no news.
                if not isinstance(sys.exception(), OSError):
                    super().handle_error(request, client_address)

        self.server = Server(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.server.block_on_close = False
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    @property
    def url(self) -> str:
        return f"http://127.0.0.1:{self.server.server_address[1]}{self.build.prefix}"

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()


def battery_rom(pad: int = 1, start: bytes = b"") -> bytes:
    """A home-made cartridge with save memory: $6000 = $5A marks a save, $6001 counts presses of A,
    and $6002 is the count it found when it was switched on.

    NROM with the battery bit, 16 KiB of program and 8 KiB of blank pictures. `pad` makes another
    game of it (another hash, so another save), and `start` is run first.
    """
    # fmt: off
    reset = bytes([
        0x78, 0xD8, 0xA2, 0xFF, 0x9A,              # SEI / CLD / LDX #$FF / TXS
        *start,
        0xA9, 0x00, 0x85, 0x10,                    # last button state = 0
        0xAD, 0x00, 0x60, 0xC9, 0x5A, 0xF0, 0x0A,  # a save already there: keep it
        0xA9, 0x5A, 0x8D, 0x00, 0x60,              # else mark one,
        0xA9, 0x00, 0x8D, 0x01, 0x60,              # with a count of 0
        0xAD, 0x01, 0x60, 0x8D, 0x02, 0x60,        # note the count it starts with
    ])
    loop = 0xC000 + len(reset)
    frame = bytes([
        0x2C, 0x02, 0x20, 0x10, 0xFB,              # wait for vertical blank
        0xA9, 0x01, 0x8D, 0x16, 0x40, 0xA9, 0x00, 0x8D, 0x16, 0x40,  # strobe the controller
        0xAD, 0x16, 0x40, 0x29, 0x01,              # A is the first bit
        0xC5, 0x10, 0xF0, 0x09,                    # no change: next frame
        0x85, 0x10, 0xC9, 0x01, 0xD0, 0x03,        # let go: next frame
        0xEE, 0x01, 0x60,                          # pressed: count it
        0x4C, loop & 0xFF, loop >> 8,
    ])
    # fmt: on
    prg = bytearray(b"\xea" * 0x4000)
    prg[: len(reset + frame)] = reset + frame
    prg[0x3F00] = pad
    prg[0x3FF0] = 0x40  # RTI, for NMI and IRQ
    prg[0x3FFA:] = bytes([0xF0, 0xFF, 0x00, 0xC0, 0xF0, 0xFF])
    return b"NES\x1a" + bytes([1, 1, 2, 0]) + bytes(8) + bytes(prg) + bytes(0x2000)


def two_chip_rom() -> bytes:
    """[`battery_rom`] on an MMC1 board with two 8 KiB RAM chips (SOROM), of which the second has
    the battery: it is switched in before anything else. Versions up to v3.8.2 saved both."""
    bits = [0, 0, 0, 1, 0]  # $08, low bit first, one write to $A000 for each
    rom = bytearray(
        battery_rom(start=bytes(b for bit in bits for b in (0xA9, bit, 0x8D, 0x00, 0xA0)))
    )
    rom[6], rom[7], rom[10] = 0x12, 0x08, 0x77  # mapper 1 with a battery, NES 2.0, 8 + 8 KiB
    return bytes(rom)


def datach_rom(counts_from: int | None = None) -> bytes:
    """A home-made Datach game (mapper 157) with a save chip of its own: a save of 384 bytes, of
    which the first 256 are the adapter's that all of them share. With `counts_from` it writes
    that number into the adapter's first byte, and the next one about every second and a half;
    without, it does nothing."""
    prg = bytearray(b"\xea" * 0x8000)
    if counts_from is None:
        code = bytes([0x4C, 0x00, 0xC0])  # JMP to itself
    else:
        line = [0x8D, 0x0D, 0x80]  # STA $800D: SDA is bit 6 of it, SCL bit 5
        lines = lambda *levels: [b for level in levels for b in (0xA9, level, *line)]  # noqa: E731
        one_bit = [*line, 0x09, 0x20, *line, 0x29, 0x40, *line]  # SCL low, high, low
        # The byte in A, high bit first, and a clock for the chip's answer.
        send = [0x85, 0x01, 0xA2, 0x08]  # STA $01; LDX #8
        body = [0xA9, 0x00, 0x06, 0x01, 0x90, 0x02, 0xA9, 0x40, *one_bit, 0xCA]
        send += [*body, 0xD0, 0x100 - len(body) - 2, 0xA9, 0x40, *one_bit, 0x60]
        call = [0x20, 0x00, 0xC1]  # JSR $C100, where that is
        start = [0x78, 0xA2, 0xFF, 0x9A, 0xA9, counts_from, 0x85, 0x00]
        loop = [*lines(0x60, 0x20, 0x00), 0xA9, 0xA0, *call, 0xA9, 0x00, *call, 0xA5, 0x00, *call]
        loop += [*lines(0x00, 0x20, 0x60), 0xE6, 0x00]  # stop; INC $00
        loop += [0xA9, 0x08, 0xA2, 0x00, 0xA0, 0x00]  # LDA #8; LDX #0; LDY #0
        loop += [0x88, 0xD0, 0xFD, 0xCA, 0xD0, 0xFA, 0x38, 0xE9, 0x01, 0xD0, 0xF5]  # and wait
        loop += [0x4C, len(start), 0xC0]
        code = bytes(start + loop).ljust(0x100, b"\xea") + bytes(send)
    prg[0x4000 : 0x4000 + len(code)] = code
    prg[0x7FFA:] = bytes([0x00, 0xC0] * 3)
    return b"NES\x1a" + bytes([2, 0, 0xD2, 0x98, 0, 0, 0x10, 7, 0, 0, 0, 0]) + bytes(prg)
