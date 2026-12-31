//! `Cartridge` value type and supporting enums plus the `RomError` returned
//! by [`crate::parse`].
//!
//! The shape of the public type follows `docs/cartridge-format.md` §Public API
//! and `docs/mappers.md` §Interfaces.

use crate::header::{ExpansionDevice, VsHardwareType};
use alloc::{boxed::Box, string::String, vec::Vec};
use thiserror::Error;

/// Nametable mirroring layout selected by the cartridge wiring.
///
/// Per `docs/mappers.md` §Mirroring, this is *initial* mirroring for any
/// non-trivial mapper; mappers that expose runtime mirroring control will
/// override this from their internal state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Mirroring {
    /// Horizontal arrangement (vertical mirroring on the address line).
    Horizontal,
    /// Vertical arrangement (horizontal mirroring on the address line).
    Vertical,
    /// Both nametables fetch from physical bank A.
    SingleScreenA,
    /// Both nametables fetch from physical bank B.
    SingleScreenB,
    /// Four-screen mode: cartridge supplies extra 2 KiB VRAM.
    FourScreen,
    /// Mapper supplies a runtime mirroring table; defer to the mapper.
    MapperControlled,
}

impl Mirroring {
    /// This arrangement on a board with 2 KiB of nametable RAM (v3.8.0): what the
    /// header asks for, and Vertical where it asks for four screens the board
    /// does not have. Vertical is what [`Self::physical_bank`] already gave; a
    /// board that kept the flag also reported four screens, and an MMC3 built
    /// with it ignores `$A000`.
    #[must_use]
    pub(crate) const fn two_screen(self) -> Self {
        match self {
            Self::FourScreen | Self::MapperControlled => Self::Vertical,
            other => other,
        }
    }

    /// Four screens' worth of nametable memory with the picture of a board that had
    /// two: `vram`, its 2 KiB, laid out as this arrangement showed it.
    ///
    /// For a save state from before the header of its cartridge said four screens
    /// (v3.8.2, `T-GAMEDB-MIRRORING-206`). What such a game wrote to the two
    /// missing pages went into the others and is not in the state. This is what
    /// the player saw as they saved, and it is right again wherever the game has
    /// drawn since.
    pub(crate) fn as_four_screens(self, vram: &[u8; 0x800]) -> Vec<u8> {
        (0..4)
            .flat_map(|table| {
                let at = self.physical_bank(table) * 0x400;
                &vram[at..at + 0x400]
            })
            .copied()
            .collect()
    }

    /// Resolve a logical nametable index (0..=3, in `$2000` / `$2400` /
    /// `$2800` / `$2C00` order) to a 2 KiB-VRAM physical bank index (0 or 1)
    /// under this mirroring mode. Used by every mapper's `nametable_offset`
    /// helper to keep the mirroring table in one place.
    #[must_use]
    pub const fn physical_bank(self, logical_table: u8) -> usize {
        match self {
            // Horizontal arrangement: tables 0/1 -> bank 0, 2/3 -> bank 1.
            Self::Horizontal => (logical_table >> 1) as usize & 1,
            // Vertical arrangement: tables 0/2 -> bank 0, 1/3 -> bank 1.
            // Also the fallback for FourScreen / MapperControlled headers
            // that show up on mappers that don't actually support those.
            Self::Vertical | Self::FourScreen | Self::MapperControlled => {
                logical_table as usize & 1
            }
            // Single-screen: every logical table aliases to one physical bank.
            Self::SingleScreenA => 0,
            Self::SingleScreenB => 1,
        }
    }
}

/// Region governing CPU/PPU dividers, scanline counts, audio rate tables.
///
/// Mirrors `rustynes_core::Region` but lives in `rustynes-mappers` so the cartridge can
/// surface region from the NES 2.0 header without depending on `rustynes-core`.
/// `rustynes-core` re-exports a public alias so callers see one type.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Region {
    /// NTSC (Japan, North America, Australia). 60 Hz, 262 scanlines.
    Ntsc,
    /// PAL (Europe). 50 Hz, 312 scanlines.
    Pal,
    /// Multi-region: cartridge runs on either NTSC or PAL hardware.
    Multi,
    /// Dendy (Russian PAL famiclone). 50 Hz, PAL pixel clock + NTSC PPU layout.
    Dendy,
}

/// Console type from NES 2.0 header byte 7 (bits 0-1).
///
/// iNES 1.0 cartridges always parse as [`ConsoleType::Nes`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ConsoleType {
    /// Standard NES / Famicom.
    Nes,
    /// Nintendo Vs. System arcade hardware.
    VsSystem,
    /// Nintendo PlayChoice-10 arcade hardware.
    Playchoice10,
    /// Extended console family (see NES 2.0 byte 13 for the specific variant).
    Extended,
}

/// Hardware RGB palette selected by a Vs. System / PlayChoice-10 PPU.
///
/// This mirrors `rustynes_ppu::PpuPalette` but lives in `rustynes-mappers` so the
/// cartridge layer can surface the resolved palette from the NES 2.0 header
/// without a dependency on `rustynes-ppu` (the workspace edge is `rustynes-ppu ->
/// rustynes-mappers`, never the reverse). `rustynes-core` maps this to the PPU enum.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Default)]
pub enum VsPpuPalette {
    /// Standard 2C02 composite palette (default NES/Famicom; never a Vs. PPU).
    #[default]
    Composite2C02,
    /// 2C03 RGB PPU.
    Rgb2C03,
    /// RP2C04-0001 RGB PPU.
    Rgb2C04_0001,
    /// RP2C04-0002 RGB PPU.
    Rgb2C04_0002,
    /// RP2C04-0003 RGB PPU.
    Rgb2C04_0003,
    /// RP2C04-0004 RGB PPU.
    Rgb2C04_0004,
    /// 2C05 RGB PPU (shares the 2C03 master palette; adds register quirks).
    Rgb2C05,
}

/// Vs. System PPU type from NES 2.0 header byte 13 low nibble.
///
/// Only meaningful when the console type (byte 7) is [`ConsoleType::VsSystem`];
/// otherwise [`VsPpuType::None`]. Per nesdev "NES 2.0" §Vs. System Type and
/// "PPU registers" §2C05 identifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Default)]
pub enum VsPpuType {
    /// Not a Vs. System cart (the default for NES/Famicom + PlayChoice-10).
    #[default]
    None,
    /// `$0`: any RP2C03/RC2C03 variant.
    Rp2C03,
    /// `$2`: RP2C04-0001.
    Rp2C04_0001,
    /// `$3`: RP2C04-0002.
    Rp2C04_0002,
    /// `$4`: RP2C04-0003.
    Rp2C04_0003,
    /// `$5`: RP2C04-0004.
    Rp2C04_0004,
    /// `$8`: RC2C05-01 (signature unknown; the sole known game does not check
    /// `$2002`).
    Rc2C05_01,
    /// `$9`: RC2C05-02 (`$2002 AND $3F = $3D`).
    Rc2C05_02,
    /// `$A`: RC2C05-03 (`$2002 AND $1F = $1C`).
    Rc2C05_03,
    /// `$B`: RC2C05-04 (`$2002 AND $1F = $1B`).
    Rc2C05_04,
}

impl VsPpuType {
    /// Decode the NES 2.0 byte-13 low nibble into a Vs. PPU type. Reserved /
    /// unknown nibbles fall back to [`VsPpuType::Rp2C03`] (the most common RGB
    /// PPU), matching how most emulators treat unspecified Vs. carts.
    #[must_use]
    pub const fn from_byte13_low_nibble(nibble: u8) -> Self {
        match Self::try_from_byte13_low_nibble(nibble & 0x0F) {
            Some(ppu) => ppu,
            None => Self::Rp2C03,
        }
    }

    /// The Vs. PPU type a byte-13 low nibble names, or `None` where the NES 2.0
    /// page has "reserved": `$1`, `$6`, `$7` and `$C`-`$F`.
    ///
    /// For a caller that asks for a chip by number and must not get another one,
    /// such as the golden exporter's `--vs`.
    #[must_use]
    pub const fn try_from_byte13_low_nibble(nibble: u8) -> Option<Self> {
        Some(match nibble {
            // Any RP2C03/RC2C03 variant.
            0x0 => Self::Rp2C03,
            0x2 => Self::Rp2C04_0001,
            0x3 => Self::Rp2C04_0002,
            0x4 => Self::Rp2C04_0003,
            0x5 => Self::Rp2C04_0004,
            0x8 => Self::Rc2C05_01,
            0x9 => Self::Rc2C05_02,
            0xA => Self::Rc2C05_03,
            0xB => Self::Rc2C05_04,
            _ => return None,
        })
    }

    /// Resolve to the output palette.
    #[must_use]
    pub const fn ppu_palette(self) -> VsPpuPalette {
        match self {
            Self::None => VsPpuPalette::Composite2C02,
            Self::Rp2C03 => VsPpuPalette::Rgb2C03,
            Self::Rp2C04_0001 => VsPpuPalette::Rgb2C04_0001,
            Self::Rp2C04_0002 => VsPpuPalette::Rgb2C04_0002,
            Self::Rp2C04_0003 => VsPpuPalette::Rgb2C04_0003,
            Self::Rp2C04_0004 => VsPpuPalette::Rgb2C04_0004,
            // All 2C05 variants share the 2C03 master palette.
            Self::Rc2C05_01 | Self::Rc2C05_02 | Self::Rc2C05_03 | Self::Rc2C05_04 => {
                VsPpuPalette::Rgb2C05
            }
        }
    }

    /// True for the 2C05 series ($2000/$2001 swap + $2002 identifier).
    #[must_use]
    pub const fn is_2c05(self) -> bool {
        matches!(
            self,
            Self::Rc2C05_01 | Self::Rc2C05_02 | Self::Rc2C05_03 | Self::Rc2C05_04
        )
    }

    /// The byte returned in the low 5 bits of `$2002` on a 2C05 (0 otherwise).
    ///
    /// The 2C05-01 signature is unknown (the only known game, Ninja
    /// Jajamaru-kun, never reads it), so it returns 0.
    #[must_use]
    pub const fn ppu_2c05_id(self) -> u8 {
        match self {
            Self::Rc2C05_02 => 0x3D,
            Self::Rc2C05_03 => 0x1C,
            Self::Rc2C05_04 => 0x1B,
            // 2C05-01 signature unknown -> 0; non-2C05 -> 0.
            _ => 0x00,
        }
    }
}

/// Errors returned by [`crate::parse`].
///
/// Marked `#[non_exhaustive]` so new variants can be added without breaking
/// downstream `match` arms.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum RomError {
    /// File ended before the header / declared sections finished loading.
    #[error("rom is truncated: needed at least {needed} bytes, got {got}")]
    Truncated {
        /// Minimum number of bytes required to satisfy the header.
        needed: usize,
        /// Number of bytes actually present.
        got: usize,
    },

    /// Magic bytes did not match `"NES\x1A"`.
    #[error("rom magic bytes do not match \"NES\\x1A\"")]
    BadMagic,

    /// The file is a Famicom Disk System disk image (fwNES `"FDS\x1A"` header
    /// or a raw `"*NINTENDO-HVC*"` disk side), handed to the CARTRIDGE parser.
    /// FDS is supported since v2.2.0, but as a separate sub-platform: a disk
    /// loads through `rustynes_core::Nes::from_disk` together with the
    /// `disksys.rom` BIOS, which the desktop and web frontends do. It is
    /// detected here so a host without that path (the mobile apps, which load
    /// iNES / NES 2.0 only) shows a clear message instead of a generic
    /// bad-magic error. Until v2.7.5 the message still said FDS was "planned
    /// for v2.2.0" (core audit §4.7).
    #[error(
        "this is a Famicom Disk System disk image; it loads through the disk loader with a \
         disksys.rom BIOS, not as a cartridge"
    )]
    FdsUnsupported,

    /// Mapper id is outside the coverage matrix for this build.
    #[error("mapper {0} is not yet implemented")]
    UnsupportedMapper(u16),

    /// The header parsed but encoded an internally inconsistent configuration
    /// (e.g., trainer flag set on a NES 2.0 ROM that has no trainer bytes).
    #[error("rom configuration is invalid: {0}")]
    InvalidConfig(String),
}

/// Concrete iNES / NES 2.0 cartridge value.
///
/// `prg_rom` and `chr_rom` are read-only ROM banks. `prg_ram_size` and
/// `chr_ram_size` are *requested* sizes; mapper implementations allocate the
/// matching RAM buffers in their constructors.
///
/// Field set follows `docs/cartridge-format.md` §Public API. `mapper` (the
/// boxed `dyn Mapper` from `docs/mappers.md`) is constructed by
/// [`crate::parse`] and stored on the cartridge separately from this metadata
/// header so the metadata is cheap to clone.
///
/// `#[non_exhaustive]` since v3.0.0 (T-API-EXTENSIBLE): outside this crate a
/// cartridge comes from [`crate::parse`] (or the other loaders), or from
/// [`Cartridge::synthetic`] for a device with no cartridge header; set the
/// public fields that differ afterwards. A later header field is then not a
/// break, as `nametable_wiring_bits` was at v2.9.9.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // header flags map 1:1 to NES 2.0 bits
#[non_exhaustive]
pub struct Cartridge {
    /// PRG-ROM bytes. Length is a multiple of 16 KiB for standard sizes; may
    /// be irregular when the NES 2.0 exponent-multiplier encoding is used.
    pub prg_rom: Box<[u8]>,
    /// CHR-ROM bytes. Empty when the cartridge uses CHR-RAM (length 0).
    pub chr_rom: Box<[u8]>,
    /// 12-bit mapper id (iNES 1.0 only uses the low 8 bits).
    pub mapper_id: u16,
    /// 4-bit submapper id (NES 2.0 only; always 0 for iNES 1.0).
    pub submapper: u8,
    /// Initial mirroring as selected by the header.
    pub mirroring: Mirroring,
    /// Region from NES 2.0 byte 12; defaults to [`Region::Ntsc`] for iNES 1.0.
    pub region: Region,
    /// Console type from NES 2.0 byte 7; always [`ConsoleType::Nes`] for iNES 1.0.
    pub console_type: ConsoleType,
    /// Vs. System PPU type from NES 2.0 byte 13 (low nibble), valid only when
    /// `console_type == ConsoleType::VsSystem`; [`VsPpuType::None`] otherwise.
    pub vs_ppu_type: VsPpuType,
    /// True when the header marks a Vs. `DualSystem` board (NES 2.0 byte-13
    /// high nibble = Vs. hardware type 5/6). Detection only; the two-CPU/two-PPU
    /// emulation is a documented v2.0 deferral.
    pub vs_dual_system: bool,
    /// The Vs. hardware type of NES 2.0 byte 13's high nibble, `Some` exactly when the
    /// header is NES 2.0 and calls the console a Vs. System: which cabinet, and which
    /// protection chip the game has beside its PPU. v3.8.4.
    pub vs_hardware_type: Option<VsHardwareType>,
    /// What the header says is plugged in beside or instead of the pads (NES 2.0 byte 15;
    /// [`ExpansionDevice::Unspecified`] for iNES 1.0, which has no such field). v3.8.4.
    pub default_expansion_device: ExpansionDevice,
    /// True when the header names the EPSM (Expansion Port Sound Module): a
    /// valid NES 2.0 header with console type 3 (extended) in byte 7 bits
    /// 0-1 and extended console type `$4` in byte 13's low nibble
    /// (`docs/epsm.md`, "Header and attachment"). The EPSM is console-side
    /// hardware, so this only tells the bus to attach the chip; no mapper
    /// reads it. An iNES 1.0 header never sets it, whatever byte 7 holds.
    pub epsm: bool,
    /// Requested PRG-RAM size in bytes.
    pub prg_ram_size: u32,
    /// How much of [`Self::prg_ram_size`] the header says keeps its contents (NES 2.0 byte
    /// 10's high nibble; 0 for iNES 1.0, which has no such field). v3.8.3.
    pub prg_nvram_size: u32,
    /// CHR-RAM the header calls non-volatile, beside [`Self::chr_ram_size`]; 0 for iNES 1.0.
    pub chr_nvram_size: u32,
    /// Requested CHR-RAM size in bytes (0 if the cart ships with CHR-ROM only).
    pub chr_ram_size: u32,
    /// True if the cartridge has non-volatile save data: battery-backed
    /// PRG-RAM per the header, or (v2.9.6) a self-flashable board's flash
    /// (mappers 30 and 111), set by the loader whatever the header's bit says.
    pub has_battery: bool,
    /// True if a 512-byte trainer was present in the file (loaded at $7000-$71FF).
    pub has_trainer: bool,
    /// True if the file format is NES 2.0 (vs. iNES 1.0).
    pub is_nes2: bool,
    /// The raw iNES byte-6 nametable bits, `byte6 & 0x09` (bit 3 four-screen,
    /// bit 0 the arrangement bit), before [`Self::mirroring`] folds them.
    /// Mappers 30 (UNROM 512) and 218 (Magic Floor) wire CIRAM from these
    /// bits directly, so two headers that both say `FourScreen` can build
    /// different machines; v2.9.9 carries the bits so the movie and netplay
    /// board check can tell them apart (core re-audit NC-10). Zero for
    /// formats without an iNES header (FDS, NSF).
    pub nametable_wiring_bits: u8,
}

impl Cartridge {
    /// v3.0.0 — metadata for a machine whose program does not come from a
    /// cartridge header (the FDS, an NSF player): empty PRG/CHR-ROM, NTSC,
    /// horizontal mirroring, a stock NES, no battery, trainer or NES 2.0
    /// header, and the given mapper id and RAM sizes. The bus consults little
    /// of it for such a machine; the device owns its own storage. Set any
    /// field that differs after construction.
    #[must_use]
    pub fn synthetic(mapper_id: u16, prg_ram_size: u32, chr_ram_size: u32) -> Self {
        Self {
            prg_rom: Box::default(),
            chr_rom: Box::default(),
            mapper_id,
            submapper: 0,
            mirroring: Mirroring::Horizontal,
            region: Region::Ntsc,
            console_type: ConsoleType::Nes,
            vs_ppu_type: VsPpuType::None,
            vs_dual_system: false,
            vs_hardware_type: None,
            default_expansion_device: ExpansionDevice::Unspecified,
            epsm: false,
            prg_ram_size,
            prg_nvram_size: 0,
            chr_nvram_size: 0,
            chr_ram_size,
            has_battery: false,
            has_trainer: false,
            is_nes2: false,
            nametable_wiring_bits: 0,
        }
    }

    /// Returns `true` when this cartridge ships PRG-ROM only (no CHR-ROM bank).
    #[must_use]
    pub fn uses_chr_ram(&self) -> bool {
        self.chr_rom.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vs_ppu_type_decodes_byte13_nibble() {
        assert_eq!(VsPpuType::from_byte13_low_nibble(0x0), VsPpuType::Rp2C03);
        assert_eq!(
            VsPpuType::from_byte13_low_nibble(0x2),
            VsPpuType::Rp2C04_0001
        );
        assert_eq!(
            VsPpuType::from_byte13_low_nibble(0x3),
            VsPpuType::Rp2C04_0002
        );
        assert_eq!(
            VsPpuType::from_byte13_low_nibble(0x4),
            VsPpuType::Rp2C04_0003
        );
        assert_eq!(
            VsPpuType::from_byte13_low_nibble(0x5),
            VsPpuType::Rp2C04_0004
        );
        assert_eq!(VsPpuType::from_byte13_low_nibble(0x8), VsPpuType::Rc2C05_01);
        assert_eq!(VsPpuType::from_byte13_low_nibble(0x9), VsPpuType::Rc2C05_02);
        assert_eq!(VsPpuType::from_byte13_low_nibble(0xA), VsPpuType::Rc2C05_03);
        assert_eq!(VsPpuType::from_byte13_low_nibble(0xB), VsPpuType::Rc2C05_04);
        // Reserved nibbles fall back to a 2C03.
        assert_eq!(VsPpuType::from_byte13_low_nibble(0x1), VsPpuType::Rp2C03);
        assert_eq!(VsPpuType::from_byte13_low_nibble(0xF), VsPpuType::Rp2C03);
        // Asked for by number, those are no chip at all.
        for nibble in 0..=0xFFu8 {
            let named = VsPpuType::try_from_byte13_low_nibble(nibble);
            if matches!(nibble, 0 | 2..=5 | 8..=0xB) {
                assert_eq!(named, Some(VsPpuType::from_byte13_low_nibble(nibble)));
            } else {
                assert_eq!(named, None, "{nibble:#x}");
            }
        }
    }

    #[test]
    fn vs_ppu_type_resolves_palette_and_quirks() {
        assert_eq!(VsPpuType::None.ppu_palette(), VsPpuPalette::Composite2C02);
        assert!(!VsPpuType::None.is_2c05());
        assert_eq!(VsPpuType::Rp2C03.ppu_palette(), VsPpuPalette::Rgb2C03);
        assert!(!VsPpuType::Rp2C03.is_2c05());
        assert_eq!(
            VsPpuType::Rp2C04_0002.ppu_palette(),
            VsPpuPalette::Rgb2C04_0002
        );
        // All 2C05 variants share the 2C03 palette and are 2C05.
        for t in [
            VsPpuType::Rc2C05_01,
            VsPpuType::Rc2C05_02,
            VsPpuType::Rc2C05_03,
            VsPpuType::Rc2C05_04,
        ] {
            assert_eq!(t.ppu_palette(), VsPpuPalette::Rgb2C05);
            assert!(t.is_2c05());
        }
    }

    #[test]
    fn vs_2c05_signature_ids_match_nesdev() {
        assert_eq!(VsPpuType::Rc2C05_01.ppu_2c05_id(), 0x00); // unknown
        assert_eq!(VsPpuType::Rc2C05_02.ppu_2c05_id(), 0x3D);
        assert_eq!(VsPpuType::Rc2C05_03.ppu_2c05_id(), 0x1C);
        assert_eq!(VsPpuType::Rc2C05_04.ppu_2c05_id(), 0x1B);
        // Non-2C05 PPUs report no id.
        assert_eq!(VsPpuType::Rp2C03.ppu_2c05_id(), 0x00);
        assert_eq!(VsPpuType::None.ppu_2c05_id(), 0x00);
    }
}
