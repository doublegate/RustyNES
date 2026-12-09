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
//! $6000  Mask: $6004        CCCC ....
//!                           C = 8 KiB CHR-ROM bank at PPU $0000-$1FFF
//!                           (four bits: up to 16 x 8 KiB = 128 KiB)
//!                           bits 3-0 ignored
//!
//! $5FF0  Mask: probably $F000   .P.. ....
//!                           P = solder-pad value
//! ```
//!
//! D = 0 is NROM-128: both 16 KiB windows show the same bank (A14 comes from
//! register bit 5). D = 1 is NROM-256: the two windows are the low and high
//! halves of one 32 KiB region (A14 comes from the CPU address line). The PRG
//! bank is therefore three bits (`A16 A15 A14`), so the board addresses at most
//! 8 x 16 KiB = 128 KiB of PRG-ROM; the CHR bank is four bits (`CCCC`), at most
//! 16 x 8 KiB = 128 KiB of CHR-ROM. A smaller ROM wraps the bank number modulo
//! its own bank count.
//!
//! # Register decode
//!
//! Both register tables print "Mask: `$6004`". In NESdev notation a register
//! with base `B` and mask `M` responds to every address where
//! `(addr & M) == (B & M)`. With the one mask `$6004` and the two bases
//! `$6000` and `$6004`, that gives two distinct registers, exactly as the page
//! lists them:
//!
//! * `(addr & $6004) == $6000` (A14:A13 = 11, A2 = 0): the CHR register;
//! * `(addr & $6004) == $6004` (A14:A13 = 11, A2 = 1): the PRG register.
//!
//! The mask is the same on both because A2 is the bit that tells them apart,
//! not because one table was copied from the other. A12:A3 and A1:A0 are not
//! compared, so each register aliases every 8 bytes across `$6000-$7FFF`.
//! `cpu_write` therefore branches on A2 alone once the address is inside the
//! window. Pinned by `register_window_aliases_every_eight_bytes`.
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
//! * **Console reset.** The page does not document what the RESET button does
//!   to this board, so the trait default applies: [`Mapper::reset`] is a
//!   no-op, and `$6000`, `$6004` and the nametable RAM keep their values
//!   across a soft reset. Only a power cycle (which rebuilds the mapper)
//!   returns to the power-on state above. This is the default for an
//!   undocumented board, not a claim about the hardware. Pinned by
//!   `console_reset_keeps_the_registers`.
//! * **Register-window extent.** The decode is confined to `$6000-$7FFF`.
//!   Read literally, mask `$6004` does not compare A15, which would alias the
//!   registers into `$E000-$FFFF`; that is almost certainly the wiki's
//!   don't-care notation for a window that /ROMSEL keeps out of PRG space, and
//!   a write to a PRG-ROM address changing CHR banking would be a bug, so it
//!   is not modelled. Pinned by
//!   `register_window_aliases_every_eight_bytes`.
//! * **Solder pad.** The page documents `$5FF0` (mask "probably `$F000`") as
//!   the read-back of a physical solder pad on D6: a per-cartridge board
//!   option, like the DIP switches other multicarts expose. It does not say
//!   what a bridged pad is for, nor which state a given cart ships in. The
//!   pad therefore powers up **0** (unbridged) and can be set with
//!   [`Hp898f::set_solder_pad`], the same inherent-setter shape as the
//!   crate's `set_dip` boards (mappers 83 and 105, the MMC3 multicarts). It
//!   reads back in bit 6 of any `$5000-$5FFF` read and has no modelled effect
//!   on banking, because the page describes none; a menu that reads it decides
//!   what to do. Only bit 6 is driven; the rest of the byte is open bus
//!   (`cpu_read_driven_mask` = `$40` there). Like those boards' switches, the
//!   pad is part of the save-state, so a restored state reads the same pad it
//!   was saved with. Pinned by `solder_pad_reads_zero_and_drives_only_bit_six`
//!   and `bridged_solder_pad_reads_bit_six`.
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

#![allow(clippy::doc_markdown, clippy::missing_const_for_fn)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError, mirroring_name};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

const SAVE_STATE_VERSION: u8 = 1;

/// Power-on solder-pad value at `$5FF0` bit 6: unbridged. The page does not
/// say which state a cart ships in; 0 is the choice recorded in the module
/// docs, and [`Hp898f::set_solder_pad`] selects the other.
const SOLDER_PAD_DEFAULT: bool = false;

/// Save-state scalar header: version, `$6004`, `$6000`, solder pad.
///
/// The pad byte joined the layout before mapper 319 first shipped (v3.7.2),
/// so no released build ever wrote a version-1 blob without it and the
/// version stays 1.
const SAVE_STATE_HEADER: usize = 4;

/// HP-898F / KD-7/9-E multicart (NES 2.0 mapper 319). See the module docs.
pub struct Hp898f {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// The `$6004` register: `MDaB C...`.
    prg_reg: u8,
    /// The `$6000` register. Only the high nibble is a bank.
    chr_reg: u8,
    /// The `$5FF0` solder-pad input (`true` = bridged). A per-cartridge board
    /// option set by [`Hp898f::set_solder_pad`]; the CPU cannot change it.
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

    /// The 8 KiB CHR bank from the `$6000` high nibble. `>> 4` on a `u8`
    /// already leaves exactly the four `CCCC` bits.
    fn chr_bank(&self) -> usize {
        usize::from(self.chr_reg >> 4)
    }

    /// The PRG bank actually mapped at `addr`: [`Self::prg_bank`] wrapped
    /// modulo the ROM's 16 KiB bank count (a ROM smaller than the board's
    /// 128 KiB space repeats).
    fn effective_prg_bank(&self, addr: u16) -> usize {
        self.prg_bank(addr) % (self.prg_rom.len() / PRG_BANK_16K).max(1)
    }

    /// The CHR bank actually mapped: [`Self::chr_bank`] wrapped modulo the
    /// ROM's 8 KiB bank count.
    fn effective_chr_bank(&self) -> usize {
        self.chr_bank() % (self.chr_rom.len() / CHR_BANK_8K).max(1)
    }

    /// Set the solder pad read back at `$5FF0` bit 6 (`true` = bridged).
    ///
    /// A per-cartridge board option, not something the CPU can change: the
    /// same shape as the `set_dip` setters on the crate's DIP-switch boards.
    /// The page describes no banking effect, so this changes only the value
    /// a `$5000-$5FFF` read returns.
    pub fn set_solder_pad(&mut self, bridged: bool) {
        self.solder_pad = bridged;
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
        // The `& 0x03` leaves a logical table index 0-3, so narrowing it to
        // the `u8` that `physical_bank` takes cannot truncate. A local allow
        // keeps this PPU hot path free of a fallible conversion.
        #[allow(clippy::cast_possible_truncation)]
        let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
        let local = usize::from(addr) & (NAMETABLE_SIZE - 1);
        let physical = self.mirroring().physical_bank(table);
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
                let bank = self.effective_prg_bank(addr);
                self.prg_rom[bank * PRG_BANK_16K + (usize::from(addr) & 0x3FFF)]
            }
            // $6000-$7FFF holds write-only registers; reads stay open bus.
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        // Inside $6000-$7FFF, A14:A13 are already 11, so of the mask $6004
        // only A2 is left to compare: A2 = 0 is the CHR register (base
        // $6000), A2 = 1 the PRG register (base $6004). See the module's
        // "Register decode" section.
        if (0x6000..=0x7FFF).contains(&addr) {
            if addr & 0x0004 == 0 {
                self.chr_reg = value;
            } else {
                self.prg_reg = value;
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
                let bank = self.effective_chr_bank();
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
        // Each window shows the bank the register names and, after the
        // arrow, the bank actually mapped once it wraps modulo the ROM's bank
        // count. They differ only on a ROM smaller than the board's 128 KiB
        // PRG / CHR space, which is exactly when a debugger user needs both.
        for (label, addr) in [("$8000", 0x8000u16), ("$C000", 0xC000)] {
            info.prg_banks.push((
                label.into(),
                format!(
                    "{:#04x} -> {:#04x}",
                    self.prg_bank(addr),
                    self.effective_prg_bank(addr)
                ),
            ));
        }
        info.chr_banks.push((
            "CHR".into(),
            format!(
                "{:#04x} -> {:#04x}",
                self.chr_bank(),
                self.effective_chr_bank()
            ),
        ));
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
        let mut out = Vec::with_capacity(SAVE_STATE_HEADER + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_reg);
        out.push(self.chr_reg);
        out.push(u8::from(self.solder_pad));
        out.extend_from_slice(&self.vram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        // Length before version, the order most of this crate's boards use.
        // The length check also guards the `data[0]` read below, so an empty
        // slice is a `WrongLength`, never an out-of-bounds panic.
        let expected = SAVE_STATE_HEADER + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // The pad is a bool; `save_state` writes only 0 or 1, so any other
        // byte is a value this board cannot produce. Refuse it before
        // touching any field, so a rejected blob leaves the board as it was.
        let solder_pad = match data[3] {
            0 => false,
            1 => true,
            other => {
                return Err(MapperError::Invalid(format!(
                    "mapper 319 save state has solder-pad byte {other:#04x}, not 0 or 1"
                )));
            }
        };
        self.prg_reg = data[1];
        self.chr_reg = data[2];
        self.solder_pad = solder_pad;
        self.vram.copy_from_slice(&data[SAVE_STATE_HEADER..]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every 16 KiB bank opens and closes with its own index, so a wrong bank
    /// is visible at either end of the window.
    fn synth_prg(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * PRG_BANK_16K];
        for b in 0..banks {
            let tag = u8::try_from(b).unwrap();
            v[b * PRG_BANK_16K] = tag;
            v[b * PRG_BANK_16K + PRG_BANK_16K - 1] = tag;
        }
        v.into_boxed_slice()
    }

    /// Every 8 KiB CHR bank opens and closes with its own index.
    fn synth_chr(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_8K];
        for b in 0..banks {
            let tag = u8::try_from(b).unwrap();
            v[b * CHR_BANK_8K] = tag;
            v[b * CHR_BANK_8K + CHR_BANK_8K - 1] = tag;
        }
        v.into_boxed_slice()
    }

    fn board(mirroring: Mirroring) -> Hp898f {
        Hp898f::new(synth_prg(8), synth_chr(4), mirroring).unwrap()
    }

    /// A NES 2.0 image declaring mapper 319, 8 x 16 KiB PRG and 2 x 8 KiB CHR.
    ///
    /// Eight PRG banks is the board's whole address space: the PRG bank is
    /// three bits (`A16 A15 A14`), so a ninth bank could never be selected.
    /// Bank wrapping for smaller images is covered by the unit tests on
    /// `board` and `chr_wraps_modulo_a_non_power_of_two_bank_count`.
    fn synth_rom_319() -> Vec<u8> {
        let mut v = vec![0u8; 16];
        v[0..4].copy_from_slice(b"NES\x1A");
        v[4] = 8; // 8 x 16 KiB PRG: all the board can address
        v[5] = 2; // 2 x 8 KiB CHR
        v[6] = 0xF0 | 0x01; // mapper low nibble F, vertical mirroring
        v[7] = 0x30 | 0x08; // mapper mid nibble 3 + NES 2.0 identifier
        v[8] = 0x01; // mapper high nibble 1 -> 319, submapper 0
        for b in 0..8u8 {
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

    /// The page's CHR register is `CCCC ....`: four bank bits, D7-D4. With
    /// only 4 (or 2) CHR banks, bits 6 and 7 fold away under the modulo, so a
    /// decode truncated to two or three bits would still pass the test above.
    /// A full 16-bank (128 KiB) CHR-ROM makes every one of the four bits
    /// observable: D7 alone, D7+D6, and all four must each land on a distinct
    /// bank, and every one of the 16 values must reach its own bank.
    #[test]
    fn chr_register_has_four_bank_bits() {
        let mut m = Hp898f::new(synth_prg(8), synth_chr(16), Mirroring::Horizontal).unwrap();

        m.cpu_write(0x6000, 0x80); // D7 only -> bank 8
        assert_eq!(m.ppu_read(0x0000), 8);
        assert_eq!(m.ppu_read(0x1FFF), 8);

        m.cpu_write(0x6000, 0xC0); // D7 + D6 -> bank 12
        assert_eq!(m.ppu_read(0x0000), 12);

        m.cpu_write(0x6000, 0xF0); // all four -> bank 15, the last
        assert_eq!(m.ppu_read(0x0000), 15);
        assert_eq!(m.ppu_read(0x1FFF), 15);

        // Every bank is reachable, and the low nibble never leaks in.
        for bank in 0..16u8 {
            m.cpu_write(0x6000, (bank << 4) | 0x0F);
            assert_eq!(m.ppu_read(0x0000), bank, "CCCC = {bank}");
        }
    }

    /// A CHR-ROM smaller than the 16 banks the register can name wraps the
    /// bank modulo its own count. Six banks is not a power of two, so the
    /// wrap is not congruent with any bit mask: 11 % 6 = 5 where `11 & 3 = 3`
    /// and `11 & 7 = 3`, and 15 % 6 = 3 where `15 & 7 = 7` (out of range). A
    /// reduction by masking instead of modulo fails at least one row below.
    #[test]
    fn chr_wraps_modulo_a_non_power_of_two_bank_count() {
        let mut m = Hp898f::new(synth_prg(8), synth_chr(6), Mirroring::Horizontal).unwrap();
        for (value, bank) in [(0x50u8, 5u8), (0x60, 0), (0xB0, 5), (0xF0, 3)] {
            m.cpu_write(0x6000, value);
            assert_eq!(
                m.ppu_read(0x0000),
                bank,
                "$6000 = {value:#04x} with 6 CHR banks"
            );
        }
    }

    /// CHR is ROM on this board: a PPU write to the pattern tables is ignored
    /// and never reaches the ROM image, in any bank.
    #[test]
    fn pattern_table_writes_leave_chr_rom_unchanged() {
        let mut m = board(Mirroring::Horizontal);
        m.cpu_write(0x6000, 0x20); // CHR bank 2
        m.ppu_write(0x0000, 0xEE);
        m.ppu_write(0x1FFF, 0xEE);
        assert_eq!(m.ppu_read(0x0000), 2);
        assert_eq!(m.ppu_read(0x1FFF), 2);
        // Switching banks shows the other banks are untouched too.
        m.cpu_write(0x6000, 0x00);
        assert_eq!(m.ppu_read(0x0000), 0);
        assert_eq!(m.ppu_read(0x1FFF), 0);
    }

    /// Nametable aliasing under the two mirrorings `$6004` bit 7 selects.
    ///
    /// Horizontal: `$2000`/`$2400` share one 1 KiB page and `$2800`/`$2C00`
    /// the other. Vertical: `$2000`/`$2800` and `$2400`/`$2C00`. In both,
    /// `$3000-$3EFF` mirrors `$2000-$2EFF`. Each case writes through one
    /// address and reads back through all four logical tables and the
    /// `$3xxx` mirror, at an offset inside the table so the 1 KiB local
    /// address is exercised as well as the table select.
    #[test]
    fn nametables_alias_by_mirroring() {
        // (mirroring value for $6004, the two physical-page groups)
        let cases = [
            (0x00u8, [[0x2000u16, 0x2400], [0x2800, 0x2C00]]), // horizontal
            (0x80, [[0x2000, 0x2800], [0x2400, 0x2C00]]),      // vertical
        ];
        for (reg, groups) in cases {
            let mut m = board(Mirroring::Horizontal);
            m.cpu_write(0x6004, reg);
            for (tag, group) in [0x11u8, 0x22].into_iter().zip(groups.iter()) {
                m.ppu_write(group[0] + 0x123, tag);
                for &base in group {
                    assert_eq!(m.ppu_read(base + 0x123), tag, "reg {reg:#04x} {base:#06x}");
                    // $3000-$3EFF is the $2000-$2EFF mirror.
                    assert_eq!(
                        m.ppu_read(base + 0x1000 + 0x123),
                        tag,
                        "reg {reg:#04x} {:#06x}",
                        base + 0x1000
                    );
                }
            }
            // The two pages are distinct: the second write did not clobber
            // the first.
            assert_eq!(m.ppu_read(groups[0][0] + 0x123), 0x11);
            assert_eq!(m.ppu_read(groups[1][0] + 0x123), 0x22);
            // A write through the $3xxx mirror lands in the same RAM.
            m.ppu_write(0x3EFF, 0x77); // = $2EFF, table 3
            assert_eq!(m.ppu_read(0x2EFF), 0x77);
        }
    }

    /// The page is silent on the RESET button, and this model keeps the
    /// `Mapper::reset` default: both registers and the nametable RAM survive
    /// a soft reset (see the module's "Console reset" decision).
    #[test]
    fn console_reset_keeps_the_registers() {
        let mut m = board(Mirroring::Horizontal);
        m.cpu_write(0x6004, 0xC8); // vertical, NROM-256, banks 2 / 3
        m.cpu_write(0x6000, 0x30); // CHR bank 3
        m.ppu_write(0x2000, 0x5A);
        let before = m.save_state();

        m.reset();

        assert_eq!(m.save_state(), before, "reset changed mapper state");
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 3);
        assert_eq!(m.ppu_read(0x0000), 3);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert_eq!(m.ppu_read(0x2000), 0x5A);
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
        assert_eq!(m.pad_value(), 0, "the pad powers up unbridged");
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
        // An empty blob is a length error, not a panic on the version byte.
        assert!(matches!(
            c.load_state(&[]),
            Err(MapperError::WrongLength { got: 0, .. })
        ));
        // A solder-pad byte other than 0/1 cannot come from `save_state`; it
        // is refused, and the refusal leaves the receiving board untouched.
        let before = c.save_state();
        let mut bad_pad = blob.clone();
        bad_pad[3] = 0xFF;
        assert!(matches!(
            c.load_state(&bad_pad),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(c.save_state(), before, "a refused blob changes nothing");
        let mut wrong_version = blob.clone();
        wrong_version[0] = 0xFF;
        assert!(matches!(
            c.load_state(&wrong_version),
            Err(MapperError::UnsupportedVersion(0xFF))
        ));
    }

    /// Mirroring lives in `$6004` bit 7, so a restored state must bring its
    /// own mirroring with it rather than keep the receiving board's. Saved
    /// Vertical over a Horizontal board, and the reverse, both directions
    /// must win over the header-seeded power-on value.
    #[test]
    fn save_state_restores_mirroring_over_the_receiving_board() {
        for (saved, receiver) in [
            (Mirroring::Vertical, Mirroring::Horizontal),
            (Mirroring::Horizontal, Mirroring::Vertical),
        ] {
            let a = board(saved);
            let blob = a.save_state();
            let mut b = board(receiver);
            assert_eq!(b.current_mirroring(), receiver);
            b.load_state(&blob).unwrap();
            assert_eq!(b.current_mirroring(), saved, "restoring {saved:?}");

            // The restored mirroring drives the nametable aliasing too:
            // $2400 shares $2000's page under horizontal, not vertical.
            b.ppu_write(0x2000, 0x3C);
            let shared = b.ppu_read(0x2400) == 0x3C;
            assert_eq!(shared, saved == Mirroring::Horizontal, "{saved:?}");
        }
    }

    /// D4 and D3 together are PRG A16 and A15, the top of the board's
    /// three-bit bank: NROM-256 maps banks 6 / 7 and NROM-128 the selected
    /// one of them in both windows. With only `& 0x01` (or one of the two
    /// bits) decoded, these would land on 2 / 3 or 4 / 5.
    #[test]
    fn prg_reaches_banks_six_and_seven() {
        let mut m = board(Mirroring::Horizontal);
        m.cpu_write(0x6004, 0x58); // D6 | D4 | D3: NROM-256 -> 6 / 7
        assert_eq!(m.cpu_read(0x8000), 6);
        assert_eq!(m.cpu_read(0xBFFF), 6);
        assert_eq!(m.cpu_read(0xC000), 7);
        assert_eq!(m.cpu_read(0xFFFF), 7);

        m.cpu_write(0x6004, 0x38); // D5 | D4 | D3: NROM-128 -> 7 / 7
        assert_eq!(m.cpu_read(0x8000), 7);
        assert_eq!(m.cpu_read(0xC000), 7);
        m.cpu_write(0x6004, 0x18); // D4 | D3, A14 = 0: NROM-128 -> 6 / 6
        assert_eq!(m.cpu_read(0x8000), 6);
        assert_eq!(m.cpu_read(0xC000), 6);
    }

    /// `board` carries the full eight PRG banks, so it never wraps. A
    /// six-bank (96 KiB) PRG-ROM is smaller than the board's 128 KiB space
    /// and not a power of two, so the wrap is modulo, congruent with no mask:
    /// bank 6 -> 0 and 7 -> 1, where reducing by `& 5` (count - 1) would give
    /// 4 and 5, and `& 7` would index past the ROM.
    #[test]
    fn prg_wraps_modulo_a_non_power_of_two_bank_count() {
        let mut m = Hp898f::new(synth_prg(6), synth_chr(4), Mirroring::Horizontal).unwrap();
        // (value, bank at $8000, bank at $C000)
        for (value, lo, hi) in [
            (0x50u8, 4u8, 5u8), // banks 4 / 5: inside the ROM, no wrap
            (0x58, 0, 1),       // banks 6 / 7 wrap to 0 / 1
            (0x38, 1, 1),       // NROM-128 bank 7 -> 1 in both windows
            (0x18, 0, 0),       // NROM-128 bank 6 -> 0 in both windows
        ] {
            m.cpu_write(0x6004, value);
            assert_eq!(m.cpu_read(0x8000), lo, "$6004 = {value:#04x} at $8000");
            assert_eq!(m.cpu_read(0xC000), hi, "$6004 = {value:#04x} at $C000");
            assert_eq!(m.cpu_read(0xFFFF), hi, "$6004 = {value:#04x} at $FFFF");
        }
    }

    /// The pad's other state: bridged, every `$5000-$5FFF` read returns
    /// `$40` on the driven bit, it survives a save-state round trip, and
    /// banking is unaffected (the page describes no effect).
    #[test]
    fn bridged_solder_pad_reads_bit_six() {
        let mut m = board(Mirroring::Horizontal);
        m.set_solder_pad(true);
        assert_eq!(m.pad_value(), 0x40);
        assert_eq!(m.cpu_read(0x5FF0), 0x40);
        assert_eq!(m.cpu_read(0x5000), 0x40);
        assert_eq!(m.cpu_read(0x5FFF), 0x40);
        assert_eq!(m.cpu_read(0x8000), 0, "the pad does not move PRG");
        assert_eq!(m.ppu_read(0x0000), 0, "the pad does not move CHR");

        let blob = m.save_state();
        let mut n = board(Mirroring::Horizontal);
        assert_eq!(n.pad_value(), 0, "a fresh board is unbridged");
        n.load_state(&blob).unwrap();
        assert_eq!(n.cpu_read(0x5FF0), 0x40, "the pad is in the save-state");

        m.set_solder_pad(false);
        assert_eq!(m.pad_value(), 0);
        assert_eq!(m.cpu_read(0x5FF0), 0);
    }

    /// `debug_info` shows the register's bank and the bank actually mapped.
    /// On the six-bank ROM, `$6004 = $58` names 6 / 7 but maps 0 / 1.
    #[test]
    fn debug_info_shows_the_raw_and_wrapped_banks() {
        let mut m = Hp898f::new(synth_prg(6), synth_chr(6), Mirroring::Horizontal).unwrap();
        m.cpu_write(0x6004, 0x58);
        m.cpu_write(0x6000, 0xB0); // CHR 11 -> 11 % 6 = 5
        let info = m.debug_info();
        assert_eq!(info.prg_banks[0].1, "0x06 -> 0x00");
        assert_eq!(info.prg_banks[1].1, "0x07 -> 0x01");
        assert_eq!(info.chr_banks[0].1, "0x0b -> 0x05");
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
