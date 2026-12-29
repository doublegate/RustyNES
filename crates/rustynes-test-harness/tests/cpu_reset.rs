//! blargg `cpu_reset` corpus (T-71-002, Phase 7 Sprint 1).
//!
//! Two sub-ROMs validating CPU reset semantics:
//! - `registers.nes` — A/X/Y/P/S register state at power and after a RESET.
//! - `ram_after_reset.nes` — that internal RAM is *preserved* across a warm
//!   RESET (only a power-cycle clears it).
//!
//! Both ROMs were already vendored under `tests/roms/assorted/` (see
//! `tests/roms/LICENSES.md`) but were not wired into a test until Phase 7.
//!
//! Both ask for a soft reset by writing `$81` to `$6000` and check the state
//! after it; the runner presses it. Until v3.8.3 the runner looked for the wrong
//! signature, so it never saw the request, and these two tests were `#[ignore]`d
//! as "interactive".
//!
//! Source: blargg's NES test ROMs (no licence stated; see `tests/roms/LICENSES.md`).

#![cfg(feature = "test-roms")]

use std::fs;
use std::path::PathBuf;

use rustynes_test_harness::{Outcome, run_nes_blargg};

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

fn run(name: &str, max_frames: u64) -> rustynes_test_harness::NesTestResult {
    let path = rom_path(&format!("assorted/{name}"));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    run_nes_blargg(&bytes, max_frames).unwrap_or_else(|e| panic!("rom must parse and run: {e}"))
}

/// The power-on register dump that `registers.nes` prints before it asks for
/// the reset (A/X/Y=$00, P=$34, S=$FD). It shows the prompt for two seconds
/// first, so 110 frames end before the request.
#[test]
fn cpu_reset_registers_power_on_state() {
    let result = run("cpu_reset_registers.nes", 110);
    assert_eq!(result.outcome, Outcome::TimedOut, "{}", result.message);
    assert!(
        result.message.contains("00 00 00 34 FD"),
        "power-on register dump mismatch (expected A X Y P S = 00 00 00 34 FD):\n{}",
        result.message
    );
}

#[test]
fn cpu_reset_registers_full_protocol() {
    let result = run("cpu_reset_registers.nes", 600);
    assert_eq!(result.outcome, Outcome::PASS, "{}", result.message);
}

#[test]
fn cpu_reset_ram_after_reset_full_protocol() {
    let result = run("cpu_reset_ram_after_reset.nes", 600);
    assert_eq!(result.outcome, Outcome::PASS, "{}", result.message);
}
