// SPDX-License-Identifier: GPL-3.0-or-later
//! Every sequence of what can happen to a player's save in a browser, up to a depth (v3.8.4).
//!
//! A small browser: two stores, of which every call can fail, and one or two pages with the
//! same game. The pages run the program's own code ([`Keeper`] and the page's `Slot`) as tasks
//! of a scheduler; only the stores are a model. Wherever that code waits, everything else that
//! can happen is tried: another step of the same page, one of the other page, and that the
//! page is closed and the rest of the step never runs. States that differ only in names count
//! once, so the sequences are not written out but none is left out either.
//!
//! A save is a number. Each has the one it was played from, so it is known what follows from
//! what.
//!
//! # What has to hold
//!
//! 1. **No save that a store took is lost,** nor one in memory while the page is open. It is
//!    there, or one that was played from it, or a copy beside the record. The one exception is
//!    two pages that play the same game at once: there the last save counts, as with two
//!    windows of any program. It covers a save that came after the other page had read what it
//!    plays, and that page then *saved*; nothing may be removed for any other reason.
//! 2. **What is loaded is the last save that was stored,** or one played from it, unless the
//!    player is told.
//! 3. **The player is told** when something is kept apart, when a save could not be stored, and
//!    when it could not be read.
//!
//! # What the model takes for granted
//!
//! | It says | Because |
//! | --- | --- |
//! | Two steps of a page do not run at the same moment; one goes on only where the other waits | A page has one thread. |
//! | A step is asked for in the order of its clicks, and a write before a load that follows it | [`Keeper::take_place`] is called where it is asked for, and the line it gives a place in is the program's own, so it is in the model. |
//! | A request to `IndexedDB` has its effect when it is made, and is answered later | Transactions that touch the same records run in the order in which they were made, also those of two pages (`IndexedDB`, "transaction scheduling"). What else happens in between is tried. |
//! | `read_both`, `amend` and a write with what it asks first are one step | Each is one transaction. |
//! | What one page puts into `localStorage` the other sees at once | **Not promised.** Pages in two processes can be behind by a moment. That is a case of two pages at once, where the last save counts. |
//! | A write that is answered with "stored" is stored | The program waits for `complete`. A browser can lose it with the power all the same. |
//! | A write that is answered with "not stored" may be stored | Tried. |
//! | Every call is answered | A request has to end with `success` or `error`, and a transaction with `complete` or `abort`. One that never did would hold up those behind it in the line: the game waits, and a save stays in memory. |
//! | Any call can fail, whatever the last one said; that the page may not use `localStorage` holds for a step | Tried. That setting is the browser's, and not the moment's. |
//! | Two different saves have different hashes ([`print_of`]) | 64 bits. Two saves with the same bytes are one save. |
//! | A number for a mark is given once | Random, below 2^53. |
//! | There is a free name for a copy | There are nine. With none, nothing is replaced, and that is an error as any other (`save_copy`). No search is that long. |
//! | There are at most two pages | A third could do nothing that the second cannot do in two steps. |
//! | The page closes without a last write | With one it is `Save` or `Tick`, and then closed. |
//! | The save is a game's own | The Datach's memory goes through the same code under its own key. That a record of another length is not replaced has tests of its own. |
//! | No page is an older version | One of v3.8.3 removes a copy without a look, and does not say from what it follows. It reads these marks as damaged, and leaves them. |
//! | A movie, a match or another game is `Leave`, and a power cycle after one is `Return` | The page does the same with its save then (`WebBattery::release`, `begin`). |
//! | Ten or so steps, a few failures, and one or two overlaps | The bounds of the tests below. [`further`] takes others. |

// The model runs on one thread, and its stores answer at once.
#![allow(
    clippy::future_not_send,
    clippy::unused_async,
    clippy::unused_async_trait_impl
)]

use core::cell::{Cell, RefCell};
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use super::{Mark, Note, Session, StoreError, decode_local, encode_local, print_of};
use crate::web_battery::{Home, RestoreError, Slot, WebBatteryWrite};
use crate::web_keep::{InLine, Keeper, NoDb, Over, Stores};

/// The game.
const HOME: Home = Home::Game([1; 32]);

/// A slot of save states, in the two stores.
const SLOT: (&str, &str) = ("slot", "local-slot");

/// Which record a key is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Save,
    Apart,
    Note,
    State,
}

fn kind(key: &str) -> Kind {
    if key.contains(":apart") {
        Kind::Apart
    } else if key.ends_with(":local-over") {
        Kind::Note
    } else if key.ends_with(SLOT.0) {
        Kind::State
    } else {
        Kind::Save
    }
}

/// A question to which there is more than one answer. 0 is "it works", or "go on".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    /// What `IndexedDB` says when it is opened.
    Open,
    Read(Kind),
    /// 2: it is stored, and the browser says that it is not.
    Write(Kind),
    LocalRead,
    LocalWrite(Kind),
    LocalRemove,
    /// Whether the page may use `localStorage` at all, in this step.
    LocalShut,
    /// Who goes on where a step waits.
    Turn,
}

/// The answers in one episode: those before the last one are given, so that all can be gone
/// through.
#[derive(Default)]
struct Answers {
    given: Vec<u8>,
    asked: Vec<(usize, Ask, u8, u8)>,
    /// How many more may be other than "it works".
    faults: u8,
    /// And how many more other than "go on".
    turns: u8,
}

impl Answers {
    fn of(&mut self, step: usize, ask: Ask, ways: usize) -> usize {
        let left = if ask == Ask::Turn {
            &mut self.turns
        } else {
            &mut self.faults
        };
        let ways = if *left == 0 { 1 } else { ways };
        let answer = self.given.get(self.asked.len()).copied().unwrap_or(0);
        *left -= u8::from(answer > 0);
        let ways = u8::try_from(ways).expect("few");
        self.asked.push((step, ask, ways, answer));
        usize::from(answer)
    }

    /// The answers to give next, after these.
    fn next(self) -> Option<Vec<u8>> {
        let mut answers: Vec<_> = self.asked.iter().map(|(.., a)| *a).collect();
        while let Some(last) = answers.pop() {
            if last + 1 < self.asked[answers.len()].2 {
                answers.push(last + 1);
                return Some(answers);
            }
        }
        None
    }
}

/// What is in the two stores.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Disk {
    indexed: BTreeMap<String, Vec<u8>>,
    local: BTreeMap<String, String>,
}

/// One page with the game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Page {
    /// The page is there.
    open: bool,
    /// The game is the one that runs, loaded or about to be.
    playing: bool,
    /// What it knows ([`Keeper`]).
    session: Option<Session>,
    said: BTreeSet<(u64, bool)>,
    slot: Slot,
    /// The save RAM.
    live: u8,
    /// The newest save that was made in this page, until it is over.
    made: u8,
    /// How often the game was loaded here ([`crate::web_battery::WebBattery::load`]).
    load: u8,
    /// What the other page has stored since this one read what its game goes on from.
    unseen: BTreeSet<u8>,
    /// A save was not stored, and the player knows.
    warned: bool,
}

/// What a page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Act {
    /// It is opened, or opened again: what was in its memory is gone, and a step that was
    /// under way does not go on.
    Open,
    /// The player saves in the game, and the page's tick looks at it.
    Save,
    /// The tick looks again, and a save that is not stored is written.
    Tick,
    /// Another game is loaded.
    Leave,
    /// This one is loaded again, also without another one in between.
    Return,
    /// A state is saved to the slot.
    PutState,
    /// The slot is loaded.
    GetState,
}

/// What the pages do in a search for saves, and in one for save states.
const SAVES: &[Act] = &[Act::Save, Act::Open, Act::Leave, Act::Return, Act::Tick];
const STATES: &[Act] = &[Act::PutState, Act::GetState];

/// A save: what it was played from, and in which page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Played {
    from: u8,
    page: u8,
}

/// The whole, while nothing is under way.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct World {
    disk: Disk,
    pages: [Page; 2],
    /// By number; the one of 0 is none.
    saves: Vec<Played>,
    /// The last save that came into a store.
    newest: u8,
    /// The saves that a store has taken, and said so, without those from which another of them
    /// was played.
    taken: BTreeSet<u8>,
    /// Saves that the other page has saved after, without having seen them.
    passed: BTreeSet<u8>,
    /// The copies that the player was told about.
    told_of: BTreeSet<u8>,
    /// Saves that a page had in memory when it was closed, and that no store had taken: that
    /// they are not stored was said, and nobody can be told that a copy was just made.
    cut: BTreeSet<u8>,
    /// The save states, in the order in which they came into a store.
    states: Vec<u8>,
    /// Those of which nobody was told "saved": not yet, or because the browser denied it.
    unsaved: BTreeSet<u8>,
    /// The player knows that the last one may not be the one that comes first.
    doubt: bool,
}

impl World {
    fn new() -> Self {
        Self {
            saves: vec![Played::default()],
            ..Self::default()
        }
    }

    /// Whether `late` is `early`, or was played from it.
    fn follows(&self, late: u8, early: u8) -> bool {
        let mut at = late;
        while at > early {
            at = self.saves[usize::from(at)].from;
        }
        at == early
    }

    /// The saves that are in the stores: in the two records, and beside them. Not a copy that
    /// the note names: it is over, and goes as soon as the browser removes it.
    fn stored(&self) -> (BTreeSet<u8>, BTreeSet<u8>) {
        let notes = self
            .disk
            .indexed
            .iter()
            .filter(|(k, _)| kind(k) == Kind::Note);
        let named: BTreeSet<u64> = notes.filter_map(|(_, n)| Note::from_bytes(n)?.of).collect();
        let is_over = |text: &String| {
            let mark = decode_local(text).1;
            mark.is_some_and(|mark| named.contains(&mark.own))
        };
        let (mut first, mut apart) = (BTreeSet::new(), BTreeSet::new());
        let indexed = self.disk.indexed.iter().map(|(k, v)| (kind(k), v[0]));
        let local = self
            .disk
            .local
            .iter()
            .filter(|(_, text)| !is_over(text))
            .map(|(k, text)| (kind(k), number(text)));
        for (kind, save) in indexed.chain(local) {
            match kind {
                Kind::Save => first.insert(save),
                Kind::Apart => apart.insert(save),
                Kind::Note | Kind::State => false,
            };
        }
        (first, apart)
    }

    /// The player is told something: of what is there now.
    fn hear(&mut self) {
        let (first, apart) = self.stored();
        self.told_of.extend(first.union(&apart));
    }

    /// `save` is now in one of the two places where a load looks, put there by `page`.
    fn put(&mut self, page: usize, save: u8) {
        self.newest = save;
        let unseen = self.pages[page].unseen.clone();
        self.passed.extend(unseen);
        if self.pages[1 - page].open {
            self.pages[1 - page].unseen.insert(save);
        }
    }

    /// Where the last state is of which the player was told that it is saved.
    fn last_state(&self) -> Option<usize> {
        self.states.iter().rposition(|s| !self.unsaved.contains(s))
    }

    /// The state `state` is now in one of the two stores.
    fn put_state(&mut self, state: u8) {
        // A load can move one from one store to the other.
        if !self.states.contains(&state) {
            self.states.push(state);
        }
    }

    /// The browser has said that it has stored `save`.
    fn take(&mut self, save: u8) {
        if self.taken.iter().any(|t| self.follows(*t, save)) {
            return;
        }
        let older: Vec<_> = self.taken.iter().copied().collect();
        for t in older {
            if self.follows(save, t) {
                self.taken.remove(&t);
            }
        }
        self.taken.insert(save);
    }

    /// What has to hold when nothing is under way.
    fn check(&mut self) -> Result<(), String> {
        let (first, apart) = self.stored();
        let all: BTreeSet<u8> = first.union(&apart).copied().collect();
        self.told_of.retain(|save| all.contains(save));
        // (3) Of a copy from which nothing else follows that the player has: a page can be
        // closed between the copy and the word, and a browser say that it has not made it.
        let mut elsewhere = first;
        elsewhere.extend(self.pages.iter().flat_map(|p| p.slot.names()));
        elsewhere.extend(self.pages.iter().filter(|p| p.playing).map(|p| p.live));
        self.cut.retain(|save| !self.taken.contains(save));
        let silent = |save: &&u8| {
            !self.told_of.contains(save)
                && !self.cut.contains(save)
                && !elsewhere.iter().any(|e| self.follows(*e, **save))
        };
        if let Some(save) = apart.iter().find(silent) {
            return Err(format!("(3) nobody was told that {save} is kept apart"));
        }
        for p in &self.pages {
            if p.playing && p.slot.is_failing() && !p.warned {
                return Err(format!("(3) nobody was told that {} is not stored", p.live));
            }
        }
        // (1)
        let there = |save: u8| all.iter().any(|now| self.follows(*now, save));
        let over = |save: u8| self.passed.iter().any(|by| self.follows(*by, save));
        if let Some(save) = self.taken.iter().find(|s| !there(**s) && !over(**s)) {
            return Err(format!("(1) {save} was stored and is gone"));
        }
        for p in self.pages.iter().filter(|p| p.open && p.made > 0) {
            let held = p.slot.saves();
            if !(there(p.made)
                || over(p.made)
                || held.iter().any(|now| self.follows(*now, p.made))
                || p.playing && self.follows(p.live, p.made))
            {
                return Err(format!("(1) {} was in memory and is gone", p.made));
            }
        }
        let taken: BTreeSet<u8> = self.taken.iter().copied().filter(|s| there(*s)).collect();
        let made = [0, 1].map(|i| {
            let made = self.pages[i].made;
            if over(made) && !there(made) { 0 } else { made }
        });
        for (p, made) in self.pages.iter_mut().zip(made) {
            p.made = made;
        }
        self.taken = taken;
        self.passed.clear();
        Ok(())
    }

    /// Whether `page` can do `act` now.
    fn can(&self, page: usize, act: Act) -> bool {
        let p = &self.pages[page];
        match act {
            Act::Open | Act::PutState | Act::GetState => true,
            Act::Save => p.playing && p.slot.is_armed(),
            Act::Tick if p.playing => p.slot.wants(&[p.live]),
            Act::Tick => p.open && p.slot.has_waiting(),
            Act::Leave => p.playing,
            Act::Return => p.open,
        }
    }

    /// The same world with the smallest numbers, so that two which differ only in them are one.
    fn small(mut self) -> Self {
        let (first, apart) = self.stored();
        let mut used: BTreeSet<u8> = first.union(&apart).copied().collect();
        used.extend(&self.taken);
        used.extend([0, self.newest]);
        // Of the states that were there before the last one it matters only that they were.
        self.states = self.states.split_off(self.last_state().unwrap_or(0));
        self.unsaved.retain(|state| self.states.contains(state));
        used.extend(&self.states);
        let held = self.disk.indexed.iter();
        let held = held.filter(|(k, _)| kind(k) == Kind::State);
        used.extend(held.map(|(_, state)| state[0]));
        // Also one that is over.
        let held = self.disk.local.iter();
        let held = held.filter(|(k, _)| kind(k) != Kind::Note);
        used.extend(held.map(|(_, text)| number(text)));
        for p in &mut self.pages {
            used.extend(p.slot.names());
            used.extend([p.live, p.made]);
        }
        for p in &mut self.pages {
            p.unseen.retain(|save| used.contains(save));
        }
        self.cut.retain(|save| used.contains(save));
        let used: Vec<u8> = used.into_iter().collect();
        let name = |save: u8| u8::try_from(used.binary_search(&save).expect("used")).expect("few");
        let saves = used.iter().map(|&save| {
            let mut played = self.saves[usize::from(save)];
            while used.binary_search(&played.from).is_err() {
                played.from = self.saves[usize::from(played.from)].from;
            }
            played.from = name(played.from);
            played
        });
        let saves = saves.collect();
        let mut owns = vec![0];
        let mut own = |n: u64| {
            let known = owns.iter().position(|o| *o == n);
            known.unwrap_or_else(|| {
                owns.push(n);
                owns.len() - 1
            }) as u64
        };
        // Of a save that is nowhere any more it is enough that it is no other.
        let named = |print: u64| {
            let known = used.iter().find(|s| print_of(Some(&[**s])) == print);
            match known {
                Some(save) => print_of(Some(&[name(*save)])),
                None if print == print_of(None) => print,
                None => u64::MAX,
            }
        };
        for text in self.disk.local.values_mut() {
            let save = name(number(text));
            let mark = decode_local(text).1.map(|m| Mark {
                own: own(m.own),
                over: m.over.map(named),
                ..m
            });
            *text = encode_local(&format!("{save:02x}"), mark);
        }
        for (key, bytes) in &mut self.disk.indexed {
            if kind(key) == Kind::Note {
                let note = Note::from_bytes(bytes).expect("a note");
                let of = note.of.map(&mut own);
                *bytes = Note { of, ..note }.to_bytes();
            } else {
                bytes[0] = name(bytes[0]);
            }
        }
        for p in &mut self.pages {
            p.load = 0; // none is under way
            p.slot.rename(name);
            (p.live, p.made) = (name(p.live), name(p.made));
            p.unseen = p.unseen.iter().map(|s| name(*s)).collect();
            p.said = p.said.iter().map(|(s, kept)| (named(*s), *kept)).collect();
            p.said.retain(|(s, _)| *s != u64::MAX);
            if let Some(session) = &mut p.session {
                session.known = session.known.map(named);
                session.local = session.local.map(named);
            }
        }
        self.taken = self.taken.iter().map(|s| name(*s)).collect();
        self.told_of = self.told_of.iter().map(|s| name(*s)).collect();
        self.cut = self.cut.iter().map(|s| name(*s)).collect();
        self.newest = name(self.newest);
        self.states = self.states.iter().map(|s| name(*s)).collect();
        self.unsaved = self.unsaved.iter().map(|s| name(*s)).collect();
        self.saves = saves;
        self
    }
}

/// The save in a text of `localStorage`.
fn number(text: &str) -> u8 {
    u8::from_str_radix(decode_local(text).0, 16).expect("a number")
}

// --- one episode ---------------------------------------------------------------------------------

/// What the steps of an episode share.
struct Scene {
    world: RefCell<World>,
    answers: RefCell<Answers>,
    /// The step that runs now.
    step: Cell<usize>,
    /// The steps that load the game, each with what its page had not seen until it read.
    loads: RefCell<BTreeMap<usize, BTreeSet<u8>>>,
    /// The steps that load the slot, each with the last saved state when it looked.
    looks: RefCell<BTreeMap<usize, Option<u8>>>,
    /// The step that ran last waits for a store, and not for its place in a line.
    waits: Cell<bool>,
    /// How often the player of each page was told something.
    told: [Cell<u32>; 2],
    /// What was other than "it works" and "go on".
    log: RefCell<Vec<String>>,
    /// An older state was loaded. That is wrong unless the player is told by the end: the word
    /// about the newer one may come a moment after the load that was waiting behind it.
    older: RefCell<Option<String>>,
    /// The player was told that the last state may not be the one that comes first.
    doubted: Cell<bool>,
    /// The first thing that did not hold.
    wrong: RefCell<Option<String>>,
}

impl Scene {
    fn ask(&self, ask: Ask, ways: usize) -> usize {
        let step = self.step.get();
        let answer = self.answers.borrow_mut().of(step, ask, ways);
        if answer > 0 && ask != Ask::Turn {
            self.note(|| format!("step {step}: {ask:?} {answer}"));
        }
        answer
    }

    fn note(&self, what: impl FnOnce() -> String) {
        self.log.borrow_mut().push(what());
    }

    /// The same for the whole of a step.
    fn is_shut(&self) -> bool {
        let step = self.step.get();
        let asked = self.answers.borrow();
        let known = asked
            .asked
            .iter()
            .find(|(s, a, ..)| (*s, *a) == (step, Ask::LocalShut))
            .map(|(.., answer)| *answer);
        drop(asked);
        known.map_or_else(|| self.ask(Ask::LocalShut, 2), usize::from) > 0
    }

    fn page<T>(&self, page: usize, f: impl FnOnce(&mut Page) -> T) -> T {
        f(&mut self.world.borrow_mut().pages[page])
    }

    fn tell(&self, page: usize) {
        self.told[page].set(self.told[page].get() + 1);
        self.world.borrow_mut().hear();
    }

    fn is_wrong(&self, why: String) {
        self.wrong.borrow_mut().get_or_insert(why);
    }
}

/// Wait once: whatever else can happen may happen here.
async fn turn(scene: &Scene) {
    let mut waited = false;
    core::future::poll_fn(|_| {
        if core::mem::replace(&mut waited, true) {
            Poll::Ready(())
        } else {
            scene.waits.set(true);
            Poll::Pending
        }
    })
    .await;
}

/// The browser as one page sees it.
///
/// `IndexedDB` does a request in its turn, which is the order in which they are made, and
/// says so later. So the effect is here at the request, and the page waits after it.
struct Browser {
    scene: Rc<Scene>,
    page: usize,
}

impl Stores for Browser {
    type Db = ();

    async fn open(&self) -> Result<(), NoDb> {
        // A load sees from here on what is there; a write of its page before it did not.
        if let Some(before) = self
            .scene
            .loads
            .borrow_mut()
            .get_mut(&self.scene.step.get())
        {
            before.extend(
                self.scene
                    .page(self.page, |p| std::mem::take(&mut p.unseen)),
            );
        }
        if let Some(last) = self
            .scene
            .looks
            .borrow_mut()
            .get_mut(&self.scene.step.get())
        {
            let world = self.scene.world.borrow();
            // With the doubt that the player has now, whatever becomes of it while this looks.
            let sure = world.last_state().filter(|_| !world.doubt);
            last.get_or_insert(sure.map_or(0, |i| world.states[i]));
        }
        let answer = self.scene.ask(Ask::Open, 2);
        turn(&self.scene).await;
        if answer == 0 {
            Ok(())
        } else {
            Err(NoDb::NotOpened)
        }
    }

    async fn read_both(
        &self,
        (): &(),
        key: &str,
        other: &str,
    ) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), StoreError> {
        let answer = self.scene.ask(Ask::Read(kind(key)), 2);
        let found = {
            let world = self.scene.world.borrow();
            let get = |key| world.disk.indexed.get(key).cloned();
            (get(key), get(other))
        };
        turn(&self.scene).await;
        if answer == 0 {
            Ok(found)
        } else {
            Err("no".into())
        }
    }

    async fn read(&self, (): &(), key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let answer = self.scene.ask(Ask::Read(kind(key)), 2);
        let found = self.scene.world.borrow().disk.indexed.get(key).cloned();
        turn(&self.scene).await;
        if answer == 0 {
            Ok(found)
        } else {
            Err("no".into())
        }
    }

    async fn write(&self, (): &(), key: &str, bytes: &[u8], over: Over) -> Result<(), String> {
        let kind = kind(key);
        let answer = self.scene.ask(Ask::Write(kind), 3);
        let result = if answer == 1 {
            Err("no")
        } else {
            let mut world = self.scene.world.borrow_mut();
            let held = world.disk.indexed.get(key);
            let may = match over {
                Over::Anything => true,
                Over::Nothing => held.is_none(),
                Over::SameLength => held.is_none_or(|h| h.len() == bytes.len()),
            };
            if may {
                world.disk.indexed.insert(key.into(), bytes.into());
                match kind {
                    Kind::Save => world.put(self.page, bytes[0]),
                    Kind::State => world.put_state(bytes[0]),
                    Kind::Apart | Kind::Note => {}
                }
            }
            match (may, answer) {
                (false, _) => Err("something is there"),
                (true, 2) => Err("it says no, and has done it"),
                (true, _) => Ok(()),
            }
        };
        turn(&self.scene).await;
        result.map_err(Into::into)
    }

    async fn amend(
        &self,
        (): &(),
        key: &str,
        change: impl FnOnce(Option<Vec<u8>>) -> Vec<u8>,
    ) -> Result<Vec<u8>, String> {
        let answer = self.scene.ask(Ask::Write(kind(key)), 3);
        let new = {
            let indexed = &mut self.scene.world.borrow_mut().disk.indexed;
            let new = change(indexed.get(key).cloned());
            if answer != 1 {
                indexed.insert(key.into(), new.clone());
            }
            new
        };
        turn(&self.scene).await;
        if answer == 0 {
            Ok(new)
        } else {
            Err("no".into())
        }
    }

    fn has_local(&self) -> bool {
        !self.scene.is_shut()
    }

    fn local_text(&self, key: &str) -> Result<Option<String>, StoreError> {
        if self.scene.is_shut() {
            return Err(StoreError::Shut);
        }
        match self.scene.ask(Ask::LocalRead, 2) {
            0 => Ok(self.scene.world.borrow().disk.local.get(key).cloned()),
            _ => Err("no".into()),
        }
    }

    fn local_put(&self, key: &str, text: &str) -> Result<(), String> {
        let kind = kind(key);
        if self.scene.is_shut() || self.scene.ask(Ask::LocalWrite(kind), 2) > 0 {
            return Err("no".into());
        }
        let mut world = self.scene.world.borrow_mut();
        world.disk.local.insert(key.into(), text.into());
        match kind {
            Kind::Save => world.put(self.page, number(text)),
            Kind::State => world.put_state(number(text)),
            Kind::Apart | Kind::Note => {}
        }
        drop(world);
        Ok(())
    }

    fn local_remove(&self, key: &str) -> bool {
        if self.scene.is_shut() || self.scene.ask(Ask::LocalRemove, 2) > 0 {
            return false;
        }
        self.scene.world.borrow_mut().disk.local.remove(key);
        true
    }

    fn encode(&self, bytes: &[u8]) -> Option<String> {
        let digits = |text: String, b: &u8| text + &format!("{b:02x}");
        Some(bytes.iter().fold(String::new(), digits))
    }

    fn decode(&self, text: &str) -> Option<Vec<u8>> {
        let digits = text.as_bytes().chunks(2);
        let byte = |d: &[u8]| u8::from_str_radix(core::str::from_utf8(d).ok()?, 16).ok();
        digits.map(byte).collect()
    }

    fn number(&self) -> u64 {
        let disk = &self.scene.world.borrow().disk;
        let marks = disk.local.values().filter_map(|t| decode_local(t).1);
        let named = disk.indexed.iter().filter(|(k, _)| kind(k) == Kind::Note);
        let named = named.filter_map(|(_, n)| Note::from_bytes(n)?.of);
        1 + marks.map(|m| m.own).chain(named).max().unwrap_or(0)
    }

    fn log(&self, _what: &str) {}

    fn tell(&self, _what: String) {
        self.scene.tell(self.page);
    }
}

type Keep = Rc<Keeper<Browser>>;

/// A step that is under way.
struct Task {
    page: usize,
    step: usize,
    /// Another one of its page is at work with the same record.
    in_line: bool,
    rest: Pin<Box<dyn Future<Output = ()>>>,
}

struct Episode {
    scene: Rc<Scene>,
    keepers: [Keep; 2],
    tasks: Vec<Task>,
    /// How many acts have begun.
    acts: usize,
    /// And how many steps.
    steps: usize,
}

impl Episode {
    fn new(world: World, answers: Answers) -> Self {
        let scene = Rc::new(Scene {
            world: RefCell::new(world),
            answers: RefCell::new(answers),
            step: Cell::new(0),
            loads: RefCell::default(),
            looks: RefCell::default(),
            waits: Cell::new(false),
            told: [Cell::new(0), Cell::new(0)],
            log: RefCell::default(),
            older: RefCell::new(None),
            doubted: Cell::new(false),
            wrong: RefCell::new(None),
        });
        let keepers = [0, 1].map(|page| {
            let keeper = Keeper::new(Browser {
                scene: Rc::clone(&scene),
                page,
            });
            scene.page(page, |p| {
                keeper.apart_said.replace(p.said.clone());
                if let Some(session) = p.session {
                    keeper.sessions.borrow_mut().insert(HOME, session);
                }
            });
            Rc::new(keeper)
        });
        Self {
            scene,
            keepers,
            tasks: Vec::new(),
            acts: 0,
            steps: 0,
        }
    }

    /// What is to be written now, as the page asks; `force` when its game goes.
    fn due(&self, page: usize, force: bool) -> Option<WebBatteryWrite> {
        self.scene.page(page, |p| {
            if !p.playing {
                return p.slot.retry(true);
            }
            let live = [p.live];
            p.slot
                .due(&live, force, |policy| policy.due(&live, None, true))
        })
    }

    /// Begin `act` in `page`: what it does at once, and the rest as a task.
    fn begin(&mut self, page: usize, act: Act) {
        self.acts += 1;
        // What is done at once asks for nothing.
        self.scene.step.set(0);
        let scene = Rc::clone(&self.scene);
        let mut rest: Vec<Pin<Box<dyn Future<Output = ()>>>> = Vec::new();
        let store = |write, keeper: Keep| {
            let place = keeper.take_place(HOME.key());
            Box::pin(store(Rc::clone(&scene), page, keeper, place, write))
        };
        match act {
            Act::Open => {
                self.tasks.retain(|task| task.page != page);
                let mut world = scene.world.borrow_mut();
                let gone = std::mem::take(&mut world.pages[page]);
                world.cut.extend(gone.slot.names());
                world.cut.extend([gone.live, gone.made]);
                drop(world);
                self.keepers[page] = Rc::new(Keeper::new(Browser {
                    scene: Rc::clone(&scene),
                    page,
                }));
            }
            Act::Save => {
                let mut world = scene.world.borrow_mut();
                let played = Played {
                    from: world.pages[page].live,
                    page: u8::try_from(page).expect("two"),
                };
                world.saves.push(played);
                let save = u8::try_from(world.saves.len() - 1).expect("few");
                let p = &mut world.pages[page];
                (p.live, p.made) = (save, save);
                drop(world);
                let write = self.due(page, false);
                rest.extend(write.map(|w| store(w, Rc::clone(&self.keepers[page])) as _));
            }
            Act::Tick => {
                let write = self.due(page, false);
                rest.extend(write.map(|w| store(w, Rc::clone(&self.keepers[page])) as _));
            }
            Act::PutState | Act::GetState => {
                let keeper = Rc::clone(&self.keepers[page]);
                let place = keeper.take_place(SLOT.0.into());
                let step = self.steps + 1;
                let scene = Rc::clone(&scene);
                rest.push(if act == Act::PutState {
                    let state = {
                        let mut world = scene.world.borrow_mut();
                        world.saves.push(Played::default());
                        let state = u8::try_from(world.saves.len() - 1).expect("few");
                        world.unsaved.insert(state);
                        state
                    };
                    Box::pin(put_state(scene, keeper, place, state))
                } else {
                    scene.looks.borrow_mut().insert(step, None);
                    Box::pin(get_state(scene, page, keeper, place, step))
                });
            }
            Act::Leave | Act::Return => {
                let playing = scene.page(page, |p| p.playing);
                let write = if playing { self.due(page, true) } else { None };
                rest.extend(write.map(|w| store(w, Rc::clone(&self.keepers[page])) as _));
                scene.page(page, |p| {
                    p.slot.let_go();
                    p.playing = false;
                });
            }
        }
        if matches!(act, Act::Open | Act::Return) {
            scene.page(page, |p| {
                (p.open, p.playing, p.warned) = (true, true, false);
                p.slot.begin(HOME);
                p.load += 1;
            });
            let step = self.steps + rest.len() + 1;
            scene.loads.borrow_mut().insert(step, BTreeSet::new());
            rest.push(Box::pin(load(
                Rc::clone(&scene),
                page,
                Rc::clone(&self.keepers[page]),
                self.keepers[page].take_place(HOME.key()),
                step,
            )));
        }
        for rest in rest {
            self.steps += 1;
            self.tasks.push(Task {
                page,
                step: self.steps,
                in_line: false,
                rest,
            });
        }
    }

    /// Run until nothing is under way, where at most `steps` acts are begun in all.
    fn run(mut self, page: usize, act: Act, steps: usize, bounds: Bounds) -> Ended {
        self.begin(page, act);
        let mut last = self.steps;
        while !self.tasks.is_empty() {
            // First whoever went on last, then the others, then what can be begun.
            let mut ready: Vec<usize> = (0..self.tasks.len())
                .filter(|i| !self.tasks[*i].in_line)
                .collect();
            if let Some(i) = ready.iter().position(|i| self.tasks[*i].step == last) {
                ready.swap(0, i);
            }
            assert!(!ready.is_empty(), "every step waits for another one");
            let can = |page: usize, act: Act| {
                self.acts < steps
                    && page < bounds.pages
                    && bounds.lets(steps - self.acts, page, act)
                    && self.scene.world.borrow().can(page, act)
            };
            let acts: Vec<_> = (0..bounds.pages)
                .flat_map(|page| bounds.acts.iter().map(move |act| (page, *act)))
                .filter(|(page, act)| can(*page, *act))
                .collect();
            self.scene.step.set(0);
            let ways = ready.len() + acts.len();
            let answer = self.scene.ask(Ask::Turn, ways);
            let at = match answer.checked_sub(ready.len()) {
                None => ready[answer],
                Some(n) => {
                    let (page, act) = acts[n];
                    let step = self.steps + 1;
                    self.scene
                        .note(|| format!("step {step} = page {page} {act:?}"));
                    self.begin(page, act);
                    last = self.steps;
                    continue;
                }
            };
            if self.tasks[at].step != last && answer > 0 {
                let (now, step) = (self.tasks[at].step, last);
                self.scene
                    .note(|| format!("step {now} goes on before step {step}"));
            }
            last = self.tasks[at].step;
            self.scene.step.set(last);
            self.scene.waits.set(false);
            let mut nobody = Context::from_waker(Waker::noop());
            let ended = self.tasks[at].rest.as_mut().poll(&mut nobody).is_ready();
            if ended || self.scene.waits.get() {
                for task in &mut self.tasks {
                    task.in_line = false;
                }
            } else {
                self.tasks[at].in_line = true;
            }
            if ended {
                drop(self.tasks.remove(at));
            }
        }
        let acts = self.acts;
        for (page, keeper) in self.keepers.iter().enumerate() {
            let session = keeper.sessions.borrow().get(&HOME).copied();
            let said = keeper.apart_said.take();
            self.scene.page(page, |p| {
                (p.session, p.said) = (session, said);
            });
        }
        drop(self.keepers);
        let scene = Rc::into_inner(self.scene).expect("nothing is under way");
        let log = scene.log.into_inner();
        let mut world = scene.world.into_inner();
        let doubted = scene.doubted.get();
        let older = scene.older.into_inner().filter(|_| !doubted);
        let wrong = scene.wrong.into_inner().or(older);
        let result = wrong.map_or_else(|| world.check(), Err);
        Ended {
            result: result.map(|()| world),
            answers: scene.answers.into_inner(),
            steps: acts,
            log,
        }
    }
}

struct Ended {
    result: Result<World, String>,
    answers: Answers,
    steps: usize,
    log: Vec<String>,
}

/// A write on its way, and its result, which the page's next tick hands over.
async fn store(scene: Rc<Scene>, page: usize, keeper: Keep, place: InLine, write: WebBatteryWrite) {
    let ok = keeper.put_battery(place, &write).await;
    turn(&scene).await;
    let save = write.bytes()[0];
    let first = scene.page(page, |p| {
        let first = p.slot.written(write, ok);
        p.warned = if ok { false } else { p.warned || first };
        first
    });
    if first {
        scene.tell(page);
    }
    if ok {
        scene.world.borrow_mut().take(save);
    }
}

/// Load the game, as `App::spawn_web_battery_restore` and `WebBattery::restore` do.
async fn load(scene: Rc<Scene>, page: usize, keeper: Keep, place: InLine, step: usize) {
    let load = scene.page(page, |p| p.load);
    let told = scene.told[page].get();
    let held = scene.page(page, |p| p.slot.held().map(<[u8]>::to_vec));
    let found = keeper.get_battery(place, HOME, held.as_deref(), None).await;
    // The Datach's memory is read after it.
    turn(&scene).await;
    if scene.page(page, |p| p.load != load || !p.slot.is_pending()) {
        // The game was left, or is loaded again.
        let unseen = scene.loads.borrow_mut().remove(&step);
        scene.page(page, |p| p.unseen.extend(unseen.into_iter().flatten()));
        return;
    }
    match found {
        Err(why) => {
            // A store that was not read showed nothing. With `Held` it was: what is there is
            // known from here on, and may not be lost.
            let unseen = scene.loads.borrow_mut().remove(&step);
            let unseen = unseen.filter(|_| !matches!(why, StoreError::Held(_)));
            scene.page(page, |p| {
                p.unseen.extend(unseen.into_iter().flatten());
                p.slot.refuse(HOME, &RestoreError::Store(why));
                p.live = 0;
            });
            scene.tell(page); // "this session will not save"
        }
        Ok(found) => {
            let first = found.bytes.as_ref().map_or(0, |b| b[0]);
            scene.page(page, |p| {
                if found.apart {
                    p.slot.drop_held();
                }
                let newer = p.slot.arm(vec![first]);
                p.live = newer.as_ref().map_or(first, |newer| newer[0]);
                if newer.is_some() {
                    let unseen = scene.loads.borrow_mut().remove(&step);
                    p.unseen.extend(unseen.into_iter().flatten());
                }
            });
            keeper.begin_session(HOME, found.session);
            if found.apart {
                scene.tell(page); // "the store opens again"
            }
            // (2)
            let world = scene.world.borrow();
            let p = &world.pages[page];
            let meanwhile = p.unseen.iter().any(|s| world.follows(*s, world.newest));
            let heard = scene.told[page].get() > told
                || world
                    .told_of
                    .iter()
                    .any(|s| world.follows(*s, world.newest));
            if !world.follows(p.live, world.newest) && !meanwhile && !heard && !scene.is_shut() {
                scene.is_wrong(format!("(2) {} is loaded after {}", p.live, world.newest));
            }
        }
    }
}

async fn put_state(scene: Rc<Scene>, keeper: Keep, place: InLine, state: u8) {
    let done = keeper.put_state(place, SLOT.0, SLOT.1, &[state]).await;
    if done.is_ok() {
        scene.world.borrow_mut().unsaved.remove(&state);
    }
    turn(&scene).await;
    let mut world = scene.world.borrow_mut();
    let is_last = world.states.last() == Some(&state);
    match done {
        // What is said of a state is no word about one that came after it.
        Ok(None) if is_last => world.doubt = false,
        Ok(Some(_)) => world.doubt = true,
        Ok(None) | Err(_) => {}
    }
    scene.doubted.set(scene.doubted.get() || world.doubt);
}

/// (2) for a slot. The player chooses what replaces what, so there the order is that in
/// which the states came into a store.
async fn get_state(scene: Rc<Scene>, page: usize, keeper: Keep, place: InLine, step: usize) {
    let told = scene.told[page].get();
    let found = keeper.get_state(place, SLOT.0, SLOT.1).await;
    let Ok(found) = found else {
        return; // and the player reads why
    };
    let found = found.map_or(0, |b| b[0]);
    let last = scene
        .looks
        .borrow_mut()
        .remove(&step)
        .flatten()
        .unwrap_or(0);
    let world = scene.world.borrow();
    let place = |state: u8| world.states.iter().position(|s| *s == state);
    // One that came while it looked is right as well.
    let right = place(found) >= place(last)
        || world.doubt
        || scene.told[page].get() > told
        || scene.is_shut();
    if !right {
        let why = format!("(2) state {found} is loaded after {last}");
        scene.older.borrow_mut().get_or_insert(why);
    }
}

// --- all of them ---------------------------------------------------------------------------------

/// How far a search goes, in a whole sequence.
#[derive(Clone, Copy)]
struct Bounds {
    /// Acts that are begun.
    steps: usize,
    /// How many answers are other than "it works".
    faults: u8,
    /// How often something else goes on where a step waits, or begins there.
    turns: u8,
    pages: usize,
    acts: &'static [Act],
    /// The acts in the order in which they are begun, if only these are to be tried.
    only: &'static [(usize, Act)],
}

impl Bounds {
    /// Whether `page` may begin `act` with `left` acts to go.
    fn lets(&self, left: usize, page: usize, act: Act) -> bool {
        self.only.is_empty() || self.only[self.only.len() - left] == (page, act)
    }
}

/// A sequence, from its last episode back.
struct Trail {
    page: usize,
    act: Act,
    given: Vec<u8>,
    /// The acts that were left before it.
    steps: usize,
    before: Option<Arc<Self>>,
}

/// Where a search is.
struct At {
    world: World,
    /// What is left of each.
    faults: u8,
    turns: u8,
    steps: usize,
    trail: Option<Arc<Trail>>,
}

/// The sequence in words: it is run again from the start. Returns where it ends.
fn tell(trail: Option<&Trail>, bounds: Bounds, out: &mut String) -> World {
    let Some(trail) = trail else {
        return World::new();
    };
    let before = tell(trail.before.as_deref(), bounds, out);
    let answers = Answers {
        given: trail.given.clone(),
        asked: Vec::new(),
        faults: bounds.faults,
        turns: bounds.turns,
    };
    let ended = Episode::new(before, answers).run(trail.page, trail.act, trail.steps, bounds);
    say(trail.page, trail.act, &ended.log, out);
    ended.result.map(World::small).expect("it went well")
}

fn say(page: usize, act: Act, log: &[String], out: &mut String) {
    writeln!(out, "  page {page} {act:?}: {}", log.join("; ")).expect("a String");
}

/// Everything that can come next, and the sequences after which something does not hold.
fn onward(at: &At, bounds: Bounds, next: &mut Vec<At>, wrong: &mut Vec<(usize, String)>) {
    for page in 0..bounds.pages {
        let acts = bounds.acts.iter().copied();
        let may = |act: &Act| at.world.can(page, *act) && bounds.lets(at.steps, page, *act);
        for act in acts.filter(may) {
            let mut given = Some(Vec::new());
            while let Some(answers) = given {
                let answers = Answers {
                    given: answers,
                    asked: Vec::new(),
                    faults: at.faults,
                    turns: at.turns,
                };
                let episode = Episode::new(at.world.clone(), answers);
                let ended = episode.run(page, act, at.steps, bounds);
                let asked = &ended.answers.asked;
                match ended.result {
                    Ok(world) => next.push(At {
                        world: world.small(),
                        faults: ended.answers.faults,
                        turns: ended.answers.turns,
                        steps: at.steps - ended.steps,
                        trail: Some(Arc::new(Trail {
                            page,
                            act,
                            given: asked.iter().map(|(.., a)| *a).collect(),
                            steps: at.steps,
                            before: at.trail.clone(),
                        })),
                    }),
                    Err(why) => {
                        let mut said = format!("{why}, after\n");
                        tell(at.trail.as_deref(), bounds, &mut said);
                        say(page, act, &ended.log, &mut said);
                        wrong.push((bounds.steps - at.steps + ended.steps, said));
                    }
                }
                given = ended.answers.next();
            }
        }
    }
}

/// Go through all of it. Returns how many states there are, or a few of the sequences that end
/// badly, the shortest first.
fn search(bounds: Bounds) -> Result<usize, Vec<String>> {
    // By what is left: more of everything is never worse.
    let mut known: HashMap<World, Vec<(u8, u8, usize)>> = HashMap::new();
    let mut level = vec![At {
        world: World::new(),
        faults: bounds.faults,
        turns: bounds.turns,
        steps: bounds.steps,
        trail: None,
    }];
    while !level.is_empty() {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        // Small parts, so that one which is slow keeps nobody waiting, and a fault ends it soon.
        let size = (level.len() / (threads * 8)).clamp(1, 2000);
        let (parts, ended) = (Mutex::new(level.chunks(size)), AtomicBool::new(false));
        let work = || {
            let (mut next, mut wrong) = (Vec::new(), Vec::new());
            while !ended.load(Relaxed) {
                let Some(part) = parts.lock().expect("no panic").next() else {
                    break;
                };
                for at in part {
                    onward(at, bounds, &mut next, &mut wrong);
                }
                if !wrong.is_empty() {
                    ended.store(true, Relaxed);
                }
            }
            (next, wrong)
        };
        let found: Vec<_> = std::thread::scope(|scope| {
            // All of them are begun before the first is waited for.
            #[allow(clippy::needless_collect)]
            let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
            let done = workers.into_iter().map(|w| w.join().expect("a worker"));
            done.collect()
        });
        level.clear();
        let mut all_wrong = Vec::new();
        for (next, wrong) in found {
            all_wrong.extend(wrong);
            for at in next {
                let left = (at.faults, at.turns, at.steps);
                let seen = known.entry(at.world.clone()).or_default();
                let covers = |a: &(u8, u8, usize), b: &(u8, u8, usize)| {
                    let steps = if bounds.only.is_empty() {
                        a.2 >= b.2
                    } else {
                        a.2 == b.2 // what comes next is another act
                    };
                    a.0 >= b.0 && a.1 >= b.1 && steps
                };
                if seen.iter().any(|s| covers(s, &left)) {
                    continue;
                }
                seen.retain(|s| !covers(&left, s));
                seen.push(left);
                if at.steps > 0 {
                    level.push(at);
                }
            }
        }
        if !all_wrong.is_empty() {
            all_wrong.sort();
            all_wrong.truncate(6);
            return Err(all_wrong.into_iter().map(|(_, said)| said).collect());
        }
    }
    Ok(known.len())
}

fn holds(bounds: Bounds) {
    let began = std::time::Instant::now();
    match search(bounds) {
        Ok(states) => {
            println!("{states} states, {:?}", began.elapsed());
        }
        Err(wrong) => panic!("{}", wrong.join("\n")),
    }
}

const fn bounds(steps: usize, faults: u8, turns: u8, pages: usize, acts: &'static [Act]) -> Bounds {
    Bounds {
        steps,
        faults,
        turns,
        pages,
        acts,
        only: &[],
    }
}

#[test]
fn one_page_loses_no_save() {
    holds(bounds(7, 3, 1, 1, SAVES));
    holds(bounds(5, 1, 2, 1, SAVES));
}

#[test]
fn two_pages_lose_no_save() {
    holds(bounds(6, 1, 1, 2, SAVES));
    holds(bounds(4, 2, 1, 2, SAVES));
    holds(bounds(4, 1, 2, 2, SAVES));
}

#[test]
fn a_slot_gives_the_last_state_or_says_why_not() {
    holds(bounds(5, 3, 1, 1, STATES));
    holds(bounds(4, 2, 1, 2, STATES));
    holds(bounds(3, 2, 2, 2, STATES));
}

/// A sequence that a search too long for every run has found.
fn holds_in(only: &'static [(usize, Act)], faults: u8) {
    let all = bounds(only.len(), faults, 1, 2, &[]);
    for acts in [SAVES, STATES] {
        if acts.contains(&only[0].1) {
            holds(Bounds { acts, only, ..all });
        }
    }
}

/// The save is not stored. While the game is loaded again, the other page saves, and the
/// browser takes no copy of the first one. The next try replaced the other page's.
#[test]
fn a_save_that_is_to_be_kept_apart_stays_apart() {
    use Act::{Leave, Open, Return, Save, Tick};
    const ONLY: &[(usize, Act)] = &[
        (0, Open),
        (1, Open),
        (0, Save),
        (0, Return),
        (1, Save),
        (0, Leave),
        (0, Tick),
    ];
    holds_in(ONLY, 2);
}

/// Two reads fail, and then the other page moves the state from one store to the other
/// between two more. The slot was said to be empty.
#[test]
fn a_state_that_is_moved_while_it_is_looked_for_is_found() {
    holds_in(
        &[(0, Act::PutState), (0, Act::GetState), (1, Act::GetState)],
        3,
    );
}

/// Further than every run can go, by hand: `WEB_KEEP_BOUNDS="5,2,2,1;6,1,1,2"`, each the
/// steps, faults, turns and pages. With `s` in front it is about save states.
#[test]
#[ignore = "takes its bounds from the environment"]
fn further() {
    let bounds = std::env::var("WEB_KEEP_BOUNDS").expect("WEB_KEEP_BOUNDS");
    for bounds in bounds.split(';') {
        let (acts, bounds) = bounds
            .strip_prefix('s')
            .map_or((SAVES, bounds), |rest| (STATES, rest));
        let numbers: Vec<usize> = bounds
            .split(',')
            .map(|n| n.trim().parse().expect("a number"))
            .collect();
        let [steps, faults, turns, pages] = numbers[..] else {
            panic!("four numbers: {bounds}");
        };
        println!("{bounds}");
        let few = |n| u8::try_from(n).expect("few");
        holds(self::bounds(steps, few(faults), few(turns), pages, acts));
    }
}
