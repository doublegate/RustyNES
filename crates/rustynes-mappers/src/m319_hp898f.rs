// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 319: the HP-898F / KD-7/9-E multicart (NES 2.0).
//!
//! Written from the NESdev page
//! [NES 2.0 Mapper 319](https://www.nesdev.org/wiki/NES_2.0_Mapper_319)
//! (fetched 2026-12-08). Boards: **HP-898F** and **KD-7/9-E**; the UNIF board
//! name is **BMC-HP898F**. Used by *Prima Soft 9999999-in-1*, *Olympic 2000
//! 1000000-in-1*, *4-in-1 (0207)*, *4-in-1 (0210)*, *4-in-1 (KG-443)* and
//! *9999999-in-1 (KD-6037-B)*. No IRQ and no on-cart audio.
//!
//! ```text
//! CPU $8000-$BFFF  16 KiB switchable PRG-ROM bank
//! CPU $C000-$FFFF  16 KiB switchable PRG-ROM bank
//! PPU $0000-$1FFF   8 KiB switchable CHR-ROM bank
//! ```
//!
//! Registers (the page's two tables):
//!
//! ```text
//! $6004  Mask: $6004        MDaB C...
//!                           M = mirroring (0 = horizontal, 1 = vertical)
//!                           D = PRG A14 mode (0 = A14 = a, 1 = A14 = CPU A14)
//!                           a = PRG A14 when D = 0
//!                           B = PRG A16
//!                           C = PRG A15
//!                           bits 2-0 ignored
//!
//! $6000  (see "CHR register decode" below)   CCCC ....
//!                           C = 8 KiB CHR-ROM bank at PPU $0000-$1FFF
//!
//! $5FF0  Mask: probably $F000   .P.. ....
//!                           P = solder-pad value
//! ```
//!
//! D = 0 is NROM-128: both 16 KiB windows show the same bank (A14 comes from
//! register bit 5). D = 1 is NROM-256: the two windows are the low and high
//! halves of one 32 KiB region (A14 comes from the CPU address line).
//!
//! # Decisions the page does not make
//!
//! * **Power-on state.** The page is silent. This model seeds bit 7 of
//!   `$6004` (mirroring) from the iNES/NES 2.0 header's mirroring bit, so an
//!   image whose header alone describes the board renders as it claims, and
//!   powers the rest of the register up at 0: NROM-128 with PRG bank 0 in both
//!   windows. A non-H/V header bit (four-screen / mapper-controlled) is treated
//!   as horizontal. This is a choice pinned by
//!   `power_on_maps_bank_zero_to_both_windows`; the page documents no power-on
//!   value.
//! * **CHR register decode.** The page prints "Mask: `$6004`" on the `$6000`
//!   register too, which is a copy-paste artifact: the PRG register already
//!   decodes `(addr & $6004) == $6004`. The two registers cannot share that
//!   decode and still be distinct addresses, so, reading the register table
//!   ($6000 and $6004) together with the mask, the CHR register is the
//!   complementary half of the same window: `(addr & $6004) == $6000`
//!   (i.e. A14:A13 = 11 and A2 = 0). The PRG register is
//!   `(addr & $6004) == $6004`. Both therefore alias every 8 bytes across
//!   `$6000-$7FFF` (A12:A3, A1:A0 are not decoded).
//! * **Register-window extent.** The decode is confined to `$6000-$7FFF`.
//!   Read literally, mask `$6004` does not compare A15, which would alias the
//!   registers into `$E000-$FFFF`; that is almost certainly the wiki's
//!   don't-care notation for a window that /ROMSEL keeps out of PRG space, and
//!   a write to a PRG-ROM address changing CHR banking would be a bug, so it
//!   is not modelled. Pinned by
//!   `register_window_aliases_every_eight_bytes`.
//! * **Solder pad.** The page gives the register as "probably `$F000`" and
//!   does not say what the pad changes. The pad is modelled as **0**, the
//!   unbridged factory state (a bridged pad is the variant the page does not
//!   describe), is read back in bit 6 of any `$5000-$5FFF` read, and has no
//!   modelled effect on banking (the page describes none). Only bit 6 is
//!   driven; the rest of the byte is open bus (`cpu_read_driven_mask` =
//!   `$40` there). Pinned by `solder_pad_reads_zero_and_drives_only_bit_six`.
//!
//! # Not modelled
//!
//! * **UNIF images.** `BMC-HP898F` is **not** in this crate's UNIF board
//!   lookup (`unif::board_to_mapper`): the loader strips the `BMC-` prefix and
//!   finds no `HP898F` entry, so a `.unf` carrying that board name is
//!   rejected with the "not a known/implemented board" error during board
//!   resolution, before a mapper is constructed. Adding that mapping is a
//!   separate loader change. Even with a mapping, the page's bank-order repair
//!   for the public *Prima Soft 9999999-in-1* image (16 KiB PRG banks stored
//!   in a mixed order; correct order UNIF banks 0, 4, 1, 5, 2, 6, 3, 7) is
//!   unmodelled: this mapper assumes the PRG bytes are already in the board's
//!   order.
//! * Bus conflicts. The page does not mention them and the registers are in
//!   the `$6000-$7FFF` window, so none are added speculatively.
//! * PRG-RAM / battery saves. The page describes CHR-ROM and no work RAM; none
//!   is provided. Reads in `$6000-$7FFF` are open bus.
//!
//! See `docs/mappers.md` §Mapper coverage matrix.

#![allow(
    clippy::cast_possible_truncation,
    clippy::doc_markdown,
    clippy::missing_const_for_fn
)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError, mirroring_name};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

const SAVE_STATE_VERSION: u8 = 1;

/// Solder-pad value at `$5FF0` bit 6. The page does not state it; 0 is the
/// choice recorded in the module docs and pinned by a test.
const SOLDER_PAD_DEFAULT: bool = false;

/// HP-898F / KD-7/9-E multicart (NES 2.0 mapper 319). See the module docs.
pub struct Hp898f {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// The `$6004` register: `MDaB C...`.
    prg_reg: u8,
    /// The `$6000` register. Only the high nibble is a bank.
    chr_reg: u8,
    /// The `$5FF0` solder-pad input. A hardware constant, not mutable state.
    solder_pad: bool,
}

impl Hp898f {
    /// Construct a mapper 319 board.
    ///
    /// `mirroring` is the header's power-on value for register bit 7 (the page
    /// states no power-on value); see the module docs.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG-ROM is empty or not a multiple of
    /// 16 KiB, or CHR-ROM is empty or not a multiple of 8 KiB. The board has
    /// CHR-ROM only.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 319 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 319 CHR-ROM size {} is not a non-zero multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        let prg_reg = if mirroring == Mirroring::Vertical {
            0x80
        } else {
            0x00
        };
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            prg_reg,
            chr_reg: 0,
            solder_pad: SOLDER_PAD_DEFAULT,
        })
    }

    /// The 16 KiB PRG bank the `$6004` bits select for `addr`.
    ///
    /// Bank = `[A16 A15 A14]` = `[D4 D3 (D6 ? CPU A14 : D5)]`.
    fn prg_bank(&self, addr: u16) -> usize {
        let a14 = if self.prg_reg & 0x40 != 0 {
            usize::from(addr >= 0xC000)
        } else {
            usize::from(self.prg_reg & 0x20 != 0)
        };
        (usize::from((self.prg_reg >> 3) & 0x03) << 1) | a14
    }

    /// The 8 KiB CHR bank from the `$6000` high nibble.
    fn chr_bank(&self) -> usize {
        usize::from((self.chr_reg >> 4) & 0x0F)
    }

    /// Live mirroring from `$6004` bit 7.
    fn mirroring(&self) -> Mirroring {
        if self.prg_reg & 0x80 != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        }
    }

    /// The solder-pad byte: only bit 6 is driven.
    fn pad_value(&self) -> u8 {
        u8::from(self.solder_pad) << 6
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03;
        let local = usize::from(addr) & (NAMETABLE_SIZE - 1);
        let physical = self.mirroring().physical_bank(table as u8);
        physical * NAMETABLE_SIZE + local
    }
}

impl Mapper for Hp898f {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    // No IRQ, no audio, no per-CPU-cycle state: the bus skips all four
    // per-cycle dispatches for this board.
    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            // Solder pad, mask "probably $F000".
            0x5000..=0x5FFF => self.pad_value(),
            0x8000..=0xFFFF => {
                let count = (self.prg_rom.len() / PRG_BANK_16K).max(1);
                let bank = self.prg_bank(addr) % count;
                self.prg_rom[bank * PRG_BANK_16K + (usize::from(addr) & 0x3FFF)]
            }
            // $6000-$7FFF holds write-only registers; reads stay open bus.
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if (0x6000..=0x7FFF).contains(&addr) {
            match addr & 0x6004 {
                0x6000 => self.chr_reg = value,
                0x6004 => self.prg_reg = value,
                _ => {}
            }
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            // The solder-pad input drives bit 6; the bus must not float it.
            0x5000..=0x5FFF => false,
            // No PRG-RAM and no readable register in this window (the
            // solder-pad arm above keeps $5000-$5FFF out of it).
            0x4020..=0x7FFF => true,
            _ => false,
        }
    }

    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        if (0x5000..=0x5FFF).contains(&addr) {
            0x40
        } else {
            0xFF
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let count = (self.chr_rom.len() / CHR_BANK_8K).max(1);
                let bank = self.chr_bank() % count;
                self.chr_rom[bank * CHR_BANK_8K + usize::from(addr)]
            }
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if let 0x2000..=0x3EFF = addr {
            let off = self.nametable_offset(addr);
            self.vram[off] = value;
        }
        // CHR is ROM: pattern writes have no effect.
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring()
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 319,
            name: "HP-898F / KD-7/9-E (319)".into(),
            mirroring: mirroring_name(self.mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("$8000".into(), format!("{:#04x}", self.prg_bank(0x8000))));
        info.prg_banks
            .push(("$C000".into(), format!("{:#04x}", self.prg_bank(0xC000))));
        info.chr_banks
            .push(("CHR".into(), format!("{:#04x}", self.chr_bank())));
        info.extra.push((
            "mode".into(),
            if self.prg_reg & 0x40 != 0 {
                "NROM-256"
            } else {
                "NROM-128"
            }
            .into(),
        ));
        info.extra.push((
            "solder_pad".into(),
            format!("{}", u8::from(self.solder_pad)),
        ));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(3 + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_reg);
        out.push(self.chr_reg);
        out.extend_from_slice(&self.vram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = 3 + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        self.prg_reg = data[1];
        self.chr_reg = data[2];
        self.vram.copy_from_slice(&data[3..]);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    /// Every 16 KiB bank opens and closes with its own index, so a wrong bank
    /// is visible at either end of the window.
    fn synth_prg(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * PRG_BANK_16K];
        for b in 0..banks {
            v[b * PRG_BANK_16K] = b as u8;
            v[b * PRG_BANK_16K + PRG_BANK_16K - 1] = b as u8;
        }
        v.into_boxed_slice()
    }

    /// Every 8 KiB CHR bank opens and closes with its own index.
    fn synth_chr(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_8K];
        for b in 0..banks {
            v[b * CHR_BANK_8K] = b as u8;
            v[b * CHR_BANK_8K + CHR_BANK_8K - 1] = b as u8;
        }
        v.into_boxed_slice()
    }

    fn board(mirroring: Mirroring) -> Hp898f {
        Hp898f::new(synth_prg(8), synth_chr(4), mirroring).unwrap()
    }

    /// A NES 2.0 image declaring mapper 319, 16 x 16 KiB PRG and 2 x 8 KiB CHR.
    fn synth_rom_319() -> Vec<u8> {
        let mut v = vec![0u8; 16];
        v[0..4].copy_from_slice(b"NES\x1A");
        v[4] = 16; // 16 x 16 KiB PRG
        v[5] = 2; // 2 x 8 KiB CHR
        v[6] = 0xF0 | 0x01; // mapper low nibble F, vertical mirroring
        v[7] = 0x30 | 0x08; // mapper mid nibble 3 + NES 2.0 identifier
        v[8] = 0x01; // mapper high nibble 1 -> 319, submapper 0
        for b in 0..16u8 {
            let mut page = vec![0u8; PRG_BANK_16K];
            page[0] = b;
            v.extend_from_slice(&page);
        }
        for b in 0..2u8 {
            let mut bank = vec![0u8; CHR_BANK_8K];
            bank[0] = b;
            bank[CHR_BANK_8K - 1] = b;
            v.extend_from_slice(&bank);
        }
        v
    }

    #[test]
    fn power_on_maps_bank_zero_to_both_windows() {
        let mut m = board(Mirroring::Horizontal);
        // Register 0: NROM-128, A14 = 0, banks 0/0.
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xBFFF), 0);
        assert_eq!(m.cpu_read(0xC000), 0);
        assert_eq!(m.cpu_read(0xFFFF), 0);
        assert_eq!(m.ppu_read(0x0000), 0);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn power_on_mirroring_follows_the_header() {
        assert_eq!(
            board(Mirroring::Vertical).current_mirroring(),
            Mirroring::Vertical
        );
        assert_eq!(
            board(Mirroring::FourScreen).current_mirroring(),
            Mirroring::Horizontal,
            "a non-H/V header bit falls back to horizontal"
        );
    }

    #[test]
    fn prg_register_decodes_bank_mode_and_mirroring() {
        let mut m = board(Mirroring::Horizontal);

        // NROM-256 (D6 = 1): the windows are consecutive 16 KiB banks.
        m.cpu_write(0x6004, 0x40); // A16..A14 = 000 -> banks 0 / 1
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xC000), 1);

        m.cpu_write(0x6004, 0x48); // D3 (A15) = 1 -> banks 2 / 3
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 3);

        m.cpu_write(0x6004, 0x50); // D4 (A16) = 1 -> banks 4 / 5
        assert_eq!(m.cpu_read(0x8000), 4);
        assert_eq!(m.cpu_read(0xC000), 5);

        // D5 is the A14 value only in NROM-128, so it is ignored here.
        m.cpu_write(0x6004, 0x68);
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 3);

        // Bit 7 is mirroring, not a bank bit.
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x6004, 0x88);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert_eq!(m.cpu_read(0x8000), 2);

        // Bits 2-0 are ignored.
        m.cpu_write(0x6004, 0x4F);
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 3);
    }

    #[test]
    fn nrom_128_maps_the_same_16k_at_both_windows() {
        let mut m = board(Mirroring::Horizontal);
        // D5 (A14) = 1, D3 (A15) = 1 -> bank 3 in both windows (NROM-128).
        m.cpu_write(0x6004, 0x28);
        assert_eq!(m.cpu_read(0x8000), 3);
        assert_eq!(m.cpu_read(0xC000), 3);
        assert_eq!(m.cpu_read(0xBFFF), 3);
        assert_eq!(m.cpu_read(0xFFFF), 3);

        // The same register with D6 set ignores D5 and splits 2 / 3.
        m.cpu_write(0x6004, 0x68);
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 3);
    }

    #[test]
    fn chr_register_selects_the_high_nibble_as_an_8k_bank() {
        let mut m = board(Mirroring::Horizontal);
        m.cpu_write(0x6000, 0x30); // CCCC = 3
        assert_eq!(m.ppu_read(0x0000), 3);
        assert_eq!(m.ppu_read(0x1FFF), 3);

        // The low nibble is not part of the bank.
        m.cpu_write(0x6000, 0x3F);
        assert_eq!(m.ppu_read(0x0000), 3);

        // Out-of-range values wrap modulo the 8 KiB CHR bank count.
        m.cpu_write(0x6000, 0xF0); // 15 % 4 = 3
        assert_eq!(m.ppu_read(0x0000), 3);
    }

    #[test]
    fn register_window_aliases_every_eight_bytes() {
        let mut m = board(Mirroring::Horizontal);

        // A2 selects the register; A1:A0 and A12:A3 are not decoded.
        m.cpu_write(0x6007, 0x48); // PRG register, low bits ignored
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 3);

        m.cpu_write(0x6008, 0x10); // CHR register (A2 = 0)
        assert_eq!(m.ppu_read(0x0000), 1);

        m.cpu_write(0x7FFC, 0x50); // PRG alias at the top of the window
        assert_eq!(m.cpu_read(0x8000), 4);
        m.cpu_write(0x7FF0, 0x20); // CHR alias
        assert_eq!(m.ppu_read(0x0000), 2);

        // A15 is not decoded by the mask, but the window is confined to
        // $6000-$7FFF: a write to PRG space must not change the registers.
        m.cpu_write(0xE004, 0x48);
        assert_eq!(m.cpu_read(0x8000), 4);
    }

    #[test]
    fn solder_pad_reads_zero_and_drives_only_bit_six() {
        let mut m = board(Mirroring::Horizontal);
        assert_eq!(m.cpu_read(0x5FF0) & 0x40, 0, "the pad powers up 0");
        // Mask "probably $F000": the whole $5000-$5FFF window aliases.
        assert_eq!(m.cpu_read(0x5000) & 0x40, 0);
        assert_eq!(m.cpu_read(0x5FFF) & 0x40, 0);
        assert_eq!(m.cpu_read_driven_mask(0x5FF0), 0x40);
        assert!(!m.cpu_read_unmapped(0x5FF0), "the pad is a driven read");
        assert!(m.cpu_read_unmapped(0x6000), "no PRG-RAM in the window");
        assert!(m.cpu_read_unmapped(0x4020));
        assert!(!m.cpu_read_unmapped(0x8000));
    }

    #[test]
    fn save_state_round_trips_and_rejects_bad_blobs() {
        let mut a = board(Mirroring::Horizontal);
        a.cpu_write(0x6004, 0x48); // banks 2 / 3
        a.cpu_write(0x6000, 0x20); // CHR bank 2
        a.ppu_write(0x2400, 0x5A);
        let blob = a.save_state();

        let mut b = board(Mirroring::Horizontal);
        b.load_state(&blob).unwrap();
        assert_eq!(b.save_state(), blob);
        assert_eq!(b.cpu_read(0x8000), 2);
        assert_eq!(b.cpu_read(0xC000), 3);
        assert_eq!(b.ppu_read(0x0000), 2);
        assert_eq!(b.ppu_read(0x2400), 0x5A);

        let mut c = board(Mirroring::Horizontal);
        assert!(matches!(
            c.load_state(&blob[..blob.len() - 1]),
            Err(MapperError::WrongLength { .. })
        ));
        let mut wrong_version = blob.clone();
        wrong_version[0] = 0xFF;
        assert!(matches!(
            c.load_state(&wrong_version),
            Err(MapperError::UnsupportedVersion(0xFF))
        ));
    }

    #[test]
    fn rejects_invalid_geometry() {
        // Empty / non-16-KiB PRG.
        assert!(Hp898f::new(synth_prg(0), synth_chr(1), Mirroring::Horizontal).is_err());
        assert!(
            Hp898f::new(
                vec![0u8; 0x2000].into_boxed_slice(),
                synth_chr(1),
                Mirroring::Horizontal
            )
            .is_err()
        );
        // Empty / non-8-KiB CHR: the board is CHR-ROM only.
        assert!(Hp898f::new(synth_prg(1), Box::new([]), Mirroring::Horizontal).is_err());
        assert!(
            Hp898f::new(
                synth_prg(1),
                vec![0u8; 0x1000].into_boxed_slice(),
                Mirroring::Horizontal
            )
            .is_err()
        );
    }

    #[test]
    fn parses_a_mapper_319_image_and_decodes_its_registers() {
        let rom = synth_rom_319();
        let (cart, mut m) = crate::parse(&rom).unwrap();
        assert_eq!(cart.mapper_id, 319);
        assert_eq!(cart.chr_rom.len(), 2 * CHR_BANK_8K);

        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert_eq!(m.cpu_read(0x8000), 0);
        m.cpu_write(0x6004, 0x40);
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xC000), 1);
        m.cpu_write(0x6000, 0x10);
        assert_eq!(m.ppu_read(0x0000), 1);
        assert_eq!(m.ppu_read(0x1FFF), 1);
    }
}
