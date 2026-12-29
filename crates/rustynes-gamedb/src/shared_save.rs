//! The file half of [`rustynes_core::shared_save`], for the hosts that keep a game's `.sav`
//! in a directory of their own: the desktop, the phones and the libretro core (v3.8.3).
//!
//! It works on the files alone, around the host's own reading and writing of the game's
//! `.sav`: [`take_in`] before the host reads it, [`give_out`] after the host has written it.
//!
//! One lock is held over each of them. A game that is being left can still have a write to
//! make when the next one is open, on another thread, and both files' temporary names are
//! fixed. Which of the two is the newer is told by [`Share`].

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rustynes_core::shared_save::{
    COPIES, Copy as Kept, DATACH_MAIN_UNIT, is_used, join, place_for,
};

/// A session's right to write the shared file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    /// How many bytes at the start of the save are shared.
    pub len: usize,
    /// Sessions are numbered as they begin.
    pub session: u64,
}

#[derive(Default)]
struct Sessions {
    begun: u64,
    /// The newest session of each shared file.
    newest: BTreeMap<PathBuf, u64>,
    /// The newest session that has written each shared file.
    wrote: BTreeMap<PathBuf, u64>,
}

impl Sessions {
    /// The game at `own` has been put together and begins. One that made the shared file
    /// from its own save has written it, and what an older session still has comes after
    /// that: written over it, this game's save would look like an old version of the shared
    /// memory at its next start, and be replaced without a copy.
    fn begin(&mut self, own: &Path, len: usize, founded: bool) -> Share {
        self.begun += 1;
        let session = self.begun;
        if founded {
            self.wrote.insert(shared_path(own), session);
        }
        self.newest.insert(shared_path(own), session);
        Share { len, session }
    }
}

static SESSIONS: Mutex<Sessions> = Mutex::new(Sessions {
    begun: 0,
    newest: BTreeMap::new(),
    wrote: BTreeMap::new(),
});

fn sessions() -> MutexGuard<'static, Sessions> {
    // Two numbers and no invariant between them that a panic could break.
    SESSIONS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The shared file beside a game's `.sav`.
#[must_use]
pub fn shared_path(own: &Path) -> PathBuf {
    own.with_file_name(format!("{DATACH_MAIN_UNIT}.sav"))
}

fn beside(own: &Path, suffix: &str) -> PathBuf {
    let mut name = own.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Where a game's own `.sav` is kept from before it shared the main unit: the `n`th
/// copy, from 0.
#[must_use]
pub fn set_aside_path(own: &Path, n: usize) -> PathBuf {
    match n {
        0 => beside(own, ".before-shared"),
        n => beside(own, &format!(".before-shared.{}", n + 1)),
    }
}

/// The shared bytes a game last had.
fn had_path(own: &Path) -> PathBuf {
    beside(own, ".shared")
}

/// Replace a file whole or not at all: a temporary one beside it, synced and renamed. For
/// a host without a writer of its own.
///
/// # Errors
///
/// The file could not be written, or not renamed. The old one is then as it was.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use io::Write as _;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::File::create(&tmp)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// The file's bytes, `None` if there is none. At most one more than `max` is read, which
/// shows that there are too many.
fn read(path: &Path, max: usize) -> io::Result<Option<Vec<u8>>> {
    use io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(named(path, &e)),
    };
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| named(path, &e))?;
    Ok(Some(bytes))
}

/// `e` with the file it is about, which the player has to find.
fn named(path: &Path, e: &io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

fn read_shared(own: &Path, len: usize) -> io::Result<Option<Vec<u8>>> {
    let path = shared_path(own);
    match read(&path, len)? {
        Some(bytes) if bytes.len() != len => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not {len} bytes", path.display()),
        )),
        found => Ok(found),
    }
}

/// Note the shared bytes `own` holds. If it cannot be done the game's next start sets a
/// copy aside that need not be; nothing is lost.
fn note(own: &Path, shared: &[u8], write: &impl Fn(&Path, &[u8]) -> io::Result<()>) {
    let path = had_path(own);
    if read(&path, shared.len()).ok().flatten().as_deref() != Some(shared) {
        let _ = write(&path, shared);
    }
}

/// What a game whose own save is `mine` starts with, and its session's share.
///
/// A copy that has to be set aside is there, and a shared file that this save founds, when
/// it returns. `own` is where the save is or would be; it is not touched, and the shared
/// bytes in it are noted as what the game last had. For a host that does not write the
/// `.sav` itself.
///
/// # Errors
///
/// The shared file could not be read or made, or is not `len` bytes; or a copy could not be
/// set aside. The session keeps `mine` and does not share.
pub fn settle(
    own: &Path,
    mine: Option<&[u8]>,
    len: usize,
    write: impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<(Option<Vec<u8>>, Share)> {
    let mut sessions = sessions();
    let start = settle_locked(own, mine, len, &write)?;
    if let Some(image) = start.image.as_ref().filter(|_| start.shares) {
        note(own, &image[..len], &write);
    }
    let share = sessions.begin(own, len, start.founded);
    drop(sessions);
    Ok((start.image, share))
}

/// What a game starts with.
struct Start {
    image: Option<Vec<u8>>,
    /// The shared part of `image` is that of the shared file.
    shares: bool,
    /// The shared file was made from the game's save.
    founded: bool,
}

/// Look at the files, and make those that have to be there before the game's own changes.
fn settle_locked(
    own: &Path,
    mine: Option<&[u8]>,
    len: usize,
    write: &impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<Start> {
    let shared = read_shared(own, len)?;
    let had = read(&had_path(own), len).ok().flatten();
    let joined = join(mine, shared.as_deref(), had.as_deref(), len);
    let shares = shared.is_some() || joined.found;
    let Some(mine) = mine else {
        return Ok(Start {
            image: joined.image,
            shares,
            founded: false,
        });
    };
    if joined.set_aside {
        let names = (0..COPIES).map(|n| match read(&set_aside_path(own, n), mine.len()) {
            Ok(None) => Kept::Free,
            Ok(Some(bytes)) => Kept::Of(bytes),
            Err(_) => Kept::Unknown,
        });
        if let Some(n) = place_for(mine, names).map_err(io::Error::other)? {
            write(&set_aside_path(own, n), mine)?;
        }
    }
    if joined.found {
        write(&shared_path(own), &mine[..len])?;
    }
    Ok(Start {
        image: joined.image,
        shares,
        founded: joined.found,
    })
}

/// Before a game whose first `len` save bytes are shared reads its `.sav`: make that file
/// what the game should find. `max` is the longest save the board has, and `accepts` says
/// which lengths it takes.
///
/// `Ok(None)`: the file has a length the board does not take. Nothing was changed; the host
/// refuses it and says so.
///
/// `write` replaces a file whole or not at all. The copy set aside is written before the
/// file it is a copy of is touched, so a crash in between loses nothing.
///
/// # Errors
///
/// A file could not be read or written, or the shared one has another size. The game's file
/// is then as it was, and the session has no [`Share`]: it saves its own file alone. The
/// player is to be told.
pub fn take_in(
    own: &Path,
    len: usize,
    max: usize,
    accepts: impl Fn(usize) -> bool,
    write: impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<Option<Share>> {
    let mut sessions = sessions();
    // Before anything else is looked at: a save the board does not take founds nothing,
    // and is not made into one that it does (review on #859).
    let mine = read(own, max)?;
    if mine.as_ref().is_some_and(|mine| !accepts(mine.len())) {
        return Ok(None);
    }
    let start = settle_locked(own, mine.as_deref(), len, &write)?;
    if let Some(image) = start.image.filter(|_| start.shares) {
        if mine.as_ref() != Some(&image) {
            write(own, &image)?;
        }
        note(own, &image[..len], &write);
    }
    let share = sessions.begin(own, len, start.founded);
    drop(sessions);
    Ok(Some(share))
}

/// What a player is told of a failed [`take_in`].
#[must_use]
pub fn trouble(why: &io::Error) -> String {
    format!("The Datach's shared memory is not used; the game saves its own copy only: {why}")
}

/// After the game's `.sav` at `own` was written with `image`: store the shared bytes.
///
/// Not if a session that began later has written them. What this one still had is then in
/// the game's own file, and is set aside when that is replaced. Nor is a shared file made
/// of memory that was never used.
///
/// # Errors
///
/// The shared file could not be written, or is no longer one of ours to write over.
pub fn give_out(
    own: &Path,
    image: &[u8],
    share: Share,
    write: impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let Some(shared) = image.get(..share.len) else {
        return Ok(());
    };
    let path = shared_path(own);
    let mut sessions = sessions();
    if sessions
        .wrote
        .get(&path)
        .is_some_and(|&n| n > share.session)
    {
        return Ok(());
    }
    let there = read_shared(own, share.len)?;
    if there.is_none() && !is_used(shared) {
        return Ok(());
    }
    if there.as_deref() != Some(shared) {
        write(&path, shared)?;
    }
    // With a later game open these bytes are not noted as what this one last had: that game
    // began without them and will write over them. They look like progress of its own at this
    // game's next start then, and are copied.
    if sessions.newest.get(&path) == Some(&share.session) {
        note(own, shared, &write);
    }
    sessions.wrote.insert(path, share.session);
    drop(sessions);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use write as put;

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

    fn file(path: &Path) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }

    /// A board that takes four bytes, or the two shared ones alone.
    fn open(own: &Path) -> io::Result<Option<Share>> {
        take_in(own, 2, 4, |n| n == 2 || n == 4, put)
    }

    /// The game writes its save, as a host does.
    fn save(own: &Path, image: &[u8], share: Share) {
        std::fs::write(own, image).unwrap();
        give_out(own, image, share, put).unwrap();
    }

    /// Two games with a different copy each, opened in turn: the first founds the shared
    /// memory, the second gets it and its own file is kept, and what either writes the
    /// other finds.
    #[test]
    fn two_games_share_the_unit_and_neither_loses_its_copy() {
        let dir = Dir::new("datach-two");
        let (a, b) = (dir.0.join("a.sav"), dir.0.join("b.sav"));
        std::fs::write(&a, [1, 1, 7, 7]).unwrap();
        std::fs::write(&b, [2, 2, 8, 8]).unwrap();
        open(&a).unwrap().unwrap();
        assert_eq!(file(&shared_path(&a)), Some(vec![1, 1]));
        assert_eq!(file(&a), Some(vec![1, 1, 7, 7]));
        assert_eq!(file(&set_aside_path(&a, 0)), None);
        let session = open(&b).unwrap().unwrap();
        assert_eq!(file(&b), Some(vec![1, 1, 8, 8]));
        assert_eq!(file(&set_aside_path(&b, 0)), Some(vec![2, 2, 8, 8]));
        // B plays; A finds it, and is not set aside: its own copy is what it shared.
        save(&b, &[5, 5, 8, 9], session);
        let session = open(&a).unwrap().unwrap();
        assert_eq!(file(&a), Some(vec![5, 5, 7, 7]));
        assert_eq!(file(&set_aside_path(&a, 0)), None);
        // Nor is B's, this time.
        save(&a, &[6, 6, 7, 7], session);
        open(&b).unwrap().unwrap();
        assert_eq!(file(&b), Some(vec![6, 6, 8, 9]));
        assert_eq!(file(&set_aside_path(&b, 1)), None);
        // A game never played before starts with the shared memory.
        let new = dir.0.join("new.sav");
        open(&new).unwrap().unwrap();
        assert_eq!(file(&new), Some(vec![6, 6]));
        // The player puts a save of their own in B's place, twice, and once more the same.
        for (theirs, copies) in [([3, 3, 1, 1], 2), ([4, 4, 1, 1], 3), ([3, 3, 1, 1], 3)] {
            std::fs::write(&b, theirs).unwrap();
            open(&b).unwrap().unwrap();
            let kept: Vec<_> = (0..COPIES)
                .filter_map(|n| file(&set_aside_path(&b, n)))
                .collect();
            assert_eq!(kept.len(), copies);
            assert!(kept.contains(&theirs.to_vec()));
        }
        // With no name left the save is not replaced.
        for n in 3..COPIES {
            std::fs::write(set_aside_path(&b, n), [0]).unwrap();
        }
        std::fs::write(&b, [9, 9, 1, 1]).unwrap();
        assert!(open(&b).is_err());
        assert_eq!(file(&b), Some(vec![9, 9, 1, 1]));
    }

    /// The game that is left writes once more when the next one is open.
    #[test]
    fn a_late_write_does_not_undo_a_later_session() {
        let dir = Dir::new("datach-late");
        let (a, b) = (dir.0.join("a.sav"), dir.0.join("b.sav"));
        let first = open(&a).unwrap().unwrap();
        save(&a, &[1, 1, 7, 7], first);
        let second = open(&b).unwrap().unwrap();
        save(&a, &[2, 2, 7, 7], first);
        assert_eq!(
            file(&shared_path(&a)),
            Some(vec![2, 2]),
            "nothing newer yet"
        );
        save(&b, &[3, 3, 8, 8], second);
        save(&a, &[4, 4, 7, 7], first);
        assert_eq!(file(&shared_path(&a)), Some(vec![3, 3]));
        // What it still had is not thrown away with its file.
        open(&a).unwrap().unwrap();
        assert_eq!(file(&a), Some(vec![3, 3, 7, 7]));
        assert_eq!(file(&set_aside_path(&a, 0)), Some(vec![4, 4, 7, 7]));
    }

    /// The late write comes before the later session has written, in both ways a host opens a
    /// game. What each of the two had is in the shared file or in a copy when both have been
    /// opened again.
    #[test]
    fn a_late_write_before_the_later_session_writes_loses_neither() {
        // As libretro does: the frontend has the save, and writes it.
        let settled = |own: &Path| {
            let mine = file(own);
            let (image, share) = settle(own, mine.as_deref(), 2, put).unwrap();
            std::fs::write(own, image.unwrap()).unwrap();
            share
        };
        let taken = |own: &Path| open(own).unwrap().unwrap();
        for (host, open) in [
            ("file", &taken as &dyn Fn(&Path) -> Share),
            ("buffer", &settled),
        ] {
            for later_writes in [false, true] {
                let dir = Dir::new(&format!("datach-late-{host}-{later_writes}"));
                let (a, b) = (dir.0.join("a.sav"), dir.0.join("b.sav"));
                // B founds the shared file; A began before that, with erased memory.
                std::fs::write(&a, [0, 0, 7, 7]).unwrap();
                std::fs::write(&b, [2, 2, 8, 8]).unwrap();
                let first = open(&a);
                let second = open(&b);
                save(&a, &[1, 1, 7, 7], first);
                if later_writes {
                    save(&b, &[3, 3, 8, 8], second);
                }
                let last = if later_writes { [3, 3] } else { [2, 2] };
                assert_eq!(file(&shared_path(&a)), Some(last.to_vec()), "{host}");
                open(&b);
                assert_eq!(file(&b), Some([&last[..], &[8, 8]].concat()), "{host}");
                open(&a);
                assert_eq!(file(&a), Some([&last[..], &[7, 7]].concat()), "{host}");
                assert_eq!(file(&set_aside_path(&a, 0)), Some(vec![1, 1, 7, 7]));

                // Both share it now. A's late write is the newest until B writes.
                let first = open(&a);
                let second = open(&b);
                save(&a, &[4, 4, 7, 7], first);
                assert_eq!(file(&shared_path(&a)), Some(vec![4, 4]));
                if later_writes {
                    save(&b, &[5, 5, 8, 8], second);
                }
                open(&a);
                let (now, copy) = if later_writes {
                    ([5, 5], Some(vec![4, 4, 7, 7]))
                } else {
                    ([4, 4], None)
                };
                assert_eq!(file(&a), Some([&now[..], &[7, 7]].concat()), "{host}");
                assert_eq!(file(&set_aside_path(&a, 1)), copy, "{host}");
            }
        }
    }

    /// Nothing is changed on the way to a failure.
    #[test]
    fn a_failure_leaves_the_games_own_file() {
        let dir = Dir::new("datach-fail");
        let own = dir.0.join("a.sav");
        std::fs::write(&own, [1, 1, 7, 7]).unwrap();
        let shared = shared_path(&own);
        for bad in [&[9u8][..], &[9; 3]] {
            std::fs::write(&shared, bad).unwrap();
            let why = open(&own).unwrap_err().to_string();
            assert!(why.contains(DATACH_MAIN_UNIT), "{why}");
            assert_eq!(file(&shared).unwrap(), bad, "kept for the user");
        }
        std::fs::write(&shared, [9, 9]).unwrap();
        let no = |_: &Path, _: &[u8]| Err(io::Error::other("the disk is full"));
        assert!(take_in(&own, 2, 4, |_| true, no).is_err());
        assert_eq!(file(&own).unwrap(), [1, 1, 7, 7]);
        // It turns bad while a game runs.
        let session = open(&own).unwrap().unwrap();
        std::fs::write(&shared, [9]).unwrap();
        assert!(give_out(&own, &[2, 2, 7, 7], session, put).is_err());
        assert_eq!(file(&shared).unwrap(), [9]);
        // A file that is no save of this game is the host's to refuse.
        std::fs::remove_file(&shared).unwrap();
        for bad in [0usize, 1, 3, 9] {
            std::fs::write(&own, vec![5; bad]).unwrap();
            assert_eq!(open(&own).unwrap(), None);
            assert_eq!(file(&own).unwrap(), vec![5; bad]);
            assert_eq!(file(&shared), None, "and founds nothing");
        }
    }
}
