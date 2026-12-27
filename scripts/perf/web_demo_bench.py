#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Interleaved A/B frame-pacing benchmark of the WebAssembly demo (T-WEB-PERF).

Why this exists
---------------
The browser build had no instrument of its own. The debugger's Performance
panel reports what the app thinks it did; it cannot say whether the browser
presented a frame, how busy the main thread was, or how much CPU a frame
cost. This script drives the demo from outside, in a real browser, and records

* ``present``: every picture the app draws. On the WebGPU path that is a
  ``GPUCanvasContext.getCurrentTexture()`` call; WebGL2 has no such call, so
  there it is a script task that draws to the canvas's own framebuffer,
  counted once (``graphics`` says which path the run took);
* ``raf``: the browser's own ``requestAnimationFrame`` cadence, from a probe
  loop, which is what the page's main thread can sustain;
* ``produced``: every ``postMessage`` on the ``AudioWorkletNode``'s port, one
  per emulated frame (the producer posts each frame's audio batch; the page
  sends nothing else to the worklet but one message when a game is loaded, which
  is before the window; the worklet posts its own health counters the
  other way, on the worklet side of the port);
* long tasks (``PerformanceObserver``; ``None`` where the browser has no Long
  Tasks API, as in Firefox), the canvas's drawing-buffer size, the number of
  ``GPUCanvasContext.configure`` calls inside the window, the WebGPU
  adapter, and the launched browser's engine name and version
  (``browser_name``, ``browser_version``), so a row names the build it
  measured;
* (Chromium) the renderer process's CPU seconds over the window, from
  ``SystemInfo.getProcessInfo``, divided by the produced frames: the page's
  own process, and no figure if that one did not live through the window. CPU time is
  far less sensitive to other load on the machine than wall time, so it is the
  number to compare between two machines or two load levels; a busy host
  still inflates it (shared cores, lower clocks), so record the load.

Variants run interleaved (A, B, B, A, A, B, ...), each in a fresh browser with a
fresh profile, so that a change in machine load lands on both. The 1-minute
load average is recorded at the start and end of every run.

What it does NOT prove
----------------------
* Headless Chromium has no GPU on most Linux hosts: WebGPU falls back to
  SwiftShader, a CPU rasteriser, which turns every GPU pass into main-process
  CPU work. Use ``--headed`` for numbers that mean anything about drawing
  (the adapter is printed: ``nvidia|ampere`` is real, ``google|swiftshader``
  is not).
* Playwright's Firefox is its own build of Firefox, not the one users run.
  Its 148.0.2 build (measured 2026-12-22) runs WebAssembly without the
  optimising compiler, with or without automation attached, and slower still
  than Mozilla's Firefox does with that compiler turned off (why was not
  established). On one loaded host (load 14-28) it gave about a third of the
  frame rate of Mozilla's Firefox 162, with a core that cost about 4.9 times
  as much per frame (T-WEB-FIREFOX-SLOW, ``docs/performance.md``).
  ``--browser firefox`` figures describe page behaviour (errors, configure
  calls, canvas size), not speed; every row names the launched build
  (``browser_version``), so re-check this when it changes. Measure a real
  Firefox's speed with ``scripts/perf/web_demo_selfbench.py``.
* One machine. No comparison between two runs at different load levels is
  valid on the wall-time columns.

Usage (from the repository root, after ``trunk build --release --public-url
/RustyNES/`` of each variant, each ``dist/`` copied under ``<dir>/RustyNES/``)::

    python3 scripts/perf/web_demo_bench.py --rom tests/roms/ghost/ghost_demo.nes \\
        --variants base=<dir-a> cand=<dir-b> --rounds 4 --headed --out ab.jsonl

``--profile-dir`` also writes a CDP sampling profile (``.cpuprofile``) of each
run; ``scripts/perf/web_profile_breakdown.py`` summarises one. Requires the
``playwright`` Python package and its browsers (``playwright install``).
Use only a ROM you may share: the default demo ROM above is CC0-1.0.
``scripts/perf/test_web_perf_tools.py`` tests the arithmetic of both scripts.
"""

from __future__ import annotations

import argparse
import functools
import http.server
import json
import math
import os
import re
import sys
import threading
import time

# Installed before any page script runs. Wraps the three browser entry points
# the app uses once per frame, and starts a rAF probe loop.
INIT_JS = r"""
(() => {
  const w = window;
  w.__bench = { presents: [], raf: [], produced: [], longtasks: [], cfgs: [], gl: [],
    worklet: false, longtaskApi: false };
  const gp = w.GPUCanvasContext && GPUCanvasContext.prototype;
  if (gp) {
    const orig = gp.getCurrentTexture;
    // Recorded only after the call returns, so a call that throws is not
    // counted as a present (or as a configured surface below).
    gp.getCurrentTexture = function () {
      const t = performance.now();
      const r = orig.apply(this, arguments);
      w.__bench.presents.push(t);
      return r;
    };
    const oc = gp.configure;
    gp.configure = function (c) {
      const t = performance.now();
      const r = oc.apply(this, arguments);
      w.__bench.cfgs.push([t, this.canvas.width, this.canvas.height]);
      return r;
    };
  }
  // WebGL2 has no call that means "present": the browser shows what a script task left in the
  // canvas's own framebuffer. So a present there is a task that draws to it, counted once.
  const gctx = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (kind) {
    const c = gctx.apply(this, arguments);
    if (c && kind === 'webgl2' && !w.__bench.gl.includes(c)) w.__bench.gl.push(c);
    return c;
  };
  const g2 = w.WebGL2RenderingContext && WebGL2RenderingContext.prototype;
  if (g2) {
    const offscreen = new WeakSet();
    let counted = false;
    const bind = g2.bindFramebuffer;
    g2.bindFramebuffer = function (target, fb) {
      if (target !== g2.READ_FRAMEBUFFER) {
        if (fb) offscreen.add(this); else offscreen.delete(this);
      }
      return bind.apply(this, arguments);
    };
    for (const name of ['drawArrays', 'drawElements', 'drawArraysInstanced',
      'drawElementsInstanced', 'blitFramebuffer']) {
      const draw = g2[name];
      if (!draw) continue;
      g2[name] = function () {
        const t = performance.now();
        const r = draw.apply(this, arguments);
        if (!counted && !offscreen.has(this)) {
          counted = true;
          queueMicrotask(() => { counted = false; });
          w.__bench.presents.push(t);
        }
        return r;
      };
    }
  }
  const opm = MessagePort.prototype.postMessage;
  MessagePort.prototype.postMessage = function () {
    const t = performance.now();
    const r = opm.apply(this, arguments);
    if (this.__nes) w.__bench.produced.push(t);
    return r;
  };
  if (w.AudioWorkletNode) {
    const desc = Object.getOwnPropertyDescriptor(AudioWorkletNode.prototype, 'port');
    if (desc && desc.get) {
      Object.defineProperty(AudioWorkletNode.prototype, 'port', {
        get() {
          const p = desc.get.call(this);
          p.__nes = true;
          w.__bench.worklet = true;
          return p;
        },
        configurable: true, enumerable: desc.enumerable });
    }
  }
  const loop = (t) => { w.__bench.raf.push(t); requestAnimationFrame(loop); };
  requestAnimationFrame(loop);
  // Asked first: Firefox takes the call for a type it does not have, and only logs a warning.
  if (w.PerformanceObserver && (PerformanceObserver.supportedEntryTypes || []).includes('longtask')) {
    new PerformanceObserver((l) => {
      for (const e of l.getEntries()) w.__bench.longtasks.push([e.startTime, e.duration]);
    }).observe({ type: 'longtask', buffered: true });
    w.__bench.longtaskApi = true;
  }
})();
"""

# What the page hands back: everything in __bench but the WebGL contexts, which cannot be copied.
BENCH_JS = (
    "(() => { const { gl, ...rest } = window.__bench; return { ...rest, gl: gl.length }; })()"
)
# The app has its surface: a WebGPU one configured, or a WebGL2 context made.
READY_JS = "window.__bench.cfgs.length > 0 || window.__bench.gl.length > 0"

ADAPTER_JS = """async () => { try { if (!navigator.gpu) return 'no-webgpu';
  const a = await navigator.gpu.requestAdapter();
  if (!a) return 'no-adapter'; const i = a.info || {};
  return [i.vendor, i.architecture, i.device, i.description].join('|'); }
  catch (e) { return 'err ' + e; } }"""

CANVAS_JS = """(() => { const c = document.querySelector('#nes-canvas') || document.querySelector('canvas');
  return c ? [c.width, c.height, c.clientWidth, c.clientHeight, devicePixelRatio] : null; })()"""

BROWSERS = ("chrome", "chromium", "firefox")
VARIANT_NAME = re.compile(r"^[A-Za-z0-9_.-]+$")


def percentile(xs: list[float], p: float) -> float:
    """Linear-interpolated percentile of a non-empty ``xs`` (``p`` in 0..100)."""
    s = sorted(xs)
    k = (len(s) - 1) * p / 100.0
    f = int(k)
    c = min(f + 1, len(s) - 1)
    return s[f] + (s[c] - s[f]) * (k - f)


def window(ts: list[float], t0: float, t1: float) -> list[float]:
    """The timestamps inside ``[t0, t1]``, in order."""
    return [t for t in ts if t0 <= t <= t1]


def intervals(ts: list[float]) -> list[float]:
    """Successive differences of ``ts``."""
    return [b - a for a, b in zip(ts, ts[1:])]


def summarize(name: str, ts: list[float], secs: float) -> dict:
    """Event count and rate, and interval percentiles, of the events ``ts``.

    The rate is events per second (``len(ts) / secs``, the same count the
    CPU-per-frame column divides by); the interval columns need two events
    and are ``None`` with fewer.
    """
    iv = intervals(ts)
    out = {f"{name}_n": len(ts), f"{name}_hz": round(len(ts) / secs, 2) if secs > 0 else None}
    keys = ("p50", "p95", "p99", "max", "gt20", "gt33")
    if not iv:
        out.update({f"{name}_{k}": None for k in keys})
        return out
    out.update(
        {
            f"{name}_p50": round(percentile(iv, 50), 2),
            f"{name}_p95": round(percentile(iv, 95), 2),
            f"{name}_p99": round(percentile(iv, 99), 2),
            f"{name}_max": round(max(iv), 2),
            f"{name}_gt20": sum(1 for x in iv if x > 20),
            f"{name}_gt33": sum(1 for x in iv if x > 33.4),
        }
    )
    return out


def cpu_deltas(before: dict, after: dict) -> dict:
    """Per-type CPU seconds spent inside the window, from per-process totals.

    Only processes present at both ends count, so one that exits or starts
    inside the window adds nothing (its partial time is unknown) rather than a
    negative or inflated figure.
    """
    out: dict = {}
    for key, v in after.items():
        if key in before:
            kind = key[0]
            out[f"cpu_{kind}_s"] = out.get(f"cpu_{kind}_s", 0.0) + max(v - before[key], 0.0)
    return {k: round(v, 3) for k, v in out.items()}


def page_renderer_s(before: dict, after: dict) -> float | None:
    """CPU seconds the page's own renderer process spent inside the window.

    A browser can keep a spare renderer beside the page's. The page's is the one that has used the
    most by the end of the warm-up, with an emulator running in it. ``None`` when that process is
    not there at the end: it crashed or was replaced, and its time is unknown.
    """
    renderers = {k: v for k, v in before.items() if k[0] == "renderer"}
    if not renderers:
        return None
    page = max(renderers, key=renderers.__getitem__)
    return max(after[page] - before[page], 0.0) if page in after else None


def run_problems(row: dict) -> list[str]:
    """What makes a run no measurement, in words; empty for a good one."""
    if row["graphics"] is None:
        return ["the app made no graphics surface (neither WebGPU nor WebGL2)"]
    if not row["worklet"]:
        return ["the app used no AudioWorklet, so its emulated frames cannot be counted"]
    if not row["produced_n"]:
        return ["no emulated frame was counted (was the ROM refused?)"]
    return []


def profile_name(variant: str, round_no: int, run_id: str) -> str:
    """The file name of one run's profile. ``--out`` is appended to, so a second invocation must
    not write over the profiles its earlier rows go with."""
    return f"{variant}-r{round_no}-{run_id}.cpuprofile"


def is_error_message(kind: str, text: str) -> bool:
    """A console message worth reporting: an error, or a Rust panic's text."""
    return kind == "error" or "panicked at" in text


def speed_note(browser: str) -> str | None:
    """The warning printed for a browser whose frame rates are not its users'.

    Playwright's Firefox runs WebAssembly without the optimising compiler
    (T-WEB-FIREFOX-SLOW), so its rates describe that build, not Firefox.
    """
    if browser == "firefox":
        return (
            "note: Playwright's Firefox (148.0.2 when measured) runs WebAssembly "
            "without its optimising compiler, and slower than that alone explains; "
            "its frame rates are not Firefox's (T-WEB-FIREFOX-SLOW)"
        )
    return None


def parse_variants(specs: list[str]) -> list[tuple[str, str]]:
    """``name=DIR`` pairs; names unique and path-safe, each DIR serving RustyNES/."""
    out: list[tuple[str, str]] = []
    for spec in specs:
        name, sep, directory = spec.partition("=")
        if not sep or not name or not directory:
            raise SystemExit(f"--variants: expected name=DIR, got {spec!r}")
        if not VARIANT_NAME.match(name) or name in (".", ".."):
            raise SystemExit(f"--variants: name {name!r} must match {VARIANT_NAME.pattern}")
        if any(name == n for n, _ in out):
            raise SystemExit(f"--variants: name {name!r} given twice")
        if not os.path.isfile(os.path.join(directory, "RustyNES", "index.html")):
            raise SystemExit(f"--variants: {directory}/RustyNES/index.html does not exist")
        out.append((name, directory))
    return out


def serve(directory: str, port: int) -> http.server.ThreadingHTTPServer:
    """Serve ``directory`` on 127.0.0.1 (a secure context, so WebGPU is exposed)."""

    class Quiet(http.server.SimpleHTTPRequestHandler):
        extensions_map = {
            **http.server.SimpleHTTPRequestHandler.extensions_map,
            ".wasm": "application/wasm",
            ".js": "text/javascript",
        }

        def log_message(self, *args):
            pass

    httpd = http.server.ThreadingHTTPServer(
        ("127.0.0.1", port), functools.partial(Quiet, directory=directory)
    )
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    return httpd


def loadavg() -> str:
    """The 1-minute load average (Linux); ``n/a`` elsewhere."""
    try:
        with open("/proc/loadavg") as f:
            return f.read().split()[0]
    except OSError:
        return "n/a"


def launch(pw, kind: str, headless: bool, extra: list[str]):
    """Start one browser with autoplay allowed and no background throttling."""
    if kind == "firefox":
        return pw.firefox.launch(
            headless=headless,
            firefox_user_prefs={"media.autoplay.default": 0, "dom.webgpu.enabled": True},
        )
    args = [
        "--autoplay-policy=no-user-gesture-required",
        "--enable-unsafe-webgpu",
        "--disable-background-timer-throttling",
        "--disable-renderer-backgrounding",
        "--disable-backgrounding-occluded-windows",
        *extra,
    ]
    kw = {"headless": headless, "args": args}
    if kind == "chrome":
        kw["channel"] = "chrome"  # the installed Google Chrome, not Playwright's build
    return pw.chromium.launch(**kw)


def run_once(pw, a, url: str, profile_path: str | None) -> dict:
    """One fresh browser: load, warm up, measure ``a.seconds``, close."""
    # Imported here, beside the `pw` it belongs to, so --help and the argument
    # checks work without Playwright installed.
    from playwright.sync_api import TimeoutError as PlaywrightTimeout

    browser = launch(pw, a.browser, not a.headed, a.arg)
    try:
        ctx = browser.new_context(viewport={"width": 1280, "height": 1000}, service_workers="block")
        page = ctx.new_page()
        errors: list[str] = []
        page.on(
            "console",
            lambda m: errors.append(m.text) if is_error_message(m.type, m.text) else None,
        )
        page.on("pageerror", lambda e: errors.append(f"pageerror: {e}"))
        page.add_init_script(INIT_JS)
        response = page.goto(url, wait_until="load")
        if response is None or not response.ok:
            status = response.status if response else "no response"
            raise SystemExit(f"{url}: HTTP {status}")
        # Ready when the app has a surface to draw on, WebGPU's or WebGL2's.
        # Only a timeout is expected here; any other failure propagates.
        ready_timed_out = False
        try:
            page.wait_for_function(READY_JS, timeout=a.ready_timeout * 1000)
        except PlaywrightTimeout:
            ready_timed_out = True
        page.set_input_files("#rom-input", a.rom)
        page.wait_for_timeout(int(a.warm * 1000))
        chromium = a.browser != "firefox"
        cdp = ctx.new_cdp_session(page) if chromium and profile_path else None
        if cdp:
            cdp.send("Profiler.enable")
            cdp.send("Profiler.setSamplingInterval", {"interval": 200})
        bcdp = browser.new_browser_cdp_session() if chromium else None

        def proc_cpu() -> dict:
            """CPU seconds per (type, process id): a process that exits or
            starts inside the window must not move another's total."""
            out: dict = {}
            if bcdp:
                for pi in bcdp.send("SystemInfo.getProcessInfo")["processInfo"]:
                    out[(pi["type"], pi["id"])] = pi["cpuTime"]
            return out

        # The CPU and load readings sit just inside t0 and t1, in the
        # profiler's span, so neither starting the profiler nor transferring its
        # result (megabytes, while the emulator keeps running) lands in the
        # CPU delta that is divided by the frames of [t0, t1].
        if cdp:
            cdp.send("Profiler.start")
        t0 = page.evaluate("performance.now()")
        cpu0, la0 = proc_cpu(), loadavg()
        page.wait_for_timeout(int(a.seconds * 1000))
        cpu1, la1 = proc_cpu(), loadavg()
        t1 = page.evaluate("performance.now()")
        # Stop the profiler before pulling the recorded arrays off the page, so
        # the profile does not include that transfer.
        profile = cdp.send("Profiler.stop")["profile"] if cdp else None
        data = page.evaluate(BENCH_JS)
        if profile is not None:
            with open(profile_path, "w") as f:
                json.dump(profile, f)
        span = (t1 - t0) / 1000.0
        res = {
            "span_s": round(span, 3),
            "loadavg_start": la0,
            "loadavg_end": la1,
            # The browser actually launched, so a row says which build it
            # measured (Playwright's Firefox is not Mozilla's: T-WEB-FIREFOX-SLOW).
            "browser_name": browser.browser_type.name,
            "browser_version": browser.version,
            # The profiler samples every 200 us and costs the renderer CPU, so
            # a profiled run's CPU figures do not go with an unprofiled one's.
            "profiled": bool(profile_path),
            "profile": os.path.basename(profile_path) if profile_path else None,
            "graphics": "webgpu" if data["cfgs"] else "webgl2" if data["gl"] else None,
            "worklet": data["worklet"],
            # How long the page took to its first surface: the start-up a visitor waits
            # for, wasm compilation included. WebGPU only; a WebGL2 context has no time.
            "surface_ms": round(data["cfgs"][0][0], 1) if data["cfgs"] else None,
            "adapter": page.evaluate(ADAPTER_JS),
            "canvas": page.evaluate(CANVAS_JS),
            "configures_in_window": sum(1 for c in data["cfgs"] if t0 <= c[0] <= t1),
        }
        produced = window(data["produced"], t0, t1)
        res.update(summarize("present", window(data["presents"], t0, t1), span))
        res.update(summarize("raf", window(data["raf"], t0, t1), span))
        res.update(summarize("produced", produced, span))
        res.update(cpu_deltas(cpu0, cpu1))
        page_cpu = page_renderer_s(cpu0, cpu1)
        if produced and page_cpu is not None:
            res["renderer_cpu_ms_per_frame"] = round(1000 * page_cpu / len(produced), 3)
        res["ready_timed_out"] = ready_timed_out
        if data["longtaskApi"]:
            lt = [d for (s, d) in data["longtasks"] if t0 <= s <= t1]
            res["longtasks"], res["longtask_ms"] = len(lt), round(sum(lt), 1)
        else:
            res["longtasks"] = res["longtask_ms"] = None
        res["error_count"], res["errors"] = len(errors), errors[:3]
        res["problems"] = run_problems(res)
        return res
    finally:
        browser.close()


def main() -> None:
    ap = argparse.ArgumentParser(description=(__doc__ or "").split("\n\n")[0])
    ap.add_argument(
        "--variants", nargs="+", required=True, help="name=DIR, DIR holding RustyNES/index.html"
    )
    ap.add_argument("--rom", required=True)
    ap.add_argument("--out", required=True, help="JSON lines, appended")
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--seconds", type=float, default=10)
    ap.add_argument("--warm", type=float, default=5)
    ap.add_argument("--ready-timeout", type=float, default=15, help="seconds to wait for the app")
    ap.add_argument("--browser", default="chrome", choices=BROWSERS)
    ap.add_argument("--headed", action="store_true", help="a real window, and so the real GPU")
    ap.add_argument(
        "--profile-dir",
        default=None,
        help="also write a CPU profile of each run (its sampling adds to the CPU figures)",
    )
    ap.add_argument("--port", type=int, default=18800)
    ap.add_argument("--arg", action="append", default=[], help="extra Chromium switch")
    a = ap.parse_args()
    if not 0 <= a.port <= 65536 - len(a.variants):
        raise SystemExit("--port: 0 (any free port) or a port with room for every variant")
    if not all(math.isfinite(x) for x in (a.seconds, a.warm, a.ready_timeout)):
        raise SystemExit("--seconds, --warm and --ready-timeout must be finite numbers")
    if a.rounds < 1 or a.seconds < 0.001 or a.warm < 0 or a.ready_timeout <= 0:
        raise SystemExit("--rounds >= 1, --seconds >= 0.001, --warm >= 0, --ready-timeout > 0")
    if a.browser == "firefox" and (a.profile_dir or a.arg):
        raise SystemExit(
            "--profile-dir and --arg are Chromium-only (CDP and command-line switches)"
        )
    if not os.path.isfile(a.rom):
        raise SystemExit(f"--rom: {a.rom} does not exist")
    variants = parse_variants(a.variants)
    if a.profile_dir:
        os.makedirs(a.profile_dir, exist_ok=True)
    # Imported here so --help and the argument checks work without Playwright.
    from playwright.sync_api import sync_playwright

    note = speed_note(a.browser)
    if note:
        print(note, file=sys.stderr)

    servers = {}
    run_id = f"{time.strftime('%Y%m%dT%H%M%S')}-{os.getpid()}"
    failed = 0
    try:
        for i, (name, d) in enumerate(variants):
            httpd = serve(d, a.port + i if a.port else 0)
            servers[name] = (httpd, httpd.server_address[1])
        with sync_playwright() as pw, open(a.out, "a") as out:
            for r in range(a.rounds):
                order = variants if r % 2 == 0 else list(reversed(variants))
                for name, _ in order:
                    url = f"http://127.0.0.1:{servers[name][1]}/RustyNES/"
                    prof = (
                        os.path.join(a.profile_dir, profile_name(name, r, run_id))
                        if a.profile_dir
                        else None
                    )
                    res = run_once(pw, a, url, prof)
                    res.update(
                        {
                            "variant": name,
                            "round": r,
                            "browser": a.browser,
                            "headed": a.headed,
                            "time": time.strftime("%H:%M:%S"),
                        }
                    )
                    line = json.dumps(res)
                    print(line, flush=True)
                    out.write(line + "\n")
                    out.flush()
                    for problem in res["problems"]:
                        print(f"{name}, round {r}: {problem}", file=sys.stderr)
                    failed += bool(res["problems"])
    finally:
        for httpd, _ in servers.values():
            httpd.shutdown()
            httpd.server_close()
    if failed:
        raise SystemExit(f"{failed} run(s) measured nothing: see `problems` in their rows")


if __name__ == "__main__":
    main()
