//! v3.8.0 (`T-HOMEBREW-HAZARDS`) — where `rustynes test-rom --out` and
//! `rustynes hazards --json-out` may write.
//!
//! Both run in CI on a pull request's checkout, so everything below the working
//! directory is whatever the pull request's author put there. A symbolic link
//! among it must never decide where this writes.
//!
//! **The rule.** No component of the path may be `..`. From the point where the
//! path enters the working directory, no component may be a symbolic link.
//! Links above the working directory, or in a path that never enters it, are the
//! user's own (`/tmp` is one on macOS) and are followed. A directory claimed
//! for output may not be a link wherever it is, and neither may a new file; the
//! directory a new file goes in is not claimed, so `/tmp/report.json` is fine. Missing directories are created one at a time with a
//! call that fails if the name exists. The output directory must be new or
//! empty, and every file in it is created with a call that fails if the name
//! exists, which a link, dangling or not, does.
//!
//! **What it does not cover:** another process running as the same user that
//! replaces a directory between the check and the write. Nothing a checkout
//! contains can do that, and a process that can is able to write there itself.
//!
//! `.github/actions/homebrew-ci/run.sh` applies the same rule to the action's
//! `output` before it builds anything.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Component, Path, PathBuf};

/// A directory this run created, or found empty, and may write into.
#[derive(Debug)]
pub struct OutputDir(PathBuf);

impl OutputDir {
    /// Claim `path`, which is relative to the process's working directory.
    ///
    /// # Errors
    /// The path breaks the rule above, or the system refuses.
    pub fn claim(path: &Path) -> Result<Self, String> {
        Self::claim_from(&working_directory()?, path)
    }

    fn claim_from(cwd: &Path, path: &Path) -> Result<Self, String> {
        let dir = walk(cwd, path, true)?;
        let shown = path.display();
        let mut entries =
            std::fs::read_dir(&dir).map_err(|e| format!("cannot read {shown}: {e}"))?;
        if entries.next().is_some() {
            return Err(format!(
                "{shown} is not empty; name a new or empty directory"
            ));
        }
        Ok(Self(dir))
    }

    /// The path of `name` in the directory, for a writer that creates its own
    /// file exclusively.
    #[must_use]
    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Create `name` in the directory and write `bytes` to it.
    ///
    /// # Errors
    /// The name exists, or the system refuses.
    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        create_new(&self.path(name), bytes).map_err(|e| format!("{name}: {e}"))
    }
}

/// Write `bytes` to a new file at `path`, whose directory must exist and, like
/// the file, obey the rule above.
///
/// # Errors
/// The path breaks the rule, the file exists, or the system refuses.
pub fn write_new_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    write_new_file_from(&working_directory()?, path, bytes)
}

/// Whether [`write_new_file`] could create `path`, for a caller about to spend
/// time on what goes in it.
///
/// # Errors
/// The path breaks the rule, or the file exists.
pub fn check_new_file(path: &Path) -> Result<(), String> {
    let file = new_file(&working_directory()?, path)?;
    if std::fs::symlink_metadata(file).is_ok() {
        return Err(format!(
            "{} exists already; name a new file",
            path.display()
        ));
    }
    Ok(())
}

fn write_new_file_from(cwd: &Path, path: &Path, bytes: &[u8]) -> Result<(), String> {
    let shown = path.display();
    create_new(&new_file(cwd, path)?, bytes).map_err(|e| match e.kind() {
        ErrorKind::AlreadyExists => format!("{shown} exists already; name a new file"),
        _ => format!("cannot write {shown}: {e}"),
    })
}

/// Where a new file at `path` goes, with its directory checked.
fn new_file(cwd: &Path, path: &Path) -> Result<PathBuf, String> {
    let shown = path.display();
    let name = match path.components().next_back() {
        Some(Component::Normal(name)) if !names_a_directory(path) => name,
        _ => return Err(format!("{shown} names no file")),
    };
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    Ok(walk(cwd, parent, false)?.join(name))
}

/// Whether `path` ends in a separator or `.`, which `components` drops.
fn names_a_directory(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let text = text.strip_suffix('.').unwrap_or(&text);
    text.is_empty() || text.ends_with(std::path::is_separator)
}

fn working_directory() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|e| format!("no working directory: {e}"))
}

/// `O_EXCL`: fails on anything that has the name, a dangling link included.
fn create_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file: File = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(bytes);
    if written.is_err() {
        // Half a report is worse than none. The file is this call's own.
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    written
}

/// Follow `path` to a directory, one component at a time, under the rule.
/// With `claim` it is to be this run's own: the missing ones are made, and it
/// may not be a link itself, wherever it is.
fn walk(cwd: &Path, path: &Path, claim: bool) -> Result<PathBuf, String> {
    let shown = path.display();
    if path.as_os_str().is_empty() && claim {
        return Err("the output path is empty".to_owned());
    }
    let cwd = cwd
        .canonicalize()
        .map_err(|e| format!("no working directory: {e}"))?;
    // Before anything is created.
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(format!("{shown} contains `..`; name the directory itself"));
    }
    // `components` drops `.` and trailing slashes. That matters: `lstat` on
    // `link/` looks at what the link leads to.
    let parts: Vec<Component<'_>> = path.components().collect();
    let mut at = if path.is_absolute() {
        PathBuf::new()
    } else {
        cwd.clone()
    };
    for (i, part) in parts.iter().enumerate() {
        let inside = at.canonicalize().is_ok_and(|real| real.starts_with(&cwd));
        match part {
            Component::CurDir | Component::ParentDir => continue,
            Component::Prefix(_) | Component::RootDir => {
                at.push(part);
                continue;
            }
            Component::Normal(name) => at.push(name),
        }
        let last = i + 1 == parts.len();
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() && (inside || (last && claim)) => {
                return Err(format!(
                    "{shown} goes through a symbolic link, {}; name a real directory",
                    at.display()
                ));
            }
            // A link outside the working directory is the user's own.
            Ok(_) if at.is_dir() => {}
            Ok(_) => return Err(format!("{shown}: {} is not a directory", at.display())),
            Err(e) if e.kind() == ErrorKind::NotFound && claim => {
                std::fs::create_dir(&at).map_err(|e| format!("cannot create {shown}: {e}"))?;
            }
            Err(e) => return Err(format!("cannot read {}: {e}", at.display())),
        }
    }
    Ok(at)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A checkout with the traps a pull request could put in it, beside a
    /// directory that must stay empty.
    struct Checkout {
        _dir: tempfile::TempDir,
        work: PathBuf,
        outside: PathBuf,
    }

    fn checkout() -> Checkout {
        let dir = tempfile::tempdir().unwrap();
        let (work, outside) = (dir.path().join("work"), dir.path().join("outside"));
        for d in [&work, &outside, &work.join("real"), &work.join("real/deep")] {
            std::fs::create_dir(d).unwrap();
        }
        symlink(&outside, work.join("out")).unwrap();
        symlink("real", work.join("in")).unwrap();
        symlink(dir.path().join("nowhere"), work.join("dangling")).unwrap();
        symlink(&outside, work.join("real/hop")).unwrap();
        std::fs::write(work.join("file"), "x").unwrap();
        Checkout {
            _dir: dir,
            work,
            outside,
        }
    }

    fn is_empty(dir: &Path) -> bool {
        std::fs::read_dir(dir).unwrap().next().is_none()
    }

    #[test]
    fn every_way_through_a_link_is_refused() {
        let c = checkout();
        let absolute = c.work.join("out/sub");
        for path in [
            "out",
            "out/",
            "out//",
            "out/.",
            "./out",
            "out/sub",
            "out/sub/deeper",
            "in",
            "in/",
            "in/deep",
            "in/new",
            "real/hop",
            "real/hop/new",
            "dangling",
            "dangling/",
            "dangling/sub",
            absolute.to_str().unwrap(),
        ] {
            let error = OutputDir::claim_from(&c.work, Path::new(path)).unwrap_err();
            assert!(error.contains("symbolic link"), "{path}: {error}");
        }
        assert!(is_empty(&c.outside) && is_empty(&c.work.join("real/deep")));
        assert!(!c.work.join("../nowhere").exists());
        assert!(!c.work.join("real/new").exists());
    }

    /// The working directory may itself be reached through a link, and the
    /// output named by that spelling: the link above is the user's, the ones
    /// below still are not.
    #[test]
    fn a_link_above_the_working_directory_is_the_users_own() {
        let c = checkout();
        let alias = c.outside.parent().unwrap().join("alias");
        symlink(&c.work, &alias).unwrap();
        assert!(OutputDir::claim_from(&c.work, &alias.join("fresh")).is_ok());
        assert!(OutputDir::claim_from(&alias, Path::new("fresh2")).is_ok());
        for cwd in [&c.work, &alias] {
            let error = OutputDir::claim_from(cwd, &alias.join("out/sub")).unwrap_err();
            assert!(error.contains("symbolic link"), "{error}");
        }
        // A path that never enters the working directory may cross a link, but
        // the directory itself may not be one.
        let other = c.outside.parent().unwrap().join("other");
        symlink(&c.outside, &other).unwrap();
        assert!(OutputDir::claim_from(&c.work, &other).is_err());
        assert!(OutputDir::claim_from(&c.work, &other.join("sub")).is_ok());
    }

    #[test]
    fn dots_files_and_full_directories_are_refused() {
        let c = checkout();
        for (path, why) in [
            ("..", "`..`"),
            ("real/../fresh", "`..`"),
            ("in/../fresh", "`..`"),
            ("", "empty"),
            (".", "not empty"),
            ("file", "not a directory"),
            ("file/", "not a directory"),
            ("file/sub", "not a directory"),
            ("real", "not empty"),
        ] {
            let error = OutputDir::claim_from(&c.work, Path::new(path)).unwrap_err();
            assert!(error.contains(why), "{path}: {error}");
        }
        assert!(!c.work.join("fresh").exists());
    }

    #[test]
    fn new_and_empty_directories_are_claimed_and_files_never_replaced() {
        let c = checkout();
        for path in ["real/deep", "real/new/", "./a/b/c/", "d"] {
            let out = OutputDir::claim_from(&c.work, Path::new(path)).unwrap();
            out.write("x", b"1").unwrap();
            assert!(out.write("x", b"2").is_err(), "{path}");
            assert_eq!(std::fs::read(c.work.join(path).join("x")).unwrap(), b"1");
        }
    }

    #[test]
    fn a_new_file_obeys_the_same_rule() {
        let c = checkout();
        symlink(c.outside.join("victim"), c.work.join("report")).unwrap();
        let write = |p: &str| write_new_file_from(&c.work, Path::new(p), b"{}");
        for path in ["report", "out/r", "in/r", "dangling/r", "real/hop/r"] {
            assert!(write(path).is_err(), "{path}");
        }
        for path in ["file", "real/../r", "..", "", "missing/r"] {
            assert!(write(path).is_err(), "{path}");
        }
        assert!(is_empty(&c.outside));
        for path in ["r/", "r/.", "real/r//", "file/"] {
            assert!(write(path).unwrap_err().contains("names no file"), "{path}");
        }
        write("real/r").unwrap();
        write("r").unwrap();
        assert!(write("r").unwrap_err().contains("exists already"));
    }

    /// `/tmp` on macOS: the directory a report goes in may be a link of the
    /// user's, outside the working directory. One inside may not, however the
    /// path gets there, and the file may be one nowhere.
    #[test]
    fn a_report_may_go_through_the_users_own_link() {
        let c = checkout();
        let tmp = c.outside.parent().unwrap().join("tmp");
        symlink(&c.outside, &tmp).unwrap();
        let write = |path: &Path| write_new_file_from(&c.work, path, b"{}");
        write(&tmp.join("r.json")).unwrap();
        assert_eq!(std::fs::read(c.outside.join("r.json")).unwrap(), b"{}");
        // It is still not a directory to claim.
        assert!(OutputDir::claim_from(&c.work, &tmp).is_err());

        symlink(c.outside.join("victim"), c.outside.join("link.json")).unwrap();
        for file in [tmp.join("link.json"), c.outside.join("link.json")] {
            let error = write(&file).unwrap_err();
            assert!(error.contains("exists already"), "{error}");
        }
        assert!(!c.outside.join("victim").exists());

        // Into the working directory through the user's link, then through one
        // of the checkout's.
        let alias = c.outside.parent().unwrap().join("alias");
        symlink(&c.work, &alias).unwrap();
        write(&alias.join("r.json")).unwrap();
        for parent in ["in", "out", "real/hop"] {
            for from in [&c.work, &alias] {
                let error = write(&from.join(parent).join("r")).unwrap_err();
                assert!(error.contains("symbolic link"), "{parent}: {error}");
            }
        }
        assert!(!c.outside.join("r").exists() && !c.work.join("real/r").exists());
    }
}
