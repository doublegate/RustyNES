//! MRCM MMC3 clone (iNES mapper 196) implementation.
//!
//! Source: <https://www.nesdev.org/wiki/INES_Mapper_196> (board family
//! "MRCM", whose games are mostly Mario-themed hacks). The 196 page names the
//! board and the variant table; the 32 KiB register itself is specified on
//! <https://www.nesdev.org/wiki/INES_Mapper_189>, which the 196 page links for
//! "mapper 189-style PRG banking". Nothing else was consulted: no reference
//! emulator's source and no HDL, and this module embeds the project's own
//! [`Mmc3`] rather than re-deriving MMC3.
//!
//! # The board
//!
//! MRCM's copy protection rewires the MMC3 clone's CPU **`A0` input** to
//! `A1` or `A2` instead of `A0`. The chip's register decode (`$8000-$FFFF`,
//! `A13-A15` plus `A0`) is unchanged; only the line that selects the even/odd
//! half of each register pair moves:
//!
//! | Submapper | MMC3 `A0` input | PRG banking |
//! |-----------|-----------------|-------------|
//! | 0 | the page's heuristic (below) | normal MMC3 until `$6000-$7FFF` is written, then mapper-189-style |
//! | 1 | CPU `A1` | normal MMC3 |
//! | 2 | CPU `A2` | normal MMC3 |
//! | 3 | CPU `A1` | mapper-189-style |
//!
//! So on submapper 1 a `$8000` bank-select write and the `$8002` bank-data
//! write are the pair (the ordinary `$8000`/`$8001`), and `$8001` itself is a
//! second copy of the bank-select register. On submapper 2 the pair is
//! `$8000`/`$8004` and `$8001-$8003` all alias the bank-select register. Every
//! register in every bank — `$8000`, `$A000`, `$C000`, `$E000` — moves the same
//! way; CHR banking, mirroring and the A12 scanline IRQ are otherwise stock
//! MMC3, and there is no expansion audio.
//!
//! # Submapper 0, and images whose header cannot say
//!
//! An **iNES 1.0 header has no submapper field**, so a mapper-196 image in
//! that container cannot name its variant. Neither can an NES 2.0 image that
//! leaves submapper 0 ("actual variant unknown" on the page). Both run the
//! page's submapper-0 heuristic, literally:
//!
//! * the MMC3's `A0` input is `1` when `(A1 or A2 or A3) and not A0`
//!   ([`A0Source::Heuristic`]);
//! * PRG banking is the normal MMC3 until the CPU writes `$6000-$7FFF`, and
//!   mapper-189-style from that write on.
//!
//! The heuristic is an approximation of both wired variants, not an identity.
//! Only CPU `A0-A3` enter either decode, so the comparison repeats every 16
//! addresses (`$x0-$xF` below is the low nibble of a register address):
//!
//! * against the `A1` board it disagrees on seven of the sixteen: `$x3`,
//!   `$x7`, `$xB`, `$xF` (`A0` and `A1` set: the board sees data, the
//!   heuristic a select) and `$x4`, `$x8`, `$xC` (`A0` and `A1` clear, `A2` or
//!   `A3` set: the board sees a select, the heuristic data). `$8004` is one
//!   of them. It agrees on the other nine, `$x0`/`$x2` among them;
//! * against the `A2` board it disagrees on seven as well: `$x5`, `$x7`,
//!   `$xD`, `$xF` (`A0` and `A2` set) and `$x2`, `$x8`, `$xA` (`A0` and `A2`
//!   clear, `A1` or `A3` set). It agrees on `$x0`/`$x4`, the bank-select /
//!   bank-data pair those games use.
//!
//! Pinned exhaustively by `heuristic_disagreement_sets_are_exact`. It cannot
//! make a
//! submapper-1 or submapper-2 game behave exactly like its own board — that
//! needs the NES 2.0 submapper. This is the page's own compatibility recipe,
//! and it is the only route for iNES 1.0.
//!
//! An NES 2.0 submapper above 3 is not defined by the page; this model treats
//! it as submapper 0 (the page's stated value for "unknown"), because inventing
//! a fifth board would be a guess. Falling back rather than refusing the image
//! is the crate's convention for an undefined NES 2.0 submapper (mapper 4 runs
//! one as the standard MMC3, mapper 16 as the combined FCG/LZ93D50 board,
//! mapper 108 through its header heuristic).
//!
//! # Mapper-189-style PRG banking
//!
//! The 189 page's "Generalized definition for emulation" is used verbatim:
//! respond to every write to `$4020-$7FFF`, OR the upper and lower nibble of
//! the data byte, and use the result as the 32 KiB PRG bank number. That is
//! the page's recommended way to cover the A-37, K-3086 and pirate variants
//! without distinguishing them, and it matches the 196 page's note that the
//! trigger is a write to `$6000-$7FFF`. While the mode is active the whole
//! `$8000-$FFFF` window is that one 32 KiB bank; the MMC3's R6/R7 still latch
//! but no longer drive PRG, while CHR, mirroring and the IRQ counter are
//! untouched.
//!
//! # Assumptions (the page does not state these; each is pinned by a test)
//!
//! 1. **Submapper 3 powers on in bank 0.** The 189 register is a latch with no
//!    documented power-on value; 0 is the reset-vector-safe choice and matches
//!    how every other bank register in this crate powers on.
//! 2. **The write that flips the submapper-0 heuristic also latches its
//!    bank.** The page says "until CPU 6000-7FFF is written to, after which use
//!    189-style"; the same write is both the trigger and a 189-register write,
//!    and there is no second event to latch from, so it is applied.
//! 3. **The 189 register is not gated by the MMC3's `$A001` RAM enable.** The
//!    189 page's A-37 and K-3086 variants gate it behind the MMC3's PRG-RAM
//!    interface, but its "Generalized definition for emulation" — the recipe
//!    used here — deliberately answers all writes in the window.
//! 4. **`$6000-$7FFF` is still PRG-RAM.** The 196 page scopes the `A0` rewiring
//!    to the register pairs, so a write there also reaches the MMC3's 8 KiB
//!    work RAM when `$A001` allows it. A literally swapped `A0` would also
//!    scramble the RAM's own addressing (every byte duplicated), which neither
//!    page describes and no dump has shown; that is not modelled.
//! 5. **A 32 KiB bank number wraps** modulo the image's 32 KiB bank count. The
//!    page does not say which PRG lines the clone connects, so no address-line
//!    masking is invented; wrapping is the safe reading and is the identity for
//!    the power-of-two images these boards carry.
//! 6. **The IRQ revision is Sharp**, the project default for an MMC3 whose
//!    revision the page does not name. `Mapper::set_mmc3_revision_override`
//!    reaches it, as for mapper 4.
//! 7. **A console reset clears neither the MMC3 registers nor the 189 latch.**
//!    The page describes no reset action on this board, MMC3 registers survive
//!    a reset on hardware, and the 189-style register is a plain latch. So a
//!    game that resets mid-run keeps the 32 KiB bank it had selected — which
//!    matches how its MMC3 bank registers also survive. Pinned by
//!    `tests::reset_keeps_the_latched_32k_bank`, which reads the PRG window,
//!    the CHR bank and the nametable mapping across a reset rather than the
//!    fields, so a later refactor cannot change the contract quietly.
//!
//! # The v3.7.4 audit (`T-BESTEFFORT-217-BOARDS`)
//!
//! Every statement on the refreshed 196 page (`nesdev_wiki/INES_Mapper_196.xhtml`)
//! was compared with this module: the `A0`-to-`A1`/`A2` rewiring, the four
//! submappers, the submapper-0 heuristic and its mode latch, and the 189
//! page's generalized register. No discrepancy was found; each is pinned by a
//! test above, and mutating the heuristic's "and CPU A0=0" clause turns
//! `heuristic_disagreement_sets_are_exact` red. The page cannot say which
//! variant any one iNES 1.0 dump is, and it calls its own submapper-0 rule a
//! heuristic, so the family stays `BestEffort` for that reason. The six local
//! dumps (all iNES 1.0, so all on the heuristic) were booted headless for
//! 3 000 frames with Start pulses: *Master Fighter II* reaches a fight,
//! *Super Mario Bros Jurassk Park* and *Super Mario Bros. 17* reach play,
//! *Street Fighter VI* its player select, *Mali Boss* and *Super Mario Bros.
//! 11* their title screens.
//!
//! Save state v1 carries the three wrapper fields ahead of the embedded MMC3's
//! blob; only v1 is read (ADR 0042). The loader validates the wrapper the way
//! the write path does, and refuses with `MapperError::Invalid` -- before
//! anything is assigned, so a refused blob leaves the board untouched -- every
//! state no write sequence on *this* board produces:
//!
//! * an unknown `A0` code, or one that differs from this board's. The `A0`
//!   wiring is the submapper, fixed when the board is built; no write changes
//!   it, so a blob from another variant describes a different cartridge (the
//!   same rule mapper 108 applies to its submapper);
//! * a 189-mode flag other than 0 or 1 (the field is a boolean);
//! * 189 mode on the `A2` board (submapper 2): only submapper 3 starts in it
//!   and only the submapper-0 heuristic enters it, so `ChipA2` never holds it.
//!   More generally, on the two fixed wirings (`ChipA1`, `ChipA2`) the mode is
//!   whatever the board was built with: no write flips it, so a blob that
//!   flips it is refused;
//! * a non-zero 189 bank while 189 mode is off: the latch is written only in
//!   189 mode, and the mode never turns off once on, so it is still 0;
//! * a 189 bank above 15, the largest `(value & $0F) | (value >> 4)` can
//!   latch.
//!
//! The constructor refuses 189 mode at power-on on every wiring but `ChipA1`
//! (submapper 3 is the only variant that starts in it), so every board it
//! builds is one a submapper describes and can restore its own state.

use crate::cartridge::Mirroring;
use crate::m004_mmc3::Mmc3;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec::Vec};

/// A 32 KiB PRG bank, the unit of the mapper-189-style window.
const PRG_BANK_32K: usize = 0x8000;

/// Wrapper save-state layout version. Only the current version is read
/// (ADR 0042).
const SAVE_STATE_VERSION: u8 = 1;

/// Bytes this wrapper puts ahead of the embedded MMC3 blob: version, `A0`
/// wiring, the 189-mode flag and the 189 bank.
const HEADER_LEN: usize = 4;

/// Which CPU address line the MMC3 clone's `A0` input is wired to.
///
/// The variant is the NES 2.0 submapper of mapper 196; [`Self::Heuristic`] is
/// submapper 0 and every image whose header cannot name one (iNES 1.0 has no
/// submapper field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum A0Source {
    /// Submappers 1 and 3: the chip's `A0` input follows CPU `A1`.
    ChipA1,
    /// Submapper 2: the chip's `A0` input follows CPU `A2`.
    ChipA2,
    /// Submapper 0: the chip's `A0` input is `1` when `(A1 or A2 or A3)` and
    /// `A0` is clear (the page's heuristic).
    Heuristic,
}

impl A0Source {
    /// The byte that names this wiring in the save-state header.
    const fn save_code(self) -> u8 {
        match self {
            Self::ChipA1 => 0,
            Self::ChipA2 => 1,
            Self::Heuristic => 2,
        }
    }

    /// Decode a save-state header byte; `None` for an unknown code.
    const fn from_save_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::ChipA1),
            1 => Some(Self::ChipA2),
            2 => Some(Self::Heuristic),
            _ => None,
        }
    }
}

/// MRCM MMC3-clone board (iNES mapper 196).
///
/// Wraps the project's [`Mmc3`] for everything the clone keeps — the register
/// file, CHR banking, mirroring and the A12 scanline IRQ — and adds only the
/// two things the board changes: the `A0`-line remap on `$8000-$FFFF`, and the
/// mapper-189-style 32 KiB PRG window.
pub struct Mrcm196 {
    inner: Mmc3,
    a0: A0Source,
    /// Mapper-189-style 32 KiB PRG banking is active. `true` from power-on on
    /// submapper 3; latched by the first `$6000-$7FFF` write on submapper 0.
    legacy_prg: bool,
    /// The 32 KiB bank number, as `(data & $0F) | (data >> 4)`.
    legacy_bank: u8,
}

impl Mrcm196 {
    /// Construct a new MRCM mapper.
    ///
    /// `prg_rom` / `chr_rom` / `initial_mirroring` / `prg_ram_bytes` follow
    /// [`Mmc3::new`]; `prg_ram_bytes == 0` selects the MMC3's default 8 KiB.
    /// `a0` is the submapper's wiring and `legacy_prg` whether the board starts
    /// in mapper-189-style PRG banking (submapper 3).
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] on a PRG/CHR size mismatch, propagated
    /// from the embedded MMC3, and for `legacy_prg` with any wiring but
    /// `A0Source::ChipA1`: only submapper 3 powers on in 189-style banking,
    /// and it is the `A1` board. Submapper 2 (`ChipA2`) never banks that way
    /// and the heuristic board only enters it on a `$6000-$7FFF` write, so no
    /// submapper describes either combination.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        initial_mirroring: Mirroring,
        prg_ram_bytes: usize,
        a0: A0Source,
        legacy_prg: bool,
    ) -> Result<Self, MapperError> {
        // Only submapper 3 powers on in 189-style banking, and it is wired
        // `ChipA1` (the parse arm builds exactly `(ChipA1, true)` for it).
        // Submapper 2 (`ChipA2`) never uses 189 banking, and the submapper-0
        // heuristic board *enters* it on its first `$6000-$7FFF` write, so a
        // heuristic board already in 189 mode at power-on is no submapper.
        if legacy_prg && a0 != A0Source::ChipA1 {
            return Err(MapperError::Invalid(format!(
                "mapper 196: only the A1-wired submapper 3 powers on in 189-style \
                 banking; {a0:?} does not"
            )));
        }
        let inner = Mmc3::new(
            prg_rom,
            chr_rom,
            initial_mirroring,
            prg_ram_bytes,
            crate::m004_mmc3::Mmc3Revision::Sharp,
        )?;
        Ok(Self {
            inner,
            a0,
            legacy_prg,
            legacy_bank: 0,
        })
    }

    /// Which address line the clone's `A0` input follows.
    #[must_use]
    pub const fn a0_source(&self) -> A0Source {
        self.a0
    }

    /// Whether mapper-189-style 32 KiB PRG banking is active.
    #[must_use]
    pub const fn uses_189_banking(&self) -> bool {
        self.legacy_prg
    }

    /// The 32 KiB bank the 189-style register holds (as written, before
    /// wrapping onto the image).
    #[must_use]
    pub const fn prg_bank_32k(&self) -> u8 {
        self.legacy_bank
    }

    /// Rewrite a `$8000-$FFFF` register address so the MMC3's own `A0` decode
    /// sees the line the clone actually wires.
    ///
    /// Only bit 0 moves: `A13-A15` still select the register bank, so the
    /// chip's `(addr & $E001)` masks keep working against the rewritten
    /// address.
    const fn register_addr(&self, addr: u16) -> u16 {
        let chip_a0 = match self.a0 {
            A0Source::ChipA1 => (addr >> 1) & 1,
            A0Source::ChipA2 => (addr >> 2) & 1,
            A0Source::Heuristic => {
                if addr & 1 == 0 && (addr & 0x0E) != 0 {
                    1
                } else {
                    0
                }
            }
        };
        (addr & !1) | chip_a0
    }

    /// Read the CPU PRG window from the mapper-189-style 32 KiB bank.
    ///
    /// The bank wraps modulo the image's 32 KiB count (assumption 5 in the
    /// module docs) and the final index wraps modulo the image length, which
    /// is the identity for every image of 32 KiB or more and mirrors a smaller
    /// part across the window as the missing address lines do on hardware.
    fn legacy_read(&self, addr: u16) -> u8 {
        let prg = self.inner.prg_rom_slice();
        let banks = (prg.len() / PRG_BANK_32K).max(1);
        let bank = usize::from(self.legacy_bank) % banks;
        let offset = bank * PRG_BANK_32K + usize::from(addr & 0x7FFF);
        prg[offset % prg.len()]
    }
}

impl Mapper for Mrcm196 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_prg_rom_mut()
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_chr_rom_mut()
    }

    fn set_mmc3_revision_override(&mut self, revision: Option<crate::Mmc3Revision>) -> bool {
        self.inner.set_mmc3_revision_override(revision)
    }

    fn sram(&self) -> &[u8] {
        self.inner.sram()
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        self.inner.sram_mut()
    }

    fn caps(&self) -> MapperCaps {
        self.inner.caps()
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        self.inner.cpu_read_unmapped(addr)
    }

    fn may_unmap_prg_rom(&self) -> bool {
        self.inner.may_unmap_prg_rom()
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if self.legacy_prg && addr >= 0x8000 {
            self.legacy_read(addr)
        } else {
            self.inner.cpu_read(addr)
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        // Submapper 0's mode latch: "use normal MMC3 PRG banking until CPU
        // 6000-7FFF is written to, after which use mapper 189-style PRG
        // banking". Applied before the 189 register below so the write that
        // flips the mode is also the write that latches its bank.
        if self.a0 == A0Source::Heuristic && (0x6000..=0x7FFF).contains(&addr) {
            self.legacy_prg = true;
        }
        // The 189 register, from the 189 page's generalized definition: every
        // write in $4020-$7FFF, bank = upper nibble OR lower nibble.
        if self.legacy_prg && (0x4020..=0x7FFF).contains(&addr) {
            self.legacy_bank = (value & 0x0F) | (value >> 4);
        }
        if addr >= 0x8000 {
            let reg = self.register_addr(addr);
            self.inner.cpu_write(reg, value);
        } else {
            self.inner.cpu_write(addr, value);
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.inner.ppu_read(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        self.inner.ppu_peek(addr)
    }

    fn ppu_read_sprite(&mut self, addr: u16) -> u8 {
        self.inner.ppu_read_sprite(addr)
    }

    fn ppu_peek_sprite(&self, addr: u16) -> u8 {
        self.inner.ppu_peek_sprite(addr)
    }

    fn chr_phys_sprite(&self, addr: u16) -> Option<u32> {
        self.inner.chr_phys_sprite(addr)
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        self.inner.ppu_write(addr, value);
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        self.inner.chr_phys(addr)
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        self.inner.nametable_address(addr)
    }

    fn current_mirroring(&self) -> Mirroring {
        self.inner.current_mirroring()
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

    fn reset(&mut self) {
        // A console reset leaves the MMC3 register file alone on hardware, so
        // it leaves the 189 latch alone too; neither the 196 nor the 189 page
        // states a reset action for this board (the wiki does say so when it
        // knows: NES 2.0 mapper 268's "set to $00 at power-up and/or reset",
        // mapper 534's "set to $00 on reset"). `reset_keeps_the_latched_32k_bank`
        // holds this to the observables.
        self.inner.reset();
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = self.inner.debug_info();
        info.mapper_id = 196;
        info.name = "MRCM MMC3 clone (196)".into();
        info.mirroring = crate::mapper::mirroring_name(self.current_mirroring());
        info.extra.push((
            "A0 input".into(),
            match self.a0 {
                A0Source::ChipA1 => "CPU A1 (submapper 1/3)".into(),
                A0Source::ChipA2 => "CPU A2 (submapper 2)".into(),
                A0Source::Heuristic => "heuristic (submapper 0 / no header field)".into(),
            },
        ));
        info.extra.push((
            "PRG banking".into(),
            if self.legacy_prg {
                format!("189-style 32K bank {:#04x}", self.legacy_bank)
            } else {
                "MMC3".into()
            },
        ));
        if self.legacy_prg {
            // In 189 mode R6 / R7 still latch but no longer drive PRG, so the
            // core's PRG rows (layout bit, R6, R7) would describe banks the
            // board is not mapping. Report the one 32 KiB window instead, both
            // as latched and as wrapped onto the image (`legacy_read`). CHR,
            // mirroring and the IRQ stay the MMC3's and keep the core's rows.
            let banks = (self.inner.prg_rom_slice().len() / PRG_BANK_32K).max(1);
            info.prg_banks.clear();
            info.prg_banks.push((
                "$8000-$FFFF".into(),
                format!(
                    "189-style 32K bank {:#04x} (image bank {:#04x})",
                    self.legacy_bank,
                    usize::from(self.legacy_bank) % banks
                ),
            ));
        }
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let inner = self.inner.save_state();
        let mut out = Vec::with_capacity(HEADER_LEN + inner.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.a0.save_code());
        out.push(u8::from(self.legacy_prg));
        out.push(self.legacy_bank);
        out.extend_from_slice(&inner);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        if data.len() < HEADER_LEN {
            return Err(MapperError::WrongLength {
                expected: HEADER_LEN,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // Decode and validate every wrapper field before the board is touched,
        // so a refused blob leaves the mapper exactly as it was.
        let a0 = A0Source::from_save_code(data[1])
            .ok_or_else(|| MapperError::Invalid(format!("A0 source {}", data[1])))?;
        // The A0 wiring is the submapper, chosen when the board is built; no
        // write changes it. A blob for another wiring describes a different
        // cartridge, so it is refused rather than allowed to rewire this one.
        if a0 != self.a0 {
            return Err(MapperError::Invalid(format!(
                "mapper 196 state is for A0 wiring {a0:?}, this board is {:?}",
                self.a0
            )));
        }
        // The 189-mode flag is a boolean; any other byte is a corrupt blob,
        // not "true".
        let legacy_prg = match data[2] {
            0 => false,
            1 => true,
            other => {
                return Err(MapperError::Invalid(format!(
                    "mapper 196 189-mode flag {other} is not 0 or 1"
                )));
            }
        };
        // Only submapper 3 starts in 189 mode and only the submapper-0
        // heuristic enters it (on a $6000-$7FFF write). On the fixed wirings
        // no write flips the mode (submapper 1 never enters it, submapper 3
        // never leaves it), so it must be the one the board was built with.
        // That also refuses 189 mode on the A2 board (submapper 2): the
        // constructor never builds an A2 board in 189 mode, so the A2 board's
        // own value is always `false`. Only the heuristic board moves the
        // mode, false to true, and an earlier state of that board
        // legitimately has false.
        if a0 != A0Source::Heuristic && legacy_prg != self.legacy_prg {
            return Err(MapperError::Invalid(format!(
                "mapper 196 189 mode {legacy_prg} on a {a0:?} board built with {}: \
                 no write changes it on this wiring",
                self.legacy_prg
            )));
        }
        // The 189 latch is written only while 189 mode is on, and the mode
        // never turns off, so with the mode off the latch still holds its
        // power-on 0.
        if !legacy_prg && data[3] != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 196 189-style bank {} is latched but 189 mode is off: \
                 the latch is written only in 189 mode",
                data[3]
            )));
        }
        // The 189 register is `(value & $0F) | (value >> 4)` on every write in
        // $4020-$7FFF, so the write path can only latch 0-15. A larger saved
        // byte would restore a 32 KiB bank no write sequence produces (bank 16
        // on a 1 MiB image, for instance).
        if data[3] > 0x0F {
            return Err(MapperError::Invalid(format!(
                "189-style PRG bank {} is outside the 0-15 the write path can latch",
                data[3]
            )));
        }
        let legacy_bank = data[3];
        // The embedded MMC3 validates its own blob; run it after every wrapper
        // check and before any wrapper assignment, so a refusal on either side
        // leaves the wrapper untouched. (`a0` is already known equal; it is
        // assigned for symmetry with the save path.)
        self.inner.load_state(&data[HEADER_LEN..])?;
        self.a0 = a0;
        self.legacy_prg = legacy_prg;
        self.legacy_bank = legacy_bank;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;
    use alloc::vec;

    /// 8 KiB PRG banks, each opening with its own index so a bank swap shows.
    fn synth_prg(banks_8k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_8k * 0x2000];
        for b in 0..banks_8k {
            v[b * 0x2000] = b as u8;
        }
        v.into_boxed_slice()
    }

    /// 1 KiB CHR banks, same idea.
    fn synth_chr(banks_1k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_1k * 0x0400];
        for b in 0..banks_1k {
            v[b * 0x0400] = b as u8;
        }
        v.into_boxed_slice()
    }

    /// 128 KiB PRG (16 x 8 KiB banks), 64 KiB CHR-ROM, vertical header.
    fn fresh(a0: A0Source, legacy_prg: bool) -> Mrcm196 {
        Mrcm196::new(
            synth_prg(16),
            synth_chr(64),
            Mirroring::Vertical,
            0,
            a0,
            legacy_prg,
        )
        .unwrap()
    }

    // --- A0 rewiring: each submapper's register pair ------------------------

    #[test]
    fn submapper_1_moves_the_pair_to_a1() {
        let mut m = fresh(A0Source::ChipA1, false);
        // $8002 is the bank-data address: A1 = 1, which the clone feeds to the
        // MMC3's A0. $8000 stays the bank select.
        m.cpu_write(0x8000, 6); // select R6
        m.cpu_write(0x8002, 3); // R6 = 3 through the mirrored address
        assert_eq!(m.cpu_read(0x8000), 3, "R6 must be 3 after $8002");
        // The stock data address $8001 is the bank select under this wiring:
        // writing 7 there selects R7, so the next $8002 write lands in R7.
        m.cpu_write(0x8001, 7);
        m.cpu_write(0x8002, 4);
        assert_eq!(m.cpu_read(0xA000), 4, "R7 must be 4 after $8002");
        assert_eq!(
            m.cpu_read(0x8000),
            3,
            "R6 must be untouched by the R7 write"
        );
    }

    #[test]
    fn submapper_2_moves_the_pair_to_a2() {
        let mut m = fresh(A0Source::ChipA2, false);
        m.cpu_write(0x8000, 6); // select R6 (A2 = 0)
        m.cpu_write(0x8004, 3); // A2 = 1 -> bank data
        assert_eq!(m.cpu_read(0x8000), 3);
        // $8002 has A2 = 0, so it is another bank-select address, not data.
        m.cpu_write(0x8002, 7);
        m.cpu_write(0x8004, 5);
        assert_eq!(m.cpu_read(0xA000), 5, "R7 must be 5");
        assert_eq!(m.cpu_read(0x8000), 3, "R6 must be untouched");
    }

    #[test]
    fn submapper_0_heuristic_decode() {
        let mut m = fresh(A0Source::Heuristic, false);
        // $8000: A0 = 0 and A1-A3 = 0 -> the chip sees A0 = 0 (bank select).
        m.cpu_write(0x8000, 6);
        // $8002: A0 = 0, A1 = 1 -> the chip sees A0 = 1 (bank data).
        m.cpu_write(0x8002, 3);
        assert_eq!(m.cpu_read(0x8000), 3);
        // $8004: A0 = 0, A2 = 1 -> also bank data (the heuristic covers the A2
        // board as well). $8001 has A0 set, which the heuristic reads as
        // "A0 input low", so it is another bank select rather than data.
        m.cpu_write(0x8001, 4); // bank select: R4
        m.cpu_write(0x8004, 9); // bank data: R4 = 9
        assert_eq!(
            m.ppu_read(0x1800),
            9,
            "R4 must hold 9: $8004 is a bank-data address"
        );
        assert_eq!(m.cpu_read(0x8000), 3, "R6 must be untouched");
    }

    #[test]
    fn mirroring_register_follows_the_rewired_a0() {
        let mut m = fresh(A0Source::ChipA1, false);
        // $A000 (A1 = 0) is the mirroring register; $A002 (A1 = 1) is the
        // PRG-RAM protect register and must not change the layout.
        m.cpu_write(0xA002, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0xA000, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0xA000, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);

        let mut m2 = fresh(A0Source::ChipA2, false);
        m2.cpu_write(0xA004, 1); // protect register, not mirroring
        assert_eq!(m2.current_mirroring(), Mirroring::Vertical);
        m2.cpu_write(0xA000, 1);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
    }

    // --- 189-style PRG banking ---------------------------------------------

    #[test]
    fn submapper_3_starts_in_189_banking_with_bank_0() {
        let mut m = fresh(A0Source::ChipA1, true);
        assert!(m.uses_189_banking());
        // Bank 0 is the first 32 KiB: PRG 8 KiB banks 0..=3.
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xA000), 1);
        assert_eq!(m.cpu_read(0xC000), 2);
        assert_eq!(m.cpu_read(0xE000), 3);
    }

    #[test]
    fn submapper_3_bank_register_takes_the_upper_or_lower_nibble() {
        let mut m = fresh(A0Source::ChipA1, true);
        // 32 KiB bank 2 is 8 KiB banks 8..=11. $6000 with 2:
        // (2 & $0F) | (2 >> 4) = 2.
        m.cpu_write(0x6000, 0x02);
        assert_eq!(m.prg_bank_32k(), 2);
        assert_eq!(m.cpu_read(0x8000), 8);
        assert_eq!(m.cpu_read(0xA000), 9);
        assert_eq!(m.cpu_read(0xC000), 10);
        assert_eq!(m.cpu_read(0xE000), 11);
        // A data byte whose nibbles differ ORs them: $21 -> 3 -> banks 12..=15.
        m.cpu_write(0x5000, 0x21);
        assert_eq!(m.prg_bank_32k(), 3);
        assert_eq!(m.cpu_read(0x8000), 12);
        // Any write in the window answers, not just $6000-$7FFF, and $12 ORs
        // to the same 3.
        m.cpu_write(0x4100, 0x12);
        assert_eq!(m.prg_bank_32k(), 3);
        assert_eq!(m.cpu_read(0x8000), 12);
        // A byte with one nibble clear still selects: $01 keeps bank 0's
        // upper-nibble contribution out of the answer.
        m.cpu_write(0x4100, 0x01);
        assert_eq!(m.prg_bank_32k(), 1);
        assert_eq!(m.cpu_read(0x8000), 4);
    }

    #[test]
    fn submapper_0_starts_as_normal_mmc3_and_flips_on_a_6000_write() {
        let mut m = fresh(A0Source::Heuristic, false);
        assert!(!m.uses_189_banking());
        // Stock MMC3 power-on: R6 = R7 = 0, last bank fixed at $E000.
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xA000), 0);
        assert_eq!(m.cpu_read(0xC000), 14);
        assert_eq!(m.cpu_read(0xE000), 15);
        // A write below the trigger window does not flip the mode.
        m.cpu_write(0x4020, 0x02);
        assert!(!m.uses_189_banking());
        // Writing $6000-$7FFF flips it, and that same write latches its bank.
        // 32 KiB bank 2 is 8 KiB banks 8..=11.
        m.cpu_write(0x6000, 0x02);
        assert!(m.uses_189_banking());
        assert_eq!(m.prg_bank_32k(), 2);
        assert_eq!(m.cpu_read(0x8000), 8);
        assert_eq!(m.cpu_read(0xA000), 9);
        assert_eq!(m.cpu_read(0xC000), 10);
        assert_eq!(m.cpu_read(0xE000), 11);
    }

    #[test]
    fn submapper_1_does_not_flip_on_a_6000_write() {
        let mut m = fresh(A0Source::ChipA1, false);
        m.cpu_write(0x6000, 0x02);
        assert!(!m.uses_189_banking(), "only submapper 0 has the heuristic");
        assert_eq!(m.cpu_read(0x8000), 0);
    }

    #[test]
    fn thirty_two_kib_bank_wraps_modulo_the_image() {
        // A 96 KiB image (three 32 KiB banks), the way a smaller part in a
        // larger window behaves: the missing bank lines leave it mirrored.
        let mut m = Mrcm196::new(
            synth_prg(12),
            synth_chr(64),
            Mirroring::Vertical,
            0,
            A0Source::ChipA1,
            true,
        )
        .unwrap();
        m.cpu_write(0x6000, 0x0F); // bank 15 -> 15 % 3 = 0
        assert_eq!(m.prg_bank_32k(), 15);
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xE000), 3);
        m.cpu_write(0x6000, 0x04); // bank 4 -> 4 % 3 = 1
        assert_eq!(m.cpu_read(0x8000), 4);
        assert_eq!(m.cpu_read(0xE000), 7);
    }

    #[test]
    fn chr_and_irq_registers_keep_working_in_189_mode() {
        let mut m = fresh(A0Source::ChipA1, true);
        // CHR bank select through the rewired pair: R0 = 5, the even bank 4
        // at $0000 and bank 5 at $0400.
        m.cpu_write(0x6000, 0x01);
        m.cpu_write(0x8000, 0x00);
        m.cpu_write(0x8002, 0x05);
        assert_eq!(m.ppu_read(0x0000), 4);
        assert_eq!(m.ppu_read(0x0400), 5);
        // The MMC3's A12 counter is untouched by the PRG remap.
        m.cpu_write(0xC000, 3);
        m.cpu_write(0xC002, 0); // reload, through the mirrored A1 address
        m.cpu_write(0xE002, 0); // enable IRQs
        for _ in 0..5 {
            m.notify_a12(false);
            for _ in 0..4 {
                m.notify_cpu_cycle();
            }
            m.notify_a12(true);
        }
        assert!(m.irq_pending(), "the MMC3 A12 IRQ must still fire");
        // Acknowledge the way the MMC3 does: a write to $E000 (the chip's A0
        // input is low for both $E000 and $E001 under the A1 wiring).
        m.cpu_write(0xE000, 0);
        assert!(!m.irq_pending());
    }

    #[test]
    fn prg_ram_still_answers_behind_the_189_register() {
        let mut m = fresh(A0Source::ChipA1, true);
        m.cpu_write(0x6ABC, 0x5A);
        assert_eq!(m.cpu_read(0x6ABC), 0x5A, "WRAM write and read survive");
        // ...and the same write latched the bank from its data byte.
        assert_eq!(m.prg_bank_32k(), (0x5A & 0x0F) | (0x5A >> 4));
    }

    // --- Reset ---------------------------------------------------------------

    /// A console reset must not move the 32 KiB bank, nor the MMC3 state the
    /// 189 window leaves alone. Asserted through what the board drives — the
    /// PRG bytes the CPU fetches, the CHR byte the PPU fetches and the
    /// nametable mapping — not through the latch fields, so an internal
    /// rename or refactor cannot make this pass by accident. The 196 and 189
    /// pages state no reset action for this board, so the faithful behaviour
    /// is "nothing changes".
    #[test]
    fn reset_keeps_the_latched_32k_bank() {
        let mut m = fresh(A0Source::ChipA1, true);
        // 32 KiB bank 2 -> 8 KiB banks 8..=11 at $8000/$A000/$C000/$E000.
        m.cpu_write(0x6000, 0x02);
        // MMC3 state alongside it: horizontal mirroring through the A1 pair,
        // and R0 = 5 (2 KiB bank 4 at $0000).
        m.cpu_write(0xA000, 1);
        m.cpu_write(0x8000, 0x00);
        m.cpu_write(0x8002, 0x05);

        let before_prg = [
            m.cpu_read(0x8000),
            m.cpu_read(0xA000),
            m.cpu_read(0xC000),
            m.cpu_read(0xE000),
        ];
        let before_chr = m.ppu_read(0x0000);
        let before_nametable = m.nametable_address(0x2400);
        assert_eq!(before_prg, [8, 9, 10, 11], "the 32 KiB bank must be 2");
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);

        m.reset();

        assert_eq!(
            [
                m.cpu_read(0x8000),
                m.cpu_read(0xA000),
                m.cpu_read(0xC000),
                m.cpu_read(0xE000),
            ],
            before_prg,
            "a console reset must leave the latched 32 KiB bank in place"
        );
        assert_eq!(
            m.ppu_read(0x0000),
            before_chr,
            "a console reset must leave the MMC3 CHR bank register in place"
        );
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(
            m.nametable_address(0x2400),
            before_nametable,
            "a console reset must leave the mirroring in place"
        );
    }

    // --- Save state ---------------------------------------------------------

    #[test]
    fn save_state_round_trip() {
        let mut m = fresh(A0Source::Heuristic, false);
        m.cpu_write(0x8000, 6);
        m.cpu_write(0x8002, 3);
        m.cpu_write(0x6000, 0x05);
        m.cpu_write(0xC000, 0x10);
        let blob = m.save_state();
        // A fresh board of the same wiring, still in MMC3 mode: the load must
        // carry the 189 mode and bank across.
        let mut m2 = fresh(A0Source::Heuristic, false);
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.a0_source(), A0Source::Heuristic);
        assert!(m2.uses_189_banking());
        assert_eq!(m2.prg_bank_32k(), 5);
        assert_eq!(m2.cpu_read(0x8000), m.cpu_read(0x8000));
        assert_eq!(m2.cpu_read(0xE000), m.cpu_read(0xE000));
        assert_eq!(m2.save_state(), blob);
    }

    #[test]
    fn save_state_rejects_short_blobs_and_unknown_versions() {
        let m = fresh(A0Source::ChipA1, false);
        let blob = m.save_state();
        let mut m2 = fresh(A0Source::ChipA1, false);
        assert!(matches!(
            m2.load_state(&blob[..HEADER_LEN - 1]),
            Err(MapperError::WrongLength { .. })
        ));
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(matches!(
            m2.load_state(&bad),
            Err(MapperError::UnsupportedVersion(_))
        ));
        let mut bad_a0 = blob;
        bad_a0[1] = 9;
        assert!(matches!(
            m2.load_state(&bad_a0),
            Err(MapperError::Invalid(_))
        ));
    }

    /// The 189 register can only ever hold 0-15: every write in `$4020-$7FFF`
    /// latches `(value & $0F) | (value >> 4)`, whose maximum is 15. A blob that
    /// names a larger bank (bank 16 is a real bank on a 1 MiB image) restores a
    /// state no write sequence produces, so it must be refused whole.
    #[test]
    fn load_state_rejects_a_189_bank_the_write_path_cannot_latch() {
        // 128 x 8 KiB = 1 MiB = 32 x 32 KiB banks, so bank 16 exists on the
        // image and would be visible in the PRG window if it were accepted.
        let board = || {
            Mrcm196::new(
                synth_prg(128),
                synth_chr(64),
                Mirroring::Vertical,
                0,
                A0Source::ChipA1,
                true,
            )
            .unwrap()
        };
        let mut source = board();
        source.cpu_write(0x6000, 0x0F); // reachable: the top of the range
        let blob = source.save_state();

        let mut target = board();
        target.cpu_write(0x6000, 0x03); // 32 KiB bank 3 -> 8 KiB bank 12
        assert_eq!(target.cpu_read(0x8000), 12);

        let mut bad = blob.clone();
        bad[3] = 16;
        assert!(matches!(
            target.load_state(&bad),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(
            target.prg_bank_32k(),
            3,
            "a refused load must leave the 189 latch alone"
        );
        assert_eq!(
            target.cpu_read(0x8000),
            12,
            "a refused load must leave the PRG window alone"
        );

        // 15 is the largest reachable value and must still load.
        target.load_state(&blob).unwrap();
        assert_eq!(target.prg_bank_32k(), 15);
        assert_eq!(
            target.cpu_read(0x8000),
            60,
            "32 KiB bank 15 -> 8 KiB bank 60"
        );
    }

    /// Assert that `blob` is refused with `Invalid` and that the refusal left
    /// the board exactly as it was: same wrapper fields, same PRG window,
    /// and a save that still reproduces `before`.
    fn assert_refused_whole(m: &mut Mrcm196, blob: &[u8], what: &str) {
        let before = m.save_state();
        let window = m.cpu_read(0x8000);
        let fields = (m.a0_source(), m.uses_189_banking(), m.prg_bank_32k());
        assert!(
            matches!(m.load_state(blob), Err(MapperError::Invalid(_))),
            "{what}: must be refused as Invalid"
        );
        assert_eq!(
            (m.a0_source(), m.uses_189_banking(), m.prg_bank_32k()),
            fields,
            "{what}: a refused load must leave the wrapper fields alone"
        );
        assert_eq!(m.cpu_read(0x8000), window, "{what}: PRG window moved");
        assert_eq!(m.save_state(), before, "{what}: the board changed");
    }

    /// The `A0` wiring is the submapper, fixed at construction; no write
    /// changes it. A blob for another wiring is a different cartridge.
    #[test]
    fn load_state_refuses_another_boards_a0_wiring() {
        let source = fresh(A0Source::ChipA1, false);
        let blob = source.save_state();
        for target_a0 in [A0Source::ChipA2, A0Source::Heuristic] {
            let mut target = fresh(target_a0, false);
            target.cpu_write(0x8000, 6);
            target.cpu_write(
                if target_a0 == A0Source::ChipA2 {
                    0x8004
                } else {
                    0x8002
                },
                5,
            );
            assert_refused_whole(&mut target, &blob, "foreign A0 wiring");
            assert_eq!(target.a0_source(), target_a0);
        }
        // The same wiring loads.
        let mut same = fresh(A0Source::ChipA1, false);
        same.load_state(&blob).unwrap();
    }

    /// The 189-mode flag is a boolean byte: 0 and 1 only.
    #[test]
    fn load_state_refuses_a_non_boolean_189_flag() {
        let source = fresh(A0Source::Heuristic, false);
        let blob = source.save_state();
        for flag in [2u8, 0x80, 0xFF] {
            let mut bad = blob.clone();
            bad[2] = flag;
            let mut target = fresh(A0Source::Heuristic, false);
            assert_refused_whole(&mut target, &bad, "non-boolean 189 flag");
        }
    }

    /// Write-path check behind the refusal: `legacy_prg` is set only by the
    /// constructor (submapper 3, `ChipA1`) and by a `$6000-$7FFF` write on
    /// the heuristic board. On the `A2` board nothing in `$4020-$FFFF` turns
    /// it on, so a blob saying it is on is unreachable.
    #[test]
    fn load_state_refuses_189_mode_on_the_a2_board() {
        let mut a2 = fresh(A0Source::ChipA2, false);
        for addr in [0x4020u16, 0x5000, 0x6000, 0x7FFF, 0x8000, 0xE003] {
            a2.cpu_write(addr, 0x33);
        }
        assert!(!a2.uses_189_banking(), "no write enters 189 mode on A2");

        let mut blob = fresh(A0Source::ChipA2, false).save_state();
        blob[2] = 1;
        let mut target = fresh(A0Source::ChipA2, false);
        assert_refused_whole(&mut target, &blob, "189 mode on the A2 board");

        // The constructor refuses the same combination, so no board it builds
        // could save one.
        assert!(
            Mrcm196::new(
                synth_prg(16),
                synth_chr(64),
                Mirroring::Vertical,
                0,
                A0Source::ChipA2,
                true
            )
            .is_err()
        );
    }

    /// On the fixed `A1` wiring the mode is whatever the board was built
    /// with: submapper 1 never enters 189 mode, submapper 3 never leaves it.
    #[test]
    fn load_state_refuses_a_flipped_mode_on_the_a1_board() {
        let sub3 = fresh(A0Source::ChipA1, true).save_state();
        let mut sub1 = fresh(A0Source::ChipA1, false);
        assert_refused_whole(&mut sub1, &sub3, "submapper-3 state on submapper 1");

        let sub1_blob = fresh(A0Source::ChipA1, false).save_state();
        let mut sub3_board = fresh(A0Source::ChipA1, true);
        assert_refused_whole(
            &mut sub3_board,
            &sub1_blob,
            "submapper-1 state on submapper 3",
        );
    }

    /// Write-path check behind the refusal: the 189 latch is written only in
    /// 189 mode, and the mode never turns off, so with the mode off the latch
    /// is still its power-on 0 however many window writes the board saw.
    #[test]
    fn load_state_refuses_a_latched_bank_with_189_mode_off() {
        let mut sub1 = fresh(A0Source::ChipA1, false);
        for addr in [0x4020u16, 0x5000, 0x6000, 0x7FFF] {
            sub1.cpu_write(addr, 0x77);
        }
        assert_eq!(sub1.prg_bank_32k(), 0, "no latch outside 189 mode");

        let source = fresh(A0Source::Heuristic, false);
        let mut bad = source.save_state();
        bad[3] = 5;
        let mut target = fresh(A0Source::Heuristic, false);
        assert_refused_whole(&mut target, &bad, "bank with 189 mode off");

        // With the mode on, the same bank is a reachable state and loads.
        let mut good = source.save_state();
        good[2] = 1;
        good[3] = 5;
        target.load_state(&good).unwrap();
        assert_eq!(target.prg_bank_32k(), 5);
    }

    /// The module docs' disagreement sets, exhaustively: only `A0-A3` enter
    /// either decode, so the sixteen low nibbles cover every register address.
    #[test]
    fn heuristic_disagreement_sets_are_exact() {
        let heuristic = fresh(A0Source::Heuristic, false);
        let a1 = fresh(A0Source::ChipA1, false);
        let a2 = fresh(A0Source::ChipA2, false);
        let differ = |board: &Mrcm196| -> Vec<u16> {
            (0u16..16)
                .filter(|&n| {
                    let addr = 0x8000 | n;
                    heuristic.register_addr(addr) & 1 != board.register_addr(addr) & 1
                })
                .collect()
        };
        assert_eq!(differ(&a1), vec![0x3, 0x4, 0x7, 0x8, 0xB, 0xC, 0xF]);
        assert_eq!(differ(&a2), vec![0x2, 0x5, 0x7, 0x8, 0xA, 0xD, 0xF]);
        // $8004 (the review's example) is one of the A1 board's.
        assert!(differ(&a1).contains(&0x4));
        // And the pairs the docs say agree.
        for n in [0x0u16, 0x2] {
            assert_eq!(
                heuristic.register_addr(0x8000 | n),
                a1.register_addr(0x8000 | n)
            );
        }
        for n in [0x0u16, 0x4] {
            assert_eq!(
                heuristic.register_addr(0x8000 | n),
                a2.register_addr(0x8000 | n)
            );
        }
    }

    /// Only the `A1` wiring (submapper 3) may power on in 189-style banking;
    /// the parse arm builds exactly that, and the other two are refused.
    #[test]
    fn only_the_a1_wiring_powers_on_in_189_mode() {
        let build = |a0, legacy| {
            Mrcm196::new(
                synth_prg(16),
                synth_chr(64),
                Mirroring::Vertical,
                0,
                a0,
                legacy,
            )
        };
        assert!(build(A0Source::ChipA1, true).is_ok(), "submapper 3");
        assert!(matches!(
            build(A0Source::Heuristic, true),
            Err(MapperError::Invalid(_))
        ));
        assert!(matches!(
            build(A0Source::ChipA2, true),
            Err(MapperError::Invalid(_))
        ));
        for a0 in [A0Source::ChipA1, A0Source::ChipA2, A0Source::Heuristic] {
            assert!(build(a0, false).is_ok(), "{a0:?} in MMC3 mode");
        }
        // The parser's submapper-3 path is the one that is allowed.
        let mut rom = vec![0u8; 16 + 0x8000 + 0x2000];
        rom[..4].copy_from_slice(b"NES\x1A");
        rom[4] = 2;
        rom[5] = 1;
        rom[6] = 0x40; // mapper low nibble 4 ($C4 = 196)
        rom[7] = 0xC8; // mapper high nibble C, NES 2.0
        rom[8] = 0x30; // submapper 3
        let (_cart, m) = crate::parse(&rom).expect("submapper 3 parses");
        assert!(
            m.debug_info()
                .extra
                .iter()
                .any(|(k, v)| k == "PRG banking" && v.starts_with("189-style")),
            "submapper 3 powers on in 189 mode"
        );
    }

    // --- Delegation ---------------------------------------------------------

    #[test]
    fn debug_info_names_the_board_and_variant() {
        let m = fresh(A0Source::ChipA2, false);
        let info = m.debug_info();
        assert_eq!(info.mapper_id, 196);
        assert!(info.name.contains("MRCM"));
        assert!(
            info.extra
                .iter()
                .any(|(k, v)| k == "A0 input" && v.contains("A2")),
            "the debug view must name the wiring"
        );
    }

    /// In 189 mode the PRG rows must name the 32 KiB window the board maps,
    /// not the MMC3's R6 / R7 (which still latch but no longer drive PRG);
    /// in MMC3 mode the core's rows stay. CHR rows are the MMC3's either way.
    #[test]
    fn debug_info_reports_the_prg_banking_actually_in_force() {
        let mut mmc3 = fresh(A0Source::Heuristic, false);
        mmc3.cpu_write(0x8000, 6);
        mmc3.cpu_write(0x8002, 3);
        let info = mmc3.debug_info();
        assert!(
            info.prg_banks.iter().any(|(k, v)| k == "R6" && v == "0x03"),
            "MMC3 mode keeps the core's R6 row: {:?}",
            info.prg_banks
        );

        // 96 KiB image (three 32 KiB banks), so the latched and the wrapped
        // bank differ: latch 4 maps image bank 1.
        let mut m = Mrcm196::new(
            synth_prg(12),
            synth_chr(64),
            Mirroring::Vertical,
            0,
            A0Source::ChipA1,
            true,
        )
        .unwrap();
        m.cpu_write(0x8000, 6);
        m.cpu_write(0x8002, 3); // R6 latches but does not drive PRG
        m.cpu_write(0x6000, 0x04);
        assert_eq!(m.cpu_read(0x8000), 4, "image bank 1 = 8 KiB bank 4");
        let info = m.debug_info();
        assert_eq!(
            info.prg_banks,
            vec![(
                "$8000-$FFFF".into(),
                "189-style 32K bank 0x04 (image bank 0x01)".into()
            )],
            "189 mode reports only the 32 KiB window"
        );
        assert!(
            info.chr_banks.iter().any(|(k, _)| k == "R0"),
            "CHR is still the MMC3's: {:?}",
            info.chr_banks
        );
    }

    #[test]
    fn prg_rom_buffer_is_the_live_image() {
        let mut m = fresh(A0Source::ChipA1, false);
        m.debug_prg_rom_mut().unwrap()[0] = 0x77;
        assert_eq!(m.cpu_read(0x8000), 0x77, "the edit reaches the CPU read");
    }
}
