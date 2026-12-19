// SPDX-License-Identifier: GPL-3.0-or-later
//! The name of an `external_coverage` baseline.
//!
//! One function, because two tests depend on it: the sweep names each staged
//! ROM's baseline with it, and `coverage_baseline_audit` checks the committed
//! files against it without any ROM, in CI. It is therefore not behind the
//! `commercial-roms` feature, as the rest of the sweep is.

use std::path::Path;

/// The `insta` snapshot id of a ROM, from its path below `external/`.
///
/// `mapper-000-NROM/Some Game (U) [!].nes` becomes
/// `mapper_000_NROM_Some_Game_U`: directory and stem, every run of other
/// characters than ASCII letters and digits made a single `_`, and the extension
/// appended unless it is `.nes`. No byte of the ROM takes part, so the file name
/// is predictable from the path alone.
#[must_use]
pub fn snapshot_id(rom_rel: &str) -> String {
    let path = Path::new(rom_rel);
    let dir = path.parent().and_then(|p| p.to_str()).unwrap_or_default();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(rom_rel);
    // v2.3.4 — the EXTENSION has to take part, or a game staged in two forms
    // collides on one id.
    //
    // The corpus deliberately stages some titles both loose and archived, so
    // the archive load path gets boot coverage too (T-PS-059). Because the id
    // was built from `file_stem()`, `Foo.nes` and `Foo.zip` produced the SAME
    // id, wrote the same snapshot with a different `rom=` line, and exactly one
    // of every pair mismatched on every run -- permanently, and un-fixable by
    // blessing, because blessing one broke the other. Measured on the corpus:
    // 54 colliding ids over 108 ROMs, which is exactly the number of otherwise
    // unexplained persistent mismatches.
    //
    // `.nes` keeps the bare id and every other form is suffixed, rather than
    // appending unconditionally, because that would have orphaned every
    // committed baseline at once.
    //
    // It does NOT make the change free, and an earlier version of this comment
    // claimed it did. The bare id only survives for a title that has a `.nes`
    // form; an archive-only ROM previously owned the bare id outright, so its
    // baseline IS orphaned by the suffix. Measured on this corpus: 283 of the
    // 691 staged ROMs, which were re-blessed under their new ids and whose dead
    // baselines were removed in the same change. The remaining orphaned
    // baselines belong to ROMs not staged on this machine and were deliberately
    // left alone -- `tests/roms/external/` is gitignored, so a baseline with no
    // local ROM means someone else's corpus is larger, not that it is stale.
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.eq_ignore_ascii_case("nes"))
        .unwrap_or_default();
    let stem_ext = if ext.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}_{ext}")
    };
    let joined = if dir.is_empty() {
        stem_ext
    } else {
        format!("{dir}__{stem_ext}")
    };
    // Collapse every non-alphanumeric run to a single '_', trim edges.
    let mut id = String::with_capacity(joined.len());
    let mut prev_us = false;
    for c in joined.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c);
            prev_us = false;
        } else if !prev_us {
            id.push('_');
            prev_us = true;
        }
    }
    id.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::snapshot_id;

    #[test]
    fn ids_follow_the_path() {
        for (rom, id) in [
            (
                "mapper-000-NROM/Some Game (U) [!].nes",
                "mapper_000_NROM_Some_Game_U",
            ),
            (
                "mapper-000-NROM/Some Game (U) [!].NES",
                "mapper_000_NROM_Some_Game_U",
            ),
            ("fds/Disk (Japan).fds", "fds_Disk_Japan_fds"),
            ("a/b.zip", "a_b_zip"),
            ("a/--b..c--.nes", "a_b_c"),
            ("a/Pok\u{e9}mon.nes", "a_Pok_mon"),
        ] {
            assert_eq!(snapshot_id(rom), id, "{rom}");
        }
    }
}
