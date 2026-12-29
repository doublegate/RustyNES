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
//!   `$4015` DMC-status + DMC IRQ. **They have no verdict of their own.** Read from the ROM
//!   bytes: each runs its DMC sequence between `$4011` writes, then plays a tone
//!   and loops for ever; the only branches on hardware state wait for the DMC to
//!   end. The result is a waveform for a listener or an oscilloscope, over a
//!   blank picture. So they are pinned as audio FNV-1a hashes (the four hashes
//!   are distinct and deterministic). **A hash says the output did not change,
//!   never that it was right**, so `buffer_retained` and `latency` have a second
//!   test each, which holds the DMC's output level against the documentation.
//!   Suspect subsystem on drift: the rustynes-apu DMC
//!   channel (`apu.rs` DMC buffer + sample-fetch timing + `$4015` status).
//!
//! ## Three of the five `dmc_dma_during_read4` ROMs FAIL (found in v3.8.3)
//!
//! The five print on screen and never write `$6000`. Until v3.8.3 this file read
//! `$6000` all the same, found the 0 of untouched RAM there, and reported five
//! passes from v1.0.0 on. The three failures are ticket
//! `T-DMC-DMA-READ-ALIGNMENT`; each has a test that asserts its wrong output, so
//! that a change of it is seen.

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
    let r = run_nes_screen(&read4(name), 1500).expect("rom must parse + run");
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

/// The screen's rows, joined by " / ".
fn rows(screen: &str) -> String {
    screen
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" / ")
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

// The three below FAIL (`T-DMC-DMA-READ-ALIGNMENT`). Each test runs and asserts
// today's wrong output exactly, so it turns red when that output changes. When
// it does, compare the new output with the right ones named here: if it is among
// them, the test must ask for those from then on; if not, it went wrong in a new
// way.

/// `source/dma_2007_read.s`: "11 22 / 11 22 / 33 44 or 44 55 / 11 22 / 11 22",
/// "159A7A8F or 5E3DF9C4". Ours: the second line is wrong.
#[test]
fn dmc_dma_2007_read_expected_failure() {
    let (crc, screen) = printed("dma_2007_read.nes");
    assert_eq!(crc, 0x94D6_3A20, "T-DMC-DMA-READ-ALIGNMENT\n{screen}");
    assert!(
        rows(&screen).starts_with("11 22 / 22 33 / 44 55 / 11 22 / 11 22"),
        "{screen}"
    );
}

/// `source/dma_4016_read.s`: "08 08 07 08 08". Ours: the second count is wrong.
#[test]
fn dmc_dma_4016_read_expected_failure() {
    let (verdict, screen) = judged("dma_4016_read.nes");
    assert_eq!(
        verdict,
        ScreenVerdict::Failed(1),
        "T-DMC-DMA-READ-ALIGNMENT\n{screen}"
    );
    assert!(rows(&screen).starts_with("08 07 07 08 08"), "{screen}");
}

/// `source/double_2007_read.s`: "22 33 44 55 66", then one of "22 44 55 66 77",
/// "22 33 44 55 66", "02 44 55 66 77" and "32 44 55 66 77" (85CFD627, F018C287,
/// 440EF923, E52F41A5). Ours: the second line begins with 33.
#[test]
fn dmc_double_2007_read_expected_failure() {
    let (crc, screen) = printed("double_2007_read.nes");
    assert_eq!(crc, 0xD84F_6815, "T-DMC-DMA-READ-ALIGNMENT\n{screen}");
    assert!(
        rows(&screen).starts_with("22 33 44 55 66 / 33 44 55 66 77"),
        "{screen}"
    );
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

/// The DMC's output level at every change, with the CPU cycle, from power-on until
/// the ROM reaches `stop`, its final tone.
fn dmc_level_changes(name: &str, stop: u16) -> Vec<(u64, u8)> {
    let path = rom_path(&format!("nes-test-roms/dmc_tests/{name}"));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let mut nes = Nes::from_rom(&bytes).unwrap_or_else(|e| panic!("parse {name}: {e}"));
    let mut changes = vec![(0, nes.bus().apu().dmc_out())];
    while nes.cpu().pc != stop {
        nes.step_instruction();
        let level = nes.bus().apu().dmc_out();
        if changes.last().is_some_and(|c| c.1 != level) {
            changes.push((nes.cycle(), level));
        }
        assert!(
            !nes.cpu().is_jammed(),
            "{name} jammed at ${:04X}",
            nes.cpu().pc
        );
        assert!(nes.cycle() < 2_000_000, "{name} never reached its end");
    }
    changes
}

/// CPU cycles from one output bit to the next at rate 0, and in one output cycle
/// of eight bits (NTSC).
const BIT: u64 = 428;
const OUTPUT_CYCLE: u64 = 8 * BIT;

/// The ROM switches the DMC on and, six cycles later, off again. By then one byte
/// (`$55`) is in the sample buffer. Switching off sets the bytes remaining to 0
/// and leaves the buffer alone (`NESdev` `APU_DMC`), so that byte, and only that
/// one, must still play: eight bits, up and down by 2 in turn.
#[test]
fn dmc_tests_buffer_retained_plays_exactly_one_byte() {
    // $E12E: where the ROM is done. What follows silences the APU and loops, and is not run.
    let changes = dmc_level_changes("buffer_retained.nes", 0xE12E);
    let levels: Vec<u8> = changes.iter().map(|c| c.1).collect();
    assert!(
        levels.starts_with(&[0, 0x20]),
        "power-on, then the ROM's own write to $4011: {changes:X?}"
    );
    let steps = &changes[2..];
    let levels: Vec<u8> = steps.iter().map(|c| c.1).collect();
    assert_eq!(levels, [0x22, 0x20].repeat(4), "{changes:?}");
    for pair in steps.windows(2) {
        // The level is looked at after each instruction, hence the slack.
        let gap = pair[1].0 - pair[0].0;
        assert!(gap.abs_diff(BIT) <= 8, "{gap} cycles between two bits");
    }
}

/// The ROM writes `$24` to `$4011` and switches the DMC on, four times. "The DPCM
/// unit can only transition from silent to playing at the end of an output cycle"
/// (`NESdev` `APU_DMC`), and the output cycles run on in silence, so each time the
/// first bit must come one bit time after the next boundary of one and the same
/// 3,424-cycle grid, not at a fixed distance from the write.
#[test]
fn dmc_tests_latency_waits_for_the_output_cycle() {
    // $E147: likewise the start of its last lines.
    let changes = dmc_level_changes("latency.nes", 0xE147);
    // The write that starts a round is the only change to `$24` from below it.
    let rounds: Vec<(u64, (u64, u8))> = changes
        .windows(3)
        .filter(|w| w[0].1 < 0x24 && w[1].1 == 0x24)
        .map(|w| (w[1].0, w[2]))
        .collect();
    assert_eq!(rounds.len(), 4, "{changes:?}");
    let grid = rounds[0].1.0;
    let mut waits = Vec::new();
    for (write, (first, level)) in rounds {
        assert_eq!(level, 0x26, "the sample's first bit is a 1");
        let off = (first - grid) % OUTPUT_CYCLE;
        assert!(
            off.min(OUTPUT_CYCLE - off) <= 8,
            "{off} cycles off the grid"
        );
        let wait = first - write;
        assert!((BIT..=OUTPUT_CYCLE + BIT + 16).contains(&wait), "{wait}");
        waits.push(wait);
    }
    // The four rounds do meet the grid at four different places.
    waits.sort_unstable();
    assert!(waits.windows(2).all(|w| w[1] - w[0] > BIT), "{waits:?}");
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
