//! A ROM that cannot report at `$6000` must never be judged there.
//!
//! The defect this guards against was found three times: in `pal_apu_tests`
//! (v2.1.5), in `blargg_apu_2005` (v2.6.2) and, in v3.8.3, in 41 more tests.
//! Each time a ROM that shows its verdict on screen was run through the `$6000`
//! runner, which read the 0 of untouched RAM as a pass. Two things stop a fourth
//! time, and each has its audit here: the runner refuses such a ROM by its
//! bytes, and nobody but the runner and a few listed files names the address.

use std::fs;
use std::path::{Path, PathBuf};

/// Every file below `dir` with extension `ext`.
fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display())) {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            files(&path, ext, out);
        } else if path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
}

/// Directories below `tests/roms/` whose ROMs all report at `$6000`, and those
/// whose ROMs never do, each with its number of committed ROMs.
///
/// Written down by hand from how the suites judge them, not computed with the
/// byte check that this file is about.
#[cfg(feature = "test-roms")]
const REPORT_AT_6000: &[(&str, usize)] = &[
    ("blargg/apu_mixer", 4),
    ("blargg/apu_test", 8),
    ("blargg/cpu_dummy_writes", 2),
    ("blargg/cpu_interrupts_v2", 5),
    ("blargg/instr_misc", 5),
    ("blargg/instr_test_v5", 18),
    ("blargg/instr_timing", 3),
    ("blargg/mmc3_test", 6),
    ("blargg/mmc3_test_2", 6),
    ("blargg/ppu_open_bus", 1),
    ("blargg/ppu_vbl_nmi", 10),
    ("nes-test-roms/apu_reset", 6),
    ("nes-test-roms/cpu_exec_space", 2),
    ("nes-test-roms/instr_test-v3", 2),
    ("nes-test-roms/instr_test-v3/rom_singles", 15),
    ("nes-test-roms/nes_instr_test/rom_singles", 11),
    ("nes-test-roms/oam_read", 1),
    ("nes-test-roms/sprdma_and_dmc_dma", 2),
];
#[cfg(feature = "test-roms")]
const REPORT_ELSEWHERE: &[(&str, usize)] = &[
    ("blargg/branch_timing_tests", 3),
    ("blargg/cpu_dummy_reads", 1),
    ("blargg/cpu_timing_test6", 1),
    ("blargg/dmc_dma_during_read4", 5),
    ("blargg/mmc3_irq_tests", 6),
    ("blargg/sprite_hit_tests", 11),
    ("blargg/sprite_overflow_tests", 5),
    ("nes-test-roms/blargg_apu_2005.07.30", 11),
    ("nes-test-roms/blargg_nes_cpu_test5", 2),
    ("nes-test-roms/blargg_ppu_tests_2005.09.15b", 5),
    ("nes-test-roms/dmc_tests", 4),
    ("nes-test-roms/pal_apu_tests", 10),
    ("nes-test-roms/read_joy3", 4),
    ("nes-test-roms/vbl_nmi_timing", 7),
];

#[cfg(feature = "test-roms")]
#[test]
fn the_6000_runners_refuse_the_roms_that_report_elsewhere() {
    use rustynes_test_harness::{Outcome, run_blargg_until_complete, run_nes_blargg};
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lists = [
        (REPORT_AT_6000, Outcome::NeverStarted),
        (REPORT_ELSEWHERE, Outcome::NotThisProtocol),
    ];
    for (dirs, expected) in lists {
        for (dir, count) in dirs {
            let path = workspace.join("tests/roms").join(dir);
            let roms: Vec<PathBuf> = fs::read_dir(&path)
                .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
                .map(|e| e.expect("directory entry").path())
                .filter(|p| p.extension().is_some_and(|e| e == "nes"))
                .collect();
            assert_eq!(roms.len(), *count, "{dir}");
            for rom in roms {
                let name = rom.display();
                let bytes = fs::read(&rom).expect("read ROM");
                // No budget: this is about what is refused, not about results.
                let nes = run_nes_blargg(&bytes, 0).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(nes.outcome, expected, "{name}");
                let cpu =
                    run_blargg_until_complete(&bytes, 0).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(cpu.outcome, expected, "{name}");
            }
        }
    }
}

/// Files of this crate that name `$6000` to `$6003`, and why they may.
const NAMES_6000: &[&str] = &[
    // The runners: the full machine, the CPU-only bus and the byte check.
    "src/nes_runner.rs",
    "src/outcome.rs",
    "src/blargg.rs",
    // Prints a ROM's second pass after a reset; judges nothing.
    "src/bin/reset_trace.rs",
    // Stops recording a trace once the ROM has finished; asserts nothing about
    // the status.
    "tests/irq_trace_fixture.rs",
    // Cartridge RAM, disk images and mapper registers: no status byte.
    "tests/battery_save.rs",
    "tests/data_recorder.rs",
    "tests/fds_bios_save.rs",
    "tests/fds_takuikaninja.rs",
    "tests/mmc5_audio_clock.rs",
    "tests/mmc5_scanline_irq.rs",
    "tests/roster_boards.rs",
    "tests/vs_dualsystem_synth.rs",
    // This list.
    "tests/status_protocol_audit.rs",
];

/// Whether `source` holds one of the numbers `$6000` to `$6003`, as Rust writes them:
/// either case, with `_` anywhere, and not as the start of a longer number.
fn names_the_status(source: &str) -> bool {
    let text = source.replace('_', "").to_ascii_lowercase();
    text.match_indices("0x600").any(|(at, _)| {
        let mut rest = text[at + 5..].chars();
        rest.next().is_some_and(|c| ('0'..='3').contains(&c))
            && !rest.next().is_some_and(|c| c.is_ascii_hexdigit())
    })
}

#[test]
fn the_address_is_found_in_every_spelling_and_nowhere_else() {
    for yes in ["0x6000", "0X6001", "0x60_02u16", "0x6003)", "0x6000_usize"] {
        assert!(names_the_status(yes), "{yes}");
    }
    for no in ["0x60000", "0x6004", "0x600", "0x6000F", "6000"] {
        assert!(!names_the_status(no), "{no}");
    }
}

/// A test that reads `$6000` by itself can take the 0 of untouched RAM for a
/// pass. So a new file that names the address has to be entered above by hand,
/// whether it looks at the signature or not.
#[test]
fn only_known_files_name_the_status_address() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    files(&root.join("src"), "rs", &mut sources);
    files(&root.join("tests"), "rs", &mut sources);
    assert!(sources.len() > 100, "found only {} sources", sources.len());
    let mut found: Vec<String> = sources
        .iter()
        .filter(|p| names_the_status(&fs::read_to_string(p).expect("read source")))
        .map(|p| {
            let below = p.strip_prefix(root).expect("below the crate");
            below.to_string_lossy().replace('\\', "/")
        })
        .collect();
    found.sort_unstable();
    let mut known: Vec<&str> = NAMES_6000.to_vec();
    known.sort_unstable();
    assert_eq!(
        found, known,
        "left: the files that name $6000-$6003; right: the list in this file. A test that \
         judges a ROM must use the harness's runner, which knows a pass from nothing at all"
    );
}
