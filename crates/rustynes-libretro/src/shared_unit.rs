//! The Datach's memory, which its games share (v3.8.3, `T-DATACH-SHARED-MAIN-UNIT`).
//!
//! The frontend keeps a cartridge's save itself, one `.srm` a game, in the buffer it asks
//! for once. So the adapter's 256 bytes go into a file of the core's own in the save
//! directory, as a disk's saves do, by the rules of [`rustynes_gamedb::shared_save`].
//!
//! One rule cannot hold here. The buffer is the live memory, and the frontend writes all of
//! it, so the `.srm` begins with what the adapter holds now and not with what stood there
//! before v3.8.3. That may be a player's progress, so it is copied once, before the
//! adapter's memory first takes its place ([`SharedUnit::keep`]).
//!
//! The frontend fills the buffer after `retro_load_game`, so the memory is opened when
//! the console is first run, or first gives or is given a state, whichever comes first: a
//! state brings the memory of the machine it is from, and must not be written over.

use std::io;
use std::path::{Path, PathBuf};

use rustynes_core::Nes;
use rustynes_core::shared_save::is_used;
use rustynes_gamedb::shared_save::MainUnit;

/// Frames between two looks at the memory.
const PERIOD: u32 = 60;

/// One session's share in the adapter's memory.
pub struct SharedUnit {
    /// Where the game's own save would be, had the core written it: the names of the
    /// files beside it come from this.
    own: PathBuf,
    /// `None` until [`Self::open`].
    unit: Option<MainUnit>,
    frames: u32,
    /// The memory was stored since the last state was loaded.
    stored: bool,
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
            unit: None,
            frames: 0,
            stored: false,
        })
    }

    /// Whether the memory has not been opened yet.
    pub const fn waits(&self) -> bool {
        self.unit.is_none()
    }

    /// Give `nes`, with its `.srm` in the buffer, what the adapter holds.
    ///
    /// # Errors
    ///
    /// The file cannot be used, or the copy of what the `.srm` had could not be made. `nes`
    /// is then as it was, and the caller drops this session's share.
    pub fn open(
        &mut self,
        nes: &mut Nes,
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let len = nes.shared_save_len();
        let srm = nes.save_data().to_vec();
        let unit = MainUnit::open(&self.own, &mut nes.save_data_mut()[..len])?;
        if is_used(&srm[..len]) && nes.save_data() != srm {
            let kept = self.keep(&srm, |len| nes.accepts_save_len(len), write);
            kept.inspect_err(|_| {
                nes.load_save_data(&srm);
            })?;
        }
        self.unit = Some(unit);
        Ok(())
    }

    /// The copy of the `.srm`, before the frontend writes the adapter's memory over its
    /// start. Once a game: what stands there afterwards came from the adapter.
    fn keep(
        &self,
        srm: &[u8],
        accepts: impl Fn(usize) -> bool,
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let copy = self.copy();
        // One that is there has to be one: a whole save, which can be read.
        let is_copy = |there: &std::fs::Metadata| {
            let long = usize::try_from(there.len()).is_ok_and(&accepts);
            there.is_file() && long && std::fs::read(&copy).is_ok_and(|b| accepts(b.len()))
        };
        match std::fs::symlink_metadata(&copy) {
            Ok(there) if is_copy(&there) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => write(&copy, srm),
            Err(e) => Err(e),
            Ok(_) => Err(io::Error::other(format!(
                "{} is in the way of a copy of this game's save",
                copy.display()
            ))),
        }
    }

    fn copy(&self) -> PathBuf {
        self.own.with_extension("before-shared.srm")
    }

    /// A state was loaded. Run-ahead does that every frame, to take back the frames it ran
    /// to be shown: what was stored in one of them never happened.
    ///
    /// # Errors
    ///
    /// As [`Self::tick`].
    pub fn restored(
        &mut self,
        nes: &Nes,
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        if !std::mem::take(&mut self.stored) {
            return Ok(());
        }
        let Err((e, first)) = self.try_store(nes, write) else {
            return Ok(());
        };
        // The file has what was taken back: the next frame tries again, and not the next second.
        self.frames = PERIOD;
        if first { Err(e) } else { Ok(()) }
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
        match self.try_store(nes, write) {
            Err((e, true)) => Err(e),
            _ => Ok(()),
        }
    }

    /// Write the memory if the game changed it.
    ///
    /// # Errors
    ///
    /// The file could not be written; the next call tries again.
    pub fn store(
        &mut self,
        nes: &Nes,
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        self.try_store(nes, write).map_err(|(e, _)| e)
    }

    /// The same; an error comes with whether it is the first of a row.
    fn try_store(
        &mut self,
        nes: &Nes,
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> Result<(), (io::Error, bool)> {
        let Some(unit) = &mut self.unit else {
            return Ok(());
        };
        let main = &nes.save_data()[..nes.shared_save_len()];
        if !unit.due(main) {
            return Ok(());
        }
        let done = unit.store(main, write);
        self.stored |= done.is_ok();
        let first = unit.stored(&unit.clone(), main, done.is_ok());
        done.map_err(|e| (e, first))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustynes_gamedb::shared_save::shared_path;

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

    /// `nes` starts with `srm` in the adapter's part of its buffer.
    fn start(dir: &Dir, nes: &mut Nes, srm: u8) -> SharedUnit {
        nes.save_data_mut()[..256].fill(srm);
        let mut unit = SharedUnit::new(Some(&dir.0), nes).expect("a Datach game");
        assert!(unit.waits());
        unit.open(nes, write).unwrap();
        unit
    }

    #[test]
    fn the_second_game_finds_what_the_first_left() {
        let dir = Dir::new("datach-core");
        assert!(SharedUnit::new(None, &game(1)).is_none(), "no directory");
        let mut first = game(1);
        let mut unit = start(&dir, &mut first, 0xFF);
        let path = shared_path(&unit.own);
        unit.store(&first, write).unwrap();
        assert!(!path.exists(), "a blank chip is no memory yet");
        first.save_data_mut()[..256].fill(0x11);
        for _ in 0..PERIOD {
            unit.tick(&first, write).unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), [0x11; 256]);

        // Its `.srm` had something else, which the frontend is about to write over.
        let mut second = game(2);
        let mut unit = start(&dir, &mut second, 0x33);
        assert_eq!(second.save_data()[..256], [0x11; 256]);
        assert_eq!(std::fs::read(unit.copy()).unwrap()[..256], [0x33; 256]);
        // A failed write is said once and tried again.
        second.save_data_mut()[0] = 0x99;
        let full = |_: &Path, _: &[u8]| Err(io::Error::other("full"));
        let said = (0..PERIOD * 3).filter(|_| unit.tick(&second, full).is_err());
        assert_eq!(said.count(), 1);
        unit.store(&second, write).unwrap();
        assert_eq!(std::fs::read(&path).unwrap()[0], 0x99);
        assert!(unit.store(&second, full).is_ok(), "nothing left to write");

        // What the `.srm` has from then on is the adapter's: the first copy stays the one.
        let unit = start(&dir, &mut game(2), 0x44);
        assert_eq!(std::fs::read(unit.copy()).unwrap()[..256], [0x33; 256]);
    }

    /// The table in `docs/mappers.md` ("Where the Datach's memory is saved"), for the
    /// column this host has: the frontend answers for the `.srm` itself.
    #[test]
    fn every_state_of_the_shared_file() {
        for srm in [0x33, 0xFF] {
            for held in [
                None,
                Some(vec![0x22; 256]),
                Some(vec![0xFF; 256]),
                Some(vec![0x22; 100]),
                Some(vec![0x22; 300]),
            ] {
                let brief = held.as_ref().map(|b| (b.len(), b[0]));
                let case = format!("own {srm:X}, shared {brief:?}");
                let dir = Dir::new("datach-table");
                let mut nes = game(1);
                nes.save_data_mut()[..256].fill(srm);
                let mut unit = SharedUnit::new(Some(&dir.0), &nes).unwrap();
                let path = shared_path(&unit.own);
                if let Some(held) = &held {
                    write(&path, held).unwrap();
                }
                let good = held.as_ref().is_none_or(|b| b.len() == 256);
                assert_eq!(unit.open(&mut nes, write).is_ok(), good, "{case}");
                let finds = held.as_ref().filter(|_| good).map_or(srm, |b| b[0]);
                assert_eq!(nes.save_data()[..256], [finds; 256], "{case}");
                let replaced = srm != 0xFF && finds != srm;
                assert_eq!(unit.copy().exists(), replaced, "{case}: a copy");
                unit.store(&nes, write).unwrap();
                assert_eq!(std::fs::read(&path).ok(), held, "{case}: opened");
                nes.save_data_mut()[..256].fill(0x55);
                unit.store(&nes, write).unwrap();
                let now = if good { Some(vec![0x55; 256]) } else { held };
                assert_eq!(std::fs::read(&path).ok(), now, "{case}: changed");
            }
        }
    }

    /// Run-ahead stores in a frame it takes back. The file is then as the game is, and a
    /// state that takes nothing back writes nothing.
    #[test]
    fn a_frame_that_is_taken_back_is_taken_back_on_file() {
        let dir = Dir::new("datach-ahead");
        let mut nes = game(1);
        let mut unit = start(&dir, &mut nes, 0xFF);
        let path = shared_path(&unit.own);
        nes.save_data_mut()[..256].fill(0x11);
        unit.store(&nes, write).unwrap();
        unit.restored(&nes, write).unwrap();
        nes.save_data_mut()[..256].fill(0x22);
        for _ in 0..PERIOD {
            unit.tick(&nes, write).unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), [0x22; 256]);
        nes.save_data_mut()[..256].fill(0x11);
        unit.restored(&nes, write).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [0x11; 256]);
        // If that write fails, the very next frame makes it.
        nes.save_data_mut()[..256].fill(0x22);
        unit.store(&nes, write).unwrap();
        nes.save_data_mut()[..256].fill(0x11);
        let full = |_: &Path, _: &[u8]| Err(io::Error::other("full"));
        assert!(unit.restored(&nes, full).is_err());
        unit.tick(&nes, write).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [0x11; 256]);
        // With nothing to take back, a state writes nothing: there is one in every frame.
        unit.restored(&nes, write).unwrap();
        nes.save_data_mut()[..256].fill(0x33);
        let none = |_: &Path, _: &[u8]| -> io::Result<()> { panic!("written") };
        unit.restored(&nes, none).unwrap();
    }

    /// No copy, no change: the player's bytes are only in the buffer.
    #[test]
    fn without_a_copy_the_buffer_stays_as_it_is() {
        let dir = Dir::new("datach-nocopy");
        let mut nes = game(1);
        nes.save_data_mut()[..256].fill(0x33);
        let mut unit = SharedUnit::new(Some(&dir.0), &nes).unwrap();
        write(&shared_path(&unit.own), &[0x22; 256]).unwrap();
        let full = |_: &Path, _: &[u8]| Err(io::Error::other("full"));
        assert!(unit.open(&mut nes, full).is_err());
        assert_eq!(nes.save_data()[..256], [0x33; 256]);
        std::fs::create_dir(unit.copy()).unwrap(); // in the way
        assert!(unit.open(&mut nes, write).is_err());
        assert_eq!(nes.save_data()[..256], [0x33; 256]);
        // Nor is a file that holds no save a copy of one.
        std::fs::remove_dir(unit.copy()).unwrap();
        for len in [0, 100, 1 << 20] {
            std::fs::write(unit.copy(), vec![0x33; len]).unwrap();
            assert!(unit.open(&mut nes, write).is_err(), "{len}");
            assert_eq!(nes.save_data()[..256], [0x33; 256]);
        }
        assert!(unit.waits());
    }
}
