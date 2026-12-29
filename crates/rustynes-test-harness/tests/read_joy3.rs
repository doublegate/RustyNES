//! `read_joy3/*.nes` corpus (controller-read regression ROMs).
//!
//! IMPORTANT — protocol finding (v2.1.0 coverage wiring): unlike the blargg
//! `$6000` corpora, the `read_joy3` ROMs do **not** use the `$6000` status
//! protocol. They report results as on-screen text (the `$6000..$6003`
//! window stays `0x00 0x00 0x00 0x00` for the entire run — no `$DE $B0 $61`
//! magic is ever written). So there is no status byte to strict-assert
//! against; a `run_nes_blargg` "status == 0" check would be a FALSE pass
//! (it would read the never-initialised `$6000 = 0x00`).
//!
//! These ROMs are therefore wired as framebuffer-FNV-1a visual smokes: each
//! ROM is run for a fixed number of frames and the framebuffer hash is
//! snapshotted via `insta`. The rendered framebuffer is where the
//! "passed/failed" / per-button error text actually appears, so a hash
//! change flags either a controller-read regression or a render regression.
//! The hashes are deterministic (verified stable across two runs).
//!
//! Subsystems exercised: the standard-controller serial `$4016`/`$4017`
//! read path. `count_errors` / `count_errors_fast` specifically stress
//! controller reads that race DMC DMA (the DMA-during-$4016 bit-steal
//! corner) — suspect subsystem if these hashes ever drift: the controller
//! shift-register read during an active DMC/OAM DMA.
//!
//! DMC-controller-conflict status (v2.2.x accuracy-polish research,
//! Item 1): the hardware bug — a `$4016`/`$4017` read whose cycle coincides
//! with a DMC DMA double-clocks the controller shift register, losing or
//! duplicating a joypad bit — is ALREADY MODELLED in
//! `rustynes_core::bus::Bus::dmc_dma_read` (the `$4016`/`$4017` conflict arms call
//! `controllers[port].read()`, advancing the shift register during the DMC
//! fetch). Verified empirically: `count_errors.nes` runs its 1000-iteration
//! loop and renders **"Conflicts: 134/1000"** at frame 240 — i.e. our core
//! produces 134 real DMC-vs-`$4016` conflicts, and the conflict-tolerant
//! `read_joy` routine compensates for every one (the ROM never hits its
//! `test_failed` halt; the loop runs to completion).
//!
//! **v2.6.5 moved both counts, deliberately.** `Controller::write_strobe`
//! dropped an owed shift unconditionally — the first defect this programme's
//! co-simulation proved in the ORACLE rather than in the DUT — and fixing it
//! changes exactly the shift-register-during-DMA behaviour these two ROMs
//! exist to stress. Measured on both sides, `main` against the fix:
//!
//! | ROM | before | after |
//! |---|---|---|
//! | `count_errors.nes` | Conflicts: 149/1000 | **134/1000** |
//! | `count_errors_fast.nes` | Errors: 75/1000 | **58/1000** |
//!
//! Both counts fall and neither reaches zero, which is the direction a
//! dropped-shift fix should produce: fewer controller-read errors, with the
//! conflict model still active. The failure mode this snapshot guards against
//! — "dropping the count toward 0", i.e. the conflict model being DISABLED —
//! is not what happened, and that was checked by decoding the screens rather
//! than by observing that a hash changed. `AccuracyCoin`'s `Controller Clocking`
//! moves from success code 2 (Famicom) to code 1 (NES / AV Famicom) in the same
//! change, which is the console this project models.
//!
//! This older test shell
//! reports ONLY on-screen (no `$6000` magic), so the framebuffer-FNV-1a
//! snapshot below LOCKS that exact completed screen: a regression that
//! DISABLED the conflict model (dropping the count toward 0) or that broke the
//! compensation (halting at "Failed") would change the hash and trip the test.
//! No chip change was made for Item 1.
//!
//! **v3.8.3: the model is not right, and one of these ROMs had been saying so.**
//! `thorough_test` prints `Failed`, and its hash pinned that screen from v1.0.0 on
//! without anyone reading it. It puts a DMC DMA at every possible point of a
//! routine that reads the controller four times, and requires that "no more than
//! one corruption can occur out of the four". Ours has more, for the reason of
//! `T-DMC-DMA-READ-ALIGNMENT` (`dmc_dma.rs`). The test below reads the verdict.
//! The counts of the two `count_errors` ROMs are too high for the same reason.
//!
//! Per `docs/testing-strategy.md` §Layer 4 (visual regression corpus).

#![cfg(feature = "test-roms")]

mod common;

use common::{fnv1a64, rom_path};
use std::fs;

use rustynes_core::Nes;
use rustynes_test_harness::{ScreenVerdict, run_nes_screen};

/// Run `rel` for `frames` frames with no input and return the framebuffer
/// FNV-1a hash. (The `read_joy3` ROMs self-drive — no controller input is
/// needed to reach the on-screen result text.)
fn run_and_hash(rel: &str, frames: u64) -> String {
    let path = rom_path(rel);
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let mut nes = Nes::from_rom(&bytes).unwrap_or_else(|e| panic!("parse {rel}: {e}"));
    for _ in 0..frames {
        nes.run_frame();
    }
    let fb = nes.framebuffer();
    format!(
        "rom={rel} frames={frames} fb_bytes={} fnv1a64={:016x}",
        fb.len(),
        fnv1a64(fb)
    )
}

#[test]
fn read_joy3_test_buttons() {
    let snap = run_and_hash("nes-test-roms/read_joy3/test_buttons.nes", 240);
    insta::assert_snapshot!("read_joy3_test_buttons_f240", snap);
}

#[test]
fn read_joy3_thorough_test() {
    let snap = run_and_hash("nes-test-roms/read_joy3/thorough_test.nes", 240);
    insta::assert_snapshot!("read_joy3_thorough_test_f240", snap);
}

/// An expected failure (`T-DMC-DMA-READ-ALIGNMENT`): it asserts today's wrong
/// verdict, so it turns red when that changes. Then it must ask for `Passed`.
#[test]
fn read_joy3_thorough_test_expected_failure() {
    let bytes = fs::read(rom_path("nes-test-roms/read_joy3/thorough_test.nes")).expect("read ROM");
    let r = run_nes_screen(&bytes, 1200, false).expect("rom must parse + run");
    assert_eq!(r.verdict, ScreenVerdict::Failed(1), "{}", r.text);
}

#[test]
fn read_joy3_count_errors() {
    // DMC-DMA-during-$4016 bit-steal stress (controller read during DMA).
    let snap = run_and_hash("nes-test-roms/read_joy3/count_errors.nes", 240);
    insta::assert_snapshot!("read_joy3_count_errors_f240", snap);
}

#[test]
fn read_joy3_count_errors_fast() {
    // DMC-DMA-during-$4016 bit-steal stress (controller read during DMA).
    let snap = run_and_hash("nes-test-roms/read_joy3/count_errors_fast.nes", 240);
    insta::assert_snapshot!("read_joy3_count_errors_fast_f240", snap);
}
