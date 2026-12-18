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
        Core::Unverified(hash) => {
            RhythmStatus::Unverified(hash.iter().fold(String::with_capacity(64), |mut hex, b| {
                use core::fmt::Write as _;
                let _ = write!(hex, "{b:02x}");
                hex
            }))
        }
    }
}

/// Why [`read`] found no usable file.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub enum ReadError {
    /// A regular file of this many bytes, not [`ROM_SIZE`].
    Size(u64),
    /// Missing, not a regular file, or unreadable.
    Io(std::io::Error),
}

#[cfg(not(target_arch = "wasm32"))]
impl ReadError {
    /// For a notice.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Size(n) => crate::tf!(StatusRhythmWrongSize, n),
            Self::Io(e) => e.to_string(),
        }
    }
}

/// Read a candidate rhythm ROM.
///
/// Regular files only (a FIFO would block the
/// thread that opens it), the size taken from the file system so the notice
/// gives the real one, and never more than one byte past [`ROM_SIZE`] read, so
/// a huge file costs nothing.
///
/// # Errors
///
/// [`ReadError::Size`] for a file of another size, [`ReadError::Io`] when it
/// cannot be read.
#[cfg(not(target_arch = "wasm32"))]
pub fn read(path: &std::path::Path) -> Result<Vec<u8>, ReadError> {
    use std::io::Read as _;
    let len = crate::bounded_read::regular_file_metadata(path)
        .map_err(ReadError::Io)?
        .len();
    if len != ROM_SIZE as u64 {
        return Err(ReadError::Size(len));
    }
    let mut bytes = Vec::with_capacity(ROM_SIZE);
    std::fs::File::open(path)
        .and_then(|f| f.take(ROM_SIZE as u64 + 1).read_to_end(&mut bytes))
        .map_err(ReadError::Io)?;
    // The file can change between the two looks.
    if bytes.len() == ROM_SIZE {
        Ok(bytes)
    } else {
        Err(ReadError::Size(bytes.len() as u64))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// v3.7.5 — the reader reports a file's real size, refuses what is not a
    /// regular file, and reads one of the right size; the real ROM is never in
    /// the repository, so the file read here is an unrecognised one.
    #[test]
    fn the_reader_gives_the_real_size() {
        let dir = std::env::temp_dir().join(format!("rustynes-d8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.bin");
        std::fs::write(&big, vec![0; 20_000]).unwrap();
        assert!(matches!(read(&big), Err(ReadError::Size(20_000))));
        // The text is looked up as the app looks it up, so a locale another
        // test switches cannot make this fail.
        assert_eq!(
            read(&big).unwrap_err().describe(),
            crate::tf!(StatusRhythmWrongSize, 20_000)
        );
        assert!(matches!(read(&dir), Err(ReadError::Io(_))));
        assert!(matches!(
            read(&dir.join("missing.bin")),
            Err(ReadError::Io(_))
        ));
        let right = dir.join("ym2608_adpcm_rom.bin");
        std::fs::write(&right, vec![0x5A; ROM_SIZE]).unwrap();
        let bytes = read(&right).unwrap();
        assert!(matches!(classify(&bytes), RhythmStatus::Unverified(hex) if hex.len() == 64));
        assert!(!is_rhythm_rom(&bytes));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
