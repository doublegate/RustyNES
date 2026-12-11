//! Tengen RAMBO-1 (iNES mapper 64) hardware test suite.
//!
//! Source ROMs: `tests/roms/rambo1/g1_power_on.nes` .. `g6_raster.nes`, by
//! Chris Teague, MIT, from `teaguecl/nes_tengen_rambo1_research` (`rom/build/`
//! at `19f06123`; see `tests/roms/rambo1/README.md`). Every one of the 65
//! tests passes on a real RAMBO-1 in an NTSC console, so the suite is a
//! hardware oracle, not another emulator's opinion.
//!
//! ## Result protocol
//!
//! Each ROM leaves its verdict in CPU RAM (upstream `rom/README.txt`, "Output
//! of the tests"):
//!
//! | Address | Meaning |
//! |---|---|
//! | `$0300` | `$80` while running, `$00` all passed, else the first failure code |
//! | `$0301-$0303` | signature `DE B0 61` |
//! | `$0304..` | the zero-terminated ASCII report, `$0A` between lines |
//!
//! The report carries one line per test, `NN NAME ... PASS|FAIL|SKIP`, with
//! a `CODE cc GOT gg EXP ee AT aa` detail line under a failure and `INFO`
//! lines after discovery tests. This harness decodes every per-test line, so
//! a regression names the exact test (and its failure code) rather than only
//! the ROM's first failure code.
//!
//! ## Shape
//!
//! One `#[test]` per ROM asserts that every one of its tests passes.
//! [`rambo1_suite_decodes_65_tests`] pins the inventory (6 + 14 + 7 + 15 +
//! 12 + 11 = 65), so a ROM that stopped early or a parser that lost lines
//! cannot pass by reporting fewer tests. A test that cannot reach a pass
//! would be listed in an `#[ignore]`d expected-fail test with a reason and a
//! `docs/accuracy-ledger.md` row; there are none.
//!
//! `g1_power_on` checks the chip's power-on state, which here is the
//! state a freshly constructed `Nes` carries (the mapper is built at load).
//!
//! ## Diagnostic dump
//!
//! ```text
//! cargo test -p rustynes-test-harness --features test-roms --test rambo1 \
//!     -- --nocapture
//! ```
//!
//! prints every decoded report.

#![cfg(feature = "test-roms")]

mod common;

use common::rom_path;
use rustynes_core::Nes;

/// Status byte: `$80` while running, `$00` on a full pass.
const STATUS: u16 = 0x0300;
/// Signature, valid once the ROM has started.
const SIGNATURE: [u8; 3] = [0xDE, 0xB0, 0x61];
/// Start of the zero-terminated report text.
const REPORT: u16 = 0x0304;
/// Upper bound on the report length (the RAM between `$0304` and `$07FF`).
const REPORT_MAX: u16 = 0x0800 - REPORT;

/// One decoded per-test line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TestLine {
    /// The test number as printed (hexadecimal on screen).
    number: u8,
    /// The test name as printed.
    name: String,
    /// `PASS`, `FAIL` or `SKIP`.
    verdict: String,
    /// The `CODE .. GOT .. EXP .. AT ..` line under a failure, if any.
    detail: Option<String>,
}

/// A ROM's decoded report.
#[derive(Debug)]
struct Report {
    status: u8,
    text: String,
    tests: Vec<TestLine>,
    /// The discovery `INFO` lines, in report order.
    info: Vec<String>,
}

/// Run `rom` until its status leaves `$80` (or `max_frames` pass) and decode
/// the report.
fn run(rom: &str, max_frames: u64) -> Report {
    let path = rom_path(&format!("rambo1/{rom}"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let mut nes = Nes::from_rom(&bytes).unwrap_or_else(|e| panic!("parse {rom}: {e}"));
    let mut started = false;
    for _ in 0..max_frames {
        nes.run_frame();
        let sig = [nes.peek(0x0301), nes.peek(0x0302), nes.peek(0x0303)];
        if sig == SIGNATURE {
            started = true;
            if nes.peek(STATUS) != 0x80 {
                break;
            }
        }
    }
    assert!(started, "{rom}: signature DE B0 61 never appeared");
    let status = nes.peek(STATUS);
    assert_ne!(
        status, 0x80,
        "{rom}: still running after {max_frames} frames"
    );
    let mut raw = Vec::new();
    let mut terminated = false;
    for off in 0..REPORT_MAX {
        let b = nes.peek(REPORT + off);
        if b == 0 {
            terminated = true;
            break;
        }
        raw.push(b);
    }
    assert!(terminated, "{rom}: report at $0304 has no NUL terminator");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let tests = decode(&text);
    let info = text
        .split('\n')
        .map(str::trim)
        .filter(|l| l.starts_with("INFO"))
        .map(str::to_string)
        .collect();
    Report {
        status,
        text,
        tests,
        info,
    }
}

/// Decode the per-test lines of a report.
///
/// A test line starts with two hexadecimal digits and a space and ends with
/// `PASS`, `FAIL` or `SKIP`; a failure's detail is the next line when it
/// starts with `CODE`.
fn decode(text: &str) -> Vec<TestLine> {
    let lines: Vec<&str> = text.split('\n').map(str::trim).collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some((num, rest)) = line.split_once(' ') else {
            continue;
        };
        if num.len() != 2 || !num.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(number) = u8::from_str_radix(num, 16) else {
            continue;
        };
        // The verdict is the last space-separated token, so a name that
        // happened to end in PASS/FAIL/SKIP letters cannot match.
        let Some((name, verdict)) = rest.rsplit_once(' ') else {
            continue;
        };
        if !matches!(verdict, "PASS" | "FAIL" | "SKIP") {
            continue;
        }
        let name = name.trim().to_string();
        let detail = lines
            .get(i + 1)
            .filter(|l| l.starts_with("CODE"))
            .map(|l| (*l).to_string());
        out.push(TestLine {
            number,
            name,
            verdict: verdict.to_string(),
            detail,
        });
    }
    out
}

/// One ROM of the suite and what it must report.
struct Rom {
    file: &'static str,
    /// The number of tests it reports; they are numbered `01..=tests`.
    tests: u8,
    /// A frame budget (G6 runs a 4-second demo first and needs about 380
    /// frames; the others a few).
    frames: u64,
    /// The discovery `INFO` lines, in report order, pinned. Every value is
    /// the console's (upstream `rom/README.txt`) except `g3_bus` test 7's
    /// open bus, which depends on the cartridge's data-line pull-ups ("FF FF
    /// FF" on the development cart; a cart without them reads the high
    /// address byte, as this emulator does) and is never a failure.
    info: &'static [&'static str],
}

/// The six ROMs.
const SUITE: [Rom; 6] = [
    Rom {
        file: "g1_power_on.nes",
        tests: 6,
        frames: 120,
        info: &[],
    },
    Rom {
        file: "g2_banking.nes",
        tests: 14,
        frames: 120,
        info: &[],
    },
    Rom {
        file: "g3_bus.nes",
        tests: 7,
        frames: 120,
        info: &["INFO 40 50 60"],
    },
    Rom {
        file: "g4_cpu_irq.nes",
        tests: 15,
        frames: 120,
        info: &["INFO 07 17 03"],
    },
    Rom {
        file: "g5_a12_irq.nes",
        tests: 12,
        frames: 120,
        info: &["INFO 10 FC 07"],
    },
    Rom {
        file: "g6_raster.nes",
        tests: 11,
        frames: 600,
        info: &["INFO 00 28 98", "INFO 01 00 00"],
    },
];

/// Assert that `rom` reports exactly its tests `01..=tests`, once each, all
/// passing, with status `$00` and its pinned discovery values. The verdicts
/// are checked before the `INFO` lines so a regression names its failing
/// tests first.
fn assert_all_pass(rom: &Rom) {
    let name = rom.file;
    let r = run(name, rom.frames);
    println!("== {name} (status {:#04x})\n{}", r.status, r.text);
    let ids: Vec<u8> = r.tests.iter().map(|t| t.number).collect();
    let want: Vec<u8> = (1..=rom.tests).collect();
    assert_eq!(
        ids, want,
        "{name}: test numbers decoded (each expected exactly once, in order):\n{}",
        r.text
    );
    let failed: Vec<String> = r
        .tests
        .iter()
        .filter(|t| t.verdict != "PASS")
        .map(|t| {
            format!(
                "{:02X} {} {} {}",
                t.number,
                t.name,
                t.verdict,
                t.detail.as_deref().unwrap_or("")
            )
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{name}: {} of {} tests did not pass (status {:#04x}):\n{}",
        failed.len(),
        rom.tests,
        r.status,
        failed.join("\n")
    );
    assert_eq!(
        r.status, 0x00,
        "{name}: status {:#04x} with every line PASS",
        r.status
    );
    assert_eq!(r.info, rom.info, "{name}: INFO lines:\n{}", r.text);
}

/// The inventory: 6 + 14 + 7 + 15 + 12 + 11 = 65. Each per-ROM test below
/// asserts its own test numbers against this table, so the suite cannot
/// pass by reporting fewer (or repeated) tests; this test pins the table
/// itself without running the ROMs a second time.
#[test]
fn rambo1_suite_decodes_65_tests() {
    let total: usize = SUITE.iter().map(|r| usize::from(r.tests)).sum();
    assert_eq!(total, 65);
}

#[test]
fn rambo1_g1_power_on() {
    assert_all_pass(&SUITE[0]);
}

#[test]
fn rambo1_g2_banking() {
    assert_all_pass(&SUITE[1]);
}

#[test]
fn rambo1_g3_bus() {
    assert_all_pass(&SUITE[2]);
}

#[test]
fn rambo1_g4_cpu_irq() {
    assert_all_pass(&SUITE[3]);
}

#[test]
fn rambo1_g5_a12_irq() {
    assert_all_pass(&SUITE[4]);
}

#[test]
fn rambo1_g6_raster() {
    assert_all_pass(&SUITE[5]);
}

#[test]
fn decode_reads_verdicts_and_details() {
    let text = "RAMBO-1 G5: A12-MODE IRQ\nREV 1\n\n01 FIRST EXPIRY AT L+2      PASS\n\
                03 REPEAT PERIOD L+1        FAIL\n  CODE 02 GOT 02 EXP 03 AT 01\n\
                0A CPU TO A12 MODE          SKIP\nTESTS FAILED: 01";
    let t = decode(text);
    assert_eq!(t.len(), 3);
    assert_eq!(t[0].number, 1);
    assert_eq!(t[0].name, "FIRST EXPIRY AT L+2");
    assert_eq!(t[1].verdict, "FAIL");
    assert_eq!(t[1].detail.as_deref(), Some("CODE 02 GOT 02 EXP 03 AT 01"));
    assert_eq!(t[2].number, 0x0A);
    assert_eq!(t[2].verdict, "SKIP");
}
