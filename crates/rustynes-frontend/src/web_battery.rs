// SPDX-License-Identifier: GPL-3.0-or-later
//! Cartridge battery RAM in the browser (v2.9.7 "Tandem", plan item 4).
//!
//! The desktop has persisted battery saves to `<data_dir>/battery/<sha>.sav`
//! since v2.7.3 (FE-01). The web build had nothing: a player who saved in
//! *Zelda* and reloaded the tab found the save gone, although the same page
//! already kept save STATES in `IndexedDB` (`wasm_idb`). This module is the
//! browser's counterpart of `battery_save`: the same write policy
//! ([`crate::battery_policy`]), bound to an `IndexedDB` record instead of a file.
//!
//! # Why the logic is here and the I/O is not
//!
//! `IndexedDB` is asynchronous and exists only in a browser, so it cannot run in
//! a native test. Everything that DECIDES — which cartridge persists, whether
//! the stored bytes are usable, when a write is due, what a finished write
//! means — is in this module, which compiles natively under `cfg(test)` and is
//! tested below. The wasm-only glue in `wasm_idb` only moves bytes: it reads a
//! record, writes a record, and reports the outcome back here. That glue has
//! no headless test; it is exercised by the manual browser check recorded in
//! the v2.9.7 notes.
//!
//! # Restore before the first frame
//!
//! A game reads its battery RAM during boot, typically in the first few
//! frames. The desktop loads the `.sav` synchronously under the emulator lock,
//! so the first frame already sees it. The browser cannot: the read resolves
//! on a later turn of the event loop. So a battery cartridge enters
//! [`WebBattery::is_pending`] when it is installed, and `EmuCore` produces no
//! frame while it is pending. The read resolves into [`WebBattery::restore`],
//! which loads the bytes and releases the gate. A read cannot hold the gate
//! for ever: every outcome of it (a record, no record, a failure) is delivered
//! to `restore`, and each one releases.
//!
//! # Never clobber a save that was not read
//!
//! The rule from the desktop carries over unchanged: when the stored record
//! exists but cannot be used (the store could not be read, or its length is
//! not this cartridge's save size), nothing is loaded and nothing will be
//! written for this session. The record survives for a later, working, load.
//!
//! # Ordering of writes
//!
//! Writes are asynchronous too, so two could be outstanding at once and, in
//! principle, finish in either order. The periodic write therefore waits for
//! the previous one to finish ([`WebBattery::due`] returns nothing while one is
//! in flight; the next period catches any change). Only a forced write (page
//! hide, ROM switch, the start of a movie or netplay session) is issued while
//! another is in flight, and only when the live bytes differ from the ones
//! already on their way. `IndexedDB` processes open requests for one database in
//! the order they were made and runs overlapping read-write transactions in
//! the order they were created, so the later write lands last.

use std::time::Duration;

use rustynes_core::Nes;
use rustynes_core::shared_save::{Copy, is_used, join, place_for};
use web_time::Instant;

use crate::battery_policy::{BatteryPolicy, persists};
use crate::save_state::hex_sha256;

/// The `IndexedDB` key of a ROM's battery record: `"<rom_sha256_hex>:battery"`.
///
/// It lives in the existing `save-states` object store of the `rustynes`
/// database, beside the save-state slots (`"<hex>:slot<N>"`, see
/// `wasm_idb::idb_key`). A separate object store would be the tidier schema,
/// but creating one means opening the database at version 2, and an open at a
/// new version is BLOCKED for as long as any other tab holds the database
/// open at version 1. Every build before this one opened it without an
/// `onversionchange` handler, so an old tab never lets go: the new tab's open
/// would wait until the user closed the old one, and with it the battery
/// restore that gates emulation. A key suffix needs no version change and
/// cannot collide with a slot key, because every slot key ends in `:slot`
/// and a digit.
#[must_use]
pub fn battery_key(rom_sha256: &[u8; 32]) -> String {
    format!("{}:battery", hex_sha256(rom_sha256))
}

/// The `localStorage` key of a ROM's battery record, used only where
/// `IndexedDB` is unavailable (some private-browsing modes). Distinct from the
/// save-state fallback keys (`rustynes-save-<hex>-slot<N>`).
#[must_use]
pub fn localstorage_battery_key(rom_sha256: &[u8; 32]) -> String {
    format!("rustynes-battery-{}", hex_sha256(rom_sha256))
}

/// The key of the memory the Datach's games share (v3.8.3), in either store. No ROM's key:
/// those begin with a hash.
pub const SHARED_KEY: &str = "datach-main-unit:battery";

/// One of the records a Datach game has to do with, beside those of the save states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Record {
    /// The game's own save, whole.
    Own,
    /// The memory all of them share.
    Shared,
    /// The shared bytes this game last had, which tell an old version of them in its own
    /// save from anything else.
    Had,
    /// A save of the game's own that was set aside: the `n`th, from 0.
    SetAside(usize),
    /// A save that an earlier version made longer than this one does
    /// ([`Nes::longer_save_len`]): the `n`th, from 0.
    Longer(usize),
}

impl Record {
    /// The keys in `IndexedDB` and in `localStorage`.
    #[must_use]
    pub fn keys(self, rom_sha256: &[u8; 32]) -> (String, String) {
        let suffix = match self {
            Self::Shared => return (SHARED_KEY.into(), SHARED_KEY.into()),
            Self::Own => String::new(),
            Self::Had => ":shared".into(),
            Self::SetAside(0) => ":before-shared".into(),
            Self::SetAside(n) => format!(":before-shared.{}", n + 1),
            Self::Longer(0) => ":before-v3.8.3".into(),
            Self::Longer(n) => format!(":before-v3.8.3.{}", n + 1),
        };
        (
            battery_key(rom_sha256) + &suffix,
            localstorage_battery_key(rom_sha256) + &suffix,
        )
    }
}

/// What [`Sharing::settle`] has decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settled {
    /// The save to start with.
    pub image: Option<Vec<u8>>,
    /// What to store first, all of it or nothing.
    pub store: Vec<(Record, Vec<u8>)>,
}

/// What a cartridge shares and which save lengths it takes, copied out of the console so
/// that the browser can be asked with the emulator released.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sharing {
    len: usize,
    accepted: Vec<usize>,
    longer: Option<usize>,
}

impl Sharing {
    /// `nes`'s; nothing for most games.
    #[must_use]
    pub fn of(nes: &Nes) -> Self {
        let len = nes.shared_save_len();
        let longest = if len == 0 { 0 } else { nes.save_data().len() };
        Self {
            len,
            accepted: (1..=longest).filter(|&n| nes.accepts_save_len(n)).collect(),
            longer: nes.longer_save_len(),
        }
    }

    /// Whether `own` is a save of an earlier version that has to be copied, as
    /// [`Record::Longer`], before the game reads it: its next write is shorter.
    #[must_use]
    pub fn is_longer(&self, own: &[u8]) -> bool {
        self.longer == Some(own.len())
    }

    /// Whether `own`'s other records are to be read. Not for a game that shares nothing,
    /// nor beside a save the board does not take: it founds nothing, and is not made into
    /// one that it does (review on #859).
    #[must_use]
    pub fn applies(&self, own: Option<&[u8]>) -> bool {
        self.len > 0 && own.is_none_or(|own| self.accepted.contains(&own.len()))
    }

    /// Whether [`Self::settle`] has a save to set aside, and so has to know what the names
    /// for one hold.
    #[must_use]
    pub fn copies(&self, own: Option<&[u8]>, shared: Option<&[u8]>, had: Option<&[u8]>) -> bool {
        join(own, shared, had, self.len).set_aside
    }

    /// Put the game's own record and the shared one together, by the table in
    /// `docs/mappers.md`: the save to start with, and what to store first, all of it or
    /// nothing. `set_aside` is what the names of [`Record::SetAside`] hold, in order;
    /// nothing asks for it unless [`Self::copies`].
    ///
    /// # Errors
    ///
    /// The shared record has another size, or a save has no place left to be kept in. The
    /// game goes on with its own, and does not share.
    pub fn settle(
        &self,
        own: Option<&[u8]>,
        shared: Option<&[u8]>,
        had: Option<&[u8]>,
        set_aside: impl IntoIterator<Item = Copy>,
    ) -> Result<Settled, String> {
        if shared.is_some_and(|s| s.len() != self.len) {
            return Err("the shared record has another size".into());
        }
        let joined = join(own, shared, had, self.len);
        let mut store = Vec::new();
        let (Some(own), Some(image)) = (own, &joined.image) else {
            let image = joined.image;
            return Ok(Settled { image, store });
        };
        if joined.set_aside
            && let Some(n) = place_for(own, set_aside)?
        {
            store.push((Record::SetAside(n), own.to_vec()));
        }
        let unit = &image[..self.len];
        if joined.found {
            store.push((Record::Shared, unit.to_vec()));
        }
        if own != image.as_slice() {
            store.push((Record::Own, image.clone()));
        }
        if (joined.found || shared.is_some()) && had != Some(unit) {
            store.push((Record::Had, unit.to_vec()));
        }
        let image = joined.image;
        Ok(Settled { image, store })
    }
}

/// A battery write taken by [`WebBattery::due`]: the ROM it belongs to and a
/// copy of the save RAM, so it can be stored without holding the emulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebBatteryWrite {
    sha: [u8; 32],
    bytes: Vec<u8>,
    /// How many bytes at the start are shared, see [`Self::records`].
    shared: usize,
}

impl WebBatteryWrite {
    /// The ROM hash the write belongs to.
    #[must_use]
    pub const fn rom_sha256(&self) -> &[u8; 32] {
        &self.sha
    }

    /// The bytes to store.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// What to store, all of it or nothing: the save, and the bytes at its start that
    /// belong to an adapter its games share (the Datach's, v3.8.3).
    pub fn records(&self) -> impl Iterator<Item = (Record, &[u8])> {
        let shared = self.bytes.get(..self.shared).filter(|s| !s.is_empty());
        core::iter::once((Record::Own, self.bytes.as_slice()))
            .chain(shared.map(|s| (Record::Shared, s)))
            .chain(shared.map(|s| (Record::Had, s)))
    }
}

/// Why a stored battery record was not loaded. The session then runs without
/// persistence, and the record is left as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreError {
    /// The store could not be read (the reason, from the browser glue).
    Unreadable(String),
    /// The record's length is not this cartridge's save size.
    WrongSize {
        /// The record's length.
        found: usize,
        /// The cartridge's `save_data()` length.
        expected: usize,
    },
}

impl core::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unreadable(why) => write!(f, "the browser store could not be read ({why})"),
            Self::WrongSize { found, expected } => write!(
                f,
                "the stored save is {found} bytes, but this cartridge saves {expected}"
            ),
        }
    }
}

/// What [`WebBattery::restore`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restored {
    /// The stored save was loaded into the cartridge; saving is armed.
    Loaded,
    /// Nothing was stored for this ROM; saving is armed from power-on RAM.
    Empty,
    /// The read belonged to a ROM (or a session) that is no longer the one
    /// waiting for it. Nothing changed.
    Stale,
    /// A record exists but could not be used. Nothing was loaded, nothing will
    /// be written, and the gate is released so the game still runs.
    Refused(RestoreError),
}

/// Where one cartridge's browser battery save is in its life.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum State {
    /// Nothing is persisted: no ROM, a cartridge without a battery, a refused
    /// record, or a session (movie, netplay) that owns the save RAM.
    #[default]
    Off,
    /// A battery cartridge is installed and its stored save is being read.
    /// Emulation waits.
    Pending {
        /// The ROM whose record is being read.
        sha: [u8; 32],
        /// This game's last save, if the browser has not said that it stored it:
        /// newer than what the read brings.
        newest: Option<Unstored>,
        /// The shared bytes at the start of the newest such save of any game (v3.8.3),
        /// which the record that is being read may not have either.
        unit: Option<Vec<u8>>,
    },
    /// Saving is armed.
    Armed {
        /// The ROM this save belongs to.
        sha: [u8; 32],
        /// The shared write policy (baseline, period, failure latch).
        policy: BatteryPolicy,
        /// The bytes of the newest write that has not reported back yet.
        in_flight: Option<Vec<u8>>,
    },
}

/// One browser session's battery save: the state machine the wasm frontend
/// drives from its load path, its frame loop and its page-hide handler.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WebBattery {
    state: State,
    /// The bound cartridge's [`Nes::shared_save_len`], 0 for a session that leaves the
    /// shared record alone.
    shared: usize,
    /// Whether that part was ever used. Until then it is not stored, so that it cannot
    /// found the shared record; from then on it is, also when the game erases it.
    used: bool,
    /// Last saves of games that are gone, or whose save RAM a session has, and
    /// that the browser has not said it stored. Written again until it does, and
    /// taken back by the game if it is loaded before that.
    unstored: Vec<Unstored>,
    /// Calls of [`WebBattery::retry`] since the last one that gave a write.
    retry_calls: u32,
}

/// A save with no cartridge behind it any more.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unstored {
    write: WebBatteryWrite,
    /// The browser is at it.
    in_flight: bool,
    /// The player has been told that it was refused.
    said: bool,
    /// A later session has taken over the shared bytes: they are not stored from here any
    /// more, only the game's own record is.
    superseded: bool,
}

impl Unstored {
    /// The shared bytes that are this save's to store.
    fn unit(&self) -> Option<&[u8]> {
        let shared = self.write.bytes.get(..self.write.shared);
        shared.filter(|s| !s.is_empty() && !self.superseded)
    }
}

/// How many games' saves are held for another try. More would mean a browser that
/// stores nothing at all, and a game's save RAM can be 512 KiB.
const MAX_UNSTORED: usize = 8;

/// What a netplay session that is connecting does about the player's save, which
/// it is about to clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveGate {
    /// The browser holds it: go on.
    Open,
    /// Not yet: do nothing this tick.
    Wait,
    /// The browser has had its time and does not take it: end the attempt.
    GiveUp,
}

/// How long a connecting session has waited for the browser to store the save.
#[derive(Clone, Copy, Debug, Default)]
pub struct SaveWait {
    waited: Duration,
    last: Option<Instant>,
}

impl SaveWait {
    /// A refused write is tried again about every second, so this is several
    /// tries; a storage that is full or not allowed refuses them all, and the
    /// other players would wait for ever.
    pub const LIMIT: Duration = Duration::from_secs(10);
    /// The most one tick adds. A hidden tab gets no ticks, and so makes no tries:
    /// coming back to it is not the end of the wait.
    const MAX_STEP: Duration = Duration::from_millis(250);

    /// One connecting tick at `now`, with whether the browser holds the save as it
    /// is.
    #[must_use]
    pub fn tick(&mut self, stored: bool, now: Instant) -> SaveGate {
        if stored {
            *self = Self::default();
            return SaveGate::Open;
        }
        let step = self
            .last
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        self.last = Some(now);
        self.waited += step.min(Self::MAX_STEP);
        if self.waited < Self::LIMIT {
            SaveGate::Wait
        } else {
            SaveGate::GiveUp
        }
    }
}

impl WebBattery {
    /// No cartridge bound.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: State::Off,
            shared: 0,
            used: false,
            unstored: Vec::new(),
            retry_calls: 0,
        }
    }

    /// Bind a freshly installed cartridge. Returns its ROM hash when it has a
    /// save to persist: the caller then reads the stored record and hands the
    /// outcome to [`Self::restore`]. Until then [`Self::is_pending`] is true
    /// and no frame may be produced. Returns `None` (and binds nothing) for a
    /// cartridge without a battery.
    pub fn begin(&mut self, nes: &Nes) -> Option<[u8; 32]> {
        self.let_go();
        if persists(nes) {
            self.shared = nes.shared_save_len();
            let sha = *nes.rom_sha256();
            let mine = self.unstored.iter().position(|u| u.write.sha == sha);
            let unit = (self.shared > 0)
                .then(|| self.unstored.iter().rev().find_map(Unstored::unit))
                .flatten()
                .map(<[u8]>::to_vec);
            let newest = mine.map(|i| self.unstored.remove(i));
            self.state = State::Pending { sha, newest, unit };
            Some(sha)
        } else {
            self.state = State::Off;
            None
        }
    }

    /// The game that waits for its record leaves the shared one alone, because it could
    /// not be used (v3.8.3). Call before [`Self::restore`]. Returns whether `sha` is
    /// that game.
    pub fn do_not_share(&mut self, sha: [u8; 32]) -> bool {
        let waits = matches!(self.state, State::Pending { sha: s, .. } if s == sha);
        if waits {
            self.shared = 0;
        }
        waits
    }

    /// Whether a stored save is still being read. Emulation must not produce
    /// a frame while this is true: the game would boot on power-on RAM, see no
    /// save, and could start a new file over it.
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        matches!(self.state, State::Pending { .. })
    }

    /// Whether saving is armed.
    #[must_use]
    pub const fn is_armed(&self) -> bool {
        matches!(self.state, State::Armed { .. })
    }

    /// Whether the browser holds `nes`'s save as it is now: no write is on its
    /// way and the last one that succeeded has these bytes. True as well when
    /// nothing is bound. False while the record is being read, so that a session
    /// does not begin on a cartridge whose save is about to arrive.
    #[must_use]
    pub fn is_stored(&self, nes: &Nes) -> bool {
        match &self.state {
            State::Armed {
                policy, in_flight, ..
            } => in_flight.is_none() && !policy.is_owed() && policy.baseline() == nes.save_data(),
            State::Off => true,
            State::Pending { .. } => false,
        }
    }

    /// Deliver the outcome of reading `sha`'s record: `Ok(Some(bytes))` for a
    /// record, `Ok(None)` for none, `Err(reason)` when the store could not be
    /// read. Loads the bytes into `nes` when they fit, and in every case but
    /// [`Restored::Stale`] releases the pending gate.
    pub fn restore(
        &mut self,
        nes: &mut Nes,
        sha: [u8; 32],
        stored: Result<Option<Vec<u8>>, String>,
    ) -> Restored {
        // Only the read this state is waiting for may land, and only into the
        // ROM it was taken for: the user can load another game, or start a
        // movie, while the read is in flight.
        let waiting = matches!(self.state, State::Pending { sha: s, .. } if s == sha);
        if !waiting || *nes.rom_sha256() != sha {
            return Restored::Stale;
        }
        let expected = nes.save_data().len();
        // v3.4.0: the board loads the stored bytes and names the sizes it
        // takes (`Nes::load_save_data`), so mapper 157's v3.3.0
        // main-unit-only save still loads beside its current 384-byte image.
        let outcome = match stored {
            Ok(Some(bytes)) if nes.load_save_data(&bytes) => Restored::Loaded,
            Ok(Some(bytes)) => Restored::Refused(RestoreError::WrongSize {
                found: bytes.len(),
                expected,
            }),
            Ok(None) => Restored::Empty,
            Err(why) => Restored::Refused(RestoreError::Unreadable(why)),
        };
        self.state = match outcome {
            // The baseline is taken AFTER the load, so an attached session
            // never rewrites the bytes it just read.
            Restored::Loaded | Restored::Empty => {
                // The baseline is the live bytes, so they are clean (the
                // load through `save_data_mut` marked a tracking board dirty).
                let mut policy = BatteryPolicy::new(nes.save_data().to_vec());
                // The last save did not get there, so the game goes on from that,
                // and not from the older one. It differs from the baseline, so it
                // is written again.
                if let State::Pending { newest, unit, .. } = &self.state {
                    let shared = self.shared;
                    // As the store has them: newer than this game's, if another one has
                    // played since.
                    let stored = nes.save_data()[..shared].to_vec();
                    let mine = newest.as_ref();
                    if mine.is_some_and(|n| nes.load_save_data(&n.write.bytes)) {
                        policy.distrust_clean();
                    }
                    let unit = unit.as_ref().unwrap_or(&stored);
                    if shared > 0 && nes.save_data()[..shared] != **unit {
                        nes.save_data_mut()[..shared].copy_from_slice(unit);
                        policy.distrust_clean();
                    }
                }
                self.used = is_used(&nes.save_data()[..self.shared]);
                // From here on this session has the shared bytes.
                if self.shared > 0 {
                    for save in &mut self.unstored {
                        save.superseded = true;
                    }
                }
                nes.clear_save_data_dirty();
                State::Armed {
                    sha,
                    policy,
                    in_flight: None,
                }
            }
            Restored::Refused(_) | Restored::Stale => {
                self.let_go();
                State::Off
            }
        };
        outcome
    }

    /// The write that is due now, if any. Without `force`: at most once per
    /// [`crate::battery_policy::CHECK_PERIOD_FRAMES`] calls (one call per
    /// produced frame), and never while an earlier write is in flight. With
    /// `force`: now, unless the live bytes equal the last successful write or
    /// the write already in flight. Report the outcome with [`Self::written`].
    pub fn due(&mut self, nes: &mut Nes, force: bool) -> Option<WebBatteryWrite> {
        let State::Armed {
            sha,
            policy,
            in_flight,
        } = &mut self.state
        else {
            return None;
        };
        if nes.rom_sha256() != sha {
            return None;
        }
        let bytes = match in_flight {
            Some(pending) if force => {
                let live = nes.save_data();
                (live != pending.as_slice()).then(|| live.to_vec())?
            }
            Some(_) => return None,
            None => policy.due_and_mark_clean(nes, force)?,
        };
        *in_flight = Some(bytes.clone());
        self.used |= is_used(&bytes[..self.shared]);
        Some(WebBatteryWrite {
            sha: *sha,
            shared: if self.used { self.shared } else { 0 },
            bytes,
        })
    }

    /// Record a finished [`WebBatteryWrite`]. On success its bytes become the
    /// baseline; on failure the baseline stays and the next comparison
    /// retries. A write for another ROM (the game changed while it was in
    /// flight) is ignored.
    ///
    /// Returns `true` for the first failure of a run, so the caller can tell
    /// the player once. A failed write is tried again, by [`Self::due`] for the
    /// cartridge that is there and by [`Self::retry`] for one that is not.
    pub fn written(&mut self, write: WebBatteryWrite, ok: bool) -> bool {
        if let Some(i) = self.unstored.iter().position(|u| u.write == write) {
            if ok {
                self.unstored.remove(i);
                return false;
            }
            let save = &mut self.unstored[i];
            save.in_flight = false;
            return !std::mem::replace(&mut save.said, true);
        }
        let State::Armed {
            sha,
            policy,
            in_flight,
        } = &mut self.state
        else {
            return false;
        };
        if write.sha != *sha {
            return false;
        }
        // An older write finishing behind a newer forced one leaves the newer
        // one in flight. It may also finish after the newer one (#611
        // review): the store then holds the older bytes, so it is still
        // recorded as the baseline, but the board's clean report no longer
        // skips the comparison that writes the newer bytes back. Ignoring it
        // instead would leave a baseline the store does not hold.
        let current = in_flight.as_deref() == Some(write.bytes.as_slice());
        if current {
            *in_flight = None;
        }
        let first_failure = policy.written(write.bytes, ok);
        if !current {
            policy.distrust_clean();
        }
        first_failure
    }

    /// Stop persisting for the rest of this ROM session WITHOUT writing: the
    /// live save RAM now belongs to a movie or netplay session (see
    /// `EmuCore::start_sandboxed_session`). A read still in flight is
    /// discarded when it lands ([`Restored::Stale`]). Returns whether anything
    /// was bound.
    pub fn release(&mut self) -> bool {
        let bound = !matches!(self.state, State::Off);
        self.let_go();
        bound
    }

    /// Unbind, and hold on to a save that is not known to be stored.
    fn let_go(&mut self) {
        let shared = if self.used { self.shared } else { 0 };
        let save = match core::mem::take(&mut self.state) {
            State::Armed {
                sha,
                in_flight: Some(bytes),
                ..
            } => Unstored {
                write: WebBatteryWrite { sha, bytes, shared },
                in_flight: true,
                said: false,
                superseded: false,
            },
            State::Pending {
                newest: Some(newest),
                ..
            } => newest,
            _ => return,
        };
        self.unstored.retain(|u| u.write.sha != save.write.sha);
        if self.unstored.len() == MAX_UNSTORED {
            self.unstored.remove(0);
        }
        self.unstored.push(save);
    }

    /// A save to write again for a game that is not there any more, if the browser
    /// refused it. Call on every tick, whatever runs; without `force` it gives one
    /// about once a second. Report the outcome with [`Self::written`].
    pub fn retry(&mut self, force: bool) -> Option<WebBatteryWrite> {
        self.retry_calls += 1;
        if !force && self.retry_calls < crate::battery_policy::CHECK_PERIOD_FRAMES {
            return None;
        }
        self.retry_calls = 0;
        let next = self.unstored.iter_mut().find(|u| !u.in_flight)?;
        next.in_flight = true;
        if next.superseded {
            next.write.shared = 0;
        }
        Some(next.write.clone())
    }

    /// The final write for the outgoing cartridge (forced, and only when the
    /// save changed), then unbind. Call before a new ROM replaces `nes`.
    pub fn detach(&mut self, nes: Option<&mut Nes>) -> Option<WebBatteryWrite> {
        let write = nes.and_then(|nes| self.due(nes, true));
        self.let_go();
        write
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A browser that takes the save late is waited for, and one that never does
    /// is not waited for without end, however fast or slow the page runs.
    #[test]
    fn a_session_waits_for_the_save_but_not_for_ever() {
        let begin = Instant::now();
        for ms in [7, 16, 60, 200] {
            let mut wait = SaveWait::default();
            let mut now = begin;
            assert_eq!(wait.tick(true, now), SaveGate::Open);
            while wait.tick(false, now) == SaveGate::Wait {
                now += Duration::from_millis(ms);
            }
            let took = now - begin;
            assert!(took >= SaveWait::LIMIT, "{ms}: {took:?}");
            assert!(took < SaveWait::LIMIT + Duration::from_secs(1), "{ms}");
        }
        // The tab is hidden for a minute.
        let mut wait = SaveWait::default();
        assert_eq!(wait.tick(false, begin), SaveGate::Wait);
        let back = begin + Duration::from_secs(60);
        assert_eq!(wait.tick(false, back), SaveGate::Wait);
        assert_eq!(wait.tick(true, back), SaveGate::Open, "stored late");
        assert_eq!(wait.waited, Duration::ZERO, "and the next wait is new");
    }
    use crate::battery_policy::CHECK_PERIOD_FRAMES;

    /// NROM with the battery bit (or without). The program writes `$A5` to
    /// `$6000`, then increments `$6001` forever, so the save RAM keeps
    /// changing (the same program `battery_save`'s tests run):
    ///
    /// ```text
    /// C000: A9 A5     LDA #$A5
    ///       8D 00 60  STA $6000
    /// C005: EE 01 60  INC $6001
    ///       4C 05 C0  JMP $C005
    /// ```
    pub fn rom(battery: bool) -> Vec<u8> {
        let mut v = b"NES\x1A".to_vec();
        v.extend_from_slice(&[1, 1, if battery { 0x02 } else { 0 }, 0]);
        v.resize(16, 0);
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..11].copy_from_slice(&[
            0xA9, 0xA5, 0x8D, 0x00, 0x60, 0xEE, 0x01, 0x60, 0x4C, 0x05, 0xC0,
        ]);
        prg[0x3FFC] = 0x00;
        prg[0x3FFD] = 0xC0;
        v.extend_from_slice(&prg);
        v.extend(core::iter::repeat_n(0u8, 0x2000));
        v
    }

    /// v3.4.0 (`T-DATACH-EXT-EEPROM-BATTERY`): a mapper-157 NES 2.0 image
    /// with the battery bit and PRG-NVRAM byte 10 = `$10`, which is how
    /// *Battle Rush* declares the cartridge's own X24C01 (`INES_Mapper_157`).
    /// 32 KiB PRG of `NOP`s with every vector at `$C000`; 8 KiB CHR-RAM.
    /// Shared with `battery_save`'s tests, as `rom` is.
    pub fn datach_rom() -> Vec<u8> {
        let mut v = b"NES\x1A".to_vec();
        // PRG 2 x 16 KiB, CHR-ROM 0; mapper 157 = $9D (flags 6 high nibble D,
        // flags 7 high nibble 9), battery, NES 2.0; byte 10 $10 (128-byte
        // PRG-NVRAM), byte 11 $07 (8 KiB CHR-RAM).
        v.extend_from_slice(&[2, 0, 0xD2, 0x98, 0, 0, 0x10, 0x07]);
        v.resize(16, 0);
        let mut prg = vec![0xEAu8; 0x8000];
        for at in [0x7FFA, 0x7FFC, 0x7FFE] {
            prg[at] = 0x00;
            prg[at + 1] = 0xC0;
        }
        v.extend_from_slice(&prg);
        v
    }

    /// Run `n` frames. One `run_frame` straight after power-on was measured
    /// NOT to reach the program's first store (the save RAM was still blank,
    /// and `Nes::frame()` did not advance), so tests that need the save RAM
    /// changed run three, as `battery_save`'s tests always have.
    fn run(nes: &mut Nes, n: usize) {
        for _ in 0..n {
            nes.run_frame();
        }
    }

    /// Bind and restore from an empty store: armed, from power-on RAM.
    fn armed(nes: &mut Nes) -> WebBattery {
        let mut b = WebBattery::new();
        let sha = b.begin(nes).expect("a battery cart persists");
        assert_eq!(b.restore(nes, sha, Ok(None)), Restored::Empty);
        b
    }

    #[test]
    fn the_key_is_per_rom_and_cannot_meet_a_slot_key() {
        let a = [0xABu8; 32];
        let b = [0xCDu8; 32];
        assert_ne!(battery_key(&a), battery_key(&b));
        assert_eq!(battery_key(&a), format!("{}:battery", "ab".repeat(32)));
        // Every save-state slot key is `<hex>:slot<N>` (wasm_idb::idb_key).
        assert!(!battery_key(&a).contains(":slot"));
        assert_ne!(localstorage_battery_key(&a), battery_key(&a));
        assert!(localstorage_battery_key(&a).starts_with("rustynes-battery-"));
    }

    /// A movie starts while an older write is on its way and the game has saved
    /// again since: the newer save is written before the record is let go.
    #[test]
    fn a_session_takes_the_newest_save_past_an_older_write() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        nes.save_data_mut()[0] = 1;
        let older = b.due(&mut nes, true).expect("the periodic write");
        nes.save_data_mut()[0] = 2;
        let newer = b.due(&mut nes, true).expect("the session's own");
        assert_eq!((older.bytes()[0], newer.bytes()[0]), (1, 2));
        assert!(b.release());
    }

    /// The last write of a game fails after the next one is there: the same game
    /// loaded again, another one, or a movie.
    #[test]
    fn a_save_that_failed_behind_its_game_is_not_lost() {
        for other in [false, true] {
            let mut nes = Nes::from_rom(&rom(true)).unwrap();
            let mut b = armed(&mut nes);
            let old = nes.save_data().to_vec();
            let sha = *nes.rom_sha256();
            nes.save_data_mut()[0] = 7;
            let last = b.detach(Some(&mut nes)).expect("unsaved progress");
            if other {
                let mut next = Nes::from_rom(&datach_rom()).unwrap();
                assert!(b.begin(&next).is_some());
                let sha = *next.rom_sha256();
                assert_eq!(b.restore(&mut next, sha, Ok(None)), Restored::Empty);
                assert!(b.retry(true).is_none(), "the browser is at it");
                assert!(b.written(last.clone(), false), "said, whatever is loaded");
                let again = b.retry(true).expect("and tried again");
                assert_eq!(again, last);
                assert!(!b.written(again, false), "said once, not every second");
            }
            // Loaded again. The store still has the older save.
            let mut nes = Nes::from_rom(&rom(true)).unwrap();
            assert_eq!(b.begin(&nes), Some(sha));
            b.restore(&mut nes, sha, Ok(Some(old)));
            assert_eq!(nes.save_data()[0], 7, "the newest save, other: {other}");
            let again = b.due(&mut nes, true).expect("and it is written again");
            assert_eq!(again.bytes()[0], 7);
            assert!(b.retry(true).is_none(), "by one of the two");
            assert!(!b.written(again, true));
            assert!(b.due(&mut nes, true).is_none());
        }
        // Behind a movie, and stored at the second try.
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        nes.save_data_mut()[0] = 9;
        let last = b.due(&mut nes, true).expect("the movie's own");
        assert!(b.release());
        assert!(b.written(last, false));
        let calls = crate::battery_policy::CHECK_PERIOD_FRAMES;
        let mut tries = (0..calls * 2).filter_map(|_| b.retry(false));
        let again = tries.next().expect("within a second");
        assert!(tries.next().is_none(), "one at a time");
        assert_eq!(again.bytes()[0], 9);
        assert!(!b.written(again, true));
        assert!(b.retry(true).is_none() && b.unstored.is_empty());
        // A store that cannot be read does not make it forget either.
        nes.save_data_mut()[0] = 0;
        let mut b = armed(&mut nes);
        nes.save_data_mut()[0] = 5;
        let last = b.detach(Some(&mut nes)).expect("unsaved progress");
        assert!(b.written(last, false));
        let sha = b.begin(&nes).expect("persists");
        let refused = b.restore(&mut nes, sha, Err("denied".into()));
        assert!(matches!(refused, Restored::Refused(_)));
        assert_eq!(b.retry(true).expect("held").bytes()[0], 5);
    }

    #[test]
    fn a_stored_save_is_loaded_and_releases_the_gate() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = WebBattery::new();
        let sha = b.begin(&nes).unwrap();
        assert!(b.is_pending(), "emulation waits for the read");
        let mut stored = vec![0u8; nes.save_data().len()];
        stored[..2].copy_from_slice(&[0x5A, 0x3C]);
        assert_eq!(
            b.restore(&mut nes, sha, Ok(Some(stored.clone()))),
            Restored::Loaded
        );
        assert!(!b.is_pending() && b.is_armed());
        assert_eq!(nes.save_data(), stored.as_slice(), "the save came back");
        assert!(b.due(&mut nes, true).is_none(), "and is not written back");
    }

    #[test]
    fn a_cart_without_a_battery_never_gates() {
        let nes = Nes::from_rom(&rom(false)).unwrap();
        let mut b = WebBattery::new();
        assert_eq!(b.begin(&nes), None);
        assert!(!b.is_pending() && !b.is_armed());
    }

    #[test]
    fn an_unusable_record_is_neither_loaded_nor_overwritten() {
        let size = Nes::from_rom(&rom(true)).unwrap().save_data().len();
        // Too short, too long (a record that merely STARTS with a valid save
        // is still not this cartridge's), and an unreadable store.
        for stored in [
            Ok(Some(vec![0x11u8; 100])),
            Ok(Some(vec![0x11u8; size + 1])),
            Err("blocked".to_string()),
        ] {
            let mut nes = Nes::from_rom(&rom(true)).unwrap();
            let mut b = WebBattery::new();
            let sha = b.begin(&nes).unwrap();
            assert!(matches!(
                b.restore(&mut nes, sha, stored),
                Restored::Refused(_)
            ));
            assert!(!b.is_pending(), "the game still runs");
            assert_eq!(nes.save_data()[0], 0, "nothing was loaded");
            run(&mut nes, 3);
            assert!(
                b.due(&mut nes, true).is_none(),
                "and nothing will be written"
            );
        }
    }

    #[test]
    fn a_read_for_another_rom_is_stale() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = WebBattery::new();
        let sha = b.begin(&nes).unwrap();
        let mut other = sha;
        other[0] ^= 1;
        let full = Ok(Some(vec![0x77u8; nes.save_data().len()]));
        assert_eq!(b.restore(&mut nes, other, full.clone()), Restored::Stale);
        assert!(b.is_pending(), "still waiting for its own read");
        assert_eq!(nes.save_data()[0], 0);
        // A released session (a movie started) discards its read.
        assert!(b.release());
        assert_eq!(b.restore(&mut nes, sha, full), Restored::Stale);
        assert_eq!(nes.save_data()[0], 0);
    }

    #[test]
    fn the_periodic_write_follows_the_shared_policy() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        let mut writes = 0;
        for _ in 0..(3 * CHECK_PERIOD_FRAMES) {
            nes.run_frame();
            if let Some(w) = b.due(&mut nes, false) {
                writes += 1;
                let own = (Record::Own, nes.save_data());
                assert!(w.records().eq([own]), "one record for all but the Datach");
                assert!(!b.written(w, true));
            }
        }
        assert_eq!(writes, 3, "one write per period, not one per frame");
    }

    #[test]
    fn no_periodic_write_while_one_is_in_flight() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        run(&mut nes, 3);
        let first = b.due(&mut nes, true).expect("the program wrote its RAM");
        for _ in 0..(2 * CHECK_PERIOD_FRAMES) {
            nes.run_frame();
            assert!(b.due(&mut nes, false).is_none(), "the first has not landed");
        }
        // A forced write goes out anyway when the bytes moved on...
        let second = b.due(&mut nes, true).expect("page hide: newer bytes");
        assert!(
            b.due(&mut nes, true).is_none(),
            "...but not the same bytes twice"
        );
        // The older write lands behind the newer one: the newer stays in
        // flight, so periodic writes stay paused until it reports.
        assert!(!b.written(first, true));
        for _ in 0..CHECK_PERIOD_FRAMES {
            assert!(b.due(&mut nes, false).is_none());
        }
        assert!(!b.written(second, true));
        run(&mut nes, 3);
        let mut resumed = false;
        for _ in 0..CHECK_PERIOD_FRAMES {
            resumed |= b.due(&mut nes, false).is_some();
        }
        assert!(resumed, "periodic writes resume once nothing is in flight");
    }

    /// An older write that reports success AFTER a newer one may have landed
    /// last, so the store can hold its bytes while the board reads clean. On a
    /// dirty-tracking board (GTROM, mapper 111 with the battery bit) that
    /// clean report must not skip the comparison that rewrites the newer
    /// bytes (#611 review). Before the fix the late success re-armed the
    /// clean hint and the newer save was never written again.
    #[test]
    fn a_late_older_completion_does_not_hide_the_newer_save() {
        let mut img = b"NES\x1A".to_vec();
        img.extend_from_slice(&[32, 0, 0xF2, 0x60]); // 512 KiB PRG, mapper 111, battery
        img.resize(16, 0);
        img.resize(16 + 512 * 1024, 0xEA);
        let mut nes = Nes::from_rom(&img).unwrap();
        assert_eq!(nes.is_save_data_dirty(), Some(false), "a tracking board");
        let mut b = armed(&mut nes);

        nes.save_data_mut()[5] ^= 0xFF;
        let older = b.due(&mut nes, true).expect("first change");
        nes.save_data_mut()[6] ^= 0xFF;
        let newer = b.due(&mut nes, true).expect("page hide: newer bytes");
        assert!(!b.written(newer, true));
        // A comparison against the newer baseline: nothing to write, and the
        // board is marked clean.
        assert!(b.due(&mut nes, true).is_none());
        assert_eq!(nes.is_save_data_dirty(), Some(false));
        // The older write reports last: the store may now hold it.
        assert!(!b.written(older, true));
        let rewrite = b
            .due(&mut nes, true)
            .expect("the newer bytes are written again");
        assert_eq!(rewrite.bytes(), nes.save_data());
    }

    #[test]
    fn a_failed_write_is_retried_and_reported_once() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        run(&mut nes, 3);
        let w = b.due(&mut nes, true).unwrap();
        assert!(b.written(w, false), "first failure: report");
        let w = b
            .due(&mut nes, true)
            .expect("the baseline did not move: retry");
        assert!(!b.written(w, false), "second failure: quiet");
    }

    #[test]
    fn detach_writes_only_a_change_and_unbinds() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        assert!(
            b.clone().detach(Some(&mut nes)).is_none(),
            "unchanged: no write"
        );
        run(&mut nes, 3);
        let w = b.detach(Some(&mut nes)).expect("the final write");
        assert_eq!(w.bytes()[0], 0xA5);
        assert!(!b.is_armed());
        assert!(!b.written(w, true), "a write after detach is ignored");
    }

    /// v3.4.0 (`T-DATACH-EXT-EEPROM-BATTERY`): the browser record of a
    /// *Battle Rush* save is the 384-byte image (both EEPROMs) and restores
    /// whole; a v3.3.0 record, the main unit's 256 bytes, restores into the
    /// 24C02 with the cartridge chip erased; another size is refused.
    #[test]
    fn a_datach_record_restores_both_eeproms_and_its_v3_3_0_size() {
        let mut nes = Nes::from_rom(&datach_rom()).unwrap();
        assert_eq!(nes.save_data().len(), 384);
        let mut full = vec![0xFFu8; 384];
        full[0x37] = 0xC4;
        full[256 + 0x15] = 0x6B;
        let mut b = WebBattery::new();
        let sha = b.begin(&nes).unwrap();
        assert_eq!(
            b.restore(&mut nes, sha, Ok(Some(full.clone()))),
            Restored::Loaded
        );
        assert_eq!(nes.save_data(), full.as_slice());

        let mut nes = Nes::from_rom(&datach_rom()).unwrap();
        let mut b = WebBattery::new();
        let sha = b.begin(&nes).unwrap();
        assert_eq!(
            b.restore(&mut nes, sha, Ok(Some(full[..256].to_vec()))),
            Restored::Loaded
        );
        assert_eq!(&nes.save_data()[..256], &full[..256]);
        assert!(nes.save_data()[256..].iter().all(|&x| x == 0xFF));

        let mut nes = Nes::from_rom(&datach_rom()).unwrap();
        let mut b = WebBattery::new();
        let sha = b.begin(&nes).unwrap();
        assert!(matches!(
            b.restore(&mut nes, sha, Ok(Some(vec![0u8; 300]))),
            Restored::Refused(RestoreError::WrongSize {
                found: 300,
                expected: 384
            })
        ));
    }

    /// A browser's records, by key.
    type Store = std::collections::BTreeMap<String, Vec<u8>>;

    /// What `wasm_idb` does with a store, less the waiting: read a game's save.
    fn read(store: &mut Store, nes: &Nes) -> (Option<Vec<u8>>, Option<String>) {
        let sharing = Sharing::of(nes);
        let key = |r: Record| r.keys(nes.rom_sha256()).0;
        let get = |store: &Store, r| store.get(&key(r)).cloned();
        let own = get(store, Record::Own);
        if !sharing.applies(own.as_deref()) {
            return (own, None);
        }
        let names: Vec<_> = (0..rustynes_core::shared_save::COPIES)
            .map(|n| get(store, Record::SetAside(n)).map_or(Copy::Free, Copy::Of))
            .collect();
        let (shared, had) = (get(store, Record::Shared), get(store, Record::Had));
        match sharing.settle(own.as_deref(), shared.as_deref(), had.as_deref(), names) {
            Ok(Settled { image, store: puts }) => {
                store.extend(puts.into_iter().map(|(r, bytes)| (key(r), bytes)));
                (image, None)
            }
            Err(why) => (own, Some(why)),
        }
    }

    fn write(store: &mut Store, write: &WebBatteryWrite) {
        store.extend(
            write
                .records()
                .map(|(r, bytes)| (r.keys(write.rom_sha256()).0, bytes.to_vec())),
        );
    }

    /// Another Datach game with each `n`.
    fn datach(n: u8) -> Nes {
        let mut rom = datach_rom();
        *rom.last_mut().unwrap() = n;
        Nes::from_rom(&rom).unwrap()
    }

    /// The table in `docs/mappers.md` ("What each state of the two files leads to"), on
    /// the browser's path.
    #[test]
    fn every_state_of_the_two_datach_records() {
        // What the adapter's part and the shared one are full of; `$FF` was never used.
        for (mine, theirs) in [(0x11, 0x22), (0xFF, 0x22), (0x11, 0xFF), (0xFF, 0xFF)] {
            for own in [
                None,
                Some(384),
                Some(256),
                Some(0),
                Some(100),
                Some(300),
                Some(385),
            ] {
                for shared in [None, Some(256), Some(100), Some(300)] {
                    let case = format!("own {own:?} {mine:X}, shared {shared:?} {theirs:X}");
                    let mut nes = datach(1);
                    let sha = *nes.rom_sha256();
                    let [own_key, unit_key, kept] =
                        [Record::Own, Record::Shared, Record::SetAside(0)].map(|r| r.keys(&sha).0);
                    let mut store = Store::new();
                    store.extend(own.map(|n| (own_key.clone(), vec![mine; n])));
                    store.extend(shared.map(|n| (unit_key.clone(), vec![theirs; n])));
                    let before = store.clone();
                    let mut b = WebBattery::new();
                    b.begin(&nes).unwrap();
                    let (image, trouble) = read(&mut store, &nes);
                    let own_ok = matches!(own, None | Some(256 | 384));
                    let shared_ok = matches!(shared, None | Some(256));
                    assert_eq!(trouble.is_some(), own_ok && !shared_ok, "{case}: told");
                    if trouble.is_some() {
                        assert!(b.do_not_share(sha));
                    }
                    let restored = b.restore(&mut nes, sha, Ok(image));
                    assert_eq!(b.is_armed(), own_ok, "{case}: {restored:?}");
                    if !own_ok {
                        assert_eq!(store, before, "{case}: untouched");
                        continue;
                    }
                    let (founds, theirs_used) = (own.is_some() && mine != 0xFF, theirs != 0xFF);
                    let gets = match shared {
                        Some(256) if theirs_used || !founds => theirs,
                        _ if own.is_some() => mine,
                        _ => 0xFF,
                    };
                    assert!(nes.save_data()[..256].iter().all(|&b| b == gets), "{case}");
                    let replaced = founds && theirs_used && shared == Some(256);
                    assert_eq!(store.contains_key(&kept), replaced, "{case}");
                    assert!(b.due(&mut nes, true).is_none(), "{case}: nothing to write");
                    // A write to the cartridge's own part founds nothing.
                    nes.save_data_mut()[300] = 0x55;
                    let w = b.due(&mut nes, true).expect("a change");
                    write(&mut store, &w);
                    assert!(!b.written(w, true));
                    if shared_ok {
                        let want = (shared.is_some() || founds).then(|| vec![gets; 256]);
                        assert_eq!(store.get(&unit_key), want.as_ref(), "{case}");
                    }
                    nes.save_data_mut()[0] = 0x77;
                    let w = b.due(&mut nes, true).expect("a change");
                    write(&mut store, &w);
                    assert!(!b.written(w, true));
                    assert_eq!(store[&own_key][0], 0x77, "{case}");
                    if shared_ok {
                        assert_eq!(store[&unit_key][0], 0x77, "{case}");
                        // Its own record is an old version of the shared one now.
                        store.insert(unit_key, vec![0x44; 256]);
                        store.remove(&kept);
                        read(&mut store, &nes);
                        assert!(!store.contains_key(&kept), "{case}: no copy is due");
                    } else {
                        assert_eq!(store.get(&unit_key), before.get(&unit_key), "{case}");
                    }
                }
            }
        }
    }

    /// The last save of one game is refused, and the next one reads the shared record
    /// before it is stored: it gets the newer bytes, and the first one's retries leave
    /// them alone from then on (review on #859).
    #[test]
    fn a_refused_datach_save_neither_hides_from_nor_undoes_the_next_game() {
        let mut store = Store::new();
        let mut b = WebBattery::new();
        let open = |b: &mut WebBattery, store: &mut Store, nes: &mut Nes| {
            let sha = b.begin(nes).unwrap();
            let (image, trouble) = read(store, nes);
            assert_eq!(trouble, None);
            b.restore(nes, sha, Ok(image));
        };
        let unit = |store: &Store| store.get(SHARED_KEY).map(|u| u[0]);
        let (mut first, mut second) = (datach(1), datach(2));
        open(&mut b, &mut store, &mut first);
        first.save_data_mut()[0] = 1;
        first.save_data_mut()[300] = 0x55;
        let refused = b.detach(Some(&mut first)).expect("unsaved progress");
        open(&mut b, &mut store, &mut second);
        assert_eq!(second.save_data()[0], 1, "handed over");
        assert!(b.written(refused, false));
        assert!(!b.is_stored(&second));
        let w = b.due(&mut second, true).expect("stored from here");
        write(&mut store, &w);
        b.written(w, true);
        second.save_data_mut()[0] = 2;
        let w = b.due(&mut second, true).unwrap();
        write(&mut store, &w);
        b.written(w, true);
        assert_eq!(unit(&store), Some(2));
        let retry = b
            .retry(true)
            .expect("the first one's own record is still owed");
        write(&mut store, &retry);
        assert_eq!(unit(&store), Some(2), "not undone");
        assert_eq!(
            store[&retry.records().next().unwrap().0.keys(&retry.sha).0][300],
            0x55
        );
        // It is loaded again with that still not reported: its own part is the newest,
        // the shared one the second game's.
        assert!(b.detach(Some(&mut second)).is_none());
        b.written(retry, false);
        let mut again = datach(1);
        open(&mut b, &mut store, &mut again);
        assert_eq!((again.save_data()[0], again.save_data()[300]), (2, 0x55));
    }
}
