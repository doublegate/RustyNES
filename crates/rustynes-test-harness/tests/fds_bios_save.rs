//! The real FDS BIOS saves a file to a disk, and says whether it worked.
//!
//! A game saves through two BIOS calls, `AppendFile` ($E237) and `WriteFile`
//! ($E239). Both write the file, read it back and return an error number, 0 for
//! success (*FDS BIOS* on the `NESdev` Wiki). This test patches a small program
//! over a disk's own start-up code, which asks for two `WriteFile` calls in a row
//! and stores the answers. Up to v3.7.5 the answer was $24, "File header block expected",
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

/// Where the program leaves the BIOS's two answers, and the mark that says it
/// did.
const ANSWERS: [u16; 2] = [0x0700, 0x0702];
const DONE: u16 = 0x0701;

/// `disk` with its start-up code replaced by two calls to `WriteFile` for one
/// file, or `None` if its code leaves no room. `over` rewrites the last file at
/// its own size, as a save does; otherwise a 256-byte file goes after it. The
/// flag says whether the disk still starts the program after that.
fn patched(disk: &[u8], over: bool) -> Option<(Vec<u8>, bool)> {
    let mut d = disk.to_vec();
    // Walk the first side's files for the one that holds the reset vector.
    let start = if d.starts_with(b"FDS\x1A") { 16 } else { 0 };
    let word = |d: &[u8], at: usize| usize::from(u16::from_le_bytes([d[at], d[at + 1]]));
    let (mut at, mut files, mut last) = (start + 58, 0u8, 0usize);
    let mut code = None;
    while d.get(at) == Some(&0x03) && at + 17 <= d.len() {
        let (load, len) = (word(&d, at + 11), word(&d, at + 13));
        // The program and its data take $0100-$027F of the file, below the vector.
        if d[at + 15] == 0 && load + 0x280 <= 0xDFFC && load + len >= 0xDFFE {
            code = Some((load, at + 17, files));
        }
        last = len;
        files = files.checked_add(1)?;
        at += 17 + len;
    }
    if at > d.len() {
        return None;
    }
    let (load, data, code_file) = code?;
    let starts_again = !over || code_file + 1 != files;
    let org = load + 0x100;
    let le = |v: usize| u16::try_from(v).expect("a 16-bit address").to_le_bytes();
    let (id, header, source) = (le(org + 0x40), le(org + 0x50), org + 0x80);
    let (number, size, from) = if over {
        (files - 1, last, 0x6000)
    } else {
        (files, 0x100, source)
    };
    let idle = le(org + 42);
    #[rustfmt::skip]
    let program = [
        0x78, 0xA2, 0xFF, 0x9A, // SEI, LDX #$FF, TXS
        0xA9, 0x00, 0x8D, 0x00, 0x20, 0x8D, 0x01, 0x20, // rendering and NMI off
        0x58, // CLI: the disk runs on IRQs
        0xA9, number, 0x20, 0x39, 0xE2, // LDA #number, JSR WriteFile
        id[0], id[1], header[0], header[1], // its two parameters
        0x8D, 0x00, 0x07, // the first answer
        0xA9, number, 0x20, 0x39, 0xE2, // and the same file again
        id[0], id[1], header[0], header[1],
        0x8D, 0x02, 0x07,
        0xA9, 0xA5, 0x8D, 0x01, 0x07, // the mark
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
    for (byte, value) in d[at + 0x80..at + 0x180].iter_mut().zip(0..=u8::MAX) {
        *byte = value ^ 0x3C;
    }
    let vector = data + 0xDFFC - load;
    d[vector..vector + 2].copy_from_slice(&le(org));
    Some((d, starts_again))
}

/// How often the written file's header stands in a disk image.
fn headers(image: &[u8]) -> usize {
    image
        .windows(11)
        .filter(|w| w[0] == 0x03 && w[2] == 0x77 && &w[3..] == NAME)
        .count()
}

/// Start `disk` and wait for its program: the saved image, or what went wrong.
fn run(disk: &[u8], bios: &[u8], files_before: usize) -> Result<Vec<u8>, String> {
    let mut nes = Nes::from_disk(disk, bios).expect("the disk opens");
    let mut frames = 0;
    while nes.peek(DONE) != 0xA5 {
        if frames == 7200 {
            return Err("no answer".into());
        }
        nes.run_frame();
        nes.drain_audio();
        frames += 1;
    }
    let answers = ANSWERS.map(|at| nes.peek(at));
    let image = nes.disk_image_bytes();
    let kept = headers(&image).saturating_sub(files_before);
    let refusal = nes.take_disk_save_refusal();
    if answers == [0x00, 0x00] && kept == 1 && refusal.is_none() {
        Ok(image)
    } else {
        Err(format!(
            "BIOS errors {answers:02X?}, {kept} file(s) kept, {refusal:?}"
        ))
    }
}

/// Ask the BIOS to save twice on the disk at `path`, and with `again` switch the
/// console off, start from the saved image and save twice more. `None` if its
/// code cannot be patched, else the number of starts, or what went wrong.
fn save_on(path: &Path, bios: &[u8], over: bool, again: bool) -> Option<Result<usize, String>> {
    let disk = std::fs::read(path).expect("a staged disk reads");
    let (patched, starts_again) = patched(&disk, over)?;
    let before = headers(&patched);
    let outcome = run(&patched, bios, before).and_then(|image| {
        if again && starts_again {
            run(&image, bios, before).map(|_| 2)
        } else {
            Ok(1)
        }
    });
    Some(outcome.map_err(|e| format!("{:08x}, over the last file: {over}: {e}", fds_crc32(&disk))))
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
    // A save takes seconds, so each disk is saved to one way, the first one both
    // ways and from its own saved image too. `RUSTYNES_FDS_SAVE_ALL=1` does all of
    // that on every disk.
    let all = std::env::var_os("RUSTYNES_FDS_SAVE_ALL").is_some();
    let mut jobs: Vec<(PathBuf, bool, bool)> = Vec::new();
    for (i, path) in disks.into_iter().enumerate() {
        let full = all || i == 0;
        for over in [false, true] {
            if full || over == (i % 2 == 0) {
                jobs.push((path.clone(), over, full));
            }
        }
    }
    let mut results: Vec<Result<usize, String>> = Vec::new();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|worker| {
                let mine = jobs.iter().skip(worker).step_by(4);
                let bios = &bios;
                scope.spawn(move || {
                    mine.filter_map(|(path, over, again)| save_on(path, bios, *over, *again))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for worker in workers {
            results.extend(worker.join().expect("no panic"));
        }
    });
    let starts: usize = results.iter().flatten().sum();
    eprintln!("{} disks saved to, {starts} starts", results.len());
    let failed: Vec<&String> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    assert!(
        failed.is_empty(),
        "{} of {}: {failed:#?}",
        failed.len(),
        results.len()
    );
}
