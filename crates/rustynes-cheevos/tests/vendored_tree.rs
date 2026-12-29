//! The vendored rcheevos is the official release plus exactly the patches in
//! `vendor/patches/`, and nothing else.
//!
//! `vendor/rcheevos/` holds the C sources as they are compiled, patches
//! included. To keep that auditable without a network, the test takes a copy in
//! memory, undoes every patch in reverse order, and compares what is left, file
//! by file, with the SHA-256 list of the release
//! (`vendor/rcheevos-v12.5.0.sha256`, made from the upstream tag; the command is
//! in `vendor/PATCHES.md`). An edit that no patch records, a patch that was
//! changed without the source, a missing file and an extra file all fail it.
//!
//! Undoing is strict: every line a patch touches or shows as context must be
//! exactly where the patch says. There is no fuzz and no offset search.

#![cfg(not(target_arch = "wasm32"))]

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The release the tree is based on. Also the name of the hash list.
const RELEASE: &str = "12.5.0";

/// Path below the vendored root (with `/`) to contents.
type Tree = BTreeMap<String, Vec<u8>>;

fn vendor() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor")
}

fn read_tree(root: &Path) -> Tree {
    fn walk(dir: &Path, prefix: &str, out: &mut Tree) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let path = format!("{prefix}{name}");
            if entry.file_type().unwrap().is_dir() {
                walk(&entry.path(), &format!("{path}/"), out);
            } else {
                out.insert(path, std::fs::read(entry.path()).unwrap());
            }
        }
    }
    let mut out = Tree::new();
    walk(root, "", &mut out);
    out
}

/// The patch files, in the order they were applied: `(name, text)`.
fn patches() -> Vec<(String, String)> {
    // A `BTreeMap`, so already sorted by name.
    read_tree(&vendor().join("patches"))
        .into_iter()
        .map(|(name, bytes)| (name, String::from_utf8(bytes).unwrap()))
        .collect()
}

/// The hash list: path to lower-case hex SHA-256.
fn release_hashes() -> BTreeMap<String, String> {
    let list = vendor().join(format!("rcheevos-v{RELEASE}.sha256"));
    std::fs::read_to_string(list)
        .unwrap()
        .lines()
        .map(|line| {
            let (hash, path) = line.split_once("  ").expect("`sha256sum` format");
            assert_eq!(hash.len(), 64, "{line}");
            (path.to_owned(), hash.to_owned())
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

/// One hunk of a patch: where it starts on each side, and its lines with their
/// marks.
struct Hunk<'a> {
    old_start: usize,
    new_start: usize,
    lines: Vec<&'a str>,
}

/// One side of a hunk header, `-502,6` or `+502,18`: its start and its length.
/// Git leaves out a length of 1.
fn side(text: &str, mark: char) -> Option<(usize, usize)> {
    let text = text.strip_prefix(mark)?;
    let (start, length) = text.split_once(',').unwrap_or((text, "1"));
    Some((start.parse().ok()?, length.parse().ok()?))
}

/// The hunks of a patch (a `git diff` of whole-text changes), by file. A hunk
/// whose body does not have the lengths its header declares is an error, as it
/// is to `git apply`.
fn parse(patch: &str) -> Result<Vec<(&str, Vec<Hunk<'_>>)>, String> {
    let mut files: Vec<(&str, Vec<Hunk<'_>>)> = Vec::new();
    let mut lines = patch.strip_suffix('\n').unwrap_or(patch).split('\n');
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let (_, path) = rest.split_once(" b/").ok_or("a diff header")?;
            files.push((path, Vec::new()));
        } else if line.starts_with("@@ ") {
            let mut fields = line.split(' ').skip(1);
            let old = fields.next().and_then(|s| side(s, '-'));
            let new = fields.next().and_then(|s| side(s, '+'));
            let (Some((old_start, mut old_left)), Some((new_start, mut new_left))) = (old, new)
            else {
                return Err(format!("bad hunk: {line}"));
            };
            let mut body = Vec::new();
            while old_left > 0 || new_left > 0 {
                let text = lines.next().unwrap_or_default();
                let (in_old, in_new) = match text.as_bytes().first() {
                    Some(b' ') => (1, 1),
                    Some(b'-') => (1, 0),
                    Some(b'+') => (0, 1),
                    _ => return Err(format!("shorter than its header: {line}")),
                };
                let wrong = || format!("not the lengths of its header: {line}");
                old_left = old_left.checked_sub(in_old).ok_or_else(wrong)?;
                new_left = new_left.checked_sub(in_new).ok_or_else(wrong)?;
                body.push(text);
            }
            files
                .last_mut()
                .ok_or("a hunk before any file")?
                .1
                .push(Hunk {
                    old_start,
                    new_start,
                    lines: body,
                });
        } else if !["index ", "--- a/", "+++ b/"]
            .iter()
            .any(|p| line.starts_with(p))
        {
            // A line more than a hunk's header declares, or a rename, a new or
            // a deleted file: none of the patches needs one.
            return Err(format!("unsupported patch line: {line}"));
        }
    }
    if files.is_empty() || files.iter().any(|(_, hunks)| hunks.is_empty()) {
        return Err("the patch, or a file in it, changes nothing".into());
    }
    Ok(files)
}

/// Undo one patch on `tree`.
fn undo(tree: &mut Tree, patch: &str) -> Result<(), String> {
    for (path, hunks) in parse(patch)? {
        let bytes = tree.get(path).ok_or_else(|| format!("no file {path}"))?;
        let text: Vec<&[u8]> = bytes.split(|&b| b == b'\n').collect();
        let mut old: Vec<&[u8]> = Vec::new();
        let mut at = 0;
        for hunk in &hunks {
            let from = hunk.new_start.checked_sub(1).ok_or("a hunk at line 0")?;
            if from < at || from > text.len() {
                return Err(format!(
                    "{path}: a hunk at line {} is misplaced",
                    hunk.new_start
                ));
            }
            old.extend_from_slice(&text[at..from]);
            at = from;
            if old.len() + 1 != hunk.old_start {
                return Err(format!(
                    "{path}: a hunk says it was at line {} and it was at {}",
                    hunk.old_start,
                    old.len() + 1
                ));
            }
            for line in &hunk.lines {
                let (mark, body) = line.split_at(1);
                if mark != "-" {
                    if text.get(at) != Some(&body.as_bytes()) {
                        return Err(format!("{path}:{}: expected {body:?}", at + 1));
                    }
                    at += 1;
                }
                if mark != "+" {
                    old.push(body.as_bytes());
                }
            }
        }
        old.extend_from_slice(&text[at..]);
        let old = old.join(&b'\n');
        tree.insert(path.to_owned(), old);
    }
    Ok(())
}

/// The hunks of patch `number` that do not add its marker comment.
fn unmarked(number: &str, patch: &str) -> Vec<String> {
    let marker = format!("/* RustyNES patch {number}: ");
    let mut out = Vec::new();
    for (path, hunks) in parse(patch).unwrap() {
        for hunk in hunks {
            let marked = |l: &&str| l.starts_with('+') && l.contains(&marker);
            if !hunk.lines.iter().any(marked) {
                out.push(format!("{number}: {path}:{} has no marker", hunk.new_start));
            }
        }
    }
    out
}

/// Undo `patches` on `tree` and describe every difference from the release.
fn audit(mut tree: Tree, patches: &[(String, String)]) -> Vec<String> {
    for (name, text) in patches.iter().rev() {
        if let Err(why) = undo(&mut tree, text) {
            return vec![format!("{name} does not undo cleanly: {why}")];
        }
    }
    let release = release_hashes();
    let mut wrong = Vec::new();
    for (path, bytes) in &tree {
        match release.get(path) {
            None => wrong.push(format!("{path} is not in the release list")),
            Some(hash) if *hash != hex(bytes) => {
                wrong.push(format!("{path} has a change that no patch records"));
            }
            Some(_) => {}
        }
    }
    wrong.extend(
        release
            .keys()
            .filter(|path| !tree.contains_key(*path))
            .map(|path| format!("{path} is missing")),
    );
    wrong
}

#[test]
fn the_vendored_tree_is_the_release_plus_the_recorded_patches() {
    let tree = read_tree(&vendor().join("rcheevos"));
    assert_eq!(audit(tree, &patches()), Vec::<String>::new());
}

/// The audit can fail: one changed byte, a missing file, an extra file, and a
/// patch left out are each reported.
#[test]
fn the_audit_sees_an_unrecorded_change() {
    let clean = read_tree(&vendor().join("rcheevos"));
    let patches = patches();

    let mut changed = clean.clone();
    let license = changed.get_mut("LICENSE").unwrap();
    license[0] ^= 1;
    assert_eq!(
        audit(changed, &patches),
        ["LICENSE has a change that no patch records"]
    );

    let mut missing = clean.clone();
    missing.remove("LICENSE");
    assert_eq!(audit(missing, &patches), ["LICENSE is missing"]);

    let mut extra = clean.clone();
    extra.insert("src/new.c".into(), Vec::new());
    assert_eq!(
        audit(extra, &patches),
        ["src/new.c is not in the release list"]
    );

    for left_out in 0..patches.len() {
        let mut fewer = patches.clone();
        fewer.remove(left_out);
        assert!(
            !audit(clean.clone(), &fewer).is_empty(),
            "nothing noticed that {} is missing",
            patches[left_out].0
        );
    }
}

/// A patch that `git apply` would call corrupt is refused, although undoing it
/// by its text alone gives the right bytes: a length or a start in a hunk's
/// header that does not match its body.
#[test]
fn the_audit_sees_a_wrong_hunk_header() {
    let clean = read_tree(&vendor().join("rcheevos"));
    let patches = patches();
    let (last, text) = patches.last().expect("a patch");
    let header = text.lines().find(|l| l.starts_with("@@ ")).unwrap();
    let mut fields = header.split(' ').skip(1);
    let (old_start, old_len) = side(fields.next().unwrap(), '-').unwrap();
    let (new_start, new_len) = side(fields.next().unwrap(), '+').unwrap();

    for (what, forged) in [
        ("the same", (old_start, old_len, new_start, new_len)),
        ("new + 1", (old_start, old_len, new_start, new_len + 1)),
        ("new - 1", (old_start, old_len, new_start, new_len - 1)),
        ("old + 1", (old_start, old_len + 1, new_start, new_len)),
        ("old - 1", (old_start, old_len - 1, new_start, new_len)),
        ("start + 1", (old_start + 1, old_len, new_start, new_len)),
    ] {
        let (a, b, c, d) = forged;
        let (_, context) = header[3..].split_once("@@").unwrap();
        let line = format!("@@ -{a},{b} +{c},{d} @@{context}");
        let mut changed = patches.clone();
        changed.last_mut().unwrap().1 = text.replacen(header, &line, 1);
        let found = audit(clean.clone(), &changed);
        assert_eq!(
            found.is_empty(),
            what == "the same",
            "{last}, {what}: {found:?}"
        );
    }
}

/// Every hunk is looked at, not every file: taking the marker out of any one
/// hunk is reported for that hunk.
#[test]
fn a_hunk_without_its_marker_is_seen() {
    for (name, text) in patches() {
        let number = &name[..4];
        let marker = format!("/* RustyNES patch {number}: ");
        let hunks: usize = parse(&text).unwrap().iter().map(|(_, h)| h.len()).sum();
        // Blank out all the markers of one hunk at a time. The header lengths
        // stay right, because no line is added or removed.
        for left_out in 0..hunks {
            let mut hunk = None;
            let forged: Vec<String> = text
                .lines()
                .map(|line| {
                    if line.starts_with("@@ ") {
                        hunk = Some(hunk.map_or(0, |h| h + 1));
                    }
                    if hunk == Some(left_out) {
                        line.replace(&marker, "/* ")
                    } else {
                        line.to_owned()
                    }
                })
                .collect();
            let found = unmarked(number, &forged.join("\n"));
            assert_eq!(found.len(), 1, "{name}, hunk {left_out}: {found:?}");
        }
    }
}

/// A patch of ours names us as a holder in `REUSE.toml`, beside upstream, whose lines
/// stand around the change; a backported one names upstream alone (v3.8.3).
#[test]
fn our_own_patches_name_both_holders() {
    let doc = std::fs::read_to_string(vendor().join("PATCHES.md")).unwrap();
    let reuse = std::fs::read_to_string(vendor().join("../../../REUSE.toml")).unwrap();
    let ours: Vec<String> = patches()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| {
            let (_, section) = doc
                .split_once(&format!("### {name}"))
                .unwrap_or_else(|| panic!("PATCHES.md has no section {name}"));
            let section = section.split("\n### ").next().unwrap();
            section.contains("**Source:** RustyNES")
        })
        .collect();
    assert_ne!(ours.len(), 0, "PATCHES.md names no patch of ours");
    // The holders as the record has them: the quoted values of that key, on one line.
    let holders = |entry: &str| -> Vec<String> {
        let line = entry
            .lines()
            .find_map(|l| l.trim().strip_prefix("SPDX-FileCopyrightText"))
            .unwrap_or_default();
        line.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    };
    let listed: Vec<&str> = reuse
        .split("[[annotations]]")
        .filter(|entry| {
            let holders = holders(entry);
            entry.contains("vendor/patches/0")
                && ["RetroAchievements.org", "DoubleGate"]
                    .iter()
                    .all(|who| holders.iter().any(|h| h.ends_with(who)))
        })
        .flat_map(|entry| entry.split('"').filter(|s| s.contains("vendor/patches/0")))
        .map(|path| path.rsplit('/').next().unwrap())
        .collect();
    assert_eq!(listed, ours, "left: REUSE.toml, right: PATCHES.md");
}

/// Every patch is described in `PATCHES.md`, and every hunk of it adds its
/// marker. The version the library reports is still the release's.
#[test]
fn every_patch_is_documented_and_marked() {
    let doc = std::fs::read_to_string(vendor().join("PATCHES.md")).unwrap();
    let tree = read_tree(&vendor().join("rcheevos"));
    for (name, text) in patches() {
        assert!(doc.contains(&name), "PATCHES.md does not describe {name}");
        assert_eq!(unmarked(&name[..4], &text), Vec::<String>::new());
    }
    let version = String::from_utf8_lossy(&tree["src/rc_version.h"]).into_owned();
    let mut parts = RELEASE.split('.');
    for name in ["MAJOR", "MINOR", "PATCH"] {
        let line = format!("#define RCHEEVOS_VERSION_{name} {}", parts.next().unwrap());
        assert!(version.contains(&line), "{line} not in rc_version.h");
    }
}
