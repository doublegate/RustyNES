//! The Datach's memory, which its games share (v3.8.3, `T-DATACH-SHARED-MAIN-UNIT`).
//!
//! The frontend keeps a cartridge's save itself, one `.srm` a game, in the buffer it asks
//! for once. So the adapter's 256 bytes go into a file of the core's own in the save
//! directory, as a disk's saves do, by the rules of [`rustynes_core::shared_save`]. The
//! `.srm` goes on holding the whole save.
//!
//! The frontend fills the buffer after `retro_load_game`, so the two are put together when
//! the console is first run, or first given a state, whichever comes first: a state brings
//! the memory of the machine it is from, and must not be written over.

use std::io;
use std::path::{Path, PathBuf};

use rustynes_core::Nes;
use rustynes_core::shared_save::{DATACH_MAIN_UNIT, join};

/// Frames between two looks at the memory.
const PERIOD: u32 = 60;

/// One session's share in the adapter's memory.
pub struct SharedUnit {
    path: PathBuf,
    /// Where a game's own save is kept from before it shared: `.srm` contents.
    kept: PathBuf,
    /// The shared bytes as the file has them; `None` until [`Self::put_together`].
    stored: Option<Vec<u8>>,
    frames: u32,
}

impl SharedUnit {
    /// For `nes`, if it is a Datach game and there is a save directory.
    pub fn new(save_dir: Option<&Path>, nes: &Nes) -> Option<Self> {
        use std::fmt::Write as _;
        let dir = save_dir
            .filter(|_| nes.shared_save_len() > 0)?
            .join("RustyNES");
        let mut kept = String::new();
        for byte in nes.rom_sha256() {
            let _ = write!(kept, "{byte:02x}");
        }
        kept.push_str(".srm.before-shared");
        Some(Self {
            path: dir.join(format!("{DATACH_MAIN_UNIT}.sav")),
            kept: dir.join(kept),
            stored: None,
            frames: 0,
        })
    }

    /// Whether the game's save and the shared memory are still apart.
    pub const fn waits(&self) -> bool {
        self.stored.is_none()
    }

    /// Give `nes` the shared memory, or make its copy the shared one if it is the first.
    ///
    /// # Errors
    ///
    /// A file could not be read or written, or is not the adapter's size. `nes` is then as
    /// it was, and the caller drops this session's share.
    pub fn put_together(
        &mut self,
        nes: &mut Nes,
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let len = nes.shared_save_len();
        let shared = match std::fs::metadata(&self.path) {
            Ok(meta) if meta.len() == len as u64 => Some(std::fs::read(&self.path)?),
            Ok(meta) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{} is {} bytes, not {len}", self.path.display(), meta.len()),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let own = nes.save_data().to_vec();
        let joined = join(Some(&own), shared.as_deref(), len);
        if joined.set_aside && !self.kept.try_exists()? {
            write(&self.kept, &own)?;
        }
        if joined.found {
            write(&self.path, &own[..len])?;
        }
        if let Some(image) = joined.image {
            nes.load_save_data(&image);
        }
        self.stored = Some(nes.save_data()[..len].to_vec());
        Ok(())
    }

    /// Once a frame: [`Self::store`] a second after the last look.
    ///
    /// # Errors
    ///
    /// As [`Self::store`].
    pub fn tick(
        &mut self,
        nes: &Nes,
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        self.frames += 1;
        if self.frames < PERIOD {
            return Ok(());
        }
        self.frames = 0;
        self.store(nes, write)
    }

    /// Write the shared memory if the game changed it.
    ///
    /// # Errors
    ///
    /// The file could not be written; the next call tries again.
    pub fn store(
        &mut self,
        nes: &Nes,
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(stored) = &mut self.stored else {
            return Ok(());
        };
        let live = &nes.save_data()[..stored.len()];
        if live != stored.as_slice() {
            write(&self.path, live)?;
            stored.copy_from_slice(live);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of this test's own, gone with it.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rustynes-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A Datach image; `game` makes it another one.
    fn game(game: u8) -> Nes {
        let mut rom = vec![0u8; 16 + 0x8000];
        rom[..4].copy_from_slice(b"NES\x1A");
        rom[4] = 2;
        rom[6] = 0xD2;
        rom[7] = 0x90;
        rom[16] = game;
        Nes::from_rom(&rom).expect("mapper 157")
    }

    #[test]
    fn the_second_game_finds_what_the_first_left() {
        let dir = Dir::new("datach-core");
        let write = |path: &Path, bytes: &[u8]| {
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(path, bytes)
        };
        assert!(SharedUnit::new(None, &game(1)).is_none(), "no directory");
        let mut first = game(1);
        let mut unit = SharedUnit::new(Some(&dir.0), &first).expect("a Datach game");
        assert!(unit.waits());
        unit.put_together(&mut first, write).unwrap();
        assert!(!unit.path.exists(), "a blank chip founds nothing");
        first.save_data_mut()[..256].fill(0x11);
        for _ in 0..PERIOD {
            unit.tick(&first, write).unwrap();
        }
        assert_eq!(std::fs::read(&unit.path).unwrap(), [0x11; 256]);

        // Its `.srm` had something else.
        let mut second = game(2);
        second.save_data_mut()[..256].fill(0x33);
        let mut unit = SharedUnit::new(Some(&dir.0), &second).unwrap();
        unit.put_together(&mut second, write).unwrap();
        assert_eq!(second.save_data()[..256], [0x11; 256]);
        assert_eq!(std::fs::read(&unit.kept).unwrap()[..256], [0x33; 256]);
        // A failed write is tried again.
        second.save_data_mut()[0] = 0x99;
        let full = |_: &Path, _: &[u8]| Err(io::Error::other("full"));
        assert!(unit.store(&second, full).is_err());
        unit.store(&second, write).unwrap();
        assert_eq!(std::fs::read(&unit.path).unwrap()[0], 0x99);
        assert!(unit.store(&second, full).is_ok(), "nothing left to write");

        std::fs::write(&unit.path, [0; 3]).unwrap();
        let mut third = game(3);
        let mut unit = SharedUnit::new(Some(&dir.0), &third).unwrap();
        assert!(unit.put_together(&mut third, write).is_err());
        assert_eq!(std::fs::read(&unit.path).unwrap(), [0; 3], "left alone");
    }
}
