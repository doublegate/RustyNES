//! blargg CPU test ROMs that ship as NROM (mapper 0).
//!
//! Sprint-4 acceptance touches `instr_test_v5` (T-14-006), which uses MMC1
//! and so is gated on Sprint 5 (Phase 2 mapper work). NROM-bundled blargg
//! ROMs land here.

#![cfg(feature = "test-roms")]

use std::fs;
use std::path::PathBuf;

use rustynes_core::rustynes_cpu::Cpu;
use rustynes_test_harness::BlarggBus;

fn rom_path(rel: &str) -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .join("tests")
        .join("roms")
        .join(rel)
}

/// Step the ROM on the CPU-only bus for `cycles` and require that it never
/// jams.
///
/// **Not a verdict.** Both ROMs show theirs on screen, and this bus has no PPU.
/// `nes_blargg.rs` runs the same two on the full machine and reads it there.
fn runs_without_a_jam(rel: &str, cycles: u64) {
    let bytes = fs::read(rom_path(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"));
    let mut bus = BlarggBus::new(&bytes).expect("rom must parse");
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    while bus.cycles() < cycles {
        cpu.step(&mut bus);
        assert!(!cpu.is_jammed(), "{rel} jammed at ${:04X}", cpu.pc);
    }
}

#[test]
fn cpu_timing_test_runs_on_the_cpu_only_bus() {
    runs_without_a_jam("blargg/cpu_timing_test6/cpu_timing_test.nes", 50_000_000);
}

#[test]
fn branch_timing_basics_runs_on_the_cpu_only_bus() {
    runs_without_a_jam("blargg/branch_timing_tests/1.Branch_Basics.nes", 50_000_000);
}
