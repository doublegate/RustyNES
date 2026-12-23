// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
// node hashlist.mjs MOD.wasm FRAMES ROM... : print "rom\thash" per ROM.
import { readFileSync } from 'node:fs';
const [m, framesS, ...roms] = process.argv.slice(2);
const mod = new WebAssembly.Module(readFileSync(m));
for (const rom of roms) {
  const romBytes = readFileSync(rom);
  const e = new WebAssembly.Instance(mod, {}).exports;
  const p = e.rom_buf(romBytes.length);
  new Uint8Array(e.memory.buffer, p, romBytes.length).set(romBytes);
  if (e.init() !== 0) { console.log(`${rom}\tERR`); continue; }
  console.log(`${rom}\t${BigInt.asUintN(64, e.hash_run(+framesS)).toString(16)}`);
}
