//! The real FDS BIOS saves a file to a disk, and says whether it worked.
//!
//! A game saves through two BIOS calls, `AppendFile` ($E237) and `WriteFile`
//! ($E239). Both write the file, read it back and return an error number, 0 for
//! success (*FDS BIOS* on the `NESdev` Wiki). This test patches a small program
//! over a disk's own start-up code, which asks for one `WriteFile` and stores
//! the answer. Up to v3.7.5 the answer was $24, "File header block expected",
//! on every disk: the rewritten block missed the old one, which the BIOS then
//! read in its place.
//!
//! It needs the user's own BIOS and disk images, which are never committed:
//! `disksys.rom` and `*.fds` in `tests/roms/external/fds/` (or the BIOS at
//! `RUSTYNES_FDS_BIOS`). Without them it prints a notice and passes. Disks are
//! named by a checksum prefix.

#![cfg(feature = "test-roms")]

use std::path::{Path, PathBuf};

use rustynes_core::{Nes, rustynes_mappers::fds_crc32};

/// The header of the written file: number, name, load address $6000, then size,
/// type, source address and source type.
const NAME: &[u8; 8] = b"SAVETEST";

/// Where the program leaves the BIOS's answer, and the mark that says it did.
const ANSWER: u16 = 0x0700;
const DONE: u16 = 0x0701;

/// `disk` with its start-up code replaced by a call to `WriteFile`, or `None` if
/// its code leaves no room. `over` rewrites the last file at its own size, as a
/// save does; otherwise a 256-byte file goes after it.
fn patched(disk: &[u8], over: bool) -> Option<Vec<u8>> {
    let mut d = disk.to_vec();
    // Walk the first side's files for the one that holds the reset vector.
    let start = if d.starts_with(b"FDS\x1A") { 16 } else { 0 };
    let word = |d: &[u8], at: usize| usize::from(u16::from_le_bytes([d[at], d[at + 1]]));
    let (mut at, mut files, mut last) = (start + 58, 0u8, 0usize);
    let mut code = None;
    while d.get(at) == Some(&0x03) {
        let (load, len) = (word(&d, at + 11), word(&d, at + 13));
        if d[at + 15] == 0 && (load..load + len).contains(&0xDFFC) && len >= 0x400 {
            code = Some((load, at + 17));
        }
        last = len;
        files += 1;
        at += 17 + len;
    }
    let (load, data) = code?;
    let org = load + 0x100;
    let le = |v: usize| u16::try_from(v).expect("a 16-bit address").to_le_bytes();
    let (id, header, source) = (le(org + 0x40), le(org + 0x50), org + 0x80);
    let (number, size, from) = if over {
        (files - 1, last, 0x6000)
    } else {
        (files, 0x100, source)
    };
    let idle = le(org + 30);
    #[rustfmt::skip]
    let program = [
        0x78, 0xA2, 0xFF, 0x9A, // SEI, LDX #$FF, TXS
        0xA9, 0x00, 0x8D, 0x00, 0x20, 0x8D, 0x01, 0x20, // rendering and NMI off
        0x58, // CLI: the disk runs on IRQs
        0xA9, number, 0x20, 0x39, 0xE2, // LDA #number, JSR WriteFile
        id[0], id[1], header[0], header[1], // its two parameters
        0x8D, 0x00, 0x07, 0xA9, 0xA5, 0x8D, 0x01, 0x07, // the answer, the mark
        0x4C, idle[0], idle[1], // JMP *
    ];
    let at = data + 0x100;
    d[at..at + program.len()].copy_from_slice(&program);
    d[at + 0x40..at + 0x4A].fill(0xFF); // any disk
    let mut head = vec![0x77];
    head.extend_from_slice(NAME);
    for value in [0x6000, size] {
        head.extend_from_slice(&le(value));
    }
    head.push(0); // type: program
    head.extend_from_slice(&le(from));
    head.push(0); // from CPU memory
    d[at + 0x50..at + 0x50 + head.len()].copy_from_slice(&head);
    for (byte, value) in d[at + 0x80..at + 0x180].iter_mut().zip(0u8..) {
        *byte = value ^ 0x3C;
    }
    let vector = data + 0xDFFC - load;
    d[vector..vector + 2].copy_from_slice(&le(org));
    Some(d)
}

/// How often the written file's header stands in a disk image.
fn headers(image: &[u8]) -> usize {
    image
        .windows(11)
        .filter(|w| w[0] == 0x03 && w[2] == 0x77 && &w[3..] == NAME)
        .count()
}

/// Ask the BIOS to save on the disk at `path`: `None` if its code cannot be
/// patched, else whether the save worked, or what went wrong.
fn save_on(path: &Path, bios: &[u8], over: bool) -> Option<Result<(), String>> {
    let disk = std::fs::read(path).expect("a staged disk reads");
    let patched = patched(&disk, over)?;
    let what = format!("{:08x}, over the last file: {over}", fds_crc32(&disk));
    let mut nes = Nes::from_disk(&patched, bios).expect("the disk opens");
    let before = headers(&nes.disk_image_bytes());
    let mut frames = 0;
    while nes.peek(DONE) != 0xA5 && frames < 3600 {
        nes.run_frame();
        nes.drain_audio();
        frames += 1;
    }
    let answer = nes.peek(ANSWER);
    let kept = headers(&nes.disk_image_bytes()) - before;
    Some(if nes.peek(DONE) != 0xA5 {
        Err(format!("{what}: no answer"))
    } else if (answer, kept) == (0x00, 1) {
        Ok(())
    } else {
        Err(format!(
            "{what}: BIOS error ${answer:02X}, {kept} file(s) kept"
        ))
    })
}

#[test]
fn the_bios_saves_a_file_on_every_staged_disk() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/external/fds");
    let bios = std::env::var_os("RUSTYNES_FDS_BIOS")
        .map_or_else(|| dir.join("disksys.rom"), PathBuf::from);
    let (Ok(bios), Ok(entries)) = (std::fs::read(&bios), std::fs::read_dir(&dir)) else {
        eprintln!("SKIP the_bios_saves_a_file_on_every_staged_disk: no FDS BIOS or disks staged");
        return;
    };
    let mut disks: Vec<PathBuf> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("fds")))
        .collect();
    disks.sort();
    // Each disk once, half of them over the last file and half after it: a save
    // takes seconds.
    let disks: Vec<(PathBuf, bool)> = disks
        .into_iter()
        .zip([true, false].into_iter().cycle())
        .collect();
    let mut results: Vec<Result<(), String>> = Vec::new();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|worker| {
                let mine = disks.iter().skip(worker).step_by(4);
                let bios = &bios;
                scope.spawn(move || {
                    mine.filter_map(|(path, over)| save_on(path, bios, *over))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for worker in workers {
            results.extend(worker.join().expect("no panic"));
        }
    });
    eprintln!("{} saves", results.len());
    let failed: Vec<&String> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    assert!(
        failed.is_empty(),
        "{} of {}: {failed:#?}",
        failed.len(),
        results.len()
    );
}
