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

/// Addresses PC can hold after a frame: the routine's three opcodes.
pub const ROUTINE_OPCODE_ADDRS: [u16; 3] = [0xC000, 0xC002, 0xC004];

/// A PRG-ROM image of `prg_size` bytes with the sentinel routine at the base
/// of every 4 KiB block and NMI / RESET / IRQ vectors to `$C000` at its end.
///
/// # Panics
///
/// If `prg_size` is not a non-zero multiple of 4 KiB: every iNES PRG size is
/// a multiple of 16 KiB, so that is a bug in the caller.
#[must_use]
pub fn sentinel_prg(prg_size: usize) -> Vec<u8> {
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
            0x00,
            0xC0, // JMP $C000
        ]);
        // NMI, RESET, IRQ: all $C000, little-endian.
        prg[base + BLOCK - 6..base + BLOCK].copy_from_slice(&[0x00, 0xC0, 0x00, 0xC0, 0x00, 0xC0]);
    }
    prg
}

/// Assert that the sentinel routine ran on `nes`, naming `label` (usually
/// the mapper id) in every failure message.
///
/// # Panics
///
/// When RAM `$10` does not hold `$A5`, when PC is not one of the routine's
/// opcodes, or when `$C000` does not hold the routine's `LDA`.
pub fn assert_sentinel_ran(nes: &mut Nes, label: &str) {
    let pc = nes.cpu_snapshot().pc;
    let sentinel = nes.cpu_bus_peek(SENTINEL_ADDR);
    assert_eq!(
        sentinel, SENTINEL_VALUE,
        "{label}: RAM $10 = {sentinel:#04x}; the reset vector never ran the \
         $C000 routine (PC {pc:#06x})"
    );
    assert!(
        ROUTINE_OPCODE_ADDRS.contains(&pc),
        "{label}: PC {pc:#06x} is not an instruction of the fixture routine \
         ($C000 / $C002 / $C004)"
    );
    assert_eq!(
        nes.cpu_bus_peek(0xC000),
        0xA9,
        "{label}: $C000 does not hold the fixture's `LDA #$A5`"
    );
}
