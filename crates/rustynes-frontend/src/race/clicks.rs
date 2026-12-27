// SPDX-License-Identifier: GPL-3.0-or-later
//! "Mark my character": the player rule from the player pointing at themselves in a few
//! frames of a recording (v3.8.2, ADR 0059).
//!
//! It ends in the same rule as [`super::search`], a [`Part`], which is drawn, kept and
//! taken back as one of its answers is. Only what it goes by is another: nobody's buttons
//! are tried, and the player says where the character is.
//!
//! # What it goes by
//!
//! 1. A click has to be on a sprite. What is drawn as background cannot be a ghost, and
//!    the player hears of it at the click. The sprites there and those of the same palette
//!    that touch them are the **look**: what the character is made of in that frame.
//! 2. A byte of work RAM may hold a coordinate if it keeps its distance from the clicks:
//!    the same one, give or take [`SLACK`], in every frame that was clicked. It may be a
//!    place on the screen or in the world, and one byte or eight bits of two.
//! 3. Of those, the ones that hold everywhere: over the whole recording, wherever the look
//!    is on the screen, it is at the place, and clearly more often than at the place of
//!    another moment.
//! 4. Two of them are a rule if what a race would draw by it ([`search::marks`]) is at
//!    every click, and nobody where the player said they are not. **A rule that
//!    contradicts one answer is not used.**
//!
//! # When the answers do not decide
//!
//! Rules that fit them all and draw different things are told apart by one more frame:
//! the one in which most of them differ, and after `MORE` such frames by how much of the
//! character they draw. When none fits, but one does with a single click
//! left out, that frame is asked about again. When that does not help either, the player
//! is told so. There is no answer with a doubt in it: the player sees what the rule draws
//! before it is kept, whatever led to it.
//!
//! # What it does not look for
//!
//! The bytes that say which scene it is, or that nobody is to be drawn. A handful of
//! frames cannot decide them: with 2,048 bytes and six frames hundreds of bytes are alike
//! in some and different in others. The rule does without. It shows nobody where the look
//! is not at the place, and the two backgrounds have to agree ([`super::camera`]).
//!
//! # The same answer every time
//!
//! As in the search nothing is random, timed or unordered. The work is bounded by the
//! recording, which is a minute at most ([`super::find`]), and [`solve`] asks `stop`
//! between small pieces of it.
#![allow(clippy::cast_precision_loss)] // counts far below 2^24

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::find::{Picture, Played};
use super::player::{self, Kind, Mark, Part, Sprite, TURN, wrap};
use super::search::{self, FIXED, FORMS, Play, RAM, Read, Shot, camera_for, read};

/// How far apart the distances from a byte to the clicks may be: people do not click the
/// same spot, and a character changes its shape.
pub const SLACK: i32 = 20;
/// Clicks before anything is worked out. Three points on a line leave too many bytes.
pub const WANTED: usize = 4;
/// Frames asked about at most after the first clicks.
const MORE: usize = 6;
/// How far beside a sprite a click still means it, in pixels.
const BESIDE: i32 = 6;
/// How far from the click sprites of the same character may begin, across and down.
const LARGE: (i32, i32) = (20, 28);
/// How far beside what is drawn a click may be and still be explained by it.
const MARGIN: i32 = 6;
/// The fewest frames a rule has to draw somebody in.
const FEWEST: usize = 60;
/// Frames of the recording a byte is tried on.
const SAMPLE: usize = 240;
/// Bytes kept for one axis, and pairs of them tried whole.
const KEPT: (usize, usize) = (48, 40);

/// What the player says to a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The character is at this pixel of it, across and down.
    Here(u8, u8),
    /// The character is not on it.
    Absent,
    /// Another one, please: nothing is known of this.
    Skipped,
}

/// The frames asked about, and what the player said.
#[derive(Clone, Debug)]
pub struct Marking {
    played: Arc<Played>,
    /// Which of [`Played::pictures`], and the answer.
    said: Vec<(usize, Answer)>,
    /// The one asked about now.
    now: usize,
    /// Clicks after which a rule is looked for.
    want: usize,
    /// Frames asked about since the first ones.
    more: usize,
    /// The answers that led to something the player said no to.
    refused: Option<Vec<(usize, Answer)>>,
}

/// What comes after an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// Another frame is asked about.
    Ask,
    /// There is enough to look for a rule ([`solve`]).
    Solve,
    /// There is no frame left to ask about, and not enough was said.
    End,
}

/// What [`solve`] comes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A rule that explains every answer.
    Found(Solution),
    /// Several do, and they differ in this picture.
    Undecided(usize),
    /// None does, but one does without the answer to this picture.
    Doubtful(usize),
    /// None does.
    Nothing,
    /// One does, and goes with what the game's map has, but the map has no room for it.
    Full,
}

/// A rule that explains every answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Solution {
    /// It.
    pub part: Part,
    /// Frames of the recording with what it draws outlined.
    pub pictures: Vec<Picture>,
    /// In how much of the recording it draws somebody, in percent.
    pub shown: u8,
    /// What the game's map had before does not go with it.
    pub replaces: bool,
}

impl Marking {
    /// Begin with the first frame to ask about. `None` if the recording has none with a
    /// sprite in it.
    #[must_use]
    pub fn new(played: Arc<Played>) -> Option<Self> {
        let mut marking = Self {
            played,
            said: Vec::new(),
            now: 0,
            want: WANTED,
            refused: None,
            more: 0,
        };
        marking.now = marking.another()?;
        Some(marking)
    }

    /// The recording.
    #[must_use]
    pub const fn played(&self) -> &Arc<Played> {
        &self.played
    }

    /// The answers so far: which picture, and what was said to it.
    #[must_use]
    pub fn said(&self) -> &[(usize, Answer)] {
        &self.said
    }

    /// The picture asked about: the frame of the recording, and its pixels.
    #[must_use]
    pub fn asked(&self) -> (usize, &Arc<[u8]>) {
        let (n, rgb) = &self.played.pictures[self.now];
        (self.played.from + n, rgb)
    }

    /// How many clicks there are, and how many there should be.
    #[must_use]
    pub fn clicks(&self) -> (usize, usize) {
        let here = |(_, a): &&(usize, Answer)| matches!(a, Answer::Here(..));
        (self.said.iter().filter(here).count(), self.want)
    }

    /// Take an answer to the frame asked about.
    ///
    /// # Errors
    ///
    /// The click is on nothing that a ghost could be: the frame is still the one asked
    /// about.
    pub fn answer(&mut self, answer: Answer) -> Result<Next, &'static str> {
        if let Answer::Here(x, y) = answer {
            let n = self.played.pictures[self.now].0;
            if look(&self.played, n, (x, y)).is_empty() {
                return Err(crate::t!(MarkNoSprite));
            }
        }
        self.said.push((self.now, answer));
        Ok(self.go_on())
    }

    fn go_on(&mut self) -> Next {
        let (have, want) = self.clicks();
        // The same answers lead to the same result, and the player has said no to that.
        let refused = self.refused.as_ref() == Some(&self.told());
        if have >= want && !refused {
            return Next::Solve;
        }
        match self.another() {
            Some(next) => {
                self.now = next;
                Next::Ask
            }
            // Fewer than wanted can still decide it.
            None if have >= 3 && !refused => Next::Solve,
            None => Next::End,
        }
    }

    /// Take the last answer back and ask about its frame again. False if there is none.
    pub fn back(&mut self) -> bool {
        let Some((n, _)) = self.said.pop() else {
            return false;
        };
        self.now = n;
        // After a click was asked about again three were enough, and after further questions
        // it takes as many as there were. Of fewer than three it is as at the beginning.
        let have = self.clicks().0;
        self.want = if have < 3 {
            WANTED
        } else {
            self.want.min(WANTED.max(have + 1))
        };
        true
    }

    /// The answers that say something.
    fn told(&self) -> Vec<(usize, Answer)> {
        let told = self.said.iter().filter(|(_, a)| *a != Answer::Skipped);
        told.copied().collect()
    }

    /// Ask about `picture` too, or again. False once enough was asked.
    pub fn ask_about(&mut self, picture: usize) -> bool {
        if self.more >= MORE || picture >= self.played.pictures.len() {
            return false;
        }
        self.said.retain(|(n, _)| *n != picture);
        self.more += 1;
        self.now = picture;
        // Whatever is said to it, a rule is looked for right after.
        self.want = self.clicks().0.max(3);
        true
    }

    /// Whether [`Self::ask_more`] has a frame to ask about.
    #[must_use]
    pub fn can_ask_more(&self) -> bool {
        self.more < MORE && self.another().is_some()
    }

    /// Ask about one more frame of any kind: the player says that what was found is not
    /// them. False if there is none.
    pub fn ask_more(&mut self) -> bool {
        self.refused = Some(self.told());
        self.another().is_some_and(|n| self.ask_about(n))
    }

    /// The frame that tells most beside those asked about: the character somewhere else
    /// in the picture, and the camera too. Until something was clicked nobody knows who
    /// the character is, and it is the frame that is least like the others.
    fn another(&self) -> Option<usize> {
        let play = &self.played.play;
        let mut looks: BTreeSet<Kind> = BTreeSet::new();
        for (n, answer) in &self.said {
            if let Answer::Here(x, y) = *answer {
                let f = self.played.pictures[*n].0;
                looks.extend(look(&self.played, f, (x, y)).iter().map(|s| s.kind()));
            }
        }
        // Where the character seems to be: the middle of the sprites that look like it.
        let place = |shot: &Shot| {
            let mine = shot.sprites.iter().filter(|s| looks.contains(&s.kind()));
            let (xs, ys): (Vec<i32>, Vec<i32>) = mine.map(|s| s.at()).unzip();
            Some((median(xs)?, median(ys)?))
        };
        let camera = |shot: &Shot| shot.camera.unwrap_or_default();
        let apart = |a: &Shot, b: &Shot| {
            let (c, d) = (camera(a), camera(b));
            let camera = wrap(c.0 - d.0, TURN.0).abs() + wrap(c.1 - d.1, TURN.1).abs();
            let moved = match (place(a), place(b)) {
                (Some(p), Some(q)) => (p.0 - q.0).abs() + (p.1 - q.1).abs() * 2,
                // Another pose, or another scene: worth something, but it may be nobody.
                _ => 32,
            };
            moved.min(160) + camera.min(128) / 2
        };
        let mut best: Option<(i32, usize)> = None;
        for (i, (f, _)) in self.played.pictures.iter().enumerate() {
            let shot = &play.shots[*f];
            if self.said.iter().any(|(n, _)| *n == i)
                || shot.camera.is_none()
                || shot.sprites.is_empty()
            {
                continue;
            }
            let from = |(n, answer): &(usize, Answer)| {
                let asked = self.played.pictures[*n].0;
                let later = (asked.abs_diff(*f) / 8).min(60) as i32;
                let there = &play.shots[asked];
                // One like a frame the character is not on is no use.
                let strange = shot.sprites.len().abs_diff(there.sprites.len()).min(16) as i32;
                match answer {
                    Answer::Here(..) => apart(shot, there) + later / 4,
                    _ => later + strange * 4 + apart(shot, there),
                }
            };
            let score = (self.said.iter().map(from).min())
                // The first: in the middle, past whatever the recording begins with.
                .unwrap_or_else(|| -(self.played.pictures.len() as i32 / 2 - i as i32).abs());
            if best.is_none_or(|(s, _)| score > s) {
                best = Some((score, i));
            }
        }
        best.map(|(_, i)| i)
    }
}

fn median(mut v: Vec<i32>) -> Option<i32> {
    v.sort_unstable();
    v.get(v.len() / 2).copied()
}

/// The height of a sprite in frame `f`.
fn height(played: &Played, f: usize) -> i32 {
    if played.tall.get(f).is_some_and(|tall| *tall) {
        16
    } else {
        8
    }
}

/// The sprites of the character clicked at `at` in frame `f` of the play: the one there,
/// or the nearest beside it, and those of its palette that touch it. None if there is
/// nobody. Its sprites of another palette are found with the rule (`Solver::kinds`): from
/// one frame they cannot be told from somebody else who stands there.
fn look(played: &Played, f: usize, at: (u8, u8)) -> Vec<Sprite> {
    // Only what the player can see: a blank sprite beside the character is no part of it.
    let sprites: Vec<Sprite> = (played.play.shots[f].sprites.iter().copied())
        .filter(|s| played.seen[f] >> (s.slot & 63) & 1 == 1)
        .collect();
    let tall = height(played, f);
    let at = (i32::from(at.0), i32::from(at.1));
    // How far outside a sprite the click is.
    let beside = |s: &Sprite| {
        let (x, y) = s.at();
        let out = |v: i32, from: i32, size: i32| (from - v).max(v - (from + size - 1)).max(0);
        out(at.0, x, 8).max(out(at.1, y, tall))
    };
    let Some(nearest) = sprites.iter().map(beside).min().filter(|d| *d <= BESIDE) else {
        return Vec::new();
    };
    let is_close = |s: &Sprite| {
        let (x, y) = s.at();
        (x + 4 - at.0).abs() <= LARGE.0 && (y + tall / 2 - at.1).abs() <= LARGE.1
    };
    let (mut mine, mut rest): (Vec<Sprite>, Vec<Sprite>) = (sprites.into_iter())
        .filter(is_close)
        .partition(|s| beside(s) <= nearest);
    let touch = |a: &Sprite, b: &Sprite| {
        let (p, q) = (a.at(), b.at());
        a.kind().palette == b.kind().palette
            && (p.0 - q.0).abs() <= 9
            && (p.1 - q.1).abs() <= tall + 1
    };
    loop {
        let (joined, apart): (Vec<_>, Vec<_>) =
            (rest.iter().copied()).partition(|s| mine.iter().any(|m| touch(m, s)));
        if joined.is_empty() {
            return mine;
        }
        mine.extend(joined);
        rest = apart;
    }
}

/// A coordinate that keeps its distance from the clicks.
#[derive(Clone, Copy, Debug)]
struct Held {
    from: Read,
    /// From the byte to the middle of the character.
    offset: i32,
    /// Frames of the sample the look is there in.
    hits: usize,
}

impl Held {
    /// Whether it is more than a byte as it is.
    const fn is_odd(&self) -> bool {
        self.from.1 != 0 && self.from.1 != FIXED
    }
}

struct Solver<'a> {
    played: &'a Played,
    play: &'a Play,
    stop: &'a dyn Fn() -> bool,
    /// Frame and pixel of each click.
    here: Vec<(usize, (i32, i32))>,
    /// Frames the character is not on.
    absent: Vec<usize>,
    /// What was seen at the clicks.
    looks: BTreeSet<Kind>,
    /// Frames with a sprite of that look, spread over the recording, with the sprites.
    sample: Vec<(usize, Vec<Sprite>)>,
    copies: &'a [bool; RAM / 256],
}

/// A rule that explains every answer, and what it draws.
struct Fits {
    part: Part,
    marks: Vec<u64>,
    shown: usize,
    /// Sprites of the look it draws, all frames together.
    drawn: usize,
    /// Of the bytes it reads: the simpler, the better among equals.
    odd: u8,
}

/// Look for the rule behind the answers. `known` is what the game's map has already.
/// `None` when `stop` said so.
#[must_use]
pub fn solve(marking: &Marking, known: &[Part], stop: &dyn Fn() -> bool) -> Option<Outcome> {
    let played = &*marking.played;
    let sprites: Vec<Vec<Sprite>> = (played.play.shots.iter())
        .map(|s| s.sprites.clone())
        .collect();
    let copies = search::table_copies(&played.play, &sprites);
    let without = |left_out: Option<usize>| {
        let said = marking.said.iter().filter(|(n, _)| Some(*n) != left_out);
        Solver::new(played, said, &copies, stop).fits()
    };
    let fits = without(None)?;
    let Some(best) = fits.first() else {
        // Once enough was asked no frame is asked about again.
        return if marking.more < MORE {
            doubtful(marking, &without)
        } else {
            Some(Outcome::Nothing)
        };
    };
    // Once enough was asked it is the best of them. The player sees what it draws.
    if marking.more < MORE
        && let Some(picture) = undecided(marking, &fits)
    {
        return Some(Outcome::Undecided(picture));
    }
    // What the map had stays if the two together still explain every answer.
    let mut parts = known.to_vec();
    let has_room = player::add(&mut parts, &best.part).is_ok();
    if !has_room {
        // Two parts that see somebody at different places draw nobody. So whether they go
        // together is asked of what would draw them, with the part there is no room for.
        player::join(&mut parts, &best.part);
    }
    let both = (!known.is_empty())
        .then(|| search::marks(&played.play, &parts))
        .filter(|m| Solver::new(played, marking.said.iter(), &copies, stop).explains(m));
    let replaces = both.is_none();
    if !has_room && !replaces {
        return Some(Outcome::Full);
    }
    // What is shown is what a yes keeps. Before the first frame looked at nobody is marked.
    let marks = both.as_ref().unwrap_or(&best.marks);
    let visible = played.visible(marks);
    let shown = visible.iter().filter(|m| **m != 0).count();
    let all = played.play.shots.len() - played.play.first;
    Some(Outcome::Found(Solution {
        part: best.part.clone(),
        pictures: played.pictures_of(&visible),
        shown: (shown * 100 / all.max(1)) as u8,
        replaces: replaces && !known.is_empty(),
    }))
}

/// No rule explains all: is it one click that is in the way?
fn doubtful(
    marking: &Marking,
    without: &dyn Fn(Option<usize>) -> Option<Vec<Fits>>,
) -> Option<Outcome> {
    // The answers without which a rule fits, each with how much that rule draws.
    let mut alone: Vec<(usize, usize)> = Vec::new();
    for (n, answer) in &marking.said {
        // With three clicks left there is something they agree on; with two there always is.
        let clicks = marking.clicks().0 - usize::from(matches!(answer, Answer::Here(..)));
        if clicks >= 3
            && *answer != Answer::Skipped
            && let Some(best) = without(Some(*n))?.first()
        {
            // A byte cut out of two that fits is chance more often than one as it is.
            alone.push((best.shown * (10 - usize::from(best.odd)) / 10, *n));
        }
    }
    alone.sort_unstable_by_key(|(shown, n)| (Reverse(*shown), *n));
    Some(match alone[..] {
        [(_, one)] => Outcome::Doubtful(one),
        // The rule behind all but one wrong answer draws the character throughout. What fits
        // when a right one is left out is there by chance, now and then.
        [(most, one), (next, _), ..] if next * 5 < most * 4 => Outcome::Doubtful(one),
        _ => Outcome::Nothing,
    })
}

/// The picture in which rules that all explain the answers differ most, if they do.
fn undecided(marking: &Marking, fits: &[Fits]) -> Option<usize> {
    let played = &*marking.played;
    let best = fits.first()?;
    let middle = |f: usize, mask: u64| {
        let r = search::outline(&played.play.shots[f].sprites, mask, 8)?;
        Some((r[0].midpoint(r[2]), r[1].midpoint(r[3])))
    };
    // How much of a difference it is that one rule draws `a` and another `b`.
    let differ = |f: usize, a: u64, b: u64| match (middle(f, a), middle(f, b)) {
        (Some(p), Some(q)) => {
            let far = (p.0 - q.0).abs().max((p.1 - q.1).abs());
            if far > 16 { 3 } else { 0 }
        }
        (None, None) => 0,
        _ => 1,
    };
    let rivals: Vec<&Fits> = (fits[1..].iter())
        .filter(|other| {
            let (mut elsewhere, mut alone) = (0, 0);
            for (f, (a, b)) in best.marks.iter().zip(&other.marks).enumerate() {
                match differ(f, *a, *b) {
                    3 => elsewhere += 1,
                    1 if *a == 0 => alone += 1,
                    _ => {}
                }
            }
            // One that only draws less than the best is no other answer.
            other.shown * 2 >= best.shown
                && (elsewhere * 50 > best.shown || alone * 10 > best.shown)
        })
        .collect();
    let score = |f: usize| -> usize {
        let of = |r: &&Fits| differ(f, best.marks[f], r.marks[f]);
        rivals.iter().map(of).sum()
    };
    let asked = |n: usize| marking.said.iter().any(|(m, _)| *m == n);
    (played.pictures.iter().enumerate())
        .filter(|(n, _)| !asked(*n))
        .map(|(n, (f, _))| (score(*f), Reverse(n)))
        .max()
        .filter(|(score, _)| *score > 0)
        .map(|(_, Reverse(n))| n)
}

impl<'a> Solver<'a> {
    fn new<'b>(
        played: &'a Played,
        said: impl Iterator<Item = &'b (usize, Answer)>,
        copies: &'a [bool; RAM / 256],
        stop: &'a dyn Fn() -> bool,
    ) -> Self {
        let play = &played.play;
        let (mut here, mut absent) = (Vec::new(), Vec::new());
        let mut looks = BTreeSet::new();
        for (n, answer) in said {
            let f = played.pictures[*n].0;
            match *answer {
                Answer::Here(x, y) => {
                    here.push((f, (i32::from(x), i32::from(y))));
                    looks.extend(look(played, f, (x, y)).iter().map(|s| s.kind()));
                }
                Answer::Absent => absent.push(f),
                Answer::Skipped => {}
            }
        }
        let mine = |f: usize| -> Option<(usize, Vec<Sprite>)> {
            let shot = &play.shots[f];
            let of = shot.sprites.iter().filter(|s| looks.contains(&s.kind()));
            let of: Vec<Sprite> = of.copied().collect();
            (shot.camera.is_some() && !of.is_empty()).then_some((f, of))
        };
        let all: Vec<_> = (play.first..play.shots.len()).filter_map(mine).collect();
        let every = (all.len() / SAMPLE).max(1);
        Self {
            sample: all.into_iter().step_by(every).collect(),
            played,
            play,
            stop,
            here,
            absent,
            looks,
            copies,
        }
    }

    /// The middle of a sprite in frame `f`.
    fn center(&self, f: usize, s: Sprite) -> (i32, i32) {
        let (x, y) = s.at();
        (x + 4, y + height(self.played, f) / 2)
    }

    /// What `from` says in frame `f`, on the screen.
    fn value(&self, f: usize, down: bool, from: Read) -> i32 {
        let shot = &self.play.shots[f];
        i32::from(read(&shot.ram, from)) - camera_for(shot, down, from)
    }

    /// The bytes that keep their distance from the clicks on one axis, and from the look
    /// over the recording, best first. `None`: stopped.
    fn held(&self, down: bool) -> Option<Vec<Held>> {
        let mut out: Vec<Held> = Vec::new();
        let mut had: BTreeSet<Vec<u8>> = BTreeSet::new();
        // The one that does not change comes first: of equals it is the simplest.
        let bytes = (0..RAM).filter(|at| !self.copies[at >> 8]);
        let reads = bytes.flat_map(|at| {
            (0..FORMS).flat_map(move |form| [false, true].map(|world| (at, form, world)))
        });
        for (i, from) in std::iter::once((0, FIXED, false)).chain(reads).enumerate() {
            if i % 1024 == 0 && (self.stop)() {
                return None;
            }
            let Some(offset) = self.distance(down, from) else {
                continue;
            };
            // Two that say the same all along are one.
            let says = |&(f, _): &(usize, Vec<Sprite>)| (self.value(f, down, from) + offset) as u8;
            if !had.insert(self.sample.iter().map(says).collect()) {
                continue;
            }
            let hits = self.hits(0, |f, at| {
                let to = self.value(f, down, from) + offset;
                Self::is_at(if down { at.1 } else { at.0 } - to, down)
            });
            out.push(Held { from, offset, hits });
        }
        out.sort_by_key(|h| (Reverse(h.hits), h.is_odd(), h.from));
        let fixed = out.iter().position(|h| h.from.1 == FIXED);
        if let Some(at) = fixed.filter(|at| *at >= KEPT.0) {
            // It is not one of many that are as good: nothing else stands for it.
            out.swap(at, KEPT.0 - 1);
        }
        out.truncate(KEPT.0);
        Some(out)
    }

    /// The one distance from what `from` says to every click.
    fn distance(&self, down: bool, from: Read) -> Option<i32> {
        let apart = |&(f, at): &(usize, (i32, i32))| {
            (if down { at.1 } else { at.0 }) - self.value(f, down, from)
        };
        let first = apart(self.here.first()?);
        let (mut low, mut high) = (0, 0);
        for click in &self.here[1..] {
            let d = wrap(apart(click) - first, 256);
            (low, high) = (low.min(d), high.max(d));
        }
        (high - low <= SLACK).then_some(first + low.midpoint(high))
    }

    const fn is_at(d: i32, down: bool) -> bool {
        wrap(d, 256).abs() <= if down { 16 } else { 12 }
    }

    /// Frames of the sample in which a sprite of the look is where `is_there` says, asked
    /// with the frame `later` in the sample.
    fn hits(&self, later: usize, is_there: impl Fn(usize, (i32, i32)) -> bool) -> usize {
        let n = self.sample.len();
        let hit = |i: &usize| {
            let (f, sprites) = &self.sample[*i];
            let told = self.sample[(i + later) % n].0;
            sprites.iter().any(|s| is_there(told, self.center(*f, *s)))
        };
        (0..n).filter(hit).count()
    }

    /// The rules that explain every answer, best first. `None`: stopped.
    fn fits(&self) -> Option<Vec<Fits>> {
        let n = self.sample.len();
        if self.here.len() < 3 || n < 20 {
            return Some(Vec::new());
        }
        let (xs, ys) = (self.held(false)?, self.held(true)?);
        let mut pairs: Vec<(usize, u8, Held, Held)> = Vec::new();
        for x in &xs {
            if (self.stop)() {
                return None;
            }
            for y in &ys {
                let there = |f: usize, at: (i32, i32)| {
                    Self::is_at(at.0 - self.value(f, false, x.from) - x.offset, false)
                        && Self::is_at(at.1 - self.value(f, true, y.from) - y.offset, true)
                };
                let hits = self.hits(0, there);
                let holds = if x.from.1 == FIXED && y.from.1 == FIXED {
                    // Always in one place on the screen, and the world goes by: at another
                    // time it is there too. It has to be there nearly always.
                    hits * 10 >= n * 9
                } else {
                    // The control: the same bytes read at another time.
                    let at = |later| self.hits(later, there);
                    let by_chance = at(n / 3) + at(n / 2) + at(n * 2 / 3);
                    hits * 10 >= n * 3 && (hits * 3).saturating_sub(by_chance) * 20 >= n * 3 * 3
                };
                if !holds {
                    continue;
                }
                let odd = u8::from(x.is_odd()) + u8::from(y.is_odd());
                pairs.push((hits, odd, *x, *y));
            }
        }
        pairs.sort_by_key(|p| (Reverse(p.0 * 50 / n), p.1, Reverse(p.0)));
        let mut out: Vec<Fits> = Vec::new();
        for (_, odd, x, y) in pairs.iter().take(KEPT.1) {
            if (self.stop)() {
                return None;
            }
            let Some(part) = self.part(x, y) else {
                continue;
            };
            let marks = search::marks(self.play, std::slice::from_ref(&part));
            let shown = self.played.visible(&marks);
            let shown = shown.iter().filter(|m| **m != 0).count();
            if shown >= FEWEST && self.explains(&marks) && self.wanders(&marks) {
                let of = |(f, all): &(usize, Vec<Sprite>)| {
                    let mine = all.iter().filter(|s| marks[*f] >> (s.slot & 63) & 1 == 1);
                    mine.count()
                };
                out.push(Fits {
                    drawn: self.sample.iter().map(of).sum(),
                    part,
                    marks: self.played.visible(&marks),
                    shown,
                    odd: *odd,
                });
            }
        }
        // The most of the character, and in the most frames. Give or take a hundredth the
        // simpler rule is the better one.
        let sprites = self
            .sample
            .iter()
            .map(|(_, s)| s.len())
            .sum::<usize>()
            .max(1);
        let all = self.play.shots.len().max(1);
        let part_of = |f: &Fits| f.drawn * 100 / sprites + f.shown * 100 / all;
        out.sort_by_key(|f| (Reverse(part_of(f) / 2), f.odd));
        Some(out)
    }

    /// Whether what `marks` draws is at every click, and nobody where nobody is. Blank
    /// sprites are nobody: the player cannot know of them, nor would a race show any.
    fn explains(&self, marks: &[u64]) -> bool {
        let marks = self.played.visible(marks);
        let is_there = |&(f, at): &(usize, (i32, i32))| {
            let sprites = &self.play.shots[f].sprites;
            search::outline(sprites, marks[f], height(self.played, f)).is_some_and(|r| {
                (r[0] - MARGIN..r[2] + MARGIN).contains(&at.0)
                    && (r[1] - MARGIN..r[3] + MARGIN).contains(&at.1)
            })
        };
        let is_nobody = |f: &usize| marks[*f] == 0;
        self.here.iter().all(is_there) && self.absent.iter().all(is_nobody)
    }

    /// Whether what is drawn goes about: a word that stands still is nobody.
    fn wanders(&self, marks: &[u64]) -> bool {
        let shots = self.play.shots.iter().zip(self.played.visible(marks));
        let at = shots.filter_map(|(s, m)| {
            // Where it begins, for which its height is nothing.
            let r = search::outline(&s.sprites, m, 8)?;
            let camera = s.camera.unwrap_or_default();
            Some([r[0] + camera.0, r[1] + camera.1])
        });
        let ends = at.map(|p| (p, p)).reduce(|(a, b), (c, d)| {
            let of = |i: usize| (a[i].min(c[i]), b[i].max(d[i]));
            let (x, y) = (of(0), of(1));
            ([x.0, y.0], [x.1, y.1])
        });
        ends.is_some_and(|(a, b)| (b[0] - a[0]).max(b[1] - a[1]) >= 24)
    }

    /// The rule of two bytes, with the sprites that are the character's.
    fn part(&self, x: &Held, y: &Held) -> Option<Part> {
        // The place a rule means is where its sprites begin, less 4
        // (`Sprite::is_near`): the middle one, over the recording.
        let bare = |f: usize| (self.value(f, false, x.from), self.value(f, true, y.from));
        let guess = (x.offset - 8, y.offset - 8);
        let (mut dx, mut dy) = (Vec::new(), Vec::new());
        for (f, sprites) in &self.sample {
            let at = bare(*f);
            let near = |s: &&Sprite| s.is_near((at.0 + guess.0, at.1 + guess.1));
            let mine = sprites.iter().filter(near).map(|s| s.at());
            let (xs, ys): (Vec<i32>, Vec<i32>) = mine.unzip();
            if let (Some(mx), Some(my)) = (median(xs), median(ys)) {
                dx.push(wrap(mx - 4 - at.0 - guess.0, 256));
                dy.push(wrap(my - 4 - at.1 - guess.1, 256));
            }
        }
        let offset = (guess.0 + median(dx)?, guess.1 + median(dy)?);
        let kinds = self.kinds(|f| {
            let at = bare(f);
            (at.0 + offset.0, at.1 + offset.1)
        });
        let part = Part {
            x: search::axis(x.from, offset.0),
            y: search::axis(y.from, offset.1),
            kinds,
        };
        part.kinds
            .values()
            .any(|m| *m == Mark::Certain)
            .then_some(part)
    }

    /// The kinds of sprite seen at `place` and hardly anywhere else. The ones that were
    /// clicked are certain, and so is another that is nowhere else and went about with the
    /// place: four clicks see four steps of a walk. The rest are poses, which only ever
    /// follow.
    fn kinds(&self, place: impl Fn(usize) -> (i32, i32)) -> BTreeMap<Kind, Mark> {
        #[derive(Default)]
        struct Seen {
            near: u32,
            all: u32,
            /// The box of the places in the world it was seen at.
            across: Option<(i32, i32)>,
            down: Option<(i32, i32)>,
        }
        let mut seen: BTreeMap<Kind, Seen> = BTreeMap::new();
        for (f, shot) in self.play.shots.iter().enumerate().skip(self.play.first) {
            if shot.camera.is_none() {
                continue;
            }
            let at = place(f);
            let camera = shot.camera.unwrap_or_default();
            for s in &shot.sprites {
                let of = seen.entry(s.kind()).or_default();
                of.all += 1;
                if s.is_near(at) {
                    of.near += 1;
                    let wider = |r: Option<(i32, i32)>, v: i32| {
                        r.map_or(Some((v, v)), |(a, b)| Some((a.min(v), b.max(v))))
                    };
                    of.across = wider(of.across, at.0 + camera.0);
                    of.down = wider(of.down, at.1 + camera.1);
                }
            }
        }
        let far = |r: Option<(i32, i32)>| r.map_or(0, |(a, b)| b - a);
        let mark = |(kind, s): (Kind, Seen)| {
            let mark = if self.looks.contains(&kind) {
                (s.near * 10 >= s.all * 7).then_some(Mark::Certain)
            } else if s.all < 3 || s.near * 10 < s.all * 8 {
                None
            } else if s.near * 20 >= s.all * 19 && far(s.across).max(far(s.down)) >= 16 {
                Some(Mark::Certain)
            } else {
                Some(Mark::Pose)
            };
            mark.map(|m| (kind, m, s.near))
        };
        search::most_telling(seen.into_iter().filter_map(mark))
    }
}

/// Somebody who points at the character, for tests and for `examples/finder_lab.rs`.
pub mod somebody {
    use super::{Answer, Marking, Next, Outcome, Part, solve};

    /// How it ended, and what it took.
    #[derive(Debug)]
    pub struct Ended {
        /// The last thing that was worked out; none if there were not enough frames.
        pub outcome: Option<Outcome>,
        /// Clicks, frames the character was not on, and frames left out.
        pub said: [usize; 3],
        /// Frames asked about beyond the first ones.
        pub more: usize,
    }

    /// Go through `marking` as the window does. `say` answers a frame of the play.
    pub fn answers(
        marking: &mut Marking,
        known: &[Part],
        mut say: impl FnMut(usize) -> Answer,
    ) -> Ended {
        let mut more = 0;
        let outcome = loop {
            let f = marking.asked().0 - marking.played().from;
            let next = marking
                .answer(say(f))
                .unwrap_or_else(|_| marking.answer(Answer::Skipped).unwrap_or(Next::End));
            match next {
                Next::Ask => continue,
                Next::End => break None,
                Next::Solve => {}
            }
            let outcome = solve(marking, known, &|| false);
            let Some(Outcome::Undecided(again) | Outcome::Doubtful(again)) = outcome else {
                break outcome;
            };
            more += 1;
            if !marking.ask_about(again) {
                break outcome;
            }
        };
        let count = |is: fn(&Answer) -> bool| marking.said().iter().filter(|(_, a)| is(a)).count();
        Ended {
            outcome,
            said: [
                count(|a| matches!(a, Answer::Here(..))),
                count(|a| *a == Answer::Absent),
                count(|a| *a == Answer::Skipped),
            ],
            more,
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::LazyLock;

    use rustynes_core::{Buttons, FrameInput, Nes};

    use super::super::GhostRun;
    use super::super::find::Task;
    use super::super::tests::rom;
    use super::somebody::{Ended, answers};
    use super::*;

    /// Fifteen seconds of going about the demo's room, all of it.
    fn walk() -> GhostRun {
        let nes = Nes::from_rom(&rom()).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        movie.frames = (0..900)
            .map(|f| {
                let mut input = FrameInput::default();
                input.p1 = match f / 40 % 9 {
                    0 | 1 | 5 => Buttons::RIGHT | Buttons::A,
                    2 => Buttons::DOWN | Buttons::A,
                    3 => Buttons::RIGHT | Buttons::UP,
                    4 => Buttons::LEFT | Buttons::A,
                    6 => Buttons::UP | Buttons::A,
                    7 => Buttons::LEFT | Buttons::DOWN | Buttons::A,
                    _ => Buttons::empty(),
                };
                input
            })
            .collect();
        GhostRun {
            movie: Arc::new(movie),
            record: None,
        }
    }

    /// The walk as the window has it played, on its thread.
    fn played() -> Arc<Played> {
        static PLAYED: LazyLock<Arc<Played>> = LazyLock::new(|| {
            let (woken, wake) = std::sync::mpsc::channel();
            let task = Task::to_mark(rom(), walk(), move || {
                let _ = woken.send(());
            });
            let task = task.expect("starts");
            wake.recv().expect("woken");
            Arc::new(task.collect().expect("over").expect("played"))
        });
        Arc::clone(&PLAYED)
    }

    /// The demo keeps its player in slots 4 to 7, and says so (`build.py`).
    const PLAYER: u64 = 0xF0;

    fn player_at(p: &Played, f: usize) -> Option<[i32; 4]> {
        search::outline(&p.play.shots[f].sprites, PLAYER, 8)
    }

    fn click(at: [i32; 4], by: (i32, i32)) -> Answer {
        let middle = (at[0].midpoint(at[2]) + by.0, at[1].midpoint(at[3]) + by.1);
        Answer::Here(middle.0.clamp(0, 255) as u8, middle.1.clamp(0, 239) as u8)
    }

    fn mark(say: impl FnMut(usize) -> Answer) -> (Marking, Ended) {
        let mut marking = Marking::new(played()).expect("a frame");
        let ended = answers(&mut marking, &[], say);
        (marking, ended)
    }

    #[track_caller]
    fn found(ended: &Ended) -> &Solution {
        match &ended.outcome {
            Some(Outcome::Found(s)) => s,
            other => panic!("{other:?} after {:?}", ended.said),
        }
    }

    /// Acceptance of plan row S2.6: the rule draws the player, all of it and nothing else,
    /// in every frame of the recording.
    #[track_caller]
    fn is_the_player(part: &Part) {
        let p = played();
        let marks = search::marks(&p.play, std::slice::from_ref(part));
        for (f, m) in marks.iter().enumerate().skip(p.play.first) {
            let on = player_at(&p, f).is_some() && p.play.shots[f].camera.is_some();
            assert_eq!(*m, if on { PLAYER } else { 0 }, "frame {f} of {part:?}");
        }
    }

    #[test]
    fn the_player_of_the_demo_is_marked() {
        let p = played();
        let say = |f| player_at(&p, f).map_or(Answer::Absent, |at| click(at, (0, 0)));
        let (marking, ended) = mark(say);
        let solution = found(&ended);
        is_the_player(&solution.part);
        assert!(
            solution.shown >= 98 && !solution.replaces,
            "{}",
            solution.shown
        );
        assert_eq!(solution.pictures.len(), super::super::find::PICTURES);
        assert!(marking.clicks().0 <= WANTED + 1, "{:?}", ended.said);
    }

    /// The rule that clicks in the middle of the player lead to, for the tests of races.
    pub(in crate::race) fn part_from_clicks() -> Part {
        static PART: LazyLock<Part> = LazyLock::new(|| {
            let p = played();
            let say = |f| player_at(&p, f).map_or(Answer::Absent, |at| click(at, (0, 0)));
            found(&mark(say).1).part.clone()
        });
        PART.clone()
    }

    /// Nobody clicks the very middle, nor the same spot twice.
    #[test]
    fn clicks_a_few_pixels_off_do_as_well() {
        let p = played();
        for seed in 1..=8u32 {
            let mut dice = seed.wrapping_mul(0x9E37_79B9);
            let mut off = || {
                dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (dice >> 16) as i32 % 15 - 7
            };
            let say = |f| player_at(&p, f).map_or(Answer::Absent, |at| click(at, (off(), off())));
            is_the_player(&found(&mark(say).1).part);
        }
    }

    /// A frame that is left out says nothing, and costs one more.
    #[test]
    fn a_skipped_frame_is_made_up_for() {
        let p = played();
        let mut n = 0;
        let (marking, ended) = mark(|f| {
            n += 1;
            match player_at(&p, f) {
                Some(at) if n % 2 == 0 => click(at, (2, 3)),
                _ => Answer::Skipped,
            }
        });
        is_the_player(&found(&ended).part);
        assert!(ended.said[2] >= 3 && marking.clicks().0 >= WANTED);
    }

    /// One click on the hazard, which goes about by itself: that frame is asked about
    /// again, and answered rightly the player is found. Answered wrongly every time there
    /// is no answer, never one that is not the player.
    #[test]
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn a_wrong_click_is_asked_about_again() {
        const HAZARD: u64 = 0b11;
        let p = played();
        let hazard = |f: usize| {
            let at = search::outline(&p.play.shots[f].sprites, HAZARD, 8);
            click(at.expect("there"), (0, 0))
        };
        let right = |f| player_at(&p, f).map_or(Answer::Absent, |at| click(at, (0, 0)));
        for wrong in 0..WANTED {
            let mut asked: Vec<usize> = Vec::new();
            let (_, ended) = mark(|f| {
                asked.push(f);
                let first = asked.iter().position(|a| *a == f);
                if first == Some(wrong) && asked.len() == wrong + 1 {
                    hazard(f)
                } else {
                    right(f)
                }
            });
            assert!(ended.more > 0, "click {wrong} was taken for a right one");
            assert_eq!(asked[WANTED], asked[wrong], "the one that is wrong");
            is_the_player(&found(&ended).part);

            let bad = asked[wrong];
            let (_, ended) = mark(|f| if f == bad { hazard(f) } else { right(f) });
            assert!(
                matches!(
                    ended.outcome,
                    Some(Outcome::Nothing | Outcome::Doubtful(_)) | None
                ),
                "{:?}",
                ended.outcome
            );
        }
    }

    /// "I am not on this frame" where the character is: no rule draws nobody there, and
    /// none that draws somebody is used.
    #[test]
    fn a_rule_never_contradicts_an_answer() {
        let p = played();
        let mut n = 0;
        let (marking, ended) = mark(|f| {
            n += 1;
            let at = player_at(&p, f).expect("there");
            if n == 2 {
                Answer::Absent
            } else {
                click(at, (0, 0))
            }
        });
        // The frame is asked about again, and then it is said to be there.
        assert!(ended.more > 0);
        is_the_player(&found(&ended).part);
        assert!(marking.said().iter().all(|(_, a)| *a != Answer::Absent));
        let mut absent = None;
        let (_, ended) = mark(|f| {
            let first = *absent.get_or_insert(f);
            let at = player_at(&p, f).expect("there");
            if f == first {
                Answer::Absent
            } else {
                click(at, (0, 0))
            }
        });
        assert!(!matches!(ended.outcome, Some(Outcome::Found(_))));
    }

    /// Where no sprite is there is nothing to be a ghost: the click is not taken, and the
    /// frame stays.
    #[test]
    fn a_click_on_nothing_is_not_taken() {
        let mut marking = Marking::new(played()).expect("a frame");
        let (before, _) = marking.asked();
        for corner in [(0, 0), (255, 239)] {
            let refused = marking.answer(Answer::Here(corner.0, corner.1));
            assert_eq!(refused, Err(crate::t!(MarkNoSprite)));
        }
        assert_eq!((marking.asked().0, marking.said().len()), (before, 0));
    }

    #[test]
    fn the_last_answer_can_be_taken_back() {
        let p = played();
        let mut marking = Marking::new(Arc::clone(&p)).expect("a frame");
        assert!(!marking.back());
        let first = marking.asked().0;
        let at = player_at(&p, first - p.from).expect("there");
        assert_eq!(marking.answer(click(at, (0, 0))), Ok(Next::Ask));
        assert_ne!(marking.asked().0, first);
        assert_eq!(marking.clicks().0, 1);
        assert!(marking.back());
        assert_eq!((marking.asked().0, marking.clicks().0), (first, 0));
    }

    /// The frames are of clearly different places, and the camera has moved.
    #[test]
    fn the_frames_differ() {
        let p = played();
        let say = |f| player_at(&p, f).map_or(Answer::Absent, |at| click(at, (0, 0)));
        let (marking, _) = mark(say);
        let shots: Vec<&Shot> = (marking.said().iter())
            .map(|(n, _)| &p.play.shots[p.pictures[*n].0])
            .collect();
        let range = |of: fn(&Shot) -> i32| {
            let all = shots.iter().map(|s| of(s));
            all.clone().max().expect("some") - all.min().expect("some")
        };
        assert!(range(|s| s.camera.expect("a playfield").0) >= 64);
        assert!(range(|s| i32::from(s.ram[0x12])) >= 48, "down");
    }

    /// Stopped, it has no answer, and does not go on to find one.
    #[test]
    fn a_stopped_solver_has_no_answer() {
        let p = played();
        let mut marking = Marking::new(Arc::clone(&p)).expect("a frame");
        while marking.clicks().0 < WANTED {
            let f = marking.asked().0 - p.from;
            let at = player_at(&p, f).expect("there");
            marking.answer(click(at, (0, 0))).expect("on it");
        }
        for after in [0, 1, 5, 30] {
            let asked = std::cell::Cell::new(0);
            let stop = || asked.replace(asked.get() + 1) >= after;
            assert!(solve(&marking, &[], &stop).is_none());
            assert_eq!(asked.get(), after + 1, "asked once more at most");
        }
    }

    /// What the map had stays beside the new rule where the two agree, and goes where they
    /// do not.
    #[test]
    fn an_earlier_answer_stays_unless_it_is_contradicted() {
        let p = played();
        let say = |f| player_at(&p, f).map_or(Answer::Absent, |at| click(at, (0, 0)));
        let (marking, ended) = mark(say);
        let mine = found(&ended).part.clone();
        let with = |known: &[Part]| match solve(&marking, known, &|| false) {
            Some(Outcome::Found(s)) => s.replaces,
            other => panic!("{other:?}"),
        };
        assert!(!with(&[]) && !with(std::slice::from_ref(&mine)));
        // The hazard, taken for the player: with both, nobody is sure and nobody is drawn.
        let hazard = |f: usize| search::outline(&p.play.shots[f].sprites, 0b11, 8);
        let kind = p.play.shots[100].sprites[0].kind();
        assert!(hazard(100).is_some());
        let other = Part {
            x: search::axis((0x17, 0, false), 0),
            y: search::axis((0, FIXED, false), i32::from(p.play.shots[100].sprites[0].y)),
            kinds: [(kind, Mark::Certain)].into(),
        };
        let marks = search::marks(&p.play, std::slice::from_ref(&other));
        assert!(marks.iter().filter(|m| **m == 0b11).count() > 300);
        assert!(with(&[other]));
    }

    /// Two bytes that say the same in every frame clicked, one of which stops half-way.
    /// The frame that is asked about is one in which they differ.
    fn two_ways() -> Played {
        let shot = |f: i32| {
            // About, across and down.
            let x = 100 + (f % 240 - 120).abs() / 2;
            let y = 60 + (f % 314 - 157).abs() / 2;
            let sprite = |slot: u8| Sprite {
                x: x as u8 + slot * 8,
                y: y as u8,
                tile: 1,
                attr: 0,
                slot,
            };
            let mut ram = vec![0u8; RAM].into_boxed_slice();
            ram[0x40] = if f < 420 { x as u8 } else { 0 };
            ram[0x41] = if f >= 180 { x as u8 } else { 0 };
            ram[0x50] = y as u8;
            Shot {
                camera: Some((0, 0)),
                sprites: vec![sprite(0), sprite(1)],
                ram,
            }
        };
        let picture: Arc<[u8]> = vec![0; 256 * 240 * 3].into();
        Played {
            play: Play {
                shots: (0..600).map(shot).collect(),
                first: 0,
                tests: Vec::new(),
            },
            from: 0,
            tall: vec![false; 600],
            seen: vec![0b11; 600],
            pictures: (0..60).map(|n| (n * 10, Arc::clone(&picture))).collect(),
        }
    }

    #[test]
    fn what_the_clicks_leave_open_is_asked() {
        let p = Arc::new(two_ways());
        let middle = |f: usize| {
            let s = p.play.shots[f].sprites[0];
            Answer::Here(s.x + 8, s.y + 4)
        };
        let clicked = |frames: &[usize]| Marking {
            said: frames.iter().map(|n| (*n, middle(n * 10))).collect(),
            ..Marking::new(Arc::clone(&p)).expect("a frame")
        };
        // All where both hold.
        let mut marking = clicked(&[19, 25, 31, 38]);
        let Some(Outcome::Undecided(n)) = solve(&marking, &[], &|| false) else {
            panic!("two rules")
        };
        assert!(!(18..42).contains(&n), "{n}: they do not differ there");
        assert!(marking.ask_about(n));
        assert_eq!(marking.asked().0, n * 10);
        assert_eq!(marking.answer(middle(n * 10)), Ok(Next::Solve));
        let Some(Outcome::Found(s)) = solve(&marking, &[], &|| false) else {
            panic!("one is left")
        };
        let at = if n < 18 { 0x40 } else { 0x41 };
        assert_eq!(s.part.x.source, player::Source::Byte(at));
        // Nobody is asked for ever.
        let mut marking = clicked(&[19, 25, 31, 38]);
        marking.more = MORE;
        assert!(!marking.ask_about(5) && !marking.ask_more());
        let last = solve(&marking, &[], &|| false);
        assert!(matches!(last, Some(Outcome::Found(_))), "the best of them");
    }

    /// After "No, mark another frame" a frame that is skipped leads to another one, and not
    /// back to what was refused: nothing has been said since. An answer does lead on.
    #[test]
    fn a_skip_after_a_no_shows_another_frame() {
        let p = played();
        let say = |f| player_at(&p, f).map_or(Answer::Absent, |at| click(at, (0, 0)));
        let (mut marking, ended) = mark(say);
        found(&ended);
        assert!(marking.ask_more());
        let mut seen = vec![marking.asked().0];
        for _ in 0..8 {
            assert_eq!(marking.answer(Answer::Skipped), Ok(Next::Ask));
            assert!(!seen.contains(&marking.asked().0), "each a new one");
            seen.push(marking.asked().0);
        }
        let f = marking.asked().0 - p.from;
        assert_eq!(marking.answer(say(f)), Ok(Next::Solve));
        // Back over the answer, the question is open again, and so after a skip.
        assert!(marking.back());
        assert_eq!(marking.answer(Answer::Skipped), Ok(Next::Ask));
        // With no frame left that is said.
        while marking.answer(Answer::Skipped) == Ok(Next::Ask) {}
        assert_eq!(marking.answer(Answer::Skipped), Ok(Next::End));
    }

    /// A skipped frame that was to tell two rules apart leads to another that does.
    #[test]
    fn a_skip_of_a_deciding_frame_asks_about_another() {
        let p = Arc::new(two_ways());
        let middle = |f: usize| {
            let s = p.play.shots[f].sprites[0];
            Answer::Here(s.x + 8, s.y + 4)
        };
        let mut marking = Marking {
            said: [19, 25, 31, 38].map(|n| (n, middle(n * 10))).into(),
            ..Marking::new(Arc::clone(&p)).expect("a frame")
        };
        let mut asked = Vec::new();
        for _ in 0..MORE {
            let Some(Outcome::Undecided(n)) = solve(&marking, &[], &|| false) else {
                panic!("two rules, after {asked:?}")
            };
            assert!(!asked.contains(&n) && !(18..42).contains(&n));
            asked.push(n);
            assert!(marking.ask_about(n));
            assert_eq!(marking.answer(Answer::Skipped), Ok(Next::Solve));
        }
        let last = solve(&marking, &[], &|| false);
        assert!(matches!(last, Some(Outcome::Found(_))), "the best of them");
    }

    /// Back to the first frame after a click was asked about again: as many are wanted as at
    /// first.
    #[test]
    fn going_back_wants_as_many_clicks_as_before() {
        let p = played();
        let say = |f| player_at(&p, f).map_or(Answer::Absent, |at| click(at, (0, 0)));
        let (mut marking, _) = mark(say);
        let first = marking.said()[0].0;
        assert!(marking.ask_about(first));
        assert_eq!(marking.clicks(), (3, 3));
        while marking.back() {}
        assert_eq!(marking.clicks(), (0, WANTED));
    }

    /// Blank sprites beside the character are no part of it.
    #[test]
    fn what_cannot_be_seen_is_no_part_of_the_look() {
        let mut p = two_ways();
        let s = p.play.shots[100].sprites[1];
        for (tile, slot, x) in [(7, 2, s.x + 8), (8, 3, s.x)] {
            let y = if slot == 3 { s.y + 8 } else { s.y };
            p.play.shots[100].sprites.push(Sprite {
                x,
                y,
                tile,
                slot,
                ..s
            });
        }
        let tiles = |p: &Played| -> BTreeSet<u8> {
            look(p, 100, (s.x, s.y)).iter().map(|s| s.tile).collect()
        };
        assert_eq!(tiles(&p), [1].into(), "slots 2 and 3 draw nothing");
        p.seen[100] = 0b1111;
        assert_eq!(tiles(&p), [1, 7, 8].into());
    }

    /// What is shown before a yes is what the yes keeps: with the part the map had.
    #[test]
    fn the_preview_is_of_the_whole_map() {
        let p = Arc::new(two_ways());
        let part = |at| Part {
            x: search::axis((at, 0, false), 0),
            y: search::axis((0x50, 0, false), 0),
            kinds: [(p.play.shots[0].sprites[0].kind(), Mark::Certain)].into(),
        };
        // It holds from frame 180 on, the one that is clicked up to 420.
        let known = [part(0x41)];
        let marking = Marking {
            said: [2, 8, 14, 20]
                .map(|n| {
                    let s = p.play.shots[n * 10].sprites[0];
                    (n, Answer::Here(s.x + 8, s.y + 4))
                })
                .into(),
            ..Marking::new(Arc::clone(&p)).expect("a frame")
        };
        let of = |known: &[Part]| match solve(&marking, known, &|| false) {
            Some(Outcome::Found(s)) => s,
            other => panic!("{other:?}"),
        };
        let (alone, both) = (of(&[]), of(&known));
        assert!(!both.replaces && alone.part == both.part);
        assert_eq!((alone.shown, both.shown), (70, 100));
        assert!(both.pictures.iter().any(|p| p.frame >= 420));
        assert!(alone.pictures.iter().all(|p| p.frame < 420));
    }

    /// `n` parts that each mean another place, and draw nobody.
    fn nobody(n: u16) -> impl Iterator<Item = Part> {
        (0..n).map(|i| Part {
            x: search::axis((0x100 + usize::from(i), 0, false), 0),
            y: search::axis((0x200, 0, false), 0),
            kinds: [(
                Kind {
                    tile: 99,
                    palette: 0,
                },
                Mark::Certain,
            )]
            .into(),
        })
    }

    /// A map with no room is not one that the clicks contradict: nothing takes its place.
    /// One that they do contradict is replaced, full or not.
    #[test]
    fn a_full_map_is_not_replaced() {
        let p = Arc::new(two_ways());
        let look = p.play.shots[0].sprites[0].kind();
        let held = Part {
            x: search::axis((0x41, 0, false), 0),
            y: search::axis((0x50, 0, false), 0),
            kinds: [(look, Mark::Certain)].into(),
        };
        let max = player::MAX_PARTS as u16;
        let with = |known: &[Part], absent: Option<usize>| {
            let here = [2, 8, 14, 20].map(|n| {
                let s = p.play.shots[n * 10].sprites[0];
                (n, Answer::Here(s.x + 8, s.y + 4))
            });
            let absent = absent.map(|n| (n, Answer::Absent));
            let marking = Marking {
                said: here.into_iter().chain(absent).collect(),
                ..Marking::new(Arc::clone(&p)).expect("a frame")
            };
            solve(&marking, known, &|| false)
        };
        let map = |n: u16| {
            std::iter::once(held.clone())
                .chain(nobody(n - 1))
                .collect::<Vec<_>>()
        };
        let replaces = |o: Option<Outcome>| match o {
            Some(Outcome::Found(s)) => s.replaces,
            other => panic!("{other:?}"),
        };
        assert!(!replaces(with(&map(max - 1), None)), "there is room");
        assert_eq!(with(&map(max), None), Some(Outcome::Full));
        // The map draws somebody in frame 450, where the player says they are not.
        assert!(replaces(with(&map(max - 1), Some(45))));
        assert!(replaces(with(&map(max), Some(45))));
    }

    /// A rule that draws only what cannot be seen is at no click, and goes nowhere.
    #[test]
    fn a_rule_of_blank_sprites_explains_nothing() {
        let mut p = two_ways();
        // The second sprite is blank throughout.
        p.seen = vec![0b01; 600];
        let copies = [false; RAM / 256];
        let s = p.play.shots[0].sprites[1];
        let said = [(0, Answer::Here(s.x, s.y + 4))];
        let solver = Solver::new(&p, said.iter(), &copies, &|| false);
        assert!(solver.explains(&[0b01; 600]) && solver.wanders(&[0b01; 600]));
        assert!(!solver.explains(&[0b10; 600]));
        assert!(!solver.wanders(&[0b10; 600]));
    }

    /// A wrong "not on this frame" beside three clicks is asked about again: without it
    /// there are still three.
    #[test]
    fn a_wrong_absence_beside_three_clicks_is_found() {
        let p = Arc::new(two_ways());
        let here = [19, 25, 31].map(|n| {
            let s = p.play.shots[n * 10].sprites[0];
            (n, Answer::Here(s.x + 8, s.y + 4))
        });
        let mut marking = Marking {
            said: here.into_iter().chain([(35, Answer::Absent)]).collect(),
            ..Marking::new(Arc::clone(&p)).expect("a frame")
        };
        assert_eq!(solve(&marking, &[], &|| false), Some(Outcome::Doubtful(35)));
        // Once enough was asked it could not be asked about.
        marking.more = MORE;
        assert_eq!(solve(&marking, &[], &|| false), Some(Outcome::Nothing));
    }

    /// A full map with somebody else in it is contradicted by the clicks alone: where two
    /// parts see somebody at different places a race draws nobody, and so not at the click.
    #[test]
    fn a_full_map_of_somebody_else_is_replaced() {
        let mut p = two_ways();
        for (shot, seen) in p.play.shots.iter_mut().zip(&mut p.seen) {
            let mut ram = shot.ram.to_vec();
            (ram[0x60], ram[0x61]) = (200, 200);
            shot.ram = ram.into();
            let slot = 5;
            *seen |= 1 << slot;
            shot.sprites.push(Sprite {
                x: 200,
                y: 200,
                tile: 5,
                attr: 0,
                slot,
            });
        }
        let p = Arc::new(p);
        let marking = Marking {
            said: [2, 8, 14, 20]
                .map(|n| {
                    let s = p.play.shots[n * 10].sprites[0];
                    (n, Answer::Here(s.x + 8, s.y + 4))
                })
                .into(),
            ..Marking::new(Arc::clone(&p)).expect("a frame")
        };
        let of = |known: &[Part]| solve(&marking, known, &|| false);
        let enemy = Part {
            x: search::axis((0x60, 0, false), 0),
            y: search::axis((0x61, 0, false), 0),
            kinds: [(
                Kind {
                    tile: 5,
                    palette: 0,
                },
                Mark::Certain,
            )]
            .into(),
        };
        let max = player::MAX_PARTS as u16;
        for parts in [1, max] {
            let known: Vec<Part> = std::iter::once(enemy.clone())
                .chain(nobody(parts - 1))
                .collect();
            let Some(Outcome::Found(s)) = of(&known) else {
                panic!("{parts} parts: {:?}", of(&known))
            };
            assert!(s.replaces, "{parts} parts");
        }
        // The other way to have no room: the part for this place has all the kinds it can.
        let Some(Outcome::Found(alone)) = of(&[]) else {
            panic!("alone")
        };
        let many = (0..player::MAX_KINDS).map(|n| Kind {
            tile: n as u8,
            palette: 3 - (n / 256) as u8,
        });
        let known = Part {
            kinds: many.map(|k| (k, Mark::Pose)).collect(),
            ..alone.part
        };
        assert_eq!(known.kinds.len(), player::MAX_KINDS);
        assert_eq!(of(&[known]), Some(Outcome::Full));
    }
}
