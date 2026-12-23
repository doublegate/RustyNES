// SPDX-FileCopyrightText: 2026 DoubleGate
// SPDX-License-Identifier: GPL-3.0-or-later
//
//! The emulator core alone, as a WebAssembly module, for `node` (V8) to run
//! without a browser (v3.8.1, `T-CORE-HOTPATH-V381`). `build.sh` copies this
//! file into a throwaway crate outside the workspace, so the workspace never
//! builds it. Raw C-ABI exports, no `wasm-bindgen`, no imports: the module is
//! `Nes::run_frame` and nothing else of the frontend.
//!
//! * `rom_buf(len)` returns where to copy the ROM image; `init()` loads it.
//! * `run(frames)` runs frames, draining audio each frame as a frontend does;
//!   time it from JavaScript (`run.mjs`), or count its instructions with
//!   `perf stat` (`one.mjs`).
//! * `hash_run(frames)` returns an FNV-1a 64 over every RGBA frame and every
//!   audio sample's bits, the byte-identity check (`hashlist.mjs`).
//!
//! The statics are the module's whole state. A wasm32 module built this way
//! runs on one thread, and every export is called from JavaScript one at a
//! time, so no two references to them are ever live together.
#![allow(clippy::missing_safety_doc)]

use rustynes_core::Nes;

static mut NES: Option<Nes> = None;
static mut ROM: Vec<u8> = Vec::new();
static mut AUDIO: [f32; 4096] = [0.0; 4096];

/// A buffer of `len` bytes for the ROM image; JavaScript writes into it.
#[unsafe(no_mangle)]
pub extern "C" fn rom_buf(len: usize) -> *mut u8 {
    // SAFETY: single-threaded module, called alone from JavaScript (see the
    // module doc), so this is the only live reference to `ROM`.
    let rom = unsafe { &mut *core::ptr::addr_of_mut!(ROM) };
    rom.clear();
    rom.resize(len, 0);
    rom.as_mut_ptr()
}

/// Load the image written into [`rom_buf`]. 0 on success, -1 (and no console)
/// when the core refuses it.
#[unsafe(no_mangle)]
pub extern "C" fn init() -> i32 {
    // SAFETY: as in `rom_buf`; `ROM` and `NES` are distinct statics.
    let rom = unsafe { &*core::ptr::addr_of!(ROM) };
    let nes = Nes::from_rom(rom).ok();
    let status = if nes.is_some() { 0 } else { -1 };
    // SAFETY: as above.
    unsafe { *core::ptr::addr_of_mut!(NES) = nes };
    status
}

fn with_nes<R>(f: impl FnOnce(&mut Nes, &mut [f32; 4096]) -> R) -> R {
    // SAFETY: as in `rom_buf`; `NES` and `AUDIO` are distinct statics, and
    // `init` has run (JavaScript checks its result before calling in).
    let (nes, audio) = unsafe {
        (
            (*core::ptr::addr_of_mut!(NES))
                .as_mut()
                .expect("init() first"),
            &mut *core::ptr::addr_of_mut!(AUDIO),
        )
    };
    f(nes, audio)
}

/// Run `frames` frames, draining audio after each. The return value only
/// keeps the work observable to the optimiser.
#[unsafe(no_mangle)]
pub extern "C" fn run(frames: u32) -> u32 {
    with_nes(|nes, audio| {
        let mut acc = 0u32;
        for _ in 0..frames {
            acc = acc.wrapping_add(u32::from(nes.run_frame()[1000]));
            loop {
                let k = nes.drain_audio_into(audio);
                acc = acc.wrapping_add(k as u32);
                if k < audio.len() {
                    break;
                }
            }
        }
        acc
    })
}

/// FNV-1a 64 over every RGBA frame and every audio sample's bits.
#[unsafe(no_mangle)]
pub extern "C" fn hash_run(frames: u32) -> u64 {
    fn eat(h: &mut u64, b: u8) {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
    with_nes(|nes, audio| {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for _ in 0..frames {
            for &b in nes.run_frame() {
                eat(&mut h, b);
            }
            loop {
                let k = nes.drain_audio_into(audio);
                for s in &audio[..k] {
                    for b in s.to_bits().to_le_bytes() {
                        eat(&mut h, b);
                    }
                }
                if k < audio.len() {
                    break;
                }
            }
        }
        h
    })
}
