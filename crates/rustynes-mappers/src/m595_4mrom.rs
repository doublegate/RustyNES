// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 595: the NES-4MROM-512 board (v3.7.4).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_595` (local mirror
//! refreshed 2026-12-10); no reference-emulator source was read. The page:
//!
//! ```text
//!   CPU $6000-$7FFF: 8 KiB of unbanked PRG-RAM
//!   CPU $8000-$BFFF: 16 KiB switchable window into 512 KiB of PRG-ROM
//!   CPU $C000-$FFFF: 16 KiB fixed window into the last 16 KiB of PRG-ROM
//!   PPU $0000-$3FFF: 16 KiB of unbanked RAM (CHR-RAM and four nametables)
//!
//!   Flash ROM Write ($8000-$BFFF, write)
//!     "identical to that of UNROM-512, the chip is likewise an SST39SF040
//!      with 4 KiB sectors. Writing anything here has no effect on the shift
//!      register."
//!
//!   PRG-ROM Bank ($C000-$FFFF, write), D~[.... ...B], (address AND $C000) = $C000
//!     "writing to this register shifts the written bit 0 into the highest
//!      bit of a five-bit shift register. Unlike MMC1, there is no reset bit,
//!      and the register is continuously updated on each write, so that
//!      after five writes, the register is guaranteed to hold a valid
//!      five-bit number"
//!     [PPPPP] = PRG A18..A14 for CPU $8000-$BFFF
//! ```
//!
//! So a write to `$C000-$FFFF` computes `shift = (shift >> 1) | (D0 << 4)`,
//! and the bank at `$8000` is `shift` itself: after five writes `b0..b4`, in
//! that order, the register holds `b4 b3 b2 b1 b0` with the first write in
//! bit 0. Every intermediate value is a live bank, as the page warns ("code
//! performing the writes must execute either only from the fixed bank, or
//! must be replicated in every possible switchable bank").
//!
//! **The flash is UNROM 512's** (`homebrew_boards.rs`, mapper 30, and the chip
//! model in `sst39sf040.rs`): a `$8000-$BFFF` write reaches the SST39SF040 at
//! `bank * 16 KiB + (addr & $3FFF)`, so the command addresses `5555h` and
//! `2AAAh` are `$9555` with bank 1 and `$AAAA` with bank 0 switched in, and
//! the flashed image is the cartridge's non-volatile save, carried in save
//! states as a sector diff against the loaded image (the same tail mapper 30
//! writes, sized by the shared `flash_state_len`). Unlike mapper 30 the page
//! gives the board no unflashable wiring and no bus conflicts: every
//! `$8000-$BFFF` write goes to the chip, every `$C000-$FFFF` write to the
//! shift register.
//!
//! **Four-screen.** The 16 KiB of PPU RAM is CHR-RAM at `$0000-$1FFF` and the
//! four nametables at `$2000-$2FFF`, with `$3000-$3EFF` as the RAM behind them
//! (PPU address bits A13-A0 index it directly), so the board reports
//! `Mirroring::FourScreen` and answers the nametable hooks itself, as mapper
//! 30's four-screen board does.
//!
//! Choices the page does not make, each pinned by a test:
//!
//! - **Power-on bank 0** in the shift register (the page gives none); a
//!   console reset keeps it (the trait default), since the page says the
//!   register has no reset of any kind.
//! - **The PRG-RAM is volatile.** The page calls it "unbanked PRG-RAM" with no
//!   battery; the battery save is the flash, as on mapper 30. The RAM is still
//!   `sram()` (the `$6000` window that libretro, `RetroAchievements` and open
//!   bus use) and is carried in save states.
//! - **Image size.** The chip is 512 KiB; a PRG image is accepted when it is a
//!   multiple of 16 KiB from 32 KiB to that, and a smaller one wraps the bank
//!   number modulo its bank count. A 16 KiB image is refused: the flash
//!   command address `5555h` is in the second bank, so one bank could never
//!   be flashed. CHR-ROM is refused: the board has only RAM on the PPU bus.
//!
//! `BestEffort` (ADR 0011): page-only, no dump staged.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::homebrew_boards::flash_state_len;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use crate::sst39sf040::{Sst39sf040, decode_sector_diff, encode_sector_diff};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
/// The SST39SF040's capacity.
const FLASH_LEN: usize = 512 * 1024;
const PRG_RAM_LEN: usize = 0x2000;
/// CHR-RAM (8 KiB) plus the four-screen nametable RAM (8 KiB).
const PPU_RAM_LEN: usize = 0x4000;
const SAVE_STATE_VERSION: u8 = 1;
/// version + shift register + PRG-RAM + PPU RAM + flash command state.
const FIXED_STATE_LEN: usize = 1 + 1 + PRG_RAM_LEN + PPU_RAM_LEN + 2;

/// Mapper 595 (NES-4MROM-512).
pub struct Nes4mrom512 {
    /// The SST39SF040's contents: the PRG, and the battery save.
    flash: Box<[u8]>,
    /// The PRG as loaded, for `clear_save_data` and the save state's diff.
    original: Box<[u8]>,
    chip: Sst39sf040,
    prg_ram: Box<[u8]>,
    /// PPU `$0000-$3FFF`: CHR-RAM, then the four nametables.
    ppu_ram: Box<[u8]>,
    /// The five-bit shift register: the 16 KiB bank at `$8000`.
    shift: u8,
    /// Whether the flash changed since `clear_save_data_dirty`.
    dirty: bool,
}

impl Nes4mrom512 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when the PRG is not a multiple of 16 KiB
    /// from 32 KiB (the flash command `5555h` lies in the second bank) to the
    /// 512 KiB chip, or when the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8]) -> Result<Self, MapperError> {
        // At least two banks: the flash command `5555h` lies in the second
        // 16 KiB (`$9555` with bank 1), so a one-bank image could never
        // receive a command (review of #709).
        if prg_rom.len() < 2 * PRG_BANK_16K
            || !prg_rom.len().is_multiple_of(PRG_BANK_16K)
            || prg_rom.len() > FLASH_LEN
        {
            return Err(MapperError::Invalid(format!(
                "mapper 595 PRG-ROM size {} is not a multiple of 16 KiB from 32 KiB to 512 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 595 has 16 KiB of PPU RAM and no CHR-ROM; this image carries {} bytes of it",
                chr_rom.len()
            )));
        }
        Ok(Self {
            original: prg_rom.clone(),
            flash: prg_rom,
            chip: Sst39sf040::new(),
            prg_ram: vec![0u8; PRG_RAM_LEN].into_boxed_slice(),
            ppu_ram: vec![0u8; PPU_RAM_LEN].into_boxed_slice(),
            shift: 0,
            dirty: false,
        })
    }

    fn bank_count(&self) -> usize {
        self.flash.len() / PRG_BANK_16K
    }

    /// The chip address a CPU access at `addr` in `$8000-$FFFF` reaches.
    fn chip_addr(&self, addr: u16) -> usize {
        let bank = if addr < 0xC000 {
            usize::from(self.shift) % self.bank_count()
        } else {
            self.bank_count() - 1
        };
        bank * PRG_BANK_16K + (addr as usize & (PRG_BANK_16K - 1))
    }

    /// PPU RAM offset: A13-A0 index the 16 KiB directly.
    const fn ppu_offset(addr: u16) -> usize {
        (addr & 0x3FFF) as usize
    }
}

impl Mapper for Nes4mrom512 {
    /// The flash is the save, so it is not offered as an editable ROM.
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.flash, false)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.ppu_ram, false)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn sram(&self) -> &[u8] {
        &self.prg_ram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram
    }

    /// The flash image is the non-volatile save (as on mapper 30).
    fn save_data(&self) -> &[u8] {
        &self.flash
    }

    fn save_data_mut(&mut self) -> &mut [u8] {
        // Every path that can change the save marks it dirty (the contract
        // `is_save_data_dirty` documents).
        self.dirty = true;
        &mut self.flash
    }

    fn clear_save_data(&mut self) {
        self.dirty = true;
        self.flash.copy_from_slice(&self.original);
    }

    fn is_save_data_dirty(&self) -> Option<bool> {
        Some(self.dirty)
    }

    fn clear_save_data_dirty(&mut self) {
        self.dirty = false;
    }

    /// `$4020-$5FFF` is not decoded; the RAM drives `$6000-$7FFF`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        matches!(addr, 0x4020..=0x5FFF)
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.prg_ram[addr as usize & (PRG_RAM_LEN - 1)],
            0x8000..=0xFFFF => {
                let a = self.chip_addr(addr);
                self.chip.id_read(a).unwrap_or(self.flash[a])
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x7FFF => self.prg_ram[addr as usize & (PRG_RAM_LEN - 1)] = value,
            // The flash window; "no effect on the shift register".
            0x8000..=0xBFFF => {
                let a = self.chip_addr(addr);
                if self.chip.write(&mut self.flash, a, value) {
                    self.dirty = true;
                }
            }
            // D0 shifts in at bit 4; no reset bit, no write count.
            0xC000..=0xFFFF => self.shift = (self.shift >> 1) | ((value & 0x01) << 4),
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        if addr & 0x3FFF < 0x3F00 {
            self.ppu_ram[Self::ppu_offset(addr)]
        } else {
            0
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        if addr & 0x3FFF < 0x3F00 {
            self.ppu_ram[Self::ppu_offset(addr)] = value;
        }
    }

    fn nametable_unfolded(&self) -> bool {
        true
    }

    fn serves_nametables(&self) -> bool {
        true
    }

    fn nametable_fetch(&mut self, addr: u16) -> Option<u8> {
        Some(self.ppu_ram[Self::ppu_offset(addr)])
    }

    fn nametable_write(&mut self, addr: u16, value: u8) -> bool {
        self.ppu_ram[Self::ppu_offset(addr)] = value;
        true
    }

    fn current_mirroring(&self) -> Mirroring {
        Mirroring::FourScreen
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 595,
            name: "NES-4MROM-512 (595)".into(),
            mirroring: crate::mapper::mirroring_name(Mirroring::FourScreen),
            ..Default::default()
        };
        info.prg_banks
            .push(("PRG16K@8000".into(), format!("{:#04x}", self.shift)));
        info.prg_banks.push((
            "PRG16K@C000".into(),
            format!("{:#04x}", self.bank_count() - 1),
        ));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FIXED_STATE_LEN);
        out.push(SAVE_STATE_VERSION);
        out.push(self.shift);
        out.extend_from_slice(&self.prg_ram);
        out.extend_from_slice(&self.ppu_ram);
        out.extend_from_slice(&self.chip.to_bytes());
        encode_sector_diff(&self.flash, &self.original, &mut out);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        // Marks the save dirty whatever happens; see `save_data_mut`.
        self.dirty = true;
        if data.len() < FIXED_STATE_LEN {
            return Err(MapperError::WrongLength {
                expected: FIXED_STATE_LEN,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // Validate everything before assigning anything, so a refused state
        // leaves the board, and above all its flash, as it was.
        if data[1] > 0x1F {
            return Err(MapperError::Invalid(format!(
                "mapper 595 shift register {:#04x} is wider than five bits",
                data[1]
            )));
        }
        let (s0, s1) = (data[FIXED_STATE_LEN - 2], data[FIXED_STATE_LEN - 1]);
        let chip = Sst39sf040::from_bytes([s0, s1]).ok_or_else(|| {
            MapperError::Invalid(format!(
                "mapper 595 flash state {s0:#04x} {s1:#04x} is not one the chip produces"
            ))
        })?;
        let expected = flash_state_len(595, FIXED_STATE_LEN, self.flash.len(), data)?;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        decode_sector_diff(&mut self.flash, &self.original, &data[FIXED_STATE_LEN..])
            .ok_or_else(|| MapperError::Invalid("mapper 595 flash diff".into()))?;
        self.chip = chip;
        self.shift = data[1];
        let mut c = 2;
        self.prg_ram.copy_from_slice(&data[c..c + PRG_RAM_LEN]);
        c += PRG_RAM_LEN;
        self.ppu_ram.copy_from_slice(&data[c..c + PPU_RAM_LEN]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A full 512 KiB image whose every 16 KiB bank opens with its index.
    fn board() -> Nes4mrom512 {
        let mut prg = vec![0xFFu8; FLASH_LEN];
        for b in 0..32 {
            prg[b * PRG_BANK_16K] = b as u8;
        }
        Nes4mrom512::new(prg.into_boxed_slice(), &[]).unwrap()
    }

    /// Five `$C000` writes, first bit first: the bit written first ends in
    /// bit 0.
    fn select(m: &mut Nes4mrom512, bank: u8) {
        for i in 0..5 {
            m.cpu_write(0xC000, (bank >> i) & 1);
        }
    }

    /// "shifts the written bit 0 into the highest bit of a five-bit shift
    /// register ... [PPPPP] PRG A18..A14 for CPU $8000-$BFFF"; $C000 is the
    /// last 16 KiB.
    #[test]
    fn m595_shift_register_takes_d0_into_bit4() {
        let mut m = board();
        assert_eq!(m.cpu_read(0x8000), 0, "power-on bank 0");
        assert_eq!(m.cpu_read(0xC000), 31, "fixed last bank");
        m.cpu_write(0xC000, 0x01);
        assert_eq!(m.cpu_read(0x8000), 0x10, "one write: D0 lands in bit 4");
        m.cpu_write(0xFFFF, 0xFE); // D0 = 0; the other data bits are ignored
        assert_eq!(m.cpu_read(0x8000), 0x08);
        for bank in [0u8, 1, 5, 0x15, 31] {
            select(&mut m, bank);
            assert_eq!(m.cpu_read(0x8000), bank, "bank {bank}");
            assert_eq!(m.cpu_read(0xBFFF), 0xFF);
            assert_eq!(m.cpu_read(0xC000), 31);
        }
    }

    /// "There is no reset bit ... after five writes, the register is
    /// guaranteed to hold a valid five-bit number even if a previous write
    /// sequence was interrupted": five writes select a bank whatever came
    /// before, including a write with D7 set (MMC1's reset bit).
    #[test]
    fn m595_no_reset_bit_and_five_writes_always_settle() {
        let mut m = board();
        m.cpu_write(0xC000, 0x81); // D7 set: no reset here, D0 = 1 shifts in
        assert_eq!(m.cpu_read(0x8000), 0x10);
        m.cpu_write(0xC000, 0x01);
        m.cpu_write(0xC000, 0x00); // an interrupted sequence
        select(&mut m, 9);
        assert_eq!(m.cpu_read(0x8000), 9);
    }

    /// "Writing anything here has no effect on the shift register", and a
    /// `$8000-$BFFF` write outside a command changes no flash byte.
    #[test]
    fn m595_flash_window_writes_do_not_shift() {
        let mut m = board();
        select(&mut m, 3);
        for addr in [0x8000u16, 0x9555, 0xAAAA, 0xBFFF] {
            m.cpu_write(addr, 0x01);
        }
        assert_eq!(m.cpu_read(0x8000), 3);
        assert_eq!(m.is_save_data_dirty(), Some(false));
    }

    /// The UNROM 512 sequence: `$9555` with bank 1, `$AAAA` with bank 0, then
    /// the target; a program ANDs the byte into the cell, the flash is the
    /// save, and software ID mode reads `BFh`/`B7h`.
    #[test]
    fn m595_flash_program_erase_and_id_follow_unrom_512() {
        let mut m = board();
        let unlock = |m: &mut Nes4mrom512, third: u8| {
            select(m, 1);
            m.cpu_write(0x9555, 0xAA);
            select(m, 0);
            m.cpu_write(0xAAAA, 0x55);
            select(m, 1);
            m.cpu_write(0x9555, third);
        };
        unlock(&mut m, 0xA0);
        select(&mut m, 7);
        m.cpu_write(0x8123, 0x5A);
        assert_eq!(m.cpu_read(0x8123), 0x5A);
        assert_eq!(m.save_data()[7 * PRG_BANK_16K + 0x123], 0x5A);
        assert_eq!(m.is_save_data_dirty(), Some(true));
        m.clear_save_data_dirty();

        // Sector erase of bank 7's first 4 KiB.
        unlock(&mut m, 0x80);
        select(&mut m, 1);
        m.cpu_write(0x9555, 0xAA);
        select(&mut m, 0);
        m.cpu_write(0xAAAA, 0x55);
        select(&mut m, 7);
        m.cpu_write(0x8000, 0x30);
        assert_eq!(m.cpu_read(0x8000), 0xFF);
        assert_eq!(m.cpu_read(0x8123), 0xFF);
        assert_eq!(m.is_save_data_dirty(), Some(true));

        unlock(&mut m, 0x90);
        select(&mut m, 0);
        assert_eq!(m.cpu_read(0x8000), 0xBF);
        assert_eq!(m.cpu_read(0x8001), 0xB7);
        m.cpu_write(0x8000, 0xF0);
        assert_eq!(m.cpu_read(0x8000), 0);
    }

    /// 8 KiB of PRG-RAM at `$6000`, and 16 KiB of PPU RAM: CHR at
    /// `$0000-$1FFF` and four independent nametables.
    #[test]
    fn m595_prg_ram_chr_ram_and_four_screen() {
        let mut m = board();
        m.cpu_write(0x6000, 0x11);
        m.cpu_write(0x7FFF, 0x22);
        assert_eq!((m.cpu_read(0x6000), m.cpu_read(0x7FFF)), (0x11, 0x22));
        assert!(!m.cpu_read_unmapped(0x6000));
        assert!(m.cpu_read_unmapped(0x5000));

        m.ppu_write(0x0000, 0x33);
        m.ppu_write(0x1FFF, 0x44);
        assert_eq!((m.ppu_read(0x0000), m.ppu_read(0x1FFF)), (0x33, 0x44));
        assert_eq!(m.current_mirroring(), Mirroring::FourScreen);
        assert!(m.nametable_unfolded());
        for (i, nt) in [0x2000u16, 0x2400, 0x2800, 0x2C00].into_iter().enumerate() {
            assert!(m.nametable_write(nt + 5, i as u8 + 1));
        }
        for (i, nt) in [0x2000u16, 0x2400, 0x2800, 0x2C00].into_iter().enumerate() {
            assert_eq!(m.nametable_fetch(nt + 5), Some(i as u8 + 1));
            assert_eq!(m.ppu_read(nt + 5), i as u8 + 1);
        }
        // The nametable RAM is not the CHR-RAM.
        assert_eq!(m.ppu_read(0x0005), 0);
    }

    #[test]
    fn m595_small_image_wraps_and_bad_images_are_refused() {
        let mut prg = vec![0u8; 4 * PRG_BANK_16K];
        for b in 0..4 {
            prg[b * PRG_BANK_16K] = b as u8;
        }
        let mut m = Nes4mrom512::new(prg.into_boxed_slice(), &[]).unwrap();
        select(&mut m, 30); // 30 % 4 = 2
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 3);
        assert!(Nes4mrom512::new(vec![0u8; 0x2000].into_boxed_slice(), &[]).is_err());
        // One 16 KiB bank cannot hold the `5555h` command address.
        assert!(Nes4mrom512::new(vec![0u8; PRG_BANK_16K].into_boxed_slice(), &[]).is_err());
        assert!(Nes4mrom512::new(vec![0u8; 2 * FLASH_LEN].into_boxed_slice(), &[]).is_err());
        assert!(
            Nes4mrom512::new(
                vec![0u8; 2 * PRG_BANK_16K].into_boxed_slice(),
                &[0u8; 0x2000]
            )
            .is_err()
        );
    }

    #[test]
    fn m595_state_round_trips_with_flash_and_refuses_atomically() {
        let mut m = board();
        // Program one byte.
        select(&mut m, 1);
        m.cpu_write(0x9555, 0xAA);
        select(&mut m, 0);
        m.cpu_write(0xAAAA, 0x55);
        select(&mut m, 1);
        m.cpu_write(0x9555, 0xA0);
        select(&mut m, 12);
        m.cpu_write(0x8010, 0x0F);
        m.cpu_write(0x6001, 0x66);
        m.ppu_write(0x2C01, 0x77);
        let blob = m.save_state();

        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 12);
        assert_eq!(m2.cpu_read(0x8010), 0x0F);
        assert_eq!(m2.cpu_read(0x6001), 0x66);
        assert_eq!(m2.ppu_read(0x2C01), 0x77);

        let mut bad = blob.clone();
        bad[1] = 0x20;
        let mut m3 = board();
        assert!(m3.load_state(&bad).is_err());
        assert_eq!(m3.cpu_read(0x8000), 0);
        assert_eq!(
            m3.save_data()[12 * PRG_BANK_16K + 0x10],
            0xFF,
            "flash untouched"
        );
        assert!(m3.load_state(&blob[..FIXED_STATE_LEN - 1]).is_err());
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err());
    }
}
