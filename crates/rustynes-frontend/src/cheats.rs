//! Per-ROM Game Genie cheat persistence (v1.6.0 Sprint 1).
//!
//! Cheats are stored under the data directory keyed by ROM SHA-256, in the
//! same one-directory-per-ROM spirit as the save-state slots:
//!
//! ```text
//! <data_dir>/cheats/<rom_sha256_hex>.toml
//! ```
//!
//! The file is a list of `{ code, enabled }` entries:
//!
//! ```toml
//! [[cheats]]
//! code = "SXIOPO"
//! enabled = true
//!
//! [[raw]]
//! address = 0x0042
//! value = 0x0A
//! compare = 0x03
//! enabled = true
//! ```
//!
//! Game Genie codes live in the `[[cheats]]` array; raw RAM cheats
//! (GameShark-style: write `value` to `$address` after every frame, optionally
//! gated on the current byte equalling `compare`) live in the `[[raw]]` array.
//! The `raw` field is `#[serde(default)]` so a cheat file written before
//! v1.7.0 (no `raw` key) still loads as an empty raw list.
//!
//! The cheats themselves are a runtime overlay on `rustynes_core::Nes` (NOT part
//! of the save-state); the on-disk file just lets the same set persist across
//! sessions for a given ROM. Loading and saving are native-only — the wasm32
//! build has no filesystem, so [`load`] / [`save`] are gated off there and the
//! in-memory editing (in the cheat panel) still works.

#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
use crate::save_state::hex_sha256;

/// One persisted cheat: the canonical Game Genie code string plus whether it
/// is currently applied to the running emulator.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheatEntry {
    /// Canonical (upper-case) 6- or 8-character Game Genie code.
    pub code: String,
    /// Whether this code is currently applied to the running `Nes`.
    pub enabled: bool,
}

/// One persisted raw RAM cheat (GameShark-style, v1.7.0): write `value` to the
/// CPU work-RAM byte at `address` after every produced frame, optionally only
/// when the current byte equals `compare`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RawCheat {
    /// CPU work-RAM address (`$0000-$1FFF`; the core no-ops outside that range).
    pub address: u16,
    /// Byte value to poke into RAM.
    pub value: u8,
    /// Optional compare byte: when `Some(c)`, only poke when the current RAM
    /// byte equals `c` (a `GameShark` "if equals" cheat). `None` pokes always.
    #[serde(default)]
    pub compare: Option<u8>,
    /// Whether this raw cheat is currently applied to the running `Nes`.
    pub enabled: bool,
}

/// On-disk schema: a list of cheats for one ROM. Only the native `load`/`save`
/// paths construct it (cheat files are not persisted on wasm), so it is
/// `cfg`-gated out of the wasm build to avoid a `dead_code` warning there.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
struct CheatFile {
    /// The Game Genie cheat entries (TOML `[[cheats]]` array of tables).
    #[serde(default)]
    cheats: Vec<CheatEntry>,
    /// The raw RAM cheat entries (TOML `[[raw]]` array of tables). v1.7.0;
    /// `#[serde(default)]` so older Game-Genie-only files (no `raw` key) load.
    #[serde(default)]
    raw: Vec<RawCheat>,
}

/// Compute the cheat-file path for `(data_dir, rom_sha256)`.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn cheat_path(data_dir: &Path, rom_sha256: &[u8; 32]) -> PathBuf {
    data_dir
        .join("cheats")
        .join(format!("{}.toml", hex_sha256(rom_sha256)))
}

/// Both cheat lists for one ROM, as loaded from / saved to the per-ROM file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cheats {
    /// Game Genie codes.
    pub genie: Vec<CheatEntry>,
    /// Raw RAM cheats (v1.7.0).
    pub raw: Vec<RawCheat>,
}

/// Load the persisted cheats for the ROM identified by `rom_sha256`.
///
/// A missing file yields empty lists (no cheats configured yet). An
/// unreadable or syntactically-invalid file logs a warning and yields empty
/// lists so a corrupt cheat file never blocks loading a ROM. A pre-v1.7.0 file
/// (Game Genie only, no `raw` key) loads with an empty raw list.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn load(data_dir: &Path, rom_sha256: &[u8; 32]) -> Cheats {
    let path = cheat_path(data_dir, rom_sha256);
    let bytes = match crate::bounded_read::read_to_string(&path) {
        Ok(b) => b,
        Err(ref e) if e.kind() == std::io::ErrorKind::NotFound => return Cheats::default(),
        Err(e) => {
            eprintln!(
                "rustynes: cheats {} unreadable, ignoring: {e}",
                path.display()
            );
            return Cheats::default();
        }
    };
    match toml::from_str::<CheatFile>(&bytes) {
        Ok(f) => Cheats {
            genie: f.cheats,
            raw: f.raw,
        },
        Err(e) => {
            eprintln!(
                "rustynes: cheats {} unparseable, ignoring: {e}",
                path.display()
            );
            Cheats::default()
        }
    }
}

/// Persist both cheat lists for the ROM identified by `rom_sha256`, creating
/// the `cheats` directory if missing. Best-effort: failures are logged, not
/// fatal.
#[cfg(not(target_arch = "wasm32"))]
/// Persist a ROM's cheat lists.
///
/// # Errors
///
/// Returns the underlying [`std::io::Error`] if the directory cannot be created
/// or the file cannot be written, and an [`std::io::ErrorKind::InvalidData`]
/// error if the lists cannot be serialized.
///
/// The error PROPAGATES rather than being printed. It used to go to `stderr`,
/// which on a windowed build nobody is reading — the user saw a cheat list that
/// looked saved and was not. Same defect class as the latency-config save fixed
/// in #411, and the same fix: hand it to a caller that can show it.
pub fn save(
    data_dir: &Path,
    rom_sha256: &[u8; 32],
    genie: &[CheatEntry],
    raw: &[RawCheat],
) -> std::io::Result<()> {
    let path = cheat_path(data_dir, rom_sha256);
    // v3.8.2 — a file that is there and did not parse read as an empty list. It is
    // the player's: set it aside before a new one takes its place, and if that
    // fails, leave it. The same goes for something too large to be a cheat list,
    // which is not read, and for something that is not a file.
    match crate::bounded_read::read(&path) {
        Ok(old) => {
            let parses =
                core::str::from_utf8(&old).is_ok_and(|t| toml::from_str::<CheatFile>(t).is_ok());
            if !parses {
                crate::atomic_write::set_aside(&path, &old)?;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    // No `create_dir_all` here: `write_atomic` creates the parent itself, and doing
    // it twice meant a failure surfaced with one function's path context or the
    // other's depending on which won. Removed on review, matching `save_state.rs`.
    let file = CheatFile {
        cheats: genie.to_vec(),
        raw: raw.to_vec(),
    };
    // A serialization failure is not an I/O failure, but the caller has one error
    // channel and one thing to tell the user -- "your cheats did not save" -- so it
    // is mapped rather than given a bespoke error type for a case that cannot
    // happen with these types.
    let text = toml::to_string_pretty(&file)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    // Atomic + durable, via the shared helper (v2.4.0 item C). This was
    // `fs::write`, so an interruption truncated the user's whole cheat
    // list for that ROM.
    crate::atomic_write::write_atomic(&path, text.as_bytes())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    const fn h(byte: u8) -> [u8; 32] {
        [byte; 32]
    }

    /// A cheat file with a mistake in it reads as empty. The next change of a
    /// cheat then replaced it, and the whole list was gone.
    #[test]
    fn a_file_that_does_not_parse_is_set_aside_not_replaced() {
        let tmp = TempDir::new().unwrap();
        let path = cheat_path(tmp.path(), &h(0x07));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mine = "[[cheats]]\ncode = \"SXIOPO\"\nenabled = yes\n";
        fs::write(&path, mine).unwrap();
        assert_eq!(load(tmp.path(), &h(0x07)).genie, [] as [CheatEntry; 0]);
        save(tmp.path(), &h(0x07), &[], &[]).unwrap();
        let mut aside = path.into_os_string();
        aside.push(".corrupt.bak");
        assert_eq!(fs::read_to_string(&aside).unwrap(), mine);
        // A second damaged file does not take the first one's copy; the same one
        // again needs no other.
        let path = cheat_path(tmp.path(), &h(0x07));
        for text in ["second = [", "second = ["] {
            fs::write(&path, text).unwrap();
            save(tmp.path(), &h(0x07), &[], &[]).unwrap();
        }
        assert_eq!(fs::read_to_string(&aside).unwrap(), mine);
        let mut second = path.into_os_string();
        second.push(".corrupt.2.bak");
        assert_eq!(fs::read_to_string(&second).unwrap(), "second = [");
        // A later save of a good file leaves the copy alone.
        save(tmp.path(), &h(0x07), &[], &[]).unwrap();
        assert_eq!(fs::read_to_string(&aside).unwrap(), mine);
        // The file and the two copies.
        let there = fs::read_dir(Path::new(&aside).parent().unwrap()).unwrap();
        assert_eq!(there.count(), 3);
    }

    /// What stands in the list's place and cannot be one is neither read whole nor
    /// written over: 64 MiB is the most any file of the player's is read for.
    #[cfg(unix)]
    #[test]
    fn something_too_large_to_be_a_list_is_left_alone() {
        let tmp = TempDir::new().unwrap();
        let path = cheat_path(tmp.path(), &h(0x08));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let size = crate::bounded_read::MAX_USER_FILE + 1;
        fs::File::create(&path).unwrap().set_len(size).unwrap(); // takes no disk space
        assert_eq!(load(tmp.path(), &h(0x08)).genie, [] as [CheatEntry; 0]);
        let refused = save(tmp.path(), &h(0x08), &[], &[]).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{refused}");
        assert_eq!(fs::metadata(&path).unwrap().len(), size);
        let there = fs::read_dir(path.parent().unwrap()).unwrap();
        assert_eq!(there.count(), 1, "no copy of it either");
    }

    #[test]
    fn load_missing_file_is_empty() {
        let tmp = TempDir::new().unwrap();
        let back = load(tmp.path(), &h(0x00));
        assert_eq!(back.genie, [] as [crate::cheats::CheatEntry; 0]);
        assert_eq!(back.raw, [] as [crate::cheats::RawCheat; 0]);
    }

    #[test]
    fn save_then_load_round_trips() {
        let tmp = TempDir::new().unwrap();
        let genie = vec![
            CheatEntry {
                code: "SXIOPO".into(),
                enabled: true,
            },
            CheatEntry {
                code: "GXSOPO".into(),
                enabled: false,
            },
        ];
        let raw = vec![
            RawCheat {
                address: 0x0042,
                value: 0x0A,
                compare: None,
                enabled: true,
            },
            RawCheat {
                address: 0x07FF,
                value: 0xFF,
                compare: Some(0x03),
                enabled: false,
            },
        ];
        save(tmp.path(), &h(0x42), &genie, &raw).expect("save");
        let back = load(tmp.path(), &h(0x42));
        assert_eq!(back.genie, genie);
        assert_eq!(back.raw, raw);
    }

    #[test]
    fn separate_roms_dont_collide() {
        let tmp = TempDir::new().unwrap();
        save(
            tmp.path(),
            &h(0x01),
            &[CheatEntry {
                code: "AAAAAA".into(),
                enabled: true,
            }],
            &[],
        )
        .expect("save");
        save(
            tmp.path(),
            &h(0x02),
            &[CheatEntry {
                code: "BBBBBB".into(),
                enabled: true,
            }],
            &[],
        )
        .expect("save");
        assert_eq!(load(tmp.path(), &h(0x01)).genie[0].code, "AAAAAA");
        assert_eq!(load(tmp.path(), &h(0x02)).genie[0].code, "BBBBBB");
    }

    #[test]
    fn corrupt_file_yields_empty() {
        let tmp = TempDir::new().unwrap();
        let path = cheat_path(tmp.path(), &h(0x07));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "this is = = not toml").unwrap();
        let back = load(tmp.path(), &h(0x07));
        assert_eq!(back.genie, [] as [crate::cheats::CheatEntry; 0]);
        assert_eq!(back.raw, [] as [crate::cheats::RawCheat; 0]);
    }

    /// Back-compat: a pre-v1.7.0 cheat file (Game Genie only, no `raw` key)
    /// still loads — the `raw` list comes back empty.
    #[test]
    fn legacy_file_without_raw_key_still_loads() {
        let tmp = TempDir::new().unwrap();
        let path = cheat_path(tmp.path(), &h(0x09));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Exactly the schema written before raw RAM cheats existed.
        fs::write(&path, "[[cheats]]\ncode = \"SXIOPO\"\nenabled = true\n").unwrap();
        let back = load(tmp.path(), &h(0x09));
        assert_eq!(back.genie.len(), 1);
        assert_eq!(back.genie[0].code, "SXIOPO");
        assert!(back.genie[0].enabled);
        assert_eq!(back.raw, [] as [crate::cheats::RawCheat; 0]);
    }

    /// A raw cheat with no `compare` key deserializes to `compare: None`.
    #[test]
    fn raw_cheat_without_compare_loads_as_none() {
        let tmp = TempDir::new().unwrap();
        let path = cheat_path(tmp.path(), &h(0x0A));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "[[raw]]\naddress = 66\nvalue = 10\nenabled = true\n").unwrap();
        let back = load(tmp.path(), &h(0x0A));
        assert_eq!(back.raw.len(), 1);
        assert_eq!(back.raw[0].address, 66);
        assert_eq!(back.raw[0].value, 10);
        assert_eq!(back.raw[0].compare, None);
        assert!(back.raw[0].enabled);
    }

    /// A save that cannot happen must REPORT, not print.
    ///
    /// The error used to go to `stderr`, which nobody reads on a windowed build,
    /// so a failed save looked exactly like a successful one and the user lost
    /// their cheat list for that ROM. Raised as blocking in three consecutive
    /// review rounds before the deferral stopped being defensible -- the panel
    /// already had an error-display idiom, so "it needs UI plumbing" was wrong.
    ///
    /// Forced by pointing the data dir at a FILE: `create_dir_all` then cannot
    /// create the parent, which is the first fallible step.
    #[test]
    fn a_save_that_cannot_happen_returns_an_error() {
        let tmp = TempDir::new().unwrap();
        let blocker = tmp.path().join("not-a-dir");
        std::fs::write(&blocker, b"x").expect("seed");

        let e = save(
            &blocker,
            &h(0x99),
            &[CheatEntry {
                code: "AAAAAA".into(),
                enabled: true,
            }],
            &[],
        )
        .expect_err("saving under a regular file must fail, not print and return");
        assert!(
            matches!(
                e.kind(),
                std::io::ErrorKind::NotADirectory | std::io::ErrorKind::AlreadyExists
            ),
            "unexpected kind {:?}; the point is that SOME error reaches the caller",
            e.kind()
        );
    }
}
