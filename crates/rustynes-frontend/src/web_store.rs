// SPDX-License-Identifier: GPL-3.0-or-later
//! Which of the browser's two stores holds a player's newest bytes (v3.8.3).
//!
//! Save states and battery saves live in `IndexedDB`. Where it cannot be opened
//! they go to `localStorage` instead, so that a browser which refuses the one
//! still saves. That leaves two places a record can be in, and a store that
//! failed a moment ago can work now. Until v3.8.3 each function decided by itself
//! what that meant, and two of them could lose progress: a read that FAILED
//! looked like an empty slot, so an old `localStorage` copy was written over a
//! good `IndexedDB` one; and a session that had begun while `IndexedDB` could not
//! be opened wrote, once it could, over a record it had never seen.
//!
//! The rules are here, without any I/O, so they are tested natively; `wasm_idb`
//! only moves bytes:
//!
//! 1. **A failed read is never "nothing stored".** It is an error, and nothing is
//!    written because of it.
//! 2. **A record is replaced only by something known to be newer.** A copy in
//!    `localStorage` says of itself whether it was made after `IndexedDB` had been
//!    read ([`Local::newer`]). A copy that does not say so never takes the place of
//!    an `IndexedDB` record.
//! 3. **A session that never read `IndexedDB` never writes to it** ([`Session`]).
//! 4. **What does not follow is kept before anything takes its place** (v3.8.4). A session
//!    knows what it goes on from in each store ([`Session::known`], [`Session::local`]), and
//!    a copy in `localStorage` says which record it follows from ([`Mark::over`]). Whether one
//!    save follows from another is asked of these and not inferred from which store failed
//!    when: that took five reviews, and each found another sequence.
//!
//! `web_keep` does what these rules say, step by step, and `web_keep_model` goes through every
//! sequence of steps and failures up to a depth.
//!
//! The mark of rule 2 stands in the value itself ([`encode_local`]) and not under
//! a key of its own: one `setItem` either happens or does not, so a full store
//! cannot leave a mark beside bytes it is not about.
//!
//! A copy is to go once `IndexedDB` has something later, and the browser can refuse that.
//! `IndexedDB` then notes that it is over ([`Note`], v3.8.4): until then the refusal went
//! unnoticed, and the old copy came first at the next visit. No clock is asked, since one
//! can stand still or go back. The notes are counted, and a copy says how many its session
//! had seen ([`Mark`]): one that comes after a note has seen it.

/// Why a stored record was not handed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The store did not answer. What it holds is not known.
    Unread(String),
    /// There is a record, and it is not one this program can use.
    Unusable(String),
    /// The page may not use `localStorage` (v3.8.4). It may hold something, and will say so
    /// to nobody: a browser set up like that can still save in `IndexedDB`.
    Shut,
    /// An earlier session of this page has a save that it could not store, and no copy of
    /// that can be kept beside the record (v3.8.4).
    Held(String),
}

impl core::fmt::Display for StoreError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unread(why) => write!(f, "the browser store could not be read ({why})"),
            Self::Unusable(why) => write!(f, "the stored record cannot be used ({why})"),
            Self::Shut => write!(f, "this page may not use the browser's localStorage"),
            Self::Held(why) => write!(
                f,
                "what was played before is not stored yet, and no copy of it could be kept ({why})"
            ),
        }
    }
}

impl From<&str> for StoreError {
    fn from(why: &str) -> Self {
        Self::Unread(why.into())
    }
}

impl From<String> for StoreError {
    fn from(why: String) -> Self {
        Self::Unread(why)
    }
}

/// What asking `IndexedDB` for a record gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Indexed {
    /// The browser has no `IndexedDB` for this page.
    Absent,
    /// It has one, and would not open it.
    NotOpened,
    /// It was read: a record, or none.
    Read(Option<Vec<u8>>),
}

impl Indexed {
    /// Whether anything can be stored: `IndexedDB` answered, or the page has
    /// `localStorage`. With neither, "nothing is stored" is not what was found out, and a
    /// session must not look as if it saved.
    ///
    /// # Errors
    ///
    /// There is no store at all.
    pub fn with_a_store(self, local_storage: bool) -> Result<Self, StoreError> {
        if local_storage || matches!(self, Self::Read(_)) {
            Ok(self)
        } else {
            Err("this page may store nothing".into())
        }
    }
}

/// A record in `localStorage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    /// The stored bytes.
    pub bytes: Vec<u8>,
    /// Set if it was written by a session that had read `IndexedDB`'s record
    /// first, so that it follows from that one.
    pub newer: Option<Mark>,
}

/// What a copy in `localStorage` that follows from `IndexedDB`'s record says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mark {
    /// The number of the last [`Note`] that its session had seen. 0 for none, and in a value
    /// of v3.8.3, which did not say.
    pub seen: u64,
    /// Tells it from every other copy: a random number, or 0 in a value of v3.8.3.
    pub own: u64,
    /// The record of `IndexedDB` that it follows from ([`print_of`]), if its session knew.
    pub over: Option<u64>,
}

impl Mark {
    /// [`Self::seen`] of a state that the player saves while `IndexedDB` does not open: it is
    /// the newer one whatever is noted there.
    pub const CHOSEN: u64 = u64::MAX;
}

/// Kept beside a record of `IndexedDB`: that is later than a copy in `localStorage` which could
/// not be removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Note {
    /// How many there have been for this record.
    pub count: u64,
    /// [`Mark::own`] of the copy it is about, if that could be read.
    pub of: Option<u64>,
}

impl Note {
    /// The note after this one, about `copy`. Without one, because it could not be read, the
    /// copy that was named last may still be there, and stays named.
    #[must_use]
    pub fn next(self, copy: Option<Mark>) -> Self {
        Self {
            count: self.count.saturating_add(1),
            of: copy.map(|mark| mark.own).or(self.of),
        }
    }

    /// The bytes that are stored.
    #[must_use]
    pub fn to_bytes(self) -> Vec<u8> {
        let numbers = [Some(self.count), self.of];
        numbers
            .into_iter()
            .flatten()
            .flat_map(u64::to_le_bytes)
            .collect()
    }

    /// Undo [`Self::to_bytes`]. Anything else is no note.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut numbers = bytes
            .chunks(8)
            .map(|n| n.try_into().ok().map(u64::from_le_bytes));
        let count = numbers.next()??;
        let of = match numbers.next() {
            Some(of) => Some(of?),
            None => None,
        };
        numbers.next().is_none().then_some(Self { count, of })
    }
}

impl Local {
    /// Whether `note` names this copy: what is stored in `IndexedDB` followed from it.
    #[must_use]
    pub fn is_named_by(&self, note: Note) -> bool {
        self.newer.is_some_and(|mark| note.of == Some(mark.own))
    }

    /// Whether this copy comes before `record`, which `IndexedDB` has now: it says that it is
    /// newer, and the record is still the one that it follows from. One of v3.8.3 does not
    /// say from which.
    fn comes_before(&self, record: Option<&[u8]>) -> bool {
        self.newer.is_some_and(|mark| {
            record.is_none() || mark.over.is_none_or(|over| over == print_of(record))
        })
    }

    /// This copy, where `IndexedDB` has `note` beside its record. One that is over does not
    /// count as newer any more.
    #[must_use]
    pub fn unless_over(mut self, note: Note) -> Self {
        self.newer = self
            .newer
            .filter(|mark| mark.seen >= note.count && note.of != Some(mark.own));
        self
    }
}

/// Tells one record of `IndexedDB` from another, and from none (FNV-1a).
#[must_use]
pub fn print_of(record: Option<&[u8]>) -> u64 {
    let Some(bytes) = record else { return 0 };
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The mark of [`Local::newer`]. `:` is in no base64 text, so neither an older
/// build's value nor this one's can be taken for the other.
const NEWER: &str = "newer:";

/// The text `localStorage` keeps, for base64 text `encoded`.
#[must_use]
pub fn encode_local(encoded: &str, newer: Option<Mark>) -> String {
    newer.map_or_else(
        || encoded.into(),
        |Mark { seen, own, over }| {
            let over = over.map_or_else(String::new, |over| format!(".{over}"));
            format!("{NEWER}{seen}.{own}{over}:{encoded}")
        },
    )
}

/// Undo [`encode_local`]: the base64 text, and [`Local::newer`].
#[must_use]
pub fn decode_local(value: &str) -> (&str, Option<Mark>) {
    let Some(rest) = value.strip_prefix(NEWER) else {
        return (value, None);
    };
    let Some((mark, encoded)) = rest.split_once(':') else {
        return (rest, Some(Mark::default()));
    };
    let numbers: Option<Vec<u64>> = mark.split('.').map(|n| n.parse().ok()).collect();
    let (seen, own, over) = match numbers.as_deref() {
        Some([seen, own]) => (*seen, *own, None),
        Some([seen, own, over]) => (*seen, *own, Some(*over)),
        // A mark that is none leaves text that is no base64: the value is damaged.
        _ => return (value, None),
    };
    (encoded, Some(Mark { seen, own, over }))
}

/// Whether a session knows what `IndexedDB` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
enum Answer {
    /// It answered, so what the game holds follows from its record.
    Read,
    /// It is there and would not open.
    Missed,
    /// The page has none.
    #[default]
    Absent,
}

/// What `localStorage` holds that a session does not go on from (v3.8.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Beside {
    /// Nothing.
    #[default]
    Nothing,
    /// Another save, which stays where it is.
    Another,
    /// It did not say. A save newer than the record may be there.
    Unread,
}

/// What one game's session knows about the two stores, from its read on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Session {
    /// How `IndexedDB` answered.
    indexed: Answer,
    /// `localStorage` holds an older copy of what this session has. It goes when
    /// `IndexedDB` has stored something later.
    local_is_older: bool,
    /// The copy in `localStorage` that this session began from was marked newer.
    local_was_newer: bool,
    /// What it holds beside that.
    beside: Beside,
    /// The last [`Note`] that this session knows of, or the one that the copy knew which it
    /// began from. A copy it makes says so.
    seen: u64,
    /// The record of `IndexedDB` that what it has follows from ([`print_of`]), if it knows.
    known: Option<u64>,
    /// The same of the copy in `localStorage`.
    local: Option<u64>,
    /// A load found another save than this session knew, and could not keep this one's beside
    /// it ([`Self::to_be_kept_apart`]).
    apart: bool,
}

/// What a write to `IndexedDB` does about `localStorage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copies {
    /// Nothing.
    Leave,
    /// Once stored, remove the copy: this write follows from it.
    Retire,
    /// Look first, since it did not say what it holds. What is found is kept beside the
    /// record before the write, and then removed.
    Find,
}

/// Where a session's next write goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// `IndexedDB`.
    Indexed {
        /// And the copy in `localStorage`.
        copies: Copies,
    },
    /// `localStorage`.
    Local {
        /// With a [`Mark`], which says [`Session::seen`].
        newer: bool,
    },
}

impl Session {
    /// The number of the last [`Note`] this session knows of.
    #[must_use]
    pub const fn seen(&self) -> u64 {
        self.seen
    }

    /// `IndexedDB` has the note of this number. It only rises.
    #[must_use]
    pub const fn knowing(mut self, note: u64) -> Self {
        if self.seen < note {
            self.seen = note;
        }
        self
    }

    /// Whether `IndexedDB` may hold a record that this session was not shown.
    #[must_use]
    pub const fn missed(&self) -> bool {
        matches!(self.indexed, Answer::Missed)
    }

    /// This session, where the game goes on from what an `earlier` one of the same page
    /// could not store and handed over in memory. That follows from what the earlier one had
    /// read, so an `IndexedDB` that does not open now takes nothing away from it: without
    /// that, the copy in `localStorage` would not say that it is the newer.
    #[must_use]
    pub const fn going_on_from(self, earlier: Option<Self>) -> Self {
        match earlier {
            Some(e)
                if matches!(e.indexed, Answer::Read) && !matches!(self.indexed, Answer::Read) =>
            {
                e
            }
            _ => self,
        }
    }

    /// Whether the save that an `earlier` session of the page could not store has nothing to
    /// do with `loaded`, what this read gives the game (v3.8.4).
    ///
    /// It follows from what that session knew to be in the two stores. If something else
    /// comes first now, neither follows from the other. Both are the player's: the game goes
    /// on from what is stored, as at a next visit, and the other is kept beside it. Until
    /// v3.8.4 the game went on from the other one, and its next write took the place of a
    /// save that the player had never been shown.
    #[must_use]
    pub fn is_apart_from(earlier: Self, loaded: Option<&[u8]>) -> bool {
        let Some(loaded) = loaded else { return false };
        let print = Some(print_of(Some(loaded)));
        earlier.known != print && earlier.local != print
    }

    /// Where to write, when `IndexedDB` can be opened now or not.
    #[must_use]
    pub const fn place(&self, can_open: bool) -> Place {
        let read = matches!(self.indexed, Answer::Read);
        if read && can_open {
            return Place::Indexed {
                copies: match self.beside {
                    Beside::Unread => Copies::Find,
                    _ if self.local_is_older => Copies::Retire,
                    _ => Copies::Leave,
                },
            };
        }
        // Where it was not read, what `IndexedDB` holds is not known, even if it opens by now.
        Place::Local {
            newer: read || self.local_was_newer,
        }
    }

    /// `bytes` are in `place` now.
    #[must_use]
    pub fn with_stored(mut self, place: Place, bytes: &[u8]) -> Self {
        let print = Some(print_of(Some(bytes)));
        match place {
            Place::Indexed { .. } => self.known = print,
            Place::Local { .. } => self.local = print,
        }
        self
    }

    /// The record that what this session has follows from, if it knows.
    #[must_use]
    pub const fn known(&self) -> Option<u64> {
        self.known
    }

    /// The copy in `localStorage` that what this session has follows from ([`print_of`]).
    #[must_use]
    pub const fn local(&self) -> Option<u64> {
        self.local
    }

    /// What `localStorage` had beside the record is kept and gone.
    #[must_use]
    pub const fn with_nothing_beside(mut self) -> Self {
        self.beside = Beside::Nothing;
        self
    }

    /// What this session could not store does not follow from what a load has found
    /// ([`Self::is_apart_from`]), and the browser took no copy. The write that is tried again
    /// goes beside the record, and not in its place.
    #[must_use]
    pub const fn to_be_kept_apart(mut self) -> Self {
        self.apart = true;
        self
    }

    /// See [`Self::to_be_kept_apart`].
    #[must_use]
    pub const fn is_kept_apart(&self) -> bool {
        self.apart
    }

    /// Whether `localStorage` has something that this session does not go on from.
    #[must_use]
    pub const fn beside(&self) -> Beside {
        self.beside
    }

    /// `place` has been written. `settled`: no copy in `localStorage` can come before this
    /// write at the next visit, because it was removed or `IndexedDB` has noted that it is
    /// over.
    pub const fn stored(&mut self, place: Place, settled: bool) {
        match place {
            Place::Local { .. } => {
                self.local_is_older = true;
                self.beside = Beside::Nothing;
            }
            Place::Indexed { copies } if settled => {
                self.local_is_older = false;
                if matches!(copies, Copies::Find) {
                    // What is over may still be there, and is still somebody's save.
                    self.beside = Beside::Another;
                }
            }
            Place::Indexed { .. } => {}
        }
    }
}

/// The record to use, and what the session then knows.
///
/// `local` is `localStorage`'s copy, or why there is one that cannot be used. It
/// counts only where it is the one that would be handed over; that one was there and was not
/// shown is remembered in the session ([`Beside`]).
///
/// # Errors
///
/// The copy in `localStorage` would be the one, and cannot be used. A page that may not use
/// `localStorage` at all ([`StoreError::Shut`]) is no such case: it could never save.
///
/// `IndexedDB` that would not open is no error here: a browser that never opens it
/// must still be able to save. [`Session::missed`] says that a record may have
/// been missed, and rule 3 keeps that record safe.
pub fn pick(
    indexed: Indexed,
    local: Result<Option<Local>, StoreError>,
) -> Result<(Option<Vec<u8>>, Session), StoreError> {
    let (answer, indexed) = match indexed {
        Indexed::Read(record) => (Answer::Read, record),
        Indexed::NotOpened => (Answer::Missed, None),
        Indexed::Absent => (Answer::Absent, None),
    };
    // What the game goes on from, if that is the copy, says itself what it follows from.
    let known = (answer == Answer::Read).then(|| print_of(indexed.as_deref()));
    let session = |local: Option<&Local>, beside| Session {
        indexed: answer,
        local_is_older: local.is_some(),
        local_was_newer: local.is_some_and(|l| l.newer.is_some()),
        beside,
        apart: false,
        seen: local.and_then(|l| l.newer).map_or(0, |mark| mark.seen),
        known: known.or_else(|| local.and_then(|l| l.newer)?.over),
        local: local.map(|l| print_of(Some(&l.bytes))),
    };
    match (indexed, local) {
        (record, Ok(Some(local))) if local.comes_before(record.as_deref()) => {
            let s = session(Some(&local), Beside::Nothing);
            Ok((Some(local.bytes), s))
        }
        (Some(record), local) => {
            let beside = match local {
                Ok(None) => Beside::Nothing,
                Ok(Some(_)) | Err(StoreError::Unusable(_)) => Beside::Another,
                Err(_) => Beside::Unread,
            };
            Ok((Some(record), session(None, beside)))
        }
        (None, Ok(Some(local))) => {
            let s = session(Some(&local), Beside::Nothing);
            Ok((Some(local.bytes), s))
        }
        (None, Err(StoreError::Shut)) => Ok((None, session(None, Beside::Unread))),
        (None, Err(why)) => Err(why),
        (None, Ok(None)) => Ok((None, session(None, Beside::Nothing))),
    }
}

/// Whose slots the Save States window shows, and which of its scans is the latest.
///
/// A scan takes as long as the browser likes: the player can load another game, or
/// save again, before it is back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlotScan {
    game: Option<[u8; 32]>,
    turn: u64,
}

impl SlotScan {
    /// A scan for `game` begins. Hand what this returns to [`Self::takes`].
    pub const fn begin(&mut self, game: Option<[u8; 32]>) -> u64 {
        self.game = game;
        self.turn += 1;
        self.turn
    }

    /// Whether the result of scan `turn` is still wanted.
    #[must_use]
    pub const fn takes(&self, turn: u64) -> bool {
        self.turn == turn
    }

    /// Whether the window is about `game`.
    #[must_use]
    pub fn is_for(&self, game: Option<[u8; 32]>) -> bool {
        self.game == game
    }
}

#[cfg(test)]
#[path = "web_keep_model.rs"]
mod model;

#[cfg(test)]
mod tests {
    use super::*;

    const COPY: Mark = Mark {
        seen: 3,
        own: 77,
        over: None,
    };

    #[allow(clippy::unnecessary_wraps)] // as `pick` takes it
    fn local(byte: u8, newer: bool) -> Result<Option<Local>, StoreError> {
        Ok(Some(Local {
            bytes: vec![byte],
            newer: newer.then_some(COPY),
        }))
    }

    /// The bytes of what was picked, and where the next write goes with
    /// `IndexedDB` working and not.
    fn outcome(
        indexed: Indexed,
        local: Result<Option<Local>, StoreError>,
    ) -> (Option<u8>, Place, Place) {
        let (bytes, s) = pick(indexed, local).expect("an answer");
        (bytes.map(|b| b[0]), s.place(true), s.place(false))
    }

    /// A page without any store is not one with nothing in it.
    #[test]
    fn no_store_is_an_error_and_not_an_empty_one() {
        for indexed in [Indexed::Absent, Indexed::NotOpened] {
            assert!(indexed.clone().with_a_store(false).is_err());
            assert_eq!(indexed.clone().with_a_store(true), Ok(indexed));
        }
        let read = Indexed::Read(None);
        assert_eq!(read.clone().with_a_store(false), Ok(read));
    }

    const fn indexed(copies: Copies) -> Place {
        Place::Indexed { copies }
    }
    const INDEXED: Place = indexed(Copies::Leave);
    const RETIRE: Place = indexed(Copies::Retire);
    const NEWER: Place = Place::Local { newer: true };
    const PLAIN: Place = Place::Local { newer: false };

    /// The ordinary browser, and the copy an old build left in `localStorage`: it
    /// fills an empty slot and never replaces a record.
    #[test]
    fn an_unmarked_copy_never_takes_the_place_of_a_record() {
        let one = || Indexed::Read(Some(vec![1]));
        let none = || Indexed::Read(None);
        assert_eq!(outcome(one(), Ok(None)), (Some(1), INDEXED, NEWER));
        let beside = (Some(1), INDEXED, NEWER);
        assert_eq!(outcome(one(), local(2, false)), beside);
        assert_eq!(outcome(none(), local(2, false)), (Some(2), RETIRE, NEWER));
        assert_eq!(outcome(none(), Ok(None)), (None, INDEXED, NEWER));
        // A copy that cannot be read does not matter beside a good record.
        let bad = || Err(StoreError::Unusable("x".into()));
        assert_eq!(outcome(one(), bad()), beside);
        assert!(pick(none(), bad()).is_err());
    }

    /// v3.8.4: `localStorage` did not say what it holds, which is not "nothing". What it
    /// holds may be the newer save, so it is looked for again and never written over.
    #[test]
    fn a_store_that_did_not_answer_is_asked_again_before_a_write() {
        let one = || Indexed::Read(Some(vec![1]));
        let find = indexed(Copies::Find);
        for why in [StoreError::Unread("x".into()), StoreError::Shut] {
            let got = outcome(one(), Err(why.clone()));
            assert_eq!(got, (Some(1), find, NEWER), "{why}");
        }
        // It would be the only one. A page that may never use the store can still save.
        assert!(pick(Indexed::Read(None), Err("x".into())).is_err());
        let got = outcome(Indexed::Read(None), Err(StoreError::Shut));
        assert_eq!(got, (None, find, NEWER));
        // Until the browser has said that nothing old can come first, it is asked each time.
        let (_, mut s) = pick(one(), Err(StoreError::Shut)).unwrap();
        s.stored(find, false);
        assert_eq!(s.place(true), find);
        s.stored(find, true);
        assert_eq!((s.place(true), s.place(false)), (INDEXED, NEWER));
        // Now it holds this session's own.
        s.stored(NEWER, true);
        assert_eq!((s.place(true), s.place(false)), (RETIRE, NEWER));
    }

    /// v3.8.4: the copy that a later save replaced could not be removed.
    #[test]
    fn a_copy_that_could_not_be_removed_does_not_come_back() {
        let (_, mut s) = pick(Indexed::Read(Some(vec![1])), local(2, true)).unwrap();
        s.stored(RETIRE, false);
        assert_eq!(s.place(true), RETIRE, "it is tried again");
        s.stored(RETIRE, true);
        assert_eq!(s.place(true), INDEXED);
        // The next visit finds it, and what IndexedDB notes.
        let none = Note::default();
        let read = Note { count: 3, of: None };
        for (note, first) in [
            (none, 2),
            (read, 2),
            (read.next(Some(COPY)), 1),
            (read.next(None), 1),
            // A state that was saved without IndexedDB is known by its own number alone.
            (
                Note {
                    count: 1,
                    of: Some(77),
                },
                1,
            ),
            (
                Note {
                    count: 3,
                    of: Some(78),
                },
                2,
            ),
        ] {
            let left = local(2, true).map(|l| l.map(|l| l.unless_over(note)));
            let got = outcome(Indexed::Read(Some(vec![1])), left);
            assert_eq!(got.0, Some(first), "{note:?}");
            // One that is over is somebody's save all the same (another tab's, that had not
            // seen the note): the next write does not remove it.
            assert_eq!(got.1, if first == 1 { INDEXED } else { RETIRE });
            assert_eq!(Note::from_bytes(&note.to_bytes()), Some(note));
        }
        // A copy that cannot be read for a while is still the one that was named before.
        let named = none.next(Some(COPY));
        assert_eq!(named.next(None).of, Some(COPY.own));
        let last = Note {
            count: u64::MAX,
            of: None,
        };
        assert_eq!(last.next(None).count, u64::MAX);
        for bad in [&[][..], &[1; 7], &[1; 15], &[1; 24]] {
            assert_eq!(Note::from_bytes(bad), None);
        }
        // A value of v3.8.3 has no number, so any note is about it.
        let old = Local {
            bytes: vec![2],
            newer: decode_local("newer:QUJD").1,
        };
        assert!(old.clone().unless_over(none).newer.is_some());
        assert_eq!(old.unless_over(none.next(None)).newer, None);
    }

    /// v3.8.4: what is played after a copy was over comes first again, whatever the clock says
    /// and however soon it is; and so does a state that the player saves.
    #[test]
    fn a_copy_that_comes_after_a_note_is_the_newer() {
        let note = Note::default().next(Some(COPY));
        let left = local(2, true).map(|l| l.map(|l| l.unless_over(note)));
        let (bytes, session) = pick(Indexed::Read(Some(vec![1])), left).unwrap();
        assert_eq!(bytes, Some(vec![1]));
        let session = session.knowing(note.count);
        assert!(matches!(
            session.place(false),
            Place::Local { newer: true, .. }
        ));
        for seen in [session.seen(), Mark::CHOSEN] {
            let copy = Local {
                bytes: vec![3],
                newer: Some(Mark {
                    seen,
                    own: 78,
                    over: None,
                }),
            };
            assert!(copy.unless_over(note).newer.is_some());
        }
        // One whose session could not ask, and went on from the copy that is over, is over too.
        let (_, blind) = pick(Indexed::NotOpened, local(2, true)).unwrap();
        let copy = Local {
            bytes: vec![4],
            newer: Some(Mark {
                seen: blind.seen(),
                own: 79,
                over: None,
            }),
        };
        let later = Note {
            count: COPY.seen,
            of: None,
        }
        .next(Some(COPY));
        assert_eq!(copy.unless_over(later).newer, None);
    }

    /// v3.8.4: a save that could not be stored does not take the place of one that its
    /// session had not known, in whichever of the two stores that is.
    #[test]
    fn what_does_not_follow_from_what_is_loaded_is_kept_beside_it() {
        let picked = |i, l| pick(i, l).unwrap().1;
        let apart = Session::is_apart_from;
        for blind in [Indexed::NotOpened, Indexed::Absent] {
            let blind = |l| picked(blind.clone(), l);
            for l in [Ok(None), local(2, false), local(2, true)] {
                assert!(apart(blind(l.clone()), Some(&[1])), "{l:?}");
                assert!(!apart(blind(l), None), "nothing is there");
            }
            assert!(!apart(blind(local(2, false)), Some(&[2])), "its own");
        }
        let mut read = picked(Indexed::Read(Some(vec![1])), Ok(None));
        assert!(!apart(read, Some(&[1])));
        assert!(apart(read, Some(&[3])), "another page's");
        read = read.with_stored(read.place(false), &[4]);
        assert!(!apart(read, Some(&[4])) && !apart(read, Some(&[1])));
        read = read.with_stored(read.place(true), &[5]);
        assert!(!apart(read, Some(&[5])) && apart(read, Some(&[1])));
    }

    /// `IndexedDB` went away after it had been read, and came back.
    #[test]
    fn a_copy_that_follows_from_the_record_is_found_again() {
        let (_, mut s) = pick(Indexed::Read(Some(vec![1])), Ok(None)).unwrap();
        let place = s.place(false);
        assert_eq!(place, NEWER);
        s.stored(place, true);
        assert_eq!(s.place(true), RETIRE, "the same session, opened again");
        s.stored(RETIRE, true);
        assert_eq!(s.place(true), INDEXED);
        // Or the page was closed before that.
        let next = outcome(Indexed::Read(Some(vec![1])), local(2, true));
        assert_eq!(next, (Some(2), RETIRE, NEWER));
    }

    /// A save that could not be stored is still in memory when the game is opened again,
    /// and `IndexedDB` does not open that time. It follows from the record all the same.
    #[test]
    fn what_was_handed_over_in_memory_still_follows_from_the_record() {
        let (_, read) = pick(Indexed::Read(Some(vec![1])), Ok(None)).unwrap();
        let (_, missed) = pick(Indexed::NotOpened, Ok(None)).unwrap();
        assert_eq!(missed.place(false), PLAIN);
        assert_eq!(missed.going_on_from(Some(read)).place(false), NEWER);
        assert_eq!(missed.going_on_from(Some(read)).place(true), INDEXED);
        // Nothing is known where neither read it, and a new answer is the better one.
        for earlier in [None, Some(missed)] {
            assert_eq!(missed.going_on_from(earlier).place(true), PLAIN);
        }
        let (_, marked) = pick(Indexed::Read(None), local(2, true)).unwrap();
        assert_eq!(marked.going_on_from(Some(read)).place(true), RETIRE);
    }

    /// `IndexedDB` would not open when the game was loaded: whatever it holds is not
    /// overwritten, neither in this session nor by what this session leaves behind.
    #[test]
    fn a_record_that_was_never_read_is_never_written() {
        let (bytes, s) = pick(Indexed::NotOpened, Ok(None)).unwrap();
        assert!(bytes.is_none() && s.missed(), "and that is said");
        assert_eq!((s.place(true), s.place(false)), (PLAIN, PLAIN));
        let got = outcome(Indexed::NotOpened, local(2, false));
        assert_eq!(got, (Some(2), PLAIN, PLAIN));
        let got = outcome(Indexed::NotOpened, local(2, true));
        assert_eq!(got, (Some(2), NEWER, NEWER), "the mark is kept");
        // A browser that has none has nothing to miss.
        assert!(!pick(Indexed::Absent, Ok(None)).unwrap().1.missed());
        assert_eq!(outcome(Indexed::Absent, Ok(None)), (None, PLAIN, PLAIN));
        assert_eq!(
            outcome(Indexed::Absent, local(2, false)),
            (Some(2), PLAIN, PLAIN)
        );
    }

    #[test]
    fn the_mark_is_part_of_the_value() {
        let none = Mark::default();
        let chosen = Mark {
            seen: Mark::CHOSEN,
            own: 5,
            over: Some(7),
        };
        for newer in [None, Some(none), Some(COPY), Some(chosen)] {
            let value = encode_local("QUJD", newer);
            assert_eq!(decode_local(&value), ("QUJD", newer));
        }
        assert_eq!(
            encode_local("QUJD", None),
            "QUJD",
            "as every build wrote it"
        );
        assert_eq!(decode_local("newer:QUJD"), ("QUJD", Some(none)), "v3.8.3");
        for damaged in [
            "newer:x:QUJD",
            "newer:5:QUJD",
            "newer:5.x:QUJD",
            "newer:5.1.2.3:QUJD",
        ] {
            assert_eq!(decode_local(damaged), (damaged, None));
        }
    }

    #[test]
    fn a_late_scan_of_another_game_is_not_shown() {
        let (a, b) = (Some([1; 32]), Some([2; 32]));
        let mut scan = SlotScan::default();
        let first = scan.begin(a);
        assert!(scan.takes(first) && scan.is_for(a) && !scan.is_for(b));
        let second = scan.begin(b);
        assert!(!scan.takes(first) && scan.takes(second));
        let again = scan.begin(b);
        assert!(!scan.takes(second) && scan.takes(again), "saved meanwhile");
    }
}
