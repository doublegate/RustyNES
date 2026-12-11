// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 183: the VRC4-clone board of *Shui Guan Pipe* (v3.7.4).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_183` (local mirror
//! refreshed 2026-12-10); no reference-emulator source was read. The page:
//!
//! > INES Mapper 183 was supposedly assigned to represent the pirate variant
//! > of Gimmick! known as Shui Guan Pipe. It uses a VRC4 clone in the VRC4e
//! > configuration (VRC4 A0=CPU A2, VRC4 A1=CPU A3), but additional circuits
//! > on the board adds an ability for mapping 8 KiB PRG-ROM bank at
//! > `$6000-$7FFF`.
//!
//! and gives the extra register as
//!
//! ```text
//!   PRG Select $6000-$7FFF (Write)
//!   A~[011. .... .... PPPP]
//!                     ++++- Set 8 KiB PRG-ROM bank at $6000-$7FFF
//!                           (only banks 0-15 can be swapped)
//! ```
//!
//! "Note that address bits are used for specifying bank number, not data bus
//! (writing to `$6002` would mean bank 2, `$6004` = bank 4 `$600A` = bank 10,
//! so on)." Its errata adds that early implementations decoded a `$A000`
//! register switching `$C000-$DFFF` under mask `$F80C`, "but this was not the
//! case for actual cartridge"; this model has no such register.
//!
//! So the board is the project's own [`Vrc4`] (`m021_vrc4.rs`), built with
//! mapper id 183 so its register decode uses exactly CPU A2 for the chip's A0
//! and CPU A3 for its A1 (`vrc_a_bits`), plus a 4-bit latch loaded from the
//! address of any write to `$6000-$7FFF` and an 8 KiB PRG-ROM window there.
//! The VRC4 supplies the `$8000-$FFFF` PRG banking, the 1 KiB CHR banks, the
//! mirroring register and the IRQ counter unchanged.
//!
//! **The `$9000` group is decoded by chip register** (`VRC2_and_VRC4`,
//! "Registers"): chip `$9000` (CPU `$9000`) is the nametable arrangement and
//! chip `$9002` (CPU `$9008`) the PRG swap mode; chip `$9001` (CPU `$9004`)
//! and `$9003` (CPU `$900C`) change neither on this board. The shared
//! `Vrc4::cpu_write` picks swap versus mirroring by the chip's A0, a
//! pre-existing defect it shares with mappers 21/23/25 whose fix would move
//! their goldens, so this wrapper translates the two live registers (review
//! of #709); see `cpu_write`.
//!
//! Choices the page does not make, each pinned by a test below:
//!
//! - **No PRG-RAM.** The `$6000-$7FFF` window is PRG-ROM, so the board
//!   reports no save RAM (`sram()` is empty) and a write there changes only
//!   the latch. The wrapped VRC4 still carries its own 8 KiB RAM in its save
//!   state, unreachable here.
//! - **Power-on bank 0** in the window (the page gives no power-on value).
//! - **Console reset keeps the latch** (the trait default; the page says
//!   nothing about reset).
//! - The latch is four bits; a ROM with fewer than 16 banks of 8 KiB wraps
//!   the number modulo its bank count, as every other window in this crate
//!   does, so an out-of-range number never indexes out of bounds.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on the one local dump
//! (*Shui Guan Pipe (Unl) [!]*, recorded in `docs/mappers.md`), with no
//! accuracy gate behind it.

use crate::cartridge::Mirroring;
use crate::m021_vrc4::Vrc4;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const SAVE_STATE_VERSION: u8 = 1;

/// Mapper 183 (*Shui Guan Pipe*): a `VRC4e`-wired VRC4 clone plus an 8 KiB
/// PRG-ROM window at `$6000-$7FFF` banked by the write address.
pub struct ShuiGuanPipe183 {
    inner: Vrc4,
    /// The `$6000-$7FFF` 8 KiB PRG-ROM bank, `A3-A0` of the last write there.
    prg_6000: u8,
}

impl ShuiGuanPipe183 {
    /// Construct the board around a VRC4 wired as mapper 183 (`VRC4e`).
    ///
    /// # Errors
    ///
    /// As [`Vrc4::new`]: PRG a non-zero multiple of 8 KiB, CHR-ROM a multiple
    /// of 1 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        Ok(Self {
            inner: Vrc4::new(prg_rom, chr_rom, 183, 0, mirroring)?,
            prg_6000: 0,
        })
    }

    /// The byte the `$6000-$7FFF` window shows at `addr`.
    fn read_window(&self, addr: u16) -> u8 {
        let prg = self.inner.prg_rom();
        // `Vrc4::new` refuses an empty PRG, so `count >= 1` and `len() > 0`.
        let count = prg.len() / PRG_BANK_8K;
        let bank = usize::from(self.prg_6000) % count.max(1);
        prg[(bank * PRG_BANK_8K + (addr as usize & (PRG_BANK_8K - 1))) % prg.len()]
    }
}

impl Mapper for ShuiGuanPipe183 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_prg_rom_mut()
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_chr_rom_mut()
    }

    fn caps(&self) -> MapperCaps {
        self.inner.caps()
    }

    // No `sram()` override: the board has no RAM at `$6000` (the window is
    // PRG-ROM), so the trait's empty default is the truth and no battery save
    // is offered.

    /// `$6000-$7FFF` is driven (PRG-ROM); `$4020-$5FFF` is not decoded.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        matches!(addr, 0x4020..=0x5FFF)
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.read_window(addr),
            _ => self.inner.cpu_read(addr),
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            // `A~[011. .... .... PPPP]`: the bank is the ADDRESS's low four
            // bits; the data bus is ignored. The write does not reach the
            // VRC4, whose own `$6000` RAM is not on this board.
            0x6000..=0x7FFF => self.prg_6000 = (addr & 0x0F) as u8,
            // The `$9000` group by CHIP register (chip A0 = CPU A2, chip A1 =
            // CPU A3; `VRC2_and_VRC4`, "Registers"): chip `$9000` is the
            // nametable arrangement, chip `$9002` (A1) the PRG swap mode
            // ("VRC4 only has this register at $9000 only. $9002 is used to
            // select PRG swap mode instead"), chip `$9003` the external
            // select (nothing on this board) and chip `$9001` nothing on a
            // VRC4. The shared `Vrc4::cpu_write` picks swap versus mirroring
            // by the chip's A0 instead (a pre-existing defect it shares with
            // mappers 21/23/25, whose fix moves their goldens and is
            // recorded for a later ticket), so this board translates its two
            // live registers onto the addresses that arm decodes as intended:
            // `$9000` stays `$9000`, and chip `$9002` (CPU `$9008`) goes in
            // as CPU `$9004` (A2 set = the arm's swap path).
            0x9000..=0x9FFF => match (addr >> 2) & 0x03 {
                0 => self.inner.cpu_write(0x9000, value),
                2 => self.inner.cpu_write(0x9004, value),
                _ => {}
            },
            _ => self.inner.cpu_write(addr, value),
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.inner.ppu_read(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        self.inner.ppu_peek(addr)
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        self.inner.ppu_write(addr, value);
    }

    fn notify_cpu_cycle(&mut self) {
        self.inner.notify_cpu_cycle();
    }

    fn irq_pending(&self) -> bool {
        self.inner.irq_pending()
    }

    fn irq_acknowledge(&mut self) {
        self.inner.irq_acknowledge();
    }

    fn current_mirroring(&self) -> Mirroring {
        self.inner.current_mirroring()
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = self.inner.debug_info();
        info.mapper_id = 183;
        info.name = "VRC4e clone + $6000 PRG window (183)".into();
        info.prg_banks
            .push(("PRG_6000".into(), format!("{:#04x}", self.prg_6000)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let inner = self.inner.save_state();
        let mut out = Vec::with_capacity(2 + inner.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_6000);
        out.extend_from_slice(&inner);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        if data.len() < 2 {
            return Err(MapperError::WrongLength {
                expected: 2,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        if data[1] > 0x0F {
            return Err(MapperError::Invalid(format!(
                "mapper 183 $6000 bank {:#04x} is wider than the 4-bit latch",
                data[1]
            )));
        }
        // The inner blob validates its whole length before writing anything,
        // so a refused state leaves the board as it was.
        self.inner.load_state(&data[2..])?;
        self.prg_6000 = data[1];
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;
    use alloc::vec;

    /// A mapper 183 image through `crate::parse`: 256 KiB PRG whose every
    /// 8 KiB bank opens with its index (and carries it at `$1FFF` too), and
    /// 32 KiB CHR whose every 1 KiB page opens with its index.
    fn image() -> Vec<u8> {
        let mut v = vec![0u8; 16];
        v[0..4].copy_from_slice(b"NES\x1A");
        v[4] = 16; // 16 x 16 KiB PRG
        v[5] = 4; // 4 x 8 KiB CHR
        v[6] = 0x70; // 183 = 0xB7: low nibble 7, horizontal
        v[7] = 0xB0;
        for b in 0..32u8 {
            let mut bank = vec![0u8; PRG_BANK_8K];
            bank[0] = b;
            bank[PRG_BANK_8K - 1] = b;
            v.extend_from_slice(&bank);
        }
        for p in 0..32u8 {
            let mut page = vec![0u8; 0x400];
            page[0] = p;
            v.extend_from_slice(&page);
        }
        v
    }

    fn board() -> Box<dyn Mapper> {
        parse(&image())
            .unwrap_or_else(|e| panic!("mapper 183 must parse: {e:?}"))
            .1
    }

    /// `INES_Mapper_183`: "writing to `$6002` would mean bank 2, `$6004` =
    /// bank 4 `$600A` = bank 10"; the data bus is ignored, and only A3-A0
    /// count, so every write in `$6000-$7FFF` loads the latch.
    #[test]
    fn m183_6000_window_is_banked_by_the_write_address() {
        let mut m = board();
        assert_eq!(m.cpu_read(0x6000), 0, "power-on bank 0");
        for (addr, bank) in [(0x6002u16, 2u8), (0x6004, 4), (0x600A, 10), (0x7FFF, 15)] {
            m.cpu_write(addr, 0xFF ^ bank);
            assert_eq!(m.cpu_read(0x6000), bank, "write to {addr:#06x}");
            assert_eq!(m.cpu_read(0x7FFF), bank, "window end after {addr:#06x}");
        }
        // Address bits above A3 do not select a bank: $6F13 is bank 3.
        m.cpu_write(0x6F13, 0x00);
        assert_eq!(m.cpu_read(0x6000), 3);
        // Only banks 0-15: bank 16 is not reachable from the window.
        for b in 0..16u8 {
            m.cpu_write(0x6000 | u16::from(b), 0);
            assert_eq!(m.cpu_read(0x6000), b);
        }
    }

    /// The window is PRG-ROM: a write there changes the latch, not the bytes,
    /// and no save RAM is reported, so `$6000-$7FFF` is driven (not open bus).
    #[test]
    fn m183_window_is_rom_not_ram() {
        let mut m = board();
        m.cpu_write(0x6005, 0x00);
        assert_eq!(m.cpu_read(0x6000), 5);
        m.cpu_write(0x6005, 0xAA);
        assert_eq!(m.cpu_read(0x6000), 5, "a write does not store data");
        assert_eq!(m.sram().len(), 0, "no RAM on the board");
        assert!(!m.cpu_read_unmapped(0x6000));
        assert!(!m.cpu_read_unmapped(0x7FFF));
        assert!(m.cpu_read_unmapped(0x5000));
    }

    /// "VRC4 A0=CPU A2, VRC4 A1=CPU A3": the `$B000` CHR register pair sits at
    /// `$B000`/`$B004` (low/high nibble of slot 0) and `$B008`/`$B00C` (slot
    /// 1). The `VRC4f` lines A0/A1 are NOT decoded on this board, so `$B001`
    /// writes slot 0's low nibble, not its high one.
    #[test]
    fn m183_vrc4e_decode_uses_a2_and_a3_only() {
        let mut m = board();
        m.cpu_write(0xB000, 0x05); // slot 0 low nibble
        m.cpu_write(0xB004, 0x01); // slot 0 high nibble -> 0x15 = 21
        assert_eq!(m.ppu_read(0x0000), 21);
        m.cpu_write(0xB008, 0x07); // slot 1 low nibble
        m.cpu_write(0xB00C, 0x00);
        assert_eq!(m.ppu_read(0x0400), 7);
        // $B001 has A0 set but A2 clear: slot 0's LOW nibble.
        m.cpu_write(0xB001, 0x03);
        assert_eq!(m.ppu_read(0x0000), 0x13);
        // $B002 has A1 set but A3 clear: still slot 0.
        m.cpu_write(0xB002, 0x02);
        assert_eq!(m.ppu_read(0x0000), 0x12);
    }

    /// The VRC4 core still banks `$8000-$FFFF`: `$8000` selects the 8 KiB bank
    /// at `$8000`, `$A000` the one at `$A000`, and the last bank is fixed.
    #[test]
    fn m183_vrc4_prg_banking_is_unchanged() {
        let mut m = board();
        m.cpu_write(0x8000, 9);
        m.cpu_write(0xA000, 17);
        assert_eq!(m.cpu_read(0x8000), 9);
        assert_eq!(m.cpu_read(0xA000), 17);
        assert_eq!(m.cpu_read(0xFFFF), 31);
        // The window and the VRC4 banks are independent.
        m.cpu_write(0x6003, 0);
        assert_eq!(m.cpu_read(0x6000), 3);
        assert_eq!(m.cpu_read(0x8000), 9);
        assert_eq!(m.debug_info().mapper_id, 183);
    }

    /// Review of #709: chip `$9000` (CPU `$9000`) is the mirroring register
    /// and chip `$9002` (CPU `$9008`, chip A1 = CPU A3) the PRG swap mode;
    /// CPU `$9004` (chip `$9001`) and `$900C` (chip `$9003`) change neither.
    #[test]
    fn m183_9000_group_decodes_by_chip_register() {
        let mut m = board();
        m.cpu_write(0x8000, 9);
        assert_eq!(m.cpu_read(0x8000), 9);
        assert_eq!(m.cpu_read(0xC000), 30, "swap off: $C000 = second-to-last");
        // Chip $9002: swap mode on, mirroring untouched.
        let before = m.current_mirroring();
        m.cpu_write(0x9008, 0x02);
        assert_eq!(m.cpu_read(0x8000), 30, "swap on: $8000 = second-to-last");
        assert_eq!(m.cpu_read(0xC000), 9);
        assert_eq!(m.current_mirroring(), before);
        // Chip $9000: mirroring, swap untouched.
        m.cpu_write(0x9000, 0x01);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x9000, 0x00);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert_eq!(m.cpu_read(0x8000), 30);
        // Chip $9001 and $9003 change neither.
        m.cpu_write(0x9004, 0x03);
        m.cpu_write(0x900C, 0x00);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert_eq!(m.cpu_read(0x8000), 30);
    }

    /// A ROM with fewer than 16 banks wraps the latch modulo its bank count.
    #[test]
    fn m183_window_wraps_on_a_small_rom() {
        let mut prg = vec![0u8; 4 * PRG_BANK_8K];
        for (b, bank) in prg.chunks_mut(PRG_BANK_8K).enumerate() {
            bank[0] = u8::try_from(b).unwrap();
        }
        let mut m = ShuiGuanPipe183::new(
            prg.into_boxed_slice(),
            vec![0u8; 0x2000].into_boxed_slice(),
            Mirroring::Vertical,
        )
        .unwrap();
        m.cpu_write(0x600E, 0); // bank 14 of 4 -> 2
        assert_eq!(m.cpu_read(0x6000), 2);
    }

    #[test]
    fn m183_state_round_trips_and_refuses_a_wide_latch() {
        let mut m = board();
        m.cpu_write(0x600B, 0);
        m.cpu_write(0x8000, 6);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x6000), 11);
        assert_eq!(m2.cpu_read(0x8000), 6);

        let mut bad = blob.clone();
        bad[1] = 0x10;
        let mut m3 = board();
        m3.cpu_write(0x6001, 0);
        assert!(m3.load_state(&bad).is_err());
        assert_eq!(m3.cpu_read(0x6000), 1, "a refused state changes nothing");
        assert!(m3.load_state(&blob[..1]).is_err());

        // Review of #709: a correct-length blob whose inner mirroring byte
        // is invalid is refused before any inner register changes.
        let mut bad_inner = blob;
        bad_inner[2 + 1] = 0x07; // inner PRG_lo
        bad_inner[2 + 12] = 0xFF; // inner mirroring: invalid
        let mut m4 = board();
        m4.cpu_write(0x8000, 2);
        assert!(m4.load_state(&bad_inner).is_err());
        assert_eq!(m4.cpu_read(0x8000), 2, "the inner PRG bank was not changed");
    }
}
