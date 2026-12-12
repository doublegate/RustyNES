//! v3.7.4 wave 5 (AO-13): the two forum N163 sound-RAM probes, run locally.
//!
//! `n163_soundram` (forum post p=284414) writes a pattern into the Namco 163's
//! 128-byte internal sound RAM through `$F800` / `$4800` (auto-increment and
//! fixed-address writes; 256 incrementing writes into 128 bytes) and prints the read-back as hex on
//! screen rows 4-19, then a 17th line holding the second row, read back
//! before the dump. Its source states the screen it expects, which assumes
//! the address wraps; see [`soundram_model`] for why the test pins the
//! wiki's stop-at-`$7F` rule instead. `n163_soundram_init`
//! (forum post p=285135) prints the sound RAM as it stands after power-on,
//! without writing it first.
//!
//! Neither ROM states a licence, so neither is committed: both live under the
//! gitignored `tests/roms/external/n163-soundram/`, and each test is a printed
//! skip when its ROM is absent, as `mmc5_pcmread.rs` is.
//!
//! The screen is read back from the nametable (`$2000 + row * 32 + 4`, two
//! ASCII hex digits and a space per byte, the ROM's own `printhex`), not from
//! the framebuffer, so the check does not depend on the font.
#![cfg(feature = "test-roms")]

use rustynes_core::Nes;

/// The directory the two ROMs are staged in, relative to the workspace root.
const ROM_DIR: &str = "tests/roms/external/n163-soundram";

/// Frames to run before reading the screen. Both programs finish in a frame
/// or two after their two-vblank warm-up; 30 is ample.
const FRAMES: u32 = 30;

/// The screen `n163_soundram` prints, modelled from its source with the
/// auto-increment rule given: 256 Fibonacci bytes (`fa`, `fb` from 0, 1,
/// low byte) written with auto-increment from address 0; then addresses
/// `$47` down to `$38` written with their own number, without increment;
/// then the 16 rows of eight read back from address 0 with increment, and a
/// 17th line that is row 2 read back again (the program's `readback`, taken
/// before the dump, prints after it).
///
/// `wrap` selects the rule. The program's own header comment ("writing 256
/// values should wrap after 128", and the screen it says to expect) assumes
/// the address wraps `$7F` -> `$00`. `Namco_163_audio` says the opposite:
/// "Despite previous statements, it does not wrap, instead stopping at
/// `$7F`", citing a 2024 bench test of a 1988 N163 (forum p=294940), which
/// is later than the program (2022). The test pins the wiki's rule and also
/// checks the program's stated screen is not what the core prints.
fn soundram_model(wrap: bool) -> Vec<[u8; 8]> {
    let mut ram = [0u8; 128];
    let mut addr = 0usize;
    let (mut fa, mut fb) = (0u8, 1u8);
    for _ in 0..256 {
        let x = fa.wrapping_add(fb);
        ram[addr] = x;
        fa = fb;
        fb = x;
        addr = if wrap {
            (addr + 1) & 0x7F
        } else {
            (addr + 1).min(0x7F)
        };
    }
    for a in 0x38..=0x47u8 {
        ram[usize::from(a)] = a;
    }
    let mut rows: Vec<[u8; 8]> = ram
        .chunks(8)
        .map(|c| c.try_into().expect("eight bytes"))
        .collect();
    rows.push(rows[1]);
    rows
}

/// Load a staged ROM, or `None` (a printed skip) when it is absent. A path
/// that exists but cannot be read is a broken setup, not a skip.
fn staged(name: &str) -> Option<Vec<u8>> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(ROM_DIR)
        .join(name);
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
                "SKIP {name}: cannot read {}: {e}. The forum N163 probes carry no \
                 licence, so they are never committed; place them there to run this.",
                path.display()
            );
            None
        }
    }
}

/// Decode one ASCII hex digit the ROM's `printhex` wrote.
const fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// The eight bytes printed on screen row `row` (columns 4.., `XX ` each), or
/// `None` if the row does not hold eight hex pairs.
fn screen_row(nes: &mut Nes, row: u16) -> Option<[u8; 8]> {
    let base = 0x2000 + row * 32 + 4;
    let mut out = [0u8; 8];
    for (i, slot) in (0u16..).zip(out.iter_mut()) {
        let at = base + 3 * i;
        let hi = hex_digit(nes.ppu_bus_peek(at))?;
        let lo = hex_digit(nes.ppu_bus_peek(at + 1))?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

/// Every row in `first..=last` that holds eight hex pairs, in screen order;
/// the others (blank rows, the gap before the 17th line) are skipped.
fn printed_rows(nes: &mut Nes, first: u16, last: u16) -> Vec<[u8; 8]> {
    (first..=last).filter_map(|r| screen_row(nes, r)).collect()
}

fn boot(rom: &[u8]) -> Nes {
    let mut nes = Nes::from_rom(rom).expect("the ROM parses as mapper 19");
    for _ in 0..FRAMES {
        nes.run_frame();
    }
    nes
}

#[test]
fn n163_soundram_reads_back_the_documented_pattern() {
    let Some(rom) = staged("n163_soundram.nes") else {
        return;
    };
    let mut nes = boot(&rom);
    let got = printed_rows(&mut nes, 0, 29);
    for (i, row) in got.iter().enumerate() {
        eprintln!("n163_soundram row {i:2}: {row:02X?}");
    }
    let saturating = soundram_model(false);
    let wrapping = soundram_model(true);
    assert_ne!(saturating, wrapping, "the two rules give different screens");
    assert_eq!(
        got, saturating,
        "the read-back screen follows the wiki's rule (auto-increment stops at $7F)"
    );
}

#[test]
fn n163_soundram_init_shows_the_zeroed_power_on_ram() {
    let Some(rom) = staged("n163_soundram_init.nes") else {
        return;
    };
    let mut nes = boot(&rom);
    let got = printed_rows(&mut nes, 0, 29);
    for (i, row) in got.iter().enumerate() {
        eprintln!("n163_soundram_init row {i:2}: {row:02X?}");
    }
    // 128 bytes, eight per row. RustyNES powers the sound RAM on at zero,
    // which is what the thread reports for an N8 Pro, the PowerPak and the
    // Wii U Virtual Console; a real Namco 163 holds whatever its SRAM cells
    // settled to, so this pins the emulator's choice, not a hardware value.
    assert_eq!(got.len(), 16, "the init dump prints 16 rows of 8 bytes");
    assert!(
        got.iter().flatten().all(|&b| b == 0),
        "sound RAM is zero at power-on"
    );
}
