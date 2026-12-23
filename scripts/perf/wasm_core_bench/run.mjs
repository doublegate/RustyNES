// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// node run.mjs ROM FRAMES ROUNDS label1.wasm label2.wasm ...
// Interleaves the modules round by round; each round times FRAMES frames
// after a 120-frame warm-up per instance. Prints per-round ms/frame and the
// median per module. Before timing, it hashes 600 frames of each module and
// exits 1 if one differs from the first module's: a speed-up of a module that
// emulates something else is not a result. That check sees only what this ROM
// exercises (ghost_demo.nes passes a core whose envelope clocks are broken);
// run hashlist.mjs over the test ROMs before claiming byte identity. Modules
// are kept by position, so the same path may be given twice for an A/A run.
import { readFileSync } from 'node:fs';
const [rom, framesS, roundsS, ...mods] = process.argv.slice(2);
const frames = +framesS, rounds = +roundsS;
if (!(Number.isInteger(frames) && frames > 0 && frames < 2 ** 32 && Number.isInteger(rounds) && rounds > 0 && mods.length > 0)) {
  console.error('usage: node run.mjs ROM FRAMES ROUNDS A.wasm [B.wasm ...] (FRAMES and ROUNDS positive integers)');
  process.exit(2);
}
const romBytes = readFileSync(rom);
const compiled = mods.map(path => new WebAssembly.Module(readFileSync(path)));
function inst(i) {
  const e = new WebAssembly.Instance(compiled[i], {}).exports;
  const p = e.rom_buf(romBytes.length);
  new Uint8Array(e.memory.buffer, p, romBytes.length).set(romBytes);
  if (e.init() !== 0) throw new Error('init failed ' + mods[i]);
  return e;
}
const hashes = [];
for (const i of mods.keys()) {
  const e = inst(i);
  hashes.push(BigInt.asUintN(64, e.hash_run(600)).toString(16));
}
const odd = mods.filter((_, i) => hashes[i] !== hashes[0]);
if (odd.length > 0) {
  mods.forEach((m, i) => console.error(`${m}\thash=${hashes[i]}`));
  console.error(`output differs from ${mods[0]}: ${odd.join(', ')}; not timed`);
  process.exit(1);
}
const insts = [];
for (const i of mods.keys()) { const e = inst(i); e.run(120); insts.push(e); }
const res = mods.map(() => []);
const index = mods.map((_, i) => i);
for (let r = 0; r < rounds; r++) {
  const order = r % 2 ? [...index].reverse() : index;
  for (const i of order) {
    const t0 = performance.now();
    insts[i].run(frames);
    res[i].push((performance.now() - t0) / frames);
  }
}
const med = a => { const s = [...a].sort((x, y) => x - y); const h = s.length >> 1; return s.length % 2 ? s[h] : (s[h - 1] + s[h]) / 2; };
for (const [i, m] of mods.entries()) {
  console.log(`${m}\thash=${hashes[i]}\tmedian=${med(res[i]).toFixed(4)} ms\tmin=${Math.min(...res[i]).toFixed(4)}\trounds=${res[i].map(x => x.toFixed(3)).join(',')}`);
}
if (mods.length > 1) {
  const b = med(res[0]);
  for (const i of index.slice(1)) console.log(`${mods[i]} vs ${mods[0]}: ${((med(res[i]) / b - 1) * 100).toFixed(2)}%`);
}
