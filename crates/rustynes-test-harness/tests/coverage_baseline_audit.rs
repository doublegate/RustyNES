// SPDX-License-Identifier: GPL-3.0-or-later
//! The `external_coverage` baselines, checked without any ROM.
//!
//! `external_coverage.rs` compares each staged commercial ROM with a baseline
//! named after the ROM's path. The ROMs are private, so CI runs none of them, and
//! a baseline whose ROM was renamed or never staged is simply never read. By
//! v3.7.5 that had happened to 82 of 926 files: 68 duplicated a ROM that had a
//! baseline under its current name, and 14 covered ROMs nobody had staged, two of
//! them games that did not run.
//!
//! What can be checked from the files alone is checked here, so CI does it:
//!
//! * a baseline's file name is the id its own `rom=` line gives, so a rename of
//!   one without the other fails;
//! * no ROM, by SHA-256, has two baselines, apart from the pairs listed below.
//!
//! A baseline whose ROM is missing from *this* machine is not an error: another
//! maintainer's corpus may hold it.

use std::collections::BTreeMap;
use std::path::Path;

const PREFIX: &str = "external_coverage__";

/// ROMs staged on purpose in two directories, under their mapper and with the
/// Vs. System set, by the second baseline's directory.
const STAGED_TWICE: &str = "vs-system/";

/// The id `external_coverage.rs` gives a ROM: its path without a `.nes`
/// extension, every run of other characters than letters and digits made `_`.
fn id_of(rom: &str) -> String {
    let path = Path::new(rom);
    let dir = path.parent().and_then(Path::to_str).unwrap_or_default();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(rom);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("nes");
    let name = if ext.eq_ignore_ascii_case("nes") {
        format!("{dir}/{stem}")
    } else {
        format!("{dir}/{stem}_{ext}")
    };
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// Every baseline as `(id from the file name, rom, sha256)`.
fn baselines() -> Vec<(String, String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let field = |text: &str, key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::to_owned)
    };
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir).expect("the snapshots directory") {
        let path = entry.expect("a directory entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let Some(id) = name
            .strip_prefix(PREFIX)
            .and_then(|n| n.strip_suffix(".snap"))
        else {
            continue;
        };
        let text = std::fs::read_to_string(&path).expect("a readable baseline");
        let rom = field(&text, "rom=").unwrap_or_else(|| panic!("{name}: no rom line"));
        let sha = field(&text, "rom_sha256=").unwrap_or_else(|| panic!("{name}: no rom_sha256"));
        all.push((id.to_owned(), rom, sha));
    }
    all.sort();
    assert!(all.len() > 800, "only {} baselines found", all.len());
    all
}

#[test]
fn every_baseline_is_named_after_its_rom() {
    let wrong: Vec<_> = baselines()
        .into_iter()
        .filter(|(id, rom, _)| *id != id_of(rom))
        .map(|(id, rom, _)| format!("{id}: its ROM line gives {}", id_of(&rom)))
        .collect();
    assert!(
        wrong.is_empty(),
        "no test reads these baselines any more:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn no_rom_has_two_baselines() {
    let mut by_rom: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (_, rom, sha) in baselines() {
        if !rom.starts_with(STAGED_TWICE) {
            by_rom.entry(sha).or_default().push(rom);
        }
    }
    let twice: Vec<_> = by_rom.into_values().filter(|roms| roms.len() > 1).collect();
    assert!(twice.is_empty(), "staged or blessed twice: {twice:#?}");
}
