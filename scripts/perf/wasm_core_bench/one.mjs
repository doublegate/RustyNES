// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// node one.mjs ROM FRAMES mod.wasm -- runs FRAMES frames once (for perf stat).
import { readFileSync } from 'node:fs';
const [rom, framesS, m] = process.argv.slice(2);
const frames = +framesS;
if (!(Number.isInteger(frames) && frames > 0 && frames < 2 ** 32 && m)) {
  console.error('usage: node one.mjs ROM FRAMES MOD.wasm (FRAMES a positive integer)');
  process.exit(2);
}
const romBytes = readFileSync(rom);
const { instance } = await WebAssembly.instantiate(readFileSync(m), {});
const e = instance.exports;
const p = e.rom_buf(romBytes.length) >>> 0;
new Uint8Array(e.memory.buffer, p, romBytes.length).set(romBytes);
if (e.init() !== 0) throw new Error('init failed');
e.run(frames);
