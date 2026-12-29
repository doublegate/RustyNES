//! MMC3 (mapper 4) test ROM coverage.
//!
//! Two suites by Shay Green (blargg) / kevtris:
//!
//! - `mmc3_test_2/rom_singles/*.nes` — clocking, details, A12 detection,
//!   scanline timing, and Sharp/NEC revision differences. Sub-ROMs 1, 2,
//!   3, 5 pass strictly as of v0.9.0. Sub-ROM 4 fails on sub-test #2
//!   ("Scanline 0 IRQ should occur later when `$2000=$08`") — this is
//!   part of the IRQ-timing residual tracked in CHANGELOG. Sub-ROM 6
//!   (NEC rev B) is mutually exclusive with sub-ROM 5 (Sharp rev A); we
//!   default to Sharp so 6 fails by design.
//! - `mmc3_irq_tests/*.nes` — older counterpart that prints its verdict
//!   on screen instead of at `$6000`; read from there since v3.8.3.
//!
//! Per `docs/testing-strategy.md` §Layer 3.
//!
//! ## 2026-08-31 — sub-ROM 4 has a MECHANISM now, and it is ours (T-ORACLE-001)
//!
//! The `_currently_fails` probe below and its ADR 0002 F5.0 escape hatch stand
//! unaltered; this note is added beside them rather than replacing them,
//! because the closure was an honest call made without this evidence.
//!
//! The `MiSTer` co-simulation DUT now fails `4-scanline_timing` at sub-test
//! **12**, where this emulator fails at **3**. On that ROM the DUT is the more
//! accurate of the two, and the difference was measured, not inferred:
//!
//! - This emulator does not drive PPU A12 high during the **pre-render line's**
//!   sprite-pattern fetch window, so the MMC3 counter is never clocked there.
//!   Its own `ppu-state-trace` shows scanline 261 with rendering on, sprites at
//!   `$1000`, `spr_count = 0`, and no clock — while scanline 0, with identical
//!   sprite state, clocks normally.
//! - Consequently `/IRQ` asserts a scanline late: cycle 1,250,873 against the
//!   DUT's 1,250,760, on identical CPU streams. The failure message here —
//!   "Scanline 0 IRQ should occur *sooner*" — is that lateness.
//! - The `NESdev` MMC3 page requires the clock: filtered A12 "oscillates exactly
//!   one time per scanline and **241 times per frame**", and sprite patterns are
//!   fetched "even if no sprites are visible". Suppressing it in the DUT fixed
//!   sub-test 2 and BROKE `2-details` sub-test 8, the 241-clock test.
//!
//! Two changes closed it on the DUT and are the candidate fix here: drive A12
//! from the pre-render sprite fetches, and **register the `/IRQ` output** so the
//! assertion the CPU samples trails the counter reaching zero by one CPU cycle.
//! A 0..8-cycle sweep picked 1 uniquely — 0 fails at sub-test 2, 2-5 overshoot
//! to sub-test 3.
//!
//! Landing it is a CORE change: re-measure `AccuracyCoin` 141/141 (RAM decoder),
//! re-run nestest, and report this whole battery before and after. Full record:
//! `to-dos/ROADMAP.md` T-ORACLE-001 and `RustyNES_MiSTer/docs/rung7-mappers.md`.
//!
//! ## v2.9.9 — landed, and the pre-render A12 premise above was wrong
//!
//! A per-cycle diff of this emulator's trace against the DUT's (both ours,
//! black-box only) found the pre-render clock present; what differed was the
//! IRQ. Path 1 of `Mmc3::clock_irq` asserted on a `$C001` reload to 0 only
//! when the `$C001` write had cleared a NON-zero counter, a condition the
//! `NESdev` page does not have. It existed to pass sub-test 2, and it did so
//! by raising the IRQ a scanline late, which is sub-test 3's failure. The
//! page's rule plus a deferral of the IRQ output to the next per-cycle hook
//! (the DUT's register; ADR 0002's 2026-10-05 correction says which cycle
//! that is) is now the model:
//!
//! - `mmc3_test_2/4` and `mmc3_test/4` move from sub-test 3 to sub-test 9
//!   ("Scanline 0 IRQ should occur sooner when `$2000=$10`");
//! - `mmc3_test/5-MMC3` passes, so its `_strict` test runs and its probe is
//!   gone;
//! - `mmc3_test/6-MMC6` fails at the alternate-revision assertion "IRQ
//!   shouldn't occur when reloading after counter normally reaches 0", which
//!   this project fails by design, as it does `mmc3_test_2/6-MMC3_alt`;
//! - every other MMC3 ROM, `AccuracyCoin` and nestest are unchanged.
//!
//! The two traces then agree for 6,253,826 cycles instead of 1,250,766.

#![cfg(feature = "test-roms")]

use std::fs;
use std::path::PathBuf;

use rustynes_test_harness::{Outcome, ScreenVerdict, Setup, run_nes_blargg, run_nes_screen_with};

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

fn run(name: &str, max_frames: u64) -> (Outcome, String, u64) {
    let path = rom_path(name);
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let r = run_nes_blargg(&bytes, max_frames).expect("rom must parse + run");
    (r.outcome, r.message, r.frames)
}

// ---------- mmc3_test_2 ----------

#[test]
fn mmc3_test_2_1_clocking() {
    let (s, m, _) = run("blargg/mmc3_test_2/1-clocking.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test_2 1-clocking failed: {m}");
}

#[test]
fn mmc3_test_2_2_details() {
    let (s, m, _) = run("blargg/mmc3_test_2/2-details.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test_2 2-details failed: {m}");
}

#[test]
fn mmc3_test_2_3_a12_clocking() {
    let (s, m, _) = run("blargg/mmc3_test_2/3-A12_clocking.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test_2 3-A12_clocking failed: {m}");
}

#[test]
fn mmc3_test_2_4_scanline_timing_strict() {
    let (s, m, _) = run("blargg/mmc3_test_2/4-scanline_timing.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test_2 4-scanline_timing: {m}");
}

#[test]
fn mmc3_test_2_5_mmc3() {
    // Sharp (rev A) behavior — the project default.
    let (s, m, _) = run("blargg/mmc3_test_2/5-MMC3.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test_2 5-MMC3 failed: {m}");
}

/// v3.1.0 (`T-MMC3-NEC-OVERRIDE`, ACC-13): sub-ROM 6 tests the alternate
/// IRQ behaviour (MMC3A / non-Sharp MMC3B), which the default (Sharp) fails by
/// design. Under the override it passes; and sub-ROM 5 (Sharp-only) then
/// fails, which proves the override changed the behaviour rather than
/// leaving both on the default.
#[test]
fn mmc3_test_2_6_passes_under_the_alternate_revision_override() {
    use rustynes_core::rustynes_mappers::Mmc3Revision;
    let run_with = |rom: &str| {
        let path = rom_path(rom);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        rustynes_test_harness::run_nes_blargg_with(
            &bytes,
            600,
            Setup::with(&|nes| {
                assert!(
                    nes.set_mmc3_revision_override(Some(Mmc3Revision::Nec)),
                    "a mapper-4 board applies the override"
                );
            }),
        )
        .expect("runs")
    };
    let alt = run_with("blargg/mmc3_test_2/6-MMC3_alt.nes");
    assert_eq!(
        alt.outcome,
        Outcome::PASS,
        "6-MMC3_alt under the override: {}",
        alt.message
    );
    let sharp = run_with("blargg/mmc3_test_2/5-MMC3.nes");
    assert!(
        sharp.outcome.failure_code().is_some(),
        "5-MMC3 (Sharp only) must fail under the alternate override, or the override did \
         nothing; it ended as {:?}",
        sharp.outcome
    );
}

/// The override is configuration: a power cycle rebuilds the board from its
/// header and the override is re-applied; clearing it returns the header's.
#[test]
fn the_mmc3_override_survives_a_power_cycle_and_clears() {
    use rustynes_core::rustynes_mappers::Mmc3Revision;
    let path = rom_path("blargg/mmc3_test_2/5-MMC3.nes");
    let bytes = std::fs::read(&path).expect("read");
    let mut nes = rustynes_core::Nes::from_rom(&bytes).expect("parse");
    assert!(
        nes.mapper_info().name.contains("Sharp"),
        "{}",
        nes.mapper_info().name
    );
    nes.set_mmc3_revision_override(Some(Mmc3Revision::Nec));
    assert!(nes.mapper_info().name.contains("Nec"));
    nes.power_cycle();
    assert!(
        nes.mapper_info().name.contains("Nec"),
        "the rebuilt board kept the override: {}",
        nes.mapper_info().name
    );
    nes.set_mmc3_revision_override(None);
    assert!(
        nes.mapper_info().name.contains("Sharp"),
        "back to the header's"
    );
}

/// v3.1.0 (PR #594 review): the override is configuration, so restoring a
/// state never changes which revision runs. The MMC3's live revision travels
/// in its MAP section, and until this fix a restore installed the SAVED one:
/// a state saved under the override and loaded without it kept running the
/// alternate revision while `mmc3_revision_override()` reported `None`, and
/// the reverse.
#[test]
fn a_restore_keeps_the_configured_mmc3_revision() {
    use rustynes_core::rustynes_mappers::Mmc3Revision;
    let path = rom_path("blargg/mmc3_test_2/5-MMC3.nes");
    let bytes = std::fs::read(&path).expect("read");
    let mut nes = rustynes_core::Nes::from_rom(&bytes).expect("parse");

    nes.set_mmc3_revision_override(Some(Mmc3Revision::Nec));
    let under_override = nes.snapshot();
    nes.set_mmc3_revision_override(None);
    let at_header = nes.snapshot();

    nes.restore(&under_override).expect("restore");
    assert_eq!(nes.mmc3_revision_override(), None);
    assert!(
        nes.mapper_info().name.contains("Sharp"),
        "a state saved under the override must not bring it back: {}",
        nes.mapper_info().name
    );

    nes.set_mmc3_revision_override(Some(Mmc3Revision::Nec));
    nes.restore(&at_header).expect("restore");
    assert!(
        nes.mapper_info().name.contains("Nec"),
        "a state saved at the header's revision must not drop the override: {}",
        nes.mapper_info().name
    );
}

#[test]
#[ignore = "by-design fail at the default: sub-ROM 6 is the alternate MMC3 IRQ revision; \
            the default is Sharp (sub-ROM 5). Runs under the override in \
            mmc3_test_2_6_passes_under_the_alternate_revision_override"]
fn mmc3_test_2_6_mmc3_alt_strict() {
    let (s, m, _) = run("blargg/mmc3_test_2/6-MMC3_alt.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test_2 6-MMC3_alt: {m}");
}

#[test]
fn mmc3_test_2_6_mmc3_alt_currently_fails_by_design() {
    // Sharp rev A vs. NEC rev B are mutually exclusive. With Sharp as the
    // default, sub-ROM 6 must fail. If it ever passes here, the default
    // revision has silently flipped.
    let (s, _, _) = run("blargg/mmc3_test_2/6-MMC3_alt.nes", 600);
    assert!(
        s.failure_code().is_some(),
        "mmc3_test_2/6 (NEC rev B) unexpectedly PASSES on a Sharp-default build — \
         the default MMC3 revision may have flipped; please re-check Mapper::default()"
    );
}

// ---------- mmc3_test (v1, the older kevtris/blargg suite) ----------
//
// v1.5.0 Workstream C1 (TASVideos compatibility pass). The original
// `mmc3_test` suite (Shay Green / kevtris) predates `mmc3_test_2` and uses
// the SAME blargg `$6000` status protocol (the `$DE $B0 $G1` signature is
// in its readme). It is a DISTINCT set of ROMs (verified by SHA-256) that
// re-derives the MMC3 scanline-counter + IRQ behavior with stricter,
// older assertions — a good independent gate beyond the 139 AccuracyCoin.
//
// Observed against the cycle-accurate core (pinned 2026-06-16):
//   - 1-clocking      PASS (strict)
//   - 2-details       PASS (strict)
//   - 3-A12_clocking  PASS (strict)
//   - 4-scanline_timing FAIL #3 ("Scanline 0 IRQ should occur sooner when
//     $2000=$08") — the SAME 1-CPU-cycle scanline-IRQ bracket residual as
//     `mmc3_test_2/4` #3, deferred to the v2.0 fractional-master-clock
//     refactor (ADR 0002).
//   - 5-MMC3          FAIL #2 ("Should reload and set IRQ every clock when
//     reload is 0") — MMC3 reload-to-0 IRQ-cadence precision; same ADR-0002
//     scanline-counter-timing axis (the structural reload-to-0 ASSERTION is
//     present — see `Mmc3::clock_irq` path 2 — only the sub-scanline cadence
//     differs). NB: `mmc3_test_2/5-MMC3` PASSES strictly; this older v1
//     sub-test asserts a tighter cadence.
//   - 6-MMC6          FAIL #2 ("IRQ should be set when reloading to 0 after
//     clear") — same MMC6 reload-to-0 cadence axis (ADR 0002).
//
// Per the test-ROM-is-spec discipline these expectations are PINNED: the
// three passing ROMs are strict, and 4/5/6 are documented expected-fail
// probes that flag if the failure SHAPE changes or a ROM unexpectedly
// passes (then flip the strict test on and delete the probe).

#[test]
fn mmc3_test_v1_1_clocking() {
    let (s, m, _) = run("blargg/mmc3_test/1-clocking.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test v1 1-clocking failed: {m}");
}

#[test]
fn mmc3_test_v1_2_details() {
    let (s, m, _) = run("blargg/mmc3_test/2-details.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test v1 2-details failed: {m}");
}

#[test]
fn mmc3_test_v1_3_a12_clocking() {
    let (s, m, _) = run("blargg/mmc3_test/3-A12_clocking.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test v1 3-A12_clocking failed: {m}");
}

#[test]
fn mmc3_test_v1_4_scanline_timing_strict() {
    let (s, m, _) = run("blargg/mmc3_test/4-scanline_timing.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test v1 4-scanline_timing: {m}");
}

/// Passes from v2.9.9 (T-ORACLE-001). From v2.6.15 it was ignored as a
/// superseded assertion: its sub-test 2 asserts on the `$C001`-pending reload
/// to 0, which the oracle then declined in order to pass `4-scanline_timing`
/// sub-test 2. The `NESdev` rule asserts there, and with the one-cycle IRQ
/// deferral it no longer costs `4-scanline_timing` anything.
#[test]
fn mmc3_test_v1_5_mmc3() {
    let (s, m, _) = run("blargg/mmc3_test/5-MMC3.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test v1 5-MMC3: {m}");
}

#[test]
#[ignore = "BY-DESIGN FAIL (reworded v2.9.9; reclassified v2.6.15 from an ADR 0002 F5.0 IRQ-timing residual). Its sub-test 2 used to fail on the $C001 reload rule T-ORACLE-001 replaced; it now passes. This ROM is the v1 corpus's ALTERNATE-revision ROM: its own header names Crystalis, the chip mmc3_test_2's readme identifies as revision A, and mmc3_test_2/6-MMC3_alt carries that header verbatim. This project models the NORMAL revision, so the alt-only assertions here fail BY DESIGN exactly as mmc3_test_2/6-MMC3_alt does. That is structural, not an IRQ-timing residual."]
fn mmc3_test_v1_6_mmc6_strict() {
    let (s, m, _) = run("blargg/mmc3_test/6-MMC6.nes", 600);
    assert_eq!(s, Outcome::PASS, "mmc3_test v1 6-MMC6: {m}");
}

#[test]
fn mmc3_test_v1_6_mmc6_currently_fails() {
    let (s, m, _) = run("blargg/mmc3_test/6-MMC6.nes", 600);
    assert!(
        s.failure_code().is_some(),
        "mmc3_test v1/6 unexpectedly PASSES — flip the `_strict` test on and delete this probe; msg={m}"
    );
    // v2.9.9: the alternate-revision assertion, failed by design (see the
    // `_strict` test's note). Until v2.9.9 it failed earlier, at sub-test 2,
    // on the `$C001` reload rule T-ORACLE-001 replaced.
    assert!(
        m.contains("IRQ shouldn't occur when reloading after counter normally reaches 0"),
        "mmc3_test v1/6 failure shape changed (was the alternate-revision assertion from v2.9.9) — re-diagnose; got: {m}"
    );
}

// ---------- mmc3_irq_tests (reports on screen) ----------
//
// The older suite prints `PASSED` or `FAILED: #n` on screen and never writes
// `$6000`. Until v3.8.3 it was only run "without panicking", on the belief that
// it had no readable verdict. Its readme: "The last two ROMs test different
// revisions of the MMC3, so at most only one will pass on a particular
// emulator."

fn mmc3_irq(name: &str, alternate: bool) -> ScreenVerdict {
    let path = rom_path(&format!("blargg/mmc3_irq_tests/{name}"));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let r = run_nes_screen_with(
        &bytes,
        600,
        Setup::with(&|nes| {
            use rustynes_core::rustynes_mappers::Mmc3Revision;
            if alternate {
                assert!(nes.set_mmc3_revision_override(Some(Mmc3Revision::Nec)));
            }
        }),
    )
    .expect("rom must parse + run");
    eprintln!(
        "{name}: {:?} frames={} screen={:?}",
        r.verdict, r.frames, r.text
    );
    r.verdict
}

#[test]
fn mmc3_irq_tests_1_clocking() {
    assert_eq!(mmc3_irq("1.Clocking.nes", false), ScreenVerdict::Passed);
}

#[test]
fn mmc3_irq_tests_2_details() {
    assert_eq!(mmc3_irq("2.Details.nes", false), ScreenVerdict::Passed);
}

#[test]
fn mmc3_irq_tests_3_a12_clocking() {
    assert_eq!(mmc3_irq("3.A12_clocking.nes", false), ScreenVerdict::Passed);
}

#[test]
fn mmc3_irq_tests_4_scanline_timing() {
    assert_eq!(
        mmc3_irq("4.Scanline_timing.nes", false),
        ScreenVerdict::Passed
    );
}

/// Sub-ROM 5 is the alternate revision (A), sub-ROM 6 the normal one (B), the
/// project's default. Each must pass on its own revision and fail on the other.
#[test]
fn mmc3_irq_tests_5_and_6_tell_the_revisions_apart() {
    for (name, alternate) in [("5.MMC3_rev_A.nes", true), ("6.MMC3_rev_B.nes", false)] {
        assert_eq!(mmc3_irq(name, alternate), ScreenVerdict::Passed, "{name}");
        assert!(
            matches!(mmc3_irq(name, !alternate), ScreenVerdict::Failed(_)),
            "{name} must fail on the other revision"
        );
    }
}
