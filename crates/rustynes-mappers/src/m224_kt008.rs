// SPDX-License-Identifier: GPL-3.0-or-later
//! Jncota KT-008 (iNES mapper 224) -- the AA6023 MMC3 superset at the
//! `$5000-$5FFF` register window.
//!
//! The current [INES Mapper 224] page is a stub: it identifies the board as the
//! Jncota KT-008 and says it "includes the same chipset as the MINDKIDS
//! multicarts (NES 2.0 Mapper 268, Submapper 1)". The behaviour therefore lives
//! on [NES 2.0 Mapper 268], whose AA6023 ASIC is an MMC3 clone with six outer
//! bank registers in front of the MMC3's bank outputs. Submapper bit 0 selects
//! the register window: submapper 0 puts it at `$6000-$6FFF`, and submapper 1
//! (this board) at `$5000-$5FFF`. Because iNES has no submapper field, every
//! mapper-224 image gets the submapper-1 window.
//!
//! # Register window
//!
//! The outer registers decode with mask `$F007`: the register number is the
//! low three address bits, and A11-A3 are don't-care, so `$5000`, `$5008`,
//! `$5010`, ... all name register 0. They are write-only and read back as open
//! bus. The six documented registers are:
//!
//! - `$xxx0` `ABCC DEEE` -- A: CHR mask (0 = MMC3, 1 = alternate CHR A17);
//!   B: PRG A17 mask (0 = MMC3, 1 = offset); CC: PRG A24/A23 (also CHR
//!   A19/A18 on CHR-ROM boards); D: alternate CHR A17; EEE: PRG offset
//!   A19/A18/A17.
//! - `$xxx1` `GHIJ KKLS` -- G/H/I: PRG A18/A19/A20 masks (see below); J:
//!   PRG A20 offset; KK: PRG A22/A21; L: GNROM bank size; S: SC0.
//! - `$xxx2` `STTT MMMM` -- GNROM CHR offset and mask (not used here; the
//!   physical board is CHR-RAM only and GNROM mode is not modelled).
//! - `$xxx3` `NPZP QQRS` -- N: lockout; P: PRG-RAM enable; Z: "weird" MMC3
//!   mode; P: GNROM mode; QQR: GNROM PRG offset; S: SC1.
//! - `$xxx4`, `$xxx5` -- mixed CHR-ROM/RAM select and the mega-UNROM bit.
//!   Tracked for save-state fidelity, not acted on (the physical board is
//!   CHR-RAM only, and a CHR-ROM image is treated as all-ROM).
//!
//! # PRG banking
//!
//! In the normal ("oversize MMC3") mode the physical 8 KiB bank number is a
//! 12-bit value (A24..A13):
//!
//! - A24..A21 come from `CC` (`$xxx0` bits 5-4) and `KK` (`$xxx1` bits 3-2):
//!   `CCKK` selects one of sixteen 2 MiB MMC3 windows.
//! - A20..A17 each come either from the MMC3's own 8-bit bank output or from
//!   the documented literal offset, as selected by the mask bits `I`, `H`,
//!   `G` and `B` (note the inverted polarity of `G` and `B` on the page).
//! - A16..A13 always come from the low nibble of the MMC3's bank output.
//!
//! At power-on every outer register is `$00`, so A20 and A19 are forced low
//! while A18 and A17 follow the MMC3. The MMC3 drives its fixed banks as
//! `$FE`/`$FF`, which compose to bank outputs `$3E`/`$3F` -- the last two
//! banks of the **first** 512 KiB half before `mirror_bank` reduces them onto
//! the installed image (on the 256 KiB boot-smoke fixture that lands at
//! physical `$1E`/`$1F`). That matches the pre-rewrite mapper-224 page's note
//! ("these games boot with the `$E000` bank from the first 512 KiB half"),
//! which is the independent check on this model.
//!
//! # What is modelled, and what is not
//!
//! Modelled: the normal MMC3 banking mode, the `$5000-$5FFF` outer registers
//! (read/write masks, alias, lockout), PRG A24..A13 composition, 8 KiB of
//! CHR-RAM, header mirroring switched by MMC3 `$A000`, 8 KiB of work RAM at
//! `$6000-$7FFF` gated by MMC3 `$A001`, and the MMC3 scanline IRQ in its
//! **NEC** revision (the 268 page: "a latch value of zero disables IRQ").
//!
//! The physical KT-008 is CHR-RAM only, but the constructor also accepts a
//! non-empty CHR-ROM image (some headers mislabel the board) and reads it
//! through the documented CHR-ROM banking path: `CC` is CHR A19/A18, the
//! `A` mask chooses the alternate CHR A17 (`D`) or the MMC3's own bit, and
//! the low seven bits come from the MMC3. A CHR-RAM image ignores the outer
//! CHR bits because the ASIC wires only the MMC3's CHR outputs to the RAM.
//!
//! Not modelled, because the pages describe them but mapper-224 images do not
//! need them and guessing would be worse than an honest gap:
//!
//! - **GNROM mode** (`$xxx3` bit 4): PRG A16/A15 from `QQ`, A14 from `R`, CHR
//!   from `$xxx2`. The multicarts run the ASIC as an oversize MMC3.
//! - **"Weird" MMC3 mode** (`$xxx3` bit 6): fixed banks become 0 and the top
//!   half of each 2 KiB CHR bank is replaced. The 268 page says no known cart
//!   uses it.
//! - **64 MiB YH2018A mapping** (SC0/SC1): a different PCB variant; the KT-008
//!   tops out at 32 MiB PRG.
//! - **Mixed CHR-ROM/CHR-RAM** (`$xxx4`): the physical KT-008 is CHR-RAM
//!   only, and a CHR-ROM image is treated as all-ROM; the `$xxx4` register's
//!   per-bank RAM/ROM selection is not implemented.
//!
//! # Provenance
//!
//! Independently written from the public NESdev pages `INES_Mapper_224` and
//! `NES_2.0_Mapper_268` (and the mapper-224 revision history, where the
//! concrete register masks were documented before the page was folded into
//! mapper 268), and from this repository's own MMC3 core `m004_mmc3.rs`. No
//! reference-emulator source was read. This module is deliberately not derived
//! from `m268_bmc_coolboy.rs`, which carries a Mesen2/FCEUX derivation record;
//! it carries no third-party derivation of its own.
//!
//! See `tier.rs` (`MapperTier::BestEffort`), `docs/adr/0011-mapper-tiering.md`,
//! and `docs/mappers.md` section "Mapper coverage matrix".
//!
//! [INES Mapper 224]: https://www.nesdev.org/wiki/INES_Mapper_224
//! [NES 2.0 Mapper 268]: https://www.nesdev.org/wiki/NES_2.0_Mapper_268

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::missing_const_for_fn,
    clippy::doc_markdown,
    clippy::match_same_arms
)]

use crate::cartridge::Mirroring;
use crate::m004_mmc3::{Mmc3, Mmc3Revision, REVISION_TAG_NEC, SAVE_REVISION_OFFSET};
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use crate::mmc3_boards::mirror_bank;
use alloc::string::ToString;
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const WRAM_8K: usize = 0x2000;

/// Save-state layout version for [`Kt008`]. The outer registers and the MMC3
/// core state are fixed-shape; CHR-RAM and WRAM follow.
const SAVE_STATE_VERSION: u8 = 1;

/// Jncota KT-008 / AA6023 (iNES mapper 224).
pub struct Kt008 {
    /// The MMC3 register file, A12 filter and IRQ counter. It owns the
    /// nametable VRAM and mirroring; this board owns the PRG-ROM and CHR.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    /// CHR-ROM when the image has it, otherwise 8 KiB of CHR-RAM.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    /// Work RAM at `$6000-$7FFF` (the ASIC's 8 KiB), gated by MMC3 `$A001`.
    wram: Box<[u8]>,
    prg_count_8k: usize,
    chr_count_1k: usize,
    /// The six outer registers (`$xxx0`-`$xxx5`). Power-on and reset clear
    /// them, per the 268 page.
    regs: [u8; 6],
}

impl Kt008 {
    /// Construct a KT-008 from a parsed image.
    ///
    /// `prg_rom` must be a non-zero multiple of 8 KiB. `chr_rom` must be empty
    /// (CHR-RAM, the physical board's only configuration) or a multiple of
    /// 1 KiB (a mislabelled CHR-ROM image, mapped with the documented CHR
    /// A17/A18/A19 outer bits so the synthetic-ROM tests and the debugger
    /// agree).
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] on a bad PRG/CHR size.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 224 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 224 CHR-ROM size {} is not a multiple of 1 KiB",
                chr_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; 8 * CHR_BANK_1K].into_boxed_slice()
        } else {
            chr_rom
        };
        let prg_count_8k = prg_rom.len() / PRG_BANK_8K;
        let chr_count_1k = (chr.len() / CHR_BANK_1K).max(1);
        Ok(Self {
            core: Mmc3::register_core(mirroring, Mmc3Revision::Nec),
            prg_rom,
            chr,
            chr_is_ram,
            wram: vec![0u8; WRAM_8K].into_boxed_slice(),
            prg_count_8k,
            chr_count_1k,
            regs: [0; 6],
        })
    }

    /// Compose the physical 8 KiB PRG bank for a CPU address.
    ///
    /// This is the register-interpretation rule on the 268 page: the MMC3's
    /// raw 8-bit bank output supplies A20..A13, the `I`/`H`/`G`/`B` mask bits
    /// decide which of A20..A17 it really drives (the others come from `J` and
    /// `EEE`), and `CCKK` supplies A24..A21. The result is reduced onto the
    /// installed image so no register value can index out of bounds.
    fn prg_bank_index(&self, addr: u16) -> usize {
        let raw = self.core.prg_bank_raw(addr) as usize;
        let r0 = self.regs[0] as usize;
        let r1 = self.regs[1] as usize;

        // PRG A24..A21 = CCKK (always connected, regardless of mode).
        let cc = (r0 >> 4) & 0x03;
        let kk = (r1 >> 2) & 0x03;
        let upper = (cc << 10) | (kk << 8);

        // PRG A20: `I` ($xxx1 bit 5) 0 = offset (J), 1 = MMC3.
        let a20 = if r1 & 0x20 != 0 {
            (raw >> 7) & 1
        } else {
            (r1 >> 4) & 1
        };
        // PRG A19: `H` ($xxx1 bit 6) 0 = offset (E2), 1 = MMC3.
        let a19 = if r1 & 0x40 != 0 {
            (raw >> 6) & 1
        } else {
            (r0 >> 2) & 1
        };
        // PRG A18: `G` ($xxx1 bit 7) 0 = MMC3, 1 = offset (E1).
        let a18 = if r1 & 0x80 == 0 {
            (raw >> 5) & 1
        } else {
            (r0 >> 1) & 1
        };
        // PRG A17: `B` ($xxx0 bit 6) 0 = MMC3, 1 = offset (E0).
        let a17 = if r0 & 0x40 == 0 {
            (raw >> 4) & 1
        } else {
            r0 & 1
        };

        let low = (a20 << 7) | (a19 << 6) | (a18 << 5) | (a17 << 4) | (raw & 0x0F);
        mirror_bank(upper | low, self.prg_count_8k)
    }

    /// Resolve a PPU address in `$0000-$1FFF` to a byte offset in [`Self::chr`].
    ///
    /// CHR-RAM ignores the outer CHR bits (the ASIC connects only the MMC3's
    /// CHR bank outputs to the RAM). A CHR-ROM image gets the documented
    /// CHR-ROM wiring: `CC` is CHR A19/A18, `A` selects the alternate CHR A17
    /// (`D`) over the MMC3's own, and the low seven bits are the MMC3 output.
    fn chr_offset(&self, addr: u16) -> usize {
        let addr = addr & 0x1FFF;
        let raw = self.core.chr_bank_1k(addr);
        let within = addr as usize & (CHR_BANK_1K - 1);
        let bank = if self.chr_is_ram {
            mirror_bank(raw, self.chr_count_1k)
        } else {
            let r0 = self.regs[0] as usize;
            let cc = (r0 >> 4) & 0x03;
            let a17 = if r0 & 0x80 != 0 {
                (r0 >> 3) & 1
            } else {
                (raw >> 7) & 1
            };
            let bank = (cc << 8) | (a17 << 7) | (raw & 0x7F);
            mirror_bank(bank, self.chr_count_1k)
        };
        bank * CHR_BANK_1K + within
    }

    /// The outer register file. Mask `$F007`: register number is the low three
    /// address bits, and A11-A3 alias. Lockout (`$xxx3` bit 7) freezes every
    /// register except `$xxx2`.
    fn write_outer(&mut self, addr: u16, value: u8) {
        let index = (addr & 0x0007) as usize;
        if index >= self.regs.len() {
            return;
        }
        if self.regs[3] & 0x80 != 0 && index != 2 {
            return;
        }
        self.regs[index] = value;
    }
}

impl Mapper for Kt008 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    fn sram(&self) -> &[u8] {
        &self.wram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.wram
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn reset(&mut self) {
        // "All registers are write-only and set to $00 at power-up and/or
        // reset" (`NES_2.0_Mapper_268`). The MMC3's own registers are not reset
        // by a console reset, so only the outer file is cleared here.
        self.regs = [0; 6];
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            // The outer registers are write-only.
            0x4020..=0x5FFF => true,
            // Work RAM is open bus while `$A001` leaves it disabled.
            0x6000..=0x7FFF => !self.core.prg_ram_enabled(),
            _ => false,
        }
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF if self.core.prg_ram_enabled() => {
                self.wram[usize::from(addr - 0x6000) % self.wram.len()]
            }
            0x8000..=0xFFFF => {
                let bank = self.prg_bank_index(addr);
                self.prg_rom[bank * PRG_BANK_8K + (addr as usize & 0x1FFF)]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x5000..=0x5FFF => self.write_outer(addr, value),
            0x6000..=0x7FFF if self.core.prg_ram_writable() => {
                self.wram[usize::from(addr - 0x6000) % self.wram.len()] = value;
            }
            0x8000..=0xFFFF => self.core.cpu_write(addr, value),
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        if addr < 0x2000 {
            let off = self.chr_offset(addr);
            self.chr[off]
        } else {
            self.core.ppu_read(addr)
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        if addr < 0x2000 {
            let off = self.chr_offset(addr);
            self.chr[off]
        } else {
            self.core.ppu_peek(addr)
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if addr < 0x2000 {
            if self.chr_is_ram {
                let off = self.chr_offset(addr);
                self.chr[off] = value;
            }
        } else {
            self.core.ppu_write(addr, value);
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        self.core.nametable_address(addr)
    }

    fn current_mirroring(&self) -> Mirroring {
        self.core.current_mirroring()
    }

    fn notify_a12(&mut self, level: bool) {
        self.core.notify_a12(level);
    }

    fn notify_a12_at_sub_dot(&mut self, level: bool, sub_dot: u8) {
        self.core.notify_a12_at_sub_dot(level, sub_dot);
    }

    fn notify_cpu_cycle(&mut self) {
        self.core.notify_cpu_cycle();
    }

    fn irq_pending(&self) -> bool {
        self.core.irq_pending()
    }

    fn irq_acknowledge(&mut self) {
        self.core.irq_acknowledge();
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = self.core.debug_info();
        info.mapper_id = 224;
        info.name = "Jncota KT-008 (224)".to_string();
        info.irq_kind = "PPU A12 (MMC3, NEC)";
        for (i, r) in self.regs.iter().enumerate() {
            info.extra.push((format!("outer{i}"), format!("{r:#04x}")));
        }
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let core = self.core.save_state();
        let chr = if self.chr_is_ram { self.chr.len() } else { 0 };
        let mut out = Vec::with_capacity(1 + 6 + 4 + core.len() + chr + self.wram.len());
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.regs);
        out.extend_from_slice(&(core.len() as u32).to_le_bytes());
        out.extend_from_slice(&core);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out.extend_from_slice(&self.wram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        const HEAD: usize = 1 + 6 + 4;
        if data.len() < HEAD {
            return Err(MapperError::WrongLength {
                expected: HEAD,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let core_len = u32::from_le_bytes([data[7], data[8], data[9], data[10]]) as usize;
        let chr = if self.chr_is_ram { self.chr.len() } else { 0 };
        // Checked arithmetic: `core_len` comes from the blob and a plain sum
        // wraps on a 32-bit target before the slice is taken.
        let expected = HEAD
            .checked_add(core_len)
            .and_then(|n| n.checked_add(chr + self.wram.len()));
        if expected != Some(data.len()) {
            return Err(MapperError::WrongLength {
                expected: expected.unwrap_or(usize::MAX),
                got: data.len(),
            });
        }
        // Construction fixes the MMC3 to the NEC revision and no outer register
        // can change it. A blob tagged Sharp would silently restore the other
        // zero-latch IRQ behaviour, so refuse it rather than let the board's
        // fixed identity disagree with its core state. The length check above
        // guarantees the tag lies inside the core section.
        if core_len <= SAVE_REVISION_OFFSET || data[HEAD + SAVE_REVISION_OFFSET] != REVISION_TAG_NEC
        {
            return Err(MapperError::Invalid(
                "mapper 224 save state carries a non-NEC MMC3 revision tag".into(),
            ));
        }
        self.core.load_state(&data[HEAD..HEAD + core_len])?;
        self.regs.copy_from_slice(&data[1..7]);
        let mut cur = HEAD + core_len;
        if self.chr_is_ram {
            self.chr.copy_from_slice(&data[cur..cur + self.chr.len()]);
            cur += self.chr.len();
        }
        self.wram.copy_from_slice(&data[cur..cur + self.wram.len()]);
        Ok(())
    }
}

/// Mapper 224 (Jncota KT-008).
///
/// # Errors
/// [`MapperError::Invalid`] on a bad PRG/CHR size.
pub fn new_m224(
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    mirroring: Mirroring,
) -> Result<Kt008, MapperError> {
    Kt008::new(prg_rom, chr_rom, mirroring)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m004_mmc3::REVISION_TAG_SHARP;

    fn synth_prg(banks: usize) -> Box<[u8]> {
        // Each 8 KiB bank starts with its own bank number so a read identifies
        // the mapped bank without 32 MiB of fixture (the high nibble follows in
        // the second byte).
        let mut v = vec![0u8; banks * PRG_BANK_8K];
        for b in 0..banks {
            v[b * PRG_BANK_8K] = (b & 0xFF) as u8;
            v[b * PRG_BANK_8K + 1] = ((b >> 8) & 0x0F) as u8;
        }
        v.into_boxed_slice()
    }

    fn new_m(banks: usize) -> Kt008 {
        new_m224(synth_prg(banks), Box::new([]), Mirroring::Vertical).unwrap()
    }

    /// Power-on: every outer register is 0, so A20/A19 are forced low, A18/A17
    /// follow the MMC3, and the MMC3's fixed `$FE/$FF` banks compose to `$3E`
    /// and `$3F` -- the last two banks of the first 512 KiB half. The fixture
    /// is 128 banks (a power of two), so `mirror_bank` is the identity here.
    /// This is the pre-rewrite mapper-224 page's own boot note.
    #[test]
    fn power_on_fixed_banks_are_the_first_512k_half() {
        let mut m = new_m(128);
        // MMC3 R6 defaults to 0.
        assert_eq!(m.cpu_read(0x8000), 0x00, "$8000 <- R6 = bank 0");
        // `$C000` and `$E000` are the fixed `$FE/$FF` outputs composed to 0x3E
        // and 0x3F: byte 0x3E and 0x3F of the synthetic bank-number markers.
        assert_eq!(m.cpu_read(0xC000), 0x3E, "$C000 <- composed bank 0x3E");
        assert_eq!(m.cpu_read(0xE000), 0x3F, "$E000 <- composed bank 0x3F");
    }

    /// With the A19 mask set (R1 bit 6), the MMC3 drives A19 too, so the fixed
    /// banks become `$7E/$7F` of a 1 MiB image. This is how the oversize MMC3
    /// window is reached after the ROM's init code.
    #[test]
    fn a19_mask_reaches_the_second_512k_half() {
        let mut m = new_m(128);
        m.cpu_write(0x5001, 0x40); // H = 1: PRG A19 from the MMC3
        assert_eq!(m.cpu_read(0xC000), 0x7E);
        assert_eq!(m.cpu_read(0xE000), 0x7F);
    }

    /// Full offset mode: `$xxx0`/`$xxx1` select a 128 KiB page (CCKKJEEE) and
    /// the MMC3 selects within it. Choose page 1 and inner bank 0x20, i.e.
    /// physical bank 0x120; check both the `KK` page bits and the A18 literal
    /// against the MMC3 bit it replaces.
    #[test]
    fn page_and_offset_masks_compose_the_documented_bank() {
        let mut m = new_m(512);
        // Desired physical bank 0x120 = CCKK 0001, A20..A13 = 0x20.
        // CC = 0, KK = 1 (R1 bits 3-2), J = A20 = 0, E2 = A19 = 0,
        // E1 = A18 = 1, E0 = A17 = 0.
        // Masks: B = 1 (A17 offset), G = 1 (A18 offset),
        //        H = 0 (A19 offset), I = 0 (A20 offset).
        m.cpu_write(0x5000, 0x40 | 0x02); // B=1, EEE = 0b010
        m.cpu_write(0x5001, 0x80 | 0x04); // G=1, KK=1
        m.cpu_write(0x8000, 0x06); // select MMC3 R6
        m.cpu_write(0x8001, 0x00); // low nibble A16..A13 = 0
        assert_eq!(m.cpu_read(0x8000), 0x20);
        assert_eq!(m.cpu_read(0x8001), 0x01);
    }

    /// A17/A18 mask polarity: the same MMC3 bank value with the masks clear
    /// must use the MMC3 bits, not the `EEE` literals.
    #[test]
    fn mmc3_mask_polarity_picks_the_mmc3_bit() {
        let mut m = new_m(128);
        // R6 = 0x20 (A18 set). With $xxx0/$xxx1 clear, B and G are clear, so
        // A17/A18 come from the MMC3; A20/A19 come from J/E2 = 0. Physical
        // bank = 0x20.
        m.cpu_write(0x8000, 0x06);
        m.cpu_write(0x8001, 0x20);
        assert_eq!(m.cpu_read(0x8000), 0x20);
        // Setting B and G substitutes the E literals. With E both 0, A18/A17
        // are forced low, so the same R6 value now maps to bank 0x00.
        m.cpu_write(0x5000, 0x40); // B=1, EEE=0
        m.cpu_write(0x5001, 0x80); // G=1, J/KK=0
        assert_eq!(m.cpu_read(0x8000), 0x00);
    }

    /// Register window decode: mask `$F007` aliases A11-A3, so `$5000`,
    /// `$5008` and `$5FF8` are the same register; `$xxx2` is a different one.
    #[test]
    fn outer_window_aliases_a11_to_a3() {
        let mut m = new_m(128);
        // Write register 1 through three aliases; the last write wins.
        m.cpu_write(0x5001, 0x00);
        m.cpu_write(0x5009, 0x40);
        m.cpu_write(0x5FF9, 0x00);
        // H is now clear again, so the fixed banks stay in the first half.
        assert_eq!(m.cpu_read(0xE000), 0x3F);
        // A $xxx2 write is a different register and does not disturb the reset
        // composition.
        m.cpu_write(0x5002, 0xFF);
        assert_eq!(m.cpu_read(0xE000), 0x3F);
    }

    /// Lockout (`$xxx3` bit 7) freezes every outer register but `$xxx2`.
    #[test]
    fn lockout_freezes_all_but_register_two() {
        let mut m = new_m(128);
        m.cpu_write(0x5001, 0x40); // H=1 -> fixed banks 0x7E/0x7F
        assert_eq!(m.cpu_read(0xE000), 0x7F);
        m.cpu_write(0x5003, 0x80); // lockout
        m.cpu_write(0x5001, 0x00); // ignored
        assert_eq!(m.cpu_read(0xE000), 0x7F, "R1 write after lockout ignored");
        // R2 remains writable; nothing this board reads depends on it, but the
        // write must not panic and must not change the locked state.
        m.cpu_write(0x5002, 0x5A);
        assert_eq!(m.cpu_read(0xE000), 0x7F);
    }

    /// Reset clears the outer file (but not the MMC3's registers).
    #[test]
    fn reset_clears_outer_registers() {
        let mut m = new_m(128);
        m.cpu_write(0x5001, 0x40);
        assert_eq!(m.cpu_read(0xE000), 0x7F);
        m.reset();
        assert_eq!(m.cpu_read(0xE000), 0x3F);
    }

    /// MMC3 `$A000` sets the header-switched mirroring, and the board reports
    /// it through `current_mirroring` / `nametable_address`.
    #[test]
    fn mmc3_a000_switches_mirroring() {
        let mut m = new_m(128);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0xA000, 0x01);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        // The four logical nametables fold in pairs under either layout.
        let a = m.nametable_address(0x2000);
        let b = m.nametable_address(0x2400);
        assert_eq!(a / 0x400, b / 0x400);
    }

    /// CHR-RAM is 8 KiB and writable; the MMC3's CHR bank registers select the
    /// 1 KiB page, so a write through one bank does not appear through another.
    #[test]
    fn chr_ram_is_writable_and_banked() {
        let mut m = new_m(128);
        m.ppu_write(0x0000, 0xAB);
        assert_eq!(m.ppu_read(0x0000), 0xAB);
        // CHR mode 0, R0 = 2 -> slot 0 reads CHR bank 2 (currently zero).
        m.cpu_write(0x8000, 0x00);
        m.cpu_write(0x8001, 0x02);
        assert_eq!(m.ppu_read(0x0000), 0x00);
        m.ppu_write(0x0000, 0xCD);
        assert_eq!(m.ppu_read(0x0000), 0xCD);
        // Back to bank 0: the original byte is still there.
        m.cpu_write(0x8001, 0x00);
        assert_eq!(m.ppu_read(0x0000), 0xAB);
    }

    /// MMC3 `$A001` gates the 8 KiB work RAM at `$6000-$7FFF`.
    #[test]
    fn wram_is_gated_by_a001() {
        let mut m = new_m(128);
        m.cpu_write(0x6000, 0x11);
        assert_eq!(m.cpu_read(0x6000), 0x11);
        m.cpu_write(0xA001, 0x00); // disable
        assert!(m.cpu_read_unmapped(0x6000));
        m.cpu_write(0xA001, 0x80); // enable
        assert!(!m.cpu_read_unmapped(0x6000));
        assert_eq!(m.cpu_read(0x6000), 0x11);
    }

    /// Save-state round-trip: outer registers, WRAM and CHR-RAM all survive.
    #[test]
    fn save_state_round_trips() {
        let mut m = new_m(128);
        m.cpu_write(0x5001, 0x40);
        m.cpu_write(0x6000, 0x5A);
        m.ppu_write(0x1234, 0x77);
        let blob = m.save_state();

        let mut n = new_m(128);
        n.load_state(&blob).unwrap();
        assert_eq!(n.cpu_read(0xE000), m.cpu_read(0xE000));
        assert_eq!(n.cpu_read(0x6000), 0x5A);
        assert_eq!(n.ppu_read(0x1234), 0x77);
    }

    /// The KT-008 fixes the MMC3 to its NEC revision at construction. A state
    /// tagged Sharp would silently change the zero-latch IRQ behaviour (a latch
    /// of 0 fires every scanline on Sharp, stops IRQs on NEC), so it must be
    /// refused. The wrapper's own header is version(1) + outer regs(6) +
    /// core-length(4), then the embedded MMC3 blob.
    #[test]
    fn non_nec_mmc3_revision_is_refused() {
        const CORE_OFFSET: usize = 1 + 6 + 4;
        let m = new_m(128);
        let blob = m.save_state();

        // A freshly generated state is NEC and loads.
        let mut fresh = new_m(128);
        fresh.load_state(&blob).unwrap();

        // Point the embedded MMC3 revision tag at Sharp (0).
        let mut tampered = blob.clone();
        tampered[CORE_OFFSET + SAVE_REVISION_OFFSET] = REVISION_TAG_SHARP;
        let mut victim = new_m(128);
        assert!(matches!(
            victim.load_state(&tampered),
            Err(MapperError::Invalid(_))
        ));
    }

    /// The KT-008 is a two-screen board (`fixed_4screen` cleared at
    /// construction), and the shared MMC3 loader now rejects a blob that flips
    /// that byte. Seen through the board under review: the wrapper passes the
    /// revision check, then the core refuses the inconsistent state.
    #[test]
    fn flipped_fixed_4screen_is_refused() {
        const CORE_OFFSET: usize = 1 + 6 + 4;
        const MMC3_FIXED_4SCREEN_OFFSET: usize = 13;
        let m = new_m(128);
        let blob = m.save_state();

        let mut fresh = new_m(128);
        fresh.load_state(&blob).unwrap();

        let mut tampered = blob.clone();
        tampered[CORE_OFFSET + MMC3_FIXED_4SCREEN_OFFSET] = 1;
        let mut victim = new_m(128);
        assert!(matches!(
            victim.load_state(&tampered),
            Err(MapperError::Invalid(_))
        ));
    }

    /// A truncated or over-long state is refused with a typed error.
    #[test]
    fn bad_save_state_length_is_refused() {
        let m = new_m(128);
        let blob = m.save_state();
        let mut short = blob.clone();
        short.pop();
        let mut n = new_m(128);
        assert!(matches!(
            n.load_state(&short),
            Err(MapperError::WrongLength { .. })
        ));
        let mut long = blob;
        long.push(0);
        assert!(n.load_state(&long).is_err());
    }
}
