// SPDX-License-Identifier: GPL-3.0-or-later
//! The licence and the third-party notices, carried inside the core itself
//! (v3.7.4, `T-LIBRETRO-NOTICES`, plan KI-4).
//!
//! # Why the texts live in the binary
//!
//! Every other RustyNES build ships `LICENSE` and `NOTICE` beside the program:
//! the desktop archives (release.yml), the Android and iOS apps (from About),
//! and the web site. The libretro core is the exception, because it is not
//! packaged here. The libretro buildbot builds it from `.gitlab-ci.yml` with
//! libretro's shared ci-templates, which archive the core library and nothing
//! else, and RetroArch's core downloader delivers exactly that archive. Yet the
//! core contains the same derived code as every other build (MIT-licensed
//! TriCNES and emu2413, ISC-licensed ares, the GPL emulators `NOTICE` lists),
//! and those licences require their notice in every copy, as the GPL requires
//! its own text with the binary.
//!
//! So the core carries both texts. Each is exported as a NUL-terminated byte
//! array under an unmangled name, `rustynes_license_text` and
//! `rustynes_notice_text`. In a `cdylib` (the desktop and Android cores) an
//! exported symbol is in the dynamic symbol table, so the linker keeps it:
//! `strings rustynes_libretro.so` shows the texts, and any program can read
//! them by symbol. A `staticlib` (the iOS / tvOS / console cores) is linked
//! into the frontend, where `#[used]` alone does not stop a section-GC link
//! from dropping an unreferenced static; there the guarantee comes from
//! [`startup_line`], which reads both statics through `black_box` and is
//! called from `on_set_environment`, so the texts are kept wherever the core
//! is. The core names them, with their published URLs, in the frontend's log
//! once, as soon as the log interface is known.
//!
//! The bytes come from the repository-root files through `include_bytes!`, so
//! there is no second copy to drift: a build is always carrying the `LICENSE`
//! and `NOTICE` of the tree it was built from. A unit test re-reads both files
//! at test time and compares them byte for byte.
//!
//! Size: about 56 KB of read-only data in a core of several megabytes.
//!
//! # What this does not cover
//!
//! The buildbot's archive layout and libretro's documentation page belong to
//! libretro, outside this repository. Changing either is a submission that
//! goes to the maintainer first (plan KI-4); see
//! `docs/libretro/UPSTREAM_SYNC.md`.

/// The repository-root `LICENSE` (the GNU GPL, version 3).
const LICENSE: &[u8] = include_bytes!("../../../LICENSE");
/// The repository-root `NOTICE` (copyright, derivation and third-party notices).
const NOTICE: &[u8] = include_bytes!("../../../NOTICE");

/// `text` followed by one NUL byte, as a fixed-size array (`N` must be
/// `text.len() + 1`; the statics below are typed so that it is).
const fn nul_terminated<const N: usize>(text: &[u8]) -> [u8; N] {
    assert!(N == text.len() + 1, "N must leave room for exactly one NUL");
    let mut out = [0u8; N];
    let mut i = 0;
    while i < text.len() {
        // An interior NUL would end the C string early, so a reader by symbol
        // would see a truncated licence. Refuse it at compile time.
        assert!(text[i] != 0, "LICENSE and NOTICE must contain no NUL byte");
        out[i] = text[i];
        i += 1;
    }
    out
}

/// The GPL text, NUL-terminated, exported as `rustynes_license_text`.
///
/// The C declaration is an array, not a pointer:
/// `extern const char rustynes_license_text[];` -- the symbol's address is
/// the first byte of the text (what `dlsym` returns), and the text ends at
/// its one NUL. `#[unsafe(no_mangle)]` keeps the name stable and exports it
/// from the `cdylib`; `#[used]` keeps it in the object file; [`startup_line`]
/// references it from live code for static links.
// The exported C name is the contract, so it stays lower case.
// SAFETY: `no_mangle` is unsafe because two exported items with one name
// are undefined behaviour at link time. `rustynes_license_text` is prefixed with the
// crate's name, is defined only here, and no other workspace crate linked
// into the core exports it; the value is an immutable byte array, so a C
// reader through the symbol can only read it.
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
#[used]
pub static rustynes_license_text: [u8; LICENSE.len() + 1] = nul_terminated(LICENSE);

/// The `NOTICE` text, NUL-terminated, exported as `rustynes_notice_text`:
/// `extern const char rustynes_notice_text[];`, as for
/// [`rustynes_license_text`].
// The exported C name is the contract, so it stays lower case.
// SAFETY: `no_mangle` is unsafe because two exported items with one name
// are undefined behaviour at link time. `rustynes_notice_text` is prefixed with the
// crate's name, is defined only here, and no other workspace crate linked
// into the core exports it; the value is an immutable byte array, so a C
// reader through the symbol can only read it.
#[allow(non_upper_case_globals)]
#[unsafe(no_mangle)]
#[used]
pub static rustynes_notice_text: [u8; NOTICE.len() + 1] = nul_terminated(NOTICE);

/// Where the two texts are published, for a reader without a symbol tool.
pub const LICENSE_URL: &str = "https://github.com/doublegate/RustyNES/blob/main/LICENSE";
/// See [`LICENSE_URL`].
pub const NOTICE_URL: &str = "https://github.com/doublegate/RustyNES/blob/main/NOTICE";

/// The start-up log line: the licence, the third-party licences, both
/// symbols, both published URLs and both texts' sizes.
///
/// The sizes are read through [`core::hint::black_box`], so the compiler
/// cannot fold them into constants and both statics stay referenced from
/// live code (`on_set_environment`). That is what keeps them in a static
/// link with section garbage collection, where `#[used]` is not enough.
#[must_use]
pub fn startup_line() -> String {
    // As slices: an array reference's `len()` is its type's constant, so
    // only a slice length read through `black_box` is a real read of each
    // static's address, which is what anchors the symbol in the link.
    let license = core::hint::black_box(rustynes_license_text.as_slice()).len() - 1;
    let notice = core::hint::black_box(rustynes_notice_text.as_slice()).len() - 1;
    format!(
        "RustyNES is free software under the GNU GPL, version 3, and contains \
         third-party code under the MIT and ISC licences. This core carries the licence \
         and the third-party notices as the symbols rustynes_license_text and \
         rustynes_notice_text; they are also published at {LICENSE_URL} and {NOTICE_URL} \
         (LICENSE {license} bytes, NOTICE {notice} bytes)."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root_file(name: &str) -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
    }

    /// The embedded texts are the repository-root files, byte for byte, read
    /// here at test time rather than through the same `include_bytes!`.
    #[test]
    fn embedded_texts_are_the_root_files_nul_terminated() {
        for (name, embedded) in [
            ("LICENSE", &rustynes_license_text[..]),
            ("NOTICE", &rustynes_notice_text[..]),
        ] {
            let file = root_file(name);
            let (last, body) = embedded.split_last().expect("non-empty");
            assert_eq!(*last, 0, "{name} must end in exactly one NUL");
            assert_eq!(body, &file[..], "the embedded {name} differs from the file");
            assert!(!body.contains(&0), "{name} has an interior NUL");
        }
    }

    /// Both texts are the ones their names claim, so a swap or an empty
    /// file cannot pass the byte comparison above by accident.
    #[test]
    fn embedded_texts_carry_the_licence_and_the_notices() {
        let license = std::str::from_utf8(&rustynes_license_text).unwrap();
        assert!(license.contains("GNU GENERAL PUBLIC LICENSE"));
        assert!(license.contains("Version 3, 29 June 2007"));
        let notice = std::str::from_utf8(&rustynes_notice_text).unwrap();
        for needle in [
            "GPL-3.0-only",
            "GeraNES",
            "TriCNES",
            "emu2413",
            "ares",
            "MIT",
            "ISC",
        ] {
            assert!(notice.contains(needle), "NOTICE lacks {needle:?}");
        }
    }

    /// The start-up line names both symbols and both URLs, and the URLs name
    /// files that exist at the repository root.
    #[test]
    fn startup_line_names_the_symbols_and_the_published_files() {
        let line = startup_line();
        assert!(line.ends_with(&format!(
            "(LICENSE {} bytes, NOTICE {} bytes).",
            root_file("LICENSE").len(),
            root_file("NOTICE").len()
        )));
        for needle in [
            "rustynes_license_text",
            "rustynes_notice_text",
            LICENSE_URL,
            NOTICE_URL,
        ] {
            assert!(line.contains(needle), "start-up line lacks {needle}");
        }
        for url in [LICENSE_URL, NOTICE_URL] {
            let name = url.rsplit('/').next().unwrap();
            let len = root_file(name).len();
            assert!(len > 0, "{name} is empty");
        }
    }
}
