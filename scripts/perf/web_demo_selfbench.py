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
   result endpoint (``/__result``) that accepts one JSON object carrying this
   run's random token (written into the injected script, never onto the
   command line), and nothing else;
3. it starts the browser with a fresh, throw-away profile (``-no-remote
   -new-instance -profile``) whose ``user.js`` allows sound without a click and
   silences first-run prompts, plus any ``--pref``; the browser's own output
   goes to ``<work>/browser.log``;
4. the driver waits for the app's graphics surface (WebGPU or WebGL2, at most
   ``--ready`` s), hands it the ROM through the page's own ``#rom-input``
   change event, warms up ``--warm`` s from the first emulated frame, counts
   ``--secs`` s and POSTs the counts back;
5. the script stops the browser it started (the process group it created,
   never anything else) and appends one JSON line to ``--out``.

Each line carries the emulated rate (``produced_hz``: one ``postMessage`` to
the AudioWorklet per emulated frame), the ``requestAnimationFrame`` callback
rate (``raf_hz``), the rate of pictures drawn (``present_hz``; what counts as
one on each path is in ``web_demo_bench.py``'s header, and ``graphics`` names
the path), the frames
emulated in each whole second after the ROM load (``per_sec_from_rom``, binned
from the frame timestamps), the browser's user agent, the 1-minute load
average at the start and end, ``--tag``, what was set (``prefs_extra``,
``env_extra``, values included: pass no secret with ``--env``) and how the run ended (``timed_out``, ``browser_exited_early``,
``clean_exit``, ``returncode``, and ``profile_written`` when a Gecko profile
was asked for). A page that counted no emulated frame at all after the ROM
load posts ``fatal`` instead of a zero rate (the ROM was refused, or the audio
fell back to a ScriptProcessorNode, which the AudioWorklet probe cannot see). A run that never posted has no rates, so it
cannot be mistaken for one that measured zero; the script then exits 1.

``--close`` makes the page close its own window after posting, so the browser
can exit cleanly; a Gecko profile requested with ``--env
MOZ_PROFILER_STARTUP=1 --env MOZ_PROFILER_SHUTDOWN=<file>`` is written only on
a clean exit (a SIGTERM wrote none). If the browser has to be stopped instead,
the row says ``clean_exit: false`` and the script exits 1, as it does when
the requested profile file was not written by this run. ``clean_exit`` is null
when ``--firefox`` is a launcher that left the browser running: its own exit
status says nothing about the browser's. ``--work`` is held by a
lock file for the run, so two invocations cannot share it.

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
helpers and the result endpoint.
"""

from __future__ import annotations

import argparse
import contextlib
import fcntl
import functools
import http.server
import importlib.util
import json
import math
import os
import re
import secrets
import shutil
import signal
import stat
import subprocess
import sys
import threading
import time
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
DRIVER = os.path.join(HERE, "web_demo_selfbench_driver.js")
PROBE_SRC = "/RustyNES/selfbench.js"
# The driver's result is a few kilobytes; anything far larger is not it.
MAX_RESULT_BYTES = 1 << 20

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

HEAD_TAG = re.compile(r"<head(\s[^>]*)?>", re.IGNORECASE)


@functools.cache
def load_init_js() -> str:
    """``INIT_JS`` from ``web_demo_bench.py``, so both benches use one set of probes."""
    path = os.path.join(HERE, "web_demo_bench.py")
    spec = importlib.util.spec_from_file_location("web_demo_bench", path)
    if spec is None or spec.loader is None:
        raise SystemExit(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.INIT_JS


def parse_kv(items: list[str], what: str, as_pref: bool) -> dict:
    """``["k=v", ...]`` to a dict.

    With ``as_pref`` each value is JSON and must be what ``user.js`` can hold:
    a boolean, an integer or a string (a float, null, list or object would be
    written as a line Firefox ignores).
    """
    out: dict = {}
    for item in items:
        key, sep, value = item.partition("=")
        if not sep or not key:
            raise SystemExit(f"{what} {item!r}: expected KEY=VALUE")
        if as_pref:
            try:
                parsed = json.loads(value)
            except json.JSONDecodeError as e:
                raise SystemExit(
                    f'{what} {item!r}: the value must be JSON (true, 0, "text"): {e}'
                ) from None
            if not isinstance(parsed, (bool, int, str)):
                raise SystemExit(f"{what} {item!r}: a pref is a boolean, an integer or a string")
            out[key] = parsed
        else:
            out[key] = value
    return out


def user_js(prefs: dict) -> str:
    """The ``user.js`` text that sets ``prefs``, one ``user_pref`` line each."""
    return "".join(f"user_pref({json.dumps(k)}, {json.dumps(v)});\n" for k, v in prefs.items())


def inject_probes(html: str, src: str = PROBE_SRC) -> str:
    """Put ``<script src>`` first in ``<head>``, before any of the page's own scripts."""
    heads = HEAD_TAG.findall(html)
    if len(heads) != 1:
        raise SystemExit("index.html: expected exactly one <head> to inject the probes into")
    return HEAD_TAG.sub(lambda m: f'{m.group(0)}<script src="{src}"></script>', html, count=1)


def page_url(port: int, warm: float, secs: float, ready: float, tag: str, close: bool) -> str:
    """The demo's URL with the driver's settings in its query string."""
    q = {"warm": warm, "secs": secs, "ready": ready, "tag": tag}
    if close:
        q["close"] = 1
    return f"http://127.0.0.1:{port}/RustyNES/?{urllib.parse.urlencode(q)}"


def finish(
    result: dict, ok: bool, la0: str, la1: str, extra: dict, exited_early: bool = False
) -> dict:
    """The row written to ``--out``: the driver's counts plus what the script knows.

    A run that never posted keeps ``timed_out`` true and no rates, so it cannot
    be mistaken for a run that measured zero. ``extra`` wins over the driver's
    keys, so ``tag`` is the script's own even when the page posted nothing.
    """
    # Rates come from this function only; a posted rate is not one.
    row = {k: v for k, v in result.items() if not k.endswith("_hz")}
    row.update(
        {
            # A browser that died at once did not time out.
            "timed_out": not ok and not exited_early,
            "browser_exited_early": exited_early,
            "loadavg_start": la0,
            "loadavg_end": la1,
        }
    )
    row.update(extra)
    if ok and not row.get("fatal"):
        bad = [k for k in COUNT_KEYS if not is_number(row.get(k)) or row[k] < 0]
        if bad:
            row["fatal"] = "the driver posted no finite count >= 0 for " + ", ".join(bad)
            for k in bad:
                row[k] = None
            return row
        span = row["span_s"]
        if span <= 0:
            row["fatal"] = f"span_s {span} is not a positive span"
            return row
        try:
            rates = {k: row[f"{k}_n"] / span for k in ("present", "raf", "produced")}
        except OverflowError:
            rates = {"produced": math.inf}
        if not all(math.isfinite(r) for r in rates.values()):
            row["fatal"] = "a rate is not finite"
            return row
        for k, r in rates.items():
            row[f"{k}_hz"] = round(r, 2)
    return row


COUNT_KEYS = ("span_s", "present_n", "raf_n", "produced_n")


def reject_constant(name: str) -> None:
    """``json.loads`` hook: NaN and Infinity are not JSON, and not a count."""
    raise ValueError(f"{name} is not a JSON number")


def is_number(x: object) -> bool:
    """A finite int or float, and not a bool (which is an int in Python)."""
    if not isinstance(x, (int, float)) or isinstance(x, bool):
        return False
    try:
        return math.isfinite(x)
    except OverflowError:  # an int too large for a float (JSON allows it)
        return False


def run_failed(row: dict) -> bool:
    """Whether the row is not a measurement (the script then exits 1)."""
    return bool(failure_reasons(row))


def failure_reasons(row: dict) -> list[str]:
    """What made the row not a measurement, for the stderr line."""
    out = [k for k in ("timed_out", "fatal", "browser_exited_early") if row.get(k)]
    out += [f"{k} false" for k in ("clean_exit", "profile_written") if row.get(k) is False]
    return out


def on_sigterm(signum, frame) -> None:
    """Turn the first SIGTERM into SystemExit, so the finally blocks stop the
    browser and release the lock; ignore any further one, which would
    otherwise abort that teardown half-way."""
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    sys.exit(128 + signal.SIGTERM)


def wait_group(proc: subprocess.Popen, timeout: float) -> bool:
    """Wait for the browser's whole process group to empty (a launcher may
    exit first and leave the browser running); True if it did in time."""
    end = time.monotonic() + timeout
    try:
        proc.wait(timeout)
    except subprocess.TimeoutExpired:
        return False
    while signal_group(proc.pid, 0):
        if time.monotonic() >= end:
            return False
        time.sleep(0.2)
    return True


def browser_exit(proc: subprocess.Popen, timeout: float, settle: float = 3) -> bool | None:
    """Whether the browser closed itself cleanly: True, False, or None when nobody can say.

    The status that can be read is the started program's. When that one leaves a process running
    (a launcher script) its status is not the browser's, so a zero from it says nothing. A
    browser's own helpers may outlive it by a moment, which ``settle`` allows for.
    """
    end = time.monotonic() + timeout
    try:
        proc.wait(timeout)
    except subprocess.TimeoutExpired:
        return False
    alone = wait_group(proc, settle)
    if not alone and not wait_group(proc, max(0.0, end - time.monotonic())):
        return False
    if proc.returncode != 0:
        return False
    return True if alone else None


def resolve_browser(name: str) -> str:
    """The browser executable: a path, or a bare name looked up on PATH as
    ``Popen`` would (``firefox``), so a missing one fails before the run."""
    found = shutil.which(name)
    if found is None:
        raise SystemExit(f"--firefox: {name} is not an executable file or a command on PATH")
    return found


def loadavg() -> str:
    """The 1-minute load average (Linux); ``n/a`` elsewhere."""
    try:
        with open("/proc/loadavg") as f:
            return f.read().split()[0]
    except OSError:
        return "n/a"


def remove_tree(path: str) -> None:
    """Remove a directory this script made earlier; refuse a symlink or a file."""
    if os.path.islink(path) or (os.path.exists(path) and not os.path.isdir(path)):
        raise SystemExit(f"{path}: not a directory this script made; remove it yourself")
    if os.path.isdir(path):
        make_writable(path)  # a copy cut short before make_writable ran
        shutil.rmtree(path)


def overlaps(a: str, b: str) -> bool:
    """Whether one path is, or lies inside, the other (after resolving links)."""
    ra, rb = os.path.realpath(a), os.path.realpath(b)
    return os.path.commonpath([ra, rb]) in (ra, rb)


def probe_script(token: str, driver: str) -> str:
    """The injected script: this run's token, the bench's probes, then the driver.

    The token lives here rather than in the page URL, so it never appears on
    the browser's command line (``ps``). Each part ends in ``;`` so no part
    can be parsed as a call on the one before it.
    """
    return f"window.__selfbenchToken = {json.dumps(token)};\n{load_init_js()};\n{driver}"


def make_writable(root: str) -> None:
    """Give the owner write access throughout ``root`` (a copy this script made).

    Symlinks are left alone: chmod would follow them out of ``root``, and a
    browser profile holds a dangling one (Firefox's ``lock``).
    """
    if os.path.islink(root):
        return
    # Before the walk, and each folder's own folders before it goes on: a folder that cannot be
    # listed is left out by `os.walk` without a word.
    os.chmod(root, os.lstat(root).st_mode | 0o700)
    for dirpath, dirnames, filenames in os.walk(root):
        for bits, names in ((0o700, dirnames), (0o200, filenames)):
            for name in (os.path.join(dirpath, n) for n in names):
                st = os.lstat(name)
                if not stat.S_ISLNK(st.st_mode):
                    os.chmod(name, st.st_mode | bits)


# The lock of a run, which stays, and so the mark of a folder that a run may clear.
LOCK = ".selfbench.lock"


def check_paths(work: str, dist: str, rom: str, out: str) -> None:
    """Refuse a layout in which the run would write into, or delete, its inputs.

    The run replaces ``<work>/site`` and ``<work>/profile`` and writes a lock
    file into ``--work``, so ``--work`` and ``--dist`` must not contain each
    other, and neither the ROM nor ``--out`` may lie inside ``--work``. A folder
    with files that no run has used is somebody else's.
    """
    if overlaps(work, dist):
        raise SystemExit("--work and --dist must not contain each other")
    real_work = os.path.realpath(work)
    for name, path in (("--rom", rom), ("--out", out)):
        if os.path.commonpath([real_work, os.path.realpath(path)]) == real_work:
            raise SystemExit(f"{name} must not lie inside --work")
    if os.path.isdir(work) and os.listdir(work) and not os.path.isfile(os.path.join(work, LOCK)):
        raise SystemExit(f"--work: {work} holds files and is not a work folder of this script")


def prepare_site(dist: str, site: str, token: str) -> None:
    """Copy ``dist`` to ``site`` and add the probes and driver as the first script."""
    index = os.path.join(dist, "RustyNES", "index.html")
    if not os.path.isfile(index):
        raise SystemExit(f"--dist: {index} does not exist")
    if overlaps(dist, site):
        raise SystemExit("--work and --dist must not contain each other")
    remove_tree(site)
    shutil.copytree(dist, site)
    make_writable(site)  # a read-only build output is copied read-only
    path = os.path.join(site, "RustyNES", "index.html")
    with open(path, encoding="utf-8") as f:
        html = f.read()
    with open(path, "w", encoding="utf-8") as f:
        f.write(inject_probes(html))
    with open(DRIVER, encoding="utf-8") as f:
        driver = f.read()
    js = os.path.join(site, "RustyNES", "selfbench.js")
    with contextlib.suppress(FileNotFoundError):
        os.unlink(js)  # a fresh file, so it is 0600 before the token is in it
    with open(os.open(js, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w", encoding="utf-8") as f:
        f.write(probe_script(token, driver))


class ResultBox:
    """The one result of a run, shared by the server's threads and the run.

    ``offer`` stores the first object it is given while the box is open;
    ``close`` shuts it and returns what was stored (or None). Both hold the
    lock, so a POST that arrives while the run is giving up can neither land
    half-way into a row nor change it after ``close``.
    """

    def __init__(self):
        self.lock = threading.Lock()
        self.done = threading.Event()
        self.result: dict | None = None
        self.closed = False

    def offer(self, body: dict) -> bool:
        with self.lock:
            if self.closed or self.result is not None:
                return False
            self.result = dict(body)
            self.done.set()
            return True

    def close(self) -> dict | None:
        with self.lock:
            self.closed = True
            return None if self.result is None else dict(self.result)


def serve(site: str, port: int, rom: bytes, token: str, box: ResultBox):
    """Serve ``site`` and the ROM at ``/__rom``; take one result at ``/__result``.

    The result must be a same-origin ``application/json`` POST carrying this
    run's token (``?token=``, from the injected script), so a POST from any
    other page on the host is refused, and must be one JSON object of at most
    ``MAX_RESULT_BYTES``. The first accepted result wins (``ResultBox``). This guards a run
    against other web pages in a browser on the host; it does not guard
    against another local user, who can fetch the token over loopback.
    """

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
            # Another site's page may not load these (the token is in
            # selfbench.js) or sniff them into another type.
            self.send_header("Cross-Origin-Resource-Policy", "same-origin")
            self.send_header("X-Content-Type-Options", "nosniff")
            super().end_headers()

        def do_GET(self):
            if urllib.parse.urlsplit(self.path).path == "/__rom":
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Length", str(len(rom)))
                self.end_headers()
                self.wfile.write(rom)
                return
            super().do_GET()

        def do_POST(self):
            parts = urllib.parse.urlsplit(self.path)
            if parts.path != "/__result":
                self.send_error(404)
                return
            # The driver's request is same-origin with a JSON body: anything
            # else (a form or text/plain post from another site) is refused
            # before the token is even looked at.
            if self.headers.get("Sec-Fetch-Site", "same-origin") != "same-origin":
                self.send_error(403)
                return
            ctype = self.headers.get("Content-Type", "").split(";")[0].strip().lower()
            if ctype != "application/json":
                self.send_error(415)
                return
            got = urllib.parse.parse_qs(parts.query).get("token", [""])[0]
            if not secrets.compare_digest(got.encode(), token.encode()):
                self.send_error(403)
                return
            try:
                n = int(self.headers.get("Content-Length", ""))
            except ValueError:
                self.send_error(411)
                return
            if n <= 0:
                self.send_error(400, "empty body")
                return
            if n > MAX_RESULT_BYTES:
                self.send_error(413)
                return
            try:
                body = json.loads(self.rfile.read(n), parse_constant=reject_constant)
            except (json.JSONDecodeError, UnicodeDecodeError, ValueError, RecursionError):
                body = None
            if not isinstance(body, dict):
                self.send_error(400, "expected one JSON object")
                return
            box.offer(body)
            self.send_response(204)
            self.end_headers()

    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    return httpd


def wait_for(done: threading.Event, proc: subprocess.Popen, timeout: float) -> tuple[bool, bool]:
    """Wait for the result or the browser's exit, whichever comes first.

    Returns (posted, exited_early): a browser that fails to start (no display,
    a bad flag) ends the wait at once instead of after ``timeout``. A launcher
    that exits while its children run on does not count as an exit.
    """
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if done.wait(min(0.5, max(0.0, end - time.monotonic()))):
            return True, False
        # A launcher may exit and leave the browser running in its group;
        # only an empty group is a browser that died.
        if proc.poll() is not None and not signal_group(proc.pid, 0):
            return done.is_set(), not done.is_set()
    return done.is_set(), False


def signal_group(pgid: int, sig: int) -> bool:
    """Send ``sig`` to the process group; False once the group is empty."""
    try:
        os.killpg(pgid, sig)
        return True
    except (ProcessLookupError, PermissionError):  # PermissionError: not ours any more
        return False


def stop(proc: subprocess.Popen, grace: float = 90) -> None:
    """Stop the browser this script started: the parent first (so it can exit
    cleanly and stop its own children), then whatever is left of the process
    group it was started in (``start_new_session``), which holds only it and
    its descendants."""
    launcher_gone = proc.poll() is not None
    if not launcher_gone:
        try:
            os.kill(proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    try:
        proc.wait(grace)
    except subprocess.TimeoutExpired:
        signal_group(proc.pid, signal.SIGKILL)
        proc.wait()
    # A launcher that exits while its children run on leaves them in the group. If it went before
    # this call, the browser among them hears of the stop only now and gets the whole grace.
    if signal_group(proc.pid, signal.SIGTERM):
        end = time.monotonic() + (grace if launcher_gone else 5)
        while time.monotonic() < end and signal_group(proc.pid, 0):
            time.sleep(0.2)
        signal_group(proc.pid, signal.SIGKILL)


@contextlib.contextmanager
def work_lock(work: str):
    """Hold ``<work>/.selfbench.lock`` for the run, so a second invocation on the
    same --work cannot replace the site or profile a live run is serving.

    The kernel's lock on the open file, not the file's presence: it ends with the process however
    that ends, so a killed run leaves nothing to clean up. The file itself stays (removing it
    could take it from under a run that has just opened it)."""
    os.makedirs(work, exist_ok=True)
    path = os.path.join(work, LOCK)
    # Not inherited by the browser (Python's descriptors are not), which may outlive this script.
    with open(path, "a+") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            f.seek(0)
            raise SystemExit(f"{path}: run {f.read().strip() or '?'} is using --work") from None
        f.truncate(0)
        f.write(str(os.getpid()))
        f.flush()
        yield


def file_state(path: str | None) -> tuple | None:
    """(inode, size, mtime_ns) of the regular file at ``path``, or None if there is none."""
    if not path:
        return None
    try:
        st = os.stat(path)
    except OSError:
        return None
    if not stat.S_ISREG(st.st_mode):
        return None
    return (st.st_ino, st.st_size, st.st_mtime_ns)


def profile_outcome(env_extra: dict, before: tuple | None) -> bool | None:
    """Whether a requested Gecko shutdown profile was written by this run.

    ``None`` when none was requested. Otherwise True only if the file is
    non-empty and differs from what was there before the browser started
    (``before``, from ``file_state``), so a previous run's file at the same
    path never counts, however recent.
    """
    path = env_extra.get("MOZ_PROFILER_SHUTDOWN")
    if not path:
        return None
    after = file_state(path)
    return after is not None and after[1] > 0 and after != before


def main() -> int:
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
    ap.add_argument(
        "--ready", type=float, default=15, help="seconds to wait for the app's graphics surface"
    )
    ap.add_argument("--warm", type=float, default=5)
    ap.add_argument("--secs", type=float, default=10)
    ap.add_argument("--port", type=int, default=18900)
    ap.add_argument("--timeout", type=float, default=180, help="seconds to wait for the result")
    a = ap.parse_args()
    # A SIGTERM to this script runs the finally blocks (stop the browser,
    # release the lock) instead of killing it in place.
    signal.signal(signal.SIGTERM, on_sigterm)
    if not all(math.isfinite(x) for x in (a.ready, a.warm, a.secs, a.timeout)):
        raise SystemExit("--ready, --warm, --secs and --timeout must be finite numbers")
    if a.ready <= 0 or a.warm < 0 or a.secs <= 0:
        raise SystemExit("--ready > 0, --warm >= 0, --secs > 0")
    if a.timeout <= a.ready + a.warm + a.secs:
        raise SystemExit("--timeout must exceed --ready + --warm + --secs")
    if not 0 <= a.port <= 65535:
        raise SystemExit("--port: 0 (any free port) to 65535")
    if not os.path.isfile(a.rom):
        raise SystemExit(f"--rom: {a.rom} does not exist")
    browser = resolve_browser(a.firefox)  # fail before any work, not after it
    if os.path.exists(a.out):
        if os.path.isdir(a.out) or not os.access(a.out, os.W_OK):
            raise SystemExit(f"--out: {a.out} exists and is not writable")
    else:
        out_dir = os.path.dirname(os.path.abspath(a.out))
        if not os.path.isdir(out_dir) or not os.access(out_dir, os.W_OK):
            raise SystemExit(f"--out: {out_dir} is not a writable directory")
    check_paths(a.work, a.dist, a.rom, a.out)
    prefs = {**BASE_PREFS, **parse_kv(a.pref, "--pref", as_pref=True)}
    if a.close:
        prefs["dom.allow_scripts_to_close_windows"] = True
    env_extra = parse_kv(a.env, "--env", as_pref=False)

    with work_lock(a.work):
        return run(a, browser, prefs, env_extra)


def run(a: argparse.Namespace, browser: str, prefs: dict, env_extra: dict) -> int:
    """One measured run, with ``--work`` held by the caller."""
    site = os.path.join(a.work, "site")
    profile = os.path.join(a.work, "profile")
    token = secrets.token_hex(16)
    prepare_site(a.dist, site, token)
    remove_tree(profile)
    os.makedirs(profile)
    with open(os.path.join(profile, "user.js"), "w", encoding="utf-8") as f:
        f.write(user_js(prefs))
    with open(a.rom, "rb") as f:
        rom = f.read()

    box = ResultBox()
    cmd = [browser, "-no-remote", "-new-instance", "-profile", profile]
    if a.headless:
        cmd.append("-headless")
    la0 = la1 = loadavg()
    profile_before = file_state(env_extra.get("MOZ_PROFILER_SHUTDOWN"))
    ok = exited_early = False
    result = None
    clean_exit = None
    returncode = None
    proc = httpd = None
    try:
        httpd = serve(site, a.port, rom, token, box)
        port = httpd.server_address[1]  # the bound one, so --port 0 works
        cmd.append(page_url(port, a.warm, a.secs, a.ready, a.tag, a.close))
        with open(os.path.join(a.work, "browser.log"), "wb") as log:
            proc = subprocess.Popen(
                cmd,
                env={**os.environ, **env_extra},
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,  # its own process group, so stop() reaches only it
            )
            ok, exited_early = wait_for(box.done, proc, a.timeout)
            # Shut the box now: a late POST cannot change the row after this.
            result = box.close()
            ok = result is not None
            exited_early = exited_early and not ok
            la1 = loadavg()
            if a.close and ok:
                # The page closes its window; let the browser exit. Only a zero
                # status counts as clean (a crash while writing a profile is
                # not), and the group has to empty too: stopping the browser
                # behind a launcher early loses the profile.
                clean_exit = browser_exit(proc, 120)
    finally:
        box.close()
        if proc is not None:
            # A browser that already failed to close itself gets a short grace.
            stop(proc, grace=10 if clean_exit is False else 90)
            returncode = proc.returncode
        if httpd is not None:
            httpd.shutdown()
            httpd.server_close()
    row = finish(
        result or {},
        ok,
        la0,
        la1,
        {
            "tag": a.tag,
            "prefs_extra": a.pref,
            # Values too: they are what was set. Do not pass secrets with --env.
            "env_extra": a.env,
            "headless": a.headless,
            "firefox": browser,  # the resolved path: two builds stay apart
            "clean_exit": clean_exit,
            "returncode": returncode,
            "profile_written": profile_outcome(env_extra, profile_before),
            "time": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        },
        exited_early=exited_early,
    )
    line = json.dumps(row, allow_nan=False)
    print(line, flush=True)
    with open(a.out, "a", encoding="utf-8") as f:
        f.write(line + "\n")
    if run_failed(row):
        print(
            f"run failed (see {os.path.join(a.work, 'browser.log')}): "
            + ", ".join(failure_reasons(row)),
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
