// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.7.4 (MP-8): a local-only boot check of *Super Tilt Bro.* on the
//! Rainbow board (mapper 682, `m682_rainbow.rs`).
//!
//! The game is sgadrat's homebrew, published as source under the WTFPL
//! (`github.com/sgadrat/super-tilt-bro`, licence read from the repository's
//! metadata) and as built ROMs on `sgadrat.itch.io/super-tilt-bro`. The
//! Rainbow build ships inside that page's `super-tilt-bro-linux64.tar.gz` as
//! `rom/super_tilt_bro_(E).nes` (1 MiB PRG-ROM, 32 KiB CHR-RAM, NES 2.0
//! mapper 682, PAL, SHA-256 `d07f2d19…c094b`). The bare
//! `Super_Tilt_Bro_(E).nes` download on the same page is the UNROM build
//! (mapper 2) and is not this board. The licence would allow committing the
//! ROM, but the maintainer has not been asked to carry a 1 MiB binary, so it
//! stays local: stage it at [`ROM_PATH`], under the gitignored
//! `tests/roms/external/` and one directory deeper than the coverage sweep
//! looks (`external_coverage.rs` reads files directly inside each
//! subdirectory only), so the sweep does not pick it up. Absent, the test
//! skips with a notice.
//!
//! **What it checks.** The game boots offline, with the Wi-Fi chip stubbed,
//! to its title screen ("PRESS ANY BUTTON", drawn by about frame 100 of this
//! PAL game), and Start then opens the "GAME MODE" menu (Local, Online,
//! Social, Credits, Story; drawn by about frame 430). Both pictures were
//! inspected by eye when the probe was written (v3.7.4); the test pins the
//! exact frame hashes at [`TITLE_FRAME`] and [`MENU_FRAME`], so any change to
//! the board model that moves the boot shows up here. The clouds are sprites
//! that drift, so the picture is pinned at one frame rather than held still.
//! A boot check is not accuracy evidence: nothing here compares against
//! hardware.

use rustynes_core::{Buttons, Nes};

const ROM_PATH: &str = "tests/roms/external/rainbow-682/local/super_tilt_bro_(E).nes";

/// A frame showing the title screen ("PRESS ANY BUTTON"), and its hash.
const TITLE_FRAME: u64 = 300;
const TITLE_HASH: u64 = 0xcc3c_2fd0_89f6_e634;
/// Start is held for four frames from here.
const PRESS_FRAME: u64 = 400;
/// A frame showing the menu Start leads to, and its hash.
const MENU_FRAME: u64 = 700;
const MENU_HASH: u64 = 0x397b_a07b_42f7_4575;

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

fn load() -> Option<Vec<u8>> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(ROM_PATH);
    match std::fs::read(&path) {
        Ok(r) => Some(r),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            panic!("cannot read the staged ROM {}: {e}", path.display())
        }
        Err(e) if std::fs::symlink_metadata(&path).is_ok() => {
            panic!("the staged ROM {} cannot be read: {e}", path.display())
        }
        Err(e) => {
            eprintln!(
                "SKIP rainbow_boot: cannot read {}: {e}. Stage the Rainbow build of \
                 Super Tilt Bro. there to run this check.",
                path.display()
            );
            None
        }
    }
}

#[test]
fn super_tilt_bro_boots_offline_to_its_menu() {
    let Some(rom) = load() else { return };
    let mut nes = Nes::from_rom(&rom).expect("the ROM parses as mapper 682");
    let dump = std::env::var("RAINBOW_BOOT_DUMP").ok();
    let mut title_hash = 0;
    let mut menu_hash = 0;
    for frame in 1..=MENU_FRAME {
        // Hold Start for a few frames once the title is up.
        if (PRESS_FRAME..PRESS_FRAME + 4).contains(&frame) {
            nes.set_buttons(0, Buttons::START);
        } else {
            nes.set_buttons(0, Buttons::empty());
        }
        let h = fnv1a(nes.run_frame());
        if let Some(dir) = &dump {
            if frame % 10 == 0 {
                std::fs::write(format!("{dir}/f{frame:05}.rgba"), nes.framebuffer()).unwrap();
            }
            println!("frame {frame} hash {h:#018x}");
        }
        if frame == TITLE_FRAME {
            title_hash = h;
        }
        if frame == MENU_FRAME {
            menu_hash = h;
        }
    }
    assert_eq!(
        title_hash, TITLE_HASH,
        "frame {TITLE_FRAME}: not the recorded title screen"
    );
    assert_eq!(
        menu_hash, MENU_HASH,
        "frame {MENU_FRAME}: not the recorded menu"
    );
}

/// A synthetic NES 2.0 mapper-682 image: 32 KiB PRG-ROM holding `code` at
/// `$8000` (the power-on 32K bank 0), reset vector `$8000`, 8 KiB CHR-RAM.
fn synthetic(code: &[u8]) -> Vec<u8> {
    let mut rom = vec![
        b'N', b'E', b'S', 0x1A, 2, 0, 0xA0, 0xA8, 0x02, 0, 0, 0x07, 0, 0, 0, 0,
    ];
    let mut prg = vec![0xEAu8; 0x8000];
    prg[..code.len()].copy_from_slice(code);
    prg[0x7FFC] = 0x00;
    prg[0x7FFD] = 0x80;
    rom.extend_from_slice(&prg);
    rom
}

/// The bus routes a CPU `$4011` read to the board (`Mapper::apu_window_read`,
/// v3.7.4): with `$415A` bit 2 (`I`) set, the read acknowledges the CPU-cycle
/// IRQ ("reading $4011 also acknowledges the CPU cycle IRQ"). Without the bus
/// hook the read is the stock open-bus arm and the IRQ stays active.
#[test]
fn a_cpu_4011_read_reaches_the_board_and_acknowledges() {
    #[rustfmt::skip]
    let code = [
        0x78,                   // SEI
        0xA9, 0x00, 0x8D, 0x58, 0x41, // latch $000A
        0xA9, 0x0A, 0x8D, 0x59, 0x41,
        0xA9, 0x05, 0x8D, 0x5A, 0x41, // E = 1, A = 0, I = 1
        0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA,
        0xAD, 0x61, 0x41, 0x85, 0x10, // $10 = $4161 (pending)
        0xAD, 0x11, 0x40,             // LDA $4011
        0xAD, 0x61, 0x41, 0x85, 0x11, // $11 = $4161 (acknowledged)
        0xA9, 0x5A, 0x85, 0x12,       // $12 = $5A: done
        0x4C, 0x27, 0x80,             // JMP *
    ];
    let mut nes = Nes::from_rom(&synthetic(&code)).expect("synthetic 682 parses");
    // The first `run_frame` returns at the power-on frame boundary,
    // before the program has run.
    for _ in 0..3 {
        nes.run_frame();
    }
    assert_eq!(nes.peek(0x0012), 0x5A, "the program ran to its end");
    assert_eq!(
        nes.peek(0x0010),
        0x40,
        "the CPU-cycle IRQ was active before the read"
    );
    assert_eq!(nes.peek(0x0011), 0x00, "the $4011 read acknowledged it");
}
