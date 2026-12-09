// SPDX-License-Identifier: GPL-3.0-or-later
//
// Behaviour source: the specification for this board is a black-box measurement recorded in Unko (MIT),
// `docs/mapper-audit.md` — six local mapper-216 images observed and validated by rendering. No Unko source was read,
// no emulator source and no HDL was consulted, and no code was copied; this module is independent Rust written from
// that prose. Recorded under docs/originality-and-provenance.md Section 3 (behavioural oracles, no code derived) and
// NOTICE, not Section 1, because no code is derived.
// Lineage (maintainer decision, 2026-12-09): Unko's audit describes Unko's own implementation of
// this board, checked by rendering in Unko, not a measurement of hardware; Unko's documentation
// states its boards were added against the RustyNES and Mesen2 references, so this
// specification's lineage may include reference-emulator source. Disclosed, not filed under
// Section 1: no code was copied. See docs/originality-and-provenance.md Section 3.
//! Bonza / Magic Jewelry II (iNES mapper 216) — a write-address bank latch.
//!
//! `NESdev` publishes no register map for this board. The behaviour modelled here
//! is a **black-box measurement** recorded in Unko's `docs/mapper-audit.md`
//! (§"Bonza / Magic Jewelry II (216)", MIT project): the 32 KiB PRG page is
//! selected by bit 0 of the **write address**, the 8 KiB CHR page by bits 1-3,
//! and the data byte is ignored; `$5000` reads return 0. That measurement was
//! validated by rendering — 6/6 local images load and 4/6 reach 600 frames,
//! including the *Magic Jewelry II* title screen.
//!
//! So the whole register is four address lines latched on a write:
//!
//! ```text
//! write address   A0 -> PRG page (32 KiB)
//!                 A3..A1 -> CHR page (8 KiB)
//! write data      ignored
//! ```
//!
//! A single write therefore sets **both** selects, because the board decodes
//! one 4-bit value off the address lines. The measured prose does not give the
//! rest of the decode, so the model makes these choices (each pinned by a
//! unit test below):
//!
//! - **Write window.** The latch responds to `$8000-$FFFF` only, the PRG-ROM
//!   window a cartridge write reaches; writes in `$4020-$7FFF` are ignored.
//! - **`$5000` window.** Reads in `$5000-$5FFF` return 0 and are *mapped*
//!   (`cpu_read_unmapped` says so), so the bus keeps the 0 instead of letting
//!   open bus through. The prose names `$5000`; the whole 4 KiB mirror is taken
//!   as the window because the prose gives no finer mask.
//! - **Power-on and RESET.** Both selects power on at page 0, and the latch is
//!   not touched by a console RESET (there is no reset hook, and the prose does
//!   not describe one).
//! - **Mirroring.** Fixed by the board (the header's bit). The latch has no
//!   spare bit and the prose documents no mirroring register, so a per-game
//!   database correction of a wrong header bit is safe here
//!   ([`Mapper::has_hardwired_mirroring`]).
//! - **CHR-RAM.** An image with no CHR-ROM gets 8 KiB of CHR-RAM, which is a
//!   single page; a CHR select above it wraps (below).
//! - **Wrap.** A select is taken modulo the image, as every banked board here
//!   does: the prose does not say what the board does with an out-of-range
//!   select, and a 32 KiB PRG image with a page-1 write (or an 8 KiB CHR-RAM
//!   with any CHR select) has no page to reach, so it wraps rather than
//!   refusing.
//!
//! See `docs/mappers.md` §Mapper coverage matrix for the family row.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::missing_const_for_fn,
    clippy::needless_pass_by_ref_mut
)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_PAGE_32K: usize = 0x8000;
const CHR_PAGE_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

/// Version byte this board writes in its mapper save-state section.
const BONZA_SECTION_VERSION: u8 = 1;

fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// Bonza / Magic Jewelry II (mapper 216).
pub struct Bonza216 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    chr_is_ram: bool,
    /// 32 KiB PRG page, from write-address bit 0.
    prg_bank: u8,
    /// 8 KiB CHR page, from write-address bits 1-3.
    chr_bank: u8,
    mirroring: Mirroring,
}

impl Bonza216 {
    /// Construct a new Bonza mapper.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] when the PRG-ROM is empty or not a
    /// multiple of 32 KiB, or the CHR-ROM is not a multiple of 8 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_PAGE_32K) {
            return Err(MapperError::Invalid(format!(
                "Bonza PRG-ROM size {} is not a non-zero multiple of 32 KiB",
                prg_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; CHR_PAGE_8K].into_boxed_slice()
        } else if chr_rom.len().is_multiple_of(CHR_PAGE_8K) {
            chr_rom
        } else {
            return Err(MapperError::Invalid(format!(
                "Bonza CHR-ROM size {} is not a multiple of 8 KiB",
                chr_rom.len()
            )));
        };
        Ok(Self {
            prg_rom,
            chr_rom: chr,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            chr_is_ram,
            prg_bank: 0,
            chr_bank: 0,
            mirroring,
        })
    }

    /// The PRG page a select currently resolves to.
    fn prg_page(&self) -> usize {
        let pages = self.prg_rom.len() / PRG_PAGE_32K;
        (self.prg_bank as usize) % pages
    }

    /// The CHR page a select currently resolves to.
    fn chr_page(&self) -> usize {
        let pages = self.chr_rom.len() / CHR_PAGE_8K;
        (self.chr_bank as usize) % pages
    }

    /// Bytes the save-state tail adds: the 8 KiB CHR-RAM when the cartridge has
    /// no CHR-ROM, else nothing.
    fn ram_block_len(&self) -> usize {
        if self.chr_is_ram {
            self.chr_rom.len()
        } else {
            0
        }
    }
}

impl Mapper for Bonza216 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, !self.chr_is_ram)
    }

    /// No IRQ, no audio, no per-cycle hook.
    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x8000..=0xFFFF => {
                let off = self.prg_page() * PRG_PAGE_32K + (addr as usize - 0x8000);
                self.prg_rom[off % self.prg_rom.len()]
            }
            // The board drives 0 in its $5000 window (measurement); everything
            // else the CPU can ask for here has nothing on the cartridge.
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, _value: u8) {
        // The data byte is not connected to the latch; only the address is.
        if addr >= 0x8000 {
            self.prg_bank = (addr & 0x0001) as u8;
            self.chr_bank = ((addr >> 1) & 0x0007) as u8;
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        // $5000-$5FFF is the board's (it answers with 0, so the bus must not
        // substitute its open-bus latch) and $8000-$FFFF is PRG-ROM. Everything
        // else floats: there is no PRG-RAM at $6000-$7FFF, and $4020-$4FFF is
        // not the board's.
        !matches!(addr, 0x5000..=0x5FFF | 0x8000..=0xFFFF)
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        if self.chr_is_ram {
            None
        } else {
            Some((self.chr_page() * CHR_PAGE_8K + (addr as usize & 0x1FFF)) as u32)
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_page() * CHR_PAGE_8K + addr as usize;
                self.chr_rom[off % self.chr_rom.len()]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring) % self.vram.len()],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_page() * CHR_PAGE_8K + addr as usize;
                self.chr_rom[off % self.chr_rom.len()]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring) % self.vram.len()],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if let 0x2000..=0x3EFF = addr {
            let off = nametable_offset(addr, self.mirroring) % self.vram.len();
            self.vram[off] = value;
        } else if (0x0000..=0x1FFF).contains(&addr) && self.chr_is_ram {
            let off = self.chr_page() * CHR_PAGE_8K + addr as usize;
            self.chr_rom[off % self.chr_rom.len()] = value;
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(3 + self.vram.len() + self.ram_block_len());
        out.push(BONZA_SECTION_VERSION);
        out.push(self.prg_bank);
        out.push(self.chr_bank);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr_rom);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let version = data.first().copied().unwrap_or(0);
        if version != BONZA_SECTION_VERSION {
            return Err(MapperError::UnsupportedVersion(version));
        }
        let ram_len = self.ram_block_len();
        let core_len = 3 + self.vram.len();
        let expected = core_len + ram_len;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        self.prg_bank = data[1];
        self.chr_bank = data[2];
        self.vram.copy_from_slice(&data[3..core_len]);
        if self.chr_is_ram {
            self.chr_rom.copy_from_slice(&data[core_len..]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KiB PRG whose 32 KiB pages start with distinct, position-dependent
    /// bytes, so a read identifies both the page and the offset.
    fn synth_prg_64k() -> Box<[u8]> {
        (0..2 * PRG_PAGE_32K)
            .map(|i| ((i / PRG_PAGE_32K) as u8) << 4 | (i & 0x0F) as u8)
            .collect::<Vec<_>>()
            .into_boxed_slice()
    }

    /// 64 KiB CHR-ROM with eight distinguishable 8 KiB pages.
    fn synth_chr_64k() -> Box<[u8]> {
        (0..8 * CHR_PAGE_8K)
            .map(|i| (((i / CHR_PAGE_8K) << 4) | (i & 0x0F)) as u8)
            .collect::<Vec<_>>()
            .into_boxed_slice()
    }

    fn bonza() -> Bonza216 {
        Bonza216::new(synth_prg_64k(), synth_chr_64k(), Mirroring::Vertical).unwrap()
    }

    #[test]
    fn power_on_selects_page_zero() {
        let mut m = bonza();
        assert_eq!(m.prg_bank, 0);
        assert_eq!(m.chr_bank, 0);
        assert_eq!(m.cpu_read(0x8000), 0x00);
        assert_eq!(m.ppu_read(0x0000), 0x00);
    }

    #[test]
    fn prg_page_comes_from_write_address_bit_0() {
        let mut m = bonza();
        m.cpu_write(0x8000, 0xFF);
        assert_eq!(m.prg_bank, 0, "A0 = 0 selects PRG page 0");
        assert_eq!(m.cpu_read(0x8000), 0x00);

        m.cpu_write(0x8001, 0x00);
        assert_eq!(m.prg_bank, 1, "A0 = 1 selects PRG page 1");
        assert_eq!(m.cpu_read(0x8000), 0x10);
        assert_eq!(m.cpu_read(0xFFFF), 0x1F);
    }

    #[test]
    fn chr_page_comes_from_write_address_bits_1_to_3() {
        let mut m = bonza();
        for page in 0u16..8 {
            // A0 = 0 keeps PRG on page 0; A3..A1 carry the CHR page.
            m.cpu_write(0x8000 | (page << 1), 0xA5);
            assert_eq!(m.chr_bank, page as u8);
            assert_eq!(
                m.ppu_read(0x0000),
                ((page << 4) & 0xFF) as u8,
                "CHR page {page}"
            );
        }
    }

    #[test]
    fn one_write_sets_both_selects_and_ignores_data() {
        let mut m = bonza();
        // $8007: A0 = 1 (PRG page 1), A3..A1 = 3 (CHR page 3). The data byte
        // alternates between two writes and must not matter.
        m.cpu_write(0x8007, 0x00);
        let prg = m.prg_bank;
        let chr = m.chr_bank;
        m.cpu_write(0x8007, 0xFF);
        assert_eq!((m.prg_bank, m.chr_bank), (prg, chr));
        assert_eq!((prg, chr), (1, 3));
    }

    #[test]
    fn writes_below_the_prg_window_do_not_select() {
        let mut m = bonza();
        // If the latch decoded the full CPU space, $5001's A0 would pick PRG
        // page 1 and its A3..A1 would pick CHR page 0.
        m.cpu_write(0x5001, 0xFF);
        m.cpu_write(0x6001, 0xFF);
        m.cpu_write(0x4001, 0xFF);
        assert_eq!((m.prg_bank, m.chr_bank), (0, 0));
    }

    #[test]
    fn the_5000_window_is_mapped_and_reads_zero() {
        let mut m = bonza();
        assert!(!m.cpu_read_unmapped(0x5000));
        assert!(!m.cpu_read_unmapped(0x5FFF));
        assert_eq!(m.cpu_read(0x5000), 0);
        assert_eq!(m.cpu_read(0x5FFF), 0);
        // The rest of the low space is not the board's.
        assert!(m.cpu_read_unmapped(0x4020));
        assert!(m.cpu_read_unmapped(0x4FFF));
        assert!(m.cpu_read_unmapped(0x6000));
        assert!(m.cpu_read_unmapped(0x7FFF));
        assert_eq!(m.cpu_read(0x6000), 0);
    }

    #[test]
    fn selects_wrap_modulo_a_small_image() {
        // 32 KiB PRG is one 32 KiB page, so a page-1 select wraps to page 0.
        let mut m = Bonza216::new(
            vec![0x42u8; PRG_PAGE_32K].into_boxed_slice(),
            vec![0x99u8; CHR_PAGE_8K].into_boxed_slice(),
            Mirroring::Vertical,
        )
        .unwrap();
        m.cpu_write(0x8001, 0xFF);
        assert_eq!(m.prg_bank, 1);
        assert_eq!(m.cpu_read(0x8000), 0x42);
        assert_eq!(m.cpu_read(0xFFFF), 0x42);
        // A single CHR page wraps every select.
        m.cpu_write(0x800E, 0xFF);
        assert_eq!(m.chr_bank, 7);
        assert_eq!(m.ppu_read(0x0000), 0x99);
    }

    #[test]
    fn chr_ram_is_writable_and_bank_selection_wraps_to_it() {
        let mut m = Bonza216::new(synth_prg_64k(), Box::new([]), Mirroring::Horizontal).unwrap();
        assert!(m.chr_is_ram);
        m.cpu_write(0x8006, 0xFF); // CHR page 3 requested, but RAM has one page
        m.ppu_write(0x0123, 0x5A);
        assert_eq!(m.ppu_read(0x0123), 0x5A);
        assert_eq!(m.chr_phys(0x0123), None);
    }

    #[test]
    fn chr_phys_reports_the_banked_rom_offset() {
        let mut m = bonza();
        m.cpu_write(0x8004, 0xFF); // CHR page 2 (A3..A1 = 2), PRG page 0
        assert_eq!(m.chr_phys(0x0010), Some(2 * 0x2000 + 0x0010));
    }

    #[test]
    fn save_state_round_trip_carries_banks_vram_and_chr_ram() {
        let mut m = Bonza216::new(synth_prg_64k(), Box::new([]), Mirroring::Vertical).unwrap();
        m.cpu_write(0x8007, 0xFF); // PRG page 1, CHR page 3
        m.ppu_write(0x0123, 0x5A);
        m.ppu_write(0x2345, 0xA5);
        let blob = m.save_state();

        let mut m2 = Bonza216::new(synth_prg_64k(), Box::new([]), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).expect("round-trip");
        assert_eq!(m2.prg_bank, 1);
        assert_eq!(m2.chr_bank, 3);
        assert_eq!(m2.cpu_read(0x8000), 0x10);
        assert_eq!(m2.ppu_read(0x0123), 0x5A);
        assert_eq!(m2.ppu_read(0x2345), 0xA5);
    }

    #[test]
    fn save_state_refuses_a_foreign_version_or_length() {
        let m = bonza();
        let blob = m.save_state();
        let mut m2 = bonza();
        let mut old = blob.clone();
        old[0] = 0;
        assert!(matches!(
            m2.load_state(&old),
            Err(MapperError::UnsupportedVersion(0))
        ));
        let err = m2
            .load_state(&blob[..blob.len() - 1])
            .expect_err("a short blob must be rejected");
        assert!(matches!(err, MapperError::WrongLength { .. }), "{err:?}");
    }

    #[test]
    fn rejects_a_prg_image_that_is_not_a_multiple_of_32_kib() {
        let prg = vec![0u8; 0x4000].into_boxed_slice();
        assert!(Bonza216::new(prg, Box::new([]), Mirroring::Vertical).is_err());
    }

    #[test]
    fn mirroring_comes_from_the_header_and_is_hardwired() {
        let m = Bonza216::new(synth_prg_64k(), synth_chr_64k(), Mirroring::Horizontal).unwrap();
        assert!(m.has_hardwired_mirroring());
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }
}
