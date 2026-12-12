//! Read-only debug snapshots for the frontend's egui debugger UI.
//!
//! Plain-data structs the UI can hold for the lifetime of a frame
//! without borrowing into the emulator. The accessors on [`crate::Nes`]
//! produce these once per visible frame at 60 Hz; a few KiB of cloning
//! is cheap compared to actually running a frame.
//!
//! Determinism contract: opening the debugger must NOT alter the
//! emulator's deterministic state. Every method in this module is
//! read-only.

pub use rustynes_mappers::MapperDebugInfo;

/// Snapshot of CPU register file.
#[derive(Debug, Clone)]
pub struct CpuDebugView {
    /// Accumulator.
    pub a: u8,
    /// X index register.
    pub x: u8,
    /// Y index register.
    pub y: u8,
    /// Stack pointer.
    pub s: u8,
    /// Program counter.
    pub pc: u16,
    /// Raw status flags.
    pub p: u8,
    /// `true` when the CPU is jammed (illegal halt opcode).
    pub jammed: bool,
    /// Cumulative CPU cycle count.
    pub cycles: u64,
}

/// Snapshot of PPU state.
#[derive(Debug, Clone)]
pub struct PpuDebugView {
    /// Current dot (0..=340).
    pub dot: u16,
    /// Current scanline.
    pub scanline: i16,
    /// Current frame count.
    pub frame: u64,
    /// PPUCTRL ($2000) snapshot.
    pub ctrl: u8,
    /// PPUMASK ($2001) snapshot.
    pub mask: u8,
    /// PPUSTATUS ($2002) snapshot.
    pub status: u8,
    /// OAMADDR ($2003) snapshot.
    pub oam_addr: u8,
    /// Loopy `v` register.
    pub v: u16,
    /// Loopy `t` register.
    pub t: u16,
    /// Fine X scroll.
    pub fine_x: u8,
    /// Write toggle (`w`).
    pub w_toggle: bool,
    /// 8x16 sprites enabled.
    pub sprite_size_16: bool,
    /// Background pattern table base (0 or 0x1000).
    pub bg_pattern_base: u16,
    /// Sprite pattern table base (0 or 0x1000).
    pub sprite_pattern_base: u16,
    /// NMI line currently asserted.
    pub nmi_line: bool,
}

/// Snapshot of APU channel outputs and frame counter.
#[derive(Debug, Clone)]
pub struct ApuDebugView {
    /// Pulse 1 raw output (0..=15).
    pub pulse1: u8,
    /// Pulse 2 raw output (0..=15).
    pub pulse2: u8,
    /// Triangle raw output (0..=15).
    pub triangle: u8,
    /// Noise raw output (0..=15).
    pub noise: u8,
    /// DMC output (0..=127).
    pub dmc: u8,
    /// v2.1.6 "Expansion Audio" — the most recent RAW on-cart expansion-audio
    /// sample (VRC6/VRC7/FDS/MMC5/Namco 163/Sunsoft 5B), pre-UI-gain. `0.0`
    /// when the board has no expansion audio. A read-only display tap for the
    /// frontend Audio Mixer expansion oscilloscope / VU meter; sampling it does
    /// not perturb the deterministic mix.
    pub external: f32,
    /// Frame counter IRQ pending.
    pub frame_irq: bool,
    /// DMC IRQ pending.
    pub dmc_irq: bool,
}

/// v3.7.4 DB-1 — the DMC channel's internals: the output unit, the sample
/// buffer, the memory reader and the DMA request (nesdev *APU DMC*).
///
/// Every field is read through a `const` getter; taking the view changes no
/// state, so the determinism contract holds with any debugger surface open.
/// Taken by [`crate::Nes::dmc_snapshot`]; a separate view rather than a field
/// of [`ApuDebugView`], so that struct is unchanged. `#[non_exhaustive]`, so
/// a later field is not a breaking change.
// Four bools: silence, DMA pending, IRQ enable and loop are four distinct
// hardware flags and the view exists to name them, so a bitfield would hide
// exactly what it is for.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct DmcDebugView {
    /// The output unit's shift register; bit 0 is the next delta applied to
    /// the DAC.
    pub shift_register: u8,
    /// Bits left in the output cycle (`0..=8`); at 0 the output unit reloads
    /// from the sample buffer.
    pub bits_remaining: u8,
    /// The output unit's silence flag (the buffer was empty when the current
    /// output cycle began, so the DAC is held).
    pub silence: bool,
    /// The sample buffer, `None` when empty.
    pub sample_buffer: Option<u8>,
    /// The memory reader's current address (the next byte a DMA fetches).
    pub current_addr: u16,
    /// The memory reader's bytes-remaining counter (`$4015` bit 4 reads
    /// `bytes_remaining > 0`).
    pub bytes_remaining: u16,
    /// A DMC DMA request is raised and waiting for the bus to halt the CPU.
    pub dma_pending: bool,
    /// The 7-bit output level (`$4011`, then the output unit's +2 / -2 steps).
    pub dac: u8,
    /// `$4010` bit 7, IRQ enable.
    pub irq_enable: bool,
    /// `$4010` bit 6, loop.
    pub loop_flag: bool,
}

/// v3.7.4 DB-5 — the serial interface of one standard controller (nesdev
/// *Standard controller*, *Controller reading*).
///
/// The 4021 shift register loads the eight buttons while the strobe (`$4016`
/// bit 0, OUT0) is high and shifts one bit out per read once it is low; after
/// eight reads it reads 1s. `RustyNES` advances the register on the clock edge
/// that ENDS a read, so a read leaves a shift owed, which `pending_shift`
/// shows and the next read applies first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ControllerDebugView {
    /// The buttons the frontend holds, in report order (bit 0 = A, 1 = B,
    /// 2 = Select, 3 = Start, 4 = Up, 5 = Down, 6 = Left, 7 = Right).
    pub buttons: u8,
    /// The strobe latch, the last bit 0 written to `$4016`. While high, every
    /// read returns the A button and the register keeps reloading.
    pub strobe: bool,
    /// The shift register; bit 0 is the bit the next read returns once any
    /// owed shift is applied.
    pub shift_register: u8,
    /// A shift is owed to the end of the previous read run.
    pub pending_shift: bool,
    /// The bit the next read of this port returns (bit 0 only; the open-bus
    /// upper bits are the bus's, not the controller's).
    pub next_bit: u8,
}

/// Snapshot of mapper state — alias for [`rustynes_mappers::MapperDebugInfo`].
pub type MapperDebugView = MapperDebugInfo;

/// v3.7.0 (`T-HACK-BPS-RECORDER`, live ROM writes) — which ROM section of the
/// cartridge image a debugger ROM read or write addresses.
///
/// Offsets within a section are the image's: PRG byte 0 is the first byte
/// after the iNES header (and any trainer), CHR byte 0 the first byte after
/// PRG-ROM. They are NOT CPU or PPU addresses, so a byte has one offset
/// whatever bank currently maps it, which is what a patch file records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RomSpace {
    /// PRG-ROM, the program (read by the CPU at `$8000-$FFFF` through the
    /// mapper's PRG banking).
    Prg,
    /// CHR-ROM, the pattern tables (read by the PPU at `$0000-$1FFF` through
    /// the mapper's CHR banking).
    Chr,
}

impl RomSpace {
    /// `"PRG"` or `"CHR"`, for messages.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Prg => "PRG",
            Self::Chr => "CHR",
        }
    }
}

/// Why a debugger ROM write (`Nes::debug_poke_rom`) changed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RomWriteError {
    /// The loaded board does not offer that ROM section as a plain buffer in
    /// image order: a CHR-RAM board's CHR, a self-flashable board's PRG, a
    /// copier's DRAM, an FDS disk or an NSF (see
    /// `Mapper::debug_prg_rom_mut`).
    Unsupported(RomSpace),
    /// The offset is past the section's end.
    OutOfRange {
        /// The section.
        space: RomSpace,
        /// The offset asked for.
        offset: usize,
        /// The section's length.
        len: usize,
    },
}

impl core::fmt::Display for RomWriteError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unsupported(space) => write!(
                f,
                "this board's {} is not ROM the debugger can edit",
                space.label()
            ),
            Self::OutOfRange { space, offset, len } => write!(
                f,
                "{} offset {offset:#x} is past its {len:#x} bytes",
                space.label()
            ),
        }
    }
}
