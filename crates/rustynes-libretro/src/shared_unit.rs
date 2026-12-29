//! The Datach's memory, which its games share (v3.8.3, `T-DATACH-SHARED-MAIN-UNIT`).
//!
//! The frontend keeps a cartridge's save itself, one `.srm` a game, in the buffer it asks
//! for once. So the adapter's 256 bytes go into a file of the core's own in the save
//! directory, as a disk's saves do, by the rules of [`rustynes_core::shared_save`]. The
//! `.srm` goes on holding the whole save.
//!
//! The frontend fills the buffer after `retro_load_game`, so the two are put together when
//! the console is first run, or first gives or is given a state, whichever comes first: a
//! state brings the memory of the machine it is from, and must not be written over.

use std::io;
use std::path::{Path, PathBuf};

use rustynes_core::Nes;
use rustynes_gamedb::shared_save::{Share, give_out, settle};

/// Frames between two looks at the memory.
const PERIOD: u32 = 60;

/// One session's share in the adapter's memory.
pub struct SharedUnit {
    /// Where the game's own save would be, had the core written it: the names of the
    /// files beside it come from this.
    own: PathBuf,
    /// `None` until [`Self::put_together`].
    share: Option<Share>,
    /// The shared bytes as the file has them.
    stored: Vec<u8>,
    frames: u32,
    /// The last write failed, and that has been said.
    failing: bool,
}

impl SharedUnit {
    /// For `nes`, if it is a Datach game and there is a save directory.
    pub fn new(save_dir: Option<&Path>, nes: &Nes) -> Option<Self> {
        use std::fmt::Write as _;
        let dir = save_dir
            .filter(|_| nes.shared_save_len() > 0)?
            .join("RustyNES");
        let mut name = String::new();
        for byte in nes.rom_sha256() {
            let _ = write!(name, "{byte:02x}");
        }
        name.push_str(".srm");
        Some(Self {
            own: dir.join(name),
            share: None,
            stored: Vec::new(),
            frames: 0,
            failing: false,
        })
    }

    /// Whether the game's save and the shared memory are still apart.
    pub const fn waits(&self) -> bool {
        self.share.is_none()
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
        let (image, share) = settle(&self.own, Some(nes.save_data()), len, write)?;
        if let Some(image) = image {
            nes.load_save_data(&image);
        }
        self.share = Some(share);
        self.stored = nes.save_data()[..len].to_vec();
        Ok(())
    }

    /// Once a frame: [`Self::store`] a second after the last look. An error is the first
    /// of a run of them; the tries that follow say nothing until one succeeds.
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
        let stored = self.store(nes, write);
        let said = std::mem::replace(&mut self.failing, stored.is_err());
        if said { Ok(()) } else { stored }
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
        let Some(share) = self.share else {
            return Ok(());
        };
        let live = &nes.save_data()[..self.stored.len()];
        if live != self.stored.as_slice() {
            give_out(&self.own, live, share, write)?;
            self.stored.copy_from_slice(live);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustynes_gamedb::shared_save::{set_aside_path, shared_path};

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

    fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(path, bytes)
    }

    #[test]
    fn the_second_game_finds_what_the_first_left() {
        let dir = Dir::new("datach-core");
        assert!(SharedUnit::new(None, &game(1)).is_none(), "no directory");
        let mut first = game(1);
        let mut unit = SharedUnit::new(Some(&dir.0), &first).expect("a Datach game");
        let path = shared_path(&unit.own);
        assert!(unit.waits());
        unit.put_together(&mut first, write).unwrap();
        assert!(!path.exists(), "a blank chip founds nothing");
        first.save_data_mut()[..256].fill(0x11);
        for _ in 0..PERIOD {
            unit.tick(&first, write).unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), [0x11; 256]);

        // Its `.srm` had something else.
        let mut second = game(2);
        second.save_data_mut()[..256].fill(0x33);
        let mut unit = SharedUnit::new(Some(&dir.0), &second).unwrap();
        unit.put_together(&mut second, write).unwrap();
        assert_eq!(second.save_data()[..256], [0x11; 256]);
        let kept = std::fs::read(set_aside_path(&unit.own, 0)).unwrap();
        assert_eq!(kept[..256], [0x33; 256]);
        // A failed write is said once and tried again.
        second.save_data_mut()[0] = 0x99;
        let full = |_: &Path, _: &[u8]| Err(io::Error::other("full"));
        let said = (0..PERIOD * 3).filter(|_| unit.tick(&second, full).is_err());
        assert_eq!(said.count(), 1);
        unit.store(&second, write).unwrap();
        assert_eq!(std::fs::read(&path).unwrap()[0], 0x99);
        assert!(unit.store(&second, full).is_ok(), "nothing left to write");
    }

    /// The table in `docs/mappers.md` ("What each state of the two files leads to"), for
    /// the column this host has: the frontend answers for the `.srm` itself.
    #[test]
    fn every_state_of_the_shared_file() {
        for (own, theirs) in [
            (None, 0x22),
            (Some(0x11), 0x22),
            (None, 0xFF),
            (Some(0x11), 0xFF),
        ] {
            for shared in [None, Some(256), Some(100), Some(300), Some(0)] {
                let case = format!("own {own:?}, shared {shared:?} {theirs:X}");
                let dir = Dir::new("datach-table");
                let mut nes = game(1);
                if let Some(byte) = own {
                    nes.save_data_mut()[..256].fill(byte);
                }
                let before = nes.save_data().to_vec();
                let mut unit = SharedUnit::new(Some(&dir.0), &nes).unwrap();
                let (path, kept) = (shared_path(&unit.own), set_aside_path(&unit.own, 0));
                match shared {
                    None => {}
                    // One that cannot be read.
                    Some(0) => std::fs::create_dir_all(&path).unwrap(),
                    Some(n) => write(&path, &vec![theirs; n]).unwrap(),
                }
                let joined = unit.put_together(&mut nes, write);
                if !matches!(shared, None | Some(256)) {
                    assert!(joined.is_err(), "{case}");
                    assert_eq!(nes.save_data(), before, "{case}");
                    assert!(!kept.exists() && unit.waits(), "{case}");
                    nes.save_data_mut()[0] = 0x77;
                    unit.store(&nes, write).unwrap();
                    let bytes = shared.filter(|&n| n > 0).map(|n| vec![theirs; n]);
                    assert_eq!(std::fs::read(&path).ok(), bytes, "{case}: left alone");
                    continue;
                }
                let copied = own.is_some() && shared.is_some() && theirs != 0xFF;
                let theirs_wins = shared.is_some() && (own.is_none() || copied);
                let gets = if theirs_wins { theirs } else { before[0] };
                assert_eq!(nes.save_data()[..256], [gets; 256], "{case}");
                assert_eq!(kept.exists(), copied, "{case}");
                assert_eq!(path.exists(), own.is_some() || shared.is_some(), "{case}");
                nes.save_data_mut()[0] = 0x77;
                unit.store(&nes, write).unwrap();
                assert_eq!(std::fs::read(&path).unwrap()[0], 0x77, "{case}");
            }
        }
    }

    /// Two games in turn, more often than there are names for a copy, and neither has a
    /// save of its own that nobody else had (review on #859).
    #[test]
    fn going_to_and_fro_uses_up_no_copies() {
        let dir = Dir::new("datach-turns");
        // What the frontend kept of each game's buffer.
        let mut kept: [Vec<u8>; 2] = Default::default();
        for turn in 0..24u8 {
            let which = usize::from(turn % 2);
            let mut nes = game(turn % 2);
            if !kept[which].is_empty() {
                nes.save_data_mut().copy_from_slice(&kept[which]);
            }
            let mut unit = SharedUnit::new(Some(&dir.0), &nes).unwrap();
            let joined = unit.put_together(&mut nes, write);
            joined.unwrap_or_else(|e| panic!("turn {turn}: {e}"));
            assert!(
                !set_aside_path(&unit.own, 0).exists(),
                "turn {turn}: a copy"
            );
            // One of them only ever reads it.
            if which == 0 {
                nes.save_data_mut()[0] = turn + 1;
            }
            unit.store(&nes, write).unwrap();
            assert_eq!(nes.save_data()[0], turn / 2 * 2 + 1, "turn {turn}");
            kept[which] = nes.save_data().to_vec();
        }
    }
}
