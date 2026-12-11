// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 487: AVE NINA-08, the unreleased *Maxivision 30-in-1* (v3.7.4).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_487` (local mirror
//! refreshed 2026-12-10); no reference-emulator source was read. The board
//! "contained both AVE and Color Dreams games completely unmodified, so the
//! board supports both original mappers' bankswitching schemes": an outer
//! register picks a chip and an inner format, NINA-03 (`m079_ave_nina03_06.rs`,
//! a `$4100` latch) for the first chip and Color Dreams (`m011_color_dreams.rs`,
//! a `$8000-$FFFF` latch) for the other two. Those two modules' register
//! formats are what the inner registers below follow; the outer register and
//! the chip/size arithmetic are the page's.
//!
//! ```text
//!   CPU $8000-$FFFF: 32 KiB window into 1536 KiB of PRG-ROM
//!   PPU $0000-$1FFF:  8 KiB window into 1536 KiB of CHR-ROM
//!
//!   $4180 (A~[01.. ...1 1... ....], mask $C180)  outer: D~[NMCB BBBb]
//!     b     PRG/CHR A15 if M = 0
//!     BBBB  PRG/CHR A19..A16 (A19 only matters when C = 1)
//!     C     0: first chip (512 KiB PRG + 512 KiB CHR), NINA-03 banking
//!           1: second and third chips (1024 KiB PRG + 1024 KiB CHR),
//!              Color Dreams banking
//!     M     0: 32 KiB inner banks, PRG/CHR A15 from b
//!           1: 64 KiB inner banks, PRG/CHR A15 from the inner register
//!     N     0: vertical mirroring ("horizontal arrangement")
//!           1: horizontal mirroring ("vertical arrangement")
//!
//!   $4100 (A~[01.. ...1 0... ....], mask $C180)  NINA-03 inner: D~[.... PcCC]
//!     CC  CHR A14..A13;  c  CHR A15 (M = 1 only);  P  PRG A15 (M = 1 only)
//!     "only active if $4180's C bit = 0"
//!
//!   $8000-$FFFF  Color Dreams inner: D~[.cCC ...P]
//!     P  PRG A15 (M = 1 only);  CC  CHR A14..A13;  c  CHR A15 (M = 1 only)
//!     "only active if $4180's C bit = 1"
//! ```
//!
//! "Emulators must not recognize writes to both inner bank registers at the
//! same time, as *Mermaids of Atlantis* retains GNROM writes to `$8000-$FFFF`
//! that must be ignored": with `C = 0` a `$8000` write changes nothing, and
//! with `C = 1` a `$4100` write changes nothing.
//!
//! **Address arithmetic.** The PRG and CHR images are the three chips in
//! order: the first 512 KiB of each is chip one, the next 1024 KiB chips two
//! and three. So with `C = 0` the 32 KiB PRG bank is `A18..A15` (16 banks; A19
//! is ignored, as the page says) and the 8 KiB CHR bank `A18..A13`; with
//! `C = 1` they are `16 + A19..A15` and `64 + A19..A13`, past the first chip.
//! A smaller image wraps each bank number modulo its bank count, as every
//! window in this crate does, so no register value indexes out of bounds.
//!
//! Choices the page does not make, each pinned by a test:
//!
//! - **One inner latch.** The two inner registers write one decoded latch
//!   (PRG A15, CHR A15..A13), each only while its format is active. The page
//!   says only that the inactive register is ignored; whether the board holds
//!   one latch or two is not stated. One latch means a game sees the inner
//!   bits it last wrote, in either format.
//! - **Power-on and reset.** Every register powers on at 0 (first chip,
//!   NINA-03 banking, 32 KiB banks, bank 0, vertical mirroring) and the
//!   header's mirroring is not consulted; a console reset keeps the registers
//!   (the trait default). The page gives neither.
//! - **No bus conflicts** on the Color Dreams register: the page does not
//!   mention any, and the games were written for boards that tolerate them.
//! - **CHR-ROM is required.** The page gives the board 1536 KiB of CHR-ROM; an
//!   image without CHR-ROM is refused rather than given RAM the board does
//!   not have.
//!
//! `BestEffort` (ADR 0011): page-only, and no dump of the unreleased cartridge
//! is staged.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_32K: usize = 0x8000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;

/// 32 KiB PRG banks on the first chip (512 KiB), before chips two and three.
const FIRST_CHIP_PRG_BANKS: usize = 16;
/// 8 KiB CHR banks on the first chip (512 KiB).
const FIRST_CHIP_CHR_BANKS: usize = 64;

/// `$4180` bit 7: nametable arrangement.
const OUTER_N: u8 = 0x80;
/// `$4180` bit 6: 64 KiB inner banks (A15 from the inner register).
const OUTER_M: u8 = 0x40;
/// `$4180` bit 5: second/third chip, Color Dreams banking.
const OUTER_C: u8 = 0x20;

/// The register an address in `$4020-$7FFF` decodes to, under mask `$C180`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LowReg {
    /// `$4100`: the NINA-03 inner register.
    Nina03,
    /// `$4180`: the outer register.
    Outer,
}

const fn decode_low(addr: u16) -> Option<LowReg> {
    match addr & 0xC180 {
        0x4100 => Some(LowReg::Nina03),
        0x4180 => Some(LowReg::Outer),
        _ => None,
    }
}

/// Mapper 487 (AVE NINA-08).
pub struct AveNina08 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// `$4180`, `[NMCB BBBb]`.
    outer: u8,
    /// The inner latch's PRG A15 (used when `M = 1`).
    inner_prg_a15: bool,
    /// The inner latch's CHR A15..A13 (A15 used when `M = 1`).
    inner_chr: u8,
}

impl AveNina08 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 32 KiB
    /// or CHR-ROM is not a non-zero multiple of 8 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_32K) {
            return Err(MapperError::Invalid(format!(
                "mapper 487 PRG-ROM size {} is not a non-zero multiple of 32 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 487 is a CHR-ROM board; CHR-ROM size {} is not a non-zero multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            outer: 0,
            inner_prg_a15: false,
            inner_chr: 0,
        })
    }

    const fn color_dreams_mode(&self) -> bool {
        self.outer & OUTER_C != 0
    }

    /// `A19..A16` from `$4180` bits 4-1.
    const fn outer_high(&self) -> usize {
        ((self.outer >> 1) & 0x0F) as usize
    }

    /// PRG A15 and CHR A15: `$4180`'s `b` in 32 KiB mode, the inner latch's
    /// bits in 64 KiB mode.
    const fn a15(&self) -> (usize, usize) {
        if self.outer & OUTER_M != 0 {
            (
                self.inner_prg_a15 as usize,
                ((self.inner_chr >> 2) & 1) as usize,
            )
        } else {
            let b = (self.outer & 1) as usize;
            (b, b)
        }
    }

    /// The 32 KiB PRG bank number, before wrapping to the image.
    const fn prg_bank(&self) -> usize {
        let (a15, _) = self.a15();
        if self.color_dreams_mode() {
            FIRST_CHIP_PRG_BANKS + ((self.outer_high() << 1) | a15)
        } else {
            ((self.outer_high() & 0x07) << 1) | a15
        }
    }

    /// The 8 KiB CHR bank number, before wrapping to the image.
    const fn chr_bank(&self) -> usize {
        let (_, a15) = self.a15();
        let low = (a15 << 2) | (self.inner_chr & 0x03) as usize;
        if self.color_dreams_mode() {
            FIRST_CHIP_CHR_BANKS + ((self.outer_high() << 3) | low)
        } else {
            ((self.outer_high() & 0x07) << 3) | low
        }
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let count = self.chr_rom.len() / CHR_BANK_8K;
        (self.chr_bank() % count) * CHR_BANK_8K + (addr as usize & (CHR_BANK_8K - 1))
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (addr as usize & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for AveNina08 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    /// Nothing on the board answers a read below `$8000`: the registers are
    /// write-only and there is no PRG-RAM.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let count = self.prg_rom.len() / PRG_BANK_32K;
        let bank = self.prg_bank() % count;
        self.prg_rom[bank * PRG_BANK_32K + (addr as usize & (PRG_BANK_32K - 1))]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x4020..=0x7FFF => match decode_low(addr) {
                Some(LowReg::Outer) => self.outer = value,
                // `[.... PcCC]`, only while C = 0.
                Some(LowReg::Nina03) if !self.color_dreams_mode() => {
                    self.inner_prg_a15 = value & 0x08 != 0;
                    self.inner_chr = value & 0x07;
                }
                _ => {}
            },
            // `[.cCC ...P]`, only while C = 1 (the *Mermaids of Atlantis*
            // rule: a `$8000` write with C = 0 is ignored).
            0x8000..=0xFFFF if self.color_dreams_mode() => {
                self.inner_prg_a15 = value & 0x01 != 0;
                self.inner_chr = (value >> 4) & 0x07;
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_rom[self.chr_offset(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if (0x2000..=0x3EFF).contains(&addr) {
            let off = self.nametable_offset(addr);
            self.vram[off] = value;
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.outer & OUTER_N != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 487,
            name: "AVE NINA-08 (487)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("outer".into(), format!("{:#04x}", self.outer)));
        info.prg_banks.push((
            "mode".into(),
            if self.color_dreams_mode() {
                "Color Dreams".into()
            } else {
                "NINA-03".into()
            },
        ));
        info.prg_banks
            .push(("PRG32K".into(), format!("{}", self.prg_bank())));
        info.chr_banks
            .push(("CHR8K".into(), format!("{}", self.chr_bank())));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.outer);
        out.push(u8::from(self.inner_prg_a15));
        out.push(self.inner_chr);
        out.extend_from_slice(&self.vram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = 4 + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        if data[2] > 1 || data[3] > 0x07 {
            return Err(MapperError::Invalid(format!(
                "mapper 487 inner latch {:#04x}/{:#04x} is not one the board holds",
                data[2], data[3]
            )));
        }
        self.outer = data[1];
        self.inner_prg_a15 = data[2] != 0;
        self.inner_chr = data[3];
        self.vram.copy_from_slice(&data[4..]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The full 1536 KiB + 1536 KiB board: every 32 KiB PRG bank and every
    /// 8 KiB CHR bank opens with its index.
    fn board() -> AveNina08 {
        let mut prg = vec![0u8; 48 * PRG_BANK_32K];
        for b in 0..48 {
            prg[b * PRG_BANK_32K] = b as u8;
        }
        let mut chr = vec![0u8; 192 * CHR_BANK_8K];
        for b in 0..192 {
            chr[b * CHR_BANK_8K] = b as u8;
        }
        AveNina08::new(prg.into_boxed_slice(), chr.into_boxed_slice()).unwrap()
    }

    fn banks(m: &mut AveNina08) -> (u8, u8) {
        (m.cpu_read(0x8000), m.ppu_read(0x0000))
    }

    /// Power-on: first chip, NINA-03 format, bank 0, vertical mirroring.
    #[test]
    fn m487_power_on_is_the_first_chip_bank_zero() {
        let mut m = board();
        assert_eq!(banks(&mut m), (0, 0));
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    /// `$4180`, mask `$C180`: A15 = 0, A14 = 1, A8 = 1, A7 = 1; and `$4100`
    /// is the same with A7 = 0. Other address bits are not compared.
    #[test]
    fn m487_register_decode_uses_mask_c180() {
        assert_eq!(decode_low(0x4180), Some(LowReg::Outer));
        assert_eq!(decode_low(0x41FF), Some(LowReg::Outer));
        assert_eq!(decode_low(0x7F80), Some(LowReg::Outer));
        assert_eq!(decode_low(0x4100), Some(LowReg::Nina03));
        assert_eq!(decode_low(0x5F7F), Some(LowReg::Nina03));
        assert_eq!(decode_low(0x4080), None, "A8 clear");
        assert_eq!(decode_low(0x4000), None);
        // A write to $41FF reaches the outer register.
        let mut m = board();
        m.cpu_write(0x41FF, OUTER_N);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    /// C = 0, M = 0: NINA-03 banking on the first chip. A18..A16 come from
    /// BBB, A15 from b; `$4100` supplies CHR A14..A13; A19 (bit 4) is ignored.
    #[test]
    fn m487_first_chip_32k_mode() {
        let mut m = board();
        // BBBb = 0101 1 -> A18..A15 = 1011 = 11.
        m.cpu_write(0x4180, 0b0000_1011);
        m.cpu_write(0x4100, 0b0000_0010); // CHR A14..A13 = 2
        // CHR: A18..A16 = 101, A15 = b = 1, A14..A13 = 10 -> 0b101110 = 46.
        assert_eq!(banks(&mut m), (11, 46));
        // A19 (outer bit 4) has no effect on the first chip.
        m.cpu_write(0x4180, 0b0001_1011);
        assert_eq!(banks(&mut m), (11, 46));
        // In 32 KiB mode the inner P and c bits do not reach A15.
        m.cpu_write(0x4100, 0b0000_1110); // P = 1, c = 1, CC = 2
        assert_eq!(banks(&mut m), (11, 46));
    }

    /// M = 1: A15 comes from the inner register's P and c, not from b.
    #[test]
    fn m487_64k_mode_takes_a15_from_the_inner_register() {
        let mut m = board();
        m.cpu_write(0x4180, OUTER_M | 0b0000_0100); // BBB = 010, b = 0
        m.cpu_write(0x4100, 0b0000_1001); // P = 1, c = 0, CC = 01
        // PRG A18..A15 = 010 1 = 5; CHR A18..A16 = 010, A15 = 0, CC = 01 -> 17.
        assert_eq!(banks(&mut m), (5, 17));
        m.cpu_write(0x4100, 0b0000_0111); // P = 0, c = 1, CC = 11
        // PRG 010 0 = 4; CHR 010 1 11 = 23.
        assert_eq!(banks(&mut m), (4, 23));
        // b is ignored in 64 KiB mode.
        m.cpu_write(0x4180, OUTER_M | 0b0000_0101);
        assert_eq!(banks(&mut m), (4, 23));
    }

    /// C = 1: Color Dreams banking on chips two and three, after the first
    /// chip's 512 KiB, with A19 in use. `$8000` writes `[.cCC ...P]`.
    #[test]
    fn m487_second_and_third_chips_color_dreams_mode() {
        let mut m = board();
        // C = 1, M = 1, BBBB = 1001 (A19 set), b = 0.
        m.cpu_write(0x4180, OUTER_C | OUTER_M | 0b0001_0010);
        m.cpu_write(0x8000, 0b0101_0001); // c = 1, CC = 01, P = 1
        // PRG = 16 + (1001 1) = 16 + 19 = 35; CHR = 64 + (1001 1 01) = 64 + 77 = 141.
        assert_eq!(banks(&mut m), (35, 141));
        // 32 KiB mode: A15 from b.
        m.cpu_write(0x4180, OUTER_C | 0b0000_0001); // BBBB = 0, b = 1
        m.cpu_write(0xFFFF, 0b0011_0000); // c = 0, CC = 11, P = 0
        // PRG = 16 + 1 = 17; CHR = 64 + (0000 1 11) = 71.
        assert_eq!(banks(&mut m), (17, 71));
    }

    /// "Emulators must not recognize writes to both inner bank registers at
    /// the same time, as Mermaids of Atlantis retains GNROM writes to
    /// $8000-$FFFF that must be ignored."
    #[test]
    fn m487_only_the_active_inner_register_is_recognised() {
        let mut m = board();
        m.cpu_write(0x4100, 0b0000_0001);
        assert_eq!(m.ppu_read(0x0000), 1);
        // C = 0: a $8000 write (GNROM-style) is ignored.
        m.cpu_write(0x8000, 0b0011_0001);
        assert_eq!(banks(&mut m), (0, 1));
        // C = 1: $4100 is ignored, $8000 is live.
        m.cpu_write(0x4180, OUTER_C);
        m.cpu_write(0x4100, 0b0000_0011);
        assert_eq!(banks(&mut m), (16, 65), "the $4100 write was ignored");
        m.cpu_write(0x8000, 0b0010_0000);
        assert_eq!(banks(&mut m), (16, 66));
    }

    #[test]
    fn m487_mirroring_bit() {
        let mut m = board();
        m.cpu_write(0x4180, OUTER_N);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.ppu_write(0x2000, 0x5A);
        assert_eq!(m.ppu_read(0x2400), 0x5A, "horizontal: $2000 = $2400");
        m.cpu_write(0x4180, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert_eq!(m.ppu_read(0x2800), 0x5A, "vertical: $2000 = $2800");
    }

    #[test]
    fn m487_small_image_wraps_and_registers_read_open_bus() {
        let mut prg = vec![0u8; 2 * PRG_BANK_32K];
        prg[PRG_BANK_32K] = 1;
        let mut m = AveNina08::new(
            prg.into_boxed_slice(),
            vec![0u8; CHR_BANK_8K].into_boxed_slice(),
        )
        .unwrap();
        m.cpu_write(0x4180, OUTER_C | 0b0001_1111);
        assert_eq!(m.cpu_read(0x8000), 1, "bank 47 of 2 wraps to 1");
        assert!(m.cpu_read_unmapped(0x4180));
        assert!(m.cpu_read_unmapped(0x6000));
        assert!(!m.cpu_read_unmapped(0x8000));
    }

    #[test]
    fn m487_refuses_a_chr_ram_image() {
        let r = AveNina08::new(vec![0u8; PRG_BANK_32K].into_boxed_slice(), Box::new([]));
        assert!(r.is_err());
    }

    #[test]
    fn m487_state_round_trips_and_refuses_bad_latches() {
        let mut m = board();
        m.cpu_write(0x4180, OUTER_C | OUTER_M | OUTER_N | 0b0000_0110);
        m.cpu_write(0x8000, 0b0110_0001);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(banks(&mut m2), banks(&mut m));
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(m2.ppu_read(0x2001), 0x77);

        let mut bad = blob.clone();
        bad[3] = 0x08;
        let mut m3 = board();
        assert!(m3.load_state(&bad).is_err());
        assert_eq!(banks(&mut m3), (0, 0), "a refused state changes nothing");
        assert!(m3.load_state(&blob[..3]).is_err());
    }
}
