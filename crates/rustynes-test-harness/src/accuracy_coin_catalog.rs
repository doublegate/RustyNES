//! AccuracyCoin test-name catalog + RAM-direct result decoder.
//!
//! Vendored from upstream `100thCoin/AccuracyCoin` (MIT licensed). The
//! list mirrors `AccuracyCoin.asm`'s 22 `Suite_*` pages: each page
//! contributes a header string + a sequence of `table "name", $FF,
//! result_addr, run_addr` macro entries (and, since upstream `f5f41dc2`, the
//! byte-saving `tblf1` / `tblf2` variants of it). Total: 152 entries across
//! 22 suites at upstream `a4807f1` (v3.7.3; byte-identical catalog to
//! `66e87112`, v3.6.2; 151 at `f5f41dc2`).
//!
//! ## Source of truth
//!
//! The authoritative list lives next to the ROM at
//! `tests/roms/AccuracyCoin/SOURCE_CATALOG.tsv` as a 152-line
//! `(suite<TAB>name<TAB>result_addr)` file extracted from upstream
//! `AccuracyCoin.asm` by `scripts/accuracycoin-build/extract_catalog.py`
//! (walk each `Suite_*` block's row macros, resolving `result_symbol` to its
//! `result_X = $ADDR` definition).
//! This module embeds that file via `include_str!` and parses it
//! lazily so the in-code catalog cannot drift from the on-disk source.
//!
//! ## Result encoding (per `AccuracyCoin.asm` `TEST_Fail` / `TEST_Pass`
//! convention)
//!
//! Each test stores a single result byte at its `result_addr`:
//!
//! | Byte         | Meaning                                            |
//! |--------------|----------------------------------------------------|
//! | `$00`        | not run (the ROM's `result_Unimplemented` default) |
//! | `$01`        | PASS (clean — no overlay)                          |
//! | `(N<<2)\|$01` | PASS with code N (light-blue sprite overlay)      |
//! | `(N<<2)\|$02` | FAIL with error code N                            |
//! | `$FF`        | skipped (the ROM's "$C9 unique square" tile)       |
//!
//! The display routine at `AREROM_PageColumnLoop2` does:
//! `AND #$01 BEQ AREROM_PrintFail ... LDA result; AND #$FE BEQ ...` —
//! so the "pass with code" branch is `bit-0 set AND bits 7..2 non-zero`.
//! Five "Power On State" tests share `$03FF` (the ROM's `result_DrawTest`
//! sentinel) because the upstream display routine excludes them from
//! the result table (page 3 is print-only); they always read as `$00`
//! "not run" via this decoder.
//!
//! ## Source
//!
//! `https://github.com/100thCoin/AccuracyCoin` — MIT licensed.

#![cfg(feature = "test-roms")]
#![allow(dead_code, clippy::doc_markdown)]

use std::sync::OnceLock;

/// One entry in the AccuracyCoin test catalog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogEntry {
    /// Page (suite) the test belongs to. Matches the `Suite_*` header
    /// string in `AccuracyCoin.asm`.
    pub suite: String,
    /// Test name as displayed in the page menu.
    pub name: String,
    /// CPU-RAM byte address where this test writes its result. All
    /// addresses fall within CPU RAM (`$0000-$07FF`). The five
    /// "Power On State" tests share `$03FF` (the ROM excludes them
    /// from the result table).
    pub result_addr: u16,
}

/// The address upstream uses to mean **"omit this test from the result table"**.
///
/// Not a guess and not an inference from the data: `AccuracyCoin.asm` defines it
/// with the reason attached —
///
/// ```text
/// result_DrawTest = $03FF   ; page 3 omits the test from the all-test-result-table.
/// ```
///
/// — and `AutomaticallyRunEveryTestInROM` acts on it, testing the result
/// pointer's high byte against `3` and branching past the test when it matches.
/// Five catalog rows (the whole `Power On State` suite: `PPU Reset Flag`,
/// `CPU RAM`, `CPU Registers`, `PPU RAM`, `Palette RAM`) point here, so the
/// catalog's 152 rows carry **147 scored results and one shared scratch byte**
/// (151 and 146 at the v3.1.0 re-sync to upstream `f5f41dc2`, 149 and 144
/// before it).
///
/// ## Why this constant had to exist
///
/// The sharing was documented on [`CatalogEntry::result_addr`] and acted on
/// nowhere, so every consumer counted the five as results. That made the
/// headline **depend on when the run was sampled**, which was measured at
/// v2.6.22: the same ROM reports `pass_with_code=16` at 4500 frames and
/// `not_run=5` at 6600, because `$03FF` is live scratch that the results-page
/// renderer writes and later abandons. One of those windows makes the vector
/// read as 149 of 149 and the other as 144 of 144 — from one ROM, with nothing
/// wrong in between.
///
/// Excluding the sentinel made the count **144 in both windows** (146 from
/// v3.1.0, 147 since v3.6.2). It changes no
/// verdict about any real test, and it removes five rows from every "entry for
/// entry" claim that were never entries.
pub const RESULT_DRAW_TEST: u16 = 0x03FF;

impl CatalogEntry {
    /// Whether this row carries a real per-test result.
    ///
    /// `false` for the rows that share [`RESULT_DRAW_TEST`]. A comparison that
    /// includes them is reporting agreement about a scratch byte, which is the
    /// same family of vacuity this module's decoder already refuses elsewhere.
    #[must_use]
    pub const fn is_scored(&self) -> bool {
        self.result_addr != RESULT_DRAW_TEST
    }
}

/// Number of catalog rows that carry a real result: 147 of the 152 rows at
/// upstream `a4807f1` (as at `66e87112`; 146 of 151 at `f5f41dc2`).
///
/// # Panics
///
/// Never; the catalog is parsed at first use and its length is fixed.
#[must_use]
pub fn scored_len() -> usize {
    catalog().iter().filter(|e| e.is_scored()).count()
}

/// Pair each decoded status with its catalog entry, dropping the unscored rows.
///
/// The single place that knows how to drop them, so a consumer cannot get the
/// zip right and the filter wrong.
///
/// # Panics
///
/// Panics if `statuses` is not one entry per catalog row — the decoder
/// guarantees that, and a mismatch means the caller built the vector some other
/// way and the positional pairing below would be silently wrong.
pub fn scored(statuses: &[TestStatus]) -> impl Iterator<Item = (&CatalogEntry, &TestStatus)> {
    assert_eq!(
        statuses.len(),
        catalog().len(),
        "status vector must be one entry per catalog row"
    );
    catalog()
        .iter()
        .zip(statuses)
        .filter(|(e, _)| e.is_scored())
}

/// Authoritative TSV embedded at compile time.
const RAW_TSV: &str = include_str!("../../../tests/roms/AccuracyCoin/SOURCE_CATALOG.tsv");

static CATALOG_CELL: OnceLock<Vec<CatalogEntry>> = OnceLock::new();

/// Per-test decoded status (the conceptual analogue of [`CellStatus`]
/// from [`super::accuracy_coin`] but keyed by test, not by grid cell).
///
/// [`CellStatus`]: super::accuracy_coin::CellStatus
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TestStatus {
    /// Result byte was `$00` — test never wrote a result.
    NotRun,
    /// Result byte was `$01` — clean pass with no overlay.
    Pass,
    /// Result byte was `(N<<2)|$01` for `N != 0` — pass with the
    /// stored sprite-overlay code (the orange "partial" colour on the
    /// upstream summary screen).
    PassWithCode(u8),
    /// Result byte was `(N<<2)|$02` — failure with stored error code.
    Fail(u8),
    /// Result byte was `$FF` — test was skipped.
    Skipped,
    /// Any other value — unknown encoding.
    Unknown(u8),
}

impl TestStatus {
    /// Decode a single result byte per the encoding documented in the
    /// module rustdoc.
    #[must_use]
    pub const fn from_byte(b: u8) -> Self {
        match b {
            0x00 => Self::NotRun,
            0x01 => Self::Pass,
            0xFF => Self::Skipped,
            _ => {
                let code = b >> 2;
                if b & 0x01 != 0 {
                    Self::PassWithCode(code)
                } else if b & 0x02 != 0 {
                    Self::Fail(code)
                } else {
                    Self::Unknown(b)
                }
            }
        }
    }

    /// `true` for `Pass` and `PassWithCode` — the ROM's "this counts
    /// toward `PostAllPassTally`" rule, derived from
    /// `AND #$01 BEQ AREROM_PrintFail`.
    #[must_use]
    pub const fn is_pass(self) -> bool {
        matches!(self, Self::Pass | Self::PassWithCode(_))
    }

    /// `true` for `Fail` and `Unknown` — anything that wasn't a pass,
    /// excluding `NotRun` and `Skipped` (which the ROM excludes from
    /// the denominator).
    #[must_use]
    pub const fn is_fail(self) -> bool {
        matches!(self, Self::Fail(_) | Self::Unknown(_))
    }
}

/// Return the catalog of all 152 AccuracyCoin rows (147 scored tests plus the
/// five visual-only `Power On State` rows that share [`RESULT_DRAW_TEST`]), in
/// `TableTable` order.
///
/// The result is built once (on first call) and cached for the
/// lifetime of the process.
#[must_use]
pub fn catalog() -> &'static [CatalogEntry] {
    CATALOG_CELL
        .get_or_init(|| {
            RAW_TSV
                .lines()
                .map(str::trim_end)
                .filter(|line| !line.is_empty())
                .map(|line| {
                    let mut parts = line.splitn(3, '\t');
                    let suite = parts.next().expect("non-empty TSV row");
                    let name = parts.next().unwrap_or_else(|| {
                        panic!("AccuracyCoin TSV row missing TAB-separated name: {line:?}")
                    });
                    let addr_str = parts.next().unwrap_or_else(|| {
                        panic!("AccuracyCoin TSV row missing TAB-separated addr: {line:?}")
                    });
                    let addr_hex = addr_str
                        .strip_prefix("0x")
                        .or_else(|| addr_str.strip_prefix("0X"))
                        .unwrap_or_else(|| {
                            panic!("AccuracyCoin TSV addr lacks 0x prefix: {addr_str:?}")
                        });
                    let result_addr = u16::from_str_radix(addr_hex, 16).unwrap_or_else(|e| {
                        panic!("AccuracyCoin TSV addr parse: {addr_str:?}: {e}")
                    });
                    CatalogEntry {
                        suite: suite.to_owned(),
                        name: name.to_owned(),
                        result_addr,
                    }
                })
                .collect()
        })
        .as_slice()
}

/// Look up a catalog entry by zero-based `TableTable` index.
///
/// Returns `None` if `index >= catalog().len()` (152 at upstream `a4807f1`).
#[must_use]
pub fn entry(index: usize) -> Option<&'static CatalogEntry> {
    catalog().get(index)
}

/// Return the alphabetically-sorted list of unique suite names that
/// appear in the catalog.
#[must_use]
pub fn suites() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = catalog().iter().map(|e| e.suite.as_str()).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Count the entries belonging to a named suite.
#[must_use]
pub fn suite_size(suite: &str) -> usize {
    catalog().iter().filter(|e| e.suite == suite).count()
}

/// Decode the 152-entry result vector by reading each catalog entry's
/// [`CatalogEntry::result_addr`] from `ram` (which must be the NES's
/// 2 KiB CPU RAM borrowed via `Nes::bus().ram_bytes()`).
///
/// Returns `None` if `ram` is shorter than the largest result address
/// (i.e. not the full CPU RAM).
#[must_use]
pub fn decode_results(ram: &[u8]) -> Option<Vec<TestStatus>> {
    let max = catalog().iter().map(|e| e.result_addr as usize).max()?;
    if ram.len() <= max {
        return None;
    }
    Some(
        catalog()
            .iter()
            .map(|e| TestStatus::from_byte(ram[e.result_addr as usize]))
            .collect(),
    )
}

/// Aggregated counts derived from a decoded results vector.
///
/// **Every field counts SCORED rows only**, so `total` is 147 rather than the
/// catalog's 152 and `not_run` excludes the five `Power On State` rows that
/// share [`RESULT_DRAW_TEST`]. [`failing_tests`] uses the same set, so the
/// counts here and the named list there cannot disagree.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RamResultSummary {
    /// Number of SCORED catalog entries, [`scored_len`]: 147 at upstream
    /// `a4807f1`, as at `66e87112` (146 at `f5f41dc2`). The catalog holds 152 rows; the five
    /// sentinel rows that
    /// share [`RESULT_DRAW_TEST`] are not scored and not counted here.
    pub total: u32,
    /// Tests that wrote `$01` (clean pass).
    pub pass: u32,
    /// Tests that wrote `(N<<2)|1`, `N != 0` (pass with overlay code).
    pub pass_with_code: u32,
    /// Tests that wrote `(N<<2)|2` (failure with error code).
    pub fail: u32,
    /// Tests that wrote `$FF` (skipped by the ROM).
    pub skipped: u32,
    /// Tests that wrote `$00` (never executed — includes the five
    /// `Power On State` visual-inspection tests that share `$03FF`).
    pub not_run: u32,
    /// Tests that wrote a byte with neither bit 0 nor bit 1 set,
    /// excluding `$00` and `$FF` (corrupted / unexpected encoding).
    pub unknown: u32,
}

impl RamResultSummary {
    /// Headline pass rate: `(pass + pass_with_code) / (pass +
    /// pass_with_code + fail + unknown)`. Excludes `not_run` and
    /// `skipped` from the denominator, matching the ROM's
    /// `PostAllPassTally / PostAllTestTally` ratio (see
    /// `AccuracyCoin.asm` line 1042-1047).
    #[must_use]
    pub fn pass_rate(&self) -> f64 {
        let num = self.pass + self.pass_with_code;
        let denom = num + self.fail + self.unknown;
        if denom == 0 {
            0.0
        } else {
            f64::from(num) / f64::from(denom)
        }
    }

    /// Total tests with a definite pass/fail verdict (the denominator
    /// of [`Self::pass_rate`]).
    #[must_use]
    pub const fn assigned(&self) -> u32 {
        self.pass + self.pass_with_code + self.fail + self.unknown
    }
}

/// Roll a decoded results vector into bucket counts.
#[must_use]
/// Summarise a decoded vector, counting **scored rows only**.
///
/// The five rows sharing [`RESULT_DRAW_TEST`] are excluded, so `total` is 147
/// rather than the catalog's 152. Including them made every count a function of
/// when the run was sampled — see the constant's rustdoc for the measurement.
pub fn summarise(statuses: &[TestStatus]) -> RamResultSummary {
    let mut s = RamResultSummary {
        total: u32::try_from(scored_len()).unwrap_or(u32::MAX),
        ..RamResultSummary::default()
    };
    for (_, status) in scored(statuses) {
        match status {
            TestStatus::Pass => s.pass += 1,
            TestStatus::PassWithCode(_) => s.pass_with_code += 1,
            TestStatus::Fail(_) => s.fail += 1,
            TestStatus::Skipped => s.skipped += 1,
            TestStatus::NotRun => s.not_run += 1,
            TestStatus::Unknown(_) => s.unknown += 1,
        }
    }
    s
}

/// Pretty-print the list of failing tests (and unknown-encoding tests)
/// for diagnostic output. Each line: `<suite> :: <name> [error N]`.
///
/// **Scored rows only**, so this list and [`summarise`] describe the same set.
/// Scanning the whole catalog let a `Fail` or `Unknown` byte at the shared
/// `$03FF` sentinel contribute up to five `Power On State` rows that
/// `summarise` had already excluded -- so the counts and the named list could
/// disagree, which is the precise defect this module was changed to remove.
/// Raised by CodeRabbit on PR #530, as an out-of-diff finding.
#[must_use]
pub fn failing_tests(statuses: &[TestStatus]) -> Vec<String> {
    scored(statuses)
        .filter_map(|(entry, status)| match *status {
            TestStatus::Fail(code) => {
                Some(format!("{} :: {} [error {code}]", entry.suite, entry.name))
            }
            TestStatus::Unknown(b) => Some(format!(
                "{} :: {} [unknown encoding 0x{b:02X}]",
                entry.suite, entry.name
            )),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {

    /// `failing_tests` and `summarise` must describe the SAME set of rows.
    ///
    /// The bug this pins: a `Fail` byte at the shared `$03FF` sentinel is one
    /// value seen by five catalog rows, so a `failing_tests` that scanned the
    /// whole catalog reported up to five failures that `summarise` had already
    /// excluded -- the counts and the named list disagreeing about one run.
    /// Found by CodeRabbit as an out-of-diff finding on PR #530.
    #[test]
    fn failing_tests_and_summarise_agree_about_which_rows_count() {
        // A Fail byte at the sentinel address, and nowhere else.
        let mut ram = vec![0u8; 0x0800];
        ram[RESULT_DRAW_TEST as usize] = (7 << 2) | 0x02; // Fail(7)
        let statuses = decode_results(&ram).expect("decodes");

        // The fixture must actually reach the sentinel, or this proves nothing.
        let sentinel_rows = catalog()
            .iter()
            .filter(|e| e.result_addr == RESULT_DRAW_TEST)
            .count();
        assert_eq!(
            sentinel_rows, 5,
            "fixture assumes five rows share the sentinel"
        );

        let summary = summarise(&statuses);
        let named = failing_tests(&statuses);
        assert_eq!(
            summary.fail as usize,
            named.len(),
            "summarise counted {} failures but failing_tests named {}: {named:?}",
            summary.fail,
            named.len()
        );
        assert_eq!(
            summary.fail, 0,
            "a sentinel-only Fail is not a scored failure"
        );
        assert!(
            named.is_empty(),
            "unscored rows must not be named: {named:?}"
        );
    }
    use super::*;

    #[test]
    fn catalog_has_exactly_152_entries() {
        // 152 at upstream `66e87112` (v3.6.2, `DMC Playback Rate` added)
        // and unchanged at `a4807f1` (v3.7.3); 151 at `f5f41dc2`.
        assert_eq!(catalog().len(), 152, "AccuracyCoin catalog size drifted");
    }

    /// Pins the split the rustdoc above quotes (152 rows = 147 scored + the five
    /// `Power On State` rows on [`RESULT_DRAW_TEST`]), so a re-sync that moves
    /// either number fails here rather than leaving stale prose behind. Until
    /// v3.7.2 seven doc comments in this module still gave the `f5f41dc2`
    /// figures (151 / 146) next to this test's 152.
    #[test]
    fn catalog_has_147_scored_rows_and_five_sentinels() {
        assert_eq!(scored_len(), 147, "AccuracyCoin scored-row count drifted");
        assert_eq!(
            catalog().iter().filter(|e| !e.is_scored()).count(),
            5,
            "AccuracyCoin sentinel-row count drifted"
        );
    }

    #[test]
    fn catalog_addresses_lie_within_cpu_ram() {
        for e in catalog() {
            assert!(
                e.result_addr < 0x0800,
                "result_addr 0x{:04X} for {:?} outside CPU RAM",
                e.result_addr,
                e.name
            );
        }
    }

    #[test]
    fn catalog_contains_known_test_names() {
        let names: Vec<&str> = catalog().iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"ROM is not writable"));
        assert!(names.contains(&"PC Wraparound"));
        assert!(names.contains(&"NMI Overlap BRK"));
        assert!(names.contains(&"NMI Overlap IRQ"));
        assert!(names.contains(&"$03   SLO indirect,X"));
        assert!(names.contains(&"Internal Data Bus"));
        assert!(names.contains(&"$2007 Stress Test"));
        // v3.1.0 (upstream f5f41dc2): the two new `CPU Behavior 2` tests, and a
        // row rebuilt from a `tblf1` token, spelled as the ROM prints it.
        assert!(names.contains(&"DMA Landing on Write"));
        assert!(names.contains(&"DMC Reload Timing"));
        assert!(names.contains(&"$0B   ANC immediate"));
    }

    #[test]
    fn catalog_has_22_suites() {
        // Listed in upstream `TableTable` order, which is the ROM's own
        // display order and therefore the catalog's. The last two pages
        // arrived in upstream `d924906c` (2026-09-02); they are not new
        // topics so much as a re-home for the advanced PPU tests that had
        // outgrown `PPU Misc.`, so eleven pre-existing tests changed suite
        // in the same commit without changing address or meaning.
        //
        // v3.6.2 (upstream `66e87112`): the eight unofficial-instruction page
        // headers are spelled as the ROM now prints them, `SLO` where they
        // read `Unofficial Instructions: SLO` (the `.byte` header strings
        // were shortened upstream; the `;;` comment above each kept the long
        // form). Same pages, same tests.
        let expected = [
            "CPU Behavior",
            "Addressing mode wraparound",
            "SLO",
            "RLA",
            "SRE",
            "RRA",
            "*AX",
            "DCP",
            "ISC",
            "SH*",
            "Unofficial Immediates",
            "CPU Interrupts",
            "APU Registers and DMA tests",
            "APU Tests",
            "CPU Behavior 2",
            "Power On State",
            "PPU Behavior",
            "PPU VBlank Timing",
            "Sprite Evaluation",
            "PPU Misc.",
            "Advanced Background Evaluation",
            "Advanced Sprite Evaluation",
        ];
        for suite in expected {
            assert!(
                suite_size(suite) > 0,
                "AccuracyCoin suite missing entries: {suite:?}"
            );
        }
        assert_eq!(suites().len(), 22);
    }

    #[test]
    fn catalog_contains_the_tests_upstream_added_in_the_2026_09_resync() {
        // Named individually rather than covered by the size assertion
        // because a count can be restored by an unrelated addition while
        // these three are silently dropped. Addresses come from
        // `AccuracyCoin.asm`'s `result_X = $ADDR` definitions.
        let by_name: std::collections::HashMap<&str, u16> = catalog()
            .iter()
            .map(|e| (e.name.as_str(), e.result_addr))
            .collect();
        assert_eq!(by_name.get("Frozen OAM2 Increment"), Some(&0x0493));
        assert_eq!(by_name.get("Misaligned OAM DMA"), Some(&0x0494));
        assert_eq!(by_name.get("Misaligned OAM2 Address"), Some(&0x0495));
        // v3.6.2 (upstream `66e87112`, `f530d12`): the one test added since.
        assert_eq!(by_name.get("DMC Playback Rate"), Some(&0x0498));
    }

    #[test]
    fn entry_by_index_is_zero_based() {
        let first = entry(0).expect("index 0 present");
        assert_eq!(first.name, "ROM is not writable");
        // Derive the last index from the catalog rather than writing the
        // number down. The literal 145 here was correct for the 146-row
        // catalog and became a false failure the moment upstream appended
        // a suite -- the index is a consequence of the catalog's length,
        // not an independent fact about it.
        let last = entry(catalog().len() - 1).expect("final index present");
        assert_eq!(last.name, "Misaligned OAM2 Address");
        assert!(entry(catalog().len()).is_none());
    }

    #[test]
    fn test_status_decodes_known_bytes() {
        assert_eq!(TestStatus::from_byte(0x00), TestStatus::NotRun);
        assert_eq!(TestStatus::from_byte(0x01), TestStatus::Pass);
        assert_eq!(TestStatus::from_byte(0xFF), TestStatus::Skipped);
        // "Pass with code 4" — 4 << 2 | 1 = 17 (0x11). The ROM's
        // `LDA #17 ; Pass, "code 4"` line at AccuracyCoin.asm:1333.
        assert_eq!(TestStatus::from_byte(17), TestStatus::PassWithCode(4));
        // Fail with code 5 — 5 << 2 | 2 = 22 (0x16).
        assert_eq!(TestStatus::from_byte(22), TestStatus::Fail(5));
        // Bit 0 wins over bit 1 if both are set.
        assert_eq!(TestStatus::from_byte(0x03), TestStatus::PassWithCode(0));
        // No bits set, non-$00, non-$FF — unknown.
        assert_eq!(TestStatus::from_byte(0x04), TestStatus::Unknown(0x04));
    }

    #[test]
    fn decode_results_reads_each_addr() {
        let mut ram = vec![0u8; 2048];
        // Mark the first three catalog entries: pass / fail(3) / not-run.
        let e0 = entry(0).unwrap();
        let e1 = entry(1).unwrap();
        ram[e0.result_addr as usize] = 0x01;
        ram[e1.result_addr as usize] = (3 << 2) | 0x02; // fail code 3
        let statuses = decode_results(&ram).expect("decode");
        assert_eq!(statuses.len(), catalog().len());
        assert_eq!(statuses[0], TestStatus::Pass);
        assert_eq!(statuses[1], TestStatus::Fail(3));
        // The five Power On State tests share $03FF (left at 0x00).
        for (i, e) in catalog().iter().enumerate() {
            if e.suite == "Power On State" {
                assert_eq!(statuses[i], TestStatus::NotRun);
            }
        }
    }

    #[test]
    fn summarise_excludes_not_run_and_skipped() {
        // Catalog-length, because `summarise` pairs positionally against the
        // catalog in order to drop the unscored rows. It used to take a bare
        // seven-element array; that stopped being meaningful the moment some
        // rows were excluded by POSITION, since a short vector has no way to
        // say which rows it is describing.
        let mut statuses = vec![TestStatus::NotRun; catalog().len()];
        let sample = [
            TestStatus::Pass,
            TestStatus::Pass,
            TestStatus::PassWithCode(2),
            TestStatus::Fail(7),
            TestStatus::NotRun,
            TestStatus::Skipped,
            TestStatus::Unknown(0x10),
        ];
        // Placed at the first seven SCORED positions rather than at indices
        // 0..7, so the fixture stays correct if the sentinel rows ever move.
        let scored_idx: Vec<usize> = catalog()
            .iter()
            .enumerate()
            .filter(|(_, e)| e.is_scored())
            .map(|(i, _)| i)
            .take(sample.len())
            .collect();
        assert_eq!(scored_idx.len(), sample.len(), "catalog is too small");
        for (slot, value) in scored_idx.into_iter().zip(sample) {
            statuses[slot] = value;
        }

        let s = summarise(&statuses);
        // 2 pass + 1 pwc + 1 fail + 1 unknown = 5 assigned. Every other row is
        // NotRun, which `assigned()` excludes, so the ratio is unchanged from
        // when this fixture was seven elements long.
        assert_eq!(s.assigned(), 5);
        // (2 + 1) / 5 = 0.60
        assert!((s.pass_rate() - 0.60).abs() < 1e-9);
        // And the denominator is the SCORED count, not the catalog's row count.
        assert_eq!(s.total, u32::try_from(scored_len()).unwrap());
        assert!(
            scored_len() < catalog().len(),
            "some rows must be unscored or this assertion proves nothing"
        );
    }

    /// `summarise` and `scored` pair POSITIONALLY, so a vector of the wrong
    /// length would describe the wrong rows. It refuses instead.
    ///
    /// Worth its own test because the refusal is what broke the fixture above:
    /// the old seven-element array decoded to nothing in particular and was
    /// silently accepted, which is exactly the mis-association this guards.
    #[test]
    #[should_panic(expected = "one entry per catalog row")]
    fn summarise_refuses_a_vector_that_is_not_catalog_length() {
        let _ = summarise(&[TestStatus::Pass; 7]);
    }
}
