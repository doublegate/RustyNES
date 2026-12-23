// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// node run.mjs ROM FRAMES ROUNDS label1.wasm label2.wasm ...
// Interleaves the modules round by round; each round times FRAMES frames
// after a 120-frame warm-up per instance. Prints per-round ms/frame and the
// median per module, plus a 600-frame hash per module (identity check).
import { readFileSync } from 'node:fs';
const [rom, framesS, roundsS, ...mods] = process.argv.slice(2);
const frames = +framesS, rounds = +roundsS;
const romBytes = readFileSync(rom);
async function inst(path) {
  const { instance } = await WebAssembly.instantiate(readFileSync(path), {});
  const e = instance.exports;
  const p = e.rom_buf(romBytes.length);
  new Uint8Array(e.memory.buffer, p, romBytes.length).set(romBytes);
  if (e.init() !== 0) throw new Error('init failed ' + path);
  return e;
}
const hashes = {};
for (const m of mods) {
  const e = await inst(m);
  hashes[m] = BigInt.asUintN(64, e.hash_run(600)).toString(16);
}
const insts = {};
for (const m of mods) { insts[m] = await inst(m); insts[m].run(120); }
const res = Object.fromEntries(mods.map(m => [m, []]));
for (let r = 0; r < rounds; r++) {
  const order = r % 2 ? [...mods].reverse() : mods;
  for (const m of order) {
    const t0 = performance.now();
    insts[m].run(frames);
    res[m].push((performance.now() - t0) / frames);
  }
}
const med = a => { const s = [...a].sort((x, y) => x - y); return s[Math.floor(s.length / 2)]; };
for (const m of mods) {
  console.log(`${m}\thash=${hashes[m]}\tmedian=${med(res[m]).toFixed(4)} ms\tmin=${Math.min(...res[m]).toFixed(4)}\trounds=${res[m].map(x => x.toFixed(3)).join(',')}`);
}
if (mods.length > 1) {
  const b = med(res[mods[0]]);
  for (const m of mods.slice(1)) console.log(`${m} vs ${mods[0]}: ${((med(res[m]) / b - 1) * 100).toFixed(2)}%`);
}
