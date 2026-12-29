//! Test ROM runner and golden-master comparator.
//!
//! See `docs/testing-strategy.md` §Layer 2 (golden-log compare) and §Layer 3
//! (test ROM corpus) for the design.
//!
//! Houses the nestest golden-log harness, the blargg "report status at
//! `$6000`" runner, and the full `Nes`-based test harness used by the
//! integration tests under `crates/rustynes-test-harness/tests/*`.

#![warn(missing_docs)]

pub mod access_dot;
pub mod accuracy_coin;
pub mod accuracy_coin_catalog;
pub mod accuracy_coin_subtest;
pub mod baseline_id;
mod blargg;
mod nes_runner;
mod nestest;
mod outcome;

/// Shared commercial-ROM boot-coverage primitives.
///
/// The recursive `.nes` walk + the distinct-colour blank-frame health
/// heuristic, used by the `coverage_smoke` / `render_smoke` diagnostic bins
/// and the `external_coverage` integration test. Compiled only under the
/// `commercial-roms` feature.
#[cfg(feature = "commercial-roms")]
pub mod coverage;

pub use blargg::{BlarggBus, BlarggResult, run_blargg_until_complete};
pub use nes_runner::{
    CodeTestResult, CodeVerdict, CrcTestResult, NesTestResult, NoVerdict, ScreenTestResult,
    ScreenVerdict, Setup, run_nes_blargg, run_nes_blargg_with, run_nes_result_code,
    run_nes_result_code_with, run_nes_screen, run_nes_screen_crc, run_nes_screen_crc_with,
    run_nes_screen_with,
};
pub use nestest::{LogLine, NestestBus, NestestRunner, format_log_line, parse_log_line};
pub use outcome::{Outcome, SIGNATURE, stores_to_6000};

use rustynes_core::rustynes_cpu::Cpu;

/// Returns the crate version string.
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Convenience: build a fresh `Cpu` in nestest "automation" mode (PC=$C000,
/// `S=$FD`, `P=$24`, cycles already accounting for the 7-cycle reset).
#[must_use]
pub const fn cpu_for_nestest() -> Cpu {
    let mut cpu = Cpu::new();
    cpu.set_pc(0xC000);
    cpu.cycles = 7; // Nintendulator starts CYC at 7 after reset.
    cpu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_non_empty() {
        assert_ne!(version(), "");
    }
}

/// Where a probe of this crate writes when it is not told: `target/NAME` of the
/// checkout it was built from.
///
/// Not a fixed name in the shared temporary directory, which another user can take
/// first (v3.8.2), and not under the working directory, which may be one the user
/// cannot write to.
#[must_use]
pub fn default_out_dir(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(name)
}

#[cfg(test)]
mod out_dir_tests {
    #[test]
    fn a_probe_writes_into_the_checkout_from_anywhere() {
        let dir = super::default_out_dir("probe");
        assert!(
            dir.is_absolute() && dir.ends_with("target/probe"),
            "{dir:?}"
        );
        let root = dir.parent().and_then(std::path::Path::parent).unwrap();
        assert!(root.join("Cargo.lock").exists(), "{root:?}");
    }
}
