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
//! That holds as well for a save this page still has from before (v3.8.3): a
//! record that is there and cannot be used keeps its place, and the held save
//! waits for the game to be loaded again. And a held save from a session that was
//! not shown the record does not take its place either (v3.8.4): it is kept beside
//! it, and the game goes on from the record. Which of the browser's two stores a
//! write goes to is `crate::web_store`'s part of the same rule.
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
//!
//! # The Datach's memory
//!
//! The games of the Datach share the adapter's memory, which is the start of their save
//! RAM ([`rustynes_core::shared_save`], v3.8.3). It is a save of its own here, with a
//! record that is the same for all of them, and follows every rule above beside the
//! game's: a write that failed behind one game is what the next one starts from.

use std::time::Duration;

use rustynes_core::Nes;
use rustynes_core::shared_save::{DATACH_MAIN_UNIT, changed_since, image};
use web_time::Instant;

use crate::battery_policy::{BatteryPolicy, persists};
use crate::save_state::hex_sha256;
use crate::web_store::StoreError;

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

/// Whose save a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Home {
    /// A game's own, by its ROM hash.
    Game([u8; 32]),
    /// v3.8.3: the Datach's memory.
    MainUnit,
}

impl Home {
    /// The `IndexedDB` key.
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Game(sha) => battery_key(sha),
            Self::MainUnit => format!("{DATACH_MAIN_UNIT}:battery"),
        }
    }

    /// The `localStorage` key.
    #[must_use]
    pub fn local_key(&self) -> String {
        match self {
            Self::Game(sha) => localstorage_battery_key(sha),
            Self::MainUnit => format!("rustynes-battery-{DATACH_MAIN_UNIT}"),
        }
    }
}

/// The key, in either store, of a copy of the record at `key` that an earlier version made
/// longer than this one does ([`Nes::longer_save_len`]): the `n`th, from 0.
#[must_use]
pub fn longer_key(key: &str, n: usize) -> String {
    match n {
        0 => format!("{key}:before-v3.8.3"),
        n => format!("{key}:before-v3.8.3.{}", n + 1),
    }
}

/// The key, in either store, of a save of the record at `key` that is kept beside it because
/// neither follows from the other (`crate::web_store`, rule 4): the `n`th, from 0.
#[must_use]
pub fn apart_key(key: &str, n: usize) -> String {
    match n {
        0 => format!("{key}:apart"),
        n => format!("{key}:apart.{}", n + 1),
    }
}

/// A battery write taken by [`WebBattery::due`]: the record it is for and a
/// copy of the save RAM, so it can be stored without holding the emulator.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WebBatteryWrite {
    home: Home,
    bytes: Vec<u8>,
}

impl WebBatteryWrite {
    /// The record the write is for.
    #[must_use]
    pub const fn home(&self) -> Home {
        self.home
    }

    /// The bytes to store.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Why a stored battery record was not loaded. The session then runs without
/// persistence, and the record is left as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreError {
    /// The store could not be read, or what it holds is no save.
    Store(StoreError),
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
            Self::Store(why) => why.fmt(f),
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
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
enum State {
    /// Nothing is persisted: no ROM, a cartridge without a battery, a refused
    /// record, or a session (movie, netplay) that owns the save RAM.
    #[default]
    Off,
    /// A battery cartridge is installed and its stored save is being read.
    /// Emulation waits.
    Pending {
        /// The record that is being read.
        home: Home,
        /// This game's last save, if the browser has not said that it stored it:
        /// newer than what the read brings.
        newest: Option<Vec<u8>>,
    },
    /// Saving is armed.
    Armed {
        /// The record this save goes to.
        home: Home,
        /// The shared write policy (baseline, period, failure latch).
        policy: BatteryPolicy,
        /// The bytes of the newest write that has not reported back yet.
        in_flight: Option<Vec<u8>>,
    },
}

/// One browser session's battery save: what the wasm frontend drives from its load
/// path, its frame tick and its page-hide hook.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WebBattery {
    /// The game's own save.
    own: Slot,
    /// v3.8.3: the Datach's memory; off for every other game.
    unit: Slot,
    /// How a Datach game's own record begins, which stays as it is
    /// ([`rustynes_core::shared_save`]). Empty for every other game.
    head: Vec<u8>,
    /// Why the Datach's memory cannot be saved, until it is said.
    trouble: Option<String>,
    /// How often a save was asked for ([`Self::load`]).
    loads: u64,
}

/// One save and the record it goes to.
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
pub(crate) struct Slot {
    state: State,
    /// The browser has a record: this session read it or stored it (v3.8.4). Asked for the
    /// Datach's memory only.
    recorded: bool,
    /// Saves of games that are not there any more, or had been left once ([`Self::begin`]),
    /// that the browser has not said it stored. Written again until it does, and
    /// taken back by the game if it is loaded before that.
    unstored: Vec<Unstored>,
    /// The records that are there and could not be used. A write would replace them, so
    /// their unstored saves are only kept, for the game to take back. That belongs to the
    /// record and not to the save that waits: until a read of it succeeds, whatever becomes
    /// of the game (v3.8.3).
    unusable: std::collections::BTreeSet<Home>,
    /// Calls of [`Self::retry`] since the last one that gave a write.
    retry_calls: u32,
    /// Saves given up because there were too many ([`MAX_UNSTORED`]), and not yet
    /// taken by [`WebBattery::take_dropped`].
    dropped: usize,
}

/// A save of a game that is not there any more.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Unstored {
    write: WebBatteryWrite,
    /// The browser is at it.
    in_flight: bool,
    /// The player has been told that it was refused.
    said: bool,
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

impl Slot {
    /// `home` is to be read: the save that was never stored goes on, if there is one.
    pub(crate) fn begin(&mut self, home: Home) {
        self.let_go();
        let mine = self.unstored.iter().position(|u| u.write.home == home);
        let newest = mine.map(|i| self.unstored.remove(i).write.bytes);
        self.state = State::Pending { home, newest };
    }

    /// The record was read and `stored` is what the session has from it. Saving begins, and
    /// the save that is newer than the record is given back, if there is one.
    pub(crate) fn arm(&mut self, stored: Vec<u8>) -> Option<Vec<u8>> {
        let State::Pending { home, newest } = core::mem::take(&mut self.state) else {
            return None;
        };
        let mut policy = BatteryPolicy::new(stored);
        if newest.is_some() {
            // It is written again, also when it equals the baseline: that is what the game
            // starts with, and need not be in a record.
            policy.owe();
        }
        self.unusable.remove(&home);
        self.state = State::Armed {
            home,
            policy,
            in_flight: None,
        };
        newest
    }

    /// The save that was held is kept in the browser beside the record, and is over here.
    pub(crate) fn drop_held(&mut self) {
        if let State::Pending { newest, .. } = &mut self.state {
            *newest = None;
        }
    }

    /// The record could not be used, and the session goes on without it.
    pub(crate) fn refuse(&mut self, home: Home, why: &RestoreError) {
        // A store that did not answer may take the held save later. A
        // record that is there and cannot be used is not overwritten.
        if matches!(
            why,
            RestoreError::Store(StoreError::Unusable(_)) | RestoreError::WrongSize { .. }
        ) {
            self.unusable.insert(home);
        }
        self.let_go();
    }

    /// Whether this is `home`'s save and saving is armed.
    fn is_armed_for(&self, home: Home) -> bool {
        matches!(&self.state, State::Armed { home: bound, .. } if *bound == home)
    }

    /// Whether the store holds `live`.
    fn is_stored(&self, live: &[u8]) -> bool {
        match &self.state {
            State::Armed {
                home,
                policy,
                in_flight,
            } => {
                in_flight.is_none()
                    && !policy.is_owed()
                    && holds(*home, self.recorded, policy, live)
            }
            State::Off => true,
            State::Pending { .. } => false,
        }
    }

    /// The write that is due for `live`, if `ask` says so when none is under way.
    pub(crate) fn due(
        &mut self,
        live: &[u8],
        force: bool,
        ask: impl FnOnce(&mut BatteryPolicy) -> Option<Vec<u8>>,
    ) -> Option<WebBatteryWrite> {
        let recorded = self.recorded;
        let State::Armed {
            home,
            policy,
            in_flight,
        } = &mut self.state
        else {
            return None;
        };
        let bytes = match in_flight {
            Some(pending) if force => (live != pending.as_slice()).then(|| live.to_vec())?,
            Some(_) => return None,
            None if *home == Home::MainUnit
                && !policy.is_owed()
                && holds(*home, recorded, policy, live) =>
            {
                return None;
            }
            None => ask(policy)?,
        };
        *in_flight = Some(bytes.clone());
        Some(WebBatteryWrite { home: *home, bytes })
    }

    /// See [`WebBattery::written`].
    pub(crate) fn written(&mut self, write: WebBatteryWrite, ok: bool) -> bool {
        self.recorded |= ok;
        if let Some(i) = self.unstored.iter().position(|u| u.write == write) {
            if ok {
                self.unstored.remove(i);
                return false;
            }
            // Behind the others: one that is refused every time (it is larger than
            // what is left of the quota) must not keep them from their turn.
            let mut save = self.unstored.remove(i);
            save.in_flight = false;
            let first = !std::mem::replace(&mut save.said, true);
            self.unstored.push(save);
            return first;
        }
        let State::Armed {
            home,
            policy,
            in_flight,
        } = &mut self.state
        else {
            return false;
        };
        if write.home != *home {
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

    /// Unbind, and hold on to a save that is not known to be stored.
    pub(crate) fn let_go(&mut self) {
        let (write, in_flight) = match core::mem::take(&mut self.state) {
            State::Armed {
                home,
                in_flight: Some(bytes),
                ..
            } => (WebBatteryWrite { home, bytes }, true),
            // Its write may still be under way, or may have failed meanwhile, which
            // nothing here has noted: it is made again, at worst once too often.
            State::Pending {
                home,
                newest: Some(bytes),
            } => (WebBatteryWrite { home, bytes }, false),
            _ => return,
        };
        self.unstored.retain(|u| u.write.home != write.home);
        if self.unstored.len() == MAX_UNSTORED {
            self.unstored.remove(0);
            self.dropped += 1;
        }
        self.unstored.push(Unstored {
            write,
            in_flight,
            said: false,
        });
    }

    /// See [`WebBattery::retry`].
    pub(crate) fn retry(&mut self, force: bool) -> Option<WebBatteryWrite> {
        self.retry_calls += 1;
        if !force && self.retry_calls < crate::battery_policy::CHECK_PERIOD_FRAMES {
            return None;
        }
        self.retry_calls = 0;
        self.waiting().next()
    }

    /// The saves that may be written now; one that is taken is in flight.
    fn waiting(&mut self) -> impl Iterator<Item = WebBatteryWrite> + '_ {
        let unusable = &self.unusable;
        self.unstored
            .iter_mut()
            .filter(|u| !u.in_flight && !unusable.contains(&u.write.home))
            .map(|u| {
                u.in_flight = true;
                u.write.clone()
            })
    }
}

/// What the model of the browser (`web_keep_model`) asks, whose saves are numbers.
#[cfg(test)]
impl Slot {
    /// Every save in it.
    fn all(&mut self) -> Vec<&mut Vec<u8>> {
        let bound: Vec<&mut Vec<u8>> = match &mut self.state {
            State::Off => Vec::new(),
            State::Pending { newest, .. } => newest.iter_mut().collect(),
            State::Armed {
                policy, in_flight, ..
            } => in_flight
                .iter_mut()
                .chain([policy.baseline_mut()])
                .collect(),
        };
        let unstored = self.unstored.iter_mut().map(|u| &mut u.write.bytes);
        bound.into_iter().chain(unstored).collect()
    }

    /// Their numbers.
    pub(crate) fn names(&self) -> Vec<u8> {
        self.clone().all().iter().map(|save| save[0]).collect()
    }

    /// Give each the number that `name` has for it.
    pub(crate) fn rename(&mut self, name: impl Fn(u8) -> u8) {
        for save in self.all() {
            save[0] = name(save[0]);
        }
    }

    /// The saves that wait to be stored.
    pub(crate) fn saves(&self) -> Vec<u8> {
        self.unstored.iter().map(|u| u.write.bytes[0]).collect()
    }

    /// The save that waits for the read that is under way.
    pub(crate) fn held(&self) -> Option<&[u8]> {
        match &self.state {
            State::Pending { newest, .. } => newest.as_deref(),
            _ => None,
        }
    }

    /// Whether a save is waiting for the read that is under way, or for none.
    pub(crate) const fn is_pending(&self) -> bool {
        matches!(&self.state, State::Pending { .. })
    }

    /// Whether what is played is saved.
    pub(crate) const fn is_armed(&self) -> bool {
        matches!(&self.state, State::Armed { .. })
    }

    /// Whether the next tick writes `live`.
    pub(crate) fn wants(&self, live: &[u8]) -> bool {
        matches!(&self.state, State::Armed { policy, in_flight: None, .. }
            if policy.is_owed() || policy.baseline() != live)
    }

    /// Whether the next tick writes a save of a game that is not there.
    pub(crate) fn has_waiting(&self) -> bool {
        self.unstored.iter().any(|u| !u.in_flight)
    }

    /// Whether the last write failed, and the next one has not come yet.
    pub(crate) const fn is_failing(&self) -> bool {
        matches!(&self.state, State::Armed { policy, .. } if policy.is_failing())
    }
}

/// Whether the record of `home` needs no write for `live`. Datach memory that nobody has
/// used needs none either while there is no record ([`changed_since`]).
fn holds(home: Home, recorded: bool, policy: &BatteryPolicy, live: &[u8]) -> bool {
    match home {
        Home::Game(_) => policy.baseline() == live,
        Home::MainUnit => !changed_since(recorded, policy.baseline(), live),
    }
}

/// What the browser has for a game that starts: each record, `None` where there is none, or
/// why it could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Records {
    /// The game's own.
    pub own: Result<Option<Vec<u8>>, StoreError>,
    /// The Datach's memory; read for its games only.
    pub unit: Result<Option<Vec<u8>>, StoreError>,
    /// Whose held save ([`WebBattery::held`]) does not follow from the record that was read,
    /// and has been kept beside it: the game goes on from the record (v3.8.4).
    pub apart: Vec<Home>,
}

impl WebBattery {
    /// Nothing bound.
    #[must_use]
    pub const fn new() -> Self {
        const OFF: Slot = Slot {
            state: State::Off,
            recorded: false,
            unstored: Vec::new(),
            unusable: std::collections::BTreeSet::new(),
            retry_calls: 0,
            dropped: 0,
        };
        Self {
            own: OFF,
            unit: OFF,
            head: Vec::new(),
            trouble: None,
            loads: 0,
        }
    }

    /// Bind a freshly installed cartridge. Returns its ROM hash when it has a
    /// save to persist: the caller then reads the stored record and hands the
    /// outcome to [`Self::restore`]. Until then [`Self::is_pending`] is true
    /// and no frame may be produced. Returns `None` (and binds nothing) for a
    /// cartridge without a battery.
    pub fn begin(&mut self, nes: &Nes) -> Option<[u8; 32]> {
        self.let_go();
        if !persists(nes) {
            return None;
        }
        self.loads += 1;
        let sha = *nes.rom_sha256();
        self.own.begin(Home::Game(sha));
        if nes.shared_save_len() > 0 {
            self.unit.begin(Home::MainUnit);
        }
        Some(sha)
    }

    /// The number of the load that is under way, or was last. What was read for an earlier one
    /// must not reach [`Self::restore`] (v3.8.4): the same game may have been left and loaded
    /// again meanwhile, with a save in memory that the earlier read knows nothing of. Each load
    /// has a read of its own.
    #[must_use]
    pub const fn load(&self) -> u64 {
        self.loads
    }

    /// Whether a stored save is still being read. Emulation must not produce
    /// a frame while this is true: the game would boot on power-on RAM, see no
    /// save, and could start a new file over it.
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        matches!(self.own.state, State::Pending { .. })
    }

    /// The save of `home` that is still in memory for the session being opened, because the
    /// browser had not stored it when a game was last closed on this page.
    #[must_use]
    pub fn held(&self, home: Home) -> Option<&[u8]> {
        [&self.own, &self.unit]
            .into_iter()
            .find_map(|slot| match &slot.state {
                State::Pending {
                    home: bound,
                    newest: Some(newest),
                } if *bound == home => Some(newest.as_slice()),
                _ => None,
            })
    }

    /// Whether saving is armed.
    #[must_use]
    pub const fn is_armed(&self) -> bool {
        matches!(self.own.state, State::Armed { .. })
    }

    /// Whether `home`'s save is the one in play, and is written: another game may have come
    /// meanwhile, and the Datach's memory may not be usable.
    #[must_use]
    pub fn is_armed_for(&self, home: Home) -> bool {
        self.own.is_armed_for(home) || self.unit.is_armed_for(home)
    }

    /// Whether the browser holds `nes`'s save as it is now: no write is on its
    /// way and the last one that succeeded has these bytes. True as well when
    /// nothing is bound. False while the record is being read, so that a session
    /// does not begin on a cartridge whose save is about to arrive.
    #[must_use]
    pub fn is_stored(&self, nes: &Nes) -> bool {
        let (ram, len) = (nes.save_data(), nes.shared_save_len());
        self.own.is_stored(&image(&self.head, ram)) && self.unit.is_stored(&ram[..len])
    }

    /// Deliver the outcome of reading `sha`'s record: `Ok(Some(bytes))` for a
    /// record, `Ok(None)` for none, `Err(reason)` when the store could not be
    /// read. Loads the bytes into `nes` when they fit, and in every case but
    /// [`Restored::Stale`] releases the pending gate.
    pub fn restore(&mut self, nes: &mut Nes, sha: [u8; 32], records: Records) -> Restored {
        // Only the read this state is waiting for may land, and only into the
        // ROM it was taken for: the user can load another game, or start a
        // movie, while the read is in flight.
        let waiting =
            matches!(self.own.state, State::Pending { home, .. } if home == Home::Game(sha));
        if !waiting || *nes.rom_sha256() != sha {
            return Restored::Stale;
        }
        let expected = nes.save_data().len();
        // v3.4.0: the board loads the stored bytes and names the sizes it
        // takes (`Nes::load_save_data`), so mapper 157's v3.3.0
        // main-unit-only save still loads beside its current 384-byte image.
        let outcome = match records.own {
            Ok(Some(bytes)) if nes.load_save_data(&bytes) => Restored::Loaded,
            Ok(Some(bytes)) => Restored::Refused(RestoreError::WrongSize {
                found: bytes.len(),
                expected,
            }),
            Ok(None) => Restored::Empty,
            Err(why) => Restored::Refused(RestoreError::Store(why)),
        };
        if let Restored::Refused(why) = &outcome {
            self.own.refuse(Home::Game(sha), why);
            self.let_go();
            return outcome;
        }
        for home in records.apart {
            match home {
                Home::Game(_) => self.own.drop_held(),
                Home::MainUnit => self.unit.drop_held(),
            }
        }
        let len = nes.shared_save_len();
        self.head = nes.save_data()[..len].to_vec();
        // The baseline is taken AFTER the load, so an attached session
        // never rewrites the bytes it just read. The last save did not get there, if
        // there is one, so the game goes on from that, and not from the older one.
        if let Some(newest) = self.own.arm(nes.save_data().to_vec()) {
            nes.load_save_data(&newest);
        }
        if len > 0 {
            let main = &mut nes.save_data_mut()[..len];
            self.unit.recorded = matches!(records.unit, Ok(Some(_)));
            let refused = match records.unit {
                Ok(Some(held)) if held.len() == len => {
                    main.copy_from_slice(&held);
                    None
                }
                Ok(None) => None,
                Ok(Some(held)) => Some(RestoreError::WrongSize {
                    found: held.len(),
                    expected: len,
                }),
                Err(why) => Some(RestoreError::Store(why)),
            };
            if let Some(why) = refused {
                self.unit.refuse(Home::MainUnit, &why);
                self.trouble = Some(why.to_string());
            } else if let Some(newest) = self.unit.arm(main.to_vec()) {
                main.copy_from_slice(&newest);
            }
        }
        // They are clean (the load through `save_data_mut` marked a tracking board dirty).
        nes.clear_save_data_dirty();
        outcome
    }

    /// Why what this game leaves in the Datach's memory is not saved, if it is not.
    pub fn take_trouble(&mut self) -> Option<String> {
        let why = self.trouble.take()?;
        Some(format!(
            "What this game leaves in the Datach's own memory is not saved: {why}"
        ))
    }

    /// The write that is due now, if any. Without `force`: at most once per
    /// [`crate::battery_policy::CHECK_PERIOD_FRAMES`] calls (one call per
    /// produced frame), and never while an earlier write is in flight. With
    /// `force`: now, unless the live bytes equal the last successful write or
    /// the write already in flight. Report the outcome with [`Self::written`].
    /// More than one for a Datach game only.
    pub fn due(&mut self, nes: &mut Nes, force: bool) -> Vec<WebBatteryWrite> {
        let game = Home::Game(*nes.rom_sha256());
        if !matches!(self.own.state, State::Armed { home, .. } if home == game) {
            return Vec::new();
        }
        let len = nes.shared_save_len();
        if len == 0 {
            // Looked at only for a forced write behind another one.
            let live = if force {
                nes.save_data().to_vec()
            } else {
                Vec::new()
            };
            let ask = |policy: &mut BatteryPolicy| policy.due_and_mark_clean(nes, force);
            return self.own.due(&live, force, ask).into_iter().collect();
        }
        // Both parts share the board's dirty report, so neither goes by it.
        let own = image(&self.head, nes.save_data());
        let main = &nes.save_data()[..len];
        let own = self.own.due(&own, force, |p| p.due(&own, None, force));
        let unit = self.unit.due(main, force, |p| p.due(main, None, force));
        own.into_iter().chain(unit).collect()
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
        match write.home {
            Home::Game(_) => self.own.written(write, ok),
            Home::MainUnit => self.unit.written(write, ok),
        }
    }

    /// Stop persisting for the rest of this ROM session WITHOUT writing: the
    /// live save RAM now belongs to a movie or netplay session (see
    /// `EmuCore::start_sandboxed_session`). A read still in flight is
    /// discarded when it lands ([`Restored::Stale`]). Returns whether anything
    /// was bound.
    pub fn release(&mut self) -> bool {
        let bound = !matches!(self.own.state, State::Off);
        self.let_go();
        bound
    }

    /// Unbind, and hold on to what is not known to be stored.
    fn let_go(&mut self) {
        self.own.let_go();
        self.unit.let_go();
        self.head.clear();
        self.trouble = None;
    }

    /// A save to write again for a game that is not there any more, if the browser
    /// refused it. Call on every tick, whatever runs; without `force` it gives one
    /// about once a second. Report the outcome with [`Self::written`].
    pub fn retry(&mut self, force: bool) -> Vec<WebBatteryWrite> {
        let own = self.own.retry(force);
        own.into_iter().chain(self.unit.retry(force)).collect()
    }

    /// Every save that [`Self::retry`] would give, one after another, at once: the
    /// page is being hidden, and there may be no later. Report each outcome with
    /// [`Self::written`].
    pub fn retry_all(&mut self) -> Vec<WebBatteryWrite> {
        self.own.waiting().chain(self.unit.waiting()).collect()
    }

    /// How many saves were given up since the last call, for the player to be told.
    pub const fn take_dropped(&mut self) -> usize {
        core::mem::replace(&mut self.own.dropped, 0) + core::mem::replace(&mut self.unit.dropped, 0)
    }

    /// The final write for the outgoing cartridge (forced, and only when the
    /// save changed), then unbind. Call before a new ROM replaces `nes`.
    pub fn detach(&mut self, nes: Option<&mut Nes>) -> Vec<WebBatteryWrite> {
        let writes = nes.map_or_else(Vec::new, |nes| self.due(nes, true));
        self.let_go();
        writes
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The writes of a game that is no Datach one: at most one at a time.
    fn one(writes: Vec<WebBatteryWrite>) -> Option<WebBatteryWrite> {
        assert!(writes.len() < 2);
        writes.into_iter().next()
    }

    /// What was read for such a game.
    pub fn just(own: Result<Option<Vec<u8>>, StoreError>) -> Records {
        Records {
            own,
            unit: Ok(None),
            apart: Vec::new(),
        }
    }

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
        assert_eq!(b.restore(nes, sha, just(Ok(None))), Restored::Empty);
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
        let older = one(b.due(&mut nes, true)).expect("the periodic write");
        nes.save_data_mut()[0] = 2;
        let newer = one(b.due(&mut nes, true)).expect("the session's own");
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
            let last = one(b.detach(Some(&mut nes))).expect("unsaved progress");
            if other {
                let mut next = Nes::from_rom(&datach_rom()).unwrap();
                assert!(b.begin(&next).is_some());
                assert!(
                    b.held(Home::Game(*next.rom_sha256())).is_none(),
                    "another game's save"
                );
                let sha = *next.rom_sha256();
                assert_eq!(b.restore(&mut next, sha, just(Ok(None))), Restored::Empty);
                assert!(one(b.retry(true)).is_none(), "the browser is at it");
                assert!(b.written(last.clone(), false), "said, whatever is loaded");
                let again = one(b.retry(true)).expect("and tried again");
                assert_eq!(again, last);
                assert!(!b.written(again, false), "said once, not every second");
            }
            // Loaded again. The store still has the older save.
            let mut nes = Nes::from_rom(&rom(true)).unwrap();
            assert_eq!(b.begin(&nes), Some(sha));
            b.restore(&mut nes, sha, just(Ok(Some(old))));
            assert_eq!(nes.save_data()[0], 7, "the newest save, other: {other}");
            let again = one(b.due(&mut nes, true)).expect("and it is written again");
            assert_eq!(again.bytes()[0], 7);
            assert!(one(b.retry(true)).is_none(), "by one of the two");
            assert!(!b.written(again, true));
            assert!(one(b.due(&mut nes, true)).is_none());
        }
        // Behind a movie, and stored at the second try.
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        nes.save_data_mut()[0] = 9;
        let last = one(b.due(&mut nes, true)).expect("the movie's own");
        assert!(b.release());
        assert!(b.written(last, false));
        let calls = crate::battery_policy::CHECK_PERIOD_FRAMES;
        let mut tries = (0..calls * 2).filter_map(|_| one(b.retry(false)));
        let again = tries.next().expect("within a second");
        assert!(tries.next().is_none(), "one at a time");
        assert_eq!(again.bytes()[0], 9);
        assert!(!b.written(again, true));
        assert!(one(b.retry(true)).is_none() && b.own.unstored.is_empty());
        // A store that cannot be read does not make it forget either.
        nes.save_data_mut()[0] = 0;
        let mut b = armed(&mut nes);
        nes.save_data_mut()[0] = 5;
        let last = one(b.detach(Some(&mut nes))).expect("unsaved progress");
        assert!(b.written(last, false));
        let sha = b.begin(&nes).expect("persists");
        let refused = b.restore(&mut nes, sha, just(Err("denied".into())));
        assert!(matches!(refused, Restored::Refused(_)));
        assert_eq!(one(b.retry(true)).expect("held").bytes()[0], 5);
    }

    /// A battery cart of its own identity, whose last save the browser refused.
    fn refused_save(b: &mut WebBattery, which: u8) -> WebBatteryWrite {
        let mut image = rom(true);
        image[16 + 0x100] = which;
        let mut nes = Nes::from_rom(&image).unwrap();
        let sha = b.begin(&nes).unwrap();
        assert_eq!(b.restore(&mut nes, sha, just(Ok(None))), Restored::Empty);
        nes.save_data_mut()[0] = which;
        let last = one(b.detach(Some(&mut nes))).expect("unsaved progress");
        b.written(last.clone(), false);
        last
    }

    /// One save that is refused every time does not keep the next from its turn.
    #[test]
    fn a_save_that_never_fits_does_not_starve_another() {
        let mut b = WebBattery::new();
        let large = refused_save(&mut b, 1);
        let small = refused_save(&mut b, 2);
        assert_eq!(one(b.retry(true)).as_ref(), Some(&large));
        b.written(large.clone(), false);
        let next = one(b.retry(true)).expect("two are waiting");
        assert_eq!(next, small);
        b.written(next, true);
        assert_eq!(one(b.retry(true)), Some(large));
        assert_eq!(one(b.retry(true)), None);
    }

    /// The page is hidden with several of them waiting.
    #[test]
    fn every_waiting_save_goes_out_when_the_page_is_hidden() {
        let mut b = WebBattery::new();
        let all: Vec<_> = (1..=3).map(|n| refused_save(&mut b, n)).collect();
        assert_eq!(b.retry_all(), all);
        assert!(b.retry_all().is_empty(), "they are on their way");
    }

    /// There is a bound, and what falls out of it is said.
    #[test]
    fn a_save_that_is_given_up_is_counted() {
        let mut b = WebBattery::new();
        for n in 1..=8 {
            refused_save(&mut b, n);
        }
        assert_eq!(b.take_dropped(), 0);
        refused_save(&mut b, 9);
        assert_eq!((b.take_dropped(), b.take_dropped()), (1, 0));
        let left: Vec<u8> = b.retry_all().iter().map(|w| w.bytes()[0]).collect();
        assert_eq!(left, [2, 3, 4, 5, 6, 7, 8, 9]);
    }

    /// The store holds a record of this game that cannot be used, and this page has
    /// a save of it that was never stored. Neither may be lost.
    #[test]
    fn a_held_save_does_not_replace_a_record_that_was_refused() {
        for stored in [
            Ok(Some(vec![0x11; 100])),
            Err(StoreError::Unusable("not bytes".into())),
        ] {
            let mut b = WebBattery::new();
            let held = refused_save(&mut b, 7);
            let mut image = rom(true);
            image[16 + 0x100] = 7;
            let mut nes = Nes::from_rom(&image).unwrap();
            let sha = b.begin(&nes).unwrap();
            assert!(matches!(
                b.restore(&mut nes, sha, just(stored)),
                Restored::Refused(_)
            ));
            assert_eq!(one(b.retry(true)), None);
            assert_eq!(b.retry_all(), []);
            assert!(one(b.due(&mut nes, true)).is_none());
            // The record is gone or repaired: the game has its save back.
            assert_eq!(b.begin(&nes), Some(sha));
            assert_eq!(b.restore(&mut nes, sha, just(Ok(None))), Restored::Empty);
            assert_eq!(one(b.due(&mut nes, true)).as_ref(), Some(&held));
        }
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
            b.restore(&mut nes, sha, just(Ok(Some(stored.clone())))),
            Restored::Loaded
        );
        assert!(!b.is_pending() && b.is_armed());
        assert_eq!(nes.save_data(), stored.as_slice(), "the save came back");
        assert!(
            one(b.due(&mut nes, true)).is_none(),
            "and is not written back"
        );
    }

    /// A record of 64 KiB of an MMC5 whose iNES 1.0 header cannot say how much there is stays
    /// one: a change in any bank is written, with all of it, and the next session reads that.
    /// One of 8 KiB, or none, is written with 8 KiB (v3.8.4).
    #[test]
    fn an_mmc5_record_keeps_the_length_it_came_with() {
        const BANK: usize = 0x2000;
        let mut mmc5 = rom(true);
        mmc5[6] = 0x52;
        for len in [8 * BANK, BANK, 0] {
            let mut record = vec![0x31u8; len];
            let mut b = WebBattery::new();
            for session in 0..2 {
                let mut nes = Nes::from_rom(&mmc5).unwrap();
                let sha = b.begin(&nes).unwrap();
                let read = (!record.is_empty()).then(|| record.clone());
                let found = b.restore(&mut nes, sha, just(Ok(read.clone())));
                let want = read.map_or(Restored::Empty, |_| Restored::Loaded);
                assert_eq!(found, want, "{len}, session {session}");
                assert!(b.is_stored(&nes) && one(b.due(&mut nes, true)).is_none());
                record.resize(len.max(BANK), 0);
                *record.last_mut().unwrap() += 1;
                *nes.save_data_mut().last_mut().unwrap() += 1;
                assert!(!b.is_stored(&nes));
                let write = one(b.due(&mut nes, true)).expect("a change");
                assert!(write.bytes() == record, "{len}, session {session}");
                b.written(write, true);
                nes.power_cycle();
                assert!(nes.save_data() == record);
                assert!(b.is_stored(&nes));
            }
            // The game is left while the browser is at a write: it goes on from that save, and
            // not from the record that is read.
            let mut nes = Nes::from_rom(&mmc5).unwrap();
            let sha = b.begin(&nes).unwrap();
            b.restore(&mut nes, sha, just(Ok(Some(record.clone()))));
            *nes.save_data_mut().last_mut().unwrap() += 1;
            let newest = one(b.due(&mut nes, true)).expect("a change");
            let mut nes = Nes::from_rom(&mmc5).unwrap();
            b.begin(&nes).unwrap();
            b.restore(&mut nes, sha, just(Ok(Some(record.clone()))));
            assert!(nes.save_data() == newest.bytes(), "{len}");
        }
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
            Err("blocked".into()),
        ] {
            let mut nes = Nes::from_rom(&rom(true)).unwrap();
            let mut b = WebBattery::new();
            let sha = b.begin(&nes).unwrap();
            assert!(matches!(
                b.restore(&mut nes, sha, just(stored)),
                Restored::Refused(_)
            ));
            assert!(!b.is_pending(), "the game still runs");
            assert_eq!(nes.save_data()[0], 0, "nothing was loaded");
            run(&mut nes, 3);
            assert!(
                one(b.due(&mut nes, true)).is_none(),
                "and nothing will be written"
            );
        }
    }

    /// A record that is there and could not be used stays, whatever the game that has a
    /// save waiting does: it is opened again and left, before the read or after a store that
    /// did not answer, or a session takes its save RAM. Only a read that succeeds ends that.
    #[test]
    fn an_unusable_record_stays_until_it_was_read() {
        let size = Nes::from_rom(&rom(true)).unwrap().save_data().len();
        let unusable = [
            Ok(Some(vec![0x11u8; 100])),
            Err(StoreError::Unusable("no base64".into())),
        ];
        for stored in unusable {
            for way in 0..4 {
                let mut nes = Nes::from_rom(&rom(true)).unwrap();
                let mut b = armed(&mut nes);
                nes.save_data_mut()[0] = 7;
                let write = one(b.due(&mut nes, true)).expect("due");
                b.written(write.clone(), false);
                let last = one(b.due(&mut nes, true)).expect("tried again");
                // The game is opened again, and by now the record is another.
                let mut nes = Nes::from_rom(&rom(true)).unwrap();
                let sha = b.begin(&nes).unwrap();
                assert_eq!(last.bytes(), write.bytes());
                b.written(last, false);
                b.restore(&mut nes, sha, just(stored.clone()));
                assert!(one(b.retry(true)).is_none(), "at once");
                // Opened once more, and left again without a good read.
                assert_eq!(b.begin(&nes), Some(sha));
                match way {
                    0 => assert_eq!(b.begin(&Nes::from_rom(&rom(false)).unwrap()), None),
                    1 => assert!(b.release()),
                    2 => {
                        b.restore(&mut nes, sha, just(Err(StoreError::Unread("busy".into()))));
                    }
                    _ => {
                        b.begin(&nes);
                        b.release();
                    }
                }
                assert!(one(b.retry(true)).is_none(), "way {way}");
                assert!(b.retry_all().is_empty(), "way {way}: nor as the page goes");
                // The game takes its save back with a read that succeeds, and writes it.
                let mut nes = Nes::from_rom(&rom(true)).unwrap();
                b.begin(&nes);
                b.restore(&mut nes, sha, just(Ok(Some(vec![0x22; size]))));
                assert_eq!(nes.save_data()[0], 7, "way {way}");
                assert!(b.release());
                assert_eq!(b.begin(&nes), Some(sha));
                b.restore(&mut nes, sha, just(Ok(None)));
                nes.save_data_mut()[0] = 8;
                let write = one(b.due(&mut nes, true)).expect("due");
                assert!(b.release());
                b.written(write, false);
                assert!(
                    one(b.retry(true)).is_some(),
                    "way {way}: the record may go now"
                );
            }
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
        assert_eq!(
            b.restore(&mut nes, other, just(full.clone())),
            Restored::Stale
        );
        assert!(b.is_pending(), "still waiting for its own read");
        assert_eq!(nes.save_data()[0], 0);
        // A released session (a movie started) discards its read.
        assert!(b.release());
        assert_eq!(b.restore(&mut nes, sha, just(full)), Restored::Stale);
        assert_eq!(nes.save_data()[0], 0);
    }

    #[test]
    fn the_periodic_write_follows_the_shared_policy() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        let mut writes = 0;
        for _ in 0..(3 * CHECK_PERIOD_FRAMES) {
            nes.run_frame();
            if let Some(w) = one(b.due(&mut nes, false)) {
                writes += 1;
                assert_eq!(w.home().key(), battery_key(nes.rom_sha256()));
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
        let first = one(b.due(&mut nes, true)).expect("the program wrote its RAM");
        for _ in 0..(2 * CHECK_PERIOD_FRAMES) {
            nes.run_frame();
            assert!(
                one(b.due(&mut nes, false)).is_none(),
                "the first has not landed"
            );
        }
        // A forced write goes out anyway when the bytes moved on...
        let second = one(b.due(&mut nes, true)).expect("page hide: newer bytes");
        assert!(
            one(b.due(&mut nes, true)).is_none(),
            "...but not the same bytes twice"
        );
        // The older write lands behind the newer one: the newer stays in
        // flight, so periodic writes stay paused until it reports.
        assert!(!b.written(first, true));
        for _ in 0..CHECK_PERIOD_FRAMES {
            assert!(one(b.due(&mut nes, false)).is_none());
        }
        assert!(!b.written(second, true));
        run(&mut nes, 3);
        let mut resumed = false;
        for _ in 0..CHECK_PERIOD_FRAMES {
            resumed |= one(b.due(&mut nes, false)).is_some();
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
        let older = one(b.due(&mut nes, true)).expect("first change");
        nes.save_data_mut()[6] ^= 0xFF;
        let newer = one(b.due(&mut nes, true)).expect("page hide: newer bytes");
        assert!(!b.written(newer, true));
        // A comparison against the newer baseline: nothing to write, and the
        // board is marked clean.
        assert!(one(b.due(&mut nes, true)).is_none());
        assert_eq!(nes.is_save_data_dirty(), Some(false));
        // The older write reports last: the store may now hold it.
        assert!(!b.written(older, true));
        let rewrite = one(b.due(&mut nes, true)).expect("the newer bytes are written again");
        assert_eq!(rewrite.bytes(), nes.save_data());
    }

    #[test]
    fn a_failed_write_is_retried_and_reported_once() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        run(&mut nes, 3);
        let w = one(b.due(&mut nes, true)).unwrap();
        assert!(b.written(w, false), "first failure: report");
        let w = one(b.due(&mut nes, true)).expect("the baseline did not move: retry");
        assert!(!b.written(w, false), "second failure: quiet");
    }

    #[test]
    fn detach_writes_only_a_change_and_unbinds() {
        let mut nes = Nes::from_rom(&rom(true)).unwrap();
        let mut b = armed(&mut nes);
        assert!(
            b.clone().detach(Some(&mut nes)).is_empty(),
            "unchanged: no write"
        );
        run(&mut nes, 3);
        let w = one(b.detach(Some(&mut nes))).expect("the final write");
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
            b.restore(&mut nes, sha, just(Ok(Some(full.clone())))),
            Restored::Loaded
        );
        assert_eq!(nes.save_data(), full.as_slice());

        let mut nes = Nes::from_rom(&datach_rom()).unwrap();
        let mut b = WebBattery::new();
        let sha = b.begin(&nes).unwrap();
        assert_eq!(
            b.restore(&mut nes, sha, just(Ok(Some(full[..256].to_vec())))),
            Restored::Loaded
        );
        assert_eq!(&nes.save_data()[..256], &full[..256]);
        assert!(nes.save_data()[256..].iter().all(|&x| x == 0xFF));

        let mut nes = Nes::from_rom(&datach_rom()).unwrap();
        let mut b = WebBattery::new();
        let sha = b.begin(&nes).unwrap();
        assert!(matches!(
            b.restore(&mut nes, sha, just(Ok(Some(vec![0u8; 300])))),
            Restored::Refused(RestoreError::WrongSize {
                found: 300,
                expected: 384
            })
        ));
    }

    /// A browser's records, by key, with what `wasm_idb` does to them less the waiting.
    #[derive(Default)]
    struct Store(std::collections::BTreeMap<String, Vec<u8>>);
    impl Store {
        fn get(&self, home: Home) -> Option<Vec<u8>> {
            self.0.get(&home.key()).cloned()
        }
        fn put(&mut self, write: &WebBatteryWrite) {
            self.0.insert(write.home().key(), write.bytes().to_vec());
        }
        fn read(&self, nes: &Nes) -> Records {
            Records {
                own: Ok(self.get(Home::Game(*nes.rom_sha256()))),
                unit: Ok(self.get(Home::MainUnit)),
                apart: Vec::new(),
            }
        }
        /// Every write of `writes` ends, stored if `ok`.
        fn end(&mut self, b: &mut WebBattery, writes: Vec<WebBatteryWrite>, ok: bool) {
            for write in writes {
                if ok {
                    self.put(&write);
                }
                b.written(write, ok);
            }
        }
        /// `nes` is opened, and its records are read.
        fn open(&self, b: &mut WebBattery, nes: &mut Nes) -> Restored {
            let sha = b.begin(nes).unwrap();
            b.restore(nes, sha, self.read(nes))
        }
    }

    /// Another Datach game with each `n`.
    fn datach(n: u8) -> Nes {
        let mut rom = datach_rom();
        *rom.last_mut().unwrap() = n;
        Nes::from_rom(&rom).unwrap()
    }

    /// The table in `docs/mappers.md` ("Where the Datach's memory is saved"), on the
    /// browser's path: opening writes nothing, and each byte goes to its one home.
    #[test]
    fn every_state_of_the_two_datach_records() {
        let own = |len: usize, main: u8| [vec![main; 256], vec![0x44; len - 256]].concat();
        let owns = [(384, 0x33), (256, 0x33), (384, 0xFF), (256, 0xFF)];
        let owns = owns.map(|(len, main)| Some(own(len, main)));
        let units = [(256, 0x22), (256, 0xFF), (100, 0x22), (300, 0x22)];
        let units = units.map(|(len, byte)| Some(vec![byte; len]));
        for own in std::iter::once(None).chain(owns) {
            for unit in std::iter::once(None).chain(units.clone()) {
                let brief = |b: &Option<Vec<u8>>| b.as_ref().map(|b| (b.len(), b[0]));
                let case = format!("own {:?}, shared {:?}", brief(&own), brief(&unit));
                let (mut b, mut store, mut nes) = (WebBattery::new(), Store::default(), datach(1));
                let game = Home::Game(*nes.rom_sha256());
                for (home, bytes) in [(game, &own), (Home::MainUnit, &unit)] {
                    if let Some(bytes) = bytes {
                        store.0.insert(home.key(), bytes.clone());
                    }
                }
                let good = unit.as_ref().is_none_or(|b| b.len() == 256);
                store.open(&mut b, &mut nes);
                assert_eq!(b.take_trouble().is_none(), good, "{case}: told");
                let begins = own.as_ref().map_or(0xFF, |b| b[0]);
                let finds = unit.as_ref().filter(|_| good).map_or(begins, |b| b[0]);
                assert_eq!(nes.save_data()[..256], [finds; 256], "{case}: finds");
                assert!(b.is_stored(&nes), "{case}");
                assert!(b.due(&mut nes, true).is_empty(), "{case}: opened");

                nes.save_data_mut()[..256].fill(0x55);
                assert_eq!(b.is_stored(&nes), !good, "{case}");
                let writes = b.due(&mut nes, true);
                assert_eq!(writes.len(), usize::from(good), "{case}");
                store.end(&mut b, writes, true);
                let now = if good { Some(vec![0x55; 256]) } else { unit };
                assert_eq!(store.get(game), own, "{case}");
                assert_eq!(store.get(Home::MainUnit), now, "{case}");

                nes.save_data_mut()[256..].fill(0x66);
                let writes = b.due(&mut nes, true);
                assert_eq!(writes.len(), 1, "{case}");
                store.end(&mut b, writes, true);
                let whole = [vec![begins; 256], vec![0x66; 128]].concat();
                assert_eq!(store.get(game), Some(whole), "{case}");
                assert_eq!(store.get(Home::MainUnit), now, "{case}");
                assert!(b.is_stored(&nes), "{case}");
            }
        }
    }

    /// The first game's memory could not be stored. The next one starts from it, as from
    /// the adapter itself, and what that one had before v3.8.3 is still in its own record.
    #[test]
    fn a_refused_datach_save_neither_hides_from_nor_undoes_the_next_game() {
        let (mut b, mut store) = (WebBattery::new(), Store::default());
        let (mut first, mut second) = (datach(1), datach(2));
        let old = vec![0x33; 384];
        let game = Home::Game(*second.rom_sha256());
        store.0.insert(game.key(), old.clone());
        store.open(&mut b, &mut first);
        first.save_data_mut().fill(1);
        let refused = b.detach(Some(&mut first));
        assert_eq!(refused.len(), 2);
        store.end(&mut b, refused, false);

        store.open(&mut b, &mut second);
        assert_eq!(second.save_data()[..256], [1; 256]);
        assert_eq!(second.save_data()[256..], [0x33; 128]);
        // Only the first game's own part is left to try again: the memory is this one's.
        let retry = one(b.retry(true)).unwrap();
        assert_eq!(retry.home(), Home::Game(*first.rom_sha256()));
        store.end(&mut b, vec![retry], true);
        let writes = b.due(&mut second, true);
        assert_eq!(writes.len(), 1, "the memory, once more");
        store.end(&mut b, writes, true);
        assert_eq!(store.get(Home::MainUnit), Some(vec![1; 256]));
        assert_eq!(store.get(game), Some(old));

        second.save_data_mut()[..256].fill(2);
        let writes = b.detach(Some(&mut second));
        store.end(&mut b, writes, true);
        store.open(&mut b, &mut first);
        assert_eq!((first.save_data()[0], first.save_data()[300]), (2, 1));
    }

    /// From one game to another and back while a write is under way, in both orders of the
    /// write's failure and the read's end: it is always tried again.
    #[test]
    fn a_failed_write_is_never_stranded() {
        for before_the_read in [true, false] {
            for next in [None, Some(rom(true))] {
                let (mut b, store) = (WebBattery::new(), Store::default());
                let mut a = datach(1);
                let mut next = next.map_or_else(|| datach(2), |rom| Nes::from_rom(&rom).unwrap());
                store.open(&mut b, &mut a);
                a.save_data_mut().fill(1);
                let writes = b.detach(Some(&mut a));
                b.begin(&next).unwrap();
                b.begin(&a).unwrap();
                let fail = |b: &mut WebBattery| {
                    for write in writes.clone() {
                        b.written(write, false);
                    }
                };
                if before_the_read {
                    fail(&mut b);
                }
                store.open(&mut b, &mut next);
                if !before_the_read {
                    fail(&mut b);
                }
                // The next game's session or the retries have every byte.
                let mut left = b.retry(true);
                left.extend(b.due(&mut next, true));
                for home in [Home::Game(*a.rom_sha256()), Home::MainUnit] {
                    assert!(left.iter().any(|w| w.home() == home), "{home:?}");
                }
            }
        }
    }

    /// Memory that was never stored waits behind a record that cannot be used, for the next
    /// Datach game that can read it. Behind a store that did not answer it is tried again.
    #[test]
    fn a_held_datach_memory_does_not_replace_a_damaged_record() {
        for damaged in [true, false] {
            let (mut b, mut store) = (WebBattery::new(), Store::default());
            let (mut first, mut second) = (datach(1), datach(2));
            store.open(&mut b, &mut first);
            first.save_data_mut()[..256].fill(1);
            let refused = b.detach(Some(&mut first));
            store.end(&mut b, refused, false);
            let sha = b.begin(&second).unwrap();
            assert!(b.held(Home::MainUnit).is_some() && b.held(Home::Game(sha)).is_none());
            let unit = if damaged {
                Ok(Some(vec![7; 100]))
            } else {
                Err("busy".into())
            };
            let own = Ok(None);
            assert_eq!(
                b.restore(
                    &mut second,
                    sha,
                    Records {
                        own,
                        unit,
                        apart: Vec::new()
                    }
                ),
                Restored::Empty
            );
            assert!(b.is_armed_for(Home::Game(sha)) && !b.is_armed_for(Home::MainUnit));
            assert_eq!(b.retry_all().is_empty(), damaged);
            // Later the record can be read, and is older than what was kept.
            store.0.insert(Home::MainUnit.key(), vec![9; 256]);
            store.open(&mut b, &mut second);
            assert!(b.is_armed_for(Home::MainUnit));
            assert_eq!(second.save_data()[..256], [1; 256]);
            assert_eq!(b.due(&mut second, true).len(), 1);
        }
    }

    /// v3.8.4: a save that was played without the record's being read is not what the game
    /// goes on from once the record is there. It is dropped only where it was kept.
    #[test]
    fn a_held_save_that_was_kept_apart_leaves_the_record_alone() {
        for kept in [true, false] {
            let mut b = WebBattery::new();
            let mut nes = Nes::from_rom(&rom(true)).unwrap();
            let sha = b.begin(&nes).unwrap();
            let home = Home::Game(sha);
            assert!(b.held(home).is_none());
            b.restore(&mut nes, sha, just(Ok(None)));
            nes.save_data_mut().fill(2);
            let refused = one(b.detach(Some(&mut nes))).unwrap();
            b.written(refused.clone(), false);
            b.begin(&nes).unwrap();
            assert_eq!(b.held(home), Some(refused.bytes()));
            let record = vec![1; 0x2000];
            if kept {
                let mut records = just(Ok(Some(record.clone())));
                records.apart.push(home);
                assert_eq!(b.restore(&mut nes, sha, records), Restored::Loaded);
                assert_eq!(nes.save_data(), record);
                assert!(b.is_stored(&nes) && b.due(&mut nes, true).is_empty());
                assert_eq!(b.retry_all(), []);
            } else {
                // No copy could be made: nothing takes the record's place, and the held one
                // is still tried where it belongs.
                let why = StoreError::Held("full".into());
                let got = b.restore(&mut nes, sha, just(Err(why)));
                assert!(matches!(got, Restored::Refused(_)));
                assert!(!b.is_armed() && b.due(&mut nes, true).is_empty());
                assert_eq!(b.retry_all(), [refused]);
            }
        }
    }

    /// A save of an old version has the memory full of zeros, and the game clears it: nobody
    /// has used it, so it does not become the record.
    #[test]
    fn unused_datach_memory_makes_no_record() {
        let (mut b, mut store) = (WebBattery::new(), Store::default());
        let mut nes = datach(1);
        let game = Home::Game(*nes.rom_sha256());
        store.0.insert(game.key(), vec![0; 384]);
        store.open(&mut b, &mut nes);
        nes.save_data_mut()[..256].fill(0xFF);
        assert!(b.is_stored(&nes));
        assert_eq!(b.due(&mut nes, true), []);
    }

    /// v3.8.4: once there is a record, a change from one blank to the other goes to it: the
    /// next game would find what this one erased.
    #[test]
    fn datach_memory_erased_in_the_record_is_stored() {
        let (mut b, mut store) = (WebBattery::new(), Store::default());
        store.0.insert(Home::MainUnit.key(), vec![0; 256]);
        for blank in [0xFF, 0] {
            let mut nes = datach(1);
            store.open(&mut b, &mut nes);
            nes.save_data_mut()[..256].fill(blank);
            assert!(!b.is_stored(&nes));
            let writes = b.due(&mut nes, true);
            store.end(&mut b, writes, true);
            assert_eq!(store.get(Home::MainUnit), Some(vec![blank; 256]));
        }
    }

    /// The memory that was refused behind one game is the same as the next one's own old
    /// bytes. It still has to become the record: a third game would not find it.
    #[test]
    fn a_held_datach_memory_becomes_the_record_whatever_it_is() {
        let (mut b, mut store) = (WebBattery::new(), Store::default());
        let (mut first, mut second) = (datach(1), datach(2));
        let own = Home::Game(*second.rom_sha256());
        store.0.insert(own.key(), vec![0x33; 384]);
        store.open(&mut b, &mut first);
        first.save_data_mut()[..256].fill(0x33);
        let refused = b.detach(Some(&mut first));
        store.end(&mut b, refused, false);
        store.open(&mut b, &mut second);
        assert!(!b.is_stored(&second));
        let writes = b.due(&mut second, true);
        store.end(&mut b, writes, true);
        assert_eq!(store.get(Home::MainUnit), Some(vec![0x33; 256]));
        assert!(b.is_stored(&second));
    }

    /// The Datach's record cannot be read: the game goes on with its own, and that record
    /// is not written.
    #[test]
    fn an_unreadable_datach_record_is_said_and_left() {
        let (mut b, mut nes) = (WebBattery::new(), datach(1));
        let sha = b.begin(&nes).unwrap();
        let records = Records {
            own: Ok(Some(vec![3; 384])),
            unit: Err("denied".into()),
            apart: Vec::new(),
        };
        assert_eq!(b.restore(&mut nes, sha, records), Restored::Loaded);
        assert!(b.take_trouble().unwrap().contains("denied"));
        nes.save_data_mut().fill(4);
        let write = one(b.due(&mut nes, true)).unwrap();
        assert_eq!(write.bytes()[..256], [3; 256]);
        assert_eq!(write.bytes()[256..], [4; 128]);
    }
}
