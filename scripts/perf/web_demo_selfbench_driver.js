// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The page-side half of web_demo_selfbench.py. Appended after
// web_demo_bench.py's INIT_JS probes (which fill window.__bench) and injected
// as the page's first script, so the page drives itself with no automation
// attached: wait for the app, load /__rom through #rom-input, warm up, count,
// POST the counts to /__result with this run's token (set ahead of this
// script by web_demo_selfbench.py). The rates are computed
// by the Python side from the counts and the span. Every outcome posts once,
// a failure included (as `fatal`), and with `close` set the window closes
// after the post either way, so the browser can exit.
(() => {
  const w = window;
  const q = new URLSearchParams(location.search);
  const WARM = Number(q.get('warm') ?? 5) * 1000;
  const SECS = Number(q.get('secs') ?? 10) * 1000;
  // How long to wait for the app's graphics surface (a WebGPU configure call or
  // a WebGL2 context) before going on without one.
  const READY = Number(q.get('ready') ?? 15) * 1000;
  // How long the app may take to put its file input on the page at all.
  const MOUNT = READY + 30000;
  // How long the first emulated frame may take after the ROM is handed over.
  const FIRST = 30000;
  const tag = q.get('tag') || '';
  // Written into this script by web_demo_selfbench.py, not taken from the URL.
  const token = w.__selfbenchToken || '';
  delete w.__selfbenchToken; // not left on the page once read
  const errors = [];
  // Only the first five are posted, so only five are kept: a page that
  // throws every frame must not grow this list for the whole run.
  const note = (m) => { if (errors.length < 5) errors.push(m); };
  w.addEventListener('error', (e) => note('error: ' + e.message));
  w.addEventListener('unhandledrejection', (e) => note('rejection: ' + String(e.reason)));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const post = (body) => fetch('/__result?token=' + encodeURIComponent(token), {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });

  async function run() {
    const t0r = performance.now();
    for (;;) {
      const waited = performance.now() - t0r;
      const mounted = !!document.getElementById('rom-input');
      if (!mounted && waited > MOUNT) throw new Error('#rom-input never appeared');
      if (mounted && (w.__bench.cfgs.length > 0 || w.__bench.gl.length > 0 || waited >= READY)) break;
      await sleep(100);
    }
    const readyMs = performance.now() - t0r;
    const res = await fetch('/__rom');
    if (!res.ok) throw new Error('/__rom: HTTP ' + res.status);
    const buf = await res.arrayBuffer();
    // The same path a user's pick takes: the input's own change event.
    const input = document.getElementById('rom-input');
    const dt = new DataTransfer();
    dt.items.add(new File([buf], 'demo.nes'));
    input.files = dt.files;
    // Taken before the event, so frames the handler starts at once count.
    const tRom = performance.now();
    input.dispatchEvent(new Event('change', { bubbles: true }));
    const b = w.__bench;
    // The warm-up starts with the first emulated frame: the app reads the ROM
    // in its own time, and a late start would otherwise fall into the window
    // that is counted. No frame at all is a failed run, not a zero-rate one:
    // the app refused the ROM, the change event was lost, or the audio fell
    // back to a ScriptProcessorNode, which posts nothing on a worklet port and
    // so cannot be counted by this probe.
    while (!b.produced.some((t) => t >= tRom)) {
      if (performance.now() - tRom > FIRST) {
        throw new Error('no emulated frame was counted after the ROM load ' +
          '(ROM refused, event lost, or no AudioWorklet: the ScriptProcessor fallback is not counted)');
      }
      await sleep(50);
    }
    await sleep(WARM);
    const t0 = performance.now();
    await sleep(SECS);
    const t1 = performance.now();
    const inWindow = (a) => a.filter((t) => t >= t0 && t <= t1).length;
    // Frames emulated in each whole second after the ROM load, binned from
    // the frame timestamps (a timer would drift on a busy main thread), to
    // show whether the rate climbs (a compiler tiering up) or starts at full.
    const perSec = new Array(Math.floor((t1 - tRom) / 1000)).fill(0);
    for (const t of b.produced) {
      const i = Math.floor((t - tRom) / 1000);
      if (i >= 0 && i < perSec.length) perSec[i] += 1;
    }
    const c = document.querySelector('canvas');
    return {
      tag,
      ua: navigator.userAgent,
      ready_ms: Math.round(readyMs),
      rom_at_ms: Math.round(tRom),
      span_s: (t1 - t0) / 1000,
      present_n: inWindow(b.presents),
      raf_n: inWindow(b.raf),
      produced_n: inWindow(b.produced),
      per_sec_from_rom: perSec,
      cfgs: b.cfgs.length,
      graphics: b.cfgs.length ? 'webgpu' : b.gl.length ? 'webgl2' : null,
      webgpu: !!navigator.gpu,
      canvas: c ? [c.width, c.height] : null,
      errors: errors.slice(0, 5),
    };
  }

  w.addEventListener('load', async () => {
    let body;
    try {
      body = await run();
    } catch (e) {
      body = { tag, ua: navigator.userAgent, fatal: String(e), errors: errors.slice(0, 5) };
    }
    try {
      await post(body);
    } finally {
      if (q.get('close') === '1') setTimeout(() => w.close(), 500);
    }
  });
})();
