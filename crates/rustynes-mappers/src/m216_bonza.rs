// SPDX-License-Identifier: GPL-3.0-or-later
//
// Behaviour source: the specification for this board is behavioural prose recorded in Unko (MIT),
// `docs/mapper-audit.md` — six local mapper-216 images checked by rendering in Unko (see the lineage note below:
// the prose describes Unko's implementation, not hardware). For this module the contributor read no Unko source,
// consulted no emulator source and no HDL, and copied no code; this module is independent Rust written from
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
//! comes from **prose** in Unko's `docs/mapper-audit.md` (§"Bonza / Magic
//! Jewelry II (216)", MIT, by this contribution's author): the 32 KiB PRG page
//! is selected by bit 0 of the **write address**, the 8 KiB CHR page by bits
//! 1-3, and the data byte is ignored; `$5000` reads return 0. That prose
//! describes Unko's own implementation of the board, checked by rendering in
//! Unko (6/6 local images load and 4/6 reach 600 frames, including the *Magic
//! Jewelry II* title screen); it is not a measurement of hardware, and because
//! Unko states its boards were added against the `RustyNES` and Mesen2
//! references, **its lineage may include reference-emulator source** (the
//! maintainer's 2026-12-09 decision, recorded in the header above, in
//! `docs/originality-and-provenance.md` Section 3 and in `NOTICE`). For this
//! module the contributor read no Unko source, no emulator source and no HDL,
//! and copied no code.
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
//! one 4-bit value off the address lines. The prose does not give the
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
//!   ([`Mapper::has_hardwired_mirroring`]). The header value is reported
//!   verbatim, as mapper 66 does; a four-screen header renders with the
//!   vertical arrangement (`Mirroring::physical_bank`'s fallback on 2 KiB of
//!   nametable RAM). Unlike mapper 222 this needs no normalisation: mirroring
//!   is not in the save state at all, it is rebuilt from the same header, so a
//!   save and load cannot change what `current_mirroring()` reports.
//! - **CHR-RAM.** An image with no CHR-ROM gets 8 KiB of CHR-RAM, which is a
//!   single page; a CHR select above it wraps (below).
//! - **Wrap.** A select is taken modulo the image, as every banked board here
//!   does: the prose does not say what the board does with an out-of-range
//!   select, and a 32 KiB PRG image with a page-1 write (or an 8 KiB CHR-RAM
//!   with any CHR select) has no page to reach, so it wraps rather than
//!   refusing.
//!
//! See `docs/mappers.md` §Mapper coverage matrix for the family row.

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_PAGE_32K: usize = 0x8000;
const CHR_PAGE_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;

/// Version byte this board writes in its mapper save-state section.
const BONZA_SECTION_VERSION: u8 = 1;

/// Resolve a PPU address to an offset in the board's 2 KiB of nametable RAM.
///
/// Total over the whole `u16` space, like mapper 222's helper: the quadrant is
/// A10-A11 (`(addr >> 10) & 3`), identical to `(addr - $2000) / $400` across
/// `$2000-$3EFF` but free of the underflow below `$2000`. `physical_bank`
/// returns 0 or 1 for every [`Mirroring`], so the offset is below `0x800`.
const fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = ((addr >> 10) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// Bonza / Magic Jewelry II (mapper 216).
pub struct Bonza216 {
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or the 8 KiB of CHR-RAM an image without CHR-ROM gets.
    chr: Box<[u8]>,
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
            chr,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            chr_is_ram,
            prg_bank: 0,
            chr_bank: 0,
            mirroring,
        })
    }

    /// The PRG page a select currently resolves to: always below the page
    /// count, so `page * 32 KiB + (addr - $8000)` is inside `prg_rom` and the
    /// read paths index it directly.
    fn prg_page(&self) -> usize {
        let pages = self.prg_rom.len() / PRG_PAGE_32K;
        usize::from(self.prg_bank) % pages
    }

    /// The CHR page a select currently resolves to: always below the page
    /// count, so `page * 8 KiB + addr` (`addr <= $1FFF`) is inside `chr`.
    fn chr_page(&self) -> usize {
        let pages = self.chr.len() / CHR_PAGE_8K;
        usize::from(self.chr_bank) % pages
    }

    /// Bytes the save-state tail adds: the 8 KiB CHR-RAM when the cartridge has
    /// no CHR-ROM, else nothing.
    fn ram_block_len(&self) -> usize {
        if self.chr_is_ram { self.chr.len() } else { 0 }
    }
}

impl Mapper for Bonza216 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    /// No IRQ, no audio, no per-cycle hook.
    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x8000..=0xFFFF => {
                let off = self.prg_page() * PRG_PAGE_32K + (usize::from(addr) - 0x8000);
                self.prg_rom[off]
            }
            // The board drives 0 in its $5000 window (Unko's prose); everything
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
            u32::try_from(self.chr_page() * CHR_PAGE_8K + (usize::from(addr) & 0x1FFF)).ok()
        }
    }

    /// A PPU read has no side effect on this board (no IRQ, no latch fed by
    /// pattern fetches), so it is exactly a peek.
    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_page() * CHR_PAGE_8K + usize::from(addr);
                self.chr[off]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if let 0x2000..=0x3EFF = addr {
            let off = nametable_offset(addr, self.mirroring);
            self.vram[off] = value;
        } else if (0x0000..=0x1FFF).contains(&addr) && self.chr_is_ram {
            let off = self.chr_page() * CHR_PAGE_8K + usize::from(addr);
            self.chr[off] = value;
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    /// The debugger's view of the latch: the raw selects as written (A0 and
    /// A3-A1 of the last `$8000-$FFFF` write) and the page each resolves to
    /// after wrapping modulo the image, since a small image can hold a select
    /// that names a page it does not have.
    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 216,
            name: "Bonza / Magic Jewelry II (216)".into(),
            mirroring: crate::mapper::mirroring_name(self.mirroring),
            ..Default::default()
        };
        info.prg_banks.push((
            "PRG 32K".into(),
            format!("select {:#04x} -> page {}", self.prg_bank, self.prg_page()),
        ));
        info.chr_banks.push((
            if self.chr_is_ram {
                "CHR-RAM 8K"
            } else {
                "CHR 8K"
            }
            .into(),
            format!("select {:#04x} -> page {}", self.chr_bank, self.chr_page()),
        ));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(3 + self.vram.len() + self.ram_block_len());
        out.push(BONZA_SECTION_VERSION);
        out.push(self.prg_bank);
        out.push(self.chr_bank);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        // Length first, then version, as most of the crate's boards order it
        // (and mapper 222 beside this one): a truncated blob is reported as
        // the wrong length rather than read for a version byte it may not have.
        let ram_len = self.ram_block_len();
        let core_len = 3 + self.vram.len();
        let expected = core_len + ram_len;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != BONZA_SECTION_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // The latch is four address lines, so the PRG select is one bit (A0)
        // and the CHR select three (A3-A1). A byte above either range is one
        // no write can produce: refuse the blob before assigning anything, so
        // a corrupt or foreign state never leaves the board half-loaded with a
        // select the hardware cannot hold.
        let (prg_bank, chr_bank) = (data[1], data[2]);
        if prg_bank > 1 {
            return Err(MapperError::Invalid(format!(
                "mapper 216 PRG select {prg_bank:#04x} is wider than the latch's one bit (A0)"
            )));
        }
        if chr_bank > 7 {
            return Err(MapperError::Invalid(format!(
                "mapper 216 CHR select {chr_bank:#04x} is wider than the latch's three bits (A3-A1)"
            )));
        }
        self.prg_bank = prg_bank;
        self.chr_bank = chr_bank;
        self.vram.copy_from_slice(&data[3..core_len]);
        if self.chr_is_ram {
            self.chr.copy_from_slice(&data[core_len..]);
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
            .map(|i| {
                u8::try_from((((i / PRG_PAGE_32K) << 4) | (i & 0x0F)) & 0xFF)
                    .expect("masked to a byte")
            })
            .collect::<Vec<_>>()
            .into_boxed_slice()
    }

    /// 64 KiB CHR-ROM with eight distinguishable 8 KiB pages.
    fn synth_chr_64k() -> Box<[u8]> {
        (0..8 * CHR_PAGE_8K)
            .map(|i| {
                u8::try_from((((i / CHR_PAGE_8K) << 4) | (i & 0x0F)) & 0xFF)
                    .expect("masked to a byte")
            })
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

    /// Power-on selects 0/0, but a console RESET keeps the latch: the board
    /// has no reset hook (the trait default is a no-op) and the prose says
    /// nothing about RESET, so a sub-game selected before RESET stays mapped.
    #[test]
    fn a_console_reset_keeps_the_latch() {
        let mut m = bonza();
        m.cpu_write(0x8007, 0x00); // A0 = 1 -> PRG 1, A3-A1 = 3 -> CHR 3
        assert_eq!((m.prg_bank, m.chr_bank), (1, 3));
        let before = m.save_state();
        m.reset();
        assert_eq!((m.prg_bank, m.chr_bank), (1, 3), "RESET keeps the latch");
        assert_eq!(m.save_state(), before, "and changes nothing else");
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
            assert_eq!(u16::from(m.chr_bank), page);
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

    /// The latch is four address lines: PRG is one bit (A0) and CHR three
    /// (A3-A1). A blob whose PRG byte is above 1 or whose CHR byte is above 7
    /// names a value no write can produce, so it is refused rather than
    /// loaded (the crate rule for `load_state`), and the board is left as it
    /// was.
    #[test]
    fn save_state_refuses_selects_the_latch_cannot_produce() {
        let mut m = bonza();
        m.cpu_write(0x8005, 0xFF); // PRG page 1, CHR page 2
        let good = m.save_state();
        for (index, value) in [(1usize, 2u8), (1, 0xFF), (2, 8), (2, 0xFF)] {
            let mut bad = good.clone();
            bad[index] = value;
            let mut fresh = bonza();
            assert!(
                matches!(fresh.load_state(&bad), Err(MapperError::Invalid(_))),
                "byte {index} = {value:#04x} must be refused"
            );
            assert_eq!(
                (fresh.prg_bank, fresh.chr_bank),
                (0, 0),
                "a refused blob leaves the board untouched"
            );
        }
        // The edges of the legal range load.
        let mut edge = good;
        edge[1] = 1;
        edge[2] = 7;
        let mut fresh = bonza();
        fresh
            .load_state(&edge)
            .expect("PRG 1 / CHR 7 is a legal latch");
        assert_eq!((fresh.prg_bank, fresh.chr_bank), (1, 7));
    }

    /// Save-state round trip on a CHR-ROM board: the selects and the
    /// nametable RAM travel, and no CHR bytes do (the blob is exactly the
    /// three header bytes plus 2 KiB of VRAM).
    #[test]
    fn save_state_round_trip_on_a_chr_rom_board() {
        let mut m = bonza();
        m.cpu_write(0x800B, 0x00); // PRG page 1, CHR page 5
        m.ppu_write(0x2C10, 0x3C);
        let blob = m.save_state();
        assert_eq!(blob.len(), 3 + 2 * NAMETABLE_SIZE, "no CHR-ROM in the blob");

        let mut m2 = bonza();
        m2.load_state(&blob).expect("round-trip");
        assert_eq!(m2.save_state(), blob);
        assert_eq!((m2.prg_bank, m2.chr_bank), (1, 5));
        assert_eq!(m2.cpu_read(0x8000), 0x10);
        assert_eq!(m2.ppu_read(0x0000), 0x50);
        assert_eq!(m2.ppu_read(0x2C10), 0x3C);
        assert_eq!(m2.chr_phys(0x0000), Some(5 * 0x2000));
        // A CHR-RAM-sized blob does not fit a CHR-ROM board.
        let ram_board = Bonza216::new(synth_prg_64k(), Box::new([]), Mirroring::Vertical).unwrap();
        assert!(matches!(
            m2.load_state(&ram_board.save_state()),
            Err(MapperError::WrongLength { .. })
        ));
    }

    /// The debugger panel reports the latch the way mapper 222 reports its
    /// registers: the raw select and the page it resolves to.
    #[test]
    fn debug_info_reports_the_latched_selects() {
        let mut m = bonza();
        m.cpu_write(0x800D, 0x00); // PRG page 1, CHR page 6
        let info = m.debug_info();
        assert_eq!(info.mapper_id, 216);
        assert_eq!(
            info.prg_banks,
            vec![("PRG 32K".into(), "select 0x01 -> page 1".into())]
        );
        assert_eq!(
            info.chr_banks,
            vec![("CHR 8K".into(), "select 0x06 -> page 6".into())]
        );
        // On CHR-RAM the select wraps to the single page, and the label says so.
        let mut r = Bonza216::new(synth_prg_64k(), Box::new([]), Mirroring::Vertical).unwrap();
        r.cpu_write(0x800E, 0x00);
        assert_eq!(
            r.debug_info().chr_banks,
            vec![("CHR-RAM 8K".into(), "select 0x07 -> page 0".into())]
        );
    }

    /// The trait's default `nametable_address` (this board does not
    /// override it) is total and bounded: it uses `wrapping_sub` for the
    /// quadrant and `physical_bank` for the table, so any address, in range
    /// or not, and any header mirroring, resolves below `0x800`.
    #[test]
    fn nametable_address_is_total_and_bounded() {
        for mirroring in [
            Mirroring::Vertical,
            Mirroring::Horizontal,
            Mirroring::FourScreen,
            Mirroring::MapperControlled,
        ] {
            let m = Bonza216::new(synth_prg_64k(), synth_chr_64k(), mirroring).unwrap();
            for addr in (0x0000..=0xFFFFu16).step_by(0x0101) {
                assert!(
                    m.nametable_address(addr) < 0x0800,
                    "{mirroring:?} ${addr:04X}"
                );
            }
        }
        let h = Bonza216::new(synth_prg_64k(), synth_chr_64k(), Mirroring::Horizontal).unwrap();
        assert_eq!(h.nametable_address(0x2401), 0x0001);
        assert_eq!(h.nametable_address(0x2802), 0x0402);
    }

    /// A four-screen header on a board with 2 KiB of nametable RAM: every
    /// nametable access stays in range (the four quadrants fold onto two,
    /// vertically), the header is reported verbatim, and a save and load
    /// leave the report unchanged because mirroring is not in the state.
    #[test]
    fn a_four_screen_header_stays_in_range_and_round_trips() {
        let mut m = Bonza216::new(synth_prg_64k(), synth_chr_64k(), Mirroring::FourScreen).unwrap();
        for addr in 0x2000..=0x3EFFu16 {
            m.ppu_write(addr, 0);
        }
        m.ppu_write(0x2000, 0x11);
        m.ppu_write(0x2400, 0x22);
        assert_eq!(m.ppu_read(0x2800), 0x11);
        assert_eq!(m.ppu_read(0x2C00), 0x22);
        assert_eq!(m.current_mirroring(), Mirroring::FourScreen);
        let blob = m.save_state();
        let mut r = Bonza216::new(synth_prg_64k(), synth_chr_64k(), Mirroring::FourScreen).unwrap();
        r.load_state(&blob).unwrap();
        assert_eq!(r.current_mirroring(), Mirroring::FourScreen);
        assert_eq!(r.ppu_read(0x2C00), 0x22);
    }

    /// On a CHR-ROM board the pattern space is read-only: PPU writes to
    /// `$0000-$1FFF` change neither the byte read back nor any page.
    #[test]
    fn ppu_writes_to_chr_rom_are_ignored() {
        let mut m = bonza();
        m.cpu_write(0x8006, 0x00); // CHR page 3
        let rom = m.chr.clone();
        for addr in [0x0000u16, 0x0123, 0x1000, 0x1FFF] {
            let before = m.ppu_read(addr);
            m.ppu_write(addr, !before);
            assert_eq!(m.ppu_read(addr), before, "${addr:04X}");
        }
        assert_eq!(m.chr, rom, "no CHR-ROM byte changed on any page");
    }

    #[test]
    fn rejects_an_empty_prg_image() {
        let err = Bonza216::new(Box::new([]), synth_chr_64k(), Mirroring::Vertical)
            .err()
            .expect("an empty PRG image has no page to map");
        assert!(matches!(err, MapperError::Invalid(_)), "{err:?}");
    }

    #[test]
    fn rejects_a_chr_rom_that_is_not_a_multiple_of_8_kib() {
        for len in [0x0400usize, 0x1FFF, 0x2001, 0x3000] {
            let err = Bonza216::new(
                synth_prg_64k(),
                vec![0u8; len].into_boxed_slice(),
                Mirroring::Vertical,
            )
            .err()
            .expect("CHR off the 8 KiB grid is refused");
            assert!(matches!(err, MapperError::Invalid(_)), "{len:#x}: {err:?}");
        }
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
