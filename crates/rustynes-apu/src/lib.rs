//! Cycle-accurate Ricoh 2A03 APU implementation.
//!
//! See `docs/apu-2a03.md` for the implementation spec and
//! `ref-docs/research-report.md` §APU for the source material.
//!
//! Five-channel APU (pulse 1, pulse 2, triangle, noise, DMC) with the
//! lookup-table non-linear mixer, analog highpass / lowpass filter chain,
//! frame counter (4-step + 5-step modes with the documented IRQ flag),
//! band-limited synthesis at host sample rate, and DMC sample DMA. The
//! bus-side DMC DMA scheduling lives in `rustynes-core::SystemBus`.

#![no_std]
// The chip stack carries no `unsafe`; `forbid` makes that a compile-time
// guarantee rather than an observation (core audit section 2.1). The FFI
// and platform `unsafe` lives in the frontend, cheevos and mobile crates.
#![forbid(unsafe_code)]
#![warn(missing_docs)]
// The APU is full of orthogonal hardware-latch booleans that map directly to
// real chip state; collapsing into enums obscures the model.
#![allow(clippy::struct_excessive_bools)]
// Many small mutator helpers are pure register-bit unpackers; the pedantic
// `const fn` lint generates a wave of suggestions that don't change behavior.
// We accept the lint at module level rather than salt every method.
#![allow(clippy::missing_const_for_fn)]
// Floating-point exact comparisons (`x == 0.0`, `phase >= 1.0`) are deliberate
// initial-state checks against zero; using `EPSILON` is the wrong tool for
// the test ROM coverage we're targeting.
#![allow(clippy::float_cmp, clippy::while_float)]
// "NESdev" is a proper noun, not a code identifier.
#![allow(clippy::doc_markdown)]
// Match arms collapse only sometimes; we keep them split for readability
// because the address ranges document the register layout.
#![allow(clippy::match_same_arms)]
// Performance-sensitive math wants explicit FMA / no-FMA control.  The
// pedantic `suboptimal_flops` lint suggests `mul_add` which has different
// rounding properties — we don't accept that for a deterministic build.
#![allow(clippy::suboptimal_flops)]

extern crate alloc;

// The `std` feature selects the inherent `f32` math (`exp`, `sin`, `cos`,
// `round`), which `std` defines and `core` does not. Loading `std` here makes
// the feature stand on its own. Until v3.4.0 it compiled only when some other
// crate in the graph had already loaded `std` (`thiserror/std`, which
// `rustynes-core`'s own `std` turns on), so `cargo check -p rustynes-apu
// --no-default-features --features std` failed with E0599 on every one of
// those calls. `cargo hack --feature-powerset` found it (T-CI-FEATURE-POWERSET).
// The functions resolved are the same either way, so the output is unchanged.
#[cfg(feature = "std")]
extern crate std;
// Only the `no_std` build calls `libm`; a dependency cannot be conditional on a
// feature being off, so this names it where it would be reported as unused.
#[cfg(feature = "std")]
use libm as _;

mod apu;
mod blip;
mod blip_kernel;
mod dmc;
mod envelope;
mod frame_counter;
mod length;
mod mixer;
mod noise;
mod opll;
#[cfg(feature = "debug-hooks")]
pub mod provenance;
mod pulse;
mod snapshot;
mod triangle;
pub mod ymf288;

pub use apu::{Apu, CHANNEL_GAIN_UNITY, CHANNEL_MASK_ALL};
pub use blip::{BlipBuf, BoardAudioState, CPU_HZ_DENDY, CPU_HZ_NTSC, CPU_HZ_PAL};
pub use dmc::Dmc;
pub use dmc::REENABLE_BUMP;
pub use dmc::SUBPOS_DELAY;
pub use envelope::Envelope;
pub use frame_counter::{FrameCounter, FrameEvents, Mode as FrameCounterMode};
pub use length::{LENGTH_TABLE, LengthCounter};
pub use mixer::{FilterChain, FilterModel, Mixer, OnePole};
pub use noise::{NTSC_NOISE_PERIODS, Noise, PAL_NOISE_PERIODS};
pub use opll::{
    ChipType as OpllChipType, OPLL_SNAPSHOT_LEN, OPLL_SNAPSHOT_VERSION, Opll, OpllStateError,
    Patch as OpllPatch,
};
pub use pulse::Pulse;
pub use snapshot::{APU_SNAPSHOT_VERSION, ApuSnapshotError};
pub use triangle::Triangle;

/// NES region — picks clock dividers and per-region tables.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Region {
    /// NTSC (60 Hz, 1.7898 MHz CPU).
    Ntsc,
    /// PAL (50 Hz, 1.6626 MHz CPU).
    Pal,
    /// Dendy (PAL famiclone with NTSC-like timing).
    Dendy,
}

/// Returns the crate version string.
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_non_empty() {
        assert_ne!(version(), "");
    }
}
