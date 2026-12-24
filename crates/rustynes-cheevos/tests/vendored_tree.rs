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
    let mut out: Vec<(String, String)> = read_tree(&vendor().join("patches"))
        .into_iter()
        .map(|(name, bytes)| (name, String::from_utf8(bytes).unwrap()))
        .collect();
    out.sort();
    out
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

/// The start line of a hunk's new side: `@@ -a,b +c,d @@` gives `c`.
fn new_start(header: &str) -> Option<usize> {
    let new = header.split(' ').nth(2)?.strip_prefix('+')?;
    new.split(',').next()?.parse().ok()
}

/// Undo one patch (a `git diff` of whole-text changes) on `tree`.
fn undo(tree: &mut Tree, patch: &str) -> Result<(), String> {
    /// One hunk: where its new side starts, and its lines with their marks.
    struct Hunk<'a> {
        start: usize,
        lines: Vec<&'a str>,
    }
    let mut files: Vec<(&str, Vec<Hunk<'_>>)> = Vec::new();
    for line in patch.strip_suffix('\n').unwrap_or(patch).split('\n') {
        let in_file = files.last_mut();
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let (_, path) = rest.split_once(" b/").ok_or("a diff header")?;
            files.push((path, Vec::new()));
        } else if line.starts_with("@@ ") {
            let start = new_start(line).ok_or_else(|| format!("bad hunk: {line}"))?;
            in_file.ok_or("a hunk before any file")?.1.push(Hunk {
                start,
                lines: Vec::new(),
            });
        } else if let Some(hunk) = in_file.and_then(|(_, hunks)| hunks.last_mut()) {
            hunk.lines.push(line);
        } else if !["index ", "--- a/", "+++ b/"]
            .iter()
            .any(|p| line.starts_with(p))
        {
            // A rename, a new or a deleted file: none of the patches needs one.
            return Err(format!("unsupported patch line: {line}"));
        }
    }
    if files.is_empty() {
        return Err("the patch changes nothing".into());
    }

    for (path, hunks) in files {
        let bytes = tree.get(path).ok_or_else(|| format!("no file {path}"))?;
        let text: Vec<&[u8]> = bytes.split(|&b| b == b'\n').collect();
        let mut old: Vec<&[u8]> = Vec::new();
        let mut at = 0;
        for hunk in &hunks {
            let from = hunk.start.checked_sub(1).ok_or("a hunk at line 0")?;
            if from < at || from > text.len() {
                return Err(format!(
                    "{path}: a hunk at line {} is misplaced",
                    hunk.start
                ));
            }
            old.extend_from_slice(&text[at..from]);
            at = from;
            for line in &hunk.lines {
                let (mark, body) = line.split_at_checked(1).ok_or("an empty patch line")?;
                if matches!(mark, " " | "+") {
                    if text.get(at) != Some(&body.as_bytes()) {
                        return Err(format!("{path}:{}: expected {body:?}", at + 1));
                    }
                    at += 1;
                }
                match mark {
                    " " | "-" => old.push(body.as_bytes()),
                    "+" => {}
                    _ => return Err(format!("{path}: unsupported patch line: {line}")),
                }
            }
        }
        old.extend_from_slice(&text[at..]);
        let old = old.join(&b'\n');
        tree.insert(path.to_owned(), old);
    }
    Ok(())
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

/// Every patch is described in `PATCHES.md`, and every place it changed carries
/// its marker. The version the library reports is still the release's.
#[test]
fn every_patch_is_documented_and_marked() {
    let doc = std::fs::read_to_string(vendor().join("PATCHES.md")).unwrap();
    let tree = read_tree(&vendor().join("rcheevos"));
    for (name, text) in patches() {
        assert!(doc.contains(&name), "PATCHES.md does not describe {name}");
        let marker = format!("/* RustyNES patch {}: ", &name[..4]);
        let changed = text
            .lines()
            .filter_map(|l| l.strip_prefix("diff --git ")?.split_once(" b/"));
        for (_, path) in changed {
            assert!(
                String::from_utf8_lossy(&tree[path]).contains(&marker),
                "{path} has no {marker:?} comment"
            );
        }
    }
    let version = String::from_utf8_lossy(&tree["src/rc_version.h"]).into_owned();
    let mut parts = RELEASE.split('.');
    for name in ["MAJOR", "MINOR", "PATCH"] {
        let line = format!("#define RCHEEVOS_VERSION_{name} {}", parts.next().unwrap());
        assert!(version.contains(&line), "{line} not in rc_version.h");
    }
}
