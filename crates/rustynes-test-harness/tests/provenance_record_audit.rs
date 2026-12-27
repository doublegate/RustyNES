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
fn spdx_line(text: &str) -> Option<&str> {
    // In two pieces, so that `reuse lint` does not read this line as a licence.
    text.lines()
        .next()?
        .strip_prefix(concat!("// SPDX-License", "-Identifier: "))
}

/// The text of a source file's `// Provenance:` header, or nothing.
///
/// The rule is the one `header_text` in `scripts/provenance/citation_scan.py`
/// follows, and `header_cases.toml` beside it holds the cases both are tested on.
fn header_block(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines
        .iter()
        .take(8)
        .position(|l| l.starts_with("// Provenance:"))
    else {
        return String::new();
    };
    lines[start..]
        .iter()
        .map_while(|l| {
            if *l == "//" {
                Some("")
            } else {
                l.strip_prefix("// ")
            }
        })
        .map(|l| l.trim().trim_start_matches(['/', '#', '-', '!']).trim())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether an SPDX expression lets its file or crate be used under GPL version
/// 3 and no later one. `AND` binds to every term, so one GPL-3.0-only term is
/// enough; `OR` is a choice, so every branch must bind. `AND` is the tighter.
fn binds_to_v3_only(expr: &str) -> bool {
    fn any_of<'a>(t: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>) -> bool {
        let mut all = all_of(t);
        while t.next_if_eq(&"OR").is_some() {
            all &= all_of(t);
        }
        all
    }
    fn all_of<'a>(t: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>) -> bool {
        let mut any = term(t);
        while t.next_if_eq(&"AND").is_some() {
            any |= term(t);
        }
        any
    }
    fn term<'a>(t: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>) -> bool {
        let inner = match t.next() {
            Some("(") => {
                let v = any_of(t);
                assert_eq!(t.next(), Some(")"), "an unclosed parenthesis");
                v
            }
            Some(id) if !["AND", "OR", "WITH", ")"].contains(&id) => id == "GPL-3.0-only",
            _ => panic!("an SPDX expression ends where a licence belongs"),
        };
        if t.next_if_eq(&"WITH").is_some() {
            let exception = t.next();
            assert!(
                exception.is_some_and(|e| !["AND", "OR", "WITH", "(", ")"].contains(&e)),
                "WITH is not followed by an exception"
            );
        }
        inner
    }
    let spaced = expr.replace('(', " ( ").replace(')', " ) ");
    let mut tokens = spaced.split_whitespace().peekable();
    let v = any_of(&mut tokens);
    assert_eq!(
        tokens.next(),
        None,
        "cannot read the SPDX expression {expr:?}"
    );
    v
}

#[test]
fn spdx_expressions_bind_as_and_and_or_say() {
    for (expr, binds) in [
        ("GPL-3.0-only", true),
        ("GPL-3.0-or-later", false),
        ("GPL-3.0-only AND MIT", true),
        ("MIT AND GPL-3.0-only", true),
        ("GPL-3.0-only OR GPL-3.0-or-later", false),
        ("MIT OR GPL-3.0-only AND ISC", false),
        ("(MIT OR ISC) AND GPL-3.0-only", true),
        ("(MIT AND GPL-3.0-only) OR GPL-3.0-only", true),
        ("Apache-2.0 WITH LLVM-exception AND GPL-3.0-only", true),
    ] {
        assert_eq!(binds_to_v3_only(expr), binds, "{expr}");
    }
}

#[test]
fn a_malformed_spdx_expression_is_refused() {
    for expr in [
        "",
        "GPL-3.0-only WITH",
        "GPL-3.0-only WITH AND MIT",
        "GPL-3.0-only AND",
        "AND MIT",
        "(GPL-3.0-only",
        "GPL-3.0-only MIT",
    ] {
        assert!(
            std::panic::catch_unwind(|| binds_to_v3_only(expr)).is_err(),
            "{expr:?} was read"
        );
    }
}

#[test]
fn the_text_of_a_header() {
    let cases = fs::read_to_string(workspace_root().join("scripts/provenance/header_cases.toml"))
        .expect("read header_cases.toml");
    let cases: toml::Table = toml::from_str(&cases).expect("header_cases.toml parses");
    let cases = cases["case"].as_array().expect("[[case]] tables");
    assert!(cases.len() >= 11, "found only {} cases", cases.len());
    for case in cases {
        let field = |k: &str| case[k].as_str().expect("a string");
        assert_eq!(
            header_block(field("source")),
            field("header"),
            "{}",
            field("name")
        );
    }
}

/// What keeps `RustyNES` as a whole at GPL version 3, without "or later", as we read the
/// licences: whose work it is, and the licence it is here under. Removing an entry means
/// that nothing of it is left in `crates/`; adding one means telling every document below.
const HOLDS_THE_WHOLE_AT_V3: &[(&str, &str)] = &[
    ("GeraNES", "GPL-3.0-only"),
    ("libretro-database", "CC-BY-SA-4.0"),
];

/// Where that is explained. Each must have a paragraph with the phrase "hold(s) the whole
/// at version 3" that names every entry.
const SAY_WHAT_HOLDS_THE_WHOLE: &[&str] = &[
    "NOTICE",
    "README.md",
    "CONTRIBUTING.md",
    "docs/originality-and-provenance.md",
    "docs/adr/0054-the-geranes-ports-and-gpl-version-3-only.md",
    "docs/adr/0055-what-our-text-names-is-credited.md",
    "to-dos/ROADMAP.md",
];

#[test]
fn what_holds_the_whole_at_version_3_is_one_list() {
    let root = workspace_root();
    // `REUSE.toml` against the list, both ways.
    let mut found = BTreeSet::new();
    for a in reuse_annotations(&root) {
        let licence = a.licence.as_deref().unwrap_or("");
        let ours = a.paths.iter().any(|p| p.starts_with("crates/"));
        if !ours || !keeps_at_v3(licence) {
            continue;
        }
        let entry = HOLDS_THE_WHOLE_AT_V3
            .iter()
            .find(|(who, l)| *l == licence && a.holders.iter().any(|h| h.contains(who)));
        let (who, _) = entry.unwrap_or_else(|| {
            panic!(
                "{:?} ({licence}, {:?}) also keeps the whole at version 3; add it to the list",
                a.paths, a.holders
            )
        });
        found.insert(*who);
    }
    let listed: BTreeSet<&str> = HOLDS_THE_WHOLE_AT_V3.iter().map(|(who, _)| *who).collect();
    assert_eq!(found, listed, "REUSE.toml and the list");
    // The documents against the list.
    for doc in SAY_WHAT_HOLDS_THE_WHOLE {
        let text = fs::read_to_string(root.join(doc)).expect("read a document");
        let said: Vec<String> = text
            .split("\n\n")
            .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|p| {
                p.contains("hold the whole at version 3")
                    || p.contains("holds the whole at version 3")
            })
            .collect();
        assert!(!said.is_empty(), "{doc} does not say what holds the whole");
        for p in &said {
            for who in &listed {
                assert!(p.contains(who), "{doc} leaves out {who}: {p}");
            }
        }
    }
}

/// A vendored data table carries its own licence and holder, and not the project's
/// default beside them: whoever takes the table alone has it on those terms (ADR 0055,
/// review of #792). `override` is what keeps the catch-all out whatever the file says.
#[test]
fn vendored_tables_carry_only_their_own_licence() {
    let annotations = reuse_annotations(&workspace_root());
    let libretro = ["The libretro-database contributors", "2026 DoubleGate"].as_slice();
    for (file, licence, holders) in [
        (
            "crates/rustynes-frontend/src/genie_database_full.tsv",
            "CC-BY-SA-4.0",
            libretro,
        ),
        (
            "crates/rustynes-frontend/src/genie_database_headerless.tsv",
            "CC-BY-SA-4.0",
            libretro,
        ),
        (
            "crates/rustynes-gamedb/src/game_database.txt",
            "MIT",
            ["2021 Luke Petherbridge (TetaNES)"].as_slice(),
        ),
    ] {
        let a = annotations
            .iter()
            .rev()
            .find(|a| a.paths.iter().any(|p| reuse_glob_matches(p, file)))
            .expect("an annotation");
        assert_eq!(a.precedence.as_deref(), Some("override"), "{file}");
        assert_eq!(a.licence.as_deref(), Some(licence), "{file}");
        assert_eq!(a.holders, holders, "{file}");
    }
}

/// ADR 0054 and ADR 0055 (2026-12-19): `GeraNES` is GPL-3.0-only, so a file whose header
/// credits it is GPL-3.0-only as a whole, in its SPDX line and in `REUSE.toml`,
/// and no other file says so. The 47 files are counted, because one that lost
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
        let credit = header_block(&text).contains("GeraNES (GPL-3.0-only)");
        let spdx = spdx_line(&text);
        let recorded = annotations
            .iter()
            .rev()
            .find(|a| a.paths.iter().any(|p| reuse_glob_matches(p, &file)))
            .and_then(|a| a.licence.as_deref());
        let only = |l: Option<&str>| l.is_some_and(binds_to_v3_only);
        if credit {
            credited += 1;
        }
        if only(spdx) != credit || only(recorded) != credit {
            problems.push(format!(
                "{file}: credits GeraNES: {credit}; SPDX line {spdx:?}; REUSE.toml {recorded:?}"
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "ADR 0054, ADR 0055:\n  {}",
        problems.join("\n  ")
    );
    assert_eq!(
        credited, 47,
        "ADR 0054 credits GeraNES in 25 files and ADR 0055 in 22 more; a rewrite the maintainer \
         accepted lowers this"
    );
}

/// A crate as the licence audit needs it.
struct Crate {
    name: String,
    licence: String,
    deps: BTreeSet<String>,
    /// Its own files that keep it at version 3: `GPL-3.0-only`, or share-alike data.
    v3_only_files: Vec<String>,
}

/// Whether a file under this licence keeps the crate it is in at GPL version 3. CC BY-SA 4.0
/// does too, as we read it: it goes into a GPL work under version 3 only (ADR 0054's addendum).
fn keeps_at_v3(licence: &str) -> bool {
    binds_to_v3_only(licence) || licence.contains("CC-BY-SA")
}

/// The tracked files that `REUSE.toml` gives a licence of that kind. A data table has no SPDX line
/// of its own, so the source files' lines alone would miss it. The last annotation that matches a
/// file is the one that counts, as in `reuse`.
fn kept_at_v3_by_reuse<'a>(files: &'a [String], annotations: &[Annotation]) -> Vec<&'a str> {
    files
        .iter()
        .map(String::as_str)
        .filter(|f| {
            annotations
                .iter()
                .rev()
                .find(|a| a.paths.iter().any(|p| reuse_glob_matches(p, f)))
                .and_then(|a| a.licence.as_deref())
                .is_some_and(keeps_at_v3)
        })
        .collect()
}

/// Puts a file in the crate whose directory is nearest above it.
fn place(dirs: &[String], crates: &mut [Crate], file: &str) {
    let (at, _) = dirs
        .iter()
        .enumerate()
        .filter(|(_, d)| file.starts_with(d.as_str()))
        .max_by_key(|(_, d)| d.len())
        .unwrap_or_else(|| panic!("{file} is in no crate"));
    crates[at].v3_only_files.push(file.to_owned());
}

/// Reads one manifest. `workspace` is the root manifest, which a crate inherits
/// its licence and its dependencies' real names from.
fn read_crate(m: &toml::Table, workspace: &toml::Table) -> Crate {
    let package = &m["package"];
    let name = package["name"].as_str().expect("a package name").to_owned();
    let inherits =
        |v: &toml::Value| v.get("workspace").and_then(toml::Value::as_bool) == Some(true);
    let licence = match package.get("license") {
        Some(toml::Value::String(s)) => s.clone(),
        Some(v) if inherits(v) => workspace["workspace"]["package"]["license"]
            .as_str()
            .expect("a workspace licence")
            .to_owned(),
        other => panic!("{name}: no licence the audit can read ({other:?})"),
    };
    // The name a dependency table uses can be an alias: `package` has the real
    // one, in the crate's own entry or in the workspace's.
    let real = |key: &str, dep: &toml::Value| -> String {
        let shared = workspace
            .get("workspace")
            .and_then(|w| w.get("dependencies"))
            .and_then(|d| d.get(key));
        let renamed = |v: &toml::Value| v.get("package")?.as_str().map(str::to_owned);
        renamed(dep)
            .or_else(|| inherits(dep).then(|| shared.and_then(renamed)).flatten())
            .unwrap_or_else(|| key.to_owned())
    };
    // The top level, and every table under `[target]`: a `cfg(..)` or a triple.
    let targets = m
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|t| t.values().filter_map(toml::Value::as_table));
    let deps = std::iter::once(m)
        .chain(targets)
        .flat_map(|t| {
            ["dependencies", "dev-dependencies", "build-dependencies"]
                .into_iter()
                .filter_map(|k| t.get(k)?.as_table())
        })
        .flat_map(|d| d.iter().map(|(k, v)| real(k, v)))
        .collect();
    Crate {
        name,
        licence,
        deps,
        v3_only_files: Vec::new(),
    }
}

/// (crate, what it holds or links) pairs where a version-3-only file or
/// dependency sits in or under a crate that does not say so.
fn claims_too_much(crates: &[Crate]) -> Vec<(&str, &str)> {
    let v3_only = |name: &str| {
        crates
            .iter()
            .any(|c| c.name == name && binds_to_v3_only(&c.licence))
    };
    crates
        .iter()
        .filter(|c| !binds_to_v3_only(&c.licence))
        .flat_map(|c| {
            let linked = c.deps.iter().filter(|d| v3_only(d));
            c.v3_only_files
                .iter()
                .chain(linked)
                .map(move |what| (c.name.as_str(), what.as_str()))
        })
        .collect()
}

/// The audit below on planted manifests, one row a case. A gap found later is a
/// new row here. Every row has a crate `mappers` with the licence in the second
/// column, and a crate `over` with the manifest in the third.
#[test]
#[allow(clippy::too_many_lines)] // A table, meant to grow a row at a time.
fn every_way_a_crate_can_claim_too_much() {
    const V3: &str = "\"GPL-3.0-only\"";
    const LATER: &str = "license = \"GPL-3.0-or-later\"\n";
    const LINK: &str = "[dependencies]\nmappers = \"1\"";
    let workspace: toml::Table = toml::from_str(
        "[workspace.package]\nlicense = \"GPL-3.0-only\"\n\
         [workspace.dependencies]\nalias = { path = \"m\", package = \"mappers\" }\n",
    )
    .expect("a workspace");
    let linked = ["mappers"].as_slice();
    let fine: &[&str] = &[];
    for (case, mappers, over, files, reported) in [
        ("present", V3, format!("{LATER}{LINK}"), fine, linked),
        ("not linked", V3, LATER.to_owned(), fine, fine),
        (
            "says so itself",
            V3,
            format!("license = {V3}\n{LINK}"),
            fine,
            fine,
        ),
        (
            "inherits the licence of the whole",
            V3,
            format!("license = {{ workspace = true }}\n{LINK}"),
            fine,
            fine,
        ),
        (
            "the dependency inherits it",
            "{ workspace = true }",
            format!("{LATER}{LINK}"),
            fine,
            linked,
        ),
        (
            "compound licence below",
            "\"GPL-3.0-only AND MIT\"",
            format!("{LATER}{LINK}"),
            fine,
            linked,
        ),
        (
            "compound licence above",
            V3,
            format!("license = \"GPL-3.0-only AND MIT\"\n{LINK}"),
            fine,
            fine,
        ),
        (
            "a choice that includes or later",
            V3,
            format!("license = \"GPL-3.0-only OR GPL-3.0-or-later\"\n{LINK}"),
            fine,
            linked,
        ),
        (
            "permissive above",
            V3,
            format!("license = \"MIT\"\n{LINK}"),
            fine,
            linked,
        ),
        (
            "a target triple",
            V3,
            format!("{LATER}[target.wasm32-unknown-unknown.dependencies]\nmappers = \"1\""),
            fine,
            linked,
        ),
        (
            "a target cfg, build dependency",
            V3,
            format!("{LATER}[target.'cfg(unix)'.build-dependencies]\nmappers = \"1\""),
            fine,
            linked,
        ),
        (
            "renamed in the crate",
            V3,
            format!("{LATER}[dependencies]\nm = {{ path = \"../m\", package = \"mappers\" }}"),
            fine,
            linked,
        ),
        (
            "renamed in the workspace",
            V3,
            format!("{LATER}[dependencies]\nalias = {{ workspace = true }}"),
            fine,
            linked,
        ),
        (
            "a version 3 only file of its own",
            V3,
            LATER.to_owned(),
            &["src/a.rs"],
            &["src/a.rs"],
        ),
        (
            "such a file in a crate that says so",
            V3,
            format!("license = {V3}"),
            &["src/a.rs"],
            fine,
        ),
    ] {
        let read = |name: &str, body: &str| {
            let text = format!("[package]\nname = \"{name}\"\n{body}\n");
            read_crate(&toml::from_str(&text).expect("a manifest"), &workspace)
        };
        let mut over = read("over", &over);
        over.v3_only_files = files.iter().map(|f| (*f).to_owned()).collect();
        let crates = [read("mappers", &format!("license = {mappers}")), over];
        let want: Vec<_> = reported.iter().map(|r| ("over", *r)).collect();
        assert_eq!(claims_too_much(&crates), want, "{case}");
    }
}

/// Review of #792: with the `GeraNES` files rewritten, the source files alone would let the
/// frontend say "or later" while the share-alike Game Genie tables are still compiled into it.
#[test]
fn a_share_alike_table_alone_keeps_its_crate_at_version_3() {
    let annotations = reuse_annotations(&workspace_root());
    let files = [
        "crates/rustynes-frontend/src/genie_database_full.tsv",
        "crates/rustynes-frontend/src/genie_database_headerless.tsv",
        "crates/rustynes-gamedb/src/game_database.txt",
        "crates/rustynes-cpu/src/lib.rs",
    ]
    .map(str::to_owned);
    let kept = kept_at_v3_by_reuse(&files, &annotations);
    assert_eq!(kept, [files[0].as_str(), files[1].as_str()]);
    let read = |name: &str| {
        let text = format!("[package]\nname = \"{name}\"\nlicense = \"GPL-3.0-or-later\"\n");
        read_crate(
            &toml::from_str(&text).expect("a manifest"),
            &toml::Table::new(),
        )
    };
    let dirs = ["crates/rustynes-frontend/", "crates/rustynes-cpu/"].map(str::to_owned);
    let mut crates = [read("rustynes-frontend"), read("rustynes-cpu")];
    for file in kept {
        place(&dirs, &mut crates, file);
    }
    let bad = claims_too_much(&crates);
    assert_eq!(bad.len(), 2, "{bad:?}");
    assert!(
        bad.iter().all(|(who, _)| *who == "rustynes-frontend"),
        "{bad:?}"
    );
}

/// Paths git tracks, as `git ls-files` prints them.
fn tracked(root: &Path, pattern: &str) -> Vec<String> {
    let out = std::process::Command::new("git")
        .current_dir(root)
        .args(["ls-files", "--", pattern])
        .output()
        .expect("run git");
    assert!(out.status.success(), "git ls-files {pattern}: {out:?}");
    let list = String::from_utf8(out.stdout).expect("UTF-8 paths");
    list.lines().map(str::to_owned).collect()
}

/// A crate that says "or later" neither contains nor links a file that keeps it at
/// version 3. Reads every manifest we track, in and out of the workspace, so a chain
/// of crates is covered link by link, and puts each such source file in the
/// crate whose directory is nearest above it.
#[test]
fn no_crate_over_the_mappers_claims_or_later() {
    let root = workspace_root();
    let manifest = |path: &str| -> toml::Table {
        let text = fs::read_to_string(root.join(path)).expect("read a manifest");
        toml::from_str(&text).expect("a manifest parses")
    };
    let workspace = manifest("Cargo.toml");
    let (dirs, mut crates): (Vec<String>, Vec<Crate>) = tracked(&root, "*Cargo.toml")
        .into_iter()
        // The root manifest has no package; `vendor/` is other people's, under their licences.
        .filter(|p| p != "Cargo.toml" && !p.starts_with("vendor/"))
        .map(|p| {
            let dir = p
                .strip_suffix("Cargo.toml")
                .expect("the pattern")
                .to_owned();
            let read = read_crate(&manifest(&p), &workspace);
            (dir, read)
        })
        .unzip();
    let mut placed = 0;
    for file in tracked(&root, "*.rs") {
        let text = fs::read_to_string(root.join(&file)).expect("read source");
        if !spdx_line(&text).is_some_and(binds_to_v3_only) {
            continue;
        }
        place(&dirs, &mut crates, &file);
        placed += 1;
    }
    assert_eq!(placed, 47, "the files ADR 0054 and ADR 0055 name");
    // The files whose licence only `REUSE.toml` states. Today that adds the two Game Genie tables.
    let annotations = reuse_annotations(&root);
    let in_crates = tracked(&root, "crates/");
    let mut data = 0;
    for file in kept_at_v3_by_reuse(&in_crates, &annotations) {
        if !crates
            .iter()
            .any(|c| c.v3_only_files.iter().any(|f| f == file))
        {
            place(&dirs, &mut crates, file);
            data += 1;
        }
    }
    assert_eq!(data, 2, "the share-alike tables ADR 0055 names");
    let whole = workspace["workspace"]["package"]["license"].as_str();
    assert_eq!(whole, Some("GPL-3.0-only"), "the whole is version 3 only");
    let bad = claims_too_much(&crates);
    assert!(
        bad.is_empty(),
        "\"or later\" crates over code or data that is version 3 only: {bad:?}"
    );
    // The seven ADR 0054 names, and no other.
    let later: BTreeSet<&str> = crates
        .iter()
        .filter(|c| !binds_to_v3_only(&c.licence))
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(
        later,
        BTreeSet::from([
            "rustynes-apu",
            "rustynes-cheevos",
            "rustynes-cpu",
            "rustynes-gfx-shaders",
            "rustynes-hdpack",
            "rustynes-ppu",
            "rustynes-ra",
        ])
    );
}
