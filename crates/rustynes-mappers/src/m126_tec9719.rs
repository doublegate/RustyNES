// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 126: multicarts on the TEC9719, an MMC3 with four outer registers that
//! can also imitate NROM, UNROM and ANROM (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_534` (local mirror of 2026-06-15);
//! no reference-emulator source was read. The MMC3 is the project's own
//! [`Mmc3`], used as a register file and IRQ counter.
//!
//! That page covers 126, 422 and 534 together; only 126 is built here. Its four
//! registers sit at `$6000-$7FFF` (mask `$E003`) and are cleared by a reset:
//!
//! ```text
//!   $6000  D~[XYbB CPPp]  X/Y  CHR/PRG A17 from C/p instead of the MMC3
//!                         p    PRG A17 if Y;  PP  PRG A19-A18;  B  PRG A20
//!                         C    CHR A17 if X;  b  CHR A18;  B  CHR A19
//!                         b    PRG A21, inverted;  D2 (upper P)  CHR A20
//!   $6001  D~[.... .PEM]  M  PRG A0 from the solder pad;  E  $A000 bit 1 selects
//!                         single-screen mirroring
//!   $6002  D~[LGFE DCBA]  DCBA  CHR A16-A13 in 8 KiB mode; E, F, G lock B, C, D
//!   $6003  D~[L.M8 DCBA]  L  lock $6000, $6001, $6003;  M  ANROM mirroring
//!                         8  8 KiB CHR mode;  DCBA  PRG mode
//! ```
//!
//! **PRG modes** follow the page's table: 0 is the MMC3, 1 and 2 NROM-128, 3
//! NROM-256, D UNROM and F ANROM, with the two "nonsense" modes C and E built from
//! the same table; 4-7 repeat 0-3. With bit D, CPU A0 is 1 for every write to
//! `$8000-$FFFF`, and in modes D and F A13 and A14 are 0 as well, so any such write
//! is `$8001`. Modes 8-B are C-F "but latch reachable only at $8000-$9FFF", which is
//! what the A0 rule alone gives.
//!
//! **`$A001` does not gate the registers here.** The page says they "can only be
//! written to if the WRAM bit is enabled in the MMC3 ($A001=$80)". The local dump
//! writes `$00` to `$A001` at power-on, never enables it, and then writes all four
//! registers to draw its menu and start a game, so on this board they always answer.
//!
//! Choices the page does not make:
//!
//! - **The inversion of `b` is applied to PRG A21 only.** The page says the bit is
//!   inverted "before being output to the respective ASIC pin". The local dump's
//!   menu is drawn from the CHR half that the plain bit selects.
//! - **`L` in `$6002` does not hold itself.** The page says "Lock GFE bits", and `L`
//!   is not among them, so a write with `L` clear is taken and the write after it can
//!   release the locks. If the chip held `L` as well, only a reset could. No local
//!   dump tells the two apart.
//! - **The solder pad (SL0) reads 0**, and submappers 1 and 2 (two PRG chips) and
//!   the work RAM that the registers overlay are not built: no header field or local
//!   dump carries them.
//! - **IRQ revision.** "Mappers 126 and 422 implement it normally", so the project's
//!   default.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::m004_mmc3::{Mmc3, Mmc3Revision};
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use crate::mmc3_boards::mirror_bank;
use alloc::{boxed::Box, format, string::ToString, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const VRAM_2K: usize = 0x0800;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM and the MMC3.
const STATE_HEAD: usize = 6;

/// Mapper 126 (TEC9719 multicart ASIC).
pub struct Tec9719 {
    /// The MMC3 clone: register file and IRQ counter.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or 8 KiB of CHR-RAM when the image has none.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    /// CIRAM, under the board's own mirroring modes.
    vram: Box<[u8]>,
    /// `$6000`: the outer banks.
    outer: u8,
    /// `$6001`: the solder-pad read and the mirroring extension.
    misc: u8,
    /// `$6002`: the 8 KiB CHR bank and its lock bits.
    chr_8k: u8,
    /// `$6003`: the PRG, CHR and mirroring modes, and the lock.
    mode: u8,
    /// The last `$A000` value, whose bit 1 the MMC3 ignores.
    a000: u8,
}

impl Tec9719 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 8 KiB
    /// or CHR is not a multiple of 1 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 126 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 126 CHR-ROM size {} is not a multiple of 1 KiB",
                chr_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr = if chr_is_ram {
            vec![0u8; 8 * CHR_BANK_1K].into_boxed_slice()
        } else {
            chr_rom
        };
        Ok(Self {
            core: Mmc3::register_core(mirroring, Mmc3Revision::Sharp),
            prg_rom,
            chr,
            chr_is_ram,
            vram: vec![0u8; VRAM_2K].into_boxed_slice(),
            outer: 0,
            misc: 0,
            chr_8k: 0,
            mode: 0,
            a000: 0,
        })
    }

    /// The inner PRG A17-A13 for `addr`, from the page's mode table.
    fn prg_inner(&self, addr: u16) -> u8 {
        let a13 = ((addr >> 13) & 1) as u8;
        let a14 = ((addr >> 14) & 1) as u8;
        let r6 = self.core.bank_register(6);
        // The register of an 8 KiB slot, or `None` for the fixed $C000-$FFFF.
        let slot = match addr & 0xE000 {
            0x8000 => Some(r6),
            0xA000 => Some(self.core.bank_register(7)),
            _ => None,
        };
        let fixed = 0x1E | a13;
        match (self.mode & 0x08 != 0, self.mode & 0x03) {
            (false, 0) => self.core.prg_bank_raw(addr),
            (false, 3) => (r6 & 0x1C) | (a14 << 1) | a13,
            (false, _) => (r6 & 0x1E) | a13,
            (true, 0) => slot.map_or(fixed, |r| ((r & 0x0E) << 1) | (r & 0x03)),
            (true, 1) => slot.map_or(fixed, |_| ((r6 & 0x0F) << 1) | a13),
            (true, 2) => slot.map_or(fixed, |r| ((r & 0x07) << 2) | (r & 0x03)),
            (true, _) => ((r6 & 0x07) << 2) | (a14 << 1) | a13,
        }
    }

    /// The 8 KiB PRG bank for `addr` (`$8000-$FFFF`), before the mirror.
    fn prg_bank(&self, addr: u16) -> usize {
        let o = usize::from(self.outer);
        let mut bank = usize::from(self.prg_inner(addr) & 0x1F);
        if o & 0x40 != 0 {
            bank = (bank & 0x0F) | ((o & 1) << 4);
        }
        bank | ((o & 0x06) << 4) | ((o & 0x10) << 3) | ((!o & 0x20) << 3)
    }

    /// The 1 KiB CHR bank, before the mirror.
    fn chr_bank(&self, addr: u16) -> usize {
        let o = usize::from(self.outer);
        let raw = self.core.chr_bank_1k(addr);
        let mut bank = if self.mode & 0x10 == 0 {
            raw & 0xFF
        } else {
            (raw & 0x80) | (usize::from(self.chr_8k & 0x0F) << 3) | usize::from((addr >> 10) & 7)
        };
        if o & 0x80 != 0 {
            bank = (bank & 0x7F) | ((o & 0x08) << 4);
        }
        bank | ((o & 0x20) << 3) | ((o & 0x10) << 5) | ((o & 0x04) << 8)
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = mirror_bank(self.chr_bank(addr), self.chr.len() / CHR_BANK_1K);
        bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))
    }

    fn vram_offset(&self, addr: u16) -> usize {
        usize::from(self.nametable_address(addr)) & (VRAM_2K - 1)
    }

    /// A write to `$6000-$7FFF`.
    const fn write_outer(&mut self, addr: u16, value: u8) {
        let locked = self.mode & 0x80 != 0;
        match addr & 3 {
            0 if !locked => self.outer = value,
            1 if !locked => self.misc = value,
            2 => {
                // E, F and G hold B, C and D; L holds G, F and E, not itself.
                let hold =
                    ((self.chr_8k >> 3) & 0x0E) | if self.chr_8k & 0x80 != 0 { 0x70 } else { 0 };
                self.chr_8k = (value & !hold) | (self.chr_8k & hold);
            }
            3 if !locked => self.mode = value,
            _ => {}
        }
    }
}

impl Mapper for Tec9719 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    /// Nothing on the board answers a read below `$8000`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        // The solder pad SL0, taken as 0, replaces CPU A0 while `$6001` says so.
        let addr = if self.misc & 1 != 0 { addr & !1 } else { addr };
        let bank = mirror_bank(self.prg_bank(addr), self.prg_rom.len() / PRG_BANK_8K);
        self.prg_rom[bank * PRG_BANK_8K + (usize::from(addr) & (PRG_BANK_8K - 1))]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x7FFF => self.write_outer(addr, value),
            0x8000..=0xFFFF => {
                let addr = match self.mode & 0x0D {
                    0x0D => 0x8001,
                    m if m & 0x08 != 0 => addr | 1,
                    _ => addr,
                };
                if addr & 0xE001 == 0xA000 {
                    self.a000 = value & 3;
                }
                self.core.cpu_write(addr, value);
            }
            _ => {}
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        if self.chr_is_ram {
            return None;
        }
        u32::try_from(self.chr_offset(addr & 0x1FFF)).ok()
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        if addr >= 0x2000 {
            return self.vram[self.vram_offset(addr)];
        }
        self.chr[self.chr_offset(addr)]
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if addr >= 0x2000 {
            let off = self.vram_offset(addr);
            self.vram[off] = value;
        } else if self.chr_is_ram {
            let off = self.chr_offset(addr);
            self.chr[off] = value;
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        let single = |b: bool| {
            if b {
                Mirroring::SingleScreenB
            } else {
                Mirroring::SingleScreenA
            }
        };
        if self.mode & 0x20 != 0 {
            single(self.core.bank_register(6) & 0x10 != 0)
        } else if self.misc & 0x02 != 0 && self.a000 & 0x02 != 0 {
            single(self.a000 & 1 != 0)
        } else {
            self.core.current_mirroring()
        }
    }

    /// "Set to $00 on reset", all four registers.
    fn reset(&mut self) {
        self.outer = 0;
        self.misc = 0;
        self.chr_8k = 0;
        self.mode = 0;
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
        info.mapper_id = 126;
        info.name = "TEC9719 (126)".to_string();
        info.mirroring = crate::mapper::mirroring_name(self.current_mirroring());
        info.extra
            .push(("outer".to_string(), format!("{:#04x}", self.outer)));
        info.extra
            .push(("misc".to_string(), format!("{:#04x}", self.misc)));
        info.extra
            .push(("chr_8k".to_string(), format!("{:#04x}", self.chr_8k)));
        info.extra
            .push(("mode".to_string(), format!("{:#04x}", self.mode)));
        info.extra
            .push(("a000".to_string(), format!("{:#04x}", self.a000)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&[self.outer, self.misc, self.chr_8k, self.mode, self.a000]);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out.extend_from_slice(&self.core.save_state());
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chr = if self.chr_is_ram { self.chr.len() } else { 0 };
        let fixed = STATE_HEAD + self.vram.len() + chr;
        if data.len() < fixed {
            return Err(MapperError::WrongLength {
                expected: fixed,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // Checked before the first assignment, so a refused state leaves the
        // board as it was.
        if data[5] & !0x03 != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 126 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        // The MMC3 part is the remainder; it checks its own length and content
        // before it writes anything.
        self.core
            .load_state_pinned_revision(&data[fixed..], Mmc3Revision::Sharp)?;
        self.outer = data[1];
        self.misc = data[2];
        self.chr_8k = data[3];
        self.mode = data[4];
        self.a000 = data[5];
        let mut rest = &data[STATE_HEAD..fixed];
        let (head, tail) = rest.split_at(self.vram.len());
        self.vram.copy_from_slice(head);
        rest = tail;
        if self.chr_is_ram {
            self.chr.copy_from_slice(rest);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image of `len` bytes whose every `unit` bytes open with their index.
    fn banked(len: usize, unit: usize) -> Box<[u8]> {
        let mut v = vec![0u8; len];
        for (i, bank) in v.chunks_mut(unit).enumerate() {
            bank[0] = i as u8;
            bank[1] = (i >> 8) as u8;
        }
        v.into_boxed_slice()
    }

    fn board() -> Tec9719 {
        Tec9719::new(
            banked(2 * 1024 * 1024, PRG_BANK_8K),
            banked(1024 * 1024, CHR_BANK_1K),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    fn mmc3(m: &mut Tec9719, r: u8, v: u8) {
        m.cpu_write(0x8000, r);
        m.cpu_write(0x8001, v);
    }

    fn chr(m: &mut Tec9719, a: u16) -> usize {
        usize::from(m.ppu_read(a)) | usize::from(m.ppu_read(a + 1)) << 8
    }

    /// The four 8 KiB banks the CPU sees.
    fn prg(m: &mut Tec9719) -> [u8; 4] {
        [0x8000, 0xA000, 0xC000, 0xE000].map(|a| m.cpu_read(a))
    }

    /// `$6000`: PRG A17 under Y, A19-A18 and A20.
    #[test]
    fn m126_prg_outer_bank() {
        let mut m = board();
        mmc3(&mut m, 6, 0x15);
        for (outer, want) in [
            (0x00u8, 0x15u8),
            (0x40, 0x05),
            (0x41, 0x15),
            (0x02, 0x35),
            (0x04, 0x55),
            (0x10, 0x95),
            (0x20, 0x15),
        ] {
            m.cpu_write(0x6000, outer);
            assert_eq!(m.cpu_read(0x8000), want, "{outer:#04x}");
        }
    }

    /// With 4 MiB, bit 5 is PRG A21 inverted: the reset value boots the second half.
    #[test]
    fn m126_prg_a21_is_inverted() {
        let mut m = Tec9719::new(
            banked(4 * 1024 * 1024, PRG_BANK_8K),
            Box::new([]),
            Mirroring::Vertical,
        )
        .unwrap();
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0x8001)), (0, 1));
        m.cpu_write(0x6000, 0x20);
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0x8001)), (0, 0));
    }

    /// `$6000`: CHR A17 under X, then mapper 126's order, b as A18 and B as A19.
    #[test]
    fn m126_chr_outer_bank() {
        let mut m = board();
        mmc3(&mut m, 2, 0x85);
        for (outer, want) in [
            (0x00u8, 0x085usize),
            (0x80, 0x005),
            (0x88, 0x085),
            (0x20, 0x185),
            (0x10, 0x285),
        ] {
            m.cpu_write(0x6000, outer);
            assert_eq!(chr(&mut m, 0x1000), want, "{outer:#04x}");
        }
    }

    /// Every row of the page's PRG mode table.
    #[test]
    fn m126_prg_modes() {
        let mut m = board();
        mmc3(&mut m, 6, 0x16);
        mmc3(&mut m, 7, 0x0B);
        for (mode, want) in [
            (0x0u8, [0x16u8, 0x0B, 0x1E, 0x1F]),
            (0x1, [0x16, 0x17, 0x16, 0x17]),
            (0x2, [0x16, 0x17, 0x16, 0x17]),
            (0x3, [0x14, 0x15, 0x16, 0x17]),
            (0x4, [0x16, 0x0B, 0x1E, 0x1F]),
            (0x7, [0x14, 0x15, 0x16, 0x17]),
            (0xC, [0x0E, 0x17, 0x1E, 0x1F]),
            (0xD, [0x0C, 0x0D, 0x1E, 0x1F]),
            (0xE, [0x1A, 0x0F, 0x1E, 0x1F]),
            (0xF, [0x18, 0x19, 0x1A, 0x1B]),
            (0x9, [0x0C, 0x0D, 0x1E, 0x1F]),
            (0xB, [0x18, 0x19, 0x1A, 0x1B]),
        ] {
            m.cpu_write(0x6003, mode);
            assert_eq!(prg(&mut m), want, "mode {mode:X}");
        }
    }

    /// UNROM and ANROM modes: any high write is `$8001`; in 9 and B only
    /// `$8000-$9FFF` reaches it.
    #[test]
    fn m126_latch_writes() {
        let mut m = board();
        m.cpu_write(0x8000, 6);
        m.cpu_write(0x6003, 0x0D);
        m.cpu_write(0xFFF0, 0x0D);
        assert_eq!(m.cpu_read(0x8000), 26);
        m.cpu_write(0x6003, 0x09);
        m.cpu_write(0xC000, 7);
        assert_eq!(m.cpu_read(0x8000), 26);
        m.cpu_write(0x8000, 7);
        assert_eq!(m.cpu_read(0x8000), 14);
    }

    /// `$6002`: the 8 KiB CHR bank, its lock bits and the lock on them.
    #[test]
    fn m126_chr_8k_mode_and_locks() {
        let mut m = board();
        m.cpu_write(0x6003, 0x10);
        m.cpu_write(0x6002, 0x0F);
        assert_eq!(chr(&mut m, 0x1C00), 0x7F);
        m.cpu_write(0x6002, 0x1F); // lock B at 1
        m.cpu_write(0x6002, 0x00);
        assert_eq!(chr(&mut m, 0x0000), 2 * 8, "B kept, its lock released");
        m.cpu_write(0x6002, 0xF6); // B, C, D locked and the locks locked
        m.cpu_write(0x6002, 0x09);
        assert_eq!(chr(&mut m, 0x0000), 7 * 8, "only A moves");
        // L does not hold itself: that write had L clear, so the next one
        // clears E, F and G, and the one after it moves B, C and D.
        m.cpu_write(0x6002, 0x00);
        assert_eq!(chr(&mut m, 0x0000), 6 * 8, "B, C, D held once more");
        m.cpu_write(0x6002, 0x09);
        assert_eq!(chr(&mut m, 0x0000), 9 * 8, "every lock released");
    }

    /// Mirroring from `$A000`, from `$A000` bit 1 with E, and from R6 bit 4.
    #[test]
    fn m126_mirroring_modes() {
        let mut m = board();
        for (misc, a000, want) in [
            (0u8, 0u8, Mirroring::Vertical),
            (0, 3, Mirroring::Horizontal),
            (2, 1, Mirroring::Horizontal),
            (2, 2, Mirroring::SingleScreenA),
            (2, 3, Mirroring::SingleScreenB),
        ] {
            m.cpu_write(0x6001, misc);
            m.cpu_write(0xA000, a000);
            assert_eq!(m.current_mirroring(), want);
        }
        m.cpu_write(0x6003, 0x20);
        mmc3(&mut m, 6, 0x0F);
        assert_eq!(m.current_mirroring(), Mirroring::SingleScreenA);
        mmc3(&mut m, 6, 0x10);
        assert_eq!(m.current_mirroring(), Mirroring::SingleScreenB);
    }

    /// The registers ignore `$A001`, lock with `$6003` bit 7 and clear on reset.
    #[test]
    fn m126_register_access() {
        let mut m = board();
        m.cpu_write(0xA001, 0);
        m.cpu_write(0x7FFC, 2);
        assert_eq!(m.cpu_read(0xE000), 0x3F);
        m.cpu_write(0x6003, 0x80);
        for a in [0x6000u16, 0x6001, 0x6003] {
            m.cpu_write(a, 0x05);
        }
        assert_eq!(m.cpu_read(0xE000), 0x3F, "locked");
        m.reset();
        assert_eq!(m.cpu_read(0xE000), 0x1F);
        // `$6001` bit 0: the pad replaces A0.
        m.prg_rom[1] = 0x77;
        assert_eq!(m.cpu_read(0x8001), 0x77);
        m.cpu_write(0x6001, 1);
        assert_eq!(m.cpu_read(0x8001), 0);
    }

    /// The MMC3's A12 counter, its acknowledge and `$A000` reach the board.
    #[test]
    fn m126_mmc3_irq_and_mirroring_are_wired() {
        let mut m = board();
        m.cpu_write(0xC000, 2);
        m.cpu_write(0xC001, 0);
        m.cpu_write(0xE001, 0);
        for _ in 0..3 {
            assert!(!m.irq_pending(), "the counter has not run out");
            for _ in 0..8 {
                m.notify_cpu_cycle();
            }
            m.notify_a12(true);
            m.notify_a12(false);
        }
        m.notify_cpu_cycle();
        assert!(m.irq_pending(), "latch 2: the third edge");
        m.cpu_write(0xE000, 0);
        assert!(!m.irq_pending(), "acknowledged");
        m.cpu_write(0xA000, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0xA000, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    #[test]
    fn m126_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xA000, 2);
        m.cpu_write(0x6000, 0x12);
        m.cpu_write(0x6001, 0x02);
        m.cpu_write(0x6002, 0x05);
        m.cpu_write(0x6003, 0x10);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0xE000), 0xBF);
        assert_eq!(chr(&mut m2, 0x0000), 0x228);
        assert_eq!(m2.current_mirroring(), Mirroring::SingleScreenA);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        assert!(m3.load_state(&blob[..STATE_HEAD - 1]).is_err(), "no head");
        let mut bad = blob.clone();
        bad[5] = 4;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
