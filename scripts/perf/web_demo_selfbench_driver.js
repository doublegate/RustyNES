// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// The page-side half of web_demo_selfbench.py. Appended after
// web_demo_bench.py's INIT_JS probes (which fill window.__bench) and injected
// as the page's first script, so the page drives itself with no automation
// attached: wait for the app, load /__rom through #rom-input, warm up, count,
// POST the counts to /__result. The rates are computed by the Python side
// from the counts and the span.
(() => {
  const w = window;
  const q = new URLSearchParams(location.search);
  const WARM = Number(q.get('warm') || 5) * 1000;
  const SECS = Number(q.get('secs') || 10) * 1000;
  // How long to wait for a WebGPU configure call before going on; the WebGL2
  // path makes none, so it always waits this long.
  const READY = Number(q.get('ready') || 15) * 1000;
  const tag = q.get('tag') || '';
  const errors = [];
  w.addEventListener('error', (e) => errors.push('error: ' + e.message));
  w.addEventListener('unhandledrejection', (e) => errors.push('rejection: ' + e.reason));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const post = (body) => fetch('/__result', { method: 'POST', body: JSON.stringify(body) });

  async function run() {
    const t0r = performance.now();
    while (!document.getElementById('rom-input') ||
           (w.__bench.cfgs.length === 0 && performance.now() - t0r < READY)) {
      await sleep(100);
    }
    const readyMs = performance.now() - t0r;
    const buf = await (await fetch('/__rom')).arrayBuffer();
    // The same path a user's pick takes: the input's own change event.
    const input = document.getElementById('rom-input');
    const dt = new DataTransfer();
    dt.items.add(new File([buf], 'demo.nes'));
    input.files = dt.files;
    input.dispatchEvent(new Event('change', { bubbles: true }));
    const tRom = performance.now();
    // Frames emulated in every whole second from the ROM load on, to show
    // whether the rate climbs (a compiler tiering up) or starts at full speed.
    const perSec = [];
    let last = w.__bench.produced.length;
    const tick = setInterval(() => {
      const n = w.__bench.produced.length;
      perSec.push(n - last);
      last = n;
    }, 1000);
    await sleep(WARM);
    const t0 = performance.now();
    await sleep(SECS);
    const t1 = performance.now();
    clearInterval(tick);
    const inWindow = (a) => a.filter((t) => t >= t0 && t <= t1).length;
    const b = w.__bench;
    const c = document.querySelector('canvas');
    await post({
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
      webgpu: !!navigator.gpu,
      canvas: c ? [c.width, c.height] : null,
      errors: errors.slice(0, 5),
    });
    if (q.get('close')) setTimeout(() => w.close(), 500);
  }

  w.addEventListener('load', () => {
    run().catch((e) => post({ tag, fatal: String(e), errors: errors.slice(0, 5) }));
  });
})();
