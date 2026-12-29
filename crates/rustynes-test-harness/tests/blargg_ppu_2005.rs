//! blargg `blargg_ppu_tests_2005.09.15b/*.nes` corpus.
//!
//! Five NROM (mapper 0) PPU regression ROMs covering palette RAM
//! read/write, sprite (OAM) RAM, the VBL-flag clear timing, basic VRAM
//! ($2007) access, and the power-on palette state. Each prints a result code on
//! screen, `$01` for a pass (the corpus's `readme.txt`), and never writes
//! `$6000`. Until v3.8.3 this file read `$6000` all the same, found the 0 of
//! untouched RAM there, and could not fail.
//!
//! Per `docs/testing-strategy.md` §Layer 3.
//!
//! Observed status (v3.8.3, the first time their verdict was read): four PASS.
//! `power_up_palette` reports `$02`, "palette differs from table", with the
//! default power-on palette and `$01` with the option that loads the table. Its
//! readme says "These values are probably unique to my NES", so `$02` is not a
//! defect: the ROM compares with one console.

#![cfg(feature = "test-roms")]

use std::fs;
use std::path::PathBuf;

use rustynes_core::PaletteInit;
use rustynes_test_harness::{CodeVerdict, Setup, run_nes_result_code_with};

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

fn run(name: &str, setup: Setup<'_>) -> CodeVerdict {
    let path = rom_path(&format!(
        "nes-test-roms/blargg_ppu_tests_2005.09.15b/{name}"
    ));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let r = run_nes_result_code_with(&bytes, 600, setup).expect("rom must parse + run");
    eprintln!(
        "{name}: {:?} frames={} screen={:?}",
        r.verdict, r.frames, r.text
    );
    r.verdict
}

#[test]
fn blargg_ppu_2005_palette_ram() {
    assert_eq!(run("palette_ram.nes", Setup::PLAIN), CodeVerdict::Passed);
}

#[test]
fn blargg_ppu_2005_sprite_ram() {
    assert_eq!(run("sprite_ram.nes", Setup::PLAIN), CodeVerdict::Passed);
}

#[test]
fn blargg_ppu_2005_vbl_clear_time() {
    assert_eq!(run("vbl_clear_time.nes", Setup::PLAIN), CodeVerdict::Passed);
}

#[test]
fn blargg_ppu_2005_vram_access() {
    assert_eq!(run("vram_access.nes", Setup::PLAIN), CodeVerdict::Passed);
}

/// The ROM compares the palette at power-on with the one its author read from
/// his own console. The option loads that table; the default does not, and must
/// not pass here, or the option would do nothing.
#[test]
fn blargg_ppu_2005_power_up_palette() {
    assert_eq!(
        run(
            "power_up_palette.nes",
            Setup::with(&|nes| nes.set_power_up_palette(PaletteInit::Blargg))
        ),
        CodeVerdict::Passed
    );
    assert_eq!(
        run("power_up_palette.nes", Setup::PLAIN),
        CodeVerdict::Failed(2)
    );
}
