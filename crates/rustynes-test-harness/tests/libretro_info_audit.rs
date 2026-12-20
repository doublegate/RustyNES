//! Standing audit — the libretro `.info` metadata must not drift from the
//! workspace it describes.
//!
//! **Why this exists.** `RustyNES` was relicensed MIT/Apache-2.0 ->
//! GPL-3.0-or-later in v2.2.9 (ADR 0036) as a derivative work of GPL emulators.
//! The relicense propagated to `Cargo.toml`, `NOTICE`, `deny.toml`, the SPDX
//! headers, `docs/originality-and-provenance.md`, the README, and this repo's
//! own copy of `rustynes_libretro.info` — but the copy `RetroArch` actually reads
//! lives **upstream**, in `libretro/libretro-super`'s `dist/info/`, and nobody
//! updated it. For eleven days `RetroArch` told every user that a GPL-3.0-or-later
//! emulator was "MIT OR Apache-2.0".
//!
//! Nothing in the repo could have caught that, because nothing compared this
//! file against the workspace. This audit is that comparison. It cannot reach
//! into the upstream repo — no test can — but it guarantees the local file is
//! always correct, so a sync is a copy rather than a re-derivation, and it fails
//! loudly at the moment the workspace moves rather than eleven days later.
//!
//! Modelled on `snapshot_schema_audit.rs`, which exists for the same reason: a
//! field-vs-schema gap that no behavioural test could see.
//!
//! **License-token mapping.** libretro `.info` files do not use SPDX. They use
//! short tokens, and mark "or later" with a trailing `+` — `GPLv2+`, `LGPLv2.1+`
//! (verified against all 316 core info files in `libretro/libretro-super`:
//! `GPLv2` x100, `GPLv3` x64, `GPLv2+` x19, `GPLv3+` x5). So GPL-3.0-**or-later**
//! is `GPLv3+`; a bare `GPLv3` means GPL-3.0-only, which is what the project has
//! been since v3.8.0 (ADR 0054).

use std::path::{Path, PathBuf};

/// Workspace root, derived from this crate's manifest dir rather than the CWD
/// (which differs between `cargo test` and a direct binary invocation).
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/<crate>/ is two levels below the workspace root")
        .to_path_buf()
}

fn info_file() -> String {
    let p = workspace_root().join("crates/rustynes-libretro/rustynes_libretro.info");
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// Pull a `key = "value"` field out of the `.info` file.
fn field(info: &str, key: &str) -> String {
    info.lines()
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().trim_matches('"').to_owned())
        })
        .unwrap_or_else(|| panic!("`.info` has no `{key}` field"))
}

/// Pull a `key = "value"` out of the workspace `[workspace.package]` table.
///
/// Deliberately table-scoped rather than a first-match scan: the workspace
/// manifest carries `version`/`license` keys in more than one place, and the
/// first match is not necessarily the one that governs the crates. This is the
/// same trap the CI toolchain resolver hit when it matched the first `channel`
/// key anywhere in `rust-toolchain.toml`.
fn workspace_package_field(key: &str) -> String {
    let manifest = std::fs::read_to_string(workspace_root().join("Cargo.toml"))
        .expect("read workspace Cargo.toml");
    let mut in_table = false;
    for line in manifest.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_table = t == "[workspace.package]";
            continue;
        }
        if !in_table {
            continue;
        }
        if let Some((k, v)) = t.split_once('=')
            && k.trim() == key
        {
            return v.trim().trim_matches('"').to_owned();
        }
    }
    panic!("`[workspace.package]` has no `{key}` key");
}

/// SPDX identifier -> the libretro `.info` token that means the same thing.
fn libretro_license_token(spdx: &str) -> &'static str {
    match spdx {
        "GPL-3.0-or-later" => "GPLv3+",
        "GPL-3.0-only" => "GPLv3",
        "GPL-2.0-or-later" => "GPLv2+",
        "GPL-2.0-only" => "GPLv2",
        "MIT" => "MIT",
        other => panic!(
            "no libretro token mapping for SPDX `{other}`. RustyNES's license \
             changed and this audit was not taught the new mapping -- add it \
             here, then update `crates/rustynes-libretro/rustynes_libretro.info` \
             AND open a PR against `libretro/libretro-super`'s `dist/info/`, \
             which is the copy RetroArch actually reads."
        ),
    }
}

/// The `.info` license must state the workspace license, in libretro's dialect.
///
/// This is the assertion whose absence let `RetroArch` advertise the wrong license
/// for eleven days.
#[test]
fn libretro_info_license_matches_the_workspace_license() {
    let spdx = workspace_package_field("license");
    let expected = libretro_license_token(&spdx);
    let actual = field(&info_file(), "license");

    assert_eq!(
        actual, expected,
        "`rustynes_libretro.info` says license=\"{actual}\" but the workspace is \
         SPDX `{spdx}`, which is libretro token `{expected}`.\n\
         \n\
         NOTE: fixing the file in THIS repo is only half the job. RetroArch reads \
         `dist/info/rustynes_libretro.info` from `libretro/libretro-super`, not \
         from here -- see docs/libretro/UPSTREAM_SYNC.md."
    );
}

/// The advertised `display_version` must be the version this tree actually is.
///
/// A stale version here is how the upstream copy ended up claiming v2.2.1 long
/// after v2.3.x shipped.
#[test]
fn libretro_info_display_version_matches_the_workspace_version() {
    let version = workspace_package_field("version");
    let actual = field(&info_file(), "display_version");

    assert_eq!(
        actual,
        format!("v{version}"),
        "`rustynes_libretro.info` advertises display_version=\"{actual}\" but the \
         workspace is at {version}. Bump the `.info` in the same change as the \
         version, and re-sync `libretro/libretro-super`."
    );
}

/// The extension list the core advertises to the frontend, read out of the
/// core's own `retro_get_system_info` declaration.
///
/// Deliberately source-derived rather than a literal repeated here. A second
/// copy of a fact is not an audit of that fact — it is one more place to forget.
/// `rustynes-libretro` is `cdylib`+`staticlib` with no `rlib`, so this crate
/// cannot link it and read the value at runtime; parsing the declaration is the
/// available way to make the core, and not this file, the source of truth.
///
/// Panics rather than falling back if the declaration cannot be found, so a
/// refactor that moves it fails loudly instead of silently reducing this test to
/// the tautology it was written to replace.
fn core_declared_extensions() -> String {
    let src = std::fs::read_to_string(workspace_root().join("crates/rustynes-libretro/src/lib.rs"))
        .expect("read rustynes-libretro/src/lib.rs");

    let anchor = "valid_extensions:";
    let after = src
        .find(anchor)
        .map(|i| &src[i + anchor.len()..])
        .expect("`valid_extensions:` not found in rustynes-libretro/src/lib.rs -- the core's system-info declaration moved; update this audit to follow it");

    let open = after
        .find('"')
        .expect("no string literal after `valid_extensions:`");
    let rest = &after[open + 1..];
    let close = rest
        .find('"')
        .expect("unterminated string literal after `valid_extensions:`");
    rest[..close].to_owned()
}

/// `supported_extensions` must be exactly what the core will actually load.
///
/// `UPSTREAM_SYNC.md` already asked a human to diff these two lists on every
/// release. Asking a human to diff two lists is how the license drifted in the
/// first place, so this does it mechanically — and against the core itself
/// rather than against a copy of the answer.
#[test]
fn libretro_info_supported_extensions_are_the_ones_the_core_loads() {
    let declared = core_declared_extensions();
    let advertised = field(&info_file(), "supported_extensions");

    assert_eq!(
        advertised, declared,
        "`rustynes_libretro.info` advertises supported_extensions=\"{advertised}\" \
         but the core's `retro_get_system_info` declares \"{declared}\".\n\
         \n\
         RetroArch filters the file browser on the `.info` value, so a container \
         the core loads but the `.info` omits is invisible to users, and one the \
         `.info` claims but the core rejects fails at load. Fix whichever is \
         wrong, then re-sync `libretro/libretro-super`."
    );
}

/// The libretro core's source, for the source-derived checks below: every
/// module of the crate except the C-ABI test harness (`abi_tests.rs`, a fake
/// frontend whose handlers name the same commands). Since v3.6.0 the option
/// declarations live in `options.rs`, so `lib.rs` alone no longer holds them.
fn core_source() -> String {
    let dir = workspace_root().join("crates/rustynes-libretro/src");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("read rustynes-libretro/src")
        .map(|e| e.expect("a directory entry").path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "rs")
                && p.file_name().is_some_and(|n| n != "abi_tests.rs")
        })
        .collect();
    files.sort();
    assert!(
        files.iter().any(|p| p.ends_with("lib.rs")),
        "the crate root must be among the sources read"
    );
    files
        .iter()
        .map(|p| std::fs::read_to_string(p).expect("read a libretro source file"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Capability flags must say what the core does (libretro re-audit NL-04).
///
/// `UPSTREAM_SYNC.md` listed the capability flags as "assert by hand", and
/// by hand is how they drifted twice: `disk_control` was `false` for months
/// while the Disk Control interface was wired (fixed in v2.2.4), and
/// `core_options` was `false` from v2.8.1, when the Four Score option was
/// declared through `SET_VARIABLES`, until v2.9.0. Each flag here is derived
/// from the environment call that implements it, in the core's own source:
/// a flag is `"true"` exactly when the call is there.
#[test]
fn libretro_info_capability_flags_match_the_core() {
    let info = info_file();
    let src = core_source();
    for (flag, needles) in [
        (
            "core_options",
            &["set_variables(", "set_core_options_v2("][..],
        ),
        (
            "disk_control",
            &[
                "set_disk_control_interface(",
                "set_disk_control_ext_interface(",
            ][..],
        ),
        ("memory_descriptors", &["set_memory_maps("][..]),
        ("input_descriptors", &["set_input_descriptors("][..]),
    ] {
        let implemented = needles.iter().any(|n| src.contains(n));
        let advertised = field(&info, flag);
        assert_eq!(
            advertised,
            if implemented { "true" } else { "false" },
            "`rustynes_libretro.info` says {flag} = \"{advertised}\", but the core \
             {} ({needles:?}). Fix the `.info`; the upstream copy follows at the \
             next sync (docs/libretro/UPSTREAM_SYNC.md).",
            if implemented {
                "implements it"
            } else {
                "does not"
            }
        );
    }
}

/// The `description` must not advertise what the core no longer is (libretro
/// re-audit NL-04). v2.0.0 "Timebase" retired the lockstep scheduler at
/// PPU-dot resolution; `architecture.md` was corrected in v2.8.1 (L-3.5b),
/// and the `.info` went on saying it.
#[test]
fn libretro_info_description_names_no_retired_design() {
    let description = field(&info_file(), "description");
    for retired in ["lockstep", "PPU-dot resolution", "dot-lockstep"] {
        assert!(
            !description.contains(retired),
            "`rustynes_libretro.info` description still says \"{retired}\"; the \
             scheduler it describes was retired in v2.0.0 (ADR 0002 / ADR 0029)"
        );
    }
}

/// The core's own source must not describe the retired design either (v2.9.9
/// libretro re-audit NL-14). The `.info` and `docs/libretro/` were corrected
/// (NL-04, L-3.5b) while the crate's module doc and three comments went on
/// calling the scheduler "a lockstep master clock" / "the lockstep routine",
/// and four sites still called `vs_db` "SHA-keyed" after v2.9.8 re-keyed it
/// on the header-excluded identity first.
#[test]
fn libretro_source_names_no_retired_design() {
    let src = core_source();
    for retired in ["lockstep", "Lockstep", "SHA-keyed"] {
        let lines: Vec<usize> = src
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(retired))
            .map(|(n, _)| n + 1)
            .collect();
        assert!(
            lines.is_empty(),
            "crates/rustynes-libretro/src/lib.rs says \"{retired}\" on line(s) {lines:?}; \
             the lockstep scheduler was retired in v2.0.0 (ADR 0002 / ADR 0029) and \
             `vs_db` is keyed by the header-excluded identity first since v2.9.8"
        );
    }
}

/// The `notes` must tell a `RetroArch` user where the licence and the
/// third-party notices are (v3.7.4, `T-LIBRETRO-NOTICES`, plan KI-4).
///
/// The buildbot's core archive carries only the library, so the core embeds
/// both texts (`crates/rustynes-libretro/src/notices.rs`), and the `.info`
/// `notes` -- which `RetroArch` shows under Core Information -- names the
/// licence and links both files. The links must name files that exist at the
/// workspace root, and must be the URLs the core itself logs at start-up, so
/// the two pointers cannot disagree.
#[test]
fn libretro_info_notes_point_to_the_licence_and_the_notices() {
    let notes = field(&info_file(), "notes");
    let notices =
        std::fs::read_to_string(workspace_root().join("crates/rustynes-libretro/src/notices.rs"))
            .expect("read notices.rs");
    for file in ["LICENSE", "NOTICE"] {
        let url = format!("https://github.com/doublegate/RustyNES/blob/main/{file}");
        assert!(
            notes.contains(&url),
            "`rustynes_libretro.info` notes do not link {url}"
        );
        let constant = format!("pub const {file}_URL: &str = \"{url}\";");
        assert!(
            notices.lines().any(|l| l.trim() == constant),
            "notices.rs does not define `{constant}`: the .info and the core disagree"
        );
        assert!(
            workspace_root().join(file).is_file(),
            "{file} is linked from the .info but missing at the workspace root"
        );
    }
    assert!(
        notes.contains("GPL-3.0-only") && notes.contains("MIT") && notes.contains("ISC"),
        "the notes must name the core's licence and the third-party licences: {notes}"
    );
}
