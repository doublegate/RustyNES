//! The EPSM's rhythm ROM in the frontend (v3.7.5, D8): the recogniser lives in
//! the core, shared with the libretro core; this adds the hex the settings show.

pub use rustynes_core::rhythm_rom::{FILE_NAMES, ROM_SIZE, is_rhythm_rom, to_core};

/// The verdict on a candidate file, with the hash as hex for the settings page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RhythmStatus {
    /// Not 8 KiB (carries the length): not used.
    WrongSize(usize),
    /// The expected ROM.
    Recognized,
    /// 8 KiB with another hash (carries it, lowercase hex): used, with a warning.
    Unverified(String),
}

/// Classify a candidate rhythm ROM.
#[must_use]
pub fn classify(bytes: &[u8]) -> RhythmStatus {
    use rustynes_core::rhythm_rom::RhythmStatus as Core;
    match rustynes_core::rhythm_rom::classify(bytes) {
        Core::WrongSize(n) => RhythmStatus::WrongSize(n),
        Core::Recognized => RhythmStatus::Recognized,
        Core::Unverified(_) => RhythmStatus::Unverified(crate::fds_firmware::sha256_hex(bytes)),
    }
}
