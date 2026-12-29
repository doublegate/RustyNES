#![allow(missing_docs)]
//! Criterion bench — `Nes::run_frame` end-to-end cost on a real NROM ROM.
//!
//! Per Track B6 of the gap-analysis remediation plan. The number this
//! bench produces is the headline "ms/frame headless" claim in
//! `docs/performance.md` (formerly un-evidenced ≤ 2 ms/frame).
//!
//! Methodology: load `nestest.nes` (kevtris, NROM, committed; no licence stated),
//! reset, then iterate `run_frame()` N times. The bench captures the
//! whole lockstep stack: CPU per-cycle bus interleaving + PPU dot
//! scheduler + APU sample emit + mapper dispatch + framebuffer write.
//!
//! Note: nestest in normal mode (PC ← reset vector, not PC=$C000) runs
//! a small interactive menu screen waiting for input. The frame cost is
//! representative of "rendering a static screen with sprite eval and
//! BG fetch active" — close to typical real-game cost.

use std::path::PathBuf;

use criterion::{Criterion, criterion_group, criterion_main};
use rustynes_core::Nes;
use std::hint::black_box;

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

/// Frames run before the first measured one, to get past reset and the blank
/// period so every bench measures steady-state work, not initialisation.
const WARM_FRAMES: usize = 60;

/// How the console of a row is set up. Every setting is named in every row, both
/// ways, and never left to a default.
///
/// The fast dot path became the PPU's default in v2.2.3, and from then until
/// 2026-09-23 the stock benches, which set nothing, silently measured the fast path
/// too: each stock/`*_fast` pair measured the same routine (3.936 vs 3.937 ms for
/// nestest), and every "exact path" row recorded in `docs/performance.md` since v2.2.3
/// was the fast path. The per-pixel record for HD packs was the same trap a second
/// time: it is on by default, and the programs switch it off while no pack is loaded,
/// so until v3.8.3 the rows named after the shipped build timed a game with a pack.
#[derive(Clone, Copy)]
struct Mode {
    fast_dotloop: bool,
    /// The record itself exists with the `hd-pack` feature only.
    hd_record: bool,
}

impl Mode {
    /// The general dot path, a control for the fast one.
    const EXACT: Self = Self {
        fast_dotloop: false,
        hd_record: false,
    };
    /// An ordinary game, as the desktop and mobile programs run it.
    const SHIPPED: Self = Self {
        fast_dotloop: true,
        hd_record: false,
    };
    /// The same with an HD pack loaded, or the HD-Pack Builder recording.
    #[cfg(feature = "hd-pack")]
    const WITH_PACK: Self = Self {
        fast_dotloop: true,
        hd_record: true,
    };

    // `const` without the feature and not with it, so it is not made so.
    #[cfg_attr(not(feature = "hd-pack"), allow(clippy::missing_const_for_fn))]
    fn apply(self, nes: &mut Nes) {
        nes.set_fast_dotloop(self.fast_dotloop);
        #[cfg(feature = "hd-pack")]
        nes.set_hd_tile_telemetry(self.hd_record);
        // Without the feature there is no record to switch.
        #[cfg(not(feature = "hd-pack"))]
        assert!(!self.hd_record);
    }
}

/// A save state of `rom` after [`WARM_FRAMES`] frames, taken ONCE per bench.
///
/// Until 2026-09-23 each measured iteration built a fresh `Nes` and ran the 60
/// warm-up frames in `iter_batched`'s setup: ~175-240 ms of setup for a ~4 ms
/// measured frame. Criterion budgets its sampling on wall time including that
/// setup, so 100 samples could never fit the gate's 3 s target and every bench
/// printed "Unable to complete 100 samples", taking 15-24 s instead. Restoring
/// this snapshot yields the same warmed state -- save-state round-trips are
/// this project's determinism contract -- so the measured routine, one
/// `run_frame` from that state, is unchanged, while setup drops to a restore.
fn warmed_snapshot(rom: &[u8], mode: Mode) -> Vec<u8> {
    let mut nes = Nes::from_rom(rom).expect("bench ROM parses");
    mode.apply(&mut nes);
    for _ in 0..WARM_FRAMES {
        nes.run_frame();
    }
    nes.snapshot()
}

/// A fresh machine in the warmed state. The mode is a runtime setting, applied after
/// the restore, so that no restore can override it (review, #547).
fn warmed(rom: &[u8], snapshot: &[u8], mode: Mode) -> Nes {
    let mut nes = Nes::from_rom(rom).expect("bench ROM parses");
    nes.restore_quiet(snapshot)
        .expect("a snapshot this bench just took restores");
    mode.apply(&mut nes);
    nes
}

fn bench_row(c: &mut Criterion, name: &str, rom: &str, mode: Mode) {
    let bytes = std::fs::read(rom_path(rom)).expect("vendored in tests/roms/");
    let snapshot = warmed_snapshot(&bytes, mode);
    c.bench_function(name, |b| {
        b.iter_batched(
            || warmed(&bytes, &snapshot, mode),
            |mut nes| {
                let fb = nes.run_frame();
                black_box(fb.len());
            },
            criterion::BatchSize::SmallInput,
        );
    });
}

const NESTEST: &str = "nestest/nestest.nes";
/// nestest sits on a near-static menu. `flowing_palette.nes` (CC0, the ROM the TAS
/// determinism tests use) rewrites the palette all the time with rendering DISABLED (a
/// 64-colour backdrop-override demo), so the fast dot path never engages there and its
/// `_fast` row is the control for that.
const FLOWING: &str = "assorted/flowing_palette.nes";

/// The rows. Their names are the first string of each entry, which is how
/// `scripts/perf/ab_check.sh` lists them.
///
/// `nestest` renders a menu (rendering ENABLED), so the fast path engages and its
/// `_fast` row against the plain one shows what the specialised visible-scanline
/// handler buys (v2.1.8 A1; the output is byte-identical, `fast_dotloop_diff`).
fn bench_full_frame(c: &mut Criterion) {
    bench_row(c, "nes_run_frame_nestest", NESTEST, Mode::EXACT);
    bench_row(c, "nes_run_frame_flowing_palette", FLOWING, Mode::EXACT);
    bench_row(c, "nes_run_frame_nestest_fast", NESTEST, Mode::SHIPPED);
    bench_row(
        c,
        "nes_run_frame_flowing_palette_fast",
        FLOWING,
        Mode::SHIPPED,
    );
    #[cfg(feature = "hd-pack")]
    bench_row(c, "nes_run_frame_nestest_fast_hd", NESTEST, Mode::WITH_PACK);
}

criterion_group!(benches, bench_full_frame);
criterion_main!(benches);
