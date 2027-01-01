// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading and writing a player's saves in the browser's two stores (v3.8.4).
//!
//! `web_store` has the rules, each by itself. What a read or a write does step by step, in
//! which order, and what becomes of it when a step fails is here, written against the trait
//! [`Stores`]. In the browser that is `wasm_idb`, which only moves bytes. In the tests it is a
//! model of a browser, in which every step can fail and another page can act between any two:
//! `web_keep_model` goes through every sequence of them up to a depth, with this code.
//!
//! Until then these steps were in `wasm_idb`, where no native test reached them, and each
//! review found another combination of failures that lost a save.

// Everything here runs on the browser's one thread.
#![allow(clippy::future_not_send, async_fn_in_trait)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::task::{Poll, Waker};

use rustynes_core::save_copy::{COPIES, Copy, place_for};

use crate::web_battery::{Home, WebBatteryWrite, apart_key, longer_key};
use crate::web_store::{
    Beside, Copies, Indexed, Local, Mark, Note, Place, Session, StoreError, decode_local,
    encode_local, pick, print_of,
};

/// Why there is no connection to `IndexedDB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoDb {
    /// This page has no `IndexedDB` at all.
    Absent,
    /// It has, and it did not open.
    NotOpened,
}

/// What a write may take the place of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// Whatever is there.
    Anything,
    /// Nothing: a record that is there already stays, and that is an error.
    Nothing,
    /// Nothing, or a record as long as the new one. Another one stays, and that is an error:
    /// it is damaged, or not what it is taken for (the Datach's memory, v3.8.3).
    SameLength,
}

/// The browser's two stores. Nothing here decides anything.
pub trait Stores {
    /// An open connection to `IndexedDB`.
    type Db;

    /// Open `IndexedDB`.
    async fn open(&self) -> Result<Self::Db, NoDb>;
    /// The records `key` and `other` as they are at one moment. `None` only where there is
    /// none.
    async fn read_both(
        &self,
        db: &Self::Db,
        key: &str,
        other: &str,
    ) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), StoreError>;
    /// The record `key`. `Ok(None)` only when there is none.
    async fn read(&self, db: &Self::Db, key: &str) -> Result<Option<Vec<u8>>, StoreError>;
    /// Store a record, in one transaction with what [`Over`] asks.
    async fn write(&self, db: &Self::Db, key: &str, bytes: &[u8], over: Over)
    -> Result<(), String>;
    /// Make the record `key` what `change` makes of it, in one transaction. Returns it.
    async fn amend(
        &self,
        db: &Self::Db,
        key: &str,
        change: impl FnOnce(Option<Vec<u8>>) -> Vec<u8>,
    ) -> Result<Vec<u8>, String>;

    /// Whether the page has `localStorage`, and may use it.
    fn has_local(&self) -> bool;
    /// The text under `key` in `localStorage`. A page without it has nothing in it.
    fn local_text(&self, key: &str) -> Result<Option<String>, StoreError>;
    /// Put `text` there.
    fn local_put(&self, key: &str, text: &str) -> Result<(), String>;
    /// Remove `key`. Whether it is gone.
    fn local_remove(&self, key: &str) -> bool;

    /// `bytes` as base64. `None` if the browser cannot.
    fn encode(&self, bytes: &[u8]) -> Option<String>;
    /// Undo [`Self::encode`].
    fn decode(&self, text: &str) -> Option<Vec<u8>>;
    /// A number for [`Mark::own`], which no other copy has.
    fn number(&self) -> u64;

    /// A line for the browser's console.
    fn log(&self, what: &str);
    /// A message for the player about a battery save.
    fn tell(&self, what: String);
}

/// Which copy in `localStorage` [`Keeper::retire_copy`] is about.
enum Older {
    /// The one of this text, or none, and no other: another page may have saved since.
    This(Option<String>),
    /// One that could not be read, or is damaged. It stays.
    Unseen,
}

/// What [`Keeper::get_battery`] found.
#[derive(Debug)]
pub struct Found {
    /// The record, if there is one.
    pub bytes: Option<Vec<u8>>,
    /// What the read found out about the two stores.
    pub session: Session,
    /// The held save does not follow from the record, and is stored beside it.
    pub apart: bool,
}

/// What one page does with the two stores, and what it knows about them.
pub struct Keeper<S> {
    /// The browser.
    pub stores: S,
    /// What each game of this page knows about the two stores, from its read on. By game,
    /// because a write can be tried again after the next game has been loaded.
    pub sessions: RefCell<BTreeMap<Home, Session>>,
    /// The saves ([`print_of`]) of which the player was told that they are kept apart, or,
    /// with `false`, that no copy could be made.
    pub apart_said: RefCell<BTreeSet<(u64, bool)>>,
    /// Who is at work with each record, and who waits ([`Keeper::take_place`]).
    lines: Rc<RefCell<BTreeMap<String, Line>>>,
}

/// What the player reads when a save in `localStorage` is not the one the game goes on from.
const KEPT_BESIDE: &str = "The browser's other store has another save of this game, and neither \
                           follows from the other. It is kept beside this one";

/// And when there could be no copy of it.
const LEFT_THERE: &str =
    "The browser's other store has another save of this game. It is left there";

/// The steps of this page with one record: one at a time, in the order in which they were asked
/// for. A game can be left and opened again while its last write is on its way, and a slot be
/// saved twice. The second then finds what the first has left, in the stores and in
/// [`Keeper::sessions`].
#[derive(Default)]
struct Line {
    /// The number that the next one gets.
    next: u64,
    /// Those that wait or are at work.
    in_it: BTreeSet<u64>,
    waiting: Vec<Waker>,
}

/// A place in a [`Line`], until it is dropped. It is taken when a step is asked for, and not
/// when its task first runs: what was asked for later comes later.
pub struct InLine {
    lines: Rc<RefCell<BTreeMap<String, Line>>>,
    key: String,
    number: u64,
}

impl InLine {
    /// Wait until the steps before it are over.
    async fn come(&self) {
        core::future::poll_fn(|cx| match self.lines.borrow_mut().get_mut(&self.key) {
            Some(line) if line.in_it.first() != Some(&self.number) => {
                line.waiting.push(cx.waker().clone());
                Poll::Pending
            }
            _ => Poll::Ready(()),
        })
        .await;
    }
}

impl Drop for InLine {
    fn drop(&mut self) {
        let mut lines = self.lines.borrow_mut();
        if let Some(line) = lines.get_mut(&self.key) {
            line.in_it.remove(&self.number);
            for waker in line.waiting.drain(..) {
                waker.wake();
            }
            if line.in_it.is_empty() {
                lines.remove(&self.key);
            }
        }
    }
}

/// What a look into the two stores gave.
struct Seen<Db> {
    indexed: Indexed,
    /// The connection, if there is one.
    db: Option<Db>,
    /// The record's note at the same moment.
    note: Option<Note>,
    /// What `localStorage` has.
    text: Result<Option<String>, StoreError>,
}

/// What became of a copy in `localStorage` that is over.
enum Retired {
    /// It is not there.
    Gone,
    /// It is, and a [`Note`] of this number is about it.
    Noted {
        count: u64,
        /// The note names it. Without that a state saved there still comes first.
        named: bool,
    },
}

/// Where a record's [`Note`] is. Written only when a copy in `localStorage` could not be
/// removed.
fn over_key(key: &str) -> String {
    format!("{key}:local-over")
}

/// The note that `record` is. Without one it is that of number 0.
fn note_in(record: Option<&[u8]>) -> Note {
    record.and_then(Note::from_bytes).unwrap_or_default()
}

impl<S: Stores> Keeper<S> {
    /// A page that has just been opened.
    pub fn new(stores: S) -> Self {
        Self {
            stores,
            sessions: RefCell::new(BTreeMap::new()),
            apart_said: RefCell::new(BTreeSet::new()),
            lines: Rc::default(),
        }
    }

    /// The next place in the line of the record `key`.
    #[must_use]
    pub fn take_place(&self, key: String) -> InLine {
        let mut lines = self.lines.borrow_mut();
        let line = lines.entry(key.clone()).or_default();
        line.next += 1;
        line.in_it.insert(line.next);
        InLine {
            number: line.next,
            lines: Rc::clone(&self.lines),
            key,
        }
    }

    /// What `localStorage` has under `key`.
    fn local_read(&self, key: &str) -> Result<Option<Local>, StoreError> {
        self.local_of(self.stores.local_text(key)?)
    }

    /// The copy that `text` of `localStorage` is.
    fn local_of(&self, text: Option<String>) -> Result<Option<Local>, StoreError> {
        let Some(value) = text else {
            return Ok(None);
        };
        let (encoded, newer) = decode_local(&value);
        self.stores
            .decode(encoded)
            .map(|bytes| Some(Local { bytes, newer }))
            .ok_or_else(|| StoreError::Unusable("the localStorage value is not base64".into()))
    }

    /// Put `bytes` there. `newer`: with a [`Mark`], of which [`Mark::own`] is made here.
    fn local_write(&self, key: &str, bytes: &[u8], newer: Option<Mark>) -> Result<(), String> {
        let encoded = self.stores.encode(bytes).ok_or("base64 encoding failed")?;
        let mark = newer.map(|mark| Mark {
            own: self.stores.number(),
            ..mark
        });
        self.stores.local_put(key, &encode_local(&encoded, mark))
    }

    /// Move what is under `key` to the first free one of `names`, unless one of them has it:
    /// another save is to stand under `key`. A value that is damaged is moved as it is.
    ///
    /// # Errors
    ///
    /// It could not be read or not be put there, or no name is free. `key` must then not be
    /// written.
    fn local_set_aside(&self, key: &str, names: &[String]) -> Result<(), String> {
        let value = self.stores.local_text(key).map_err(|why| why.to_string())?;
        let Some(value) = value else {
            return Ok(());
        };
        let held = names.iter().map(|name| match self.stores.local_text(name) {
            Ok(None) => Copy::Free,
            Ok(Some(text)) => Copy::Of(text.into_bytes()),
            Err(_) => Copy::Unknown,
        });
        let Some(n) = place_for(value.as_bytes(), held)? else {
            return Ok(());
        };
        self.stores.local_put(&names[n], &value)?;
        self.stores.tell(KEPT_BESIDE.into());
        Ok(())
    }

    /// Something later than `localStorage`'s copy is stored at `key`: remove it, or note that
    /// it is over, so that it does not come first at the next visit.
    ///
    /// # Errors
    ///
    /// It could not be noted, or the copy there is not the one that `older` names. That one
    /// is then neither removed nor noted.
    async fn retire_copy(
        &self,
        db: &S::Db,
        key: &str,
        local_key: &str,
        older: &Older,
    ) -> Result<Retired, String> {
        // Nothing waits between the look and the removal, so nothing comes between.
        let now = self.stores.local_text(local_key);
        if now == Ok(None) {
            return Ok(Retired::Gone);
        }
        let (remove, text) = match older {
            Older::This(text) => match now {
                Ok(now) if now != *text => return Err("another page has saved there".into()),
                now => (now.is_ok(), text.clone()),
            },
            Older::Unseen => (false, None),
        };
        if remove && self.stores.local_remove(local_key) {
            return Ok(Retired::Gone);
        }
        let copy = text.and_then(|text| decode_local(&text).1);
        // In one transaction: another page may be noting something too.
        let note = self
            .stores
            .amend(db, &over_key(key), |last| {
                note_in(last.as_deref()).next(copy).to_bytes()
            })
            .await?;
        Ok(Retired::Noted {
            count: note_in(Some(&note)).count,
            named: copy.is_some(),
        })
    }

    /// What the two stores have under `key` and `local_key`.
    async fn look(&self, key: &str, local_key: &str) -> Result<Seen<S::Db>, StoreError> {
        // Another page can move a save from one store to the other while this one reads, and
        // then it would be in neither.
        for _ in 0..10 {
            let before = self.stores.local_text(local_key);
            let (indexed, db, note) = match self.stores.open().await {
                Ok(db) => {
                    let both = self.stores.read_both(&db, key, &over_key(key)).await?;
                    (
                        Indexed::Read(both.0),
                        Some(db),
                        Some(note_in(both.1.as_deref())),
                    )
                }
                Err(NoDb::Absent) => (Indexed::Absent, None, None),
                Err(NoDb::NotOpened) => (Indexed::NotOpened, None, None),
            };
            let text = self.stores.local_text(local_key);
            if text == before {
                return Ok(Seen {
                    indexed,
                    db,
                    note,
                    text,
                });
            }
        }
        Err("it changes while it is read".into())
    }

    // --- battery saves ---------------------------------------------------------------------------

    /// Read a game's battery record, in its `place` in the line of [`Home::key`]. "None" and "could not be read" are told apart: a
    /// failed read that looked like "no save" would arm the session from power-on RAM, and
    /// its first write would replace the player's save with it.
    ///
    /// `held`: what an earlier session of this page could not store and left in memory
    /// (`WebBattery::held`). The game goes on from that, unless it does not follow from what
    /// is stored ([`Session::is_apart_from`]): then it is kept beside that first, and
    /// [`Found::apart`] says so.
    ///
    /// `longer`: how long this game's record was in an earlier version
    /// (`Nes::longer_save_len`). One of that length is copied before the game gets it, since
    /// the next write is shorter.
    ///
    /// What the read found out about the two stores comes with it and is not this game's
    /// session yet: another read of the same record may have been faster, and the game then
    /// goes on from that one. [`Self::begin_session`] makes it so once the game has accepted
    /// the read.
    ///
    /// # Errors
    ///
    /// The `IndexedDB` request failed, or a record is there that is no byte array or no
    /// valid base64.
    pub async fn get_battery(
        &self,
        place: InLine,
        home: Home,
        held: Option<&[u8]>,
        longer: Option<usize>,
    ) -> Result<Found, StoreError> {
        place.come().await;
        let key = home.key();
        let Seen {
            indexed,
            db,
            note,
            text,
        } = self.look(&key, &home.local_key()).await?;
        let indexed = indexed.with_a_store(self.stores.has_local())?;
        let has_record = matches!(indexed, Indexed::Read(Some(_)));
        let local = text.clone().and_then(|text| self.local_of(text));
        // One that the note names is what the record followed from. Any other that is not
        // taken is somebody's save.
        let over = matches!((&local, note), (Ok(Some(l)), Some(note)) if l.is_named_by(note));
        let counts = |l: Local| match note {
            Some(note) => l.unless_over(note),
            None => l,
        };
        let (bytes, session) = pick(indexed, local.clone().map(|l| l.map(counts)))?;
        let mut session = note.map_or(session, |note| session.knowing(note.count));
        match (session.beside(), local, &db) {
            (Beside::Another, Ok(Some(l)), Some(db)) => {
                if over
                    || bytes.as_ref() == Some(&l.bytes)
                    || self.set_aside(db, home, &l.bytes).await
                {
                    // Unless another page has saved there since.
                    if self.stores.local_text(&home.local_key()) == text
                        && self.stores.local_remove(&home.local_key())
                    {
                        session = session.with_nothing_beside();
                    }
                }
            }
            (Beside::Unread, Err(StoreError::Unread(_)), _) if has_record => self.stores.tell(
                "The browser's other store cannot be read. If it has a newer save of this game, \
                 that one is not lost"
                    .into(),
            ),
            _ => {}
        }
        if let Some(own) = bytes.as_deref().filter(|own| Some(own.len()) == longer) {
            self.keep_copy(db.as_ref(), home, own, longer_key)
                .await
                .map_err(|why| {
                    StoreError::Unusable(format!(
                        "it is of an earlier version and no copy of it: {why}"
                    ))
                })?;
        }
        let earlier = self.sessions.borrow().get(&home).copied();
        let earlier = earlier.filter(|_| held.is_some());
        // The same bytes need no copy, and there is nothing to be said of them.
        let apart = held
            .filter(|held| bytes.as_deref() != Some(held))
            .filter(|_| earlier.is_none_or(|e| Session::is_apart_from(e, bytes.as_deref())));
        if let Some(held) = apart {
            let kept = self.keep_copy(db.as_ref(), home, held, apart_key).await;
            if let Err(why) = kept {
                if let Some(session) = self.sessions.borrow_mut().get_mut(&home) {
                    *session = session.to_be_kept_apart();
                }
                return Err(StoreError::Held(why));
            }
            self.stores.log(
                "battery save: what was played while the store did not open is kept beside the save",
            );
        }
        Ok(Found {
            bytes,
            session: if apart.is_some() {
                session
            } else {
                session.going_on_from(earlier)
            },
            apart: apart.is_some(),
        })
    }

    /// Keep the save `own`, which `localStorage` has beside the record of `home`, in
    /// `IndexedDB` too, and say so once. Whether it is there.
    async fn set_aside(&self, db: &S::Db, home: Home, own: &[u8]) -> bool {
        match self.keep_copy(Some(db), home, own, apart_key).await {
            Ok(_) => {
                self.say_apart(own, true);
                true
            }
            Err(why) => {
                self.stores
                    .log(&format!("battery save: no copy of the other one ({why})"));
                self.say_apart(own, false);
                false
            }
        }
    }

    /// `own` is kept apart, or (not `kept`) the browser says that it took no copy. Each is
    /// said once, and not again when the write that follows fails and is tried again.
    fn say_apart(&self, own: &[u8], kept: bool) {
        let new = (print_of(Some(own)), kept);
        if self.apart_said.borrow_mut().insert(new) {
            let what = if kept { KEPT_BESIDE } else { LEFT_THERE };
            self.stores.tell(what.into());
        }
    }

    /// Keep a copy of `own`, a save of `home`, under a free one of the names that `name`
    /// gives, unless there is one already; returns whether it made one. In `localStorage`
    /// only for a browser without the other store.
    async fn keep_copy(
        &self,
        db: Option<&S::Db>,
        home: Home,
        own: &[u8],
        name: fn(&str, usize) -> String,
    ) -> Result<bool, String> {
        let mut names = Vec::new();
        for n in 0..COPIES {
            let held = match db {
                Some(db) => self.stores.read(db, &name(&home.key(), n)).await,
                None => self
                    .local_read(&name(&home.local_key(), n))
                    .map(|held| held.map(|held| held.bytes)),
            };
            names.push(match held {
                Ok(None) => Copy::Free,
                Ok(Some(bytes)) => Copy::Of(bytes),
                // Not to be written over; another name may be free.
                Err(_) => Copy::Unknown,
            });
        }
        let Some(n) = place_for(own, names)? else {
            return Ok(false);
        };
        match db {
            // Another page may have taken the name since: that is an error, and nothing is
            // lost.
            Some(db) => {
                let key = name(&home.key(), n);
                self.stores.write(db, &key, own, Over::Nothing).await
            }
            None => self.local_write(&name(&home.local_key(), n), own, None),
        }
        .map(|()| true)
    }

    /// What is in `localStorage` before a write to `IndexedDB` takes its place. If it is
    /// not the copy that this session follows from (`own`), it could not be read when the game
    /// was loaded ([`Copies::Find`]), or another page has put it there: it is kept beside the
    /// record first.
    ///
    /// Returns the copy that may be removed afterwards. What does not say what it is, or is
    /// damaged, stays where it is.
    async fn find_copy(&self, db: &S::Db, home: Home, own: Option<u64>) -> Result<Older, String> {
        let Ok(text) = self.stores.local_text(&home.local_key()) else {
            return Ok(Older::Unseen);
        };
        let Some(value) = &text else {
            return Ok(Older::This(None));
        };
        let Some(held) = self.stores.decode(decode_local(value).0) else {
            return Ok(Older::Unseen);
        };
        if own == Some(print_of(Some(&held))) {
            return Ok(Older::This(text));
        }
        if self
            .stores
            .read(db, &home.key())
            .await
            .map_err(|why| why.to_string())?
            .as_ref()
            == Some(&held)
        {
            return Ok(Older::This(text));
        }
        let kept = self.keep_copy(Some(db), home, &held, apart_key).await;
        self.say_apart(&held, kept.is_ok());
        kept?;
        Ok(Older::This(text))
    }

    /// The game goes on from the read of `home` that `session` came with.
    pub fn begin_session(&self, home: Home, session: Session) {
        self.sessions.borrow_mut().insert(home, session);
        // Said once a game: the Datach's memory has a session beside its own.
        if session.missed() && matches!(home, Home::Game(_)) {
            self.stores.tell(
                "The browser's save store did not open: this session saves in its other store"
                    .into(),
            );
        }
    }

    /// Store one battery write. Returns whether the browser accepted it.
    ///
    /// The outcome is reported back to `crate::web_battery::WebBattery::written`, which
    /// moves the baseline only on success, so a rejected write (a full quota) is retried at
    /// the next comparison.
    pub async fn put_battery(&self, turn: InLine, write: &WebBatteryWrite) -> bool {
        turn.come().await;
        let home = write.home();
        let Some(session) = self.sessions.borrow().get(&home).copied() else {
            self.stores
                .log("battery save: the store was never read for this game, so nothing is written");
            return false;
        };
        let db = self.stores.open().await;
        if session.is_kept_apart() {
            let db = match &db {
                Ok(db) => Some(db),
                Err(NoDb::Absent) => None,
                Err(NoDb::NotOpened) => return false,
            };
            let kept = self.keep_copy(db, home, write.bytes(), apart_key).await;
            if kept.is_ok() {
                self.say_apart(write.bytes(), true);
            }
            return kept.is_ok();
        }
        let place = session.place(db.is_ok());
        let local_key = home.local_key();
        let over = match home {
            Home::Game(_) => Over::Anything,
            // Also one that was damaged after the game began (v3.8.3).
            Home::MainUnit => Over::SameLength,
        };
        let stored = match (place, &db) {
            (Place::Indexed { copies }, Ok(db)) => {
                self.put_indexed(db, home, write.bytes(), over, copies, session.local())
                    .await
            }
            (Place::Local { newer }, _) => {
                // Nothing waits here, so nothing comes between.
                let mark = newer.then(|| Mark {
                    seen: session.seen(),
                    over: session.known(),
                    own: 0,
                });
                self.make_room(&local_key, write.bytes(), over, session.local())
                    .and_then(|()| self.local_write(&local_key, write.bytes(), mark))
                    .map(|()| (true, None))
            }
            (Place::Indexed { .. }, Err(_)) => Err("IndexedDB did not open".into()),
        };
        let (settled, note) = match stored {
            Ok(done) => done,
            Err(why) => {
                self.stores
                    .log(&format!("battery save: not stored ({why})"));
                return false;
            }
        };
        if let Some(session) = self.sessions.borrow_mut().get_mut(&home) {
            session.stored(place, settled);
            *session = session.with_stored(place, write.bytes());
            if let Some(note) = note {
                *session = session.knowing(note);
            }
        }
        true
    }

    /// `bytes` are to stand under `local_key`: whatever is there and is not the copy that this
    /// session follows from (`own`) is moved to another name first.
    ///
    /// # Errors
    ///
    /// It could not be moved, or is not to be replaced. Nothing may then be written there.
    fn make_room(
        &self,
        local_key: &str,
        bytes: &[u8],
        over: Over,
        own: Option<u64>,
    ) -> Result<(), String> {
        let text = self
            .stores
            .local_text(local_key)
            .map_err(|why| why.to_string())?;
        let held = self.local_of(text);
        if over != Over::Anything
            && !matches!(&held, Ok(held) if held.as_ref().is_none_or(|h| h.bytes.len() == bytes.len()))
        {
            return Err("the record in localStorage is damaged and is not replaced".into());
        }
        if matches!(&held, Ok(Some(held)) if own == Some(print_of(Some(&held.bytes)))) {
            return Ok(());
        }
        let names: Vec<_> = (0..COPIES).map(|n| apart_key(local_key, n)).collect();
        self.local_set_aside(local_key, &names)
            .map_err(|why| format!("the other save there is not replaced: {why}"))
    }

    /// The part of [`Self::put_battery`] that goes to `IndexedDB`. Returns whether no copy in
    /// `localStorage` can come before it any more, and the number of a [`Note`] it made.
    async fn put_indexed(
        &self,
        db: &S::Db,
        home: Home,
        bytes: &[u8],
        over: Over,
        copies: Copies,
        own: Option<u64>,
    ) -> Result<(bool, Option<u64>), String> {
        if copies == Copies::Leave {
            self.stores.write(db, &home.key(), bytes, over).await?;
            return Ok((true, None));
        }
        let mut older = self.find_copy(db, home, own).await?;
        self.stores.write(db, &home.key(), bytes, over).await?;
        // The save is stored whatever becomes of the copy, and the next write tries again.
        let (key, local_key) = (home.key(), home.local_key());
        let mut retired = self.retire_copy(db, &key, &local_key, &older).await;
        if retired.is_err() {
            // What another page has put there since is kept as well, and then this is later.
            if let Ok(found) = self.find_copy(db, home, own).await {
                older = found;
                retired = self.retire_copy(db, &key, &local_key, &older).await;
            }
        }
        if let Err(why) = &retired {
            self.stores.log(&format!(
                "battery save: an older copy stays in localStorage ({why})"
            ));
        }
        Ok(match retired {
            Ok(Retired::Gone) => (true, None),
            Ok(Retired::Noted { count, .. }) => (true, Some(count)),
            Err(_) => (false, None),
        })
    }

    // --- save states -----------------------------------------------------------------------------

    /// Store the state `blob` under `key`, or under `local_key` in `localStorage` where
    /// `IndexedDB` does not open. `Ok(Some(why))`: it is stored, and may not be the one that
    /// comes first later. The player has asked for this save, so that is said every time.
    ///
    /// # Errors
    ///
    /// v2.9.9 (NF-19): a short reason when the state was NOT stored.
    pub async fn put_state(
        &self,
        place: InLine,
        key: &str,
        local_key: &str,
        blob: &[u8],
    ) -> Result<Option<&'static str>, String> {
        place.come().await;
        let Ok(db) = self.stores.open().await else {
            self.stores
                .log("save state: IndexedDB unavailable, so localStorage takes it");
            // The player has just chosen this state for this slot, so it is newer than
            // whatever IndexedDB has there (`web_store`, rule 2).
            let newest = Mark {
                seen: Mark::CHOSEN,
                ..Mark::default()
            };
            return self
                .local_write(local_key, blob, Some(newest))
                .map(|()| None)
                .map_err(|why| format!("browser storage unavailable or full ({why})"));
        };
        // What another page saves there from now on is later than this one.
        let older = self
            .stores
            .local_text(local_key)
            .map_or(Older::Unseen, Older::This);
        if let Err(why) = self.stores.write(&db, key, blob, Over::Anything).await {
            self.stores.log(&format!("save state: not stored ({why})"));
            return Err(format!(
                "the browser did not store it ({why}; is its storage full?)"
            ));
        }
        Ok(match self.retire_copy(&db, key, local_key, &older).await {
            Ok(Retired::Gone | Retired::Noted { named: true, .. }) => None,
            // One that was saved while IndexedDB did not open says "the newest" of itself.
            Ok(Retired::Noted { named: false, .. }) => Some(
                "the browser's other store cannot be read: an older one in it may come first later",
            ),
            Err(why) => {
                self.stores
                    .log(&format!("save state: another one stays ({why})"));
                Some("another one is in the browser's other store and may come first later")
            }
        })
    }

    /// Of what the two stores have for a state, the one that comes first, whether
    /// `localStorage` could not be read, and what the look found out.
    fn first_state(
        &self,
        indexed: Indexed,
        note: Option<Note>,
        text: Result<Option<String>, StoreError>,
    ) -> Result<(Option<Vec<u8>>, bool, Session), StoreError> {
        let indexed = indexed.with_a_store(self.stores.has_local())?;
        let local = text.and_then(|text| self.local_of(text));
        let unread = matches!(&local, Err(StoreError::Unread(_)));
        let counts = |l: Local| match note {
            Some(note) => l.unless_over(note),
            None => l,
        };
        let (bytes, session) = pick(indexed, local.map(|l| l.map(counts)))?;
        Ok((bytes, unread, session))
    }

    /// Read a state back: `Ok(None)` when the slot is empty.
    ///
    /// An old copy in `localStorage` fills an empty `IndexedDB` slot and is moved there;
    /// it never replaces a state that is in it (`web_store`). Until v3.8.3 a FAILED
    /// read counted as an empty slot, so the old copy was loaded and then written over
    /// the state that had not been read.
    ///
    /// # Errors
    ///
    /// The slot could not be read, or holds something else than a state.
    pub async fn get_state(
        &self,
        place: InLine,
        key: &str,
        local_key: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        place.come().await;
        let seen = self.look(key, local_key).await.map_err(|e| e.to_string())?;
        let empty = seen.indexed == Indexed::Read(None);
        let (bytes, unread, session) = self
            .first_state(seen.indexed, seen.note, seen.text)
            .map_err(|e| e.to_string())?;
        let Some(bytes) = bytes else {
            return if session.missed() {
                Err("the browser's storage did not open".into())
            } else if unread {
                Err("the browser's other store, which may have it, cannot be read".into())
            } else {
                Ok(None)
            };
        };
        if unread {
            self.stores.tell(
                "The browser's other store cannot be read: it may have a newer state for this slot"
                    .into(),
            );
        }
        if session.missed() {
            self.stores.tell(
                "The browser's save store did not open. This state is from its other store, and \
                 a newer one may be in the first"
                    .into(),
            );
        }
        // `Over::Nothing`: the player may have saved to the slot since it was read.
        if let Some(db) = seen.db
            && empty
            && self
                .stores
                .write(&db, key, &bytes, Over::Nothing)
                .await
                .is_ok()
        {
            self.stores
                .log(&format!("{key} moved from localStorage to IndexedDB"));
            // Unless the player has saved meanwhile and that went to `localStorage`.
            if matches!(self.local_read(local_key), Ok(Some(l)) if l.bytes == bytes) {
                // One that stays is the same state.
                let _gone = self.stores.local_remove(local_key);
            }
        }
        Ok(Some(bytes))
    }

    /// The states of a game for the grid, by their keys: each `Ok(None)` where the slot is
    /// empty. Reads only.
    pub async fn scan_states(
        &self,
        keys: &[(String, String)],
    ) -> Vec<Result<Option<Vec<u8>>, StoreError>> {
        let mut out = Vec::with_capacity(keys.len());
        let db = self.stores.open().await;
        for (key, local_key) in keys {
            let seen =
                match &db {
                    Ok(db) => self.stores.read_both(db, key, &over_key(key)).await.map(
                        |(record, note)| (Indexed::Read(record), Some(note_in(note.as_deref()))),
                    ),
                    Err(NoDb::Absent) => Ok((Indexed::Absent, None)),
                    Err(NoDb::NotOpened) => Ok((Indexed::NotOpened, None)),
                };
            let found = seen.and_then(|(indexed, note)| {
                self.first_state(indexed, note, self.stores.local_text(local_key))
            });
            out.push(match found {
                Ok((None, _, session)) if session.missed() => Err("it did not open".into()),
                Ok((None, true, _)) => Err("the other store cannot be read".into()),
                found => found.map(|(bytes, ..)| bytes),
            });
        }
        out
    }
}
