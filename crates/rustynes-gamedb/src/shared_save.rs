//! The file half of [`rustynes_core::shared_save`], for the hosts that keep one `.sav` a game
//! in one directory: the desktop and the phones (v3.8.3).
//!
//! It works on the files alone, around the host's own reading and writing of the game's
//! `.sav`: [`take_in`] before the host reads it, [`give_out`] after the host has written it.

use std::io;
use std::path::{Path, PathBuf};

use rustynes_core::shared_save::{COPIES, Copy as Kept, DATACH_MAIN_UNIT, join, place_for};

/// The shared file beside a game's `.sav`.
#[must_use]
pub fn shared_path(own: &Path) -> PathBuf {
    own.with_file_name(format!("{DATACH_MAIN_UNIT}.sav"))
}

/// Where a game's own `.sav` is kept from before it shared the main unit.
#[must_use]
pub fn set_aside_path(own: &Path) -> PathBuf {
    let mut name = own.as_os_str().to_owned();
    name.push(".before-shared");
    name.into()
}

/// Where a `.sav` is kept that an earlier release wrote longer than this one does: the
/// `n`th copy, from 0.
#[must_use]
pub fn longer_path(own: &Path, n: usize) -> PathBuf {
    let mut name = own.as_os_str().to_owned();
    name.push(".before-v3.8.3");
    if n > 0 {
        name.push(format!(".{}", n + 1));
    }
    name.into()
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
    let names = (0..COPIES).map(|n| match read(&longer_path(own, n), longer) {
        Ok(None) => Kept::Free,
        Ok(Some(bytes)) => Kept::Of(bytes),
        Err(_) => Kept::Unknown,
    });
    if let Some(n) = place_for(&mine, names).map_err(io::Error::other)? {
        write(&longer_path(own, n), &mine)?;
    }
    Ok(())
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

/// The file's bytes, `None` if there is none. At most `max` are read.
fn read(path: &Path, max: usize) -> io::Result<Option<Vec<u8>>> {
    use io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is longer than {max} bytes", path.display()),
        ));
    }
    Ok(Some(bytes))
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

/// Before a game whose first `len` save bytes are shared reads its `.sav`, `max` bytes at
/// the most: make that file what the game should find.
///
/// `write` replaces a file whole or not at all. The copy set aside is written before the
/// file it is a copy of is touched, so a crash in between loses nothing.
///
/// # Errors
///
/// A file could not be read or written, or the shared one has another size. The game's file
/// is then as it was, and the session must not [`give_out`].
pub fn take_in(
    own: &Path,
    len: usize,
    max: usize,
    write: impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    // One that is too long is not this game's; the host refuses it and says so.
    let mine = match read(own, max) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(()),
        mine => mine?,
    };
    let joined = join(mine.as_deref(), read_shared(own, len)?.as_deref(), len);
    if joined.set_aside
        && let Some(mine) = &mine
    {
        let kept = set_aside_path(own);
        if !kept.try_exists()? {
            write(&kept, mine)?;
        }
    }
    if joined.found
        && let Some(mine) = &mine
    {
        write(&shared_path(own), &mine[..len])?;
    }
    match joined.image {
        Some(image) if mine.as_ref() != Some(&image) => write(own, &image),
        _ => Ok(()),
    }
}

/// After the game's `.sav` was written with `image`: the shared file gets its first `len`
/// bytes, if it holds others.
///
/// # Errors
///
/// The shared file could not be written.
pub fn give_out(
    own: &Path,
    image: &[u8],
    len: usize,
    write: impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let Some(shared) = image.get(..len) else {
        return Ok(());
    };
    if read_shared(own, len).ok().flatten().as_deref() == Some(shared) {
        return Ok(());
    }
    write(&shared_path(own), shared)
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

    /// Two games with a different copy each, opened in turn: the first founds the shared
    /// memory, the second gets it and its own file is kept, once, and what either writes
    /// the other finds.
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
        let file = |p: &Path| std::fs::read(p).ok();
        take_in(&a, 2, 4, put).unwrap();
        assert_eq!(file(&shared_path(&a)), Some(vec![1, 1]));
        assert_eq!(file(&a), Some(vec![1, 1, 7, 7]));
        assert_eq!(file(&set_aside_path(&a)), None);
        take_in(&b, 2, 4, put).unwrap();
        assert_eq!(file(&b), Some(vec![1, 1, 8, 8]));
        assert_eq!(file(&set_aside_path(&b)), Some(vec![2, 2, 8, 8]));
        // B plays; A finds it, and is not set aside: its own copy is what it shared.
        std::fs::write(&b, [5, 5, 8, 9]).unwrap();
        give_out(&b, &[5, 5, 8, 9], 2, put).unwrap();
        take_in(&a, 2, 4, put).unwrap();
        assert_eq!(file(&a), Some(vec![5, 5, 7, 7]));
        // B's first file stays the one kept, whatever came after.
        std::fs::write(shared_path(&b), [6, 6]).unwrap();
        take_in(&b, 2, 4, put).unwrap();
        assert_eq!(file(&set_aside_path(&b)), Some(vec![2, 2, 8, 8]));
        // A game never played before starts with the shared memory.
        let new = dir.0.join("new.sav");
        take_in(&new, 2, 4, put).unwrap();
        assert_eq!(file(&new), Some(vec![6, 6]));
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
            assert!(take_in(&own, 2, 4, put).is_err());
            assert_eq!(std::fs::read(&shared).unwrap(), bad, "kept for the user");
        }
        std::fs::write(&shared, [9, 9]).unwrap();
        let no = |_: &Path, _: &[u8]| Err(io::Error::other("the disk is full"));
        assert!(take_in(&own, 2, 4, no).is_err());
        assert_eq!(std::fs::read(&own).unwrap(), [1, 1, 7, 7]);
        // A file that is no save of this game is the host's to refuse.
        std::fs::write(&own, [0; 9]).unwrap();
        take_in(&own, 2, 4, put).unwrap();
        assert_eq!(std::fs::read(&own).unwrap(), [0; 9]);
    }
}
