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
//! - `$xxx2` `STTT MMMM` -- GNROM CHR offset and mask (not used here:
//!   GNROM mode is not modelled).
//! - `$xxx3` `NPZP QQRS` -- bit 7 N: lockout (freezes every register but
//!   `$xxx2`; the page adds "only works in MMC3 mode"); bit 6 P: "weird MMC3
//!   mode", the high bit of the two-bit banking mode (`$40`); bit 5 Z: "also
//!   enable PRG RAM in `$5000-$5FFF`"; bit 4 P: GNROM mode, the low banking
//!   mode bit (`$10`); QQR (bits 3-1): GNROM PRG offset (A16/A15/A14); S
//!   (bit 0): SC1. Of these only N is acted on; bits 6-4 are stored but
//!   their modes are not modelled (see below).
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
//! - **PRG-RAM in `$5000-$5FFF`** (`$xxx3` bit 5): on this submapper-1 board
//!   the outer registers already occupy that window; work RAM is modelled only
//!   at `$6000-$7FFF`, gated by MMC3 `$A001`, and reads of `$5000-$5FFF` stay
//!   open bus whatever bit 5 says.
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
    clippy::cast_lossless,
    clippy::missing_const_for_fn,
    clippy::doc_markdown
)]

use crate::cartridge::Mirroring;
use crate::m004_mmc3::{Mmc3, Mmc3Revision};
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
        // Never zero: CHR-RAM is 8 KiB, and an empty `chr_rom` selects CHR-RAM,
        // so a CHR-ROM image here is at least 1 KiB (a non-empty multiple).
        let chr_count_1k = chr.len() / CHR_BANK_1K;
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
    /// register except `$xxx2`, but it "only works in MMC3 mode"
    /// (`NES_2.0_Mapper_268`): with `$xxx3` bit 4 (GNROM mode) also set, the
    /// lock bit has no effect. GNROM banking itself is not modelled, but this
    /// write gate is, because it decides which later writes land.
    fn write_outer(&mut self, addr: u16, value: u8) {
        let index = (addr & 0x0007) as usize;
        if index >= self.regs.len() {
            return;
        }
        if self.regs[3] & 0x90 == 0x80 && index != 2 {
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
        // reset" (`NES_2.0_Mapper_268`): the outer file is cleared here.
        self.regs = [0; 6];
        // The MMC3's own registers survive a console reset, and `Mmc3` keeps
        // the trait's no-op `reset`, so this changes nothing today. It is
        // forwarded anyway so that a reset behaviour the core gains later
        // reaches this board without anyone remembering to wire it.
        self.core.reset();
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
                // `wram` is exactly 8 KiB, the size of this window.
                self.wram[usize::from(addr - 0x6000)]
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
                self.wram[usize::from(addr - 0x6000)] = value;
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
        // The core reports its own register file (`mode`, `R0`-`R7`), which
        // is true of the MMC3 but is not what this board maps: the core has no
        // view of the outer registers, so an `R6` of `$05` can sit in any of
        // 256 128 KiB pages. Keep the register rows and append the composed
        // physical banks the board actually reads, as 8 KiB PRG bank numbers
        // per CPU window and 1 KiB CHR bank numbers per PPU slot.
        let mut info = self.core.debug_info();
        info.mapper_id = 224;
        info.name = "Jncota KT-008 (224)".to_string();
        info.irq_kind = "PPU A12 (MMC3, NEC)";
        for window in [0x8000u16, 0xA000, 0xC000, 0xE000] {
            info.prg_banks.push((
                format!("${window:04X}"),
                format!("{:#05x}", self.prg_bank_index(window)),
            ));
        }
        for slot in 0..8u16 {
            // 1 KiB slots: `$0000`, `$0400`, ... `$1C00`.
            let addr = slot * 0x0400;
            info.chr_banks.push((
                format!("${addr:04X}"),
                format!("{:#05x}", self.chr_offset(addr) / CHR_BANK_1K),
            ));
        }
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
        // The MMC3 blob is a few KiB (scalars, 8 KiB of PRG-RAM at most, the
        // nametable RAM), so it always fits the u32 length field. Should that
        // ever stop being true, `u32::MAX` makes `load_state` refuse the state
        // as the wrong length rather than this side panicking or truncating.
        let core_len = u32::try_from(core.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&core_len.to_le_bytes());
        out.extend_from_slice(&core);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out.extend_from_slice(&self.wram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        const HEAD: usize = 1 + 6 + 4;
        // Same order as the MMC3 core's loader: an empty blob is a length
        // error, otherwise the version byte is judged first, so a blob from
        // another layout version reports `UnsupportedVersion` even when it is
        // also too short for this layout's header.
        let Some(&version) = data.first() else {
            return Err(MapperError::WrongLength {
                expected: HEAD,
                got: 0,
            });
        };
        if version != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(version));
        }
        if data.len() < HEAD {
            return Err(MapperError::WrongLength {
                expected: HEAD,
                got: data.len(),
            });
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
        // zero-latch IRQ behaviour, so the core is loaded through its pinned
        // variant: it checks the revision after its own version and length
        // checks, inside the same atomic parse, so a malformed core section is
        // reported as what it is and any refusal leaves the core unchanged.
        // That is the last fallible step; everything below only copies.
        self.core
            .load_state_pinned_revision(&data[HEAD..HEAD + core_len], Mmc3Revision::Nec)?;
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

#[cfg(test)]
// The fixtures write masked bank numbers (`b & 0xFF`, `(b >> 8) & 0x0F`) into
// bytes and rebuild a length field from a few-KiB blob; none can truncate.
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;
    use crate::m004_mmc3::{REVISION_TAG_SHARP, SAVE_FIXED_4SCREEN_OFFSET, SAVE_REVISION_OFFSET};

    /// Wrapper header: version(1) + outer regs(6) + core-length(4).
    const CORE_OFFSET: usize = 1 + 6 + 4;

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
        Kt008::new(synth_prg(banks), Box::new([]), Mirroring::Vertical).unwrap()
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
        // R2 remains writable. Nothing this board maps depends on it (GNROM
        // mode is not modelled), so observe the register itself, and check
        // the write did not disturb the locked registers.
        m.cpu_write(0x5002, 0x5A);
        assert_eq!(m.regs[2], 0x5A, "$xxx2 stays writable under lockout");
        assert_eq!(m.regs[1], 0x40, "$xxx1 kept its pre-lockout value");
        assert_eq!(m.cpu_read(0xE000), 0x7F);
        // The register also reaches the save state (byte 1 + index).
        assert_eq!(m.save_state()[1 + 2], 0x5A);
    }

    /// Lockout "only works in MMC3 mode": with `$xxx3` bit 4 (GNROM mode) set
    /// alongside bit 7, every outer register stays writable.
    #[test]
    fn lockout_is_inert_in_gnrom_mode() {
        let mut m = new_m(128);
        m.cpu_write(0x5003, 0x90); // lock bit + GNROM mode
        m.cpu_write(0x5001, 0x40); // must land: lockout is inert
        assert_eq!(m.regs[1], 0x40, "$xxx1 writable while GNROM mode is set");
        m.cpu_write(0x5003, 0x80); // back to MMC3 mode with the lock bit
        m.cpu_write(0x5001, 0x00); // now ignored
        assert_eq!(m.regs[1], 0x40, "lockout effective again in MMC3 mode");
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
    /// refused. The wrapper's own header ([`CORE_OFFSET`] bytes) precedes the
    /// embedded MMC3 blob.
    #[test]
    fn non_nec_mmc3_revision_is_refused() {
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

    /// `Kt008::new` forwards whatever mirroring the header gives to the core,
    /// so `fixed_4screen` is set only by a four-screen header; this fixture is
    /// built Vertical, so it is cleared. The shared MMC3 loader rejects a blob
    /// that flips that byte, and through this board the core refuses the
    /// inconsistent state before it reaches the revision check.
    #[test]
    fn flipped_fixed_4screen_is_refused() {
        let m = new_m(128);
        let blob = m.save_state();

        let mut fresh = new_m(128);
        fresh.load_state(&blob).unwrap();

        let mut tampered = blob.clone();
        tampered[CORE_OFFSET + SAVE_FIXED_4SCREEN_OFFSET] = 1;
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

    /// A 1 KiB-banked CHR-ROM fixture: each bank starts with its own bank
    /// number, low byte then high byte, like [`synth_prg`].
    fn synth_chr(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_1K];
        for b in 0..banks {
            v[b * CHR_BANK_1K] = (b & 0xFF) as u8;
            v[b * CHR_BANK_1K + 1] = ((b >> 8) & 0x0F) as u8;
        }
        v.into_boxed_slice()
    }

    /// Read the two-byte bank marker at the start of the PRG bank mapped at
    /// `addr`.
    fn prg_marker(m: &mut Kt008, addr: u16) -> usize {
        usize::from(m.cpu_read(addr)) | (usize::from(m.cpu_read(addr + 1)) << 8)
    }

    /// Read the two-byte bank marker at the start of the CHR bank mapped at
    /// `addr`.
    fn chr_marker(m: &mut Kt008, addr: u16) -> usize {
        usize::from(m.ppu_read(addr)) | (usize::from(m.ppu_read(addr + 1)) << 8)
    }

    /// Split a Kt008 blob into its wrapper fields, let `edit` change the
    /// embedded MMC3 section, and reassemble it with the length field matching
    /// the edited section, so the wrapper's own length check passes and the
    /// core sees exactly the defect under test.
    fn with_core_edited(blob: &[u8], edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let core_len = u32::from_le_bytes(blob[7..11].try_into().unwrap()) as usize;
        let mut core = blob[CORE_OFFSET..CORE_OFFSET + core_len].to_vec();
        edit(&mut core);
        let mut out = blob[..7].to_vec();
        out.extend_from_slice(&(core.len() as u32).to_le_bytes());
        out.extend_from_slice(&core);
        out.extend_from_slice(&blob[CORE_OFFSET + core_len..]);
        out
    }

    /// CHR-ROM path, from the 268 page's `$xxx0` diagram: `CC` (bits 5-4) is
    /// "CHR offset (CHR A19, A18) on CHR-ROM-having boards", `A` (bit 7) is
    /// "CHR mask (CHR A17 from 0: MMC3; 1: alternate)", and `D` (bit 3) is the
    /// alternate CHR A17. A 1 KiB bank is CHR A19..A10, so the bank number is
    /// `CC << 8 | A17 << 7 | MMC3 bits 6-0`. The 1 MiB fixture is a power of
    /// two, so `mirror_bank` is the identity.
    #[test]
    fn chr_rom_banks_through_cc_a_and_d() {
        let mut m = Kt008::new(synth_prg(128), synth_chr(1024), Mirroring::Vertical).unwrap();
        // CHR mode 0: R2 drives the 1 KiB slot at $1000.
        m.cpu_write(0x8000, 0x02);
        m.cpu_write(0x8001, 0x05);
        // Power-on: CC = 0, A = 0, so the bank is the MMC3's own 0x05.
        assert_eq!(chr_marker(&mut m, 0x1000), 0x005);

        // CC = 2, A = 1, D = 1: A19..A17 = 1,0,1, low seven bits 0x05.
        m.cpu_write(0x5000, 0x80 | 0x20 | 0x08);
        assert_eq!(chr_marker(&mut m, 0x1000), 0x285);

        // A = 0: CHR A17 comes from the MMC3 again, so D is ignored. With
        // R2 = 0x05 (bit 7 clear) the bank is 0x205; with R2 = 0x85 it is 0x285.
        m.cpu_write(0x5000, 0x20 | 0x08);
        assert_eq!(chr_marker(&mut m, 0x1000), 0x205);
        m.cpu_write(0x8001, 0x85);
        assert_eq!(chr_marker(&mut m, 0x1000), 0x285);

        // A = 1, D = 0 overrides the MMC3's bit 7 with 0.
        m.cpu_write(0x5000, 0x80 | 0x20);
        assert_eq!(chr_marker(&mut m, 0x1000), 0x205);
    }

    /// CHR-ROM is read-only: a PPU write to `$0000-$1FFF` is ignored.
    #[test]
    fn chr_rom_ignores_ppu_writes() {
        let mut m = Kt008::new(synth_prg(128), synth_chr(8), Mirroring::Vertical).unwrap();
        m.cpu_write(0x8000, 0x02);
        m.cpu_write(0x8001, 0x05);
        assert_eq!(m.ppu_read(0x1000), 0x05);
        m.ppu_write(0x1000, 0xEE);
        assert_eq!(m.ppu_read(0x1000), 0x05);
        assert!(m.debug_chr_rom_mut().is_some(), "CHR-ROM is exposed as ROM");
    }

    /// A CHR-ROM board saves no CHR bytes (`chr_is_ram == false`), so its blob
    /// is 8 KiB shorter than a CHR-RAM board's, round-trips through another
    /// CHR-ROM board, and is refused by a CHR-RAM board as the wrong length.
    #[test]
    fn chr_rom_save_state_round_trips_without_chr() {
        let chr_rom_board =
            || Kt008::new(synth_prg(128), synth_chr(1024), Mirroring::Vertical).unwrap();
        let mut m = chr_rom_board();
        m.cpu_write(0x5000, 0x80 | 0x20 | 0x08);
        m.cpu_write(0x8000, 0x02);
        m.cpu_write(0x8001, 0x05);
        m.cpu_write(0x6000, 0x5A);
        let blob = m.save_state();
        assert_eq!(blob.len() + 8 * CHR_BANK_1K, new_m(128).save_state().len());

        let mut n = chr_rom_board();
        n.load_state(&blob).unwrap();
        assert_eq!(chr_marker(&mut n, 0x1000), 0x285);
        assert_eq!(n.cpu_read(0x6000), 0x5A);
        assert_eq!(n.save_state(), blob);

        let mut ram_board = new_m(128);
        assert!(matches!(
            ram_board.load_state(&blob),
            Err(MapperError::WrongLength { .. })
        ));
    }

    /// PRG A20, from the `$xxx1` diagram: `I` (bit 5) is "PRG mask (PRG A20
    /// from 0: offset; 1: MMC3)" and `J` (bit 4) is the A20 offset. A20 is
    /// bit 7 of the 8 KiB bank number. 2 MiB fixture (256 banks).
    #[test]
    fn prg_a20_follows_i_and_j() {
        let mut m = new_m(256);
        m.cpu_write(0x8000, 0x06);
        m.cpu_write(0x8001, 0x80); // MMC3 bit 7 set
        // I = 0, J = 0: A20 is the offset, 0. H = 0 and E2 = 0 force A19 low.
        assert_eq!(prg_marker(&mut m, 0x8000), 0x00);
        // I = 0, J = 1: A20 is the offset, 1, whatever the MMC3 says.
        m.cpu_write(0x5001, 0x10);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x80);
        m.cpu_write(0x8001, 0x00);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x80);
        // I = 1, J = 1: A20 is the MMC3's bit 7 (now 0); J is ignored.
        m.cpu_write(0x5001, 0x30);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x00);
        m.cpu_write(0x8001, 0x80);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x80);
    }

    /// PRG A19 and A17 literals, from the `$xxx0` diagram: `EEE` is "PRG
    /// offset (PRG A19, A18, A17)". E2 (bit 2) is A19 while `H` is 0 (the
    /// power-on value); E0 (bit 0) is A17 while `B` (bit 6) is 1.
    #[test]
    fn prg_e2_and_e0_offsets() {
        let mut m = new_m(256);
        m.cpu_write(0x8000, 0x06);
        m.cpu_write(0x8001, 0x40); // MMC3 bit 6 (A19) set
        // H = 0, E2 = 0: the MMC3's A19 is ignored.
        assert_eq!(prg_marker(&mut m, 0x8000), 0x00);
        // E2 = 1: A19 = 1 -> bank 0x40, independent of the MMC3 bit.
        m.cpu_write(0x5000, 0x04);
        m.cpu_write(0x8001, 0x00);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x40);
        // B = 1, E0 = 1, E2 = 0: A17 = 1 -> bank 0x10.
        m.cpu_write(0x5000, 0x40 | 0x01);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x10);
        // B = 1, E0 = 0: the MMC3's bit 4 is ignored while B is set.
        m.cpu_write(0x8001, 0x10);
        m.cpu_write(0x5000, 0x40);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x00);
    }

    /// PRG A24..A21, from "The CCKK bits are always connected to PRG
    /// A24..A21": `CC` (`$xxx0` bits 5-4) is A24/A23 (bank bits 11/10) and
    /// `KK` (`$xxx1` bits 3-2) is A22/A21 (bank bits 9/8). The 32 MiB fixture
    /// (4096 banks, the KT-008's documented maximum) is a power of two, so no
    /// bit is reduced away.
    #[test]
    fn prg_cc_and_kk_select_the_2mib_window() {
        let mut m = new_m(4096);
        m.cpu_write(0x5000, 0x10); // CC = 1: A23
        assert_eq!(prg_marker(&mut m, 0x8000), 0x400);
        m.cpu_write(0x5000, 0x30); // CC = 3: A24, A23
        assert_eq!(prg_marker(&mut m, 0x8000), 0xC00);
        // The fixed $E000 bank keeps its power-on low bits ($3F) inside the
        // selected window.
        assert_eq!(prg_marker(&mut m, 0xE000), 0xC3F);
        m.cpu_write(0x5000, 0x20); // CC = 2
        m.cpu_write(0x5001, 0x0C); // KK = 3
        assert_eq!(prg_marker(&mut m, 0x8000), 0xB00);
    }

    /// With `H` = 1 and `I` = 1 the MMC3 drives PRG A19 and A20 from bits 6
    /// and 7 of R6/R7, so the bank value must reach the composition as all
    /// eight bits (the page's "Supports MMC3 anywhere between 128 KiB and
    /// 2 MiB", i.e. 256 8 KiB banks). A core that masked R6/R7 to the stock
    /// MMC3's six bits would map these to 0x05 and 0x03.
    #[test]
    fn r6_r7_bits_6_and_7_reach_a19_a20() {
        let mut m = new_m(256);
        m.cpu_write(0x5001, 0x40 | 0x20); // H = 1, I = 1
        m.cpu_write(0x8000, 0x06);
        m.cpu_write(0x8001, 0xC5); // R6: A20 = 1, A19 = 1, A18/A17 = 0, low 5
        m.cpu_write(0x8000, 0x07);
        m.cpu_write(0x8001, 0x83); // R7: A20 = 1, A19 = 0, low 3
        assert_eq!(prg_marker(&mut m, 0x8000), 0xC5);
        assert_eq!(prg_marker(&mut m, 0xA000), 0x83);
        m.cpu_write(0x8000, 0x06);
        m.cpu_write(0x8001, 0x40);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x40);
    }

    /// The board's MMC3 is the NEC revision: an explicit `$C001` reload to a
    /// latch of 0 raises one IRQ, and the counter's natural reload to 0 on
    /// later scanlines stays silent (Sharp would fire on every one).
    #[test]
    fn nec_zero_latch_irq_through_the_board() {
        fn a12_rise(m: &mut Kt008) {
            m.notify_a12(false);
            for _ in 0..4 {
                m.notify_cpu_cycle();
            }
            m.notify_a12(true);
            m.notify_cpu_cycle();
        }
        let mut m = new_m(128);
        m.cpu_write(0xC000, 0);
        m.cpu_write(0xC001, 0);
        m.cpu_write(0xE001, 0);
        a12_rise(&mut m);
        assert!(m.irq_pending(), "the $C001 reload to 0 asserts once");
        m.cpu_write(0xE000, 0);
        m.cpu_write(0xE001, 0);
        assert!(!m.irq_pending());
        for _ in 0..3 {
            a12_rise(&mut m);
            assert!(!m.irq_pending(), "NEC: a latch of 0 does not repeat");
        }
    }

    /// MMC3 `$A001` = `$C0`: work RAM enabled but write-protected, so reads
    /// return the stored byte and writes are dropped.
    #[test]
    fn wram_write_protect_via_a001() {
        let mut m = new_m(128);
        m.cpu_write(0x6000, 0x11);
        m.cpu_write(0xA001, 0xC0);
        assert!(!m.cpu_read_unmapped(0x6000));
        m.cpu_write(0x6000, 0x22);
        assert_eq!(m.cpu_read(0x6000), 0x11);
        m.cpu_write(0xA001, 0x80);
        m.cpu_write(0x6000, 0x22);
        assert_eq!(m.cpu_read(0x6000), 0x22);
    }

    /// The constructor refuses an empty PRG-ROM, a PRG-ROM that is not a
    /// multiple of 8 KiB, and a CHR-ROM that is not a multiple of 1 KiB.
    #[test]
    fn constructor_rejects_bad_sizes() {
        let build = |prg: usize, chr: usize| {
            Kt008::new(
                vec![0u8; prg].into_boxed_slice(),
                vec![0u8; chr].into_boxed_slice(),
                Mirroring::Vertical,
            )
        };
        assert!(matches!(build(0, 0), Err(MapperError::Invalid(_))));
        assert!(matches!(build(0x1000, 0), Err(MapperError::Invalid(_))));
        assert!(matches!(build(0x2000, 0x200), Err(MapperError::Invalid(_))));
        assert!(build(0x2000, 0).is_ok());
        assert!(build(0x2000, 0x400).is_ok());
    }

    /// The debugger reports the banks the board maps, not just the core's
    /// registers. `KK` = 1 moves every PRG window into the second 2 MiB page
    /// (bank bit 8), which the core cannot see: `$8000` (R6 = 0) is 0x100 and
    /// the fixed `$E000` is 0x13F. CHR-RAM ignores the outer bits, so `$0000`
    /// (R0 = 2) reports bank 2.
    #[test]
    fn debug_info_reports_composed_banks() {
        fn row<'a>(
            rows: &'a [(alloc::string::String, alloc::string::String)],
            key: &str,
        ) -> &'a str {
            match rows.iter().find(|(k, _)| k == key) {
                Some((_, v)) => v,
                None => panic!("missing row {key}"),
            }
        }
        let mut m = new_m(512);
        m.cpu_write(0x5001, 0x04);
        m.cpu_write(0x8000, 0x00);
        m.cpu_write(0x8001, 0x02);
        let info = m.debug_info();
        assert_eq!(row(&info.prg_banks, "$8000"), "0x100");
        assert_eq!(row(&info.prg_banks, "$E000"), "0x13f");
        assert_eq!(row(&info.chr_banks, "$0000"), "0x002");
        // The composed rows agree with what the CPU actually reads.
        assert_eq!(prg_marker(&mut m, 0x8000), 0x100);
        assert_eq!(prg_marker(&mut m, 0xE000), 0x13F);
    }

    /// A malformed core section is reported as what it is. The revision is
    /// checked inside the core's own parse, after its version and length
    /// checks, so a short core is `WrongLength` and a bad version is
    /// `UnsupportedVersion`; only a well-formed Sharp-tagged core is the
    /// revision refusal. Every refusal leaves the board unchanged.
    #[test]
    fn core_section_errors_keep_their_kind() {
        let mut src = new_m(128);
        src.cpu_write(0x5001, 0x40);
        src.cpu_write(0x8000, 0x06);
        src.cpu_write(0x8001, 0x09);
        let blob = src.save_state();

        let mut victim = new_m(128);
        victim.cpu_write(0x6000, 0x33);
        let before = victim.save_state();

        let short = with_core_edited(&blob, |c| c.truncate(20));
        assert!(matches!(
            victim.load_state(&short),
            Err(MapperError::WrongLength { .. })
        ));
        let empty = with_core_edited(&blob, Vec::clear);
        assert!(matches!(
            victim.load_state(&empty),
            Err(MapperError::WrongLength { .. })
        ));
        let version = with_core_edited(&blob, |c| {
            c[0] = 0xEE;
            c.truncate(20);
        });
        assert!(matches!(
            victim.load_state(&version),
            Err(MapperError::UnsupportedVersion(0xEE))
        ));
        let sharp = with_core_edited(&blob, |c| c[SAVE_REVISION_OFFSET] = REVISION_TAG_SHARP);
        assert!(matches!(
            victim.load_state(&sharp),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(
            victim.save_state(),
            before,
            "a refused load changed the board"
        );

        // Control: the unedited blob reassembles byte-identically and loads.
        assert_eq!(with_core_edited(&blob, |_| {}), blob);
        victim.load_state(&blob).unwrap();
        assert_eq!(victim.save_state(), blob);
    }

    /// MMC3 PRG mode 1 (`$8000` bit 6) swaps R6 to `$C000` and the fixed
    /// `$FE` to `$8000`; the outer composition applies to whichever raw bank
    /// the MMC3 drives. With `KK` = 1 (bank bit 8) and every mask at its
    /// power-on value: R6 = `$05` composes to 0x105 at `$C000`, the fixed
    /// `$FE` to 0x13E at `$8000` (A18/A17 from the MMC3, A20/A19 forced low),
    /// and `$E000` stays the fixed `$FF`, 0x13F.
    #[test]
    fn prg_mode_1_composes_with_the_outer_page() {
        let mut m = new_m(512);
        m.cpu_write(0x5001, 0x04); // KK = 1
        m.cpu_write(0x8000, 0x40 | 0x06); // PRG mode 1, select R6
        m.cpu_write(0x8001, 0x05);
        assert_eq!(prg_marker(&mut m, 0xC000), 0x105);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x13E);
        assert_eq!(prg_marker(&mut m, 0xE000), 0x13F);
        // Back to mode 0: R6 returns to $8000 and the fixed $FE to $C000.
        m.cpu_write(0x8000, 0x06);
        assert_eq!(prg_marker(&mut m, 0x8000), 0x105);
        assert_eq!(prg_marker(&mut m, 0xC000), 0x13E);
    }

    /// MMC3 CHR mode 1 (`$8000` bit 7) puts the 1 KiB R2 at `$0000` and the
    /// 2 KiB R0 at `$1000`; the CHR-ROM outer bits (`CC` = 2, `A` = 1, `D` =
    /// 1, so bank bits 9-7 = 1,0,1) apply to both. R2 = `$05` gives 0x285;
    /// R0 = `$10` gives the pair 0x290 / 0x291.
    #[test]
    fn chr_mode_1_composes_with_the_outer_bits() {
        let mut m = Kt008::new(synth_prg(128), synth_chr(1024), Mirroring::Vertical).unwrap();
        m.cpu_write(0x5000, 0x80 | 0x20 | 0x08);
        m.cpu_write(0x8000, 0x80 | 0x02); // CHR mode 1, select R2
        m.cpu_write(0x8001, 0x05);
        m.cpu_write(0x8000, 0x80); // CHR mode 1, select R0
        m.cpu_write(0x8001, 0x10);
        assert_eq!(chr_marker(&mut m, 0x0000), 0x285);
        assert_eq!(chr_marker(&mut m, 0x1000), 0x290);
        assert_eq!(chr_marker(&mut m, 0x1400), 0x291);
    }

    /// A smaller or non-power-of-two image is reduced with the repository's
    /// `mirror_bank` rule. 256 KiB (32 banks, a power of two): the power-on
    /// fixed banks 0x3E/0x3F land at 0x1E/0x1F, the pre-rewrite mapper-224
    /// page's "boot with the `$E000` bank" note on the smoke fixture. 384 KiB
    /// (48 banks = 256 + 128 KiB, the 128 KiB tail filling the top quarter of
    /// the 512 KiB address space twice): 0x3E/0x3F fold to 0x2E/0x2F, still
    /// the image's last two banks. No outer value can index out of bounds:
    /// CCKK = 15 composes to 0xF00 + R6, which reduces into the image.
    #[test]
    fn small_and_non_power_of_two_images_are_reduced() {
        let mut small = new_m(32);
        assert_eq!(prg_marker(&mut small, 0xC000), 0x1E);
        assert_eq!(prg_marker(&mut small, 0xE000), 0x1F);

        let mut odd = new_m(48);
        assert_eq!(prg_marker(&mut odd, 0xC000), 0x2E);
        assert_eq!(prg_marker(&mut odd, 0xE000), 0x2F);
        odd.cpu_write(0x5000, 0x30); // CC = 3
        odd.cpu_write(0x5001, 0x0C); // KK = 3
        odd.cpu_write(0x8000, 0x06);
        odd.cpu_write(0x8001, 0x0F);
        // 0xF0F masked to the 64-bank address space is 0x0F, inside the image.
        assert_eq!(prg_marker(&mut odd, 0x8000), 0x0F);
        for addr in [0xA000u16, 0xC000, 0xE000] {
            assert!(prg_marker(&mut odd, addr) < 48);
        }
    }

    /// The outer registers are write-only: `$5000-$5FFF` reads as open bus,
    /// before and after a write, and the write lands only in the register.
    #[test]
    fn outer_window_reads_as_open_bus() {
        let mut m = new_m(128);
        for addr in [0x5000u16, 0x5001, 0x5007, 0x5FFF] {
            assert!(m.cpu_read_unmapped(addr), "{addr:#06x} must be open bus");
        }
        m.cpu_write(0x5001, 0x40);
        assert!(m.cpu_read_unmapped(0x5001));
        assert_eq!(m.regs[1], 0x40);
        // The ROM window is never open bus.
        assert!(!m.cpu_read_unmapped(0x8000));
    }

    /// Lockout is a register bit, so `reset()` (which zeroes the outer file,
    /// "set to $00 at power-up and/or reset") releases it, and a save state
    /// carries it: a locked board restored into a fresh one stays locked.
    #[test]
    fn lockout_is_cleared_by_reset_and_kept_by_save_state() {
        let mut m = new_m(128);
        m.cpu_write(0x5001, 0x40);
        m.cpu_write(0x5003, 0x80); // lockout
        let blob = m.save_state();

        let mut restored = new_m(128);
        restored.load_state(&blob).unwrap();
        restored.cpu_write(0x5001, 0x00); // ignored: still locked
        assert_eq!(restored.regs[1], 0x40);
        assert_eq!(restored.cpu_read(0xE000), 0x7F);

        m.reset();
        assert_eq!(m.regs, [0; 6]);
        m.cpu_write(0x5001, 0x40); // accepted: lockout released
        assert_eq!(m.regs[1], 0x40);
        assert_eq!(m.cpu_read(0xE000), 0x7F);
    }

    /// The loader judges the version before the length, like the MMC3 core:
    /// an empty blob is `WrongLength`, a short blob with a foreign version
    /// byte is `UnsupportedVersion`, and a short blob with this version is
    /// `WrongLength`.
    #[test]
    fn version_is_checked_before_length() {
        let mut m = new_m(128);
        assert!(matches!(
            m.load_state(&[]),
            Err(MapperError::WrongLength { got: 0, .. })
        ));
        assert!(matches!(
            m.load_state(&[0xEE, 0, 0]),
            Err(MapperError::UnsupportedVersion(0xEE))
        ));
        assert!(matches!(
            m.load_state(&[SAVE_STATE_VERSION, 0, 0]),
            Err(MapperError::WrongLength { got: 3, .. })
        ));
    }

    /// The 268 page documents six registers, `$xxx0`-`$xxx5`; with mask
    /// `$F007` the remaining two decodes, `$xxx6` and `$xxx7`, name nothing.
    /// Writes there (and through their A11-A3 aliases) change no state at all,
    /// including the registers they would index past.
    #[test]
    fn writes_to_xxx6_and_xxx7_are_no_ops() {
        let mut m = new_m(128);
        m.cpu_write(0x5001, 0x40);
        let before = m.save_state();
        for addr in [0x5006u16, 0x5007, 0x500E, 0x5FFF] {
            m.cpu_write(addr, 0xFF);
        }
        assert_eq!(m.save_state(), before);
        assert_eq!(m.regs, [0, 0x40, 0, 0, 0, 0]);
        assert_eq!(m.cpu_read(0xE000), 0x7F);
    }
}
