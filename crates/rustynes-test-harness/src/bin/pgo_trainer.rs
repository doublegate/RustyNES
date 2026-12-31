// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: this PGO corpus-sweep harness is derived from Mesen2's `PGOHelper` (GPL-3.0-or-later). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! v2.8.0 Phase 4 — the PGO training workload (see `scripts/pgo/run.sh`).
//!
//! An independent PGO training harness: sweep a ROM corpus at maximum speed
//! (no limiter, no audio device, no display) with scripted input that
//! pushes games past their title screens (Start held on a 4-of-7-frame
//! cycle — a common title-skip trick — plus a rotating d-pad/A mix so movement
//! and collision code paths get profiled too).
//!
//! Corpus: a committed spread (each ROM's licence, or that it states none, is in
//! `tests/roms/LICENSES.md`) covering the hot configurations
//! (NROM static + render-heavy, MMC1, MMC3, APU/DMC, sprite-eval stress,
//! the `AccuracyCoin` gauntlet), plus every `.nes` the user drops into
//! `tests/roms/external/PGOGames/` (never committed) for a profile that
//! matches real games.
//!
//! Usage: `pgo_trainer [frames-per-rom]` (default 3600 ≈ 60 s of NTSC
//! gameplay each). Run via `cargo pgo build` so the profile data lands in
//! the instrumented build's output directory.
//!
//! The same program judges the build that comes out (v3.8.3, `scripts/pgo/gate.py`):
//!
//! * `pgo_trainer --time N` prints the time of a frame of two ROMs over N frames;
//! * `pgo_trainer --digest N` prints a hash of N frames of picture, sound and
//!   cycles of every committed ROM.
//!
//! It has to be this one. A profile is applied by symbol name, a symbol name holds a
//! hash of how its crate was built, and cargo builds the crates of a bench or a test
//! differently from a program's: they got no profile at all, so they said nothing
//! about the program that ships.

use std::path::{Path, PathBuf};
use std::time::Instant;

use rustynes_core::{Buttons, Nes};

const NESTEST: &str = "tests/roms/nestest/nestest.nes";
const FLOWING_PALETTE: &str = "tests/roms/assorted/flowing_palette.nes";

/// Committed training corpus, workspace-relative.
const COMMITTED: &[&str] = &[
    NESTEST,
    FLOWING_PALETTE,
    "tests/roms/assorted/oam_stress.nes",
    "tests/roms/audio-tests/db_apu.nes",
    "tests/roms/accuracycoin/AccuracyCoin.nes",
    "tests/roms/holy_mapperel/M1_P128K_CR8K.nes",
    "tests/roms/holy_mapperel/M4_P128K_CR8K.nes",
];

/// Scripted input for training frame `f`: Start on a 4-of-7 cycle (gets
/// past title screens; Mesen2's `PGOHelper` pattern) + a rotating
/// d-pad/A/B mix so gameplay paths run.
fn buttons_for(f: u32) -> Buttons {
    let mut b = Buttons::empty();
    if f % 7 <= 3 {
        b |= Buttons::START;
    }
    match (f / 60) % 4 {
        0 => b |= Buttons::RIGHT | Buttons::A,
        1 => b |= Buttons::LEFT,
        2 => b |= Buttons::A | Buttons::B,
        _ => b |= Buttons::DOWN,
    }
    b
}

/// A machine as the desktop program runs one: the per-pixel record for HD packs off.
fn console(bytes: &[u8]) -> Result<Nes, String> {
    #[allow(unused_mut, reason = "mutated with `hd-pack` only")]
    let mut nes = Nes::from_rom(bytes).map_err(|e| format!("{e:?}"))?;
    #[cfg(feature = "hd-pack")]
    nes.set_hd_tile_telemetry(false);
    Ok(nes)
}

/// `--time`: nanoseconds for a frame of the two ROMs of the `full_frame` bench.
///
/// The sound is taken away after every frame, as every program does: left there, it grows
/// over the run, and the time was in part that of the growing (until v3.8.4).
fn time(root: &Path, frames: u32) {
    let mut audio = vec![0.0f32; 8192];
    for (row, rom) in [("nestest", NESTEST), ("flowing_palette", FLOWING_PALETTE)] {
        let bytes = std::fs::read(root.join(rom)).expect("a committed ROM");
        let mut nes = console(&bytes).expect("a committed ROM parses");
        for _ in 0..60 {
            nes.run_frame();
            let _ = nes.drain_audio_into(&mut audio);
        }
        let start = Instant::now();
        for _ in 0..frames {
            std::hint::black_box(nes.run_frame().len());
            std::hint::black_box(nes.drain_audio_into(&mut audio));
        }
        println!("{row} {}", start.elapsed().as_nanos() / u128::from(frames));
    }
}

/// FNV-1a, 64 bits, over what went before.
fn fnv(mut hash: u64, bytes: impl IntoIterator<Item = u8>) -> u64 {
    for b in bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
    }
    hash
}

/// Every `.nes` below `dir`, without the player's own dumps.
fn committed_roms(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read tests/roms") {
        let path = entry.expect("directory entry").path();
        if path.is_dir() && !path.ends_with("external") {
            committed_roms(&path, out);
        } else if path.extension().is_some_and(|e| e == "nes") {
            out.push(path);
        }
    }
}

/// `--digest`: one line per ROM, so that a difference names the ROM.
fn digest(root: &Path, frames: u32) {
    let mut roms = Vec::new();
    committed_roms(&root.join("tests/roms"), &mut roms);
    roms.sort();
    let mut audio = vec![0.0f32; 8192];
    for rom in &roms {
        let name = rom.strip_prefix(root).unwrap_or(rom).display();
        let bytes = std::fs::read(rom).expect("read ROM");
        let mut nes = match console(&bytes) {
            Ok(nes) => nes,
            Err(e) => {
                println!("{name} refused {e}");
                continue;
            }
        };
        let mut hash = 0xCBF2_9CE4_8422_2325;
        for f in 0..frames {
            nes.set_buttons(0, buttons_for(f));
            hash = fnv(hash, nes.run_frame().iter().copied());
            let n = nes.drain_audio_into(&mut audio);
            hash = fnv(
                hash,
                audio[..n].iter().flat_map(|s| s.to_bits().to_le_bytes()),
            );
            hash = fnv(hash, nes.cycle().to_le_bytes());
        }
        println!("{name} {hash:016x}");
    }
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let mode = args.next_if(|a| a.starts_with("--"));
    // A number that cannot be read, or none of a frame, is an error: a hash or a time of
    // nothing would look like one of something.
    let frames: u32 = match args.next().map(|s| s.parse()) {
        None => 3600,
        Some(Ok(n)) if n > 0 => n,
        Some(_) => {
            eprintln!("pgo_trainer: the number of frames is 1 or more");
            std::process::exit(2);
        }
    };
    if let Some(more) = args.next() {
        eprintln!("pgo_trainer: unknown argument {more}");
        std::process::exit(2);
    }

    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root is two levels above the crate manifest")
        .to_path_buf();
    match mode.as_deref() {
        None => train(&root, frames),
        Some("--time") => time(&root, frames),
        Some("--digest") => digest(&root, frames),
        Some(other) => {
            eprintln!("pgo_trainer: unknown option {other}");
            std::process::exit(2);
        }
    }
}

fn train(root: &Path, frames: u32) {
    let mut roms: Vec<PathBuf> = COMMITTED.iter().map(|r| root.join(r)).collect();
    let committed = roms.len();
    let user_dir = root.join("tests/roms/external/PGOGames");
    if let Ok(entries) = std::fs::read_dir(&user_dir) {
        let mut user: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nes")))
            .collect();
        user.sort();
        println!("+ {} user ROM(s) from {}", user.len(), user_dir.display());
        roms.append(&mut user);
    }

    let mut total_frames: u64 = 0;
    let mut audio = vec![0.0f32; 8192];
    for (at, rom) in roms.iter().enumerate() {
        let start = std::fs::read(rom)
            .map_err(|e| e.to_string())
            .and_then(|bytes| console(&bytes));
        let mut nes = match start {
            Ok(nes) => nes,
            // Without one of ours the profile is of less than it says; a dump of the
            // player's own may be one that the emulator refuses.
            Err(e) if at < committed => {
                eprintln!("pgo_trainer: {}: {e}", rom.display());
                std::process::exit(1);
            }
            Err(e) => {
                eprintln!("skip {}: {e}", rom.display());
                continue;
            }
        };
        for f in 0..frames {
            nes.set_buttons(0, buttons_for(f));
            nes.run_frame();
            let _ = nes.drain_audio_into(&mut audio);
        }
        total_frames += u64::from(frames);
        println!(
            "trained {:>7} frames on {}",
            frames,
            rom.file_name().and_then(|n| n.to_str()).unwrap_or("?")
        );
    }
    println!(
        "pgo_trainer: {total_frames} frames across {} ROM(s)",
        roms.len()
    );
}
