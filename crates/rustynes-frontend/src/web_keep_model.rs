// SPDX-License-Identifier: GPL-3.0-or-later
//! Every sequence of what can happen to a player's save in a browser, up to a depth (v3.8.4).
//!
//! A small browser: two stores, of which each step can fail, and one or two pages with the same
//! game. The pages run the program's own code ([`Keeper`] and the page's `Slot`); only the
//! stores are a model. From each state everything that can happen next is tried, with every
//! way in which the stores can answer the calls that are really made, and with the other page
//! acting before any of them. States that differ only in names count once, so that the
//! sequences are not written out but none is left out either.
//!
//! A save is a number. Each has the one it was played from, so it is known what follows from
//! what, and a larger number is a later save.
//!
//! What has to hold after every step is in [`World::check`]:
//!
//! 1. **No save that a store took is lost.** It is there, or one that was played from it, or a
//!    copy beside the record. The one exception is two pages that play the same game at once:
//!    there the last save counts, as with two windows of any program.
//! 2. **What is loaded is never older than what this page last knew to be stored**, unless the
//!    player is told.
//! 3. **The player is told** when something is kept apart, when a save could not be stored, and
//!    when it could not be read.

// The model runs on one thread, and its stores answer at once.
#![allow(
    clippy::future_not_send,
    clippy::unused_async,
    clippy::unused_async_trait_impl
)]

use core::cell::{Cell, RefCell};
use core::task::{Context, Poll, Waker};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Arc;

use super::{Mark, Note, Session, StoreError, decode_local, encode_local};
use crate::web_battery::{Home, RestoreError, Slot, WebBatteryWrite};
use crate::web_keep::{Keeper, NoDb, Over, Stores};

/// The game.
const HOME: Home = Home::Game([1; 32]);

/// Run a future of the model, which never has to wait.
fn now<T>(future: impl Future<Output = T>) -> T {
    let mut future = core::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("a store of the model waits for nothing"),
    }
}

/// What can go wrong, each for the whole of one step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Part {
    /// `IndexedDB` does not open.
    Open,
    /// A record, a copy beside it, or the note cannot be read.
    Read(Kind),
    /// It cannot be written; or it is, and the browser says that it was not.
    Write(Kind),
    /// `localStorage` does not say what it holds; or the page may not use it at all.
    LocalRead,
    /// It does not take the save, or the copy beside it.
    LocalWrite(Kind),
    /// It does not remove it.
    LocalRemove,
    /// The other page acts before the call of this number.
    Other(u8),
}

/// Which record a key is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Save,
    Apart,
    Note,
}

fn kind(key: &str) -> Kind {
    if key.contains(":apart") {
        Kind::Apart
    } else if key.ends_with(":local-over") {
        Kind::Note
    } else {
        Kind::Save
    }
}

/// What the stores answer in one step: each part is asked for when it first matters, and keeps
/// its answer. The answers before the last one are given, so that all can be gone through.
#[derive(Default)]
struct Answers {
    given: Vec<u8>,
    asked: Vec<(Part, u8, u8)>,
    /// How many more may be other than "it works".
    faults: u8,
}

impl Answers {
    fn of(&mut self, part: Part, ways: u8) -> u8 {
        if let Some((.., answer)) = self.asked.iter().find(|(p, ..)| *p == part) {
            return *answer;
        }
        let answer = self.given.get(self.asked.len()).copied().unwrap_or(0);
        let ways = if self.faults == 0 { 1 } else { ways };
        self.faults -= u8::from(answer > 0);
        self.asked.push((part, ways, answer));
        answer
    }

    /// The answers to give next, after these.
    fn next(self) -> Option<Vec<u8>> {
        let mut answers: Vec<_> = self.asked.iter().map(|(.., a)| *a).collect();
        while let Some(last) = answers.pop() {
            if last + 1 < self.asked[answers.len()].1 {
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

/// The browser during one step of one page.
struct Browser {
    disk: Rc<RefCell<Disk>>,
    answers: Rc<RefCell<Answers>>,
    told: Rc<Cell<u32>>,
    /// What the other page does, and how many calls there have been.
    other: RefCell<Option<Box<dyn FnOnce()>>>,
    calls: Cell<u8>,
}

impl Browser {
    fn ask(&self, part: Part, ways: u8) -> u8 {
        self.answers.borrow_mut().of(part, ways)
    }

    /// Before each call for which the page waits.
    fn wait(&self) {
        let n = self.calls.replace(self.calls.get() + 1);
        if self.other.borrow().is_some() && self.ask(Part::Other(n), 2) == 1 {
            let act = self.other.take().expect("there");
            act();
        }
    }
}

impl Stores for Browser {
    type Db = ();

    async fn open(&self) -> Result<(), NoDb> {
        self.wait();
        match self.ask(Part::Open, 2) {
            0 => Ok(()),
            _ => Err(NoDb::NotOpened),
        }
    }

    async fn read(&self, (): &(), key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        self.wait();
        if self.ask(Part::Read(kind(key)), 2) > 0 {
            return Err("no".into());
        }
        Ok(self.disk.borrow().indexed.get(key).cloned())
    }

    async fn write(&self, (): &(), key: &str, bytes: &[u8], over: Over) -> Result<(), String> {
        self.wait();
        let answer = self.ask(Part::Write(kind(key)), 3);
        if answer == 1 {
            return Err("no".into());
        }
        let mut disk = self.disk.borrow_mut();
        let held = disk.indexed.get(key);
        let may = match over {
            Over::Anything => true,
            Over::Nothing => held.is_none(),
            Over::SameLength => held.is_none_or(|h| h.len() == bytes.len()),
        };
        if !may {
            return Err("something is there".into());
        }
        disk.indexed.insert(key.into(), bytes.into());
        if answer == 2 {
            return Err("it says no, and has done it".into());
        }
        Ok(())
    }

    fn has_local(&self) -> bool {
        self.ask(Part::LocalRead, 3) != 2
    }

    fn local_text(&self, key: &str) -> Result<Option<String>, StoreError> {
        match self.ask(Part::LocalRead, 3) {
            0 => Ok(self.disk.borrow().local.get(key).cloned()),
            1 => Err("no".into()),
            _ => Err(StoreError::Shut),
        }
    }

    fn local_put(&self, key: &str, text: &str) -> Result<(), String> {
        let shut = self.ask(Part::LocalRead, 3) == 2;
        if shut || self.ask(Part::LocalWrite(kind(key)), 2) > 0 {
            return Err("no".into());
        }
        self.disk.borrow_mut().local.insert(key.into(), text.into());
        Ok(())
    }

    fn local_remove(&self, key: &str) -> bool {
        let shut = self.ask(Part::LocalRead, 3) == 2;
        if shut || self.ask(Part::LocalRemove, 2) > 0 {
            return false;
        }
        self.disk.borrow_mut().local.remove(key);
        true
    }

    fn encode(&self, bytes: &[u8]) -> Option<String> {
        Some(
            bytes
                .iter()
                .fold(String::new(), |text, b| text + &format!("{b:02x}")),
        )
    }

    fn decode(&self, text: &str) -> Option<Vec<u8>> {
        let digits = text.as_bytes().chunks(2);
        let byte = |d: &[u8]| u8::from_str_radix(core::str::from_utf8(d).ok()?, 16).ok();
        digits.map(byte).collect()
    }

    fn number(&self) -> u64 {
        let disk = self.disk.borrow();
        let marks = disk.local.values().filter_map(|t| decode_local(t).1);
        let named = disk.indexed.iter().filter(|(k, _)| kind(k) == Kind::Note);
        let named = named.filter_map(|(_, n)| Note::from_bytes(n)?.of);
        1 + marks.map(|m| m.own).chain(named).max().unwrap_or(0)
    }

    fn log(&self, _what: &str) {}

    fn tell(&self, _what: String) {
        self.told.set(self.told.get() + 1);
    }
}

/// One page with the game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Page {
    /// The page is there.
    open: bool,
    /// The game is the one that runs.
    playing: bool,
    session: Option<Session>,
    slot: Slot,
    /// The save RAM.
    live: u8,
    /// The last save that a store took from it, also before the page was opened again.
    last: u8,
    /// What the other page has stored since this one read what its game goes on from.
    unseen: BTreeSet<u8>,
    /// [`Keeper::apart_said`].
    said: BTreeSet<(u64, bool)>,
    /// A save was not stored, and the player knows.
    warned: bool,
}

/// What a page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Act {
    /// It is opened, or opened again: what was in its memory is gone.
    Open,
    /// The player saves in the game.
    Save,
    /// The save that was not stored is written again.
    Again,
    /// Another game is loaded.
    Leave,
    /// This one is loaded again.
    Return,
}

const ACTS: [Act; 5] = [Act::Save, Act::Open, Act::Leave, Act::Return, Act::Again];

/// A save: what it was played from, and by whom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Played {
    from: u8,
    page: u8,
}

/// The whole, between two steps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct World {
    disk: Disk,
    pages: [Page; 2],
    /// By number; the one of 0 is none.
    saves: Vec<Played>,
    /// The saves that a store has taken, without those from which another of them was played.
    taken: BTreeSet<u8>,
    /// The saves that a store took in this step.
    written: Vec<u8>,
    /// The copies that the player was told about.
    told_of: BTreeSet<u8>,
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

    /// The saves that are in the stores: in the two records, and beside them.
    fn stored(&self) -> (BTreeSet<u8>, BTreeSet<u8>) {
        let (mut first, mut apart) = (BTreeSet::new(), BTreeSet::new());
        let indexed = self.disk.indexed.iter().map(|(k, v)| (kind(k), v[0]));
        let local = self.disk.local.iter().map(|(k, text)| {
            let digits = decode_local(text).0;
            (kind(k), u8::from_str_radix(digits, 16).expect("a number"))
        });
        for (kind, save) in indexed.chain(local) {
            match kind {
                Kind::Save => first.insert(save),
                Kind::Apart => apart.insert(save),
                Kind::Note => false,
            };
        }
        (first, apart)
    }

    /// The player was told something: of what is there now.
    fn hear(&mut self, told: u32) {
        if told > 0 {
            let (first, apart) = self.stored();
            self.told_of.extend(first.union(&apart));
        }
    }

    /// What has to hold after `page` did `act`, where `held` is what it had in memory only and
    /// `told` how often the player was told something.
    fn check(
        &mut self,
        page: usize,
        act: Act,
        held: Option<u8>,
        told: u32,
        shut: bool,
    ) -> Result<(), String> {
        self.hear(told);
        let (first, apart) = self.stored();
        let all: BTreeSet<u8> = first.union(&apart).copied().collect();
        self.told_of.retain(|save| all.contains(save));
        // Once it is nowhere else: a browser can make the copy and say that it has not.
        let mut elsewhere = first;
        elsewhere.extend(self.pages.iter().flat_map(|p| p.slot.names()));
        let silent = |save: &&u8| !self.told_of.contains(save) && !elsewhere.contains(save);
        if let Some(save) = apart.iter().find(silent) {
            return Err(format!("(3) nobody was told that {save} is kept apart"));
        }
        // (1)
        let there = |save: u8| all.iter().any(|now| self.follows(*now, save));
        let mut lost = Vec::new();
        for &save in &self.taken {
            if there(save) {
                continue;
            }
            let by = self.saves[usize::from(save)].page;
            let over = self.written.iter().any(|now| {
                let writer = self.saves[usize::from(*now)].page;
                let unseen = &self.pages[usize::from(writer)].unseen;
                writer != by && unseen.iter().any(|s| self.follows(*s, save))
            });
            if !over {
                return Err(format!("(1) {save} was stored and is gone"));
            }
            lost.push(save);
        }
        let p = &self.pages[page];
        let in_memory = p.slot.saves();
        if let Some(save) = held.filter(|_| p.open && act != Act::Open)
            && !there(save)
            && !self.written.contains(&save)
            && !in_memory.iter().any(|now| self.follows(*now, save))
            && !(p.playing && self.follows(p.live, save))
        {
            return Err(format!("(1) {save} was in memory and is gone"));
        }
        // (2)
        if matches!(act, Act::Open | Act::Return)
            && told == 0
            && !shut
            && !self.told_of.iter().any(|told| self.follows(*told, p.last))
            && p.live <= p.last
            && !self.follows(p.live, p.last)
        {
            return Err(format!("(2) {} is loaded after {}", p.live, p.last));
        }
        // (3)
        if matches!(act, Act::Save | Act::Again) && p.playing && p.slot.is_owed() && !p.warned {
            return Err(format!("(3) nobody was told that {} is not stored", p.live));
        }
        for save in lost {
            self.taken.remove(&save);
            // The other page has saved after it, and that one counts now.
            for i in 0..self.pages.len() {
                if self.follows(save, self.pages[i].last) {
                    self.pages[i].last = 0;
                }
            }
        }
        self.written.clear();
        Ok(())
    }

    /// A store has taken `save`.
    fn take(&mut self, page: usize, save: u8) {
        self.pages[page].last = save;
        self.written.push(save);
        let other = &mut self.pages[1 - page];
        if other.open {
            other.unseen.insert(save);
        }
        let older: Vec<_> = self.taken.iter().copied().collect();
        if older.iter().any(|t| self.follows(*t, save)) {
            return;
        }
        for t in older {
            if self.follows(save, t) {
                self.taken.remove(&t);
            }
        }
        self.taken.insert(save);
    }

    /// One act of `page`, with what the stores answer. `other`: the other page saves during it.
    fn act(
        &self,
        page: usize,
        act: Act,
        answers: Answers,
        other: bool,
    ) -> (Result<Self, String>, Answers) {
        let world = Rc::new(RefCell::new(self.clone()));
        let answers = Rc::new(RefCell::new(answers));
        let run = Run {
            world: Rc::clone(&world),
            answers: Rc::clone(&answers),
            page,
            within: false,
        };
        let result = run.act(act, other);
        drop(run);
        let world = Rc::try_unwrap(world).expect("nobody has it").into_inner();
        let answers = Rc::try_unwrap(answers).ok().expect("nor these");
        (result.map(|()| world), answers.into_inner())
    }

    /// Whether `page` can do `act` now.
    fn can(&self, page: usize, act: Act) -> bool {
        let p = &self.pages[page];
        match act {
            Act::Open => true,
            Act::Save => p.playing && p.session.is_some(),
            Act::Again if p.playing => p.slot.is_owed(),
            Act::Again => p.open && !p.slot.saves().is_empty(),
            Act::Leave => p.playing,
            Act::Return => p.open && !p.playing,
        }
    }

    /// The same world with the smallest numbers, so that two which differ only in them are one.
    fn small(mut self) -> Self {
        let (first, apart) = self.stored();
        let mut used: BTreeSet<u8> = first.union(&apart).copied().collect();
        used.extend(&self.taken);
        for p in &mut self.pages {
            used.extend(p.slot.names());
            used.extend([p.live, p.last]);
            p.unseen.retain(|save| self.taken.contains(save));
        }
        used.insert(0);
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
        let named = |print: u64| {
            let known = used.iter().find(|s| super::print_of(Some(&[**s])) == print);
            known.map_or_else(
                || {
                    if print == super::print_of(None) {
                        print
                    } else {
                        u64::MAX
                    }
                },
                |s| super::print_of(Some(&[name(*s)])),
            )
        };
        for text in self.disk.local.values_mut() {
            let (digits, mark) = decode_local(text);
            let save = name(u8::from_str_radix(digits, 16).expect("a number"));
            let mark = mark.map(|m| Mark {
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
            p.slot.rename(name);
            (p.live, p.last) = (name(p.live), name(p.last));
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
        self.saves = saves;
        self
    }
}

/// One act of one page.
struct Run {
    world: Rc<RefCell<World>>,
    answers: Rc<RefCell<Answers>>,
    page: usize,
    /// The other page is in the middle of a step, after which everything is checked.
    within: bool,
}

impl Run {
    fn page<T>(&self, f: impl FnOnce(&mut Page) -> T) -> T {
        f(&mut self.world.borrow_mut().pages[self.page])
    }

    /// The program's code in this page, for one step.
    fn keeper(&self, other: bool) -> (Keeper<Browser>, Rc<RefCell<Disk>>, Rc<Cell<u32>>) {
        let disk = Rc::new(RefCell::new(std::mem::take(
            &mut self.world.borrow_mut().disk,
        )));
        let told = Rc::new(Cell::new(0));
        let act: Option<Box<dyn FnOnce()>> = other.then(|| {
            let (world, disk) = (Rc::clone(&self.world), Rc::clone(&disk));
            let run = Self {
                world: Rc::clone(&world),
                // It has the stores to itself, and they work.
                answers: Rc::default(),
                page: 1 - self.page,
                within: true,
            };
            Box::new(move || {
                world.borrow_mut().disk = disk.take();
                run.act(Act::Save, false).expect("it is not checked");
                *disk.borrow_mut() = std::mem::take(&mut world.borrow_mut().disk);
            }) as Box<dyn FnOnce()>
        });
        let browser = Browser {
            disk: Rc::clone(&disk),
            answers: Rc::clone(&self.answers),
            told: Rc::clone(&told),
            other: RefCell::new(act),
            calls: Cell::new(0),
        };
        let keeper = Keeper::new(browser);
        keeper.apart_said.replace(self.page(|p| p.said.clone()));
        if let Some(session) = self.page(|p| p.session) {
            keeper.sessions.borrow_mut().insert(HOME, session);
        }
        (keeper, disk, told)
    }

    /// The step is over.
    fn done(&self, keeper: &Keeper<Browser>, disk: &RefCell<Disk>) {
        let session = keeper.sessions.borrow().get(&HOME).copied();
        let said = keeper.apart_said.take();
        self.page(|p| (p.session, p.said) = (session, said));
        self.world.borrow_mut().disk = disk.take();
    }

    fn act(&self, act: Act, other: bool) -> Result<(), String> {
        let held = self.page(|p| {
            let memory = p.slot.saves();
            let owed = p.playing && p.slot.is_owed();
            memory.last().copied().or_else(|| owed.then_some(p.live))
        });
        let told = match act {
            Act::Open => {
                self.page(|p| {
                    *p = Page {
                        last: p.last,
                        ..Page::default()
                    };
                });
                self.load(other)
            }
            Act::Return => self.load(other),
            Act::Save => {
                let mut world = self.world.borrow_mut();
                let p = &world.pages[self.page];
                let played = Played {
                    from: p.live,
                    page: u8::try_from(self.page).expect("two"),
                };
                world.saves.push(played);
                let save = u8::try_from(world.saves.len() - 1).expect("few");
                world.pages[self.page].live = save;
                drop(world);
                self.write(other)
            }
            Act::Again => self.write(other),
            // The game goes at once, and hears later what became of its last write.
            Act::Leave => {
                let write = self.due();
                self.page(|p| {
                    p.slot.let_go();
                    p.playing = false;
                });
                write.map_or(0, |write| self.store(write, other))
            }
        };
        if self.within {
            self.world.borrow_mut().hear(told);
            return Ok(());
        }
        let shut = self
            .answers
            .borrow()
            .asked
            .contains(&(Part::LocalRead, 3, 2));
        self.world
            .borrow_mut()
            .check(self.page, act, held, told, shut)
    }

    /// What is to be written, as the page asks on its tick and when its game goes.
    fn due(&self) -> Option<WebBatteryWrite> {
        self.page(|p| {
            if !p.playing {
                return p.slot.retry(true);
            }
            let live = [p.live];
            p.slot
                .due(&live, true, |policy| policy.due(&live, None, true))
        })
    }

    fn write(&self, other: bool) -> u32 {
        self.due().map_or(0, |write| self.store(write, other))
    }

    fn store(&self, write: WebBatteryWrite, other: bool) -> u32 {
        let (keeper, disk, told) = self.keeper(other);
        let ok = now(keeper.put_battery(&write));
        self.done(&keeper, &disk);
        let save = write.bytes()[0];
        if self
            .answers
            .borrow()
            .asked
            .contains(&(Part::Write(Kind::Save), 3, 2))
        {
            self.world.borrow_mut().written.push(save);
        }
        let first = self.page(|p| {
            let first = p.slot.written(write, ok);
            p.warned = !ok && (p.warned || first);
            first
        });
        if ok {
            self.world.borrow_mut().take(self.page, save);
        }
        told.get() + u32::from(first)
    }

    /// Load the game, as `App::spawn_web_battery_restore` does.
    fn load(&self, other: bool) -> u32 {
        let unseen = self.page(|p| std::mem::take(&mut p.unseen));
        let held = self.page(|p| {
            (p.open, p.playing, p.warned) = (true, true, false);
            p.slot.begin(HOME);
            p.slot.held().map(<[u8]>::to_vec)
        });
        let (keeper, disk, told) = self.keeper(other);
        let found = now(keeper.get_battery(HOME, held.as_deref(), None));
        match found {
            Err(why) => {
                told.set(told.get() + 1); // "this session will not save"
                self.page(|p| p.slot.refuse(HOME, &RestoreError::Store(why)));
                self.done(&keeper, &disk);
                self.page(|p| p.live = 0);
            }
            Ok(found) => {
                let first = found.bytes.as_ref().map_or(0, |b| b[0]);
                let newer = self.page(|p| {
                    if found.apart {
                        p.slot.drop_held();
                    }
                    p.slot.arm(vec![first])
                });
                keeper.begin_session(HOME, found.session);
                told.set(told.get() + u32::from(found.apart)); // "the store opens again"
                self.done(&keeper, &disk);
                self.page(|p| {
                    p.live = newer.as_ref().map_or(first, |newer| newer[0]);
                    if newer.is_some() {
                        p.unseen.extend(unseen);
                    }
                });
            }
        }
        told.get()
    }
}

/// How far a search goes.
#[derive(Clone, Copy)]
struct Bounds {
    steps: u8,
    /// How many answers in a sequence are other than "it works".
    faults: u8,
    pages: usize,
}

/// A sequence, from its last step back.
struct Trail {
    page: usize,
    act: Act,
    answers: Vec<(Part, u8)>,
    before: Option<Arc<Self>>,
}

impl Trail {
    fn tell(&self, out: &mut String) {
        if let Some(before) = &self.before {
            before.tell(out);
        }
        let wrong: Vec<_> = self.answers.iter().filter(|(_, a)| *a > 0).collect();
        writeln!(out, "  page {} {:?} {wrong:?}", self.page, self.act).expect("a String");
    }
}

/// Where a search is.
struct At {
    world: World,
    faults: u8,
    trail: Option<Arc<Trail>>,
}

/// Everything that can come next, and the sequences after which something does not hold.
fn onward(at: &At, bounds: Bounds, next: &mut Vec<At>, wrong: &mut Vec<String>) {
    for page in 0..bounds.pages {
        for act in ACTS.into_iter().filter(|act| at.world.can(page, *act)) {
            let other = bounds.pages == 2 && at.world.can(1 - page, Act::Save);
            let mut given = Some(Vec::new());
            while let Some(answers) = given {
                let answers = Answers {
                    given: answers,
                    asked: Vec::new(),
                    faults: bounds.faults - at.faults,
                };
                let (result, answers) = at.world.act(page, act, answers, other);
                let trail = Arc::new(Trail {
                    page,
                    act,
                    answers: answers.asked.iter().map(|(p, _, a)| (*p, *a)).collect(),
                    before: at.trail.clone(),
                });
                match result {
                    Ok(world) => next.push(At {
                        world: world.small(),
                        faults: bounds.faults - answers.faults,
                        trail: Some(trail),
                    }),
                    Err(why) => {
                        let mut said = format!("{why}, after\n");
                        trail.tell(&mut said);
                        wrong.push(said);
                    }
                }
                given = answers.next();
            }
        }
    }
}

/// Go through all of it, the shortest first. Returns how many states there are, or the first
/// few of the shortest sequences that end badly.
fn search(bounds: Bounds) -> Result<usize, Vec<String>> {
    let mut known: HashMap<World, u8> = HashMap::new();
    let mut level = vec![At {
        world: World::new(),
        faults: 0,
        trail: None,
    }];
    for _ in 0..bounds.steps {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        let size = level.len().div_ceil(threads).max(1);
        let found: Vec<_> = std::thread::scope(|scope| {
            let parts = level.chunks(size).map(|part| {
                scope.spawn(move || {
                    let (mut next, mut wrong) = (Vec::new(), Vec::new());
                    for at in part {
                        onward(at, bounds, &mut next, &mut wrong);
                    }
                    (next, wrong)
                })
            });
            // All of them are begun before the first is waited for.
            #[allow(clippy::needless_collect)]
            let parts: Vec<_> = parts.collect();
            parts
                .into_iter()
                .map(|p| p.join().expect("a part"))
                .collect()
        });
        level.clear();
        let mut all_wrong = Vec::new();
        for (next, wrong) in found {
            all_wrong.extend(wrong);
            for at in next {
                // The same state again is of use only if more may still go wrong from it.
                if known
                    .get(&at.world)
                    .is_none_or(|faults| at.faults < *faults)
                {
                    known.insert(at.world.clone(), at.faults);
                    level.push(at);
                }
            }
        }
        if !all_wrong.is_empty() {
            all_wrong.sort_by_key(String::len);
            all_wrong.truncate(6);
            return Err(all_wrong);
        }
    }
    Ok(known.len())
}

/// A page, what it does, and what the stores answer other than "it works".
type Step<'a> = (usize, Act, &'a [(Part, u8)]);

/// The sequence `steps`, where each answer that is not named is "it works".
fn sequence(steps: &[Step<'_>]) -> Result<World, String> {
    let mut world = World::new();
    for (i, (page, act, wrong)) in steps.iter().enumerate() {
        let mut given = Vec::new();
        world = loop {
            let answers = Answers {
                given: given.clone(),
                asked: Vec::new(),
                faults: 9,
            };
            let (result, answers) = world.act(*page, *act, answers, false);
            let asked = answers.asked.iter().map(|(part, ..)| {
                let named = wrong.iter().find(|(p, _)| p == part);
                named.map_or(0, |(_, a)| *a)
            });
            let want: Vec<_> = asked.collect();
            if want == answers.asked.iter().map(|(.., a)| *a).collect::<Vec<_>>() {
                break result.map_err(|why| format!("step {}: {why}", i + 1))?;
            }
            given = want;
        };
    }
    Ok(world)
}

fn holds(bounds: Bounds) {
    let began = std::time::Instant::now();
    match search(bounds) {
        Ok(states) => {
            println!("{states} states, {:?}", began.elapsed());
            assert!(states > 1000, "{states}");
        }
        Err(wrong) => panic!("{}", wrong.join("\n")),
    }
}

#[test]
fn one_page_loses_no_save() {
    holds(Bounds {
        steps: 10,
        faults: 5,
        pages: 1,
    });
}

#[test]
fn two_pages_lose_no_save() {
    // Another act in the middle of one counts as an answer that is other than "it works".
    for (steps, faults) in [(6, 3), (5, 4)] {
        holds(Bounds {
            steps,
            faults,
            pages: 2,
        });
    }
}

/// The fifth review of #868: what is held in memory follows from a copy that was over long
/// before, and the page could not see that.
#[test]
fn a_save_from_a_copy_that_was_over_is_no_newer_one() {
    const NO_INDEXED: (Part, u8) = (Part::Open, 1);
    let end = sequence(&[
        (0, Act::Open, &[]),
        (0, Act::Save, &[NO_INDEXED]),
        (0, Act::Open, &[]),
        (0, Act::Save, &[(Part::LocalRemove, 1)]),
        (0, Act::Open, &[NO_INDEXED]),
        (
            0,
            Act::Save,
            &[NO_INDEXED, (Part::LocalWrite(Kind::Save), 1)],
        ),
        (
            0,
            Act::Leave,
            &[NO_INDEXED, (Part::LocalWrite(Kind::Save), 1)],
        ),
        (0, Act::Return, &[]),
        (0, Act::Save, &[]),
    ]);
    let end = end.unwrap_or_else(|why| panic!("{why}"));
    assert!(end.stored().1.contains(&3), "{end:?}");
}

// --- save states ---------------------------------------------------------------------------------

/// What a slot of save states does: the player chooses what replaces what, so the last state
/// that was stored is the one that a load gives, or the player is told.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct States {
    disk: Disk,
    /// The newest state, and the last of which the player was told that it is stored.
    newest: u8,
    stored: u8,
    /// Since then the program has said that it may not be the one that comes first.
    doubt: bool,
    said: bool,
}

impl States {
    fn step(&self, put: bool, answers: Answers) -> (Result<Self, String>, Answers) {
        let mut next = self.clone();
        let disk = Rc::new(RefCell::new(std::mem::take(&mut next.disk)));
        let answers = Rc::new(RefCell::new(answers));
        let told = Rc::new(Cell::new(0));
        let keeper = Keeper::new(Browser {
            disk: Rc::clone(&disk),
            answers: Rc::clone(&answers),
            told: Rc::clone(&told),
            other: RefCell::new(None),
            calls: Cell::new(0),
        });
        if self.said {
            keeper.unseen_said.borrow_mut().insert("slot".into());
        }
        let result = if put {
            next.newest += 1;
            let done = now(keeper.put_state("slot", "local-slot", &[next.newest]));
            match done {
                Ok(()) => (next.stored, next.doubt) = (next.newest, self.doubt && self.said),
                // It may be there or not, and that is what was said.
                Err(_) => next.doubt = true,
            }
            Ok(())
        } else {
            let shut = || answers.borrow().asked.contains(&(Part::LocalRead, 3, 2));
            match now(keeper.get_state("slot", "local-slot")) {
                Ok(got) => {
                    let got = got.map_or(0, |b| b[0]);
                    let right = got == next.stored || next.doubt || told.get() > 0 || shut();
                    right.then_some(()).ok_or_else(|| {
                        format!("(2) state {got} is loaded, and {} was stored", next.stored)
                    })
                }
                Err(_) => Ok(()),
            }
        };
        next.said = !keeper.unseen_said.borrow().is_empty();
        drop(keeper);
        next.disk = disk.take();
        let answers = Rc::try_unwrap(answers).ok().expect("nobody has it");
        (result.map(|()| next), answers.into_inner())
    }
}

#[test]
fn a_slot_gives_the_last_state_or_says_why_not() {
    let mut known = BTreeMap::new();
    let mut level = vec![(States::default(), 0, String::new())];
    for _ in 0..6 {
        for (at, faults, trail) in std::mem::take(&mut level) {
            for put in [true, false] {
                let mut given = Some(Vec::new());
                while let Some(answers) = given {
                    let answers = Answers {
                        given: answers,
                        asked: Vec::new(),
                        faults: 4 - faults,
                    };
                    let (result, answers) = at.step(put, answers);
                    let wrong: Vec<_> = answers.asked.iter().filter(|a| a.2 > 0).collect();
                    let trail = format!("{trail}\n  put {put} {wrong:?}");
                    let next = result.unwrap_or_else(|why| panic!("{why}, after{trail}"));
                    let used = 4 - answers.faults;
                    let name = format!("{next:?}");
                    if known.get(&name).is_none_or(|u| used < *u) {
                        known.insert(name, used);
                        level.push((next, used, trail));
                    }
                    given = answers.next();
                }
            }
        }
    }
    assert!(known.len() > 100, "{}", known.len());
}
