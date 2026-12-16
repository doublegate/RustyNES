//! G2, the EPSM register path (v3.7.5 plan, deliverable D5).
//!
//! Drives the committed `tests/roms/epsm/` ROMs (CC0-1.0, rebuilt by
//! `tests/roms/epsm/build.py`) through the whole emulator and reads the
//! `YMF288`'s registers afterwards:
//!
//! * `epsm_direct.nes` writes a fixed table through `$401C-$401F`;
//! * `epsm_universal.nes` writes the same table through the universal `$4016`
//!   `OUT1` protocol, every store a long write, so it must arrive intact on
//!   either CPU/APU parity;
//! * `epsm_parity.nes` aligns the CPU with the nesdev wiki's OAM DMA sync,
//!   then makes short (not long) `$4016` stores whose write cycle is on a
//!   known parity. GET-cycle stores must be latched as written; PUT-cycle
//!   stores must be latched from the next cycle's opcode fetch.
//! * `epsm_parity_dmc.nes` is the same experiment after the wiki's DMC DMA
//!   sync, padded by three cycles: the wiki says that sync leaves a PUT
//!   cycle, but `MesenCE` 2.2.1 and `RustyNES` both leave a GET cycle
//!   (`T-EPSM-DMC-SYNC-PARITY`; hardware not yet checked).
//! * `epsm_sync_probe.nes` measures which parity each sync leaves without
//!   the EPSM, by the wiki's controller-strobe method; `MesenCE` 2.2.1, run
//!   as a black box, gives `0F 00 00 0F`.
//!
//! The expected writes come from the `.txt` tables `build.py` writes next to
//! the ROMs, so they live in one place. Also: the chip is attached only for a
//! valid NES 2.0 header naming the EPSM.

use rustynes_core::Nes;
use rustynes_core::rustynes_apu::ymf288::{Bank, Ymf288};

const DIRECT: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_direct.nes");
const UNIVERSAL: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_universal.nes");
const PARITY: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_parity.nes");
const PARITY_DMC: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_parity_dmc.nes");
const SYNC_PROBE: &[u8] = include_bytes!("../../../tests/roms/epsm/epsm_sync_probe.nes");
const WRITES: &str = include_str!("../../../tests/roms/epsm/epsm_writes.txt");
const PARITY_WRITES: &str = include_str!("../../../tests/roms/epsm/epsm_parity_writes.txt");

/// Parse a `bank register value` table (`A 40 5A` per line).
fn table(text: &str) -> Vec<(Bank, u8, u8)> {
    text.lines()
        .map(|line| {
            let mut parts = line.split_whitespace();
            let bank = match parts.next() {
                Some("A") => Bank::A,
                Some("B") => Bank::B,
                other => panic!("bad bank {other:?} in {line:?}"),
            };
            let mut hex = || u8::from_str_radix(parts.next().expect(line), 16).expect(line);
            (bank, hex(), hex())
        })
        .collect()
}

/// Run `rom` long enough for every write (a few frames) and return a copy
/// of its chip.
fn run(rom: &[u8]) -> Ymf288 {
    let mut nes = Nes::from_rom(rom).expect("the EPSM ROM loads");
    for _ in 0..8 {
        nes.run_frame();
    }
    nes.epsm().expect("the header names the EPSM").clone()
}

/// The last value written to each register, as the table says.
fn assert_table(chip: &Ymf288, writes: &[(Bank, u8, u8)], rom: &str) {
    assert!(!writes.is_empty(), "{rom}: empty table");
    for &(bank, register, _) in writes {
        let last = writes
            .iter()
            .rev()
            .find(|&&(b, r, _)| b == bank && r == register)
            .map(|&(_, _, v)| v)
            .unwrap();
        // Bank B $10 keeps only its mask bits (D7 is a command).
        let stored = if bank == Bank::B && register == 0x10 {
            last & 0x03
        } else {
            last
        };
        assert_eq!(
            chip.register(bank, register),
            stored,
            "{rom}: {bank:?} ${register:02X}"
        );
    }
}

#[test]
fn direct_addresses_deliver_every_write() {
    assert_table(&run(DIRECT), &table(WRITES), "epsm_direct");
}

#[test]
fn universal_long_writes_deliver_every_write() {
    assert_table(&run(UNIVERSAL), &table(WRITES), "epsm_universal");
}

#[test]
fn both_access_methods_leave_the_same_registers() {
    let (direct, universal) = (run(DIRECT), run(UNIVERSAL));
    for bank in [Bank::A, Bank::B] {
        for register in 0..=0xFF_u8 {
            assert_eq!(
                direct.register(bank, register),
                universal.register(bank, register),
                "{bank:?} ${register:02X}"
            );
        }
    }
}

/// GET-cycle stores are latched as written; PUT-cycle stores are latched
/// from the next opcode fetch, so their stored write ($40 = $5A) never
/// arrives and the followers' bits ($A8 = $6E) do instead.
#[test]
fn out1_timing_follows_the_cpu_apu_parity() {
    parity_experiment(PARITY, "epsm_parity");
}

/// The same experiment after the DMC DMA sync plus a 3-cycle pad, which is
/// where the reference emulator puts the next PUT cycle (see the sync probe
/// below; `T-EPSM-DMC-SYNC-PARITY` records that the wiki says otherwise).
#[test]
fn out1_timing_after_the_dmc_dma_sync() {
    parity_experiment(PARITY_DMC, "epsm_parity_dmc");
}

fn parity_experiment(rom: &[u8], name: &str) {
    let chip = run(rom);
    let expected = table(PARITY_WRITES);
    assert_table(&chip, &expected, name);
    assert!(expected.contains(&(Bank::A, 0x41, 0x3C)), "GET experiment");
    assert!(expected.contains(&(Bank::A, 0xA8, 0x6E)), "PUT experiment");
    // DEC $4016 with its dummy write on a PUT cycle: that falling edge is
    // latched from the second write ($3F), so the address is $43, not $44.
    assert!(expected.contains(&(Bank::A, 0x43, 0x55)), "DEC experiment");
    assert_eq!(
        chip.register(Bank::A, 0x44),
        0x00,
        "DEC: the dummy write was latched"
    );
    assert_eq!(
        chip.register(Bank::A, 0x40),
        0x00,
        "the PUT-cycle stored write leaked"
    );
}

/// The chip is attached only for a valid NES 2.0 header with console type 3
/// and extended console type `$4` (docs/epsm.md, "Header and attachment").
#[test]
fn attachment_needs_the_nes2_epsm_header() {
    assert!(Nes::from_rom(DIRECT).unwrap().epsm().is_some());
    // Extended console type other than $4.
    let mut other = DIRECT.to_vec();
    other[13] = 0x03;
    assert!(
        Nes::from_rom(&other).unwrap().epsm().is_none(),
        "ext type 3"
    );
    // Console type 0 (NES) with the byte-13 nibble still $4.
    let mut plain = DIRECT.to_vec();
    plain[7] &= !0x03;
    assert!(
        Nes::from_rom(&plain).unwrap().epsm().is_none(),
        "console type 0"
    );
    // An iNES 1.0 header whose byte 7 has bits 0-1 = 3: never the EPSM.
    let mut ines = DIRECT.to_vec();
    ines[7] = 0x03;
    for byte in &mut ines[8..16] {
        *byte = 0;
    }
    assert!(Nes::from_rom(&ines).unwrap().epsm().is_none(), "iNES 1.0");
}

/// No EPSM header, no writes: `$401C-$401F` stay inert and a ROM without the
/// chip runs as before.
#[test]
fn a_rom_without_the_epsm_has_no_chip() {
    let mut plain = DIRECT.to_vec();
    plain[7] = 0x08; // NES 2.0, console type 0
    plain[13] = 0x00;
    let mut nes = Nes::from_rom(&plain).unwrap();
    for _ in 0..8 {
        nes.run_frame();
    }
    assert!(nes.epsm().is_none());
}

/// The chip runs at exactly 8 MHz against the NES master clock: over any
/// interval, chip cycles = CPU cycles * 12 master clocks * 352 / 945 on
/// NTSC (8 MHz over 236.25/11 MHz), within the one cycle the integer
/// accumulator can owe.
#[test]
fn the_chip_is_clocked_at_8_mhz_against_the_master_clock() {
    let mut nes = Nes::from_rom(DIRECT).unwrap();
    for _ in 0..4 {
        nes.run_frame();
    }
    let (c1, e1) = (nes.cycle(), nes.epsm().unwrap().elapsed_cycles());
    for _ in 0..60 {
        nes.run_frame();
    }
    let (c2, e2) = (nes.cycle(), nes.epsm().unwrap().elapsed_cycles());
    let want = (c2 - c1) * 12 * 352 / 945;
    assert!(
        (e2 - e1).abs_diff(want) <= 1,
        "chip ran {} cycles, want {want}",
        e2 - e1
    );
    // About one second of NTSC time is about eight million chip cycles.
    assert!((7_900_000..8_100_000).contains(&(e2 - e1)), "{}", e2 - e1);
}

/// Which CPU/APU parity each documented sync leaves, measured without the
/// EPSM by the wiki's controller-strobe method (a one-cycle `INC $4016`
/// strobe is seen only when its first write lands on a GET cycle). Four
/// cases: OAM sync with a 0- and a 3-cycle pad, then the DMC sync likewise.
/// `0F` = not seen, `00` = seen. `MesenCE` 2.2.1, run as a black box
/// (`--testrunner`), gives exactly these values; the OAM cases agree with
/// the wiki, the DMC cases are one cycle from the wiki's wording.
#[test]
fn sync_probe_matches_the_reference_emulator() {
    let mut nes = Nes::from_rom(SYNC_PROBE).unwrap();
    for _ in 0..120 {
        nes.run_frame();
    }
    let got: Vec<u8> = (0..5).map(|i| nes.peek(0x0300 + i)).collect();
    assert_eq!(got, [0x0F, 0x00, 0x00, 0x0F, 0xA5]);
}
