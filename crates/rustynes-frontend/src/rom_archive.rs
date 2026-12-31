//! v3.6.0 — a ROM inside a `.zip` archive, for every frontend.
//!
//! The desktop has opened ROMs straight out of `.zip` archives since v1.2.0
//! (Workstream B), and until v3.6.0 that code lived in `app.rs` behind
//! `cfg(not(target_arch = "wasm32"))`, with the `zip` crate in the native-only
//! dependency table, on the reasoning that "the wasm load path receives raw
//! bytes from the browser file picker, so it never needs zip". It does: the
//! bytes are whatever file the user picked, and a dump kept zipped (the usual
//! way ROM sets are kept) reached `Nes::from_rom` as an archive and failed to
//! parse, while the picker's `accept` list did not even offer it. The browser
//! builds now unpack it here, and so does the desktop, through the same code.
//!
//! The browser has no file name to go on once a `FileReader` has finished
//! (the bytes arrive alone), so an archive is recognised by its signature
//! ([`is_zip`]) rather than its extension; the desktop keeps keying on the
//! `.zip` extension it has always used.
//!
//! The `zip` crate is built with `default-features = false` and `deflate`
//! only: stored and deflated entries, which is what ROM archives use, through
//! the pure-Rust `miniz_oxide` backend (no C, so it builds for wasm32 as it
//! does natively), and none of the AES / zstd / bzip2 extras.

use std::io::Read as _;

/// The largest archive entry this unpacks: 64 MiB.
///
/// The same bound `bounded_read` applies to a bare file. NES images are at most a few MiB, so
/// anything larger is a corrupt archive or a zip bomb. Both the entry's
/// DECLARED size and the bytes actually read are held to it, since the
/// declared size can lie (Gemini security-high + Copilot, PR #74).
pub const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

/// The most `extract_rom` reserves up front on the archive's word: 4 MiB, above
/// the largest licensed NES cartridge (1 MiB PRG + 1 MiB CHR) and any FDS image.
const RESERVE_HINT_BYTES: u64 = 4 * 1024 * 1024;

/// How much to reserve for an entry whose header claims `claimed` bytes.
fn reserve_hint(claimed: u64) -> usize {
    usize::try_from(claimed.min(RESERVE_HINT_BYTES)).unwrap_or(0)
}

/// The entry extensions the desktop loads from an archive.
pub const DESKTOP_ROM_EXTENSIONS: &[&str] = &["nes", "fds", "qd", "nsf", "nsfe", "unf", "unif"];

/// The entry extensions the browser builds load from an archive: the desktop's less music.
///
/// The page's file picker and `drop_route::is_rom_name` leave it out too. A music file that is
/// picked by itself all the same plays (`app::console_to_start`, v3.8.3).
pub const WEB_ROM_EXTENSIONS: &[&str] = &["nes", "fds", "qd", "unf", "unif"];

/// Whether `bytes` begin like a ZIP archive.
///
/// That is, with a local-file header (`PK\x03\x04`) or the
/// end-of-central-directory record an empty archive consists of
/// (`PK\x05\x06`). No NES, FDS, NSF or UNIF image begins with either: their
/// magics are `NES\x1A`, `FDS\x1A` / `\x01*NINTENDO-HVC*`, `NESM\x1A` and
/// `UNIF`.
#[must_use]
pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

/// Extract the first ROM entry of a `.zip` archive.
///
/// The first entry whose extension is one of `extensions` (case-insensitive),
/// as its base file name and bytes. `None` if the archive is unreadable, holds no such entry, or the entry is
/// larger than [`MAX_ENTRY_BYTES`].
#[must_use]
pub fn extract_rom(zip_bytes: &[u8], extensions: &[&str]) -> Option<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).ok()?;
    let idx = (0..archive.len()).find(|&i| {
        // zip 9: an entry whose name decodes as neither UTF-8 nor CP437 is
        // skipped, the same as an entry that cannot be read at all.
        archive.by_index(i).is_ok_and(|f| {
            f.name().is_ok_and(|n| {
                std::path::Path::new(n.as_ref())
                    .extension()
                    .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
            })
        })
    })?;
    let file = archive.by_index(idx).ok()?;
    if file.size() > MAX_ENTRY_BYTES {
        return None;
    }
    let name = file
        .name()
        .ok()
        .and_then(|n| {
            std::path::Path::new(n.as_ref())
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "rom".to_string());
    // `size()` is the archive's own claim, so it bounds nothing. The check
    // above already refuses a claim past the entry limit, so capping the
    // reservation at that limit (the first version of this fix) changed
    // nothing: a few-byte archive claiming 64 MiB still reserved 64 MiB before
    // a byte was inflated (Antigravity on #631 and again on #654). The hint is
    // capped at `RESERVE_HINT_BYTES`, larger than any real NES ROM, and the
    // vector grows past it only as bytes actually arrive.
    let mut out = Vec::with_capacity(reserve_hint(file.size()));
    file.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut out).ok()?;
    if out.len() as u64 > MAX_ENTRY_BYTES {
        return None;
    }
    Some((name, out))
}

/// Unpack a picked or dropped file for the browser load paths.
///
/// `bytes` unchanged if they are not an archive, else the archive's first [`WEB_ROM_EXTENSIONS`] entry. The `Ok` carries
/// the entry's name when one was extracted, for the log; the `Err` is a
/// message fit to show the user.
///
/// # Errors
///
/// An archive with no loadable image in it, or one that cannot be read.
pub fn unpack_for_web(bytes: Vec<u8>) -> Result<(Vec<u8>, Option<String>), String> {
    if !is_zip(&bytes) {
        return Ok((bytes, None));
    }
    extract_rom(&bytes, WEB_ROM_EXTENSIONS)
        .map(|(name, rom)| (rom, Some(name)))
        .ok_or_else(|| {
            "No .nes, .fds, .qd, .unf or .unif image found inside the .zip archive \
             (or the archive could not be read)"
                .to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v3.8.3: every kind of file the desktop opens is one it takes from an archive.
    #[test]
    fn a_zipped_nsfe_is_found() {
        let zip = archive(
            &[("notes.txt", b"x"), ("tune.nsfe", b"NSFE")],
            zip::CompressionMethod::Stored,
        );
        // A Quick Disk image too, on both hosts (v3.8.4).
        let disk = archive(&[("side.qd", b"\x01")], zip::CompressionMethod::Stored);
        for extensions in [DESKTOP_ROM_EXTENSIONS, WEB_ROM_EXTENSIONS] {
            assert_eq!(extract_rom(&disk, extensions).expect("found").0, "side.qd");
        }
        let (name, bytes) = extract_rom(&zip, DESKTOP_ROM_EXTENSIONS).expect("found");
        assert_eq!((name.as_str(), &bytes[..]), ("tune.nsfe", &b"NSFE"[..]));
    }
    use std::io::Write as _;

    /// A header's size claim reserves at most `RESERVE_HINT_BYTES` (Antigravity
    /// on #654): the first fix capped it at `MAX_ENTRY_BYTES`, which the early
    /// return had already enforced, so a 64 MiB claim still reserved 64 MiB.
    #[test]
    fn a_size_claim_reserves_at_most_the_hint() {
        assert_eq!(reserve_hint(40_976), 40_976, "an honest ROM-sized claim");
        let hint = usize::try_from(RESERVE_HINT_BYTES).unwrap();
        assert_eq!(reserve_hint(MAX_ENTRY_BYTES), hint);
        assert_eq!(reserve_hint(u64::MAX), hint);
    }

    fn archive(entries: &[(&str, &[u8])], method: zip::CompressionMethod) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default().compression_method(method);
            for (name, data) in entries {
                w.start_file(*name, opts).unwrap();
                w.write_all(data).unwrap();
            }
            w.finish().unwrap();
        }
        buf
    }

    const NES: &[u8] = b"NES\x1a\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00rest";

    #[test]
    fn a_deflated_entry_is_found_under_any_case_and_any_folder() {
        let zip = archive(
            &[("readme.txt", b"hi"), ("sets/Game (U).NES", NES)],
            zip::CompressionMethod::Deflated,
        );
        assert!(is_zip(&zip));
        let (name, rom) = extract_rom(&zip, WEB_ROM_EXTENSIONS).expect("entry");
        assert_eq!(name, "Game (U).NES");
        assert_eq!(rom, NES);
    }

    #[test]
    fn the_web_path_unpacks_an_archive_and_passes_a_bare_image_through() {
        let zip = archive(&[("g.nes", NES)], zip::CompressionMethod::Stored);
        let (rom, name) = unpack_for_web(zip).expect("unpacked");
        assert_eq!(rom, NES);
        assert_eq!(name.as_deref(), Some("g.nes"));
        let (rom, name) = unpack_for_web(NES.to_vec()).expect("bare");
        assert_eq!(rom, NES);
        assert_eq!(name, None, "a bare image is not an archive");
    }

    #[test]
    fn an_archive_without_a_loadable_image_is_an_error_not_a_bad_rom() {
        // An NSF only: the desktop takes it, the browser does not play NSF.
        let zip = archive(&[("tune.nsf", b"NESM\x1a")], zip::CompressionMethod::Stored);
        assert!(unpack_for_web(zip.clone()).is_err());
        assert!(extract_rom(&zip, DESKTOP_ROM_EXTENSIONS).is_some());
        // Not an archive at all past its signature.
        assert!(unpack_for_web(b"PK\x03\x04garbage".to_vec()).is_err());
    }

    #[test]
    fn no_rom_magic_looks_like_an_archive() {
        for magic in [
            &b"NES\x1a"[..],
            b"FDS\x1a",
            b"\x01*NINTENDO-HVC*",
            b"NESM\x1a",
            b"UNIF",
        ] {
            assert!(!is_zip(magic), "{magic:?}");
        }
        assert!(
            is_zip(b"PK\x05\x06"),
            "an empty archive is still an archive"
        );
    }
}
