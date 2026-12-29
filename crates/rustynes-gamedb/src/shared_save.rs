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
    /// The newest session that has written each shared file.
    wrote: BTreeMap<PathBuf, u64>,
}

impl Sessions {
    const fn begin(&mut self, len: usize) -> Share {
        self.begun += 1;
        let session = self.begun;
        Share { len, session }
    }
}

static SESSIONS: Mutex<Sessions> = Mutex::new(Sessions {
    begun: 0,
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
    copy_path(own, ".before-shared", n)
}

fn copy_path(own: &Path, suffix: &str, n: usize) -> PathBuf {
    match n {
        0 => beside(own, suffix),
        n => beside(own, &format!("{suffix}.{}", n + 1)),
    }
}

/// Keep `mine` under the first of its [`COPIES`] names that is free, unless one of them has
/// it already.
fn keep_copy(
    mine: &[u8],
    name: impl Fn(usize) -> PathBuf,
    write: &impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let names = (0..COPIES).map(|n| match read(&name(n), mine.len()) {
        Ok(None) => Kept::Free,
        Ok(Some(bytes)) => Kept::Of(bytes),
        Err(_) => Kept::Unknown,
    });
    if let Some(n) = place_for(mine, names).map_err(io::Error::other)? {
        write(&name(n), mine)?;
    }
    Ok(())
}

/// The shared bytes a game last had.
fn had_path(own: &Path) -> PathBuf {
    beside(own, ".shared")
}

/// Where a `.sav` is kept that an earlier release wrote longer than this one does: the
/// `n`th copy, from 0.
#[must_use]
pub fn longer_path(own: &Path, n: usize) -> PathBuf {
    copy_path(own, ".before-v3.8.3", n)
}

/// Keep a copy of a `.sav` of `longer` bytes, before the game reads it.
///
/// For a game whose saves were once that long ([`rustynes_core::Nes::longer_save_len`]): the
/// board loads its part of the file, and the next write is shorter. The copy goes under the
/// first name that is free, and the same bytes are kept once ([`place_for`]). A file of
/// another length is left alone.
///
/// # Errors
///
/// The file could not be read, the copy not written, or every name for one is taken. The
/// file is as it was, and the session must not write over it.
pub fn keep_longer(
    own: &Path,
    longer: usize,
    write: impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    match std::fs::metadata(own) {
        Ok(meta) if meta.len() == longer as u64 => {}
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    }
    let Some(mine) = read(own, longer)? else {
        return Ok(());
    };
    keep_copy(&mine, |n| longer_path(own, n), &write)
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
    let (image, shares) = settle_locked(own, mine, len, &write)?;
    if let Some(image) = image.as_ref().filter(|_| shares) {
        note(own, &image[..len], &write);
    }
    let share = sessions.begin(len);
    drop(sessions);
    Ok((image, share))
}

/// The save to start with, and whether its shared part is that of the shared file.
fn settle_locked(
    own: &Path,
    mine: Option<&[u8]>,
    len: usize,
    write: &impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<(Option<Vec<u8>>, bool)> {
    let shared = read_shared(own, len)?;
    let had = read(&had_path(own), len).ok().flatten();
    let joined = join(mine, shared.as_deref(), had.as_deref(), len);
    let shares = shared.is_some() || joined.found;
    let Some(mine) = mine else {
        return Ok((joined.image, shares));
    };
    if joined.set_aside {
        keep_copy(mine, |n| set_aside_path(own, n), write)?;
    }
    if joined.found {
        write(&shared_path(own), &mine[..len])?;
    }
    Ok((joined.image, shares))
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
    let (image, shares) = settle_locked(own, mine.as_deref(), len, &write)?;
    if let Some(image) = image.filter(|_| shares) {
        if mine.as_ref() != Some(&image) {
            write(own, &image)?;
        }
        note(own, &image[..len], &write);
    }
    let share = sessions.begin(len);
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
    sessions.wrote.insert(path, share.session);
    note(own, shared, &write);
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
    fn every_longer_save_is_kept_and_none_in_anothers_place() {
        let dir = Dir::new("longer-saves");
        let own = dir.0.join("game.sav");
        let kept = |n| std::fs::read(longer_path(&own, n)).ok();
        assert!(keep_longer(&own, 4, put).is_ok(), "no file");
        std::fs::write(&own, [9; 2]).unwrap();
        keep_longer(&own, 4, put).unwrap();
        assert_eq!(kept(0), None, "one of today's");
        // The player puts another one there later. The same one twice is kept once.
        for (save, copies) in [(1u8, 1), (1, 1), (2, 2), (1, 2), (3, 3)] {
            std::fs::write(&own, [save; 4]).unwrap();
            keep_longer(&own, 4, put).unwrap();
            let there = (0..COPIES).filter_map(kept).count();
            assert_eq!(there, copies, "save {save}");
        }
        assert_eq!((kept(0), kept(1)), (Some(vec![1; 4]), Some(vec![2; 4])));
        // A name taken by something else is passed over, and with none left it says so.
        std::fs::create_dir(longer_path(&own, 3)).unwrap();
        for save in 4..=8 {
            std::fs::write(&own, [save; 4]).unwrap();
            keep_longer(&own, 4, put).unwrap();
        }
        assert_eq!(kept(4), Some(vec![4; 4]));
        std::fs::write(&own, [9; 4]).unwrap();
        assert!(keep_longer(&own, 4, put).is_err());
        assert_eq!(kept(8), Some(vec![8; 4]));
        // As when the copy cannot be written.
        std::fs::remove_file(longer_path(&own, 0)).unwrap();
        assert!(keep_longer(&own, 4, |_, _| Err(io::Error::other("full"))).is_err());
        assert_eq!(std::fs::read(&own).unwrap(), [9; 4], "as it was");
    }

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
