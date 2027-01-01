// SPDX-License-Identifier: GPL-3.0-or-later
//! Cartridge battery RAM, persisted to disk (v2.7.3 "Hearth", frontend ledger
//! FE-01).
//!
//! # What was missing
//!
//! A cartridge with a battery keeps its save RAM when the console is off. The
//! core exposes that RAM through [`rustynes_core::Nes::sram`]; v2.7.1 made every board that has
//! it expose it there. But until v2.7.3 **nothing in the desktop frontend read
//! it**: the libretro core handed it to RetroArch as the `.srm`, the test harness
//! checked it, and the desktop app wrote only the FDS writable-disk sidecar. An
//! in-game save on the desktop survived only inside a save state, and a player
//! who saved, quit and relaunched found the save gone.
//!
//! # The four rules (from review on #549)
//!
//! 1. **Gate on the battery bit, not on `sram()`.** Several boards expose work
//!    RAM through `sram()` whatever the header says: NROM returns 8 KiB for every
//!    image, and MMC1 / MMC3 allocate RAM by default. Keyed on a non-empty slice,
//!    a volatile cartridge would acquire a save it never had and restore stale RAM
//!    across power cycles. [`rustynes_core::Nes::has_battery`] is the header's flags-6 bit 1.
//! 2. **Key the file by [`rustynes_core::Nes::rom_sha256`]**, the hash save states already use:
//!    `<data_dir>/battery/<hex>.sav`. The hash includes the header, so correcting
//!    a header produces a new key; the old file is left in place, not deleted.
//! 3. **"Dirty" is equality with the last write.** The core has no save-RAM dirty
//!    latch, and adding one would be an API change for every mapper. The frontend
//!    does not need it: [`crate::battery_save::BatterySave::flush`] compares the live bytes with a copy
//!    of what it last wrote, and writes only on a difference. The comparison runs
//!    at most once per [`crate::battery_save::CHECK_PERIOD_FRAMES`] produced frames, so a game that
//!    treats its battery RAM as scratch memory costs one write a second, not
//!    sixty. Unload, ROM switch and exit flush unconditionally (`force`), which
//!    still skips the write when nothing changed.
//! 4. **Test first**: the tests below run a program that writes its save RAM,
//!    rebuild the console from the same ROM, and require the bytes back.
//!
//! # Never clobber a save that was not read
//!
//! The one outcome worse than no persistence is overwriting a good save with
//! power-on zeros. So [`crate::battery_save::BatterySave::attach`] refuses to arm itself when an
//! existing file cannot be used: an I/O error other than "not found", or a file
//! whose length is not the cartridge's save size (a different board revision, a
//! truncated copy, or another emulator's format; since v3.4.0 the board names
//! the sizes it takes, `Nes::accepts_save_len`, so a save layout that grew in a
//! release still loads its earlier file). The file is left untouched and
//! the session simply is not persisted. The baseline copy is taken **after** the
//! load, so an attached session never rewrites the bytes it just read.
//!
//! # Threading
//!
//! Everything here runs under the `EmuCore` lock the caller already holds, for
//! the time of a slice comparison (and, on a change, one atomic file write).
//! [`crate::atomic_write::write_atomic`] supplies the durability: a crash mid-write
//! leaves the previous save, never a truncated one.
//!
//! # The policy is shared (v2.9.7)
//!
//! Rules 1 and 3 and the period now live in [`crate::battery_policy`], which
//! the web build's IndexedDB store (`web_battery`) uses too. This module keeps
//! what is specific to a file: the path, the size check against the file's
//! metadata, the bounded read, and the atomic write.

use std::io;
use std::path::{Path, PathBuf};

use rustynes_core::Nes;

use crate::battery_policy::BatteryPolicy;
use rustynes_core::shared_save::image;
use rustynes_gamedb::longer_save::{self, NotKept};
use rustynes_gamedb::shared_save::{self, MainUnit};

/// How often, in produced frames, the periodic flush compares the live save
/// RAM with the last write. Re-exported from [`crate::battery_policy`], which
/// the desktop and web stores share.
pub use crate::battery_policy::CHECK_PERIOD_FRAMES;

/// The directory under the frontend's data dir that holds `.sav` files.
pub const BATTERY_DIR: &str = "battery";

/// The `.sav` path for a ROM hash: `<data_dir>/battery/<hex>.sav`.
#[must_use]
pub fn sav_path(data_dir: &Path, rom_sha256: &[u8; 32]) -> PathBuf {
    data_dir
        .join(BATTERY_DIR)
        .join(format!("{}.sav", crate::save_state::hex_sha256(rom_sha256)))
}

/// Why a battery-backed cartridge is running without persistence this session.
/// Surfaced in the log so a missing save is explainable rather than silent.
#[derive(Debug)]
pub enum AttachError {
    /// The `.sav` exists but could not be read.
    Unreadable(PathBuf, io::Error),
    /// The `.sav` exists but its length is not this cartridge's save size.
    WrongSize {
        /// The file.
        path: PathBuf,
        /// Its length.
        found: u64,
        /// The cartridge's `sram()` length.
        expected: usize,
    },
    /// The `.sav` is one of an earlier version, longer than this one writes, and could not
    /// be copied first ([`longer_save::keep`]).
    NotCopied(PathBuf, io::Error),
}

impl core::fmt::Display for AttachError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unreadable(p, e) => write!(f, "{} is unreadable ({e})", p.display()),
            Self::NotCopied(p, e) => write!(
                f,
                "{} is a save of an earlier version and could not be copied ({e})",
                p.display()
            ),
            Self::WrongSize {
                path,
                found,
                expected,
            } => write!(
                f,
                "{} is {found} bytes, but this cartridge saves {expected}",
                path.display()
            ),
        }
    }
}

/// A `.sav` write taken by [`BatterySave::due_write`]: the path and a copy of
/// the save RAM, so it can be written without holding the emulator.
#[derive(Debug)]
pub struct BatteryWrite {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
    /// v3.8.3: the Datach's memory, for its own file.
    unit: Option<(MainUnit, Vec<u8>)>,
    /// Whether [`Self::write`] stored each of the two.
    stored: (bool, bool),
}

impl BatteryWrite {
    /// Write the bytes durably (`write_atomic`), creating the directory.
    ///
    /// # Errors
    ///
    /// The directory creation or the atomic write failed.
    pub fn write(&mut self) -> io::Result<()> {
        let write = |path: &Path, bytes: &[u8]| {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            crate::atomic_write::write_atomic(path, bytes)
        };
        let own = self.bytes.as_ref().map_or(Ok(()), |b| write(&self.path, b));
        // Both are tried: one that fails does not keep the other from being written.
        let unit = self
            .unit
            .as_ref()
            .map_or(Ok(()), |(unit, main)| unit.store(main, write));
        self.stored = (own.is_ok(), unit.is_ok());
        let unit = unit.map_err(|e| io::Error::new(e.kind(), format!("the Datach's memory: {e}")));
        match (own, unit) {
            (Err(own), Err(unit)) => Err(io::Error::new(own.kind(), format!("{own}; {unit}"))),
            (own, unit) => own.and(unit),
        }
    }

    /// The file it writes.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Read at most `limit` bytes of `path`.
fn read_at_most(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// One cartridge's battery RAM, bound to its `.sav` file.
#[derive(Debug)]
pub struct BatterySave {
    path: PathBuf,
    /// v3.8.3: how a Datach game's own file begins, which stays as it is
    /// ([`rustynes_core::shared_save`]). Empty for every other game.
    head: Vec<u8>,
    /// v3.8.3: the session with the Datach's memory. `None` for every other game, and
    /// when the file of that memory cannot be used.
    unit: Option<MainUnit>,
    /// Why it cannot, until it is said.
    trouble: Option<String>,
    policy: BatteryPolicy,
}

impl BatterySave {
    /// Bind `nes`'s battery RAM to `<data_dir>/battery/<sha>.sav`, loading the
    /// file into the cartridge when one exists.
    ///
    /// Returns `Ok(None)` for a cartridge with nothing to persist: no battery
    /// bit, or empty `save_data()`. Returns `Err` when a file exists but cannot be
    /// used; in that case nothing is loaded and nothing will be written, so the
    /// file survives for the user to inspect.
    ///
    /// # Errors
    ///
    /// [`AttachError`] as described above.
    pub fn attach(nes: &mut Nes, data_dir: &Path) -> Result<Option<Self>, AttachError> {
        // `save_data()`, not `sram()`: on a self-flashable board (GTROM, a
        // flashable UNROM 512) the save is the flash image, not `$6000` RAM.
        if !crate::battery_policy::persists(nes) {
            return Ok(None);
        }
        let path = sav_path(data_dir, nes.rom_sha256());
        let expected = nes.save_data().len();
        // Size first, from the metadata: reading a file of the wrong size in
        // full would let a huge or corrupt `.sav` allocate without bound
        // before being refused (review on #551). v3.4.0: "the right size" is
        // the board's to say (`Nes::accepts_save_len`): mapper 157 with the
        // cartridge's X24C01 also takes the shorter file v3.3.0 wrote, and an
        // MMC1 board with two RAM chips the longer one of up to v3.8.2, which
        // is kept as it was. v3.8.4: an MMC5 with an iNES 1.0 header takes one of
        // 64 KiB, and goes on with that.
        if let Some(longer) = nes.longer_save_len() {
            let write = crate::atomic_write::write_atomic;
            match longer_save::keep(&path, longer, write) {
                Ok(()) => {}
                Err(NotKept::Unreadable(e)) => return Err(AttachError::Unreadable(path, e)),
                Err(NotKept::NotCopied(e)) => return Err(AttachError::NotCopied(path, e)),
            }
        }
        let accepted = |len: u64| usize::try_from(len).is_ok_and(|n| nes.accepts_save_len(n));
        match std::fs::metadata(&path) {
            Ok(meta) if !accepted(meta.len()) => {
                return Err(AttachError::WrongSize {
                    path,
                    found: meta.len(),
                    expected,
                });
            }
            // Read through `take(len + 1)`: a file that grows between the
            // metadata check and the read cannot allocate past one byte over,
            // and that byte is what shows it changed (agy round 3 on #551).
            // The board loads it (`Nes::load_save_data`), refusing a length it
            // does not take, so a file that changed size in between is caught
            // there.
            Ok(meta) => match read_at_most(&path, meta.len().saturating_add(1)) {
                Ok(bytes) if nes.load_save_data(&bytes) => {}
                // Changed size between the two calls.
                Ok(bytes) => {
                    return Err(AttachError::WrongSize {
                        path,
                        found: bytes.len() as u64,
                        expected,
                    });
                }
                Err(e) => return Err(AttachError::Unreadable(path, e)),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(AttachError::Unreadable(path, e)),
        }
        // v3.8.3: a Datach game finds the adapter's memory as the last game left it. Its own
        // file still begins with that memory as it was before, and goes on doing so.
        let len = nes.shared_save_len();
        let head = nes.save_data()[..len].to_vec();
        let own = nes.save_data().to_vec();
        let opened = (len > 0).then(|| MainUnit::open(&path, &mut nes.save_data_mut()[..len]));
        let (unit, trouble) = match opened {
            Some(Err(e)) => (None, Some(shared_save::trouble(&e))),
            opened => (opened.and_then(Result::ok), None),
        };
        // The baseline is the live bytes, so they are clean (attaching a save
        // through `save_data_mut` marked a tracking board dirty).
        nes.clear_save_data_dirty();
        Ok(Some(Self {
            path,
            head,
            unit,
            trouble,
            policy: BatteryPolicy::new(own),
        }))
    }

    /// Why what this game leaves in the Datach's memory is not saved, if it is not.
    pub const fn take_trouble(&mut self) -> Option<String> {
        self.trouble.take()
    }

    /// The save as the file holds it: the bytes last written or read.
    #[must_use]
    pub fn baseline(&self) -> &[u8] {
        self.policy.baseline()
    }

    /// The file this session writes to.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The write that is due now, if any: a copy of the live save RAM when it
    /// differs from the last write.
    ///
    /// Without `force`, the comparison runs only every [`CHECK_PERIOD_FRAMES`]
    /// calls (one call per produced frame); with it, it runs now.
    ///
    /// Split from the write itself so the caller can take this under the
    /// emulator lock and write with the lock RELEASED: a durable write
    /// includes an fsync, and holding the lock across it stalled the emulation
    /// thread for as long as the disk took (review on #551). Report the
    /// outcome with [`Self::written`].
    pub fn due_write(&mut self, nes: &mut Nes, force: bool) -> Option<BatteryWrite> {
        let (bytes, unit) = if self.head.is_empty() {
            (Some(self.policy.due_and_mark_clean(nes, force)?), None)
        } else if self.policy.tick(force) {
            let (ram, len) = (nes.save_data(), self.head.len());
            let own = image(&self.head, ram);
            let own = self.policy.differs(&own, None).then_some(own);
            let unit = self.unit.as_ref().filter(|unit| unit.due(&ram[..len]));
            (own, unit.map(|unit| (unit.clone(), ram[..len].to_vec())))
        } else {
            return None;
        };
        (bytes.is_some() || unit.is_some()).then(|| BatteryWrite {
            path: self.path.clone(),
            bytes,
            unit,
            stored: (false, false),
        })
    }

    /// Record a finished [`BatteryWrite`]: on success its bytes become the
    /// baseline; on failure the baseline stays, so the next comparison retries.
    /// A write taken for a different file (the ROM changed while it was in
    /// flight) is ignored.
    ///
    /// Returns `true` when this is the first failure after a success (or after
    /// attaching), so the caller can tell the player once; the retries that
    /// follow return `false` until a write succeeds again.
    pub fn written(&mut self, write: BatteryWrite) -> bool {
        if write.path != self.path {
            return false;
        }
        let (own_ok, unit_ok) = write.stored;
        let own = write
            .bytes
            .is_some_and(|own| self.policy.written(own, own_ok));
        let unit = match (write.unit, &mut self.unit) {
            (Some((of, main)), Some(unit)) => unit.stored(&of, &main, unit_ok),
            _ => false,
        };
        own || unit
    }

    /// Write the live save RAM now if it differs from the last write:
    /// [`Self::due_write`], the write, and [`Self::written`] in one call. For
    /// the unload / switch / exit paths, and tests.
    ///
    /// # Errors
    ///
    /// The directory creation or the atomic write failed. The baseline is not
    /// advanced, so the next flush retries.
    pub fn flush(&mut self, nes: &mut Nes, force: bool) -> io::Result<bool> {
        let Some(mut write) = self.due_write(nes, force) else {
            return Ok(false);
        };
        let result = write.write();
        let wrote = result.is_ok();
        let _first_failure = self.written(write);
        result.map(|()| wrote)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NROM, 16 KiB PRG, 8 KiB CHR, with or without the battery bit. The
    /// program writes `$A5` to `$6000`, then increments `$6001` forever, so the
    /// save RAM keeps changing:
    ///
    /// ```text
    /// C000: A9 A5     LDA #$A5
    ///       8D 00 60  STA $6000
    /// C005: EE 01 60  INC $6001
    ///       4C 05 C0  JMP $C005
    /// ```
    fn rom(battery: bool) -> Vec<u8> {
        let mut v = b"NES\x1A".to_vec();
        v.extend_from_slice(&[1, 1, if battery { 0x02 } else { 0 }, 0]);
        v.resize(16, 0);
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..11].copy_from_slice(&[
            0xA9, 0xA5, 0x8D, 0x00, 0x60, 0xEE, 0x01, 0x60, 0x4C, 0x05, 0xC0,
        ]);
        prg[0x3FFC] = 0x00; // reset vector -> $C000
        prg[0x3FFD] = 0xC0;
        v.extend_from_slice(&prg);
        v.extend(core::iter::repeat_n(0u8, 0x2000));
        v
    }

    #[test]
    fn a_battery_save_survives_a_relaunch() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = rom(true);

        // Session 1: the game writes its save RAM; the session ends (unload).
        let mut nes = Nes::from_rom(&bytes).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path())
            .unwrap()
            .expect("a battery cart is persisted");
        for _ in 0..3 {
            nes.run_frame();
        }
        assert_eq!(nes.sram()[0], 0xA5, "the program ran");
        let written = nes.sram()[..2].to_vec();
        assert!(
            save.flush(&mut nes, true).unwrap(),
            "unload writes the change"
        );
        assert!(save.path().exists());

        // Session 2: a fresh console from the same ROM gets the bytes back,
        // before its first frame.
        let mut again = Nes::from_rom(&bytes).unwrap();
        assert_eq!(again.sram()[0], 0, "power-on RAM is blank");
        let _ = BatterySave::attach(&mut again, dir.path()).unwrap();
        assert_eq!(&again.sram()[..2], written.as_slice(), "the save came back");
    }

    /// v2.9.0 — a power cycle (F3, the menu's Power Cycle) must not erase the
    /// save. `Bus::power_cycle` rebuilt the mapper, which zeroed battery
    /// PRG-RAM ("a battery-pull", its comment said, written when `RustyNES`
    /// persisted no battery saves). From v2.7.3 the writer compares the live
    /// RAM with the last write, found the zeros different, and wrote them over
    /// the `.sav`. A console keeps battery RAM across power-off; so must this.
    #[test]
    fn a_power_cycle_keeps_the_save() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        for _ in 0..3 {
            nes.run_frame();
        }
        assert!(save.flush(&mut nes, true).unwrap());
        let saved = std::fs::read(save.path()).unwrap();
        assert_eq!(saved[0], 0xA5, "the program's save reached the file");

        nes.power_cycle();
        assert_eq!(nes.sram()[0], 0xA5, "battery RAM survives the power cycle");
        let _ = save.flush(&mut nes, true).unwrap();
        assert_eq!(
            std::fs::read(save.path()).unwrap(),
            saved,
            "the file still holds the save"
        );
    }

    #[test]
    fn a_cart_without_a_battery_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = Nes::from_rom(&rom(false)).unwrap();
        assert!(!nes.sram().is_empty(), "NROM still exposes work RAM");
        assert!(BatterySave::attach(&mut nes, dir.path()).unwrap().is_none());
        assert!(!dir.path().join(BATTERY_DIR).exists(), "no .sav, no dir");
    }

    #[test]
    fn the_periodic_flush_writes_at_most_once_a_period() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        let mut writes = 0;
        // The program increments $6001 every frame, so the RAM is always dirty.
        for _ in 0..(3 * CHECK_PERIOD_FRAMES) {
            nes.run_frame();
            if save.flush(&mut nes, false).unwrap() {
                writes += 1;
            }
        }
        assert_eq!(writes, 3, "one write per period, not one per frame");
    }

    #[test]
    fn an_unchanged_save_is_not_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        assert!(
            !save.flush(&mut nes, true).unwrap(),
            "power-on RAM is the baseline"
        );
        assert!(!save.path().exists(), "so nothing was written");
    }

    /// Review on #551: a wrong-size file is refused from its metadata, before
    /// it is read. `/dev/zero` reports length 0 and never ends, so reading it
    /// first (the v2.7.3 draft) hangs this test; the metadata check refuses it
    /// at once.
    #[cfg(unix)]
    #[test]
    fn a_wrong_size_save_is_refused_without_reading_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let path = sav_path(dir.path(), nes.rom_sha256());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("/dev/zero", &path).unwrap();
        assert!(matches!(
            BatterySave::attach(&mut nes, dir.path()),
            Err(AttachError::WrongSize { found: 0, .. })
        ));
    }

    /// agy round 2 on #551: a failing write is reported once per run of
    /// failures, not every second. `<data_dir>/battery` is made a FILE so the
    /// directory cannot be created.
    #[test]
    fn a_failing_write_is_reported_once_per_run_of_failures() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        for _ in 0..3 {
            nes.run_frame();
        }
        let blocker = dir.path().join(BATTERY_DIR);
        std::fs::write(&blocker, b"not a directory").unwrap();
        let mut attempt = |save: &mut BatterySave| {
            let mut write = save.due_write(&mut nes, true).expect("still due");
            let result = write.write();
            (result.is_ok(), save.written(write))
        };
        assert_eq!(attempt(&mut save), (false, true), "first failure: report");
        assert_eq!(attempt(&mut save), (false, false), "retry: quiet");
        std::fs::remove_file(&blocker).unwrap();
        assert_eq!(attempt(&mut save), (true, false), "success clears it");
        assert!(
            save.due_write(&mut nes, true).is_none(),
            "and the baseline moved"
        );
        nes.run_frame(); // the program changes the RAM again
        std::fs::remove_dir_all(&blocker).unwrap(); // the success created it
        std::fs::write(&blocker, b"not a directory").unwrap();
        let mut write = save.due_write(&mut nes, true).expect("due again");
        assert!(write.write().is_err());
        assert!(save.written(write), "a new run of failures reports");
    }

    /// agy round 3 on #551: the read after the size check is bounded, so a
    /// file that grows in between cannot allocate without limit. The race
    /// itself is not reproducible in a test; the bound is.
    #[test]
    fn the_save_read_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("grown.sav");
        std::fs::write(&path, [7u8; 10]).unwrap();
        assert_eq!(read_at_most(&path, 4).unwrap(), vec![7u8; 4]);
        assert_eq!(read_at_most(&path, 64).unwrap().len(), 10);
    }

    /// The periodic write can run without the emulator: `due_write` copies,
    /// the write happens elsewhere, `written` updates the baseline.
    #[test]
    fn a_due_write_carries_its_own_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        for _ in 0..3 {
            nes.run_frame();
        }
        let mut write = save.due_write(&mut nes, true).expect("RAM changed");
        nes.run_frame(); // the console runs on while the file is written
        let result = write.write();
        assert!(result.is_ok());
        let on_disk = std::fs::read(write.path()).unwrap();
        save.written(write);
        assert_eq!(on_disk[0], 0xA5);
        assert!(
            save.due_write(&mut nes, true).is_some(),
            "later changes are still due"
        );
    }

    #[test]
    fn a_save_of_the_wrong_size_is_neither_loaded_nor_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = rom(true);
        let mut nes = Nes::from_rom(&bytes).unwrap();
        let path = sav_path(dir.path(), nes.rom_sha256());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, [0x11u8; 100]).unwrap();
        assert!(matches!(
            BatterySave::attach(&mut nes, dir.path()),
            Err(AttachError::WrongSize { found: 100, .. })
        ));
        assert_eq!(nes.sram()[0], 0, "nothing was loaded");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            vec![0x11u8; 100],
            "untouched"
        );
    }

    /// A Vs. System gives an MMC1 image 2 KiB where v3.7.6 gave it 8 (v3.8.0). The
    /// player's 8 KiB file still loads, and is written back at its size with what
    /// the game can no longer reach as it was.
    #[test]
    fn a_v3_7_6_vs_mmc1_save_loads_and_keeps_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = rom(true);
        (bytes[6], bytes[7]) = (0x12, 0x01); // MMC1, battery; Vs. System
        let mut nes = Nes::from_rom(&bytes).unwrap();
        assert!(nes.is_vs_system());
        let path = sav_path(dir.path(), nes.rom_sha256());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let v376: Vec<u8> = (0..0x2000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &v376).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        assert!(!save.flush(&mut nes, true).unwrap(), "nothing changed yet");
        nes.run_frame();
        nes.run_frame();
        assert!(save.flush(&mut nes, true).unwrap());
        let written = std::fs::read(&path).unwrap();
        assert_eq!(written[0], 0xA5, "the program ran");
        assert_eq!(written[2..], v376[2..]);
        // The flush of a running game is not forced.
        let count = written[1];
        let wrote = (0..CHECK_PERIOD_FRAMES).any(|_| {
            nes.run_frame();
            save.flush(&mut nes, false).unwrap()
        });
        assert!(wrote);
        let written = std::fs::read(&path).unwrap();
        assert_eq!(written, nes.save_data());
        assert_ne!(written[1], count);
    }

    /// A save that cannot be read is not said to be one of an earlier version: nobody knows
    /// how long it is (review on #863).
    #[test]
    fn an_unreadable_save_of_two_ram_chips_is_called_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = rom(true);
        (bytes[6], bytes[7], bytes[10]) = (0x12, 0x08, 0x77);
        let mut nes = Nes::from_rom(&bytes).unwrap();
        let path = sav_path(dir.path(), nes.rom_sha256());
        std::fs::create_dir_all(&path).unwrap();
        let refused = BatterySave::attach(&mut nes, dir.path());
        assert!(matches!(refused, Err(AttachError::Unreadable(..))));
    }

    /// The 64 KiB that the `MiSTer` core saves for an MMC5 game whose iNES 1.0 header cannot say
    /// how much there is: it loads, and every save from then on has all of it, the next
    /// session's too. A game without one goes on with its 8 KiB.
    #[test]
    fn an_mmc5_save_keeps_the_length_it_came_with() {
        const BANK: usize = 0x2000;
        let mut bytes = rom(true);
        bytes[6] = 0x52;
        for len in [8 * BANK, BANK] {
            let dir = tempfile::tempdir().unwrap();
            let mut nes = Nes::from_rom(&bytes).unwrap();
            let path = sav_path(dir.path(), nes.rom_sha256());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut file: Vec<u8> = (0..len)
                .map(|at| (at ^ (at >> 8)).to_le_bytes()[0])
                .collect();
            std::fs::write(&path, &file).unwrap();
            for session in 0..3u8 {
                let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
                assert!(nes.save_data() == file, "{len}, session {session}");
                assert!(!save.flush(&mut nes, true).unwrap(), "nothing changed yet");
                // One byte in the last bank there is, and nothing else.
                let at = len - BANK + usize::from(session);
                file[at] ^= 0xFF;
                nes.save_data_mut()[at] ^= 0xFF;
                assert!(save.flush(&mut nes, true).unwrap(), "{len}: a change");
                assert!(std::fs::read(&path).unwrap() == file, "{len}");
                // A power cycle takes nothing away from it.
                nes.power_cycle();
                assert!(!save.flush(&mut nes, true).unwrap());
                nes = Nes::from_rom(&bytes).unwrap();
            }
            let files = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
            assert_eq!(files, 1, "no copy is needed");
        }
    }

    /// An MMC1 SOROM saves the second of its two RAM chips (v3.8.3). A file with both,
    /// from v3.8.2, gives its second half and is kept; the next write is 8 KiB.
    #[test]
    fn a_v3_8_2_save_of_two_ram_chips_loads_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = rom(true);
        (bytes[6], bytes[7], bytes[10]) = (0x12, 0x08, 0x77);
        let mut nes = Nes::from_rom(&bytes).unwrap();
        let path = sav_path(dir.path(), nes.rom_sha256());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let v382 = [[0x11u8; 0x2000], [0x22; 0x2000]].concat();
        std::fs::write(&path, &v382).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        assert_eq!(nes.save_data(), [0x22; 0x2000]);
        assert_eq!(nes.sram()[..0x2000], [0; 0x2000], "chip 1 has no battery");
        let kept = longer_save::copy_path(&path, 0);
        assert_eq!(std::fs::read(&kept).unwrap(), v382);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&kept).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "for the owner only, as every save");
        }
        assert!(!save.flush(&mut nes, true).unwrap(), "nothing changed yet");
        nes.save_data_mut()[7] = 0x33;
        assert!(save.flush(&mut nes, true).unwrap());
        let written = std::fs::read(&path).unwrap();
        assert_eq!((written.len(), written[7]), (0x2000, 0x33));
        // The next session finds its own file, and touches the copy no more.
        let mut again = Nes::from_rom(&bytes).unwrap();
        BatterySave::attach(&mut again, dir.path())
            .unwrap()
            .unwrap();
        assert_eq!(again.save_data(), written);
        std::fs::write(&path, [0x44; 0x4000]).unwrap();
        BatterySave::attach(&mut again, dir.path())
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(&kept).unwrap(), v382, "the first copy stays");
        let second = std::fs::read(longer_save::copy_path(&path, 1)).unwrap();
        assert_eq!(
            second, [0x44; 0x4000],
            "and a file put there later has its own"
        );
        // With no name left the file is not touched, and the session does not save.
        for n in 2..rustynes_core::save_copy::COPIES {
            std::fs::write(longer_save::copy_path(&path, n), [0]).unwrap();
        }
        std::fs::write(&path, [0x55; 0x4000]).unwrap();
        let refused = BatterySave::attach(&mut again, dir.path());
        assert!(matches!(refused, Err(AttachError::NotCopied(..))));
        assert_eq!(std::fs::read(&path).unwrap(), [0x55; 0x4000]);
    }

    /// Both EEPROMs reach the `.sav` and come back in the next session:
    /// the 384-byte image, the cartridge X24C01's cells after the 24C02's.
    /// (That the bus reads and writes those cells is pinned in the mapper's
    /// own tests; this pins the desktop's file path.)
    #[test]
    fn a_datach_save_keeps_both_eeproms() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = crate::web_battery::tests::datach_rom();
        let mut nes = Nes::from_rom(&bytes).unwrap();
        assert_eq!(nes.save_data().len(), 384);
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        nes.save_data_mut()[0x37] = 0xC4; // the main unit's 24C02
        nes.save_data_mut()[256 + 0x15] = 0x6B; // the cartridge's X24C01
        assert!(save.flush(&mut nes, true).unwrap());
        let on_disk = std::fs::read(save.path()).unwrap();
        assert_eq!(on_disk.len(), 384);

        let mut again = Nes::from_rom(&bytes).unwrap();
        let _ = BatterySave::attach(&mut again, dir.path())
            .unwrap()
            .unwrap();
        assert_eq!(again.save_data(), nes.save_data(), "both chips came back");
    }

    /// A Datach game, another one with each `n`.
    fn datach(n: u8) -> Nes {
        let mut rom = crate::web_battery::tests::datach_rom();
        *rom.last_mut().unwrap() = n;
        Nes::from_rom(&rom).unwrap()
    }

    /// The table in `docs/mappers.md` ("Where the Datach's memory is saved"), on the
    /// desktop's own path: opening writes nothing, and each byte goes to its one home.
    #[test]
    fn every_state_of_the_two_datach_files() {
        let own = |len: usize, main: u8| [vec![main; 256], vec![0x44; len - 256]].concat();
        let owns = [(384, 0x33), (256, 0x33), (384, 0xFF), (256, 0xFF)];
        let owns = owns.map(|(len, main)| Some(own(len, main)));
        let units = [(256, 0x22), (256, 0xFF), (100, 0x22), (300, 0x22)];
        let units = units.map(|(len, byte)| Some(vec![byte; len]));
        for own in std::iter::once(None).chain(owns) {
            for unit in std::iter::once(None).chain(units.clone()) {
                let brief = |b: &Option<Vec<u8>>| b.as_ref().map(|b| (b.len(), b[0]));
                let case = format!("own {:?}, shared {:?}", brief(&own), brief(&unit));
                let dir = tempfile::tempdir().unwrap();
                let mut nes = datach(1);
                let path = sav_path(dir.path(), nes.rom_sha256());
                let unit_path = shared_save::shared_path(&path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                for (path, bytes) in [(&path, &own), (&unit_path, &unit)] {
                    if let Some(bytes) = bytes {
                        std::fs::write(path, bytes).unwrap();
                    }
                }
                let are = |own: &Option<Vec<u8>>, unit: &Option<Vec<u8>>, when: &str| {
                    let read = |path: &Path| std::fs::read(path).ok();
                    assert!(read(&path) == *own, "{case}: own, {when}");
                    assert!(read(&unit_path) == *unit, "{case}: shared, {when}");
                };
                let good = unit.as_ref().is_none_or(|b| b.len() == 256);
                let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
                assert_eq!(save.take_trouble().is_none(), good, "{case}: told");
                let begins = own.as_ref().map_or(0xFF, |b| b[0]);
                let finds = unit.as_ref().filter(|_| good).map_or(begins, |b| b[0]);
                assert_eq!(nes.save_data()[..256], [finds; 256], "{case}: finds");
                assert!(!save.flush(&mut nes, true).unwrap(), "{case}");
                are(&own, &unit, "opened");

                nes.save_data_mut()[..256].fill(0x55);
                assert_eq!(save.flush(&mut nes, true).unwrap(), good, "{case}");
                let now = if good { Some(vec![0x55; 256]) } else { unit };
                are(&own, &now, "after the adapter's change");

                nes.save_data_mut()[256..].fill(0x66);
                assert!(save.flush(&mut nes, true).unwrap(), "{case}");
                let whole = [vec![begins; 256], vec![0x66; 128]].concat();
                are(&Some(whole), &now, "after the cartridge's change");
                assert!(!save.flush(&mut nes, true).unwrap(), "{case}: nothing left");
            }
        }
    }

    /// A shared file that opens and cannot be read is said too, and left; and an own save
    /// that cannot be used turns saving off, as for every game.
    #[test]
    fn a_datach_file_that_cannot_be_used_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = datach(1);
        let path = sav_path(dir.path(), nes.rom_sha256());
        let unit = shared_save::shared_path(&path);
        std::fs::create_dir_all(&unit).unwrap();
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        assert!(save.take_trouble().is_some());
        nes.save_data_mut().fill(1);
        assert!(save.flush(&mut nes, true).unwrap());
        assert!(unit.is_dir());

        std::fs::write(&path, [7; 100]).unwrap();
        assert!(BatterySave::attach(&mut datach(1), dir.path()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), [7; 100]);
    }

    /// v3.8.3: what one Datach game leaves in the adapter the next one finds, and back.
    /// The cartridge's part is each game's own.
    #[test]
    fn two_datach_games_share_the_adapter() {
        let dir = tempfile::tempdir().unwrap();
        let play = |n: u8, main: u8, own: u8| {
            let mut nes = datach(n);
            let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
            let found = (nes.save_data()[0], nes.save_data()[256]);
            nes.save_data_mut()[..256].fill(main);
            nes.save_data_mut()[256..].fill(own);
            save.flush(&mut nes, true).unwrap();
            found
        };
        assert_eq!(play(1, 0x11, 0x12), (0xFF, 0xFF));
        assert_eq!(play(2, 0x21, 0x22), (0x11, 0xFF));
        assert_eq!(play(1, 0x31, 0x32), (0x21, 0x12));
        assert_eq!(play(2, 0, 0), (0x31, 0x22));
    }

    /// Neither file can be written: the message has both reasons, and names the shared one.
    #[test]
    fn both_failures_of_a_datach_save_are_named() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = datach(1);
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        let unit = shared_save::shared_path(save.path());
        std::fs::create_dir_all(&unit).unwrap(); // in the way
        nes.save_data_mut()[..256].fill(1);
        let alone = save.flush(&mut nes, true).unwrap_err().to_string();
        assert!(alone.starts_with("the Datach's memory: "), "{alone}");
        std::fs::create_dir_all(save.path()).unwrap();
        nes.save_data_mut().fill(2);
        let both = save.flush(&mut nes, true).unwrap_err().to_string();
        let (own, shared) = both.split_once("; ").expect("two reasons");
        assert!(!own.contains("Datach") && shared == alone, "{both}");
    }

    /// A write of the shared file that fails is reported once and tried again, and the
    /// cartridge's part is stored all the same.
    #[test]
    fn a_failed_write_of_the_datach_memory_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let mut nes = datach(1);
        let mut save = BatterySave::attach(&mut nes, dir.path()).unwrap().unwrap();
        let unit = shared_save::shared_path(save.path());
        std::fs::create_dir_all(&unit).unwrap(); // in the way
        nes.save_data_mut().fill(1);
        for first in [true, false] {
            let mut write = save.due_write(&mut nes, true).unwrap();
            let result = write.write();
            assert!(result.is_err());
            assert_eq!(save.written(write), first, "said once");
        }
        assert_eq!(std::fs::read(save.path()).unwrap()[256..], [1; 128]);
        // Only the one that failed is written again.
        std::fs::remove_file(save.path()).unwrap();
        assert!(save.flush(&mut nes, true).is_err());
        assert!(!save.path().exists());
        std::fs::remove_dir(&unit).unwrap();
        assert!(save.flush(&mut nes, true).unwrap());
        assert_eq!(std::fs::read(&unit).unwrap(), [1; 256]);
        assert!(!save.flush(&mut nes, true).unwrap());
    }
}
