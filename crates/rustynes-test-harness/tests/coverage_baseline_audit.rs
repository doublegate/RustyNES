// SPDX-License-Identifier: GPL-3.0-or-later
//! The `external_coverage` baselines, checked without any ROM.
//!
//! `external_coverage.rs` compares each staged commercial ROM with a baseline
//! named after the ROM's path. The ROMs are private, so CI runs none of them, and
//! a baseline whose ROM was renamed or never staged is simply never read. In
//! v3.7.6 that was true of 82 of 926 files. 53 were left behind by a rename: the
//! same ROM, by SHA-256, had a baseline under its current name. They were
//! removed. The other 29 cover ROMs that were not staged on the maintainer's
//! machine. 11 of those were staged again and refreshed, and 18 are kept as they
//! are.
//!
//! What can be checked from the files alone is checked here, so CI does it:
//!
//! * a baseline's file name is the id its own `rom=` line gives, so a rename of
//!   one without the other fails;
//! * no ROM, by SHA-256, has two baselines, apart from one kind of pair: the Vs.
//!   System set is staged both under its mapper and in `vs-system/`.
//!
//! A baseline whose ROM is missing from *this* machine is not an error: another
//! maintainer's corpus may hold it.

use std::collections::BTreeMap;
use std::path::Path;

use rustynes_test_harness::baseline_id::snapshot_id;

const PREFIX: &str = "external_coverage__";

/// The one directory whose ROMs may have a second baseline, under their mapper.
const STAGED_TWICE: &str = "vs-system/";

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
        assert!(
            !(name.starts_with(PREFIX) && name.ends_with(".snap.new")),
            "{name}: an unreviewed snapshot"
        );
        let Some(id) = name
            .strip_prefix(PREFIX)
            .and_then(|n| n.strip_suffix(".snap"))
        else {
            continue;
        };
        let text = std::fs::read_to_string(&path).expect("a readable baseline");
        let rom = field(&text, "rom=").unwrap_or_else(|| panic!("{name}: no rom line"));
        let sha = field(&text, "rom_sha256=").unwrap_or_else(|| panic!("{name}: no rom_sha256"));
        assert!(!rom.is_empty(), "{name}: an empty rom line");
        assert!(
            sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{name}: rom_sha256 is not a SHA-256 in lower case"
        );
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
        .filter(|(id, rom, _)| *id != snapshot_id(rom))
        .map(|(id, rom, _)| format!("{id}: its ROM line gives {}", snapshot_id(&rom)))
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
        by_rom.entry(sha).or_default().push(rom);
    }
    let twice: Vec<_> = by_rom
        .into_values()
        .filter(|roms| {
            let vs = roms.iter().filter(|r| r.starts_with(STAGED_TWICE)).count();
            !matches!((roms.len(), vs), (1, _) | (2, 1))
        })
        .collect();
    assert!(twice.is_empty(), "staged or blessed twice: {twice:#?}");
}
