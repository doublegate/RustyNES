//! The file of [`rustynes_core::shared_save`], for the hosts that keep a game's save in a
//! directory of their own: the desktop, the phones and the libretro core (v3.8.3).
//!
//! The Datach's memory is one file beside the games' saves, and its only home. A session
//! reads it with [`MainUnit::open`] after its own save, and writes it with
//! [`MainUnit::store`] when the game has changed it. Opening writes nothing.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use rustynes_core::shared_save::{DATACH_MAIN_UNIT, changed_since};

/// For each file, the session that opened it last and the one that wrote it last. The lock is held over each reading and writing,
/// so no two of them meet: a game that is being left may still store on another thread.
static NEWEST: Mutex<BTreeMap<PathBuf, Sessions>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy, Debug, Default)]
struct Sessions {
    opened: u64,
    wrote: u64,
}

/// One game's session with the Datach's memory.
#[derive(Clone, Debug)]
pub struct MainUnit {
    path: PathBuf,
    /// The memory as this session read or last stored it.
    seen: Vec<u8>,
    session: u64,
    /// The last write failed, so what the file holds is not known.
    owed: bool,
    /// There is a file: this session read it or wrote it.
    recorded: bool,
}

impl MainUnit {
    /// Begin a session of the game whose save is, or would be, at `own`. `main` is the
    /// shared part of the live memory, with the game's own save loaded: it becomes what the
    /// file holds, and stays as it is while there is no file.
    ///
    /// # Errors
    ///
    /// The file cannot be read or has another size. It is then never written either, `main`
    /// is untouched, and [`trouble`] says it to the player.
    pub fn open(own: &Path, main: &mut [u8]) -> io::Result<Self> {
        let path = shared_path(own);
        let mut newest = NEWEST.lock().unwrap_or_else(PoisonError::into_inner);
        let held = read(&path, main.len())?;
        if let Some(held) = &held {
            main.copy_from_slice(held);
        }
        let sessions = newest.entry(path.clone()).or_default();
        sessions.opened += 1;
        let session = sessions.opened;
        drop(newest);
        Ok(Self {
            path,
            seen: main.to_vec(),
            session,
            owed: false,
            recorded: held.is_some(),
        })
    }

    /// Whether `main` has to be stored: the game changed it, or the last try failed.
    #[must_use]
    pub fn due(&self, main: &[u8]) -> bool {
        self.owed || changed_since(self.recorded, &self.seen, main)
    }

    /// Write `main`, and report it with [`Self::stored`] (in two steps, for a host that
    /// writes on another thread with a copy of the session).
    ///
    /// The last game that changed the memory wins. What a game that has been left still has
    /// to store is older than anything the next one did, so it goes in only while the file is
    /// as that game knew it.
    ///
    /// # Errors
    ///
    /// The file could not be written, or is no longer one the Datach's memory can be in.
    pub fn store(
        &self,
        main: &[u8],
        write: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut newest = NEWEST.lock().unwrap_or_else(PoisonError::into_inner);
        let held = read(&self.path, main.len())?;
        let sessions = newest.entry(self.path.clone()).or_default();
        // The same bytes as then do not say that nobody wrote them since.
        let is_late = sessions.wrote > self.session
            || (sessions.opened != self.session && held.is_some_and(|held| held != self.seen));
        let done = if is_late {
            Ok(())
        } else {
            write(&self.path, main).inspect(|()| sessions.wrote = self.session)
        };
        drop(newest);
        done
    }

    /// The store of `main` that `of` made ended, and whether it did its part. `of` is this
    /// session, or a copy of it from before; one of another session says nothing here. `true`
    /// for the first failure of a row of them, so the player is told once.
    pub fn stored(&mut self, of: &Self, main: &[u8], ok: bool) -> bool {
        if (self.session, &self.path) != (of.session, &of.path) {
            return false;
        }
        if ok {
            self.seen = main.to_vec();
            self.recorded = true;
        }
        !std::mem::replace(&mut self.owed, !ok) && !ok
    }

    /// The file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Where the memory is for the game whose save is at `own`: beside it.
#[must_use]
pub fn shared_path(own: &Path) -> PathBuf {
    own.with_file_name(format!("{DATACH_MAIN_UNIT}.sav"))
}

/// What the player is told when the file cannot be used.
#[must_use]
pub fn trouble(why: &io::Error) -> String {
    format!("What this game leaves in the Datach's own memory is not saved: {why}")
}

/// The file at `path`, which has to be `len` bytes long; `None` if there is none.
fn read(path: &Path, len: usize) -> io::Result<Option<Vec<u8>>> {
    use io::Read as _;
    let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
    let mut bytes = Vec::new();
    match std::fs::File::open(path) {
        Ok(file) => file
            .take(len as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(named)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(named(e)),
    };
    if bytes.len() == len {
        Ok(Some(bytes))
    } else {
        let why = format!("the file is not {len} bytes long");
        Err(named(io::Error::new(io::ErrorKind::InvalidData, why)))
    }
}

/// Write a file so that it is the old one or the new one, whatever happens: for the hosts
/// that have no such function.
///
/// # Errors
///
/// It could not be written; the old one is still there.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use io::Write as _;
    // The parent of a bare file name is "", which cannot be made and need not be.
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    // A file of this call's own: one that is there is another program's, or a link to the
    // very file this is to replace, which would be cut short through it.
    let (tmp, mut file) = (0..100)
        .find_map(|n| {
            let mut tmp = path.as_os_str().to_owned();
            tmp.push(format!(".{}-{n}.tmp", std::process::id()));
            let tmp = PathBuf::from(tmp);
            match std::fs::File::create_new(&tmp) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
                made => Some(made.map(|file| (tmp, file))),
            }
        })
        .unwrap_or_else(|| Err(io::ErrorKind::AlreadyExists.into()))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of a test's own, gone with it.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rustynes-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        /// The game `name` starts, with `own` in its save.
        fn open(&self, name: &str, own: u8) -> (MainUnit, [u8; 4]) {
            let mut main = [own; 4];
            let unit = MainUnit::open(&self.0.join(name), &mut main).unwrap();
            (unit, main)
        }
        fn held(&self) -> Option<Vec<u8>> {
            std::fs::read(shared_path(&self.0.join("x"))).ok()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn save(unit: &mut MainUnit, main: &[u8]) {
        if unit.due(main) {
            let done = unit.store(main, write);
            unit.stored(&unit.clone(), main, done.is_ok());
        }
    }

    #[test]
    fn opening_writes_nothing_and_a_change_goes_to_all() {
        let dir = Dir::new("unit-change");
        let (mut a, main) = dir.open("a.sav", 0x33);
        assert_eq!(main, [0x33; 4], "its own, as nobody has changed it");
        save(&mut a, &main);
        assert_eq!(dir.held(), None);
        save(&mut a, &[1; 4]);
        assert_eq!(dir.held(), Some(vec![1; 4]));
        let (mut b, main) = dir.open("b.sav", 0x44);
        assert_eq!(main, [1; 4]);
        // Erased by the game: that is what the next one finds, and not its own old save.
        save(&mut b, &[0xFF; 4]);
        assert_eq!(dir.open("a.sav", 0x33).1, [0xFF; 4]);
        // From one blank to the other: there is a record, so it says so too (v3.8.4).
        let (mut c, _) = dir.open("c.sav", 0);
        for blank in [0, 0xFF, 0] {
            save(&mut c, &[blank; 4]);
            assert_eq!(dir.held(), Some(vec![blank; 4]));
        }
        let (mut d, _) = dir.open("d.sav", 0x44);
        save(&mut d, &[0xFF; 4]);
        assert_eq!(dir.held(), Some(vec![0xFF; 4]));
    }

    #[test]
    fn memory_nobody_used_hides_nothing() {
        let dir = Dir::new("unit-blank");
        let (mut a, main) = dir.open("a.sav", 0xFF);
        save(&mut a, &main);
        assert_eq!(dir.held(), None);
        // Cleared by the game, from the zeros an old save has there.
        let (mut a, _) = dir.open("a.sav", 0);
        save(&mut a, &[0xFF; 4]);
        assert_eq!(dir.held(), None);
        assert_eq!(dir.open("b.sav", 0x33).1, [0x33; 4]);
    }

    /// Two at once: the last that changed it wins, and one that is late does not.
    #[test]
    fn a_late_write_of_an_older_game_undoes_nothing() {
        let dir = Dir::new("unit-late");
        let (mut a, _) = dir.open("a.sav", 0xFF);
        let (mut b, _) = dir.open("b.sav", 0xFF);
        save(&mut a, &[1; 4]);
        assert_eq!(dir.held(), Some(vec![1; 4]), "nothing newer is there");
        save(&mut b, &[2; 4]);
        assert_eq!(dir.held(), Some(vec![2; 4]), "the last one that changed it");
        save(&mut a, &[3; 4]);
        assert_eq!(dir.held(), Some(vec![2; 4]), "older than what is there");
        save(&mut b, &[4; 4]);
        assert_eq!(dir.held(), Some(vec![4; 4]));
        // Also when the next game has put back what the late one knew.
        let (mut a, _) = dir.open("a.sav", 0xFF);
        let (mut b, _) = dir.open("b.sav", 0xFF);
        save(&mut b, &[5; 4]);
        save(&mut b, &[4; 4]);
        save(&mut a, &[6; 4]);
        assert_eq!(dir.held(), Some(vec![4; 4]));
        // What became of its store is nothing to another session.
        assert!(!b.stored(&a, &[6; 4], false));
        assert!(!b.due(&[4; 4]));
    }

    /// A link in the place of the scratch file leads to no other file, and stays.
    #[cfg(unix)]
    #[test]
    fn a_write_follows_no_link() {
        let dir = Dir::new("unit-link");
        let path = dir.0.join("a.sav");
        std::fs::write(&path, [1; 4]).unwrap();
        let old = dir.0.join("a.sav.tmp");
        let own = dir.0.join(format!("a.sav.{}-0.tmp", std::process::id()));
        for link in [&old, &own] {
            std::os::unix::fs::symlink(&path, link).unwrap();
        }
        write(&path, &[2; 4]).unwrap();
        assert!(std::fs::symlink_metadata(&path).unwrap().is_file());
        assert_eq!(std::fs::read(&path).unwrap(), [2; 4]);
        assert_eq!(
            std::fs::read_dir(&dir.0).unwrap().count(),
            3,
            "none is left over"
        );
    }

    #[test]
    fn a_failed_write_is_said_once_and_tried_again() {
        let dir = Dir::new("unit-failed");
        let (mut a, main) = dir.open("a.sav", 0xFF);
        assert!(
            a.store(&[1; 4], |_, _| Err(io::Error::other("full")))
                .is_err()
        );
        assert!(a.stored(&a.clone(), &[1; 4], false), "said");
        assert!(!a.stored(&a.clone(), &[1; 4], false), "once");
        assert!(a.due(&main), "even when the game takes its change back");
        save(&mut a, &[1; 4]);
        assert!(!a.due(&[1; 4]));
        assert_eq!(dir.held(), Some(vec![1; 4]));
    }

    /// A file that is no memory of a Datach is neither used nor written, at the start and
    /// when it becomes one in the middle of a game.
    #[test]
    fn a_file_that_cannot_be_used_is_left_alone() {
        let dir = Dir::new("unit-damaged");
        let path = shared_path(&dir.0.join("a.sav"));
        let (a, _) = dir.open("a.sav", 0xFF);
        for len in [0, 3, 5] {
            std::fs::write(&path, vec![7; len]).unwrap();
            let mut main = [0x33; 4];
            assert!(MainUnit::open(&dir.0.join("b.sav"), &mut main).is_err());
            assert_eq!(main, [0x33; 4]);
            assert!(a.store(&[1; 4], write).is_err());
            assert_eq!(dir.held(), Some(vec![7; len]));
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let why = MainUnit::open(&dir.0.join("b.sav"), &mut [0; 4]).unwrap_err();
        assert!(trouble(&why).contains("datach-main-unit.sav"), "{why}");
        assert!(a.store(&[1; 4], write).is_err());
        assert!(path.is_dir());
    }
}
