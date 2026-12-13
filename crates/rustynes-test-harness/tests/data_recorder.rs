//! v3.7.4 (IN-3) — the Famicom Data Recorder end to end.
//!
//! Two gates from the plan row:
//!
//! - **Snapshot round trip** (always runs): a tiny in-test NROM program
//!   records a square wave through `$4016` bit 0, or sums the tape bit it
//!   reads back on `$4016` D1. A run saved and restored mid-way must end with
//!   exactly the tape (recording) or the sum (playback) of an uninterrupted
//!   run.
//! - **Family BASIC SAVE then LOAD** (`commercial-roms`, local dump only):
//!   type a program on the emulated keyboard, `SAVE` it to tape, `NEW`,
//!   rewind, `LOAD` it back, and require the program memory to match. The
//!   dump is never committed; the test looks for it in
//!   `RUSTYNES_FAMILY_BASIC` (a `.nes` or `.zip`) or under
//!   `tests/roms/external/`, and skips when absent.

use rustynes_core::Nes;
use rustynes_core::data_recorder::TapeMode;

/// Build a 16 KiB NROM image whose reset vector runs `program` at `$C000`.
fn nrom(program: &[u8]) -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 1; // 16 KiB PRG
    rom[5] = 1; // 8 KiB CHR
    let prg = &mut rom[16..16 + 0x4000];
    prg[..program.len()].copy_from_slice(program);
    // NMI, RESET, IRQ all at $C000 (NMI is never enabled).
    for v in [0x3FFA, 0x3FFC, 0x3FFE] {
        prg[v] = 0x00;
        prg[v + 1] = 0xC0;
    }
    rom
}

/// Toggle `$4016` bit 0 (readback enabled, bit 2) in a delay loop: a square
/// wave onto the tape.
const RECORD_PROGRAM: &[u8] = &[
    0x78, // SEI
    0xA2, 0x05, // LDX #$05
    0x8E, 0x16, 0x40, // loop: STX $4016
    0x8A, // TXA
    0x49, 0x01, // EOR #$01
    0xAA, // TAX
    0xA0, 0x40, // LDY #$40
    0x88, // dly: DEY
    0xD0, 0xFD, // BNE dly
    0x4C, 0x03, 0xC0, // JMP loop
];

/// Enable the readback, then add the tape bit (`$4016 & 2`) into a 16-bit
/// sum at `$10/$11` forever.
const PLAY_PROGRAM: &[u8] = &[
    0x78, // SEI
    0xA9, 0x04, // LDA #$04
    0x8D, 0x16, 0x40, // STA $4016
    0xAD, 0x16, 0x40, // loop: LDA $4016
    0x29, 0x02, // AND #$02
    0x18, // CLC
    0x65, 0x10, // ADC $10
    0x85, 0x10, // STA $10
    0x90, 0x02, // BCC +2
    0xE6, 0x11, // INC $11
    0x4C, 0x06, 0xC0, // JMP loop
];

fn machine(program: &[u8]) -> Nes {
    Nes::from_rom(&nrom(program)).expect("in-test NROM parses")
}

fn run(nes: &mut Nes, frames: usize) {
    for _ in 0..frames {
        nes.run_frame();
    }
}

fn tape_samples(nes: &Nes) -> Vec<bool> {
    let wav = nes.tape_to_wav().expect("a recorder is attached");
    rustynes_core::data_recorder::decode_wav(&wav).expect("our own WAV decodes")
}

#[test]
fn a_recording_survives_a_snapshot_round_trip() {
    let mut straight = machine(RECORD_PROGRAM);
    straight.set_tape_mode(TapeMode::Recording);
    run(&mut straight, 20);
    let want = tape_samples(&straight);
    // A square wave, not a constant: both levels are on the tape.
    assert!(want.len() > 10_000, "{} samples", want.len());
    assert!(want.iter().any(|&b| b) && want.iter().any(|&b| !b));

    let mut split = machine(RECORD_PROGRAM);
    split.set_tape_mode(TapeMode::Recording);
    run(&mut split, 7);
    let state = split.snapshot();
    // Wander off, then come back: the tape written after the save is undone.
    run(&mut split, 5);
    split.restore(&state).expect("own snapshot restores");
    run(&mut split, 13);
    assert_eq!(tape_samples(&split), want);
}

#[test]
fn playback_survives_a_snapshot_round_trip() {
    // A tape with a 1-in-3 duty pattern so the sum depends on the position.
    let samples: Vec<bool> = (0..200_000).map(|i| (i / 50) % 3 == 0).collect();
    let wav = rustynes_core::data_recorder::encode_wav(&samples);
    let sum = |nes: &mut Nes| u16::from(nes.peek(0x10)) | (u16::from(nes.peek(0x11)) << 8);

    let mut straight = machine(PLAY_PROGRAM);
    straight.tape_load_wav(&wav).unwrap();
    straight.set_tape_mode(TapeMode::Playing);
    run(&mut straight, 30);
    let want = sum(&mut straight);
    assert_ne!(want, 0, "the program read tape bits");

    let mut split = machine(PLAY_PROGRAM);
    split.tape_load_wav(&wav).unwrap();
    split.set_tape_mode(TapeMode::Playing);
    run(&mut split, 11);
    let state = split.snapshot();
    run(&mut split, 4);
    split.restore(&state).unwrap();
    run(&mut split, 19);
    assert_eq!(sum(&mut split), want);
}

#[test]
fn no_recorder_means_no_tape_section_and_no_readback() {
    let mut nes = machine(PLAY_PROGRAM);
    run(&mut nes, 5);
    assert_eq!(nes.peek(0x10), 0, "nothing to read without a recorder");
    assert!(nes.data_recorder().is_none());
    // A state without a recorder detaches one on restore.
    let bare = nes.snapshot();
    assert!(!bare.windows(4).any(|w| w == b"TAPE"));
    nes.set_tape_mode(TapeMode::Stopped);
    assert!(nes.data_recorder().is_some());
    nes.restore(&bare).unwrap();
    assert!(nes.data_recorder().is_none());
}

#[test]
fn a_stopped_tape_reads_zero() {
    let samples = vec![true; 100_000];
    let wav = rustynes_core::data_recorder::encode_wav(&samples);
    let mut nes = machine(PLAY_PROGRAM);
    nes.tape_load_wav(&wav).unwrap();
    run(&mut nes, 5);
    assert_eq!(nes.peek(0x10), 0, "stopped: nothing read");
    nes.set_tape_mode(TapeMode::Playing);
    run(&mut nes, 2);
    assert_ne!(nes.peek(0x10), 0, "playing: ones read");
}

#[cfg(feature = "commercial-roms")]
mod family_basic {
    use rustynes_core::Nes;
    use rustynes_core::data_recorder::TapeMode;
    use std::io::Read;
    use std::path::PathBuf;

    /// Find a local Family BASIC dump: `RUSTYNES_FAMILY_BASIC`, or a file
    /// under `tests/roms/external/` whose name contains "Family BASIC".
    fn dump() -> Option<Vec<u8>> {
        let path = std::env::var_os("RUSTYNES_FAMILY_BASIC")
            .map(PathBuf::from)
            .or_else(|| {
                let dir =
                    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/external");
                std::fs::read_dir(dir)
                    .ok()?
                    .flatten()
                    .map(|e| e.path())
                    .find(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.contains("Family BASIC") && !n.contains("V3"))
                    })
            })?;
        let bytes = std::fs::read(&path).ok()?;
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
            for i in 0..zip.len() {
                let mut f = zip.by_index(i).ok()?;
                if f.name()
                    .is_ok_and(|n| n.to_ascii_lowercase().ends_with(".nes"))
                {
                    let mut out = Vec::new();
                    f.read_to_end(&mut out).ok()?;
                    return Some(out);
                }
            }
            return None;
        }
        Some(bytes)
    }

    /// The keyboard matrix index (`row * 8 + column * 4 + bit - 1`) of a
    /// character, from the `NESdev` "Family BASIC Keyboard" matrix table.
    fn key(c: char) -> usize {
        // (row, column, $4017 bit)
        let (row, col, bit) = match c {
            '\n' => (0, 0, 2),
            ';' => (1, 0, 4),
            ':' => (1, 0, 3),
            '-' => (1, 1, 3),
            '/' => (1, 1, 2),
            'K' => (2, 0, 4),
            'L' => (2, 0, 3),
            'O' => (2, 0, 2),
            '0' => (2, 1, 4),
            'P' => (2, 1, 3),
            ',' => (2, 1, 2),
            '.' => (2, 1, 1),
            'J' => (3, 0, 4),
            'U' => (3, 0, 3),
            'I' => (3, 0, 2),
            '8' => (3, 1, 4),
            '9' => (3, 1, 3),
            'N' => (3, 1, 2),
            'M' => (3, 1, 1),
            'H' => (4, 0, 4),
            'G' => (4, 0, 3),
            'Y' => (4, 0, 2),
            '6' => (4, 1, 4),
            '7' => (4, 1, 3),
            'V' => (4, 1, 2),
            'B' => (4, 1, 1),
            'D' => (5, 0, 4),
            'R' => (5, 0, 3),
            'T' => (5, 0, 2),
            '4' => (5, 1, 4),
            '5' => (5, 1, 3),
            'C' => (5, 1, 2),
            'F' => (5, 1, 1),
            'A' => (6, 0, 4),
            'S' => (6, 0, 3),
            'W' => (6, 0, 2),
            '3' => (6, 1, 4),
            'E' => (6, 1, 3),
            'Z' => (6, 1, 2),
            'X' => (6, 1, 1),
            'Q' => (7, 0, 3),
            '2' => (7, 1, 4),
            '1' => (7, 1, 3),
            ' ' => (8, 1, 2),
            // Function keys, as private-use characters.
            '\u{E001}' => (7, 0, 1),
            '\u{E002}' => (6, 0, 1),
            '\u{E003}' => (5, 0, 1),
            '\u{E004}' => (4, 0, 1),
            '\u{E005}' => (3, 0, 1),
            '\u{E006}' => (2, 0, 1),
            '\u{E007}' => (1, 0, 1),
            '\u{E008}' => (0, 0, 1),
            other => panic!("no key for {other:?}"),
        };
        row * 8 + col * 4 + (bit - 1)
    }

    fn keys_for(c: Option<char>) -> [u8; 9] {
        let mut k = [0u8; 9];
        if let Some(c) = c {
            let i = key(c);
            k[i / 8] |= 1 << (i % 8);
        }
        k
    }

    /// Type `text`, holding each key a few frames and releasing it as long.
    fn type_text(nes: &mut Nes, text: &str) {
        for c in text.chars() {
            for _ in 0..6 {
                nes.set_family_keyboard(1, keys_for(Some(c)));
                nes.run_frame();
            }
            for _ in 0..12 {
                nes.set_family_keyboard(1, keys_for(None));
                nes.run_frame();
            }
        }
    }

    /// Type `text`, then let the program react for two seconds.
    fn step(nes: &mut Nes, text: &str) {
        type_text(nes, text);
        idle(nes, 120);
    }

    /// Answer Family BASIC's opening conversation and pick BASIC from its
    /// menu: three messages, a name, "GAME BASIC?" answered Yes (F1), then
    /// menu item 1.
    fn enter_basic(nes: &mut Nes) {
        idle(nes, 300);
        for _ in 0..3 {
            step(nes, "\n");
        }
        idle(nes, 240);
        step(nes, "AB\n");
        idle(nes, 120 * 7);
        step(nes, "\u{E001}");
        step(nes, "\n");
        idle(nes, 360);
        step(nes, "1");
        idle(nes, 240);
    }

    fn idle(nes: &mut Nes, frames: usize) {
        for _ in 0..frames {
            nes.set_family_keyboard(1, keys_for(None));
            nes.run_frame();
        }
    }

    /// The program area: Family BASIC keeps its program in the cartridge
    /// work RAM at `$6000-$77FF`.
    fn program_ram(nes: &mut Nes) -> Vec<u8> {
        (0x6000u16..0x7800).map(|a| nes.peek(a)).collect()
    }

    fn dump_frame(nes: &Nes, label: &str) {
        if let Some(dir) = std::env::var_os("RUSTYNES_TAPE_DUMP") {
            let p = PathBuf::from(dir).join(format!("{label}.png"));
            let _ = super::super_png(&p, nes.framebuffer());
        }
    }

    #[test]
    fn family_basic_saves_to_tape_and_loads_back() {
        let Some(rom) = dump() else {
            eprintln!("skip: no local Family BASIC dump (RUSTYNES_FAMILY_BASIC)");
            return;
        };
        let mut nes = Nes::from_rom(&rom).expect("Family BASIC parses");
        nes.set_data_recorder_attached(true);
        enter_basic(&mut nes);
        dump_frame(&nes, "0-basic");
        step(&mut nes, "10 PRINT 12345\n");
        step(&mut nes, "20 PRINT 678\n");
        dump_frame(&nes, "1-typed");
        let program = program_ram(&mut nes);

        nes.set_tape_mode(TapeMode::Recording);
        step(&mut nes, "SAVE\n");
        idle(&mut nes, 60 * 30);
        dump_frame(&nes, "2-saved");
        nes.set_tape_mode(TapeMode::Stopped);

        step(&mut nes, "NEW\n");
        dump_frame(&nes, "3-new");
        assert_ne!(program_ram(&mut nes), program, "NEW cleared the program");

        nes.tape_rewind();
        nes.set_tape_mode(TapeMode::Playing);
        step(&mut nes, "LOAD\n");
        idle(&mut nes, 60 * 30);
        dump_frame(&nes, "4-loaded");
        nes.set_tape_mode(TapeMode::Stopped);
        step(&mut nes, "LIST\n");
        dump_frame(&nes, "5-list");
        assert_eq!(program_ram(&mut nes), program, "LOAD restored the program");
    }
}

/// PNG writer for the optional frame dumps (only the Family BASIC test uses
/// it, under `RUSTYNES_TAPE_DUMP`).
#[cfg(feature = "commercial-roms")]
fn super_png(path: &std::path::Path, fb: &[u8]) -> std::io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 256, 240);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(std::io::Error::other)?;
    w.write_image_data(fb).map_err(std::io::Error::other)
}
