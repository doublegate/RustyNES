//! The save of a game whose board saves less than it did in an earlier version (v3.8.3): it is
//! copied before the game reads it, for the hosts that keep saves as files.

use std::io;
use std::path::{Path, PathBuf};

use rustynes_core::save_copy::{COPIES, Copy, place_for};

/// Where a `.sav` is kept that an earlier release wrote longer than this one does: the
/// `n`th copy, from 0.
#[must_use]
pub fn copy_path(own: &Path, n: usize) -> PathBuf {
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
pub fn keep(
    own: &Path,
    longer: usize,
    write: impl Fn(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let Some(mine) = read(own, longer)?.filter(|mine| mine.len() == longer) else {
        return Ok(());
    };
    let names = (0..COPIES).map(|n| match read(&copy_path(own, n), longer) {
        Ok(None) => Copy::Free,
        Ok(Some(bytes)) => Copy::Of(bytes),
        Err(_) => Copy::Unknown,
    });
    if let Some(n) = place_for(&mine, names).map_err(io::Error::other)? {
        write(&copy_path(own, n), &mine)?;
    }
    Ok(())
}

/// The file's bytes, `None` if there is none. At most one more than `max` is read, which
/// shows that there are too many.
fn read(path: &Path, max: usize) -> io::Result<Option<Vec<u8>>> {
    use io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared_save::write as put;

    #[test]
    fn every_longer_save_is_kept_and_none_in_anothers_place() {
        let dir = std::env::temp_dir().join(format!("rustynes-longer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let own = dir.join("game.sav");
        let kept = |n| std::fs::read(copy_path(&own, n)).ok();
        assert!(keep(&own, 4, put).is_ok(), "no file");
        std::fs::write(&own, [9; 2]).unwrap();
        keep(&own, 4, put).unwrap();
        assert_eq!(kept(0), None, "one of today's");
        // The player puts another one there later. The same one twice is kept once.
        for (save, copies) in [(1u8, 1), (1, 1), (2, 2), (1, 2), (3, 3)] {
            std::fs::write(&own, [save; 4]).unwrap();
            keep(&own, 4, put).unwrap();
            let there = (0..COPIES).filter_map(kept).count();
            assert_eq!(there, copies, "save {save}");
        }
        assert_eq!((kept(0), kept(1)), (Some(vec![1; 4]), Some(vec![2; 4])));
        // A name taken by something else is passed over, and with none left it says so.
        std::fs::create_dir(copy_path(&own, 3)).unwrap();
        for save in 4..=8 {
            std::fs::write(&own, [save; 4]).unwrap();
            keep(&own, 4, put).unwrap();
        }
        assert_eq!(kept(4), Some(vec![4; 4]));
        std::fs::write(&own, [9; 4]).unwrap();
        assert!(keep(&own, 4, put).is_err());
        assert_eq!(kept(8), Some(vec![8; 4]));
        // As when the copy cannot be written.
        std::fs::remove_file(copy_path(&own, 0)).unwrap();
        assert!(keep(&own, 4, |_, _| Err(io::Error::other("full"))).is_err());
        assert_eq!(std::fs::read(&own).unwrap(), [9; 4], "as it was");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
