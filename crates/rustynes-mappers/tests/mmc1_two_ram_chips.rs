// SPDX-License-Identifier: GPL-3.0-or-later
//! The two RAM chips of an MMC1 SOROM or SZROM (v3.8.3, `T-MMC1-SOROM-NVRAM-BANK`): the
//! battery is on the second. "Bank 0 is not battery backed, while Bank 1 is" (kevtris, from
//! a NES-SOROM cartridge); "The first RAM chip will not retain its data, but the second one
//! will" (`NESdev` wiki, MMC1, on both boards).

use rustynes_mappers::{Mapper, parse};

const CHIP: usize = 0x2000;
/// NES 2.0 byte 10 for 8 KiB of volatile and 8 KiB of battery-backed RAM.
const TWO_CHIPS: u8 = 0x77;

/// A battery-backed MMC1 image with 256 KiB of PRG-ROM and `chr` times 8 KiB of CHR-ROM.
fn image(ram: u8, chr: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 16 * 0x4000 + usize::from(chr) * 0x2000];
    rom[..4].copy_from_slice(b"NES\x1A");
    (rom[4], rom[5], rom[6], rom[7], rom[10]) = (16, chr, 0x12, 0x08, ram);
    rom[11] = if chr == 0 { 7 } else { 0 };
    rom
}

fn board(ram: u8, chr: u8) -> Box<dyn Mapper> {
    parse(&image(ram, chr)).expect("an MMC1").1
}

/// Five writes of one bit each into the register at `at`.
fn serial(m: &mut dyn Mapper, at: u16, value: u8) {
    for bit in 0..5 {
        m.notify_cpu_cycle();
        m.notify_cpu_cycle();
        m.cpu_write(at, value >> bit & 1);
    }
}

/// CHR register 0.
fn chr0(m: &mut dyn Mapper, value: u8) {
    serial(m, 0xA000, value);
}

/// The boards, each with the CHR register's value that selects RAM bank 1: a SOROM with
/// CHR-RAM and with CHR-ROM, and the smallest and the largest SZROM.
const BOARDS: [(u8, u8); 4] = [(0, 0x08), (1, 0x08), (2, 0x10), (8, 0x10)];

#[test]
fn bank_1_is_the_save_and_bank_0_is_not() {
    for (chr, bank_1) in BOARDS {
        let mut m = board(TWO_CHIPS, chr);
        m.cpu_write(0x6000, 0x11);
        chr0(&mut *m, bank_1);
        assert_eq!(m.cpu_read(0x6000), 0, "chr {chr}: another bank");
        m.cpu_write(0x6000, 0x22);
        chr0(&mut *m, 0x1F & !bank_1);
        assert_eq!(m.cpu_read(0x6000), 0x11, "chr {chr}: no other line counts");
        assert_eq!(m.sram().len(), 2 * CHIP);
        let save = m.save_data().to_vec();
        assert_eq!((save.len(), save[0]), (CHIP, 0x22), "chr {chr}");
        // The next session: bank 1 is back, bank 0 is as at power-on.
        let mut again = board(TWO_CHIPS, chr);
        assert!(again.load_save_data(&save));
        assert_eq!(again.cpu_read(0x6000), 0, "chr {chr}");
        chr0(&mut *again, bank_1);
        assert_eq!(again.cpu_read(0x6000), 0x22, "chr {chr}");
    }
}

#[test]
fn a_file_with_both_banks_gives_bank_1() {
    for (chr, _) in BOARDS {
        let both = [[0x11; CHIP], [0x22; CHIP]].concat();
        let mut m = board(TWO_CHIPS, chr);
        assert!(m.accepts_save_len(2 * CHIP) && m.accepts_save_len(CHIP));
        assert!(m.load_save_data(&both));
        assert_eq!(m.save_data(), [0x22; CHIP], "chr {chr}");
        assert!(m.sram()[..CHIP].iter().all(|&b| b == 0), "chr {chr}");
        for wrong in [0, 1, CHIP - 1, CHIP + 1, 2 * CHIP + 1, 4 * CHIP] {
            assert!(!m.accepts_save_len(wrong), "{wrong}");
            assert!(!m.load_save_data(&vec![0x33; wrong]), "{wrong}");
        }
        assert_eq!(m.save_data(), [0x22; CHIP], "and changed nothing");
        // Up to v3.8.2 both banks of an SZROM were bank 0, so its file has all it saved
        // there. A SOROM's never did: nothing in bank 1 is nothing saved.
        assert!(m.load_save_data(&[[0x11; CHIP], [0x00; CHIP]].concat()));
        let want = if chr > 1 { 0x11 } else { 0x00 };
        assert_eq!(m.save_data(), [want; CHIP], "chr {chr}");
    }
}

#[test]
fn a_header_that_says_otherwise_decides() {
    // All of it battery-backed, one chip of 32 KiB (SXROM), one of 8, and a volatile and a
    // battery-backed size on a board with no line for a second bank.
    for (ram, chr, saved) in [
        (0x80, 0, 2 * CHIP),
        (0x80, 4, 2 * CHIP),
        (0x90, 0, 4 * CHIP),
        (0x70, 0, CHIP),
        (TWO_CHIPS, 16, 2 * CHIP),
    ] {
        let mut m = board(ram, chr);
        assert_eq!(m.save_data().len(), saved, "{ram:02X}, chr {chr}");
        m.cpu_write(0x6000, 0x5A);
        assert_eq!(m.save_data()[0], 0x5A, "{ram:02X}, chr {chr}");
        assert!(!m.accepts_save_len(2 * saved), "{ram:02X}, chr {chr}");
    }
    // A Vs. System's work RAM is the cabinet's.
    let mut vs = image(TWO_CHIPS, 4);
    vs[7] |= 1;
    assert_eq!(parse(&vs).unwrap().1.save_data().len(), 2 * CHIP);
}

#[test]
fn a_state_from_before_loads() {
    for (chr, bank_1) in BOARDS {
        let szrom = chr > 1;
        let mut m = board(TWO_CHIPS, chr);
        m.cpu_write(0x6000, 0x11);
        let mut old = m.save_state();
        assert_eq!(old[0], if szrom { 3 } else { 2 }, "chr {chr}");
        old[0] = 2;
        let mut again = board(TWO_CHIPS, chr);
        again.load_state(&old).expect("a v3.8.2 state");
        chr0(&mut *again, bank_1);
        // To an SZROM's program both banks were the same bytes; it goes on with them.
        let want = if szrom { 0x11 } else { 0 };
        assert_eq!(again.cpu_read(0x6000), want, "chr {chr}");
        // A state of now keeps the two apart.
        again.cpu_write(0x6000, 0x22);
        let now = again.save_state();
        let mut third = board(TWO_CHIPS, chr);
        third.load_state(&now).expect("its own state");
        assert_eq!(third.save_state(), now, "chr {chr}");
        assert_eq!((third.sram()[0], third.sram()[CHIP]), (0x11, 0x22));
    }
    // The number means nothing on another board.
    let mut other = board(0x70, 0);
    let mut state = other.save_state();
    state[0] = 3;
    assert!(other.load_state(&state).is_err());
}

#[test]
fn a_unif_image_of_a_sorom_has_both_chips() {
    let unif = |name: &str, battery: bool| {
        let mut out = b"UNIF".to_vec();
        out.resize(32, 0);
        let prg = vec![0u8; 0x8000];
        let mut chunk = |id: &[u8; 4], data: &[u8]| {
            out.extend_from_slice(id);
            out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
            out.extend_from_slice(data);
        };
        chunk(b"MAPR", name.as_bytes());
        chunk(b"PRG0", &prg);
        if battery {
            chunk(b"BATR", &[1]);
        }
        parse(&out).expect("a board").1
    };
    for name in ["NES-SOROM\0", "sorom", "HVC-SOROM"] {
        let m = unif(name, true);
        assert_eq!((m.sram().len(), m.save_data().len()), (2 * CHIP, CHIP));
        assert_eq!(unif(name, false).sram().len(), 2 * CHIP, "{name}");
    }
    assert_eq!(unif("NES-SNROM", true).sram().len(), CHIP);
}

/// Bit 4 of an SZROM's CHR registers is the RAM's bank and no line of the CHR. With 24 or 48
/// KiB of it, which an image can have, the bit chose another bank there too.
#[test]
fn an_szrom_s_ram_bit_is_none_of_the_chr() {
    for chr in 2..=8u8 {
        let mut rom = image(0x77, chr);
        let len = rom.len();
        for (n, bank) in rom[len - usize::from(chr) * 0x2000..]
            .as_chunks_mut::<0x1000>()
            .0
            .iter_mut()
            .enumerate()
        {
            bank.fill(u8::try_from(n).unwrap());
        }
        let mut m = parse(&rom).expect("an SZROM").1;
        // One bank of 8 KiB by register 0, then two of 4 KiB, each by its own register.
        for (control, register, at) in [
            (0x0C, 0xA000, 0x0000),
            (0x1C, 0xA000, 0x0000),
            (0x1C, 0xC000, 0x1000),
        ] {
            serial(&mut *m, 0x8000, control);
            for bank in 0..chr * 2 {
                let unit = if control == 0x0C { bank & !1 } else { bank };
                serial(&mut *m, register, bank);
                assert_eq!(m.ppu_read(at), unit, "{chr} x 8 KiB, {at:#06x}");
                serial(&mut *m, register, bank | 0x10);
                assert_eq!(m.ppu_read(at), unit, "{chr} x 8 KiB, {at:#06x}, bit 4");
            }
        }
    }
}
