//! `AccuracyCoin` (100thCoin / Chris Siebert) NES accuracy battery.
//!
//! Source: <https://github.com/100thCoin/AccuracyCoin>, MIT-licensed
// REUSE-IgnoreStart (cites the ROM's upstream notice; REUSE.toml covers this file)
//! (Copyright (c) 2025 Chris Siebert). The repository ships
// REUSE-IgnoreEnd
//! `AccuracyCoin.nes` (NROM, 32 KiB PRG + 8 KiB CHR, horizontal mirroring)
//! at the root.
//!
//! Per the upstream README: "`AccuracyCoin` is a large collection of NES
//! accuracy tests on a single NROM cartridge … this ROM currently has
//! 139 tests. These tests print 'PASS' or 'FAIL' on screen, and in the
//! event of a failure, this ROM also provides an error code."
//!
//! ## Pass-rate measurement
//!
//! Two parallel measurements are taken on every run:
//!
//! 1. **Framebuffer-decoded headline** (`BatteryResult`): the
//!    [`accuracy_coin::classify_grid`] grid sampler reads the on-screen
//!    summary page. This is the legacy measurement and is retained for
//!    backward compatibility / regression detection.
//! 2. **RAM-direct per-test decoder** ([`accuracy_coin_catalog`]):
//!    reads each test's result byte from its fixed CPU-RAM address
//!    (catalogued from the upstream `AccuracyCoin.asm`). Reports per-suite
//!    breakdowns + per-failing-test names + error codes. This is the
//!    authoritative measurement and the one the CI floor checks.
//!
//! When the two measurements disagree by more than 1 cell, the
//! divergence is logged but does not fail the test (the framebuffer
//! decoder has a known stride bug — see the rustdoc on
//! [`accuracy_coin`] — and the RAM decoder is the source of truth).

#![cfg(feature = "test-roms")]

use rustynes_test_harness::accuracy_coin::{self, BatteryResult};
use rustynes_test_harness::accuracy_coin_catalog;

/// Minimum pass rate enforced on every CI run (against the RAM-direct
/// measurement).
///
/// Set conservatively below the current measured baseline so cosmetic
/// regressions don't silently bury an accuracy regression. The v0.9.x
/// floor in the gap-analysis plan is `0.65` (against the RAM-direct
/// measurement); the v1.0.0 quality bar is `0.90` once the Track C1
/// coordinated IRQ-timing rework + the `AccuracyCoin` gap-closing fixes
/// land. When the measured rate exceeds those thresholds in CI, raise
/// this constant — don't lower it.
///
/// ## Calibration history
///
/// - **0.65 (previous)**: calibrated against the framebuffer-decoded
///   `BatteryResult` which reported `75.93%` over `108` cells.
/// - **0.60 (current)**: calibrated against the RAM-direct decoder
///   which reports `64.03%` over `139` assigned tests. The framebuffer
///   decoder had a grid-stride bug (16 cols × stride 10 vs the ROM's
///   20 cols × stride 8) and silently missed 31 cells — pages 5, 10,
///   15, 20 in the ROM's layout. **This is a calibration correction,
///   not an accuracy regression.** The same emulator state that
///   measured `75.93%` via framebuffer measures `64.03%` via RAM.
const MIN_PASS_RATE: f64 = 0.60;

/// The exact number of `AccuracyCoin` tests the shipped headless build
/// passes, re-blessed at the 2026-09 upstream re-sync (upstream `69c8860`;
/// the ROM has since moved to `46199ae4`, which changes no verdict — see
/// `tests/roms/accuracycoin/RUNTIME.md`).
///
/// 143 of 144 assigned. The catalog grew 141 -> 144 assigned tests and
/// **nothing that passed before stopped passing**: upstream removed no
/// test, so 144 assigned minus the ONE known-failing row below is exactly
/// the previous 141 plus the two new tests that pass (`Misaligned OAM DMA`
/// and `Misaligned OAM2 Address`, the latter closed by the v9 OAM2 counter
/// after it was found to have been passing via two cancelling errors).
///
/// **That was true at v2.6.17 and stopped being true at v2.6.18**, which
/// closed `Frozen OAM2 Increment` and emptied `KNOWN_FAILING` — leaving this
/// paragraph naming a failure that no longer exists for two releases. The
/// count is now **144 of 144** with `KNOWN_FAILING` empty. `KNOWN_FAILING` is
/// the authority and this prose must agree with it; the drift mechanism was
/// that the list was emptied and the sentence above it was not.
///
/// **v3.1.0 re-sync to upstream `f5f41dc2`: 146 of 146.** The catalog grew
/// 144 -> 146 scored rows (`DMA Landing on Write`, `DMC Reload Timing`).
/// The new ROM failed two tests, both fixed in the same change: `DMA Landing
/// on Write` (a load DMA refused by a write took three cycles, not four) and
/// `Misaligned OAM behavior`, which the old ROM had recorded as a PASS while
/// tests 3, 6 and 7 failed: its fail path returned into the test body
/// without popping the return address (upstream `adacbc23`), so every
/// failure after test 2 fell through to the pass at the end.
///
/// **v3.6.2 re-sync to upstream `66e87112`: 147 of 147.** The catalog grew
/// 146 -> 147 scored rows (`DMC Playback Rate`, `$0498`); the new ROM passed
/// on its first run, with no emulator change.
///
/// **v3.7.3 re-sync to upstream `a4807f1`: still 147 of 147.** Nine upstream
/// commits, no test added or removed (the catalog re-extracts byte-identical);
/// `DMA Landing on Write` gained a VBlank-synced prerequisite check of the PPU
/// register mirrors, and the shared return-address fix-up was corrected. The
/// new ROM passed on its first run, again with no emulator change.
///
/// Asserted alongside the known-failing set so that a battery which
/// *under-executes* (early bail, skipped suite, decoder that stops
/// assigning cells) fails as loudly as one that regresses — an empty
/// failing list is not by itself evidence of success. Re-bless this
/// together with `docs/STATUS.md` if an upstream ROM update changes the
/// catalog.
const EXPECTED_PASS_COUNT: u32 = 147;

/// The `AccuracyCoin` tests this build is known to fail, pinned BY NAME.
///
/// **Empty as of v2.6.18** — the battery reads 144/144 (146/146 since the
/// v3.1.0 re-sync, 147/147 from v3.6.2's, still 147/147 at v3.7.3's
/// `a4807f1`). The list stays, and
/// stays documented, because it is the mechanism that makes a future gap
/// explicit rather than absorbed into a lowered count.
///
/// This is an allowance, so it FAILS BOTH WAYS on purpose: a new failure is
/// caught because it is absent from this list, and a *fixed* failure is
/// caught because it is present and no longer failing. A one-directional
/// allowance silently hides the improvement it was written to tolerate,
/// which is how a stale exclusion survived seven releases in v2.6.9 — and it
/// is what caught `Frozen OAM2 Increment` closing here.
///
/// `Frozen OAM2 Increment` was the last entry, and the diagnosis recorded
/// here while it was open was WRONG in three ways worth keeping, because each
/// one cost a refuted fix:
///
/// 1. It said "a `$2001` enable on dot 256 takes effect a dot early". Measured
///    per dot, the four writes the ROM names (242, 256, 325, 340) all take
///    effect during dot N-1 and are therefore in force from the start of dot
///    N — exactly where the ROM says. The core was never early.
/// 2. It blamed the enable. The failing sub-test was **4**, the false-positive
///    guard, whose write is a DISABLE on dot 340: dot 339's OAM2 reset must
///    still fire and did not. The two are the same edge in opposite
///    directions — a conjunction's disable edge fires at `min(r, d)`.
/// 3. The reported code could not distinguish them. `TEST_FrozenOAM2Inc` has
///    no `INC <ErrorCode` between tests 3 and 4, so both report `$0E`. Test 3
///    passes. Reading `[error 3]` as "test 3" sends you to the wrong write.
const KNOWN_FAILING: &[&str] = &[];

#[test]
#[allow(clippy::too_many_lines)]
fn accuracycoin_pass_rate_meets_floor() {
    // v2.0 Phase 2 (`mc-r1-dmc-reenable-phase`): swept byte-timer realignment
    // applied at the `$4015` re-enable exclusion boundary. Default 0 = the bare
    // `CannotRunDMCDMARightNow` exclusion port.
    if let Ok(s) = std::env::var("RUSTYNES_REENABLE_BUMP")
        && let Ok(n) = s.trim().parse::<i32>()
    {
        rustynes_core::rustynes_apu::REENABLE_BUMP.store(n, std::sync::atomic::Ordering::Relaxed);
        println!("[reenable-phase] REENABLE_BUMP set to {n}");
    }

    // v2.0.3 (ADR 0030) octal-latch calibration tracer — opt-in via env var,
    // only under the diagnostic `ppu-octal-trace` feature (the ring storage
    // exists only then; the shipped/no_std build gets a no-op stub). Captures the
    // corruption-relevant events so the run can be cross-diffed against the
    // TriCNES per-dot bus sequence. The 2-cycle-ALE fetch model it observes is the
    // shipped default; this only gates whether the ring is captured.
    #[cfg(feature = "ppu-octal-trace")]
    let octal_trace_on = std::env::var("RUSTYNES_OCTAL_TRACE").is_ok();
    #[cfg(feature = "ppu-octal-trace")]
    if octal_trace_on {
        use rustynes_core::rustynes_ppu::octal_trace as ot;
        // Reset the ring index so a fresh run's trace never inherits stale slots
        // from an earlier pass in the same process (cross-diff reproducibility).
        ot::IDX.store(0, std::sync::atomic::Ordering::Relaxed);
        ot::ENABLE.store(1, std::sync::atomic::Ordering::Relaxed);
    }

    let (fb_result, ram): (BatteryResult, Vec<u8>) =
        accuracy_coin::run_battery_capturing_ram(72_000);

    #[cfg(feature = "ppu-octal-trace")]
    if octal_trace_on {
        use rustynes_core::rustynes_ppu::octal_trace as ot;
        let n = (ot::IDX.load(std::sync::atomic::Ordering::Relaxed) as usize).min(ot::LOG.len());
        println!("OCTAL_TRACE: {n} events");
        for slot in ot::LOG.iter().take(n) {
            let p = slot.load(std::sync::atomic::Ordering::Relaxed);
            let kind = (p >> 58) & 0x3F;
            let frame = (p >> 44) & 0x3FFF;
            let sl = ((p >> 32) & 0x0FFF) as u16;
            let dot = ((p >> 20) & 0xFFF) as u16;
            let val = (p & 0xF_FFFF) as u32;
            let kname = match kind {
                1 => "W2006",
                2 => "R2007",
                3 => "HYBRID",
                4 => "STALE",
                5 => "SMLAND",
                _ => "?",
            };
            println!("OT frame={frame} sl={sl} dot={dot} {kname} val=0x{val:04X}");
        }
        // Scope the tracer strictly to this opt-in run: turn it back off so any
        // later test in the same process pays no tracing overhead and can't
        // saturate/overwrite the ring.
        ot::ENABLE.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    // Headline framebuffer counts (legacy — for back-compat / cross-check).
    let fb_pct = fb_result.pass_rate();
    println!(
        "AccuracyCoin (framebuffer): pass={} fail={} partial={} not_run={} other={} frames={}",
        fb_result.pass,
        fb_result.fail,
        fb_result.partial,
        fb_result.not_run,
        fb_result.other,
        fb_result.frames,
    );
    println!(
        "AccuracyCoin (framebuffer): pass rate = {:.2}% over {} assigned cells",
        fb_pct * 100.0,
        fb_result.assigned()
    );

    // RAM-direct decoded counts (authoritative).
    let statuses =
        accuracy_coin_catalog::decode_results(&ram).expect("CPU RAM is 2 KiB; decoder needs 2 KiB");
    let summary = accuracy_coin_catalog::summarise(&statuses);
    let ram_pct = summary.pass_rate();
    println!(
        "AccuracyCoin (RAM): total={} pass={} pass_with_code={} fail={} skipped={} not_run={} unknown={}",
        summary.total,
        summary.pass,
        summary.pass_with_code,
        summary.fail,
        summary.skipped,
        summary.not_run,
        summary.unknown,
    );
    println!(
        "AccuracyCoin (RAM): pass rate = {:.2}% over {} assigned tests",
        ram_pct * 100.0,
        summary.assigned()
    );

    // Per-suite breakdown — counts pass / fail / not-run per upstream suite.
    {
        let catalog = accuracy_coin_catalog::catalog();
        let mut by_suite: std::collections::BTreeMap<&str, (u32, u32, u32, u32)> =
            std::collections::BTreeMap::new();
        for (entry, status) in catalog.iter().zip(statuses.iter()) {
            let counts = by_suite.entry(entry.suite.as_str()).or_default();
            match status {
                accuracy_coin_catalog::TestStatus::Pass
                | accuracy_coin_catalog::TestStatus::PassWithCode(_) => counts.0 += 1,
                accuracy_coin_catalog::TestStatus::Fail(_)
                | accuracy_coin_catalog::TestStatus::Unknown(_) => counts.1 += 1,
                accuracy_coin_catalog::TestStatus::NotRun => counts.2 += 1,
                accuracy_coin_catalog::TestStatus::Skipped => counts.3 += 1,
            }
        }
        println!("AccuracyCoin (RAM) per-suite breakdown (pass / fail / not_run / skipped):");
        for (suite, (p, f, n, s)) in &by_suite {
            println!("  {suite:32} | {p:3} pass | {f:3} fail | {n:3} not_run | {s:3} skipped");
        }
    }

    // Per-failing-test list — printed regardless of pass/fail so trends
    // are visible in CI logs over time.
    let failing = accuracy_coin_catalog::failing_tests(&statuses);
    if failing.is_empty() {
        println!("AccuracyCoin (RAM): no failing tests");
    } else {
        println!("AccuracyCoin (RAM): {} failing tests:", failing.len());
        for f in &failing {
            println!("  - {f}");
        }
    }

    // Cascade A diagnostic — run a second short battery just to capture
    // the moment the Sprite 0 Hit test result byte transitions, so we
    // can confirm whether the test ROM's "BG bit already set" assumption
    // is honored on our emulator AT THE MOMENT the test runs (not after
    // the full battery completes and PPUMASK_COPY has been touched by
    // every subsequent test). It asserts nothing and boots a console of its own, so
    // it runs on request only (v3.8.4): RUSTYNES_CASCADE_A=1, with --nocapture.
    if std::env::var_os("RUSTYNES_CASCADE_A").is_some() {
        let entry = accuracy_coin::capture_sprite_zero_hit_test_entry_state(72_000);
        match entry {
            Some(p) => {
                println!(
                    "AccuracyCoin Cascade A: at frame {f}, when result byte at $0457 \
                     transitioned from 0, prior PPU state:",
                    f = p.frame,
                );
                println!(
                    "  PPUMASK_COPY ($00F1)=0x{:02X}, PPUCTRL=0x{:02X}, PPUMASK=(via PPU)=?, \
                     PPUSTATUS=0x{:02X} (bit 6 sprite-zero hit = {}), \
                     OAMADDR=0x{:02X}, v=0x{:04X}",
                    p.prior_ppumask_copy,
                    p.prior_ppu_ctrl,
                    p.prior_status,
                    (p.prior_status >> 6) & 1,
                    p.prior_ppu_oam_addr,
                    p.prior_ppu_v,
                );
                if (p.prior_ppumask_copy & 0x08) == 0 {
                    println!("  Sub-hypothesis B: PPUMASK_COPY missing BG bit — no hit possible.");
                }
                if (p.prior_ppu_ctrl & 0x08) != 0 {
                    println!(
                        "  Sub-hypothesis: PPUCTRL bit 3 (sprite pattern table = $1000) is SET \
                         — sprite reads tile $FC from pattern table 1 (NOT fully opaque on rows 1-5)."
                    );
                }
                if (p.prior_ppu_ctrl & 0x10) != 0 {
                    println!(
                        "  Sub-hypothesis: PPUCTRL bit 4 (BG pattern table = $1000) is SET \
                         — BG reads tile $FC from pattern table 1 (mostly opaque but different)."
                    );
                }
                if p.prior_ppu_oam_addr != 0 {
                    println!(
                        "  Sub-hypothesis: OAMADDR != 0 at test time — OAM DMA placed sprite 0 \
                         at OAM offset {:#04X}, sprite-eval reads OAM[0] which has wrong data.",
                        p.prior_ppu_oam_addr,
                    );
                }
            }
            None => println!(
                "AccuracyCoin Cascade A: result byte never transitioned within frame budget"
            ),
        }
    }

    // Cascade A diagnostic — read-only probe to guide v1.0.0-gate
    // investigation per `docs/audit/accuracycoin-readme-analysis-2026-05-17.md`.
    // Dump the final RAM state for the test ROM's PPUMASK shadow
    // (`PPUMASK_COPY = $00F1`) plus the first sprite OAM bytes
    // (`$0200..=$0203`), plus the per-test result bytes for the full
    // Sprite Evaluation suite. The hypothesis under test (audit
    // hypothesis b) is that the ROM relies on prior `STA $2001` to
    // leave the BG bit (`$08`) set in `PPUMASK_COPY` before
    // `EnableRendering_S` ORs in only the sprite bit (`$10`); if our
    // emulator's PPUMASK_COPY doesn't have `$08` set at the moment
    // `TEST_Sprite0Hit_Behavior` runs, no sprite-zero hit can fire
    // and all 16 cascade-A tests inherit the failure.
    {
        let ppumask_copy = ram[0x00F1];
        let oam_first = &ram[0x0200..=0x0203];
        let result_bytes: Vec<(u16, u8)> = [
            (0x0459u16, "Sprite overflow behavior"),
            (0x0457u16, "Sprite 0 Hit behavior"),
            (0x048Du16, "$2002 flag timing"),
            (0x0489u16, "Suddenly Resize Sprite"),
            (0x0458u16, "Arbitrary Sprite zero"),
            (0x045Au16, "Misaligned OAM behavior"),
            (0x045Bu16, "Address $2004 behavior"),
            (0x047Bu16, "OAM Corruption"),
            (0x0480u16, "INC $4014"),
        ]
        .iter()
        .map(|(addr, _)| (*addr, ram[*addr as usize]))
        .collect();
        println!("AccuracyCoin Cascade A diagnostic (read-only):");
        println!(
            "  PPUMASK_COPY ($00F1) final value: 0x{ppumask_copy:02X}  (bit $08=BG, bit $10=spr)"
        );
        println!(
            "  OAM page first sprite ($0200-$0203): Y={:#04X} CHR={:#04X} ATT={:#04X} X={:#04X}",
            oam_first[0], oam_first[1], oam_first[2], oam_first[3]
        );
        for ((addr, val), (_, label)) in result_bytes.iter().zip([
            (0u16, "Sprite overflow behavior"),
            (0u16, "Sprite 0 Hit behavior"),
            (0u16, "$2002 flag timing"),
            (0u16, "Suddenly Resize Sprite"),
            (0u16, "Arbitrary Sprite zero"),
            (0u16, "Misaligned OAM behavior"),
            (0u16, "Address $2004 behavior"),
            (0u16, "OAM Corruption"),
            (0u16, "INC $4014"),
        ]) {
            let kind = match val & 0x03 {
                0 if *val == 0 => "not-run",
                0 if *val == 0xFF => "skipped",
                1 => "PASS",
                2 => "FAIL",
                _ => "other",
            };
            let err = u32::from(val >> 2);
            println!("  {addr:#06X} = 0x{val:02X}  {kind} (code {err})  // {label}");
        }
    }

    // Cross-check the two measurements. Divergence > 1 cell means the
    // framebuffer decoder is drifting from reality (likely the known
    // stride bug); log but don't fail the test on it.
    let fb_assigned = i64::from(fb_result.assigned());
    let ram_assigned = i64::from(summary.assigned());
    let diff = (fb_assigned - ram_assigned).abs();
    if diff > 1 {
        println!(
            "AccuracyCoin: framebuffer/RAM disagree by {diff} cells ({fb_assigned} vs {ram_assigned}) — \
             framebuffer decoder may have a grid-stride bug; RAM is authoritative",
        );
    }

    // Authoritative gate: RAM-direct pass rate must meet the floor.
    assert!(
        summary.assigned() > 0,
        "AccuracyCoin RAM decoder found 0 assigned tests; battery may have never started",
    );
    assert!(
        ram_pct >= MIN_PASS_RATE,
        "AccuracyCoin RAM pass rate {:.2}% below {:.2}% floor ({} pass + {} pass_with_code of {} assigned)",
        ram_pct * 100.0,
        MIN_PASS_RATE * 100.0,
        summary.pass,
        summary.pass_with_code,
        summary.assigned(),
    );

    // Regression guard: beyond the coarse honesty floor above, pin the EXACT
    // set of failing tests rather than a count or a bare "none failing".
    //
    // The 60% floor is far too coarse to catch a single-test regression — e.g.
    // neutralizing `COPY_V_DELAY` drops exactly the Hybrid Addresses test,
    // which still clears 60% silently (verified during the v2.3.0
    // investigation). The two hybrid-address tests (now under `Advanced
    // Background Evaluation` after the 2026-09 upstream re-page) remain the
    // usual canaries for a `COPY_V_DELAY` / octal-latch regression (ADR 0030).
    //
    // Comparing the SET, not the count, is what makes this fail both ways: a
    // regression adds a name, a fix removes one, and a swap — one test fixed
    // while another breaks — leaves the count identical and is caught anyway.
    let failing_set: std::collections::BTreeSet<&str> =
        failing.iter().map(String::as_str).collect();
    let known_set: std::collections::BTreeSet<&str> = KNOWN_FAILING.iter().copied().collect();

    let unexpected: Vec<&&str> = failing_set.difference(&known_set).collect();
    let fixed: Vec<&&str> = known_set.difference(&failing_set).collect();

    assert!(
        unexpected.is_empty(),
        "AccuracyCoin regressed: {len} test(s) failing that are not in KNOWN_FAILING: \
         {unexpected:?}. The hybrid-address tests under `Advanced Background Evaluation` \
         are the usual canaries for a COPY_V_DELAY / octal-latch regression — see ADR 0030. \
         If this is an intentional, reviewed accuracy change, update this guard in the \
         same commit.",
        len = unexpected.len(),
    );

    assert!(
        fixed.is_empty(),
        "AccuracyCoin IMPROVED: {fixed:?} in KNOWN_FAILING no longer fail. This is good news \
         and it is still a failure, because a stale allowance hides exactly the coverage it \
         was written to tolerate. Remove them from KNOWN_FAILING, raise EXPECTED_PASS_COUNT, \
         and update docs/STATUS.md in the same commit.",
    );

    // ...and pin the POSITIVE count too. `failing.is_empty()` alone only proves
    // nothing reported Fail/Unknown — a battery that silently ran fewer tests
    // (an early bail, a skipped suite, a decoder that stopped assigning cells)
    // produces an empty failing list and would slip through, which is exactly the
    // "absent looks like success" shape this guard exists to prevent. Assert the
    // exact expected number of passes so under-execution fails as loudly as
    // regression.
    let passed = summary.pass + summary.pass_with_code;
    assert_eq!(
        passed,
        EXPECTED_PASS_COUNT,
        "AccuracyCoin passed {passed} tests, expected exactly {EXPECTED_PASS_COUNT} \
         ({} pass + {} pass_with_code of {} assigned). A LOWER count with an empty failing \
         list means the battery under-executed rather than regressed; a HIGHER count means \
         the upstream ROM grew and this guard plus docs/STATUS.md must be re-blessed together.",
        summary.pass,
        summary.pass_with_code,
        summary.assigned(),
    );
}

/// v3.7.4 (AO-8): the whole battery under the RP2A03H die revision.
///
/// `Cpu2A03Revision::Rp2A03H` models one thing the default RP2A03G does not:
/// the extra "unexpected" read when a DMC DMA halts the CPU twice (ADR 0033;
/// `rustynes-core` `lib.rs`). `AccuracyCoin` `a4807f1` gained a revision
/// dependence of its own upstream, a 3-APU-cycle load-DMA delay, which is a
/// different axis, so the expectation recorded in ADR 0033 is that forcing H
/// moves no verdict. This test measures that rather than assuming it.
///
/// It runs the battery twice through the same driver, once on the default
/// revision and once forced to H, and compares every scored result byte (a
/// verdict AND its error code), so a divergence that kept the pass count
/// would still show. A divergence is recorded in ADR 0033, not tuned away:
/// the expected answer under H is whatever the hardware does, which no public
/// test pins for this axis.
#[test]
fn accuracycoin_rp2a03h_matches_the_default_revision() {
    use rustynes_core::Cpu2A03Revision;

    let rom = accuracy_coin::rom_path();
    let default = accuracy_coin::run_battery_rom(&rom, 72_000);
    let forced_h =
        accuracy_coin::run_battery_rom_with_revision(&rom, 72_000, Cpu2A03Revision::Rp2A03H);

    let g = accuracy_coin_catalog::decode_results(&default.ram).expect("2 KiB work RAM");
    let h = accuracy_coin_catalog::decode_results(&forced_h.ram).expect("2 KiB work RAM");
    let summary_h = accuracy_coin_catalog::summarise(&h);
    let failing_h = accuracy_coin_catalog::failing_tests(&h);
    println!(
        "AccuracyCoin under RP2A03H: pass={} pass_with_code={} fail={} not_run={} unknown={}",
        summary_h.pass,
        summary_h.pass_with_code,
        summary_h.fail,
        summary_h.not_run,
        summary_h.unknown,
    );

    let catalog = accuracy_coin_catalog::catalog();
    assert_eq!(
        g.len(),
        catalog.len(),
        "one decoded status per catalog entry"
    );
    assert_eq!(
        h.len(),
        catalog.len(),
        "one decoded status per catalog entry"
    );
    let diverging: Vec<String> = catalog
        .iter()
        .zip(g.iter().zip(h.iter()))
        // The RAW result bytes as well as the decoded statuses (v3.7.4 audit
        // of #705's final Antigravity round): the doc comment promises every
        // scored byte, and two bytes that decode to the same status would
        // otherwise hide a divergence.
        .filter(|(entry, (a, b))| {
            let at = usize::from(entry.result_addr);
            a != b || default.ram[at] != forced_h.ram[at]
        })
        .map(|(entry, (a, b))| {
            let at = usize::from(entry.result_addr);
            format!(
                "{} :: {} (${:04X}): default {a:?} (${:02X}), RP2A03H {b:?} (${:02X})",
                entry.suite, entry.name, entry.result_addr, default.ram[at], forced_h.ram[at]
            )
        })
        .collect();
    for d in &diverging {
        println!("  divergence: {d}");
    }

    assert!(
        diverging.is_empty(),
        "AccuracyCoin result bytes differ between the default revision and RP2A03H \
         ({} entries): record each in ADR 0033 rather than tuning it away:\n  {}",
        diverging.len(),
        diverging.join("\n  ")
    );
    assert!(failing_h.is_empty(), "failing under RP2A03H: {failing_h:?}");
    assert_eq!(
        summary_h.pass + summary_h.pass_with_code,
        EXPECTED_PASS_COUNT,
        "AccuracyCoin under RP2A03H passed {} tests, expected {EXPECTED_PASS_COUNT}",
        summary_h.pass + summary_h.pass_with_code,
    );
}

/// v3.8.0 (ACC-10): the battery sees the unexpected reload DMA.
///
/// `Implicit DMA Abort` accepts two answers and says which it got: code 2 is
/// its "pre-1990 CPU", code 1 the later chip. The default core gives the first.
/// With [`Nes::set_dmc_unexpected_reload`](rustynes_core::Nes::set_dmc_unexpected_reload)
/// on it must give the second, which makes this a check of the option against
/// a published test ROM and not only against the wiki's timelines. No other
/// result byte may move.
#[test]
fn accuracycoin_reports_a_later_2a03_with_the_unexpected_reload() {
    use accuracy_coin_catalog::TestStatus;

    let rom = accuracy_coin::rom_path();
    let early = accuracy_coin::run_battery_rom(&rom, 72_000);
    let late = accuracy_coin::run_battery_rom_configured(&rom, 72_000, |nes| {
        nes.set_dmc_unexpected_reload(true);
    });
    let before = accuracy_coin_catalog::decode_results(&early.ram).expect("2 KiB work RAM");
    let after = accuracy_coin_catalog::decode_results(&late.ram).expect("2 KiB work RAM");
    let moved: Vec<(String, TestStatus, TestStatus)> = accuracy_coin_catalog::catalog()
        .iter()
        .zip(before.iter().zip(&after))
        .filter(|(entry, (a, b))| {
            let at = usize::from(entry.result_addr);
            a != b || early.ram[at] != late.ram[at]
        })
        .map(|(entry, (a, b))| (entry.name.clone(), *a, *b))
        .collect();
    assert_eq!(
        moved,
        [(
            "Implicit DMA Abort".to_string(),
            TestStatus::PassWithCode(2),
            TestStatus::PassWithCode(1),
        )]
    );
}
