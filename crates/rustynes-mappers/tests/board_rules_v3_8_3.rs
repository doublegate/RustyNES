// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.8.3, emulation epoch 16: rules of the boards' own pages that were not followed. Each
//! through `parse`, since a header decides most of them.

use rustynes_mappers::{Mapper, Mirroring, parse, parse_fds};

/// An image whose 8 KiB PRG banks and 1 KiB CHR banks are filled with their numbers. NES 2.0
/// with `sub`, iNES 1.0 without.
struct Image {
    mapper: u8,
    sub: Option<u8>,
    /// 16 KiB and 8 KiB units.
    prg: u8,
    chr: u8,
    flags: u8,
    /// Header bytes 10 and 11.
    ram: [u8; 2],
}

impl Image {
    const fn new(mapper: u8, sub: Option<u8>, prg: u8, chr: u8) -> Self {
        Self {
            mapper,
            sub,
            prg,
            chr,
            flags: 0,
            ram: [7, 0],
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut rom = vec![0u8; 16];
        rom[..4].copy_from_slice(b"NES\x1A");
        (rom[4], rom[5]) = (self.prg, self.chr);
        rom[6] = self.mapper << 4 | self.flags;
        rom[7] = self.mapper & 0xF0;
        if let Some(sub) = self.sub {
            rom[7] |= 0x08;
            rom[8] = sub << 4;
            rom[10..12].copy_from_slice(&self.ram);
        }
        for bank in 0..self.prg * 2 {
            rom.extend([bank; 0x2000]);
        }
        for bank in 0..usize::from(self.chr) * 8 {
            rom.extend([bank.to_le_bytes()[0]; 0x400]);
        }
        rom
    }

    fn board(&self) -> Box<dyn Mapper> {
        parse(&self.bytes()).expect("a board").1
    }
}

/// An image that is not a power of two long is several chips behind one set of address
/// lines, and each of its banks has a number. With `& (banks - 1)` some had none.
#[test]
fn every_bank_can_be_reached() {
    for prg in [3u8, 5, 6, 10, 12] {
        let mut m = Image::new(4, None, prg, 3).board();
        for bank in 0..prg * 2 {
            m.cpu_write(0x8000, 6);
            m.cpu_write(0x8001, bank);
            m.cpu_write(0x8000, 7);
            m.cpu_write(0x8001, bank);
            assert_eq!(
                (m.cpu_read(0x8000), m.cpu_read(0xA000)),
                (bank, bank),
                "MMC3 {prg}"
            );
        }
        for bank in 0..24 {
            m.cpu_write(0x8000, 2);
            m.cpu_write(0x8001, bank);
            assert_eq!(m.ppu_read(0x1000), bank, "MMC3 CHR");
        }
    }
    for prg in [3u8, 20, 40] {
        let mut m = Image::new(2, None, prg, 0).board();
        for bank in 0..prg {
            m.cpu_write(0x8000, bank);
            assert_eq!(m.cpu_read(0x8000), bank * 2, "UxROM {prg}");
        }
    }
    let mut m = Image::new(3, Some(1), 1, 20).board();
    for bank in 0..20 {
        m.cpu_write(0x8000, bank);
        assert_eq!(m.ppu_read(0), bank * 8, "CNROM");
    }
}

/// `NES_2_0_submappers`: 0 is each board's usual behaviour, 1 has no bus conflicts, and 2
/// ANDs the byte with the ROM's.
#[test]
fn a_submapper_says_whether_there_are_bus_conflicts() {
    for (mapper, usual) in [(2, false), (3, true), (7, false)] {
        for (sub, conflicts) in [
            (None, usual),
            (Some(0), usual),
            (Some(1), false),
            (Some(2), true),
        ] {
            let chr = if mapper == 3 { 4 } else { 0 };
            let prg = if mapper == 3 { 2 } else { 8 };
            let mut m = Image::new(mapper, sub, prg, chr).board();
            // From a bank whose bytes are all 1: only bit 0 gets through a conflict.
            let from = if mapper == 7 { 0x8000 + 0x2000 } else { 0x8000 };
            let from = if mapper == 2 { 0xC000 } else { from };
            let byte = m.cpu_read(from);
            m.cpu_write(from, 0x03);
            let got = 0x03 & if conflicts { byte } else { 0xFF };
            let read = match mapper {
                2 => m.cpu_read(0x8000) / 2,
                3 => m.ppu_read(0) / 8,
                _ => m.cpu_read(0x8000) / 4,
            };
            assert_eq!(read, got, "mapper {mapper} submapper {sub:?}");
        }
    }
}

/// `Color_Dreams`, "Submappers": 1 has no bus conflicts, 2 ANDs. The page would have an
/// unknown board (0) without them, and says that every released game has them: it keeps them.
#[test]
fn a_color_dreams_submapper_1_has_no_bus_conflicts() {
    for (sub, conflicts) in [
        (None, true),
        (Some(0), true),
        (Some(1), false),
        (Some(2), true),
    ] {
        let mut m = Image::new(11, sub, 8, 16).board();
        // $8000 holds 0 in bank 0, which a conflict lets nothing through.
        m.cpu_write(0x8000, 0x52);
        let want = if conflicts { (0, 0) } else { (2 * 4, 5 * 8) };
        assert_eq!((m.cpu_read(0x8000), m.ppu_read(0)), want, "{sub:?}");
    }
}

/// `Taito_X1_005`: "All registers exist at $7EFx and mirrored at $7E7x because the CPU A7
/// line is ignored", and the arrangement's "is not mirrored at $7EF7".
#[test]
fn the_x1_005_ignores_a7_and_has_no_second_mirroring_register() {
    for base in [0x7EF0u16, 0x7E70] {
        let mut m = Image::new(80, None, 8, 16).board();
        for (reg, value) in [(0, 6), (1, 8), (2, 21), (3, 22), (4, 23), (5, 24)] {
            m.cpu_write(base + reg, value);
        }
        let chr = [0, 0x0400, 0x0800, 0x0C00, 0x1000, 0x1400, 0x1800, 0x1C00];
        assert_eq!(chr.map(|a| m.ppu_read(a)), [6, 7, 8, 9, 21, 22, 23, 24]);
        for (reg, value) in [(0xA, 3), (0xC, 5), (0xE, 7)] {
            m.cpu_write(base + reg, value);
        }
        assert_eq!([0x8000, 0xA000, 0xC000].map(|a| m.cpu_read(a)), [3, 5, 7]);
        m.cpu_write(base + 6, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical, "{base:04X}");
        m.cpu_write(base + 7, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical, "{base:04X}");
        m.cpu_write(base + 8, 0xA3);
        m.cpu_write(base + 9, 0xA3);
        m.cpu_write(0x7F12, 0x5A);
        assert_eq!(m.cpu_read(0x7F92), 0x5A, "{base:04X}: the RAM");
        // The neighbours are no registers.
        for other in [0x7E6Eu16, 0x7E80, 0x7EE0, 0x7D7A, 0x7D7E] {
            m.cpu_write(other, 1);
        }
        assert_eq!([0x8000, 0xA000, 0xC000].map(|a| m.cpu_read(a)), [3, 5, 7]);
    }
}

/// `$A001` bit 7 clear: "reads from the PRG RAM region [...] return open bus".
#[test]
fn a_disabled_mmc3_ram_floats() {
    let mut m = Image::new(4, None, 2, 1).board();
    m.cpu_write(0x6000, 0x55);
    assert!(!m.cpu_read_unmapped(0x6000));
    m.cpu_write(0xA001, 0x00);
    assert!(m.cpu_read_unmapped(0x6000));
    m.cpu_write(0xA001, 0x80);
    assert_eq!(
        (m.cpu_read_unmapped(0x6000), m.cpu_read(0x6000)),
        (false, 0x55)
    );
}

/// The CHR-RAM of the two big multicart boards is behind their bank registers, as much of it
/// as the header says.
#[test]
fn large_chr_ram_is_banked() {
    for (mapper, sub, low) in [(268u16, 0u8, 1u8), (176, 0, 0), (176, 2, 0)] {
        for (size, banks) in [(12u8, 256usize), (9, 32), (7, 8)] {
            let mut image = Image::new(mapper.to_le_bytes()[0], Some(sub), 8, 0);
            image.ram = [0, size];
            let mut rom = image.bytes();
            rom[8] |= low;
            let mut m = parse(&rom).expect("a board").1;
            let select = |m: &mut Box<dyn Mapper>, bank: u8| {
                m.cpu_write(0x8000, 2);
                m.cpu_write(0x8001, bank);
            };
            for bank in (0..=255u8).rev() {
                select(&mut m, bank);
                m.ppu_write(0x1005, bank);
            }
            for bank in 0..=255u8 {
                select(&mut m, bank);
                let want = usize::from(bank) % banks;
                assert_eq!(
                    usize::from(m.ppu_read(0x1005)),
                    want,
                    "{mapper}/{sub}, {size}"
                );
            }
        }
    }
}

/// "PPU Banking Style ($B003)": each mode's registers and address line, for the pattern
/// tables and for the nametables, those from CHR-ROM included.
#[test]
fn the_vrc6_banking_styles() {
    // Registers R0 to R7, all odd so that a cleared or an ignored LSB shows.
    const R: [u8; 8] = [0x11, 0x13, 0x15, 0x17, 0x19, 0x1B, 0x1D, 0x1F];
    let mut m = Image::new(24, None, 8, 32).board();
    for (n, &bank) in (0u16..).zip(&R) {
        m.cpu_write(0xD000 + n / 4 * 0x1000 + n % 4, bank);
    }
    let patterns =
        |m: &mut Box<dyn Mapper>| [0u16, 1, 2, 3, 4, 5, 6, 7].map(|n| m.ppu_read(n * 0x400));
    m.cpu_write(0xB003, 0x20);
    assert_eq!(patterns(&mut m), R);
    m.cpu_write(0xB003, 0x21);
    assert_eq!(
        patterns(&mut m),
        [0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17]
    );
    m.cpu_write(0xB003, 0x01);
    assert_eq!(
        patterns(&mut m),
        [0x11, 0x11, 0x13, 0x13, 0x15, 0x15, 0x17, 0x17]
    );
    for mode in [2, 3] {
        m.cpu_write(0xB003, 0x20 | mode);
        assert_eq!(
            patterns(&mut m),
            [0x11, 0x13, 0x15, 0x17, 0x18, 0x19, 0x1A, 0x1B]
        );
    }
    // The page's nametable tables, R6 = $1D and R7 = $1F: "even" and "odd" of each.
    let (e6, o6, e7, o7) = (0x1C, 0x1D, 0x1E, 0x1F);
    let four = [0x19, 0x1B, 0x1D, 0x1F];
    for (style, tables) in [
        (0x0, [e6, o6, e7, o7]),
        (0x4, [e6, e7, o6, o7]),
        (0x8, [e6, e6, e7, e7]),
        (0xC, [o6, o7, o6, o7]),
        (0x1, four),
        (0x5, four),
        (0x9, four),
        (0xD, four),
        (0x2, [o6, o7, o6, o7]),
        (0x6, [o6, o6, o7, o7]),
        (0xA, [o6, o7, o6, o7]),
        (0xE, [o6, o6, o7, o7]),
        (0x3, [e6, e7, o6, o7]),
        (0x7, [e6, o6, e7, o7]),
        (0xB, [o6, o7, o6, o7]),
        (0xF, [e6, e6, e7, e7]),
    ] {
        m.cpu_write(0xB003, 0x30 | style);
        let rom = [0u16, 1, 2, 3].map(|t| m.nametable_fetch(0x2000 + t * 0x400));
        assert_eq!(rom, tables.map(Some), "${style:X}, from CHR-ROM");
        m.cpu_write(0xB003, 0x20 | style);
        for (t, page) in (0u16..).zip(tables) {
            assert_eq!(m.nametable_fetch(0x2000 + t * 0x400), None);
            let at = m.nametable_address(0x2005 + t * 0x400);
            assert_eq!(
                at,
                u16::from(page & 1) * 0x400 + 5,
                "${style:X}, from CIRAM"
            );
        }
    }
    for (style, mirroring) in [
        (0x20, Mirroring::Vertical),
        (0x24, Mirroring::Horizontal),
        (0x28, Mirroring::SingleScreenA),
        (0x2C, Mirroring::SingleScreenB),
    ] {
        m.cpu_write(0xB003, style);
        assert_eq!(m.current_mirroring(), mirroring);
    }
    // Bit 7 puts the RAM on the bus.
    m.cpu_write(0xB003, 0xA0);
    m.cpu_write(0x6000, 0x5A);
    m.cpu_write(0xB003, 0x20);
    m.cpu_write(0x6000, 0x11);
    assert!(m.cpu_read_unmapped(0x6000));
    let state = m.save_state();
    m.cpu_write(0xB003, 0xA0);
    assert_eq!(
        (m.cpu_read_unmapped(0x6000), m.cpu_read(0x6000)),
        (false, 0x5A)
    );
    m.load_state(&state).expect("its own state");
    assert!(m.cpu_read_unmapped(0x6000));
    // One of v3.8.2 has the mirroring there, and the RAM was always on.
    let mut old = state;
    (old[0], old[11]) = (3, 0);
    m.load_state(&old).expect("an older state");
    assert_eq!(
        (m.current_mirroring(), m.cpu_read(0x6000)),
        (Mirroring::Horizontal, 0x5A)
    );
    old[11] = 6;
    assert!(m.load_state(&old).is_err());
}

/// `INES_Mapper_019`: "the upper nybble must be equal to b0100 to enable writes", and the
/// lower four protect 2 KiB each.
#[test]
fn the_namco_163_protects_its_ram() {
    let mut m = Image::new(19, None, 8, 16).board();
    let windows = [0x6000u16, 0x6800, 0x7000, 0x7800];
    let written = |m: &mut Box<dyn Mapper>, value: u8| {
        windows.map(|at| {
            m.cpu_write(at, value);
            m.cpu_read(at) == value
        })
    };
    assert_eq!(written(&mut m, 1), [true; 4], "as it starts");
    m.cpu_write(0xF800, 0x45);
    assert_eq!(written(&mut m, 2), [false, true, false, true]);
    let state = m.save_state();
    // The address of the sound RAM, which the music sets.
    m.cpu_write(0xF800, 0xC0);
    assert_eq!(written(&mut m, 3), [false; 4]);
    m.load_state(&state).expect("its own state");
    assert_eq!(written(&mut m, 4), [false, true, false, true]);
    let mut old = state;
    old[0] = 4;
    old.pop();
    m.load_state(&old).expect("an older state");
    assert_eq!(written(&mut m, 5), [true; 4]);
}

/// An NES 2.0 header that states no RAM is of a board without any. States of v3.8.2, which
/// had 8 KiB there, still load.
#[test]
fn a_board_without_ram_has_none() {
    for (mapper, sub, enable) in [(1, 0, None), (21, 1, Some(0x9004)), (23, 1, Some(0x9002))] {
        let mut image = Image::new(mapper, Some(sub), 8, 16);
        let with = image.board();
        image.ram = [0, 0];
        let mut m = image.board();
        if let Some(enable) = enable {
            m.cpu_write(enable, 1);
        }
        m.cpu_write(0x6000, 0x5A);
        assert!(m.cpu_read_unmapped(0x6000), "mapper {mapper}");
        assert_eq!(m.sram(), []);
        let own = m.save_state();
        assert_eq!(own.len() + 0x2000, with.save_state().len());
        m.load_state(&with.save_state()).expect("a state of v3.8.2");
        m.load_state(&own).expect("its own state");
        // With a battery there is something to keep, whatever the size byte says.
        image.flags = 2;
        assert_eq!(image.board().sram().len(), 0x2000, "mapper {mapper}");
    }
}

/// A trainer is at `$7000-$71FF` when the program starts.
#[test]
fn a_trainer_is_in_the_ram() {
    for mapper in [0, 1, 4] {
        let mut image = Image::new(mapper, None, 2, 1);
        image.flags = 4;
        let mut rom = image.bytes();
        rom.splice(16..16, (0..512u16).map(|i| i.to_le_bytes()[0] ^ 0xA5));
        let mut m = parse(&rom).expect("a board").1;
        let got = [0x6FFF, 0x7000, 0x7001, 0x71FF, 0x7200].map(|at| m.cpu_read(at));
        assert_eq!(got, [0, 0xA5, 0xA4, 0x5A, 0], "mapper {mapper}");
        assert_eq!(m.cpu_read(0xE000), 3, "and the program after it");
    }
}

/// A UNIF board by its name.
fn unif(name: &str, mirroring: u8, prg: usize) -> Vec<u8> {
    let mut file = b"UNIF".to_vec();
    file.extend(7u32.to_le_bytes());
    file.resize(32, 0);
    let rom: Vec<u8> = (0..prg).map(|i| (i / 0x2000).to_le_bytes()[0]).collect();
    let chunks: [(&[u8; 4], &[u8]); 4] = [
        (b"MAPR", name.as_bytes()),
        (b"MIRR", &[mirroring]),
        (b"PRG0", &rom),
        (b"CHR0", &rom[..0x2000]),
    ];
    for (id, body) in chunks {
        file.extend(id);
        file.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        file.extend(body);
    }
    file
}

#[test]
fn unif_boards_are_the_ones_named() {
    // MIRR 3 is one screen, which an NES 2.0 header has not; 4 is four.
    let four = |byte| {
        parse(&unif("NES-NROM-256", byte, 0x8000))
            .unwrap()
            .0
            .mirroring
    };
    assert_ne!(four(3), Mirroring::FourScreen);
    assert_eq!(four(4), Mirroring::FourScreen);
    // The multicarts with nothing at $6000 are not given RAM there.
    let (_, m) = parse(&unif("BMC-SuperHIK8in1", 0, 0x4_0000)).expect("mapper 45");
    assert_eq!(m.sram(), []);
    let (_, m) = parse(&unif("NES-TLROM", 0, 0x4_0000)).expect("mapper 4");
    assert_eq!(m.sram().len(), 0x2000);
    let mapper = |name| {
        let cart = parse(&unif(name, 0, 0x1_0000)).expect("a board").0;
        (cart.mapper_id, cart.submapper)
    };
    assert_eq!(mapper("NES-TKSROM"), (118, 0));
    for name in ["NES-NINA-001", "NINA-002", "AVE-NINA-01", "AVE-NINA-02"] {
        assert_eq!(mapper(name), (34, 1), "{name}");
    }
    assert_eq!(mapper("NES-BNROM"), (34, 0));
}

/// A QD side has two bytes of CRC after each block, which a `.fds` side has not.
#[test]
fn a_qd_side_is_read_to_its_end() {
    // CRC-16/KERMIT, "the '1' bit at the end of the gap is included".
    let crc = |block: &[u8]| {
        let bytes = [&[0x80], block, &[0, 0]].concat();
        let mut crc = 0u32;
        for byte in bytes {
            crc |= u32::from(byte) << 16;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    crc >> 1 ^ 0x8408
                } else {
                    crc >> 1
                };
            }
        }
        u16::try_from(crc).unwrap().to_le_bytes()
    };
    let mut info = vec![0x01];
    info.extend_from_slice(b"*NINTENDO-HVC*");
    info.resize(56, 0x11);
    let mut header = vec![0x03; 13];
    header.extend_from_slice(&[0x00, 0x02, 0x00]);
    let mut data = vec![0x04];
    data.resize(1 + 0x200, 0x5A);
    let blocks = [info, vec![0x02, 0x01], header, data];
    let mut qd = Vec::new();
    for block in &blocks {
        qd.extend_from_slice(block);
        qd.extend_from_slice(&crc(block));
    }
    qd.resize(65_536, 0);
    let two = [qd.clone(), qd.clone()].concat();
    for (image, sides) in [(&qd, 1), (&two, 2)] {
        let disk = parse_fds(image).expect("a disk");
        assert_eq!(disk.side_count(), sides);
        for n in 0..sides {
            let mut want = blocks.concat();
            want.resize(65_500, 0);
            assert!(disk.side(n) == want, "side {n}");
        }
    }
    // 65536 bytes of a `.fds` side are that side.
    let mut plain = blocks.concat();
    plain.resize(65_536, 0);
    assert!(parse_fds(&plain).expect("a disk").side(0) == &plain[..65_500]);
}
