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
    if let Some(dir) = &dump {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("cannot create {dir}: {e}"));
    }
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
                let path = std::path::Path::new(dir).join(format!("f{frame:05}.rgba"));
                std::fs::write(&path, nes.framebuffer())
                    .unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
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
        0x85, 0x17,                   // $17 = what the read returned
        0xAD, 0x61, 0x41, 0x85, 0x11, // $11 = $4161 (acknowledged)
        0xA9, 0x5A, 0x85, 0x12,       // $12 = $5A: done
        0x4C, 0x29, 0x80,             // JMP *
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
    // With IPCM off the board drives nothing: the read returns open bus,
    // the high byte of the operand address.
    assert_eq!(nes.peek(0x0017), 0x40, "$4011 floats");
}

/// The scanline IRQ, driven by the real 2C02's fetches through
/// `Mapper::notify_ppu_read`, and vector redirection taken by the real 6502.
///
/// The program turns the APU frame IRQ off, waits two vblanks, redirects IRQ to `irq` and NMI to `nmi`
/// (`$416B-$416F`), arms the scanline IRQ on line 20 at offset 1, turns
/// rendering and the NMI on, and spins. `irq` stores `$4150` (the current
/// line), `$4161` (the IRQ status) and `$4151` (In-Frame / `HBlank`, which
/// acknowledges) to `$10-$12` and counts in `$13`; `nmi` counts in `$16`.
/// The ROM's own vectors point at handlers that would write `$EE` to `$14`
/// / `$15`, so a vector that was not redirected shows.
#[test]
fn the_scanline_irq_and_vector_redirection_work_on_the_console() {
    #[rustfmt::skip]
    let code = [
        0x78, 0xD8, 0xA2, 0xFF, 0x9A,             // SEI CLD LDX #$FF TXS
        0xA9, 0x40, 0x8D, 0x17, 0x40,             // no APU frame IRQ
        0x2C, 0x02, 0x20, 0x10, 0xFB,             // vblank
        0x2C, 0x02, 0x20, 0x10, 0xFB,             // vblank
        0xA9, 0x80, 0x8D, 0x6E, 0x41,             // IRQ -> $8048
        0xA9, 0x48, 0x8D, 0x6F, 0x41,
        0xA9, 0x80, 0x8D, 0x6C, 0x41,             // NMI -> $805C
        0xA9, 0x5C, 0x8D, 0x6D, 0x41,
        0xA9, 0x03, 0x8D, 0x6B, 0x41,             // redirect both
        0xA9, 0x14, 0x8D, 0x50, 0x41,             // latch: line 20
        0xA9, 0x01, 0x8D, 0x53, 0x41,             // offset 1
        0x8D, 0x51, 0x41,                         // enable
        0xA9, 0x18, 0x8D, 0x01, 0x20,             // rendering on
        0xA9, 0x80, 0x8D, 0x00, 0x20,             // NMI on
        0x58,                                     // CLI
        0x4C, 0x45, 0x80,                         // $8045: JMP *
        // $8048 irq
        0x48, 0xAD, 0x50, 0x41, 0x85, 0x10, 0xAD, 0x61, 0x41, 0x85, 0x11,
        0xAD, 0x51, 0x41, 0x85, 0x12, 0xE6, 0x13, 0x68, 0x40,
        0xE6, 0x16, 0x40,                         // $805C nmi
        0xA9, 0xEE, 0x85, 0x14, 0x40,             // $805F irq_rom
        0xA9, 0xEE, 0x85, 0x15, 0x40,             // $8064 nmi_rom
    ];
    let mut rom = synthetic(&code);
    // NMI and IRQ vectors in ROM: the handlers that must never run.
    let prg = 16;
    rom[prg + 0x7FFA..prg + 0x7FFC].copy_from_slice(&[0x64, 0x80]);
    rom[prg + 0x7FFE..prg + 0x8000].copy_from_slice(&[0x5F, 0x80]);
    let mut nes = Nes::from_rom(&rom).expect("synthetic 682 parses");
    for _ in 0..12 {
        nes.run_frame();
    }
    let irqs = nes.peek(0x0013);
    let nmis = nes.peek(0x0016);
    assert!(
        (5..=12).contains(&irqs),
        "one scanline IRQ a frame, got {irqs}"
    );
    assert!(nmis >= 5, "one NMI a frame, got {nmis}");
    assert_eq!(nes.peek(0x0010), 20, "$4150 read in the handler: line 20");
    assert_eq!(nes.peek(0x0011), 0x80, "$4161: the scanline IRQ is active");
    assert_eq!(nes.peek(0x0012) & 0x40, 0x40, "$4151: In-Frame");
    assert_eq!(nes.peek(0x0014), 0x00, "the ROM IRQ vector was not taken");
    assert_eq!(nes.peek(0x0015), 0x00, "the ROM NMI vector was not taken");
}

/// Non-CIRAM nametables through the PPU's own `$2006` / `$2007` path: `$2000`
/// on FPGA-RAM 1K block 1 (`$412A` = `$80`, `$4126` = 1) and `$2400` on
/// CHR-RAM 1K block 2 (`$412B` = `$40`, `$4127` = 2). The program writes one
/// byte through each, then reads the first back through the CPU's FPGA-RAM
/// window (`$5405`) and through `$2007`, and the second through the pattern
/// table (`$0810`, with `$4120` selecting CHR-RAM), so the nametable hooks are exercised through
/// the bus adapter, not only on the board.
#[test]
fn non_ciram_nametables_work_through_the_ppu() {
    #[rustfmt::skip]
    let code = [
        0x78, 0xD8, 0xA2, 0xFF, 0x9A,
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB,
        0xA9, 0x80, 0x8D, 0x2A, 0x41, 0xA9, 0x01, 0x8D, 0x26, 0x41,
        0xA9, 0x40, 0x8D, 0x2B, 0x41, 0xA9, 0x02, 0x8D, 0x27, 0x41,
        0xA9, 0x40, 0x8D, 0x20, 0x41,
        0xA9, 0x20, 0x8D, 0x06, 0x20, 0xA9, 0x05, 0x8D, 0x06, 0x20,
        0xA9, 0x5C, 0x8D, 0x07, 0x20,             // $2005 <- $5C
        0xA9, 0x24, 0x8D, 0x06, 0x20, 0xA9, 0x10, 0x8D, 0x06, 0x20,
        0xA9, 0xA7, 0x8D, 0x07, 0x20,             // $2410 <- $A7
        0xAD, 0x05, 0x54, 0x85, 0x10,             // $10 = FPGA-RAM $405
        0xA9, 0x08, 0x8D, 0x06, 0x20, 0xA9, 0x10, 0x8D, 0x06, 0x20,
        0xAD, 0x07, 0x20, 0xAD, 0x07, 0x20, 0x85, 0x11, // $11 = CHR $0810
        0xA9, 0x20, 0x8D, 0x06, 0x20, 0xA9, 0x05, 0x8D, 0x06, 0x20,
        0xAD, 0x07, 0x20, 0xAD, 0x07, 0x20, 0x85, 0x12, // $12 = PPU $2005
        0x4C, 0x6F, 0x80,                         // JMP *
    ];
    let mut nes = Nes::from_rom(&synthetic(&code)).expect("synthetic 682 parses");
    for _ in 0..4 {
        nes.run_frame();
    }
    assert_eq!(nes.peek(0x0010), 0x5C, "$2005 went to FPGA-RAM block 1");
    assert_eq!(nes.peek(0x0011), 0xA7, "$2410 went to CHR-RAM block 2");
    assert_eq!(
        nes.peek(0x0012),
        0x5C,
        "and the PPU reads $2005 back from it"
    );
}

/// Tiers 2 and 3 on the console: the 6502 runs the auto-generated OAM slow
/// update (`JSR $4280`, 64 sprites from the `$4F00` shadow page), then the
/// ext update (`JSR $4282`), and reads the slow update's result back through `$2003` / `$2004`; then, with pulse 1 at full
/// volume ("ignore duty") and IPCM on (`$41A9` bit 2), it reads the IPCM
/// sample at `$4011`: 15, doubled.
#[test]
fn the_oam_routine_and_ipcm_work_on_the_console() {
    #[rustfmt::skip]
    let code = [
        0x78, 0xD8, 0xA2, 0xFF, 0x9A,
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB,
        0xA2, 0x00,                               // LDX #0
        0x8A, 0x49, 0x5A, 0x9D, 0x00, 0x4F,       // $4F00,X = X ^ $5A
        0xE8, 0xD0, 0xF7,                         // INX, BNE
        0xA9, 0x3F, 0x8D, 0x43, 0x42,             // 64 sprites
        0xA9, 0x00, 0x8D, 0x03, 0x20,             // OAMADDR 0
        0x20, 0x80, 0x42,                         // JSR $4280
        // The `RTS`'s second-cycle read ended the slow update, so `$4282`
        // is the ext update's entry again, not the slow update's third byte.
        0x20, 0x82, 0x42,                         // JSR $4282
        0xA9, 0x77, 0x85, 0x12,                   // $12 = $77: it returned
        // Had `$4282` been the slow update's third byte, its `STA $2004`
        // would have stored A (the last shadow byte) to OAM[0].
        0xA9, 0x00, 0x8D, 0x03, 0x20,
        0xAD, 0x04, 0x20, 0x85, 0x13,             // $13 = OAM[0]
        0xA9, 0x05, 0x8D, 0x03, 0x20,
        0xAD, 0x04, 0x20, 0x85, 0x10,             // $10 = OAM[5]
        0xA9, 0x8F, 0x8D, 0xA0, 0x41,             // pulse 1: volume 15
        0xA9, 0x80, 0x8D, 0xA2, 0x41,             // enable
        0xA9, 0x04, 0x8D, 0xA9, 0x41,             // IPCM on
        0xAD, 0x11, 0x40, 0x85, 0x11,             // $11 = $4011
        0x4C, 0x56, 0x80,                         // JMP *
    ];
    let mut nes = Nes::from_rom(&synthetic(&code)).expect("synthetic 682 parses");
    for _ in 0..4 {
        nes.run_frame();
    }
    assert_eq!(nes.peek(0x0012), 0x77, "JSR $4282 returned");
    assert_eq!(
        nes.peek(0x0013),
        0x5A,
        "and ran the ext update, not the slow one"
    );
    assert_eq!(nes.peek(0x0010), 0x05 ^ 0x5A, "OAM byte 5 came from $4F05");
    assert_eq!(nes.peek(0x0011), 30, "the IPCM sample");
}

/// Window Split on the console: the background (CIRAM, all tile 0, blank)
/// shows the backdrop; the window (`$4120` bit 4, columns 8-15, lines
/// 64-127, its nametable FPGA-RAM block 0, all tile 1, solid colour 1) shows
/// palette colour 1, through the real PPU's fetches and the board's
/// `bg_split_state`.
#[test]
fn window_split_draws_on_the_console() {
    #[rustfmt::skip]
    let code = [
        0x78, 0xD8, 0xA2, 0xFF, 0x9A, 0xA9, 0x40, 0x8D, 0x17, 0x40,
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB,
        0xA9, 0x50, 0x8D, 0x20, 0x41,             // CHR-RAM, window on
        0xA9, 0x00, 0x8D, 0x06, 0x20, 0xA9, 0x10, 0x8D, 0x06, 0x20,
        0xA9, 0xFF, 0xA2, 0x08, 0x8D, 0x07, 0x20, 0xCA, 0xD0, 0xFA, // tile 1
        0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA9, 0x0F, 0x8D, 0x07, 0x20, 0xA9, 0x30, 0x8D, 0x07, 0x20, // palette
        0xA9, 0x01, 0xA2, 0x00, 0x9D, 0x00, 0x50, 0x9D, 0x00, 0x51,
        0x9D, 0x00, 0x52, 0x9D, 0x00, 0x53, 0xE8, 0xD0, 0xF1,       // FPGA NT
        0xA9, 0x00, 0xA2, 0x40, 0xCA, 0x9D, 0xC0, 0x53, 0xD0, 0xFA, // its AT
        0xA9, 0x08, 0x8D, 0x70, 0x41, 0xA9, 0x0F, 0x8D, 0x71, 0x41,
        0xA9, 0x40, 0x8D, 0x72, 0x41, 0xA9, 0x7F, 0x8D, 0x73, 0x41,
        0xA9, 0x00, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20,
        0xA9, 0x00, 0x8D, 0x05, 0x20, 0xA9, 0x00, 0x8D, 0x05, 0x20,
        0xA9, 0x0A, 0x8D, 0x01, 0x20,             // background on
        0x4C, 0x8B, 0x80,                         // JMP *
    ];
    let mut nes = Nes::from_rom(&synthetic(&code)).expect("synthetic 682 parses");
    for _ in 0..6 {
        nes.run_frame();
    }
    let fb = nes.framebuffer();
    let px = |x: usize, y: usize| fb[(y * 256 + x) * 4..(y * 256 + x) * 4 + 3].to_vec();
    let window = px(96, 96);
    assert_ne!(window, px(16, 16), "inside the window is colour 1");
    for (x, y) in [(64, 64), (127, 127), (100, 70)] {
        assert_eq!(px(x, y), window, "({x}, {y}) is inside");
    }
    for (x, y) in [(63, 96), (128, 96), (96, 63), (96, 128), (200, 200)] {
        assert_eq!(px(x, y), px(16, 16), "({x}, {y}) is outside");
    }
}

/// The scanline IRQ still counts lines under a full-width window: each
/// line's first nametable fetch then reads the window, and the detector must
/// still see the three matching addresses the PPU bus carries (the
/// substitution is data, not address, on the board). The program enables a
/// window over the whole screen, scrolled seven columns so its addresses
/// differ from the background's, arms the IRQ on line 20 and counts it.
#[test]
fn the_scanline_irq_counts_lines_under_a_full_window() {
    #[rustfmt::skip]
    let code = [
        0x78, 0xD8, 0xA2, 0xFF, 0x9A, 0xA9, 0x40, 0x8D, 0x17, 0x40,
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB,
        0xA9, 0x10, 0x8D, 0x20, 0x41,             // window on
        0xA9, 0x1F, 0x8D, 0x71, 0x41,             // columns 0-31
        0xA9, 0xEF, 0x8D, 0x73, 0x41,             // lines 0-239
        0xA9, 0x07, 0x8D, 0x74, 0x41,             // coarse X scroll 7
        0xA9, 0x80, 0x8D, 0x6E, 0x41,             // IRQ -> $804D
        0xA9, 0x4D, 0x8D, 0x6F, 0x41,
        0xA9, 0x02, 0x8D, 0x6B, 0x41,
        0xA9, 0x14, 0x8D, 0x50, 0x41,             // line 20
        0xA9, 0x01, 0x8D, 0x53, 0x41, 0x8D, 0x51, 0x41,
        0xA9, 0x18, 0x8D, 0x01, 0x20, 0x58,
        0x4C, 0x4A, 0x80,                         // $804A: JMP *
        0x48, 0xAD, 0x50, 0x41, 0x85, 0x10,       // $804D: $10 = line
        0xAD, 0x51, 0x41, 0xE6, 0x13, 0x68, 0x40, // acknowledge, count
    ];
    let mut nes = Nes::from_rom(&synthetic(&code)).expect("synthetic 682 parses");
    for _ in 0..12 {
        nes.run_frame();
    }
    let irqs = nes.peek(0x0013);
    assert!(
        (5..=12).contains(&irqs),
        "one scanline IRQ a frame, got {irqs}"
    );
    assert_eq!(nes.peek(0x0010), 20, "and on line 20");
}

/// The OAM slow update survives interrupts: a periodic CPU-cycle IRQ (every
/// 97 cycles) fires about fifteen times inside `JSR $4280` (1548 cycles),
/// each with the interrupt's dummy opcode fetches inside the routine and an
/// `RTI` back into it, and the 256 bytes still all land in OAM.
#[test]
fn the_oam_routine_survives_interrupts() {
    #[rustfmt::skip]
    let code = [
        0x78, 0xD8, 0xA2, 0xFF, 0x9A, 0xA9, 0x40, 0x8D, 0x17, 0x40,
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB,
        0xA2, 0x00, 0x8A, 0x49, 0x5A, 0x9D, 0x00, 0x4F, 0xE8, 0xD0, 0xF7,
        0xA9, 0x3F, 0x8D, 0x43, 0x42,             // 64 sprites
        0xA9, 0x00, 0x8D, 0x03, 0x20,             // OAMADDR 0
        0xA9, 0x80, 0x8D, 0x6E, 0x41,             // IRQ -> $8068
        0xA9, 0x68, 0x8D, 0x6F, 0x41,
        0xA9, 0x02, 0x8D, 0x6B, 0x41,
        0xA9, 0x00, 0x8D, 0x58, 0x41,             // latch 97
        0xA9, 0x61, 0x8D, 0x59, 0x41,
        0xA9, 0x03, 0x8D, 0x5A, 0x41,             // E = A = 1: periodic
        0x58,                                     // CLI
        0x20, 0x80, 0x42,                         // JSR $4280
        0x78, 0xA9, 0x00, 0x8D, 0x5A, 0x41,       // SEI, timer off
        0xA9, 0x05, 0x8D, 0x03, 0x20, 0xAD, 0x04, 0x20, 0x85, 0x10,
        0xA9, 0xC9, 0x8D, 0x03, 0x20, 0xAD, 0x04, 0x20, 0x85, 0x11,
        0x4C, 0x65, 0x80,                         // $8065: JMP *
        0x48, 0xE6, 0x14, 0x8D, 0x5B, 0x41, 0x68, 0x40, // $8068: count, ack
    ];
    let mut nes = Nes::from_rom(&synthetic(&code)).expect("synthetic 682 parses");
    for _ in 0..4 {
        nes.run_frame();
    }
    let irqs = nes.peek(0x0014);
    assert!(irqs >= 10, "the IRQ fired inside the routine, {irqs} times");
    assert_eq!(nes.peek(0x0010), 0x05 ^ 0x5A, "OAM byte 5");
    assert_eq!(nes.peek(0x0011), 0xC9 ^ 0x5A, "OAM byte $C9");
}

/// The OAM routines under DMC DMA: a looping DMC sample (rate `$F`, a fetch
/// every 432 CPU cycles) steals cycles while the 6502 runs `JSR $4280`,
/// `JSR $4282` 1,024 times, so the fetches land at drifting points of both
/// routines, their `RTS`s included. A DMA that stranded the slow update
/// would make the next `JSR $4282` its third byte (`STA $2004`), storing A
/// to OAM[0]; every pass checks OAM[0] and sets the sticky flag `$14`.
#[test]
fn the_oam_routines_survive_dmc_dma() {
    #[rustfmt::skip]
    let code = [
        0x78, 0xD8, 0xA2, 0xFF, 0x9A, 0xA9, 0x40, 0x8D, 0x17, 0x40,
        0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB,
        0xA2, 0x00, 0x8A, 0x49, 0x5A, 0x9D, 0x00, 0x4F, 0xE8, 0xD0, 0xF7,
        0xA9, 0x3F, 0x8D, 0x43, 0x42,             // 64 sprites
        0xA9, 0x4F, 0x8D, 0x10, 0x40,             // DMC: loop, rate $F
        0xA9, 0x00, 0x8D, 0x12, 0x40,             // sample at $C000
        0xA9, 0xFF, 0x8D, 0x13, 0x40,             // 4081 bytes
        0xA9, 0x10, 0x8D, 0x15, 0x40,             // DMC on
        0xA9, 0x00, 0x85, 0x14,                   // failures
        0xA9, 0x00, 0x85, 0x15, 0xA9, 0x04, 0x85, 0x16, // 1,024 passes
        // $8044:
        0xA9, 0x00, 0x8D, 0x03, 0x20,
        0x20, 0x80, 0x42,                         // JSR $4280
        0x20, 0x82, 0x42,                         // JSR $4282
        0xA9, 0x00, 0x8D, 0x03, 0x20,
        0xAD, 0x04, 0x20, 0xC9, 0x5A,             // OAM[0] == $5A?
        0xF0, 0x04, 0xA9, 0x01, 0x85, 0x14,       // else flag it (sticky)
        0xC6, 0x15, 0xD0, 0xE1, 0xC6, 0x16, 0xD0, 0xDD,
        0xA9, 0x77, 0x85, 0x12,                   // done
        0x4C, 0x6B, 0x80,                         // JMP *
    ];
    let mut nes = Nes::from_rom(&synthetic(&code)).expect("synthetic 682 parses");
    for _ in 0..90 {
        nes.run_frame();
    }
    assert_eq!(nes.peek(0x0012), 0x77, "all passes ran");
    assert_eq!(nes.peek(0x0014), 0, "no pass lost the routine end");
}
