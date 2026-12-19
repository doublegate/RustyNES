//! Standing audit — every in-file `// Provenance:` header has a row in
//! `docs/originality-and-provenance.md` §1, and every §1 row names a file that
//! exists and carries a header.
//!
//! **Why this exists.** `RustyNES`'s derivation record lives in three places: the
//! header at the top of each derived file, the §1 table, and `NOTICE`. They are
//! written by hand, at different times, and nothing compared them. v2.7.1
//! classified three more files as derived (`m085_vrc7.rs`, `m099_vs_system.rs`,
//! `m244_cne_decathlon.rs`, core audit §6.2) and had to update all three places
//! by hand; a header added without its row, or a row whose file was renamed
//! away, would have been invisible until an outside reviewer tripped over it —
//! which is how the original provenance failure was found.
//!
//! It also corrects a snapshot. `AGENTS.md` said to regenerate the header list
//! with `grep -rn "^// Provenance:" crates/*/src/*.rs`, and that glob does not
//! descend: it missed `debugger/source_map.rs` and `bin/pgo_trainer.rs`, both
//! derived and both recorded in §1. This test walks the whole tree.
//!
//! **What it does not do.** It checks that the record is *consistent*, not that
//! it is *complete* or *correct*: a derived region nobody has disclosed has no
//! header and no row, and passes. Whether code is derived is a human judgement
//! (the project's rule is never to self-certify it); this only stops the
//! disclosures that do exist from drifting apart.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Workspace root, derived from this crate's manifest dir rather than the CWD.
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/<crate>/ is two levels below the workspace root")
        .to_path_buf()
}

/// §1 rows that name a file with no header of its own, each with the reason.
/// The list is where a reviewer sees the exception argued.
const ROW_WITHOUT_HEADER: &[(&str, &str)] = &[];
// `crates/rustynes-gfx-shaders/src/lib.rs` was the one entry until v3.0.1: it was
// named in the crt_stack.rs row only because it re-exports the CRT shaders. It also
// carries `BISQWIT_WGSL`, a generated copy of derived code, so it now has a header and
// a row of its own (T-NTSC-PROVENANCE).

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    // An unreadable directory fails the test rather than being skipped: a
    // skipped directory is a set of files whose headers were never checked,
    // and the test would still report a pass (review finding on #548).
    let rd = fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
    for e in rd {
        let p = e.expect("dir entry").path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            // Vendored third-party trees carry their own notices, not ours.
            if name != "target" && name != "vendor" {
                rs_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Files whose leading comment block carries a `// Provenance:` header.
fn files_with_header(root: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    rs_files(&root.join("crates"), &mut files);
    assert!(
        files.len() > 300,
        "found only {} .rs files; the walk is wrong",
        files.len()
    );
    files
        .iter()
        .filter(|f| {
            let text = fs::read_to_string(f).expect("read source");
            // The header sits in the first comment block, after the SPDX line.
            text.lines()
                .take(8)
                .any(|l| l.starts_with("// Provenance:"))
        })
        .map(|f| {
            f.strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

/// Paths named in the first column of the §1 table. A cell may name several
/// files (`` `crates/x/src/a.rs`, `src/b.rs` ``); a bare `src/...` is relative
/// to the crate of the first path in the same cell.
fn section1_paths(root: &Path) -> BTreeSet<String> {
    let doc = fs::read_to_string(root.join("docs/originality-and-provenance.md"))
        .expect("read docs/originality-and-provenance.md");
    let start = doc
        .find("\n## 1. ")
        .expect("docs/originality-and-provenance.md has lost its section 1 heading");
    let end = doc[start + 1..]
        .find("\n## ")
        .map_or(doc.len(), |i| start + 1 + i);
    let mut out = BTreeSet::new();
    for line in doc[start..end].lines() {
        let Some(cell) = line.strip_prefix("| ").and_then(|l| l.split(" | ").next()) else {
            continue;
        };
        let mut crate_dir: Option<String> = None;
        for (i, piece) in cell.split('`').enumerate() {
            if i % 2 == 0 || Path::new(piece).extension().is_none_or(|x| x != "rs") {
                continue; // outside backticks, or not a path
            }
            let path = if piece.starts_with("crates/") {
                crate_dir = piece.split("/src/").next().map(str::to_owned);
                piece.to_owned()
            } else {
                let base = crate_dir.as_deref().unwrap_or_else(|| {
                    panic!("section 1 cell `{cell}` names `{piece}` before any crate path")
                });
                format!("{base}/{piece}")
            };
            out.insert(path);
        }
    }
    assert!(
        out.len() > 20,
        "parsed only {} paths from section 1; the parser is wrong",
        out.len()
    );
    out
}

#[test]
fn every_provenance_header_has_a_section_1_row() {
    let root = workspace_root();
    let headers = files_with_header(&root);
    let rows = section1_paths(&root);
    let missing: Vec<_> = headers.difference(&rows).collect();
    assert!(
        missing.is_empty(),
        "these files disclose a derivation in their header but have no row in \
         docs/originality-and-provenance.md section 1 (add the row, and the NOTICE entry):\n  {}",
        missing
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n  ")
    );
}

#[test]
fn every_section_1_row_names_a_file_that_carries_a_header() {
    let root = workspace_root();
    let headers = files_with_header(&root);
    let rows = section1_paths(&root);
    let mut problems = Vec::new();
    for row in &rows {
        if !root.join(row).is_file() {
            problems.push(format!("{row}: no such file (renamed or removed?)"));
        } else if !headers.contains(row) && !ROW_WITHOUT_HEADER.iter().any(|(p, _)| p == row) {
            problems.push(format!(
                "{row}: listed as derived but has no `// Provenance:` header"
            ));
        }
    }
    // An exception that no longer matches a row is stale, and would silently
    // excuse a future file of the same name.
    for (p, _) in ROW_WITHOUT_HEADER {
        if !rows.contains(*p) {
            problems.push(format!(
                "ROW_WITHOUT_HEADER entry {p} matches no section 1 row; remove it"
            ));
        } else if headers.contains(*p) {
            problems.push(format!(
                "ROW_WITHOUT_HEADER entry {p} now has a header; remove the exception"
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "section 1 and the headers disagree:\n  {}",
        problems.join("\n  ")
    );
}

/// One `[[annotations]]` table of `REUSE.toml`, reduced to what the holder
/// audit needs.
struct Annotation {
    paths: Vec<String>,
    precedence: Option<String>,
    holders: Vec<String>,
    /// `SPDX-License-Identifier`, the licence expression REUSE records.
    licence: Option<String>,
    /// `SPDX-FileComment`, where the upstream licence is named in parentheses.
    comment: Option<String>,
}

fn reuse_annotations(root: &Path) -> Vec<Annotation> {
    let text = fs::read_to_string(root.join("REUSE.toml")).expect("read REUSE.toml");
    let doc: toml::Table = toml::from_str(&text).expect("REUSE.toml parses as TOML");
    let tables = doc
        .get("annotations")
        .and_then(toml::Value::as_array)
        .expect("REUSE.toml has [[annotations]] tables");
    let strings = |v: Option<&toml::Value>| -> Vec<String> {
        match v {
            Some(toml::Value::String(s)) => vec![s.clone()],
            Some(toml::Value::Array(a)) => a
                .iter()
                .filter_map(toml::Value::as_str)
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    };
    let out: Vec<Annotation> = tables
        .iter()
        .map(|a| Annotation {
            paths: strings(a.get("path")),
            precedence: a
                .get("precedence")
                .and_then(toml::Value::as_str)
                .map(str::to_owned),
            holders: strings(a.get("SPDX-FileCopyrightText")),
            licence: a
                .get("SPDX-License-Identifier")
                .and_then(toml::Value::as_str)
                .map(str::to_owned),
            comment: a
                .get("SPDX-FileComment")
                .and_then(toml::Value::as_str)
                .map(str::to_owned),
        })
        .collect();
    assert!(
        out.len() > 20 && out.iter().all(|a| !a.paths.is_empty()),
        "parsed {} REUSE.toml annotations, or one without a `path`; the parser is wrong",
        out.len()
    );
    out
}

/// REUSE.toml's path globbing: `*` matches within one path component, `**`
/// across `/`, `**/` also matches NO directory at all (so `a/**/*.md` covers
/// `a/b.md`, which REUSE.toml relies on for `ref-docs/**/*.md`), and `\*` is a
/// literal star.
fn reuse_glob_matches(pattern: &str, path: &str) -> bool {
    fn go(p: &[u8], s: &[u8]) -> bool {
        match p {
            [] => s.is_empty(),
            [b'\\', b'*', rest @ ..] => s.first() == Some(&b'*') && go(rest, &s[1..]),
            // `**/`: zero directories (skip the `**/` entirely), or `**` then `/`.
            [b'*', b'*', b'/', rest @ ..] => {
                go(rest, s) || (0..=s.len()).any(|i| go(&p[2..], &s[i..]))
            }
            [b'*', b'*', rest @ ..] => (0..=s.len()).any(|i| go(rest, &s[i..])),
            [b'*', rest @ ..] => (0..=s.len())
                .take_while(|&i| i == 0 || s[i - 1] != b'/')
                .any(|i| go(rest, &s[i..])),
            [c, rest @ ..] => s.first() == Some(c) && go(rest, &s[1..]),
        }
    }
    go(pattern.as_bytes(), path.as_bytes())
}

#[test]
fn reuse_glob_matching_follows_the_spec() {
    assert!(reuse_glob_matches("crates/**", "crates/a/src/b.rs"));
    assert!(reuse_glob_matches("*", "NOTICE"));
    assert!(!reuse_glob_matches("*", "crates/a.rs"));
    assert!(reuse_glob_matches("tests/roms/*.py", "tests/roms/mk.py"));
    assert!(!reuse_glob_matches("tests/roms/*.py", "tests/roms/x/mk.py"));
    assert!(reuse_glob_matches("a/**/*.md", "a/b/c/d.md"));
    // `**/` matches zero directories (CodeRabbit and Antigravity on PR #664):
    // a later annotation `crates/rustynes-apu/src/**/blip.rs` does cover
    // `crates/rustynes-apu/src/blip.rs` in REUSE, so the audit must see it.
    assert!(reuse_glob_matches("a/**/*.md", "a/b.md"));
    assert!(reuse_glob_matches(
        "crates/rustynes-apu/src/**/blip.rs",
        "crates/rustynes-apu/src/blip.rs"
    ));
    assert!(!reuse_glob_matches("a/**/*.md", "ab.md"));
    assert!(reuse_glob_matches("a/\\*", "a/*"));
    assert!(!reuse_glob_matches("a/\\*", "a/b"));
    assert!(!reuse_glob_matches("crates/x.rs", "crates/x.rsx"));
}

/// A holder line that is the project's own (any entry naming `DoubleGate`).
fn is_first_party(holder: &str) -> bool {
    holder.contains("DoubleGate")
}

/// What REUSE actually records for a `// Provenance:` file, checked the way
/// REUSE resolves it: the EFFECTIVE annotation is the last one in REUSE.toml
/// whose path or glob matches the file (later tables replace earlier ones;
/// they do not stack). For every header file that annotation must
///
/// - name the file by EXACT path (a glob would also cover files that are not
///   derived, and keep matching after a derived file is renamed),
/// - be `precedence = "aggregate"` (so the file's own SPDX header still
///   counts, rather than being overridden), and
/// - list at least one holder that is not `DoubleGate`: the upstream holder the
///   header discloses (Mesen2's "Sour et al.", `TriCNES`, puNES, ...), and
/// - ALSO list a `DoubleGate` holder. The `.rs` files carry no in-file
///   copyright line (only the SPDX licence header), so the annotation is the
///   only place the project's own copyright in a derived file is recorded; an
///   `aggregate` entry naming the upstream holder alone would silently drop it
///   (T-REUSE-FOLLOWUPS item 1, from the PR #664 review).
///
/// `REUSE.toml`'s default labels every file under `crates/` as `DoubleGate`'s
/// work, so without this a new `// Provenance:` file left out of REUSE.toml, an
/// annotation trimmed to `DoubleGate` alone, or a later table matching the same
/// file would each pass `reuse lint` while the REUSE record dropped the upstream
/// copyright (Antigravity and `CodeRabbit` on PR #664).
#[test]
fn every_provenance_header_keeps_its_upstream_holder_in_reuse_toml() {
    let root = workspace_root();
    let headers = files_with_header(&root);
    assert!(
        headers.len() > 20,
        "found only {} `// Provenance:` files; the scan is wrong",
        headers.len()
    );
    let annotations = reuse_annotations(&root);
    let mut problems = Vec::new();
    for file in &headers {
        let effective = annotations
            .iter()
            .rev()
            .find(|a| a.paths.iter().any(|p| reuse_glob_matches(p, file)));
        let Some(a) = effective else {
            problems.push(format!("{file}: no REUSE.toml annotation matches it"));
            continue;
        };
        if !a.paths.iter().any(|p| p == file) {
            problems.push(format!(
                "{file}: the annotation REUSE applies matches it only by a glob ({:?}); \
                 give it an exact-path `aggregate` annotation",
                a.paths
            ));
            continue;
        }
        if a.precedence.as_deref() != Some("aggregate") {
            problems.push(format!(
                "{file}: the annotation REUSE applies has precedence {:?}, not \"aggregate\"",
                a.precedence
            ));
        }
        if !a.holders.iter().any(|h| !is_first_party(h)) {
            problems.push(format!(
                "{file}: the annotation REUSE applies names no upstream holder ({:?}); \
                 copy the holder from NOTICE",
                a.holders
            ));
        }
        if !a.holders.iter().any(|h| is_first_party(h)) {
            problems.push(format!(
                "{file}: the annotation REUSE applies names no DoubleGate holder ({:?}); \
                 the file has no in-file copyright line, so the project's own copyright \
                 is lost -- add \"2025-2026 DoubleGate\"",
                a.holders
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "REUSE.toml does not keep these `// Provenance:` files' upstream copyright:\n  {}",
        problems.join("\n  ")
    );
}

/// Non-GPL licences an upstream of a derived file can carry. A GPL-2.0-or-later
/// or GPL-3.0-or-later upstream is carried under the project's
/// GPL-3.0-or-later and needs no term of its own in the expression.
const NON_GPL_UPSTREAM_LICENCES: &[&str] = &[
    "MIT",
    "ISC",
    "LGPL-2.1-or-later",
    "LGPL-2.1-only",
    "LGPL-3.0-or-later",
    "LGPL-3.0-only",
    "MPL-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "Apache-2.0",
    "Zlib",
    "0BSD",
    "BSL-1.0",
];

/// The upstream licences a `SPDX-FileComment` names, in the form section 3 of
/// `REUSE.toml` uses: a parenthesised group that STARTS with the identifier,
/// right after the upstream's name ("`blip_buf` (LGPL-2.1-or-later,
/// GPLv3-compatible)", "emu2413 v1.5.9 (MIT)"). Only the first token of a
/// group counts: prose inside parentheses that merely mentions a licence
/// (`palette_gen.rs`'s "(the BSD-2 and Apache-2.0 texts in it cover bundled
/// third-party components)", which says ares's own code is NOT under them)
/// is not an upstream licence.
fn parenthesised_licences(comment: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = comment;
    while let Some(open) = rest.find('(') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(')') else { break };
        // `trim_start`: "( MIT )" names MIT too; `;` and `/` end the token as
        // `,` does, so "(MIT; see NOTICE)" is read as MIT, not "MIT;" (v3.7.4
        // audit of #697's final Antigravity round).
        let first = after[..close]
            .trim_start()
            .split(|c: char| matches!(c, ',' | ';' | '/') || c.is_whitespace())
            .next()
            .unwrap_or("");
        if NON_GPL_UPSTREAM_LICENCES.contains(&first) {
            out.push(first);
        }
        rest = &after[close + 1..];
    }
    out
}

#[test]
fn parenthesised_licences_reads_the_comment_forms_in_use() {
    assert_eq!(
        parenthesised_licences("derived from blip_buf (LGPL-2.1-or-later, GPLv3-compatible)"),
        ["LGPL-2.1-or-later"]
    );
    assert_eq!(
        parenthesised_licences("Mesen2 (GPL-3.0-or-later) and TriCNES (MIT)"),
        ["MIT"]
    );
    assert_eq!(parenthesised_licences("foo ( MIT )"), ["MIT"]);
    assert_eq!(parenthesised_licences("foo (MIT; see NOTICE)"), ["MIT"]);
    assert_eq!(parenthesised_licences("foo (ISC/2-clause)"), ["ISC"]);
    let none: [&str; 0] = [];
    assert_eq!(parenthesised_licences("puNES (GPL-2.0-or-later)"), none);
    assert_eq!(
        parenthesised_licences("ares (the BSD-2 and Apache-2.0 texts in it cover bundled code)"),
        none
    );
}

/// The licence-expression convention of `REUSE.toml` section 3 (T-REUSE-FOLLOWUPS
/// item 3): the expression of a derived file names every licence whose terms
/// still bind it. A GPL upstream folds into GPL-3.0-or-later; any other
/// upstream licence is added with `AND` (`GPL-3.0-or-later AND MIT`, `... AND ISC`,
/// `... AND LGPL-2.1-or-later`). Before 2026-12-09 only `palette_gen.rs`
/// followed this, while the MIT- and LGPL-derived files named their upstream
/// licence in the comment alone, so `reuse spdx` reported them as plain GPL.
#[test]
fn every_derived_file_names_its_non_gpl_upstream_licence_in_its_expression() {
    let root = workspace_root();
    let headers = files_with_header(&root);
    let annotations = reuse_annotations(&root);
    let mut problems = Vec::new();
    let mut checked = 0;
    for file in &headers {
        let Some(a) = annotations
            .iter()
            .rev()
            .find(|a| a.paths.iter().any(|p| reuse_glob_matches(p, file)))
        else {
            continue; // reported by the holder audit above
        };
        let expr = a.licence.as_deref().unwrap_or("");
        let terms: Vec<&str> = expr.split(" AND ").map(str::trim).collect();
        for lic in parenthesised_licences(a.comment.as_deref().unwrap_or("")) {
            checked += 1;
            // Both halves: the project's own licence AND the upstream's. An
            // expression of the upstream licence alone (`"MIT"`) passed this
            // check until the v3.7.4 audit of #697's final Antigravity round.
            if !terms.contains(&lic) || !terms.contains(&"GPL-3.0-or-later") {
                problems.push(format!(
                    "{file}: SPDX-FileComment names the upstream licence {lic}, but the \
                     expression is {expr:?}; write \"GPL-3.0-or-later AND {lic}\""
                ));
            }
        }
    }
    assert!(
        // Six are in use (measured in the v3.7.4 audit); `>= 5` let one drop
        // out unnoticed.
        checked >= 6,
        "only {checked} non-GPL upstream licences found in the derived files' comments; \
         the parser is wrong"
    );
    assert!(
        problems.is_empty(),
        "derived files whose REUSE licence expression omits a non-GPL upstream licence:\n  {}",
        problems.join("\n  ")
    );
}

/// Every exact path a `REUSE.toml` annotation names still exists. A renamed or
/// removed file otherwise leaves a dead entry, and a file that later takes the
/// old name silently inherits a label written for something else (Antigravity
/// on PR #664). It must be a FILE: a non-glob path names a file in REUSE, so a
/// directory written without its `/**` matches nothing. Globs are not checked:
/// matching nothing is how a guarded directory starts out.
#[test]
fn every_exact_reuse_path_exists() {
    let root = workspace_root();
    let mut dead: Vec<String> = reuse_annotations(&root)
        .iter()
        .flat_map(|a| a.paths.iter())
        .filter(|p| !p.contains('*'))
        .filter(|p| !root.join(p).is_file())
        .cloned()
        .collect();
    dead.sort();
    dead.dedup();
    assert!(
        dead.is_empty(),
        "REUSE.toml names exact paths that are not files (renamed, removed, or a \
         directory missing its `/**`?):\n  {}",
        dead.join("\n  ")
    );
}

/// The SPDX line of a source file's header, if its first line is one.
fn spdx_line(root: &Path, file: &str) -> Option<String> {
    // In two pieces, so that `reuse lint` does not read this line as a licence.
    let tag = concat!("// SPDX-License", "-Identifier: ");
    let text = fs::read_to_string(root.join(file)).expect("read source");
    text.lines()
        .next()
        .and_then(|l| l.strip_prefix(tag))
        .map(str::to_owned)
}

/// ADR 0054 (2026-12-19): `GeraNES` is GPL-3.0-only, so a file whose header
/// credits it is GPL-3.0-only as a whole, in its SPDX line and in `REUSE.toml`,
/// and no other file says so. The 25 files are counted, because one that lost
/// both its credit and its licence would otherwise pass.
#[test]
fn every_geranes_derived_file_is_gpl_3_only() {
    let root = workspace_root();
    let annotations = reuse_annotations(&root);
    let mut files = Vec::new();
    rs_files(&root.join("crates"), &mut files);
    let mut credited = 0;
    let mut problems = Vec::new();
    for path in &files {
        let file = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let text = fs::read_to_string(path).expect("read source");
        let credit = text
            .lines()
            .take(8)
            .any(|l| l.starts_with("// Provenance:") && l.contains("GeraNES (GPL-3.0-only)"));
        let spdx = spdx_line(&root, &file);
        let recorded = annotations
            .iter()
            .rev()
            .find(|a| a.paths.iter().any(|p| reuse_glob_matches(p, &file)))
            .and_then(|a| a.licence.as_deref());
        let only =
            |l: Option<&str>| l.is_some_and(|l| l.split(" AND ").any(|t| t == "GPL-3.0-only"));
        if credit {
            credited += 1;
        }
        if only(spdx.as_deref()) != credit || only(recorded) != credit {
            problems.push(format!(
                "{file}: credits GeraNES: {credit}; SPDX line {spdx:?}; REUSE.toml {recorded:?}"
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "ADR 0054:\n  {}",
        problems.join("\n  ")
    );
    assert_eq!(
        credited, 25,
        "ADR 0054 credits GeraNES in 25 files; a rewrite the maintainer accepted lowers this"
    );
}

/// A crate that says "or later" neither contains nor links a GPL-3.0-only
/// file. Reads each manifest's own dependency tables, so a chain of crates is
/// covered link by link.
#[test]
fn no_crate_over_the_mappers_claims_or_later() {
    let root = workspace_root();
    let manifest = |dir: &str| -> toml::Table {
        let text = fs::read_to_string(root.join(dir).join("Cargo.toml")).expect("read a manifest");
        toml::from_str(&text).expect("a manifest parses")
    };
    let whole = manifest("")["workspace"]["package"]["license"]
        .as_str()
        .expect("a workspace licence")
        .to_owned();
    assert_eq!(whole, "GPL-3.0-only", "the whole is version 3 only");
    let mut licence = std::collections::BTreeMap::new();
    let mut deps = std::collections::BTreeMap::new();
    for entry in fs::read_dir(root.join("crates")).expect("crates/") {
        let name = entry.expect("an entry").file_name().into_string().unwrap();
        if !root.join("crates").join(&name).join("Cargo.toml").is_file() {
            continue;
        }
        let m = manifest(&format!("crates/{name}"));
        let own = m["package"]["license"]
            .as_str()
            .unwrap_or(&whole)
            .to_owned();
        let mut names = BTreeSet::new();
        let mut stack = vec![&m];
        while let Some(t) = stack.pop() {
            for (key, v) in t {
                let Some(v) = v.as_table() else { continue };
                if key.ends_with("dependencies") {
                    for (k, d) in v {
                        let real = d.get("package").and_then(toml::Value::as_str);
                        names.insert(real.unwrap_or(k).to_owned());
                    }
                } else if key == "target" || key.starts_with("cfg(") {
                    stack.push(v);
                }
            }
        }
        licence.insert(name.clone(), own);
        deps.insert(name, names);
    }
    assert_eq!(licence["rustynes-mappers"], "GPL-3.0-only");
    let bad: Vec<_> = licence
        .iter()
        .filter(|(_, l)| *l != "GPL-3.0-only")
        .flat_map(|(c, _)| deps[c].iter().map(move |d| (c, d)))
        .filter(|(_, d)| licence.get(*d).is_some_and(|l| l == "GPL-3.0-only"))
        .collect();
    assert!(
        bad.is_empty(),
        "\"or later\" crates over GPL-3.0-only ones: {bad:?}"
    );
}
