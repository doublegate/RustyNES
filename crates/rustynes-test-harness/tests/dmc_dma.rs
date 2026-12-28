//! blargg `dmc_dma_during_read4` corpus.  Validates the 2A03 DMC-DMA
//! cycle stealing + register-readout-during-DMA bug.
//!
//! Note: the upstream repo's `rom_singles/` directory does NOT include a
//! `dma_4015_read.nes` variant; the canonical `dmc_dma_during_read4`
//! release ships:
//!   - `dma_2007_read.nes` (DMC stalls during `$2007` read; PPU buffer
//!     advances multiple times — the documented bug).
//!   - `dma_2007_write.nes`
//!   - `dma_4016_read.nes` (controller shift register skips bits).
//!   - `double_2007_read.nes`
//!   - `read_write_2007.nes`
//!
//! v2.1.0 coverage wiring also folds in two adjacent DMA/DMC corpora:
//!
//! - `sprdma_and_dmc_dma/` (blargg) — OAM-DMA + DMC-DMA cycle-steal
//!   alignment. Both `.nes` and `_512.nes` variants pass on the `$6000`
//!   status protocol.
//!
//! - `dmc_tests/` (4 ROMs: `buffer_retained`, `latency`, `status`,
//!   `status_irq`) — these exercise the DMC channel buffer / fetch latency /
//!   `$4015` DMC-status + DMC IRQ. **They have no verdict.** Read from the ROM
//!   bytes: each runs its DMC sequence between `$4011` writes, then plays a tone
//!   and loops for ever; the only branches on hardware state wait for the DMC to
//!   end. The result is a waveform for a listener or an oscilloscope, over a
//!   blank picture. So they are pinned as audio FNV-1a hashes (the four hashes
//!   are distinct and deterministic). **A hash says the output did not change,
//!   never that it was right.** Suspect subsystem on drift: the rustynes-apu DMC
//!   channel (`apu.rs` DMC buffer + sample-fetch timing + `$4015` status).
//!
//! ## Three of the five `dmc_dma_during_read4` ROMs FAIL (found in v3.8.3)
//!
//! The five print on screen and never write `$6000`. Until v3.8.3 this file read
//! `$6000` all the same, found the 0 of untouched RAM there, and reported five
//! passes from v1.0.0 on. The three failures are ticket
//! `T-DMC-DMA-READ-ALIGNMENT`; each has an `#[ignore]`d test that asks for the
//! right result and a live one that pins the wrong output, so that a change of
//! either kind is seen.

#![cfg(feature = "test-roms")]

mod common;

use common::{fnv1a64, rom_path};
use std::fs;

use rustynes_core::Nes;
use rustynes_test_harness::{
    Outcome, ScreenVerdict, run_nes_blargg, run_nes_screen, run_nes_screen_crc,
};

fn read4(name: &str) -> Vec<u8> {
    let path = rom_path(&format!("blargg/dmc_dma_during_read4/{name}"));
    fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e))
}

/// The verdict of a ROM that judges its own output, and its screen.
fn judged(name: &str) -> (ScreenVerdict, String) {
    let r = run_nes_screen(&read4(name), 1500, false).expect("rom must parse + run");
    eprintln!("{name}: {:?} frames={}\n{}", r.verdict, r.frames, r.text);
    (r.verdict, r.text)
}

/// The CRC-32 of a ROM whose right output depends on how the CPU and PPU line
/// up at power-on, so that it prints values and leaves the judging to us.
fn printed(name: &str) -> (u32, String) {
    let r = run_nes_screen_crc(&read4(name), 1500).expect("rom must parse + run");
    eprintln!("{name}: {:X?} frames={}\n{}", r.crc, r.frames, r.text);
    let crc = r
        .crc
        .unwrap_or_else(|why| panic!("{name} printed no CRC: {why:?}\n{}", r.text));
    (crc, r.text)
}

#[test]
fn dmc_dma_2007_write() {
    let (verdict, screen) = judged("dma_2007_write.nes");
    assert_eq!(verdict, ScreenVerdict::Passed, "{screen}");
}

#[test]
fn dmc_read_write_2007() {
    let (verdict, screen) = judged("read_write_2007.nes");
    assert_eq!(verdict, ScreenVerdict::Passed, "{screen}");
}

/// `source/dma_2007_read.s`: "11 22 / 11 22 / 33 44 or 44 55 / 11 22 / 11 22",
/// "159A7A8F or 5E3DF9C4".
const DMA_2007_READ: [u32; 2] = [0x159A_7A8F, 0x5E3D_F9C4];

#[test]
#[ignore = "T-DMC-DMA-READ-ALIGNMENT: prints 11 22 / 22 33 / 44 55 / 11 22 / 11 22 (94D63A20); \
            the second line must be 11 22"]
fn dmc_dma_2007_read() {
    let (crc, screen) = printed("dma_2007_read.nes");
    assert!(DMA_2007_READ.contains(&crc), "{screen}");
}

/// `source/dma_4016_read.s`: "08 08 07 08 08".
#[test]
#[ignore = "T-DMC-DMA-READ-ALIGNMENT: prints 08 07 07 08 08 (A8C890DA) and Failed; \
            the second count must be 08"]
fn dmc_dma_4016_read() {
    let (verdict, screen) = judged("dma_4016_read.nes");
    assert_eq!(verdict, ScreenVerdict::Passed, "{screen}");
}

/// `source/double_2007_read.s`: "22 33 44 55 66", then one of "22 44 55 66 77",
/// "22 33 44 55 66", "02 44 55 66 77" and "32 44 55 66 77".
const DOUBLE_2007_READ: [u32; 4] = [0x85CF_D627, 0xF018_C287, 0x440E_F923, 0xE52F_41A5];

#[test]
#[ignore = "T-DMC-DMA-READ-ALIGNMENT: prints 22 33 44 55 66 / 33 44 55 66 77 (D84F6815); \
            the second line must not begin with 33"]
fn dmc_double_2007_read() {
    let (crc, screen) = printed("double_2007_read.nes");
    assert!(DOUBLE_2007_READ.contains(&crc), "{screen}");
}

/// The wrong output of the three, pinned. If this fails, a ROM's output moved:
/// look whether the `#[ignore]`d test beside it passes now (then make it live
/// and drop the row here) or whether it went wrong in a new way.
#[test]
fn dmc_dma_known_failures_are_unchanged() {
    assert_eq!(printed("dma_2007_read.nes").0, 0x94D6_3A20);
    assert_eq!(printed("double_2007_read.nes").0, 0xD84F_6815);
    let (verdict, screen) = judged("dma_4016_read.nes");
    assert_eq!(verdict, ScreenVerdict::Failed(1), "{screen}");
    assert!(screen.contains("08 07 07 08 08"), "{screen}");
}

// ============================================================================
// sprdma_and_dmc_dma — OAM-DMA + DMC-DMA cycle-steal alignment, on the `$6000`
// protocol.
// ============================================================================

fn run_sprdma(name: &str, max_frames: u64) -> (Outcome, String, u64) {
    let path = rom_path(&format!("nes-test-roms/sprdma_and_dmc_dma/{name}"));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let r = run_nes_blargg(&bytes, max_frames).expect("rom must parse + run");
    (r.outcome, r.message, r.frames)
}

#[test]
fn sprdma_and_dmc_dma() {
    let (s, m, f) = run_sprdma("sprdma_and_dmc_dma.nes", 1500);
    eprintln!("sprdma_and_dmc_dma: {s:?} frames={f} msg={m:?}");
    assert_eq!(s, Outcome::PASS, "sprdma_and_dmc_dma failed: {m}");
}

#[test]
fn sprdma_and_dmc_dma_512() {
    let (s, m, f) = run_sprdma("sprdma_and_dmc_dma_512.nes", 1500);
    eprintln!("sprdma_and_dmc_dma_512: {s:?} frames={f} msg={m:?}");
    assert_eq!(s, Outcome::PASS, "sprdma_and_dmc_dma_512 failed: {m}");
}

// ============================================================================
// dmc_tests — DMC channel buffer / latency / `$4015` status / DMC IRQ. These
// have no verdict (see the module docs), so each is pinned by an audio hash. The
// hashes are deterministic and DISTINCT per ROM. 240 frames (~4 s NES time)
// gives each ROM enough runtime to emit a representative DMC audio buffer.
// ============================================================================

/// Run a `dmc_tests` ROM for `frames` frames with no input and return the
/// FNV-1a hash of the drained audio samples (raw `f32` LE bytes).
fn dmc_audio_hash(name: &str, frames: u64) -> String {
    let path = rom_path(&format!("nes-test-roms/dmc_tests/{name}"));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let mut nes = Nes::from_rom(&bytes).unwrap_or_else(|e| panic!("parse {name}: {e}"));
    let mut samples: Vec<f32> = Vec::new();
    for _ in 0..frames {
        nes.run_frame();
        samples.extend(nes.drain_audio());
    }
    let mut audio_bytes: Vec<u8> = Vec::with_capacity(samples.len() * 4);
    for s in &samples {
        audio_bytes.extend_from_slice(&s.to_le_bytes());
    }
    format!(
        "rom=dmc_tests/{name} frames={frames} audio_samples={} audio_fnv1a64={:016x}",
        samples.len(),
        fnv1a64(&audio_bytes)
    )
}

#[test]
fn dmc_tests_buffer_retained() {
    let snap = dmc_audio_hash("buffer_retained.nes", 240);
    insta::assert_snapshot!("dmc_tests_buffer_retained_f240", snap);
}

#[test]
fn dmc_tests_latency() {
    let snap = dmc_audio_hash("latency.nes", 240);
    insta::assert_snapshot!("dmc_tests_latency_f240", snap);
}

#[test]
fn dmc_tests_status() {
    let snap = dmc_audio_hash("status.nes", 240);
    insta::assert_snapshot!("dmc_tests_status_f240", snap);
}

#[test]
fn dmc_tests_status_irq() {
    let snap = dmc_audio_hash("status_irq.nes", 240);
    insta::assert_snapshot!("dmc_tests_status_irq_f240", snap);
}
