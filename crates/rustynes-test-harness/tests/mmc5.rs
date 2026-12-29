//! MMC5 (mapper 5) test ROM coverage.
//!
//! Aggregated MMC5 test suite from `christopherpow/nes-test-roms`'s
//! `mmc5test/` directory. These exercise:
//!
//! - Banking and bank-switching invariants (`mmc5test_v1.nes`,
//!   `mmc5test_v2.nes`).
//! - `ExRAM` modes 00/01/10/11 (`mmc5exram.nes`).
//!
//! Per `docs/testing-strategy.md` §Layer 3.
//!
//! Note: these ROMs report results visually (palette / on-screen text)
//! rather than through the blargg `$6000` status byte. They also probe
//! deep MMC5 features (split-screen `ExGrafix`, audio extension) where
//! some sub-tests are deferred to v1.x. We can only smoke-test that
//! the emulator runs each ROM without panicking or jamming and draws
//! something.

#![cfg(feature = "test-roms")]

use std::fs;
use std::path::PathBuf;

use rustynes_core::Nes;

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

/// Runs the ROM for 600 frames: no panic, no JAM, and a picture that is not one
/// flat colour. **A smoke test, not a verdict.**
fn smoke_mmc5(rel: &str) {
    let path = rom_path(rel);
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let mut nes = Nes::from_rom(&bytes).expect("rom must parse");
    for _ in 0..600 {
        nes.run_frame();
    }
    assert!(!nes.cpu().is_jammed(), "{rel} jammed the CPU");
    let fb = nes.framebuffer();
    assert!(
        fb.as_chunks::<4>()
            .0
            .split_first()
            .is_some_and(|(first, rest)| rest.iter().any(|px| px != first)),
        "{rel} drew one flat colour"
    );
}

#[test]
fn mmc5_test_v1_smoke() {
    smoke_mmc5("mmc5/mapper_mmc5test_v1.nes");
}

#[test]
fn mmc5_test_v2_smoke() {
    smoke_mmc5("mmc5/mapper_mmc5test_v2.nes");
}

#[test]
fn mmc5_exram_smoke() {
    smoke_mmc5("mmc5/mapper_mmc5exram.nes");
}
