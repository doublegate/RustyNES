#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Frame-rate benchmark of the WebAssembly demo in a browser with no automation attached.

Why this exists
---------------
``web_demo_bench.py`` drives its browsers through Playwright, and the Firefox
Playwright installs is its own build: it runs WebAssembly without the
optimising compiler, with or without automation attached (T-WEB-FIREFOX-SLOW,
``docs/performance.md``). Its frame rates are not Firefox's. This script
measures a real Firefox binary (Mozilla's, as a distribution ships it) by
letting the page drive itself:

1. it copies a built demo (``<dist>/RustyNES/index.html``) into ``--work`` and
   injects, as the page's first script, ``web_demo_bench.py``'s ``INIT_JS``
   probes plus ``web_demo_selfbench_driver.js``;
2. it serves that copy on 127.0.0.1 together with the ROM (``/__rom``) and a
   result endpoint (``/__result``);
3. it starts the browser with a fresh, throw-away profile (``-no-remote
   -new-instance -profile``) whose ``user.js`` allows sound without a click and
   silences first-run prompts, plus any ``--pref``;
4. the driver waits for the app, hands it the ROM through the page's own
   ``#rom-input`` change event, warms up ``--warm`` s, counts ``--secs`` s and
   POSTs the counts back;
5. the script stops the browser it started (the process group it created,
   never anything else) and appends one JSON line to ``--out``.

Each line carries the emulated rate (``produced_hz``: one ``postMessage`` to
the AudioWorklet per emulated frame), the ``requestAnimationFrame`` callback
rate (``raf_hz``), the WebGPU present rate (``present_hz``: one
``getCurrentTexture`` per drawn frame; zero on the WebGL2 path), the frames
emulated in every whole second from the ROM load on (``per_sec_from_rom``),
the browser's user agent, the 1-minute load average at the start and end, and
what was set (``prefs_extra``, ``env_extra``).

``--close`` makes the page close its own window after posting, which lets the
browser exit cleanly; a Gecko profile requested with ``--env
MOZ_PROFILER_STARTUP=1 --env MOZ_PROFILER_SHUTDOWN=<file>`` is written only on
a clean exit (a SIGTERM wrote none).

What it does NOT prove
----------------------
* The rAF probe counts callbacks, not pictures on the screen.
* One machine; wall-time rates move with its load (recorded per row).
* Run variants interleaved yourself (one invocation is one run), so that load
  lands on all of them alike.

Usage (from the repository root, after ``trunk build --release --public-url
/RustyNES/`` with ``dist/`` copied under ``<dir>/RustyNES/``)::

    python3 scripts/perf/web_demo_selfbench.py --firefox /usr/bin/firefox \\
        --dist <dir> --rom tests/roms/ghost/ghost_demo.nes \\
        --work <scratch-dir> --out runs.jsonl --tag webgl

Add ``--pref dom.webgpu.enabled=true`` for the WebGPU path and ``--headless``
for no window. A window appears for the length of the run otherwise; the
browser uses only its own throw-away profile under ``--work``, so a Firefox
the user already has open is not touched. Use only a ROM you may share: the
demo ROM above is CC0-1.0. ``scripts/perf/test_web_perf_tools.py`` tests the
helpers.
"""

from __future__ import annotations

import argparse
import http.server
import importlib.util
import json
import math
import os
import shutil
import signal
import subprocess
import threading
import time
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
DRIVER = os.path.join(HERE, "web_demo_selfbench_driver.js")
PROBE_SRC = "/RustyNES/selfbench.js"

# Sound without a click (the app starts Web Audio from the ROM pick), and no
# first-run, default-browser, telemetry, update or session-restore prompt in
# front of the page. Nothing that changes how the page runs.
BASE_PREFS: dict = {
    "media.autoplay.default": 0,
    "media.autoplay.blocking_policy": 0,
    "browser.shell.checkDefaultBrowser": False,
    "browser.aboutwelcome.enabled": False,
    "browser.startup.homepage_override.mstone": "ignore",
    "startup.homepage_welcome_url": "about:blank",
    "startup.homepage_first_run_url": "about:blank",
    "datareporting.policy.dataSubmissionEnabled": False,
    "datareporting.healthreport.uploadEnabled": False,
    "toolkit.telemetry.reportingpolicy.firstRun": False,
    "app.update.disabledForTesting": True,
    "browser.sessionstore.resume_from_crash": False,
    "browser.tabs.warnOnClose": False,
}


def load_init_js() -> str:
    """``INIT_JS`` from ``web_demo_bench.py``, so both benches use one set of probes."""
    spec = importlib.util.spec_from_file_location(
        "web_demo_bench", os.path.join(HERE, "web_demo_bench.py")
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.INIT_JS


def parse_kv(items: list[str], what: str, as_json: bool) -> dict:
    """``["k=v", ...]`` to a dict; with ``as_json`` each value is parsed as JSON."""
    out: dict = {}
    for item in items:
        key, sep, value = item.partition("=")
        if not sep or not key:
            raise SystemExit(f"{what} {item!r}: expected KEY=VALUE")
        if as_json:
            try:
                out[key] = json.loads(value)
            except json.JSONDecodeError as e:
                raise SystemExit(
                    f'{what} {item!r}: the value must be JSON (true, 0, "text"): {e}'
                ) from None
        else:
            out[key] = value
    return out


def user_js(prefs: dict) -> str:
    """The ``user.js`` text that sets ``prefs``, one ``user_pref`` line each."""
    return "".join(f"user_pref({json.dumps(k)}, {json.dumps(v)});\n" for k, v in prefs.items())


def inject_probes(html: str, src: str = PROBE_SRC) -> str:
    """Put ``<script src>`` first in ``<head>``, before any of the page's own scripts."""
    if html.count("<head>") != 1:
        raise SystemExit("index.html: expected exactly one <head> to inject the probes into")
    return html.replace("<head>", f'<head><script src="{src}"></script>', 1)


def page_url(port: int, warm: float, secs: float, tag: str, close: bool) -> str:
    """The demo's URL with the driver's settings in its query string."""
    q = {"warm": warm, "secs": secs, "tag": tag}
    if close:
        q["close"] = 1
    return f"http://127.0.0.1:{port}/RustyNES/?{urllib.parse.urlencode(q)}"


def finish(result: dict, ok: bool, la0: str, la1: str, extra: dict) -> dict:
    """The row written to ``--out``: the driver's counts plus what the script knows.

    A run that never posted keeps ``timed_out`` true and no rates, so it cannot
    be mistaken for a run that measured zero.
    """
    row = dict(result)
    row.update({"timed_out": not ok, "loadavg_start": la0, "loadavg_end": la1})
    row.update(extra)
    if ok and "fatal" not in row:
        span = row.get("span_s") or 0
        for k in ("present", "raf", "produced"):
            n = row.get(f"{k}_n")
            row[f"{k}_hz"] = round(n / span, 2) if span > 0 and n is not None else None
    return row


def loadavg() -> str:
    """The 1-minute load average (Linux); ``n/a`` elsewhere."""
    try:
        with open("/proc/loadavg") as f:
            return f.read().split()[0]
    except OSError:
        return "n/a"


def prepare_site(dist: str, site: str) -> None:
    """Copy ``dist`` to ``site`` and add the probes and driver as the first script."""
    index = os.path.join(dist, "RustyNES", "index.html")
    if not os.path.isfile(index):
        raise SystemExit(f"--dist: {index} does not exist")
    if os.path.isdir(site):
        shutil.rmtree(site)
    shutil.copytree(dist, site)
    path = os.path.join(site, "RustyNES", "index.html")
    with open(path, encoding="utf-8") as f:
        html = f.read()
    with open(path, "w", encoding="utf-8") as f:
        f.write(inject_probes(html))
    with open(DRIVER, encoding="utf-8") as f:
        driver = f.read()
    with open(os.path.join(site, "RustyNES", "selfbench.js"), "w", encoding="utf-8") as f:
        f.write(load_init_js() + "\n" + driver)


def serve(site: str, port: int, rom: bytes, result: dict, done: threading.Event):
    """Serve ``site``, the ROM at ``/__rom`` and take the driver's POST at ``/__result``."""

    class Handler(http.server.SimpleHTTPRequestHandler):
        extensions_map = {
            **http.server.SimpleHTTPRequestHandler.extensions_map,
            ".wasm": "application/wasm",
            ".js": "text/javascript",
        }

        def __init__(self, *args, **kw):
            super().__init__(*args, directory=site, **kw)

        def log_message(self, *args):
            pass

        def end_headers(self):
            self.send_header("Cache-Control", "no-store")
            super().end_headers()

        def do_GET(self):
            if self.path == "/__rom":
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Length", str(len(rom)))
                self.end_headers()
                self.wfile.write(rom)
                return
            super().do_GET()

        def do_POST(self):
            n = int(self.headers.get("Content-Length", 0))
            body = self.rfile.read(n)
            self.send_response(204)
            self.end_headers()
            if self.path == "/__result" and not done.is_set():
                try:
                    result.update(json.loads(body))
                except json.JSONDecodeError:
                    result["fatal"] = "the driver posted a body that is not JSON"
                done.set()

    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    return httpd


def stop(proc: subprocess.Popen) -> None:
    """Stop the browser this script started: the parent first (so it can exit
    cleanly and stop its own children), then its process group if it lingers."""
    if proc.poll() is None:
        try:
            os.kill(proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            return
    try:
        proc.wait(90)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        proc.wait()


def main() -> None:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    ap.add_argument("--firefox", required=True, help="the browser binary to measure")
    ap.add_argument("--dist", required=True, help="DIR holding RustyNES/index.html")
    ap.add_argument("--rom", required=True)
    ap.add_argument("--work", required=True, help="scratch DIR for the site copy and profile")
    ap.add_argument("--out", required=True, help="JSON lines, appended")
    ap.add_argument("--tag", default="", help="a label copied into the row")
    ap.add_argument("--pref", action="append", default=[], help="KEY=JSON, added to user.js")
    ap.add_argument("--env", action="append", default=[], help="KEY=VALUE for the browser")
    ap.add_argument("--headless", action="store_true")
    ap.add_argument("--close", action="store_true", help="the page closes its window (clean exit)")
    ap.add_argument("--warm", type=float, default=5)
    ap.add_argument("--secs", type=float, default=10)
    ap.add_argument("--port", type=int, default=18900)
    ap.add_argument("--timeout", type=float, default=180, help="seconds to wait for the result")
    a = ap.parse_args()
    if not all(math.isfinite(x) for x in (a.warm, a.secs, a.timeout)):
        raise SystemExit("--warm, --secs and --timeout must be finite numbers")
    if a.warm < 0 or a.secs <= 0 or a.timeout <= 0:
        raise SystemExit("--warm >= 0, --secs > 0, --timeout > 0")
    if not 1 <= a.port <= 65535:
        raise SystemExit("--port: 1 to 65535")
    if not os.path.isfile(a.rom):
        raise SystemExit(f"--rom: {a.rom} does not exist")
    prefs = {**BASE_PREFS, **parse_kv(a.pref, "--pref", as_json=True)}
    if a.close:
        prefs["dom.allow_scripts_to_close_windows"] = True
    env_extra = parse_kv(a.env, "--env", as_json=False)

    os.makedirs(a.work, exist_ok=True)
    site = os.path.join(a.work, "site")
    profile = os.path.join(a.work, "profile")
    prepare_site(a.dist, site)
    if os.path.isdir(profile):
        shutil.rmtree(profile)
    os.makedirs(profile)
    with open(os.path.join(profile, "user.js"), "w", encoding="utf-8") as f:
        f.write(user_js(prefs))
    with open(a.rom, "rb") as f:
        rom = f.read()

    result: dict = {}
    done = threading.Event()
    httpd = serve(site, a.port, rom, result, done)
    cmd = [a.firefox, "-no-remote", "-new-instance", "-profile", profile]
    if a.headless:
        cmd.append("-headless")
    cmd.append(page_url(a.port, a.warm, a.secs, a.tag, a.close))
    la0 = loadavg()
    proc = subprocess.Popen(
        cmd,
        env={**os.environ, **env_extra},
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,  # its own process group, so stop() reaches only it
    )
    try:
        ok = done.wait(a.timeout)
        la1 = loadavg()
        if a.close and ok:
            try:
                proc.wait(120)  # the page closes its window; let the browser exit
            except subprocess.TimeoutExpired:
                pass
    finally:
        stop(proc)
        httpd.shutdown()
        httpd.server_close()
    row = finish(
        result,
        ok,
        la0,
        la1,
        {
            "prefs_extra": a.pref,
            "env_extra": a.env,
            "headless": a.headless,
            "firefox": os.path.basename(a.firefox),
            "time": time.strftime("%H:%M:%S"),
        },
    )
    line = json.dumps(row)
    print(line, flush=True)
    with open(a.out, "a", encoding="utf-8") as f:
        f.write(line + "\n")


if __name__ == "__main__":
    main()
