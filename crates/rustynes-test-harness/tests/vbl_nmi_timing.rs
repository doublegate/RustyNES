//! blargg `vbl_nmi_timing/*.nes` corpus (7 sub-ROMs).
//!
//! Companion suite to `ppu_vbl_nmi` covering the precise PPU-clock timing of
//! the frame structure, VBL set/clear, NMI suppression and disable, the
//! even/odd-frame dot skip, and NMI assertion timing. All NROM (mapper 0),
//! driven through the full lockstep `Nes`. The ROMs print `PASSED` or
//! `FAILED: #n` on screen and never write `$6000`: until v3.8.3 this file read
//! `$6000` all the same, found the 0 of untouched RAM there, and could not fail.
//!
//! Per `docs/testing-strategy.md` §Layer 3.
//!
//! Observed status (v3.8.3, the first time their verdict was read): all seven
//! PASS.
//!
//! v1.7.0 "Forge" F1 note: the v1.7.0 plan flags `5.nmi_suppression.nes` as a
//! v2.0 (`$2002` NMI-suppression race) item and asks for it to be `#[ignore]`d.
//! On THIS cycle-accurate core it already PASSES (read from the screen since v3.8.3) — the
//! suppression race is closed on the current dot-lockstep scheduler — so per the
//! hard contract (never reduce passing oracle coverage; "make MORE pass") it is
//! kept as a live, asserting pin rather than ignored. If a future timebase
//! refactor (ADR 0002) ever regresses it, this assertion will catch it.

#![cfg(feature = "test-roms")]

use std::fs;
use std::path::PathBuf;

use rustynes_test_harness::{ScreenVerdict, run_nes_screen};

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

fn run(name: &str, max_frames: u64) -> (ScreenVerdict, String, u64) {
    let path = rom_path(&format!("nes-test-roms/vbl_nmi_timing/{name}"));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let r = run_nes_screen(&bytes, max_frames, false).expect("rom must parse + run");
    (r.verdict, r.text, r.frames)
}

macro_rules! vbl_nmi_timing_test {
    ($name:ident, $rom:literal) => {
        #[test]
        fn $name() {
            let (s, m, f) = run($rom, 1000);
            eprintln!("{}: {s:?} frames={f} screen={m:?}", $rom);
            assert_eq!(s, ScreenVerdict::Passed, "{} failed: {m}", $rom);
        }
    };
}

vbl_nmi_timing_test!(vbl_nmi_timing_1_frame_basics, "1.frame_basics.nes");
vbl_nmi_timing_test!(vbl_nmi_timing_2_vbl_timing, "2.vbl_timing.nes");
vbl_nmi_timing_test!(vbl_nmi_timing_3_even_odd_frames, "3.even_odd_frames.nes");
vbl_nmi_timing_test!(vbl_nmi_timing_4_vbl_clear_timing, "4.vbl_clear_timing.nes");
vbl_nmi_timing_test!(vbl_nmi_timing_5_nmi_suppression, "5.nmi_suppression.nes");
vbl_nmi_timing_test!(vbl_nmi_timing_6_nmi_disable, "6.nmi_disable.nes");
vbl_nmi_timing_test!(vbl_nmi_timing_7_nmi_timing, "7.nmi_timing.nes");
