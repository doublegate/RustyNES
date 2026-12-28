//! A ROM that cannot report at `$6000` must never be judged there.
//!
//! The defect this guards against was found three times: in `pal_apu_tests`
//! (v2.1.5), in `blargg_apu_2005` (v2.6.2) and, in v3.8.3, in 41 more tests.
//! Each time a ROM that shows its verdict on screen was run through the `$6000`
//! runner, which read the 0 of untouched RAM as a pass. Two things stop a fourth
//! time, and each has its audit here: the runner refuses such a ROM by its
//! bytes, and nobody but the runner reads the protocol.

#![cfg(feature = "test-roms")]

use std::fs;
use std::path::{Path, PathBuf};

use rustynes_test_harness::{Outcome, run_blargg_until_complete, run_nes_blargg, stores_to_6000};

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every file below `dir` with extension `ext`, without the directories that
/// hold a developer's own ROMs.
fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display())) {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            if path.file_name().is_none_or(|n| n != "external") {
                files(&path, ext, out);
            }
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
}

#[test]
fn the_6000_runners_refuse_every_rom_that_never_stores_there() {
    let mut roms = Vec::new();
    files(&workspace().join("tests/roms"), "nes", &mut roms);
    let (mut refused, mut accepted) = (0, 0);
    for path in roms {
        let bytes = fs::read(&path).expect("read ROM");
        // Not every committed ROM is on a board both runners can build.
        let Ok(on_nes) = run_nes_blargg(&bytes, 0) else {
            continue;
        };
        let expected = if stores_to_6000(&bytes) {
            accepted += 1;
            Outcome::NeverStarted
        } else {
            refused += 1;
            Outcome::NotThisProtocol
        };
        assert_eq!(on_nes.outcome, expected, "{}", path.display());
        let on_cpu = run_blargg_until_complete(&bytes, 0).expect("parsed above");
        assert_eq!(on_cpu.outcome, expected, "{}", path.display());
    }
    // 158 and 203 at v3.8.3. The floors only say that the walk found the corpus
    // and that the byte check still tells the two kinds apart.
    assert!(refused >= 140, "only {refused} ROMs refused");
    assert!(accepted >= 180, "only {accepted} ROMs accepted");
}

/// Files that look at the signature bytes themselves, and why they may.
const READERS: &[&str] = &[
    // The one implementation, for the full machine and for the CPU-only bus.
    "rustynes-test-harness/src/nes_runner.rs",
    // Stops recording a trace once the ROM has finished; it asserts nothing
    // about the status.
    "rustynes-test-harness/tests/irq_trace_fixture.rs",
    // Runs four ROMs that must FAIL and requires the text of each failure, so
    // a ROM that never ran cannot satisfy it.
    "rustynes-test-harness/tests/mmc3_r1r2_phase_probe.rs",
    // This file names the bytes.
    "rustynes-test-harness/tests/status_protocol_audit.rs",
];

#[test]
fn only_the_runner_reads_the_protocol() {
    let mut sources = Vec::new();
    files(
        &workspace().join("crates/rustynes-test-harness"),
        "rs",
        &mut sources,
    );
    files(
        &workspace().join("crates/rustynes-core"),
        "rs",
        &mut sources,
    );
    assert!(sources.len() > 100, "found only {} sources", sources.len());
    let strays: Vec<_> = sources
        .iter()
        .filter(|p| {
            let text = fs::read_to_string(p).expect("read source");
            ["0x6001", "0x6002", "0x6003"]
                .iter()
                .all(|a| text.contains(a))
        })
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .filter(|p| !READERS.iter().any(|r| p.ends_with(r)))
        .collect();
    assert!(
        strays.is_empty(),
        "these files read blargg's $6000 protocol by hand; use the harness's runner, \
         which knows the difference between a pass and nothing at all: {strays:#?}"
    );
}
