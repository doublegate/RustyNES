// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// node hashlist.mjs MOD.wasm FRAMES ROM... : print "rom\thash" per ROM.
// A ROM the core refuses prints ERR and makes the exit status 1, so two lists
// of ERR lines cannot pass for a match.
import { readFileSync } from 'node:fs';
import { hex } from './stats.mjs';
const [m, framesS, ...roms] = process.argv.slice(2);
const frames = +framesS;
if (!(Number.isInteger(frames) && frames > 0 && frames < 2 ** 32 && roms.length > 0)) {
  console.error('usage: node hashlist.mjs MOD.wasm FRAMES ROM... (FRAMES a positive integer)');
  process.exit(2);
}
let refused = 0;
const mod = new WebAssembly.Module(readFileSync(m));
for (const rom of roms) {
  const romBytes = readFileSync(rom);
  const e = new WebAssembly.Instance(mod, {}).exports;
  const p = e.rom_buf(romBytes.length) >>> 0;
  new Uint8Array(e.memory.buffer, p, romBytes.length).set(romBytes);
  if (e.init() !== 0) { console.log(`${rom}\tERR`); refused += 1; continue; }
  console.log(`${rom}\t${hex(e.hash_run(frames))}`);
}
if (refused > 0) {
  console.error(`${refused} of ${roms.length} ROMs refused by the core`);
  process.exit(1);
}
