//! The boot-sentinel PRG payload and its post-boot check, shared by the
//! synthetic-ROM boot-smoke suites (`v21_best_effort_sweep.rs` and
//! `v21_coverage_mappers.rs`).
//!
//! ## Why a sentinel
//!
//! A boot smoke that only asserts "no panic" cannot tell a board that ran its
//! program from one that never did. With the vectors placed only in the last
//! 16 KiB bank, a board that powers up with any other bank at `$E000-$FFFF`
//! reads zero for every vector: RESET sends the CPU to `$0000`, the zero byte
//! there is `BRK`, and `BRK` takes the equally zero IRQ/BRK vector straight
//! back, forever, while the framebuffer still has the right shape and nothing
//! panics. (A zero RESET vector alone would not hide anything: `BRK` would
//! reach the routine through a good IRQ vector. Zeroing all six vector bytes
//! in [`sentinel_prg`] fails every test in both suites; that is the mutation
//! this check was proved against.) This module closes that gap in two halves that must
//! stay in step, which is why both suites take them from here rather than
//! keeping their own copies (they had already drifted once: only one suite
//! checked the opcode at `$C000`).
//!
//! * [`sentinel_prg`] fills every 4 KiB PRG block with the routine
//!   `LDA #$A5 / STA $10 / JMP $C000` at its base and NMI / RESET / IRQ
//!   vectors to `$C000` at its end. 4 KiB is the smallest PRG window any of
//!   these boards maps, so whatever bank a board powers up with at `$C000`
//!   and at `$F000`, the CPU finds the routine and a real reset vector. The
//!   last 6 bytes of a block cannot collide with the 7-byte routine.
//! * [`assert_sentinel_ran`] then checks, after the frames have run, that
//!   zero-page `$10` holds `$A5` (the routine executed), that PC is parked on
//!   one of the routine's three opcodes, and that `$C000` holds its `LDA`.
//!
//! ## Boards with RAM at `$C000`
//!
//! Three boards (mappers 103, 125 and 522, v3.8.0) map PRG-RAM at `$C000`, so
//! no program can start there. [`sentinel_prg_at`] and [`assert_sentinel_ran_at`]
//! take another 4 KiB page for the routine; the plain functions use
//! [`DEFAULT_ENTRY`].
//!
//! ## Why an exact PC set
//!
//! `Nes::run_frame` steps whole instructions (its loop checks breakpoints on
//! `cpu.pc` before each step), so after a frame PC is exactly `$C000`
//! (`LDA`), `$C002` (`STA`) or `$C004` (`JMP`). A range would also admit the
//! operand bytes `$C001`, `$C003`, `$C005` and `$C006`. NMI is never enabled
//! (PPUCTRL is never written) and the I flag is set at reset, so no
//! interrupt moves PC elsewhere.

use rustynes_core::Nes;

/// Zero-page address the routine writes.
pub const SENTINEL_ADDR: u16 = 0x0010;

/// The same address as the routine's one-byte zero-page operand. Derived from
/// [`SENTINEL_ADDR`] at compile time, so the routine and the check cannot
/// drift apart; the assertion fails the build if the address leaves page 0.
const SENTINEL_ZP: u8 = {
    let [low, high] = SENTINEL_ADDR.to_le_bytes();
    assert!(high == 0, "the sentinel must live in zero page");
    low
};

/// Value the routine writes there.
pub const SENTINEL_VALUE: u8 = 0xA5;

/// Size of the repeated PRG block (the smallest window any board maps).
const BLOCK: usize = 0x1000;

/// Where the routine runs unless a board has RAM there.
pub const DEFAULT_ENTRY: u16 = 0xC000;

/// Offsets from the entry PC can hold after a frame: the routine's three
/// opcodes.
const ROUTINE_OPCODES: [u16; 3] = [0, 2, 4];

/// [`sentinel_prg_at`] for a routine that runs at `$C000`.
#[must_use]
pub fn sentinel_prg(prg_size: usize) -> Vec<u8> {
    sentinel_prg_at(prg_size, DEFAULT_ENTRY)
}

/// A PRG-ROM image of `prg_size` bytes with the sentinel routine at the base
/// of every 4 KiB block and NMI / RESET / IRQ vectors to `entry` at its end.
/// `entry` is the base of a 4 KiB CPU page.
///
/// # Panics
///
/// If `prg_size` is not a non-zero multiple of 4 KiB (every iNES PRG size is
/// a multiple of 16 KiB), or `entry` is not the base of a page: either is a bug
/// in the caller.
#[must_use]
pub fn sentinel_prg_at(prg_size: usize, entry: u16) -> Vec<u8> {
    assert!(
        usize::from(entry).is_multiple_of(BLOCK),
        "entry {entry:#06x} is not the base of a 4 KiB page"
    );
    let [lo, hi] = entry.to_le_bytes();
    assert!(
        prg_size != 0 && prg_size.is_multiple_of(BLOCK),
        "PRG size {prg_size} is not a non-zero multiple of 4 KiB"
    );
    let mut prg = vec![0u8; prg_size];
    for base in (0..prg_size).step_by(BLOCK) {
        prg[base..base + 7].copy_from_slice(&[
            0xA9,
            SENTINEL_VALUE, // LDA #$A5
            0x85,
            SENTINEL_ZP, // STA $10
            0x4C,
            lo,
            hi, // JMP entry
        ]);
        // NMI, RESET, IRQ: all the entry, little-endian.
        prg[base + BLOCK - 6..base + BLOCK].copy_from_slice(&[lo, hi, lo, hi, lo, hi]);
    }
    prg
}

/// [`assert_sentinel_ran_at`] for a routine that runs at `$C000`.
///
/// # Panics
///
/// As [`assert_sentinel_ran_at`].
pub fn assert_sentinel_ran(nes: &mut Nes, label: &str) {
    assert_sentinel_ran_at(nes, label, DEFAULT_ENTRY);
}

/// Assert that the sentinel routine ran on `nes` at `entry`, naming `label`
/// (usually the mapper id) in every failure message.
///
/// # Panics
///
/// When RAM `$10` does not hold `$A5`, when PC is not one of the routine's
/// opcodes, or when `entry` does not hold the routine's `LDA`.
pub fn assert_sentinel_ran_at(nes: &mut Nes, label: &str, entry: u16) {
    let pc = nes.cpu_snapshot().pc;
    let sentinel = nes.cpu_bus_peek(SENTINEL_ADDR);
    assert_eq!(
        sentinel, SENTINEL_VALUE,
        "{label}: RAM $10 = {sentinel:#04x}; the reset vector never ran the \
         {entry:#06x} routine (PC {pc:#06x})"
    );
    assert!(
        ROUTINE_OPCODES.contains(&pc.wrapping_sub(entry)),
        "{label}: PC {pc:#06x} is not an instruction of the fixture routine \
         at {entry:#06x}"
    );
    assert_eq!(
        nes.cpu_bus_peek(entry),
        0xA9,
        "{label}: {entry:#06x} does not hold the fixture's `LDA #$A5`"
    );
}
