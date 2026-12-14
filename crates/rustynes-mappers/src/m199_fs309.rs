//! Waixing **FS309** (`iNES` mapper 199) — the documented subset.
//!
//! Sources: the `NESdev` wiki pages
//! [`INES_Mapper_199`](https://www.nesdev.org/wiki/INES_Mapper_199) (the board)
//! and [`INES_Mapper_176`](https://www.nesdev.org/wiki/INES_Mapper_176) (the
//! TNROM / 8025 target the 199 page points at), plus the
//! [MMC3](https://www.nesdev.org/wiki/MMC3) and
//! [TNROM](https://www.nesdev.org/wiki/TNROM) pages those link.
//!
//! # What the mapper 199 page specifies
//!
//! The page is a stub whose whole board description is:
//!
//! * **TNROM-compatible MMC3** — the standard register set at `$8000`/`$8001`
//!   (R0-R7, PRG/CHR layout bits), `$A000` mirroring, `$A001` PRG-RAM
//!   enable/protect, and the `$C000`/`$C001`/`$E000`/`$E001` A12 scanline
//!   counter;
//! * **32 KiB of battery-backed PRG-RAM, of which 12 KiB is mapped into CPU
//!   address space from `$5000-$7FFF`**;
//! * **8 KiB of unbanked CHR-RAM** — the page is explicit that games do not
//!   initialise the MMC3 CHR bank registers to a contiguous 8 KiB block, so
//!   the pattern tables must ignore R0-R5 entirely;
//! * an **MMC3 clone supporting more than 512 KiB of PRG-ROM** (the page names
//!   the 1 MiB re-release of *Destiny of an Emperor II*);
//! * some mapper-199 images are really **mapper 176** and can be detected by a
//!   write of `$02` to `$5FF3` to enable that board's Extended MMC3 Mode. They
//!   should be reassigned to mapper 176, which this module does not do.
//!
//! It documents **no FS309-specific extra bank registers**. The Unko accuracy
//! audit records extra PRG/CHR selector writes for some images, but that audit
//! is not a public `NESdev` specification and is outside this module's source
//! firewall. This model therefore implements the documented subset only and
//! leaves the following deliberately unmodelled, in the module docs rather
//! than guessed:
//!
//! * **The FS309-specific extra PRG/CHR bank-register map.** No register
//!   addresses, masks or bit layouts appear on the 199 page, the 176 page or
//!   the MMC3/TNROM pages. A game that needs them will bank wrongly; the gap
//!   is reported rather than filled from another emulator.
//! * **Which 12 KiB of the 32 KiB RAM is the CPU window.** The page gives the
//!   window size and address range, not an offset into the chip. This model
//!   maps `$5000-$7FFF` to the **low** 12 KiB (offsets `$0000-$2FFF`) and
//!   exposes the whole 32 KiB through [`Mapper::sram`] for battery
//!   persistence; the upper 20 KiB has no CPU address. Pinned by
//!   `twelve_kib_window_is_the_low_12k_of_the_32k_ram`.
//! * **Whether the 12 KiB window obeys the MMC3's `$A001` RAM enable and
//!   write-protect bits.** This model applies both, as the board is described
//!   as TNROM-compatible and the MMC3's RAM control is the documented one;
//!   power-on is enabled and unprotected, the embedded MMC3's defaults.
//!   Pinned by `a001_gates_the_12k_window`.
//! * **The extra bank registers' power-on values**, which cannot be stated
//!   without a register map.
//!
//! The extra MMC3 clone bits needed for a >512 KiB image are not a gap: the
//! embedded [`Mmc3`] already masks every bank selector to the installed image
//! (bitwise-AND with the last bank, not modulo), so a 1 MiB image uses seven
//! bank bits.
//!
//! The v3.7.4 audit (`T-BESTEFFORT-217-BOARDS`) re-read the refreshed page
//! (`nesdev_wiki/INES_Mapper_199.xhtml`) against this module: TNROM
//! compatibility, the 32 KiB battery RAM with 12 KiB at `$5000-$7FFF`, the
//! unbanked 8 KiB CHR-RAM, PRG beyond 512 KiB, and the `$5FF3` note. No
//! discrepancy was found. The page still gives no FS309 register beyond the
//! MMC3's, so "199's FS309 bank registers" cannot be settled from it, and the
//! board stays `BestEffort` for that reason, with the two choices above. No dump
//! of any of the page's three games is available locally to boot.
//!
//! # Board shape
//!
//! | Memory | Size | CPU/PPU window |
//! |---|---|---|
//! | PRG-ROM | non-zero multiple of 8 KiB | `$8000-$FFFF`, by the MMC3 |
//! | Battery PRG-RAM | 32 KiB | low 12 KiB at `$5000-$7FFF` |
//! | CHR-RAM | 8 KiB, unbanked | `$0000-$1FFF`, linear |
//! | CIRAM | 2 KiB | MMC3 `$A000` mirroring |
//!
//! The embedded [`Mmc3`] is used as the MMC3 register file, PRG bank table,
//! mirroring control and A12 IRQ counter. This wrapper owns the linear CHR-RAM
//! and the 32 KiB battery RAM, because both differ from a stock MMC3 board, so
//! the core is built with `Mmc3::with_board_owned_chr_and_ram`: a 1 KiB
//! placeholder CHR-ROM it never reads and no PRG-RAM at all. A plain
//! `Mmc3::new` would have allocated 8 KiB of CHR-RAM and 8 KiB of PRG-RAM that
//! nothing reaches, and serialised both into every save state (16 KiB of dead
//! bytes per state, pinned out by `save_state_carries_no_dead_inner_ram`).
//!
//! # What the wrapper forwards, and why
//!
//! * **The MMC3 revision.** The page does not name the clone's IRQ revision,
//!   so the core starts on the project default (Sharp) and
//!   `Mapper::set_mmc3_revision_override` reaches it, as it does for mapper 4
//!   and mapper 196; without the forward a user's override would be silently
//!   ignored on this board.
//! * **The capability set**, by delegation to the core: the board adds no
//!   IRQ source, audio or per-cycle state of its own, so it advertises exactly
//!   what the embedded MMC3 does.
//! * **`Mapper::reset`.** The embedded [`Mmc3`] has no reset action today
//!   (the trait default is a no-op; MMC3 registers survive a console reset),
//!   so the forward changes nothing now. It is there so that if the core ever
//!   gains one, this board follows it, as [`crate::Mrcm196`] already does.
//!   `Mapper::has_hardwired_mirroring` is not forwarded: `Mmc3` does not
//!   override it (the trait default `false` is the MMC3's answer, since
//!   `$A000` switches the layout), so the default here is the same answer.
//!
//! # CHR-ROM in the image
//!
//! The page says the 8 KiB of CHR is RAM and says nothing of dumps that carry
//! CHR-ROM, so an image declaring CHR-ROM is refused with
//! [`MapperError::Invalid`] rather than having its CHR bytes silently
//! dropped: those bytes would have no socket on the board, so such a header
//! describes some other cartridge (the rule mapper 108 applies to a CHR-RAM
//! PCB given CHR-ROM).

use crate::cartridge::Mirroring;
use crate::m004_mmc3::{Mmc3, Mmc3Revision};
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, vec, vec::Vec};

/// The 12 KiB CPU window's base address.
const RAM_WINDOW_BASE: u16 = 0x5000;
/// The 12 KiB CPU window's size.
const RAM_WINDOW_LEN: usize = 0x3000;
/// The board's full battery-backed PRG-RAM.
const BATTERY_RAM_LEN: usize = 0x8000;
/// The unbanked CHR-RAM.
const CHR_RAM_LEN: usize = 0x2000;

/// Save-state layout: version, the embedded MMC3 blob, battery RAM, CHR-RAM.
/// Only the current version is read (ADR 0042).
const SAVE_STATE_VERSION: u8 = 1;

/// Waixing FS309 (iNES mapper 199), documented subset.
pub struct Fs309 {
    /// The MMC3 register file, PRG banking, mirroring and IRQ counter.
    inner: Mmc3,
    /// The full 32 KiB battery-backed PRG-RAM.
    ram: Box<[u8]>,
    /// The 8 KiB unbanked CHR-RAM.
    chr: Box<[u8]>,
}

impl Fs309 {
    /// Construct an FS309 board.
    ///
    /// `chr_rom` is the image's CHR-ROM and must be empty: the page says the
    /// board's 8 KiB pattern memory is RAM, which the board gets fresh and
    /// zeroed.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when `chr_rom` is not empty (see the module
    /// docs, "CHR-ROM in the image"); when `initial_mirroring` is anything
    /// but [`Mirroring::Horizontal`] or [`Mirroring::Vertical`]; and,
    /// propagated from the embedded MMC3, when `prg_rom` is empty or not a
    /// multiple of 8 KiB.
    ///
    /// The mirroring rule: the page calls the board TNROM-compatible, and
    /// TNROM carries no nametable RAM -- it has the console's two 1 KiB
    /// nametables, which the MMC3's `$A000` arranges horizontally or
    /// vertically. A four-screen header describes RAM the board does not
    /// have, so it is refused, as on mappers 108 and 558; the header's H/V
    /// bit only sets the layout until the game writes `$A000`.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: &[u8],
        initial_mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(alloc::format!(
                "mapper 199 (FS309) has 8 KiB of unbanked CHR-RAM only, but the image \
                 carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        if !matches!(
            initial_mirroring,
            Mirroring::Horizontal | Mirroring::Vertical
        ) {
            return Err(MapperError::Invalid(alloc::format!(
                "mapper 199 (FS309) is TNROM-compatible: two nametables arranged by \
                 $A000, so {initial_mirroring:?} is not this board"
            )));
        }
        // The core gets the real PRG-ROM but neither CHR-RAM nor PRG-RAM: the
        // wrapper owns both, so the core's copies would only be dead bytes in
        // every save state (and a second, disagreeing notion of which RAM
        // bytes the window names).
        let inner =
            Mmc3::with_board_owned_chr_and_ram(prg_rom, initial_mirroring, Mmc3Revision::Sharp)?;
        Ok(Self {
            inner,
            ram: vec![0u8; BATTERY_RAM_LEN].into_boxed_slice(),
            chr: vec![0u8; CHR_RAM_LEN].into_boxed_slice(),
        })
    }

    /// The byte offset into [`Self::ram`] a CPU address in the window names.
    /// Returns `None` outside `$5000-$7FFF`.
    const fn ram_offset(addr: u16) -> Option<usize> {
        if addr >= RAM_WINDOW_BASE && (addr as usize) < RAM_WINDOW_BASE as usize + RAM_WINDOW_LEN {
            Some((addr - RAM_WINDOW_BASE) as usize)
        } else {
            None
        }
    }
}

impl Mapper for Fs309 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_prg_rom_mut()
    }

    // The whole 32 KiB chip is the battery save; the CPU sees its low 12 KiB.
    fn sram(&self) -> &[u8] {
        &self.ram
    }
    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.ram
    }
    /// `sram()[0]` is `$5000`: the CPU window is the low 12 KiB of the 32 KiB
    /// chip at `$5000-$7FFF` (module docs), not the stock 8 KiB at `$6000`.
    fn sram_cpu_window(&self) -> (u16, usize) {
        (RAM_WINDOW_BASE, RAM_WINDOW_LEN)
    }

    /// The embedded MMC3's own capabilities (its A12 scanline IRQ and the
    /// CPU-cycle hook its M2 filter needs). The FS309 adds no IRQ source,
    /// audio or per-cycle state of its own, so delegating keeps the two from
    /// drifting if the core's set ever changes.
    fn caps(&self) -> MapperCaps {
        self.inner.caps()
    }

    /// Forwarded to the embedded MMC3: the page does not name the clone's
    /// revision, so the core starts on the project default (Sharp) and a
    /// user's override must reach it, as it does for mappers 4 and 196.
    fn set_mmc3_revision_override(&mut self, revision: Option<crate::Mmc3Revision>) -> bool {
        self.inner.set_mmc3_revision_override(revision)
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if let Some(off) = Self::ram_offset(addr) {
            return if self.inner.prg_ram_enabled() {
                self.ram[off]
            } else {
                0
            };
        }
        self.inner.cpu_read(addr)
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if let Some(off) = Self::ram_offset(addr) {
            // The MMC3's `$A001` bit 7 enables the RAM and bit 6 protects it;
            // the FS309 page does not say otherwise and the board is described
            // as TNROM-compatible, so both apply to the 12 KiB window.
            if self.inner.prg_ram_writable() {
                self.ram[off] = value;
            }
            return;
        }
        self.inner.cpu_write(addr, value);
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            // No PRG-RAM or register lives below the window.
            0x4020..=0x4FFF => true,
            // The window floats while the MMC3's RAM enable is clear.
            0x5000..=0x7FFF => !self.inner.prg_ram_enabled(),
            _ => self.inner.cpu_read_unmapped(addr),
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            // Unbanked: PPU A0-A12 index the 8 KiB directly, ignoring R0-R5
            // and the `$8000` bit 7 layout.
            0x0000..=0x1FFF => self.chr[addr as usize],
            _ => self.inner.ppu_read(addr),
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr[addr as usize],
            _ => self.inner.ppu_peek(addr),
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr[addr as usize] = value,
            _ => self.inner.ppu_write(addr, value),
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        self.inner.nametable_address(addr)
    }

    fn current_mirroring(&self) -> Mirroring {
        self.inner.current_mirroring()
    }

    /// Forwarded so the board follows the core if it ever gains a reset
    /// action; today `Mmc3` has none and this is a no-op (module docs).
    fn reset(&mut self) {
        self.inner.reset();
    }

    fn notify_a12(&mut self, level: bool) {
        self.inner.notify_a12(level);
    }

    fn notify_a12_at_sub_dot(&mut self, level: bool, sub_dot: u8) {
        self.inner.notify_a12_at_sub_dot(level, sub_dot);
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

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = self.inner.debug_info();
        info.mapper_id = 199;
        info.name = "Waixing FS309 (199, documented subset)".into();
        // The core reports its CHR layout bit and R0-R5, but none of them
        // reaches the pattern tables here: the 8 KiB CHR-RAM is unbanked.
        // Showing those rows would describe a mapping the board does not
        // make, so the CHR view is the one window it actually has. The PRG
        // rows (layout bit, R6, R7) stay: the MMC3 does bank PRG.
        info.chr_banks.clear();
        info.chr_banks
            .push(("$0000-$1FFF".into(), "8K CHR-RAM, unbanked".into()));
        info.extra.push((
            "prg_ram_window".into(),
            "$5000-$7FFF, low 12K of 32K".into(),
        ));
        info.extra.push(("chr_ram".into(), "8K unbanked".into()));
        info.extra.push((
            "fs309_extra_regs".into(),
            "not documented; not modelled".into(),
        ));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let inner = self.inner.save_state();
        let mut out = Vec::with_capacity(1 + 4 + inner.len() + self.ram.len() + self.chr.len());
        out.push(SAVE_STATE_VERSION);
        let inner_len = u32::try_from(inner.len()).expect("MMC3 state fits in u32");
        out.extend_from_slice(&inner_len.to_le_bytes());
        out.extend_from_slice(&inner);
        out.extend_from_slice(&self.ram);
        out.extend_from_slice(&self.chr);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        // Exact-length validation before any mutation: the embedded blob's
        // length is carried in the header so a truncated or padded state is
        // refused without guessing where the RAM begins.
        const HEADER: usize = 1 + 4;
        if data.len() < HEADER {
            return Err(MapperError::WrongLength {
                expected: HEADER,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let inner_len = u32::from_le_bytes(
            data[1..5]
                .try_into()
                .map_err(|_| MapperError::Invalid("inner length truncated".into()))?,
        ) as usize;
        // `inner_len` comes from the blob, so the sum is checked: a corrupted
        // length must be a typed error, never an overflow panic on a 32-bit
        // target.
        let expected = HEADER
            .checked_add(inner_len)
            .and_then(|n| n.checked_add(BATTERY_RAM_LEN + CHR_RAM_LEN));
        if expected != Some(data.len()) {
            return Err(MapperError::WrongLength {
                expected: expected.unwrap_or(usize::MAX),
                got: data.len(),
            });
        }
        self.inner.load_state(&data[HEADER..HEADER + inner_len])?;
        let ram_start = HEADER + inner_len;
        self.ram
            .copy_from_slice(&data[ram_start..ram_start + BATTERY_RAM_LEN]);
        self.chr
            .copy_from_slice(&data[ram_start + BATTERY_RAM_LEN..]);
        Ok(())
    }
}
#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    /// 8 KiB PRG banks whose first byte is the bank number, so a bank swap is
    /// visible at the window base.
    fn synth_prg(banks_8k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_8k * 0x2000];
        for b in 0..banks_8k {
            v[b * 0x2000] = b as u8;
        }
        v.into_boxed_slice()
    }

    fn fresh(banks_8k: usize) -> Fs309 {
        Fs309::new(synth_prg(banks_8k), &[], Mirroring::Vertical).unwrap()
    }

    /// One MMC3 bank-select / bank-data write pair.
    fn select(m: &mut Fs309, reg: u8, value: u8) {
        m.cpu_write(0x8000, reg);
        m.cpu_write(0x8001, value);
    }

    /// One filter-accepted A12 rise (A12 low for >= 3 M2 cycles, then high),
    /// followed by the CPU cycle in which an IRQ the rise asserted becomes
    /// visible (`Mmc3::irq_assert_pending_next_cycle`).
    fn a12_rise(m: &mut Fs309) {
        m.notify_a12(false);
        for _ in 0..4 {
            m.notify_cpu_cycle();
        }
        m.notify_a12(true);
        m.notify_cpu_cycle();
    }

    #[test]
    fn mmc3_prg_registers_bank_the_rom() {
        let mut m = fresh(8);
        // Power-on: PRG mode 0, R6 = R7 = 0, last bank fixed at $E000 and
        // second-to-last at $C000.
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xC000), 6);
        assert_eq!(m.cpu_read(0xE000), 7);

        select(&mut m, 6, 3);
        assert_eq!(m.cpu_read(0x8000), 3, "R6 at $8000 in mode 0");
        select(&mut m, 7, 5);
        assert_eq!(m.cpu_read(0xA000), 5, "R7 at $A000");

        // $8000 bit 6 swaps R6 to $C000 and fixes the second-to-last bank at
        // $8000.
        m.cpu_write(0x8000, 0x40);
        assert_eq!(m.cpu_read(0x8000), 6, "second-to-last fixed in mode 1");
        assert_eq!(m.cpu_read(0xC000), 3, "R6 at $C000 in mode 1");
    }

    /// The FS309 clone supports more than 512 KiB of PRG. The embedded MMC3
    /// masks each selector to the installed image, so a 1 MiB image uses all
    /// seven bank bits instead of the stock MMC3's six.
    #[test]
    fn one_mib_prg_uses_seven_bank_bits() {
        let mut m = fresh(128);
        assert_eq!(m.cpu_read(0xE000), 127, "last 8 KiB bank fixed at $E000");
        select(&mut m, 6, 100);
        select(&mut m, 7, 99);
        assert_eq!(m.cpu_read(0x8000), 100);
        assert_eq!(m.cpu_read(0xA000), 99);
    }

    /// Boot-sweep answer: FS309 does **not** fix 32 KiB of PRG at
    /// `$8000-$FFFF`. It is an MMC3 board, so only the last 8 KiB is fixed, at
    /// `$E000-$FFFF` (in both PRG modes). The synthetic sweep fixture puts its
    /// RESET vector at the end of the last 16 KiB bank, which lies in that
    /// fixed last 8 KiB bank, so the CPU reaches it through `$FFFC`/`$FFFD`
    /// regardless of R6/R7. This test pins that, and is why the sweep needs no
    /// `synth_for` arm for 199.
    #[test]
    fn reset_vector_comes_from_the_fixed_last_8k_bank() {
        let mut prg = vec![0u8; 32 * 0x2000]; // 256 KiB, the sweep's geometry
        let len = prg.len();
        prg[len - 4] = 0x34; // RESET low at $FFFC
        prg[len - 3] = 0xF0; // RESET high at $FFFD
        let mut m = Fs309::new(prg.into_boxed_slice(), &[], Mirroring::Vertical).unwrap();
        assert_eq!(m.cpu_read(0xFFFC), 0x34);
        assert_eq!(m.cpu_read(0xFFFD), 0xF0);
        // R6 cannot move the fixed bank that carries the vector.
        select(&mut m, 6, 0);
        assert_eq!(m.cpu_read(0xFFFC), 0x34);
        m.cpu_write(0x8000, 0x40); // PRG mode 1
        assert_eq!(m.cpu_read(0xFFFC), 0x34);
    }

    /// The page is explicit that games do not initialise R0-R5 to a
    /// contiguous 8 KiB block: the pattern tables are unbanked and must ignore
    /// every CHR bank register and the `$8000` bit 7 layout bit.
    #[test]
    fn unbanked_chr_ram_ignores_the_mmc3_chr_registers() {
        // Every byte's value depends on its 1 KiB page as well as its offset,
        // so a regression that folded the 8 KiB onto one shared 1 KiB (or any
        // smaller-than-8 KiB) mirror reads another page's bytes and fails.
        let pattern = |addr: u16| (addr as u8) ^ ((addr >> 10) as u8).wrapping_mul(0x25) ^ 0x5A;
        let mut m = fresh(8);
        for addr in 0u16..0x2000 {
            m.ppu_write(addr, pattern(addr));
        }
        for (reg, value) in [
            (0u8, 0x40u8),
            (1, 0x41),
            (2, 0x42),
            (3, 0x43),
            (4, 0x44),
            (5, 0x45),
        ] {
            select(&mut m, reg, value);
        }
        m.cpu_write(0x8000, 0x80); // CHR layout bit 7, no effect here
        for addr in 0u16..0x2000 {
            let want = pattern(addr);
            assert_eq!(m.ppu_read(addr), want, "read at ${addr:04X}");
            assert_eq!(m.ppu_peek(addr), want, "peek at ${addr:04X}");
        }
    }

    #[test]
    fn nametable_mirroring_follows_a000() {
        let mut m = fresh(8);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.ppu_write(0x2000, 0xAA);
        m.ppu_write(0x2400, 0xBB);
        // Vertical: $2000/$2800 share a column, $2400/$2C00 the other.
        assert_eq!(m.ppu_read(0x2800), 0xAA);
        assert_eq!(m.ppu_read(0x2C00), 0xBB);

        m.cpu_write(0xA000, 1); // horizontal
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.ppu_write(0x2000, 0x11);
        assert_eq!(m.ppu_read(0x2400), 0x11, "horizontal: $2000/$2400 share");
        m.ppu_write(0x2800, 0x22);
        assert_eq!(m.ppu_read(0x2C00), 0x22, "horizontal: $2800/$2C00 share");
    }

    /// The window is 12 KiB, and the page does not state which 12 KiB of the
    /// 32 KiB chip it is. This model maps it to the LOW 12 KiB; the test pins
    /// that decision and the fact that the remaining 20 KiB is battery-save
    /// only (no CPU address reaches it).
    #[test]
    fn twelve_kib_window_is_the_low_12k_of_the_32k_ram() {
        let mut m = fresh(8);
        assert_eq!(m.sram().len(), 0x8000);

        m.cpu_write(0x5000, 0x11);
        m.cpu_write(0x5FFF, 0x22);
        m.cpu_write(0x6000, 0x33);
        m.cpu_write(0x7FFF, 0x44);
        assert_eq!(m.sram()[0x0000], 0x11, "$5000 -> RAM +$0000");
        assert_eq!(m.sram()[0x0FFF], 0x22, "$5FFF -> RAM +$0FFF");
        assert_eq!(m.sram()[0x1000], 0x33, "$6000 -> RAM +$1000");
        assert_eq!(m.sram()[0x2FFF], 0x44, "$7FFF -> RAM +$2FFF");
        assert!(
            m.sram()[0x3000..].iter().all(|&b| b == 0),
            "the upper 20 KiB is not touched by the window"
        );

        // A restored battery save is what the game reads, at the same offsets.
        m.sram_mut()[0x2000] = 0x55;
        assert_eq!(m.cpu_read(0x7000), 0x55, "$7000 -> RAM +$2000");

        // RAM +$3000 has no CPU address: not $5000-$7FFF, and nothing above.
        m.sram_mut()[0x3000] = 0x66;
        for addr in 0x5000u16..=0x7FFF {
            assert_ne!(m.cpu_read(addr), 0x66, "${addr:04X} must not alias +$3000");
        }
    }

    #[test]
    fn reads_outside_the_window_float() {
        let mut m = fresh(8);
        for addr in [0x4020u16, 0x4800, 0x4FFF] {
            assert!(m.cpu_read_unmapped(addr), "${addr:04X} has nothing");
            assert_eq!(m.cpu_read(addr), 0);
        }
        for addr in [0x5000u16, 0x5FFF, 0x6000, 0x7FFF, 0x8000, 0xFFFF] {
            assert!(!m.cpu_read_unmapped(addr), "${addr:04X} is mapped");
        }
        // The top of the visible window is real RAM, not open bus.
        m.sram_mut()[0x2FFF] = 0x99;
        assert_eq!(m.cpu_read(0x7FFF), 0x99);
    }

    #[test]
    fn a001_gates_the_12k_window() {
        let mut m = fresh(8);
        // Power-on: enabled and unprotected (the MMC3's defaults).
        m.cpu_write(0x5000, 0xAB);
        assert_eq!(m.sram()[0], 0xAB);

        // Bit 7 clear: the whole 12 KiB window floats and writes evaporate.
        m.cpu_write(0xA001, 0x00);
        assert!(m.cpu_read_unmapped(0x5000));
        assert_eq!(m.cpu_read(0x5000), 0);
        m.cpu_write(0x5000, 0xCD);
        assert_eq!(m.sram()[0], 0xAB, "disabled: the write is discarded");

        // Bit 7 set, bit 6 set: readable, write-protected.
        m.cpu_write(0xA001, 0xC0);
        assert!(!m.cpu_read_unmapped(0x5000));
        assert_eq!(m.cpu_read(0x5000), 0xAB);
        m.cpu_write(0x5000, 0xDD);
        assert_eq!(m.sram()[0], 0xAB, "protected: the write is discarded");

        // Bit 7 set, bit 6 clear: writable again.
        m.cpu_write(0xA001, 0x80);
        m.cpu_write(0x5000, 0xEE);
        assert_eq!(m.sram()[0], 0xEE);
    }

    /// A `$5FF3` write (the mapper-176 Extended MMC3 Mode detection the 199
    /// page mentions) is just battery RAM on this board. This model does not
    /// implement mapper 176 and does not reassign images.
    #[test]
    fn a_5ff3_write_is_ram_not_a_176_mode_switch() {
        let mut m = fresh(8);
        m.cpu_write(0x5FF3, 0x02);
        assert_eq!(m.sram()[0x0FF3], 0x02);
        assert_eq!(m.cpu_read(0x5FF3), 0x02);
        // PRG banking still follows the MMC3 only.
        assert_eq!(m.cpu_read(0x8000), 0);
        select(&mut m, 6, 2);
        assert_eq!(m.cpu_read(0x8000), 2);
    }

    #[test]
    fn a12_irq_fires_through_the_wrapper() {
        let mut m = fresh(8);
        m.cpu_write(0xC000, 3); // reload = 3
        m.cpu_write(0xC001, 0); // latch reload
        m.cpu_write(0xE001, 0); // enable
        // Four filtered rises: reload to 3, then 2, 1, and 0 (assert), which
        // becomes visible on the following CPU cycle.
        for _ in 0..4 {
            a12_rise(&mut m);
        }
        assert!(m.irq_pending(), "the A12 counter reached zero with IRQs on");
        m.cpu_write(0xE000, 0);
        assert!(!m.irq_pending(), "$E000 acknowledges the line");
    }

    #[test]
    fn save_state_round_trips_mmc3_chr_and_battery_ram() {
        let mut m = fresh(8);
        select(&mut m, 6, 3);
        select(&mut m, 7, 4);
        m.cpu_write(0xA000, 1); // horizontal
        m.cpu_write(0xC000, 7);
        m.cpu_write(0xE001, 0);
        for (i, b) in m.sram_mut().iter_mut().enumerate() {
            *b = (i as u8) ^ 0x3C;
        }
        m.sram_mut()[0x0000] = 0x5A;
        m.sram_mut()[0x3000] = 0x77;
        m.ppu_write(0x1234, 0x9B);

        let blob = m.save_state();
        let mut other = fresh(8);
        other.load_state(&blob).unwrap();
        assert_eq!(other.cpu_read(0x8000), 3);
        assert_eq!(other.cpu_read(0xA000), 4);
        assert_eq!(other.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(other.cpu_read(0x5000), 0x5A);
        assert_eq!(other.sram()[0x3000], 0x77);
        assert_eq!(other.ppu_read(0x1234), 0x9B);
        assert_eq!(other.sram(), m.sram(), "the whole 32 KiB survives");
        assert_eq!(other.save_state(), blob, "a loaded state saves identically");
    }

    #[test]
    fn save_state_rejects_wrong_length_and_version() {
        let mut m = fresh(8);
        select(&mut m, 6, 3);
        let blob = m.save_state();

        let mut fresh_board = fresh(8);
        let mut short = blob.clone();
        short.pop();
        assert!(matches!(
            fresh_board.load_state(&short),
            Err(MapperError::WrongLength { .. })
        ));
        let mut long = blob.clone();
        long.push(0);
        assert!(matches!(
            fresh_board.load_state(&long),
            Err(MapperError::WrongLength { .. })
        ));
        let mut bad_version = blob.clone();
        bad_version[0] = SAVE_STATE_VERSION + 1;
        assert!(matches!(
            fresh_board.load_state(&bad_version),
            Err(MapperError::UnsupportedVersion(_))
        ));
        // A refused load must not have applied the embedded MMC3 state.
        assert_eq!(fresh_board.cpu_read(0x8000), 0);
        assert!(fresh_board.load_state(&blob).is_ok());
    }

    #[test]
    fn power_on_state_is_the_documented_default() {
        let mut m = fresh(8);
        assert!(m.sram().iter().all(|&b| b == 0));
        assert_eq!(m.sram().len(), 0x8000);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert!(m.caps().irq_source);
        assert!(m.caps().cpu_cycle_hook);
        assert!(!m.caps().audio);
        assert!(!m.cpu_read_unmapped(0x5000), "window enabled at power-on");
        assert_eq!(m.cpu_read(0xE000), 7, "last bank fixed");
        assert_eq!(m.ppu_read(0x0000), 0, "CHR-RAM starts zeroed");
    }

    #[test]
    fn debug_info_names_the_board_and_the_documented_gap() {
        let m = fresh(8);
        let info = m.debug_info();
        assert_eq!(info.mapper_id, 199);
        assert!(info.name.contains("FS309"), "{}", info.name);
        assert!(
            info.extra
                .iter()
                .any(|(k, v)| k == "fs309_extra_regs" && v.contains("not modelled")),
            "the missing FS309 register map is reported: {:?}",
            info.extra
        );
    }

    /// The debug view reports the banks the board actually maps. The CHR-RAM
    /// is unbanked, so the core's CHR layout bit and R0-R5 must not appear
    /// as if they selected pattern memory, even after a game writes them; the
    /// PRG rows (R6 / R7) stay because the MMC3 really banks PRG here.
    #[test]
    fn debug_info_reports_the_unbanked_chr_not_r0_to_r5() {
        let mut m = fresh(8);
        for reg in 0..6u8 {
            select(&mut m, reg, 0x40 | reg);
        }
        select(&mut m, 6, 3);
        let info = m.debug_info();
        assert_eq!(
            info.chr_banks,
            vec![("$0000-$1FFF".into(), "8K CHR-RAM, unbanked".into())],
            "only the one unbanked CHR window"
        );
        assert!(
            info.prg_banks.iter().any(|(k, v)| k == "R6" && v == "0x03"),
            "the PRG rows still show the MMC3's R6: {:?}",
            info.prg_banks
        );
    }

    /// The core's capability set, unchanged: the board adds no IRQ source,
    /// audio or per-cycle state, so it must advertise exactly the embedded
    /// MMC3's set rather than a hard-coded copy that could drift from it.
    #[test]
    fn caps_are_the_embedded_mmc3s() {
        let m = fresh(8);
        assert_eq!(m.caps(), m.inner.caps());
    }

    /// Whether a second, natural reload to 0 (counter already 0, latch 0)
    /// asserts the IRQ. That is the one observable difference between the
    /// revisions: Sharp asserts every time the counter is reloaded to 0, the
    /// alternate (`Nec`) chip only on a `$C001`-requested reload.
    fn natural_zero_reload_asserts(m: &mut Fs309) -> bool {
        m.cpu_write(0xC000, 0); // latch 0
        m.cpu_write(0xC001, 0); // request a reload
        m.cpu_write(0xE001, 0); // enable
        a12_rise(m); // the $C001 reload to 0: asserts on both revisions
        assert!(m.irq_pending(), "the $C001 reload to 0 asserts on both");
        m.cpu_write(0xE000, 0); // acknowledge (and disable)
        m.cpu_write(0xE001, 0); // re-enable
        a12_rise(m); // counter 0 -> natural reload to 0
        a12_rise(m);
        m.irq_pending()
    }

    /// `Mapper::set_mmc3_revision_override` must reach the embedded core: the
    /// page names no revision, so a user's choice is the only way to run an
    /// FS309 image under the alternate behaviour, and `None` returns to the
    /// constructor's Sharp.
    #[test]
    fn mmc3_revision_override_reaches_the_embedded_core() {
        let mut sharp = fresh(8);
        assert!(
            natural_zero_reload_asserts(&mut sharp),
            "Sharp is the default"
        );

        let mut nec = fresh(8);
        assert!(
            nec.set_mmc3_revision_override(Some(Mmc3Revision::Nec)),
            "the board reports that it applied the override"
        );
        assert!(
            !natural_zero_reload_asserts(&mut nec),
            "the override must switch the embedded MMC3 to the alternate revision"
        );

        let mut back = fresh(8);
        back.set_mmc3_revision_override(Some(Mmc3Revision::Nec));
        assert!(back.set_mmc3_revision_override(None));
        assert!(
            natural_zero_reload_asserts(&mut back),
            "`None` restores the constructor's revision"
        );
    }

    /// The embedded MMC3 carries no CHR-RAM and no PRG-RAM of its own, so the
    /// save state holds the board's 32 KiB battery RAM and 8 KiB CHR-RAM once
    /// each and no 16 KiB of dead core memory. The core's blob is its
    /// registers plus the 2 KiB nametable VRAM, comfortably under 4 KiB; a
    /// core built with `Mmc3::new` would carry another 8 KiB CHR-RAM and
    /// 8 KiB PRG-RAM and fail both bounds.
    #[test]
    fn save_state_carries_no_dead_inner_ram() {
        let m = fresh(8);
        assert!(m.inner.sram().is_empty(), "the core has no PRG-RAM");
        let blob = m.save_state();
        let inner_len = u32::from_le_bytes(blob[1..5].try_into().unwrap()) as usize;
        assert!(
            inner_len < 0x1000,
            "the core blob is registers + 2 KiB VRAM, got {inner_len} bytes"
        );
        assert_eq!(
            blob.len(),
            1 + 4 + inner_len + BATTERY_RAM_LEN + CHR_RAM_LEN,
            "header, core, 32 KiB battery RAM and 8 KiB CHR-RAM, nothing else"
        );
    }

    /// The page gives the board 8 KiB of unbanked CHR-RAM and mentions no
    /// dump with CHR-ROM, so an image that carries some is refused rather than
    /// having its CHR bytes silently dropped.
    #[test]
    fn constructor_rejects_an_image_that_carries_chr_rom() {
        let chr = vec![0xAAu8; 0x2000];
        assert!(matches!(
            Fs309::new(synth_prg(8), &chr, Mirroring::Vertical),
            Err(MapperError::Invalid(_))
        ));
        assert!(Fs309::new(synth_prg(8), &[], Mirroring::Vertical).is_ok());
    }

    /// A console reset is forwarded to the core, which (like the MMC3 on
    /// hardware) keeps its registers, so banking, mirroring and the RAM
    /// window are all unchanged across it.
    #[test]
    fn reset_keeps_the_mmc3_state() {
        let mut m = fresh(8);
        select(&mut m, 6, 3);
        m.cpu_write(0xA000, 1);
        m.cpu_write(0x5000, 0x5A);
        let before = m.save_state();
        m.reset();
        assert_eq!(m.save_state(), before);
        assert_eq!(m.cpu_read(0x8000), 3);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    /// TNROM has no nametable RAM, so only the two layouts `$A000` selects
    /// are a header this board can carry.
    #[test]
    fn constructor_rejects_a_mirroring_the_board_cannot_have() {
        for mirroring in [
            Mirroring::FourScreen,
            Mirroring::MapperControlled,
            Mirroring::SingleScreenA,
            Mirroring::SingleScreenB,
        ] {
            assert!(
                matches!(
                    Fs309::new(synth_prg(8), &[], mirroring),
                    Err(MapperError::Invalid(_))
                ),
                "{mirroring:?} must be refused"
            );
        }
        for mirroring in [Mirroring::Horizontal, Mirroring::Vertical] {
            let m = Fs309::new(synth_prg(8), &[], mirroring).unwrap();
            assert_eq!(m.current_mirroring(), mirroring);
        }
    }

    #[test]
    fn constructor_rejects_a_bad_prg_size() {
        assert!(Fs309::new(Box::new([]), &[], Mirroring::Vertical).is_err());
        assert!(
            Fs309::new(
                vec![0u8; 0x1000].into_boxed_slice(),
                &[],
                Mirroring::Vertical
            )
            .is_err()
        );
    }
}
