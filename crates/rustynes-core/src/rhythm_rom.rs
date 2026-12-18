//! The EPSM's rhythm ROM (v3.7.5, deliverables D8 and D9): recognising the
//! user's file, shared by the desktop frontend and the libretro core.
//!
//! The `YMF288`'s six drums play from an 8 KiB ROM of Yamaha's that this emulator does
//! not ship and never downloads (decision D-1 in the v3.7.5 plan). The user
//! points at their own copy; this module tells whether it is the expected one.
//! The hard gate is the size. A SHA-256 match is the "recognised" badge; an
//! 8 KiB file with another hash is still used, with a warning, since the drums
//! will then sound wrong but nothing else breaks.
//!
//! The FDS BIOS is also 8 KiB, so the size alone cannot tell the two apart:
//! [`is_rhythm_rom`] goes by the hash.

use sha2::{Digest, Sha256};

/// The rhythm ROM's size, in bytes.
pub const ROM_SIZE: usize = rustynes_apu::ymf288::RHYTHM_ROM_SIZE;

/// The file names emulators use for it: MAME's and `MesenCE`'s.
pub const FILE_NAMES: [&str; 2] = ["ym2608_adpcm_rom.bin", "ymf288_adpcm_rom.bin"];

/// The expected ROM's SHA-256 (`docs/epsm.md`, "Rhythm unit"):
/// `53afd0fa9c62eda3e2be939e23f3adf48a2af8ad37bb1640261726c5d5adeba8`.
const KNOWN_SHA256: [u8; 32] = [
    0x53, 0xaf, 0xd0, 0xfa, 0x9c, 0x62, 0xed, 0xa3, 0xe2, 0xbe, 0x93, 0x9e, 0x23, 0xf3, 0xad, 0xf4,
    0x8a, 0x2a, 0xf8, 0xad, 0x37, 0xbb, 0x16, 0x40, 0x26, 0x17, 0x26, 0xc5, 0xd5, 0xad, 0xeb, 0xa8,
];

/// The verdict on a candidate file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RhythmStatus {
    /// Not 8 KiB (carries the length): not used.
    WrongSize(usize),
    /// The expected ROM.
    Recognized,
    /// 8 KiB with another hash (carries it): used, with a warning.
    Unverified([u8; 32]),
}

impl RhythmStatus {
    /// Whether the file is loaded at all.
    #[must_use]
    pub const fn is_usable(&self) -> bool {
        !matches!(self, Self::WrongSize(_))
    }
}

/// Classify a candidate rhythm ROM.
#[must_use]
pub fn classify(bytes: &[u8]) -> RhythmStatus {
    if bytes.len() != ROM_SIZE {
        return RhythmStatus::WrongSize(bytes.len());
    }
    let hash: [u8; 32] = Sha256::digest(bytes).into();
    if hash == KNOWN_SHA256 {
        RhythmStatus::Recognized
    } else {
        RhythmStatus::Unverified(hash)
    }
}

/// Whether `bytes` are the expected rhythm ROM, for a router that sees an 8 KiB
/// file and must choose between this and the FDS BIOS.
#[must_use]
pub fn is_rhythm_rom(bytes: &[u8]) -> bool {
    classify(bytes) == RhythmStatus::Recognized
}

/// The ROM as the core takes it, if the file can be used.
#[must_use]
pub fn to_core(bytes: &[u8]) -> Option<rustynes_apu::ymf288::RhythmRom> {
    let rom: [u8; ROM_SIZE] = bytes.try_into().ok()?;
    Some(alloc::sync::Arc::new(rom))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn the_size_is_the_gate() {
        for len in [0, 4096, ROM_SIZE - 1, ROM_SIZE + 1] {
            let s = classify(&vec![0; len]);
            assert_eq!(s, RhythmStatus::WrongSize(len));
            assert!(!s.is_usable());
            assert!(to_core(&vec![0; len]).is_none());
        }
    }

    /// Another 8 KiB file is used, unverified, and a router does not take it for
    /// the ROM. The real ROM is never in the repository, so only its absence can
    /// be tested here.
    #[test]
    fn another_file_of_the_size_is_unverified() {
        let s = classify(&[0x5A; ROM_SIZE]);
        assert!(matches!(s, RhythmStatus::Unverified(_)));
        assert!(s.is_usable());
        assert!(!is_rhythm_rom(&[0x5A; ROM_SIZE]));
        assert!(to_core(&[0x5A; ROM_SIZE]).is_some());
    }

    /// The table is the hash `docs/epsm.md` prints.
    #[test]
    fn the_known_hash_is_the_documented_one() {
        let hex = KNOWN_SHA256
            .iter()
            .fold(alloc::string::String::new(), |mut hex, b| {
                use core::fmt::Write as _;
                let _ = write!(hex, "{b:02x}");
                hex
            });
        let doc = include_str!("../../../docs/epsm.md");
        assert!(doc.contains(&hex), "{hex}");
    }
}
