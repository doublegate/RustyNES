// SPDX-License-Identifier: GPL-3.0-or-later
//! User data is written through `atomic_write::write_atomic`, never by a call
//! that truncates the target in place.
//!
//! `fs::write` and `File::create` truncate the target first and writes second, so a crash, a full
//! disk or a killed process between the two leaves the user holding a truncated
//! file: a movie they recorded, a `TAStudio` project, an FDS disk save. v2.3.9
//! built `write_atomic` for exactly that and moved config, save states, cheats
//! and per-game overlays onto it; the frontend audit (SEC-06) found the FDS
//! save, `RetroAchievements`, movie and export paths still on the bare call, and
//! v2.7.1 moved them. This test keeps the next one from arriving unnoticed.
//!
//! It scans `src/` (never this file) for every call in [`WRITERS`] and stops
//! reading each file at its `mod tests`, because test fixtures legitimately
//! seed files directly. The first version matched `fs::write(` alone; review on
//! #548 showed that let `File::create` through, and the PPU pattern-table PNG
//! export was truncating an existing file that way while this test was green.
//! A production write that is genuinely not user data, or not a truncation, goes
//! in [`ALLOWED`] with the reason -- the list is where a reviewer sees each
//! exception argued. Every entry names the FILE and the CALL, so an exception
//! for one writer in a file does not excuse a different one beside it.
//!
//! A pattern match is a coarse instrument (`fs :: write (` would slip past); it
//! relies on rustfmt normalising call spacing, which the CI format gate enforces.

use std::fs;
use std::path::{Path, PathBuf};

/// Calls that create or truncate a file in place.
const WRITERS: &[&str] = &["fs::write(", "File::create(", "OpenOptions::new("];

/// `(path relative to src/, call, count, reason)` for production writers that
/// stay. `count` is exact: an entry excuses that many calls and no more, so a
/// second writer added beside an argued one fails here instead of riding in on
/// the first one's exception (review finding on #548).
const ALLOWED: &[(&str, &str, usize, &str)] = &[
    (
        "atomic_write.rs",
        "OpenOptions::new(",
        1,
        "this IS the atomic writer: it opens its temp file with create_new before \
         the rename that publishes it",
    ),
    (
        "av_record.rs",
        "OpenOptions::new(",
        1,
        "the raw video/audio captures of a recording (`*.rustynes-avtmp`): since v3.8.3 \
         made with create_new under names of their own, so a file that is there is \
         refused and nothing is truncated; deleted after the mux, kept if it fails. The \
         user's output goes through a staged encode, renamed into place on success",
    ),
    (
        "config.rs",
        "OpenOptions::new(",
        2,
        "v3.7.2: stages the previous config.toml into a fresh \
         `config.toml.bak.<pid>.<n>.staged` opened with create_new (never \
         truncating anything), fsyncs it, and only then renames it to `.bak`; \
         a failed stage removes the partial file. The config itself is still \
         written by write_atomic. v3.7.3: `open_backup_slot` opens an existing \
         backup slot READ-ONLY (O_RDONLY | O_NOFOLLOW | O_NONBLOCK, no create, \
         no truncate) so its mode can be narrowed with fchmod through that \
         descriptor; it writes no bytes",
    ),
    (
        "race/store.rs",
        "OpenOptions::new(",
        2,
        "v3.8.0: `claim` takes the name of a new kept run with create_new, so that a \
         run already there is never replaced; it truncates nothing and writes no \
         bytes, and write_atomic then writes the run. v3.8.2: `have_alone` opens \
         `races/.lock` with truncate(false) only to lock it, and writes no bytes",
    ),
    (
        "output_dir.rs",
        "OpenOptions::new(",
        1,
        "reports of a headless run, written only to names that do not exist: \
         create_new never truncates or follows anything, which write_atomic does on \
         purpose for a linked target and must not here, and a write that fails \
         removes the file it began",
    ),
    (
        "stems_cli.rs",
        "OpenOptions::new(",
        1,
        "the stem WAVs stream into a `*.<pid>.<n>.rustynes-partial` sibling of their \
         own, opened with create_new so it never truncates anything (an hour of one \
         stem is about 690 MB, eight at once), which `finish` syncs and renames over \
         the target; an unfinished writer deletes it, so the user's file is never \
         left truncated",
    ),
    (
        "perf_log.rs",
        "File::create(",
        2,
        "the perf-overlay trace CSVs are diagnostic output streamed during a run, \
         under a per-run timestamped name, not user data",
    ),
    (
        "debugger/header_editor.rs",
        "OpenOptions::new(",
        1,
        "opens the ROM for writing WITHOUT truncate and overwrites only the 16-byte \
         header in place; the body is never touched and nothing is truncated",
    ),
];

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).expect("read src dir") {
        let p = e.expect("dir entry").path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn production_code_writes_user_data_atomically() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rs_files(&src, &mut files);
    assert!(
        files.len() > 20,
        "found only {} source files under {}",
        files.len(),
        src.display()
    );

    let mut offenders = Vec::new();
    let mut allowed_seen = Vec::new();
    for f in &files {
        let rel = f
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        // A test module in a file of its own (v3.8.3), if that is what declares it.
        if let Some(name) = rel.strip_suffix(".rs").filter(|n| n.ends_with("_tests")) {
            let (parent, module) = name.rsplit_once('/').expect("a module of one");
            let parent = fs::read_to_string(src.join(format!("{parent}.rs"))).expect("parent");
            let lines: Vec<&str> = parent.lines().map(str::trim).collect();
            let at = lines.iter().position(|l| *l == format!("mod {module};"));
            let gate = lines[at.expect("declared") - 1];
            assert!(
                gate.starts_with("#[cfg(") && gate.contains("test"),
                "{rel}: {gate}"
            );
            continue;
        }
        let text = fs::read_to_string(f).expect("read source");
        for (n, line) in text.lines().enumerate() {
            let t = line.trim_start();
            if ["mod tests", "pub mod tests", "pub(crate) mod tests"]
                .iter()
                .any(|m| t.starts_with(m))
            {
                break; // fixtures below here may seed files with fs::write
            }
            if t.starts_with("//") {
                continue;
            }
            for w in WRITERS {
                if !line.contains(w) {
                    continue;
                }
                if ALLOWED.iter().any(|(p, c, _, _)| *p == rel && c == w) {
                    allowed_seen.push((rel.clone(), *w));
                } else {
                    offenders.push(format!("{rel}:{}: {}", n + 1, t));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "a file truncated in place in production code -- use \
         crate::atomic_write::write_atomic, or add (file, call, reason) to ALLOWED:\n  {}",
        offenders.join("\n  ")
    );
    // An allow-list entry that no longer matches anything is a stale exception
    // that would silently cover a future write in that file.
    // An entry must match exactly its count: fewer is a stale exception that
    // would silently cover a future write in that file, more is a new writer
    // hiding behind an old argument.
    for (p, c, n, _) in ALLOWED {
        let seen = allowed_seen
            .iter()
            .filter(|(s, w)| s == p && w == c)
            .count();
        assert_eq!(
            seen, *n,
            "ALLOWED entry ({p}, {c}) excuses {n} call(s) but the file has {seen}; \
             argue the new one or update the entry"
        );
    }
}
