// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding the player in a recording: the reasoning, with no console in it
//! (ADR 0058). [`super::find`] plays the recording and shows the result.
//!
//! # What it is given
//!
//! A [`Play`]: for every frame of a stretch of a recording the work RAM, the
//! sprites and the scroll, and at many points of it a [`Test`]: six short futures
//! of that moment, the same but for the one button held (right, left, up, down,
//! A, none).
//!
//! # What it looks for
//!
//! The player is what goes the way it is steered. In order:
//!
//! 1. Kinds of sprite that are in the same place whichever button was held, a
//!    status bar or an enemy that minds its own business, are set aside.
//! 2. RAM bytes that go the way that was held, time after time, and hardly ever the
//!    other way, are candidates for the player's X and Y. A byte that holds a place
//!    on the screen is judged with the camera added: a player the camera follows
//!    stands still on the screen and moves in the world.
//! 3. A pair of them is a place if a sprite is nearly always at one same distance
//!    from it, and clearly more often than from the same bytes read at another time.
//! 4. The sprites are the second witness. In each test those near the place must
//!    themselves have gone as far as the memory says, over a good part of the screen,
//!    and on the screen as well as in the world. A word drawn over a moving
//!    background fails that.
//! 5. The best pair is a [`Part`] of the rule. Tests around the ones it explains are
//!    put aside, and the search goes on in what is left: a map screen or a vehicle
//!    is another part.
//!
//! # What it cannot do
//!
//! An enemy that follows the player also goes where the player is steered, and no
//! test of this kind tells the two apart. On 40 games it had not seen it found the
//! player in 16 to 18 and marked a word in one (`docs/ghost-racing.md`). So it
//! only suggests: [`Found`] is a list, best first, and nothing of it is used until
//! the player has said yes.
//!
//! # The same answer every time
//!
//! Nothing here is random, timed or shared, and every collection is ordered, so one
//! recording has one answer on every machine. The work is bounded by the caller's
//! [`Play`]. `stop` is asked between pieces of a small fraction of a frame's work.
#![allow(
    clippy::cast_precision_loss, // counts far below 2^24
    clippy::suboptimal_flops // a fused step would round differently by machine
)]

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use super::player::{Axis, Follower, Kind, MAX_KINDS, Mark, Part, Source, Sprite, TURN, wrap};

/// Bytes of work RAM.
pub const RAM: usize = 0x800;
/// Ways to read a coordinate at one address: the byte, and eight bits of the word
/// that starts there, in either order of its bytes and with four sizes of fraction.
pub(super) const FORMS: u8 = 9;
/// "No byte": the coordinate does not change.
pub(super) const FIXED: u8 = u8::MAX;
/// The futures of a test, as (toward higher coordinates, toward lower): right and
/// left, down and up, nothing and A (a jump goes up).
const ACROSS: (usize, usize) = (0, 1);
const DOWN: (usize, usize) = (3, 2);
const JUMP: (usize, usize) = (5, 4);
/// Frames on each side of a test in which the byte it steered is looked at.
const NEAR_TEST: usize = 20;
/// Frames on each side of a test that it vouches for the place in.
const VOUCHED: usize = 80;
/// Tests within this many frames of one that is explained are of the same scene.
const SCENE: usize = 160;
/// Frames after the player was last seen in which its place is still its place.
const LINGER: usize = 240;
/// Parts looked for.
const ROUNDS: usize = 3;
/// Other answers offered for one part.
const RIVALS: usize = 2;
/// The fewest tests that say something about anything.
pub const MIN_TESTS: usize = 8;

/// What is known of one frame.
#[derive(Clone, Debug)]
pub struct Shot {
    /// Where its camera was, if it had a playfield: the scroll, followed from frame to
    /// frame over the seams it has (`player::Way`).
    pub camera: Option<(i32, i32)>,
    /// The sprites on the screen.
    pub sprites: Vec<Sprite>,
    /// Work RAM as the frame began ([`RAM`] bytes).
    pub ram: Box<[u8]>,
}

/// Six futures of one moment: the last frame of each, after holding right, left, up,
/// down, A and nothing.
#[derive(Clone, Debug)]
pub struct Test {
    /// The frame of [`Play::shots`] they begin at.
    pub at: usize,
    /// How each ended.
    pub ends: [Shot; 6],
}

/// A stretch of a recording.
#[derive(Clone, Debug, Default)]
pub struct Play {
    /// Every frame.
    pub shots: Vec<Shot>,
    /// The first frame the player may be marked in. A few before it are there for the
    /// first test to look back at.
    pub first: usize,
    /// The tests, in order.
    pub tests: Vec<Test>,
}

/// One answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The rule.
    pub part: Part,
    /// Which part of the game it is for: answers with one number are rivals, of which
    /// at most one is right.
    pub round: usize,
    /// The sprites it marks in each frame, as a bit per OAM slot, using only that
    /// frame and those before it: what a race would draw.
    pub marks: Vec<u64>,
}

impl Play {
    /// Take the cameras of the tests' ends, which are as [`super::camera`] sees them, to
    /// where the followed camera of the frame they begin at makes them.
    pub(super) fn follow_ends(&mut self) {
        for test in &mut self.tests {
            let Some(from) = self.shots.get(test.at).and_then(|s| s.camera) else {
                continue;
            };
            for end in &mut test.ends {
                end.camera = end.camera.map(|c| {
                    (
                        from.0 + wrap(c.0 - from.0, TURN.0),
                        from.1 + wrap(c.1 - from.1, TURN.1),
                    )
                });
            }
        }
    }

    /// Whether it is what the search reads: whole RAM in every shot, sprites of the 64
    /// slots, and tests and a first frame that are there. [`super::find`] makes no other;
    /// a [`Play`] from anywhere else is asked first.
    #[must_use]
    pub fn is_sound(&self) -> bool {
        let ends = self.tests.iter().flat_map(|t| &t.ends);
        self.first <= self.shots.len()
            && self.tests.iter().all(|t| t.at < self.shots.len())
            && (self.shots.iter().chain(ends))
                .all(|s| s.ram.len() == RAM && s.sprites.iter().all(|q| q.slot < 64))
    }
}

/// Search `play`. `None` when `stop` said so. In one that is not sound
/// ([`Play::is_sound`]) nobody is found.
///
/// The answers come in the order to offer them: for each part of the game the best
/// one, then its rivals.
#[must_use]
pub fn search(play: &Play, stop: &dyn Fn() -> bool) -> Option<Vec<Found>> {
    if !play.is_sound() {
        return Some(Vec::new());
    }
    Search::new(play, stop).run()
}

/// A way to read a coordinate: address, form, and whether it is a place in the world.
pub(super) type Read = (usize, u8, bool);

/// The byte as it is, or eight bits of the word at `at`.
pub(super) fn read(ram: &[u8], (at, form, _): Read) -> u8 {
    match form {
        FIXED => 0,
        0 => ram[at],
        _ => {
            let (lo, hi) = word_at(at, form);
            (u16::from_le_bytes([ram[lo], ram[hi]]) >> fraction(form)) as u8
        }
    }
}

/// The addresses of the low and the high byte: odd forms have the low one first.
/// After $07FF comes $0000, as on the console: work RAM is there again from $0800.
const fn word_at(at: usize, form: u8) -> (usize, usize) {
    let next = (at + 1) % RAM;
    if form % 2 == 1 {
        (at, next)
    } else {
        (next, at)
    }
}

/// The bits below the eight.
fn fraction(form: u8) -> u8 {
    [4, 3, 5, 6][usize::from((form - 1) / 2)]
}

/// [`Read`] as the map has it, with the offset the sprites are at.
pub(super) fn axis(from: Read, offset: i32) -> Axis {
    let (at, form, world) = from;
    let source = match form {
        FIXED => Source::Fixed,
        0 => Source::Byte(at as u16),
        _ => {
            let (lo, hi) = word_at(at, form);
            Source::Word {
                lo: lo as u16,
                hi: hi as u16,
                shift: fraction(form),
            }
        }
    };
    Axis {
        source,
        world,
        offset: offset as u8,
    }
}

/// The camera on one axis, or 0 with no playfield.
///
/// A test one of whose futures has gone dark is thus read as if its camera were at 0.
/// Leaving such tests out was tried: over 136 recorded games it changed the rule in
/// three and the marks in one, and was not shown to be better. What was measured
/// (`docs/ghost-racing.md`) was measured with this.
fn camera(shot: &Shot, down: bool) -> i32 {
    shot.camera.map_or(0, |c| if down { c.1 } else { c.0 })
}

/// How far the camera of `a` is from that of `b` on one axis. The difference is taken
/// round the scroll's own turn, which is 480 pixels down, before anybody compares it
/// with a byte.
fn camera_apart(a: &Shot, b: &Shot, down: bool) -> i32 {
    let turn = if down { TURN.1 } else { TURN.0 };
    wrap(camera(a, down) - camera(b, down), turn)
}

/// The camera as far as `from` needs it.
pub(super) fn camera_for(shot: &Shot, down: bool, from: Read) -> i32 {
    if from.2 { camera(shot, down) } else { 0 }
}

/// Two bytes that may be the player's place.
#[derive(Clone, Copy, Debug)]
struct Pair {
    x: Read,
    y: Read,
    /// From the bytes to the sprites.
    offset: (i32, i32),
    score: f32,
}

/// What the sprites said to a [`Pair`].
struct Witness {
    rank: f32,
    /// The kinds of sprite near the place and nowhere else.
    kinds: BTreeSet<Kind>,
    /// The tests they answered.
    tests: Vec<usize>,
}

/// A candidate byte, and in how many more tests it went the right way than the wrong.
type Steered = (Read, u32);

struct Search<'a> {
    play: &'a Play,
    stop: &'a dyn Fn() -> bool,
    /// The sprites that mind the buttons, for each frame.
    lively: Vec<Vec<Sprite>>,
    /// The same for each test's ends.
    ends: Vec<[Vec<Sprite>; 6]>,
    /// Kinds the buttons were seen to move.
    moved: BTreeSet<Kind>,
    /// Pages of RAM that are the game's own copy of the sprite table.
    copies: [bool; RAM / 256],
    /// Tests nothing explains yet.
    live: Vec<usize>,
    /// Frames an earlier part has.
    taken: Vec<bool>,
}

impl<'a> Search<'a> {
    fn new(play: &'a Play, stop: &'a dyn Fn() -> bool) -> Self {
        let (dull, moved) = kinds_by_test(&play.tests);
        let keep = |s: &Shot| -> Vec<Sprite> {
            let lively = s.sprites.iter().filter(|q| !dull.contains(&q.kind()));
            lively.copied().collect()
        };
        let lively: Vec<_> = play.shots.iter().map(keep).collect();
        Self {
            ends: play
                .tests
                .iter()
                .map(|t| t.ends.each_ref().map(keep))
                .collect(),
            copies: table_copies(play, &lively),
            lively,
            moved,
            live: (0..play.tests.len()).collect(),
            taken: vec![false; play.shots.len()],
            play,
            stop,
        }
    }

    fn run(mut self) -> Option<Vec<Found>> {
        let mut found: Vec<Found> = Vec::new();
        for round in 0..ROUNDS {
            if (self.stop)() {
                return None;
            }
            if self.live.len() < MIN_TESTS {
                break;
            }
            let (xs, ys) = (self.steered(false), self.steered(true));
            // Only the fixed one on both sides: nothing was steered.
            if xs.len() < 2 && ys.len() < 2 {
                break;
            }
            let play = self.frames_steered(&xs, &ys);
            if play.len() < 120 {
                break;
            }
            let sample: Vec<usize> = (play.iter().copied())
                .step_by((play.len() / 240).max(1))
                .collect();
            let pairs = self.pairs(&xs, &ys, &sample)?;
            let mut stand: Vec<(Pair, Witness)> = Vec::new();
            for pair in pairs {
                if (self.stop)() {
                    return None;
                }
                stand.extend(self.witness(&pair, &play, &sample).map(|w| (pair, w)));
            }
            // Stable: of equals the one with the better score stays first.
            stand.sort_by(|a, b| b.1.rank.total_cmp(&a.1.rank));
            let Some((best, witness)) = stand.first() else {
                break;
            };
            let first = found.len();
            found.push(self.found(best, witness, round));
            for (pair, witness) in &stand[1..] {
                if found.len() - first > RIVALS {
                    break;
                }
                if (self.stop)() {
                    return None;
                }
                let rival = self.found(pair, witness, round);
                if found[first..]
                    .iter()
                    .all(|f| self.is_somebody_else(f, &rival))
                {
                    found.push(rival);
                }
            }
            self.take(best, witness);
        }
        Some(found)
    }

    /// How far apart the two futures `ends` of test `t` left what `from` reads, in the
    /// world: positive toward higher coordinates.
    fn went(&self, t: usize, from: Read, down: bool, ends: (usize, usize)) -> i32 {
        let ends = (
            &self.play.tests[t].ends[ends.0],
            &self.play.tests[t].ends[ends.1],
        );
        let d = read(&ends.0.ram, from).wrapping_sub(read(&ends.1.ram, from)) as i8;
        if from.2 {
            return i32::from(d);
        }
        wrap(i32::from(d) + camera_apart(ends.0, ends.1, down), 256)
    }

    /// The bytes that go the way they are steered, on one axis, best first, with the
    /// axis that does not change at the end.
    fn steered(&self, down: bool) -> Vec<Steered> {
        let mut out = if down {
            let mut v = self.steered_by(true, DOWN);
            for jumped in self.steered_by(true, JUMP) {
                if !v.iter().any(|s| s.0 == jumped.0) {
                    v.push(jumped);
                }
            }
            v
        } else {
            self.steered_by(false, ACROSS)
        };
        out.push(((0, FIXED, false), 0));
        out
    }

    fn steered_by(&self, down: bool, ends: (usize, usize)) -> Vec<Steered> {
        let mut out: Vec<Steered> = Vec::new();
        for at in (0..RAM).filter(|at| !self.copies[at >> 8]) {
            for form in 0..FORMS {
                let answers = |&&t: &&usize| {
                    let ram = |e: usize| read(&self.play.tests[t].ends[e].ram, (at, form, false));
                    [ACROSS, DOWN, JUMP].iter().any(|&(a, b)| ram(a) != ram(b))
                };
                // In how many tests any button made a difference to it.
                if self.live.iter().filter(answers).count() < 4 {
                    continue;
                }
                for world in [false, true] {
                    let from = (at, form, world);
                    let (mut with, mut against) = (0u32, 0u32);
                    for &t in &self.live {
                        match self.went(t, from, down, ends).signum() {
                            1 => with += 1,
                            -1 => against += 1,
                            _ => {}
                        }
                    }
                    if with >= 6 && with >= 4 * against {
                        out.push((from, with - against));
                    }
                }
            }
        }
        out.sort_by_key(|&((at, form, world), n)| (Reverse(n), form, at, world));
        // A byte that did as one already kept in every test, and is at the same
        // distance from it in the play, is a copy of it.
        let mut had: BTreeSet<Vec<i16>> = BTreeSet::new();
        let shot = |t: &usize| &self.play.shots[self.play.tests[*t].at];
        out.retain(|&(from, _)| {
            let start = read(&shot(&self.live[0]).ram, from);
            let went = |t: &usize| self.went(*t, from, down, ends) as i16;
            let mut sign: Vec<i16> = self.live.iter().map(went).collect();
            let place = |t: &usize| i16::from(read(&shot(t).ram, from).wrapping_sub(start));
            sign.extend(self.live.iter().map(place));
            sign.push(i16::from(from.2));
            had.insert(sign)
        });
        out.truncate(220);
        out
    }

    /// The frames near a test that steered one of the best bytes, that have a
    /// playfield and sprites and no part yet.
    fn frames_steered(&self, xs: &[Steered], ys: &[Steered]) -> Vec<usize> {
        let frames = self.play.shots.len();
        let any = |t: usize, of: &[Steered], down, ends| {
            (of.iter().take(12)).any(|&(from, _)| self.went(t, from, down, ends) > 0)
        };
        let mut near = vec![false; frames];
        for &t in &self.live {
            let down = || any(t, ys, true, DOWN) || any(t, ys, true, JUMP);
            if any(t, xs, false, ACROSS) || (xs.len() < 2 && down()) {
                let at = self.play.tests[t].at;
                let to = (at + NEAR_TEST).min(frames);
                near[at.saturating_sub(NEAR_TEST).min(to)..to].fill(true);
            }
        }
        let shots = &self.play.shots;
        (0..frames)
            .filter(|&f| {
                near[f] && !self.taken[f] && shots[f].camera.is_some() && !self.lively[f].is_empty()
            })
            .collect()
    }

    /// The place `x` and `y` hold in frame `f`, on the screen, before any offset.
    fn bare_place(&self, f: usize, x: Read, y: Read) -> (i32, i32) {
        let s = &self.play.shots[f];
        (
            i32::from(read(&s.ram, x)) - camera_for(s, false, x),
            i32::from(read(&s.ram, y)) - camera_for(s, true, y),
        )
    }

    /// The pairs a sprite keeps its distance from, best first. `None`: stopped.
    ///
    /// Distances are counted in cells of 16 by 16 that overlap by half, so that a
    /// distance is never cut in two by an edge.
    fn pairs(&self, xs: &[Steered], ys: &[Steered], sample: &[usize]) -> Option<Vec<Pair>> {
        const CELLS: usize = 32;
        let of = |n: usize| n as f32 / sample.len() as f32;
        // The cell of 8 by 8 a sprite is in, counted from a place.
        let cell = |q: &Sprite, p: (i32, i32)| {
            let (x, y) = q.at();
            let eighth = |d: i32| ((d & 255) >> 3) as usize;
            (eighth(x - p.0), eighth(y - p.1))
        };
        let mut out: Vec<Pair> = Vec::new();
        for &(x, with_x) in xs {
            for &(y, with_y) in ys {
                if (self.stop)() {
                    return None;
                }
                if x.1 == FIXED && y.1 == FIXED {
                    continue;
                }
                let mut votes = [0u16; CELLS * CELLS];
                let mut last = [usize::MAX; CELLS * CELLS];
                for (i, &f) in sample.iter().enumerate() {
                    let p = self.bare_place(f, x, y);
                    for q in &self.lively[f] {
                        let (cx, cy) = cell(q, p);
                        for (dx, dy) in [
                            (0, 0),
                            (CELLS - 1, 0),
                            (0, CELLS - 1),
                            (CELLS - 1, CELLS - 1),
                        ] {
                            let c = (cy + dy) % CELLS * CELLS + (cx + dx) % CELLS;
                            if last[c] != i {
                                last[c] = i;
                                votes[c] += 1;
                            }
                        }
                    }
                }
                let best = votes
                    .iter()
                    .enumerate()
                    .max_by_key(|&(c, v)| (*v, Reverse(c)));
                let (best, votes) = best.map_or((0, 0), |(c, v)| (c, usize::from(*v)));
                if votes * 100 < sample.len() * 25 {
                    continue;
                }
                let (bx, by) = (best % CELLS, best / CELLS);
                // The control: the same bytes read at another time. A byte that hardly
                // moves, and a screen full of sprites, do as well there.
                let at_another_time = |later: usize| {
                    let hit = |i: usize| {
                        let p = self.bare_place(sample[(i + later) % sample.len()], x, y);
                        self.lively[sample[i]].iter().any(|q| {
                            let (cx, cy) = cell(q, p);
                            (cx + CELLS - bx) % CELLS <= 1 && (cy + CELLS - by) % CELLS <= 1
                        })
                    };
                    (0..sample.len()).filter(|&i| hit(i)).count()
                };
                let n = sample.len();
                let by_chance =
                    at_another_time(n / 3) + at_another_time(n / 2) + at_another_time(n * 2 / 3);
                if of(votes) < by_chance as f32 / (3 * n) as f32 + 0.20 {
                    continue;
                }
                let odd = u8::from(x.1 != 0) + u8::from(y.1 != 0);
                let score = of(votes) + (with_x + with_y) as f32 / (self.live.len() as f32 * 40.0)
                    - f32::from(odd) * 0.01;
                out.push(Pair {
                    x,
                    y,
                    offset: (bx as i32 * 8, by as i32 * 8),
                    score,
                });
            }
        }
        out.sort_by(|a, b| b.score.total_cmp(&a.score));
        // Not all of one byte: a hundred that hardly move would crowd out the one
        // that does.
        let (mut of_x, mut of_y) = (BTreeMap::new(), BTreeMap::new());
        let mut kept = 0;
        out.retain(|p| {
            let x: &mut u32 = of_x.entry(p.x).or_default();
            let y: &mut u32 = of_y.entry(p.y).or_default();
            let keep = *x < 8 && *y < 8 && kept < 400;
            if keep {
                *x += 1;
                *y += 1;
                kept += 1;
            }
            keep
        });
        Some(out)
    }

    /// The pair's place in `shot`, on the screen.
    fn place(shot: &Shot, pair: &Pair) -> (i32, i32) {
        let x = i32::from(read(&shot.ram, pair.x)) - camera_for(shot, false, pair.x);
        let y = i32::from(read(&shot.ram, pair.y)) - camera_for(shot, true, pair.y);
        ((x + pair.offset.0) & 255, (y + pair.offset.1) & 255)
    }

    /// The middle of the sprites of `kinds` near the pair's place, on the screen.
    fn middle(
        shot: &Shot,
        sprites: &[Sprite],
        pair: &Pair,
        kinds: &BTreeSet<Kind>,
    ) -> Option<(i32, i32)> {
        let place = Self::place(shot, pair);
        let (mut xs, mut ys): (Vec<i32>, Vec<i32>) = sprites
            .iter()
            .filter(|q| q.is_near(place) && kinds.contains(&q.kind()))
            .map(|q| q.at())
            .unzip();
        let median = |v: &mut Vec<i32>| {
            v.sort_unstable();
            v.get(v.len() / 2).copied()
        };
        Some((median(&mut xs)?, median(&mut ys)?))
    }

    /// Whether the sprites agree with the pair: `None` if not.
    #[allow(clippy::too_many_lines)] // one question after another about one pair
    fn witness(&self, pair: &Pair, play: &[usize], sample: &[usize]) -> Option<Witness> {
        let shots = &self.play.shots;
        // The player's kinds of sprite are seen there and nowhere else.
        let mut seen: BTreeMap<Kind, (u32, u32)> = BTreeMap::new();
        for &f in play {
            let place = Self::place(&shots[f], pair);
            for q in &self.lively[f] {
                let (near, all) = seen.entry(q.kind()).or_default();
                *all += 1;
                *near += u32::from(q.is_near(place));
            }
        }
        seen.retain(|_, &mut (near, all)| all >= 3 && near * 10 >= all * 7);
        let kinds: BTreeSet<Kind> = seen.into_keys().collect();
        if kinds.is_empty() {
            return None;
        }

        // Where those sprites are on the screen over the play. A status bar stays
        // where it is, whatever the memory and the camera say: one axis must range
        // over more than a sprite or two.
        let on_screen = |&f: &usize| {
            let m = Self::middle(&shots[f], &self.lively[f], pair, &kinds)?;
            Some((m.0.rem_euclid(256), m.1.rem_euclid(256)))
        };
        let (mut xs, mut ys): (Vec<i32>, Vec<i32>) = sample.iter().filter_map(on_screen).unzip();
        if xs.len() < 20 {
            return None;
        }
        let range = |v: &mut Vec<i32>| {
            v.sort_unstable();
            v[v.len() * 19 / 20] - v[v.len() / 20]
        };
        if range(&mut xs).max(range(&mut ys)) < 24 {
            return None;
        }

        let (fixed_x, fixed_y) = (pair.x.1 == FIXED, pair.y.1 == FIXED);
        let (mut with_x, mut not_x, mut with_y, mut not_y) = (0u32, 0u32, 0u32, 0u32);
        let (mut still_x, mut moves_x, mut still_y, mut moves_y) = (0u32, 0u32, 0u32, 0u32);
        // Tests in which the place on the screen itself answered. Text that stands
        // still over a moving background "moves" in the world only.
        let mut on_the_screen = 0u32;
        let mut tests = Vec::new();
        for &t in &self.live {
            let ends = &self.play.tests[t].ends;
            let flat: [Option<(i32, i32)>; 6] =
                std::array::from_fn(|e| Self::middle(&ends[e], &self.ends[t][e], pair, &kinds));
            // How far the sprites of two futures are apart, in the world and on the
            // screen. Sprites that are not there for a moment say nothing.
            let apart = |(a, b): (usize, usize)| {
                let (p, q) = (flat[a]?, flat[b]?);
                let (dx, dy) = (p.0 - q.0, p.1 - q.1);
                let cx = camera_apart(&ends[a], &ends[b], false);
                let cy = camera_apart(&ends[a], &ends[b], true);
                let world = (wrap(dx + cx, 256), wrap(dy + cy, 256));
                Some((world, (wrap(dx, 256), wrap(dy, 256))))
            };
            let (across, down, jump) = (apart(ACROSS), apart(DOWN), apart(JUMP));

            let want = self.went(t, pair.x, false, ACROSS);
            if let (true, Some((got, _))) = (want.abs() >= 3, across) {
                if got.0 > 0 && want > 0 && (got.0 - want).abs() <= 12 {
                    with_x += 1;
                    tests.push(t);
                } else {
                    not_x += 1;
                }
            }
            for (ends, got) in [(DOWN, down), (JUMP, jump)] {
                let want = self.went(t, pair.y, true, ends);
                if let (true, Some((got, _))) = (want.abs() >= 4, got) {
                    if got.1 > 0 && want > 0 && (got.1 - want).abs() <= 16 {
                        with_y += 1;
                        if fixed_x {
                            tests.push(t);
                        }
                    } else {
                        not_y += 1;
                    }
                }
            }
            for (world, _) in [across, down, jump].into_iter().flatten() {
                // An axis said to be fixed: the sprites must agree, in every test.
                not_x += u32::from(fixed_x && world.0.abs() >= 6);
                not_y += u32::from(fixed_y && world.1.abs() >= 6);
                *(if world.0.abs() < 4 {
                    &mut still_x
                } else {
                    &mut moves_x
                }) += 1;
                *(if world.1.abs() < 4 {
                    &mut still_y
                } else {
                    &mut moves_y
                }) += 1;
            }
            let screen = across.is_some_and(|(_, s)| s.0 >= 3)
                || [down, jump].into_iter().flatten().any(|(_, s)| s.1 >= 3);
            on_the_screen += u32::from(screen);
        }
        tests.dedup();

        // Each axis answers, or was still whatever was held.
        let still = |with, not, still: u32, moves: u32| {
            with == 0 && not == 0 && still >= 15 && moves * 20 <= still
        };
        let x_stands =
            (with_x >= 8 && with_x >= 4 * not_x) || still(with_x, not_x, still_x, moves_x);
        let y_stands =
            (with_y >= 3 && with_y >= 3 * not_y) || still(with_y, not_y, still_y, moves_y);
        if !x_stands || !y_stands || tests.len() < MIN_TESTS || on_the_screen < 8 {
            return None;
        }
        let part_of = |with: u32, not: u32| with as f32 / (with + not).max(1) as f32;
        let rank = part_of(with_x, not_x)
            + part_of(with_y, not_y)
            + pair.score
            + tests.len() as f32 / self.live.len() as f32;
        Some(Witness { rank, kinds, tests })
    }

    /// The kinds of sprite of a pair: those that answered, and the poses in which the
    /// buttons do nothing (knocked down, hurt, paused). Those are seen at the place
    /// and hardly anywhere else, counted while the place is known.
    ///
    /// Each with how often it was seen at the place while that was known.
    fn all_kinds(&self, pair: &Pair, kinds: &BTreeSet<Kind>) -> BTreeMap<Kind, u32> {
        let mut seen: BTreeMap<Kind, (u32, u32)> = BTreeMap::new();
        let mut last = None;
        for (f, shot) in self.play.shots.iter().enumerate().skip(self.play.first) {
            let place = Self::place(shot, pair);
            let mine = |q: &Sprite| q.is_near(place) && kinds.contains(&q.kind());
            if self.lively[f].iter().any(mine) {
                last = Some(f);
            }
            if shot.camera.is_none() {
                continue;
            }
            let known = last.is_some_and(|l| f - l <= LINGER);
            for q in &shot.sprites {
                let (near, all) = seen.entry(q.kind()).or_default();
                *all += 1;
                *near += u32::from(known && q.is_near(place));
            }
        }
        seen.retain(|kind, &mut (near, all)| {
            kinds.contains(kind) || (all >= 3 && near * 10 >= all * 8)
        });
        for &kind in kinds {
            seen.entry(kind).or_default();
        }
        seen.into_iter().map(|(k, (near, _))| (k, near)).collect()
    }

    /// The answer a pair comes to.
    fn found(&self, pair: &Pair, witness: &Witness, round: usize) -> Found {
        let mark = |(kind, seen): (Kind, u32)| {
            let mark = match (witness.kinds.contains(&kind), self.moved.contains(&kind)) {
                (true, true) => Mark::Certain,
                (true, false) => Mark::Steered,
                (false, _) => Mark::Pose,
            };
            (kind, mark, seen)
        };
        let kinds = self.all_kinds(pair, &witness.kinds);
        let part = Part {
            x: axis(pair.x, pair.offset.0),
            y: axis(pair.y, pair.offset.1),
            kinds: most_telling(kinds.into_iter().map(mark)),
        };
        let marks = marks(self.play, std::slice::from_ref(&part));
        Found { part, round, marks }
    }

    /// Whether `b` marks somebody at another place than `a`, more often than not.
    fn is_somebody_else(&self, a: &Found, b: &Found) -> bool {
        let (both, same) = agree(self.play, &a.marks, &b.marks);
        both >= 20 && same * 2 < both
    }

    /// Give the frames that `pair` explains to it, so that the next part is looked
    /// for in the rest.
    ///
    /// Unlike [`Follower`] this looks both ways from a frame a test vouches for, and
    /// so takes frames a race would leave blank.
    fn take(&mut self, pair: &Pair, witness: &Witness) {
        let (shots, first) = (&self.play.shots, self.play.first);
        let frames = shots.len();
        let mut vouched = vec![false; frames];
        for &t in &witness.tests {
            let at = self.play.tests[t].at;
            let to = (at + VOUCHED).min(frames);
            vouched[at.saturating_sub(VOUCHED).min(to)..to].fill(true);
        }
        let ours = self.all_kinds(pair, &witness.kinds);
        // How many of the player's sprites are at the place, where there are more of
        // them than elsewhere; and whether one of them is certain.
        let mut count = vec![0usize; frames];
        let mut certain = vec![false; frames];
        for f in first..frames {
            if self.taken[f] || shots[f].camera.is_none() {
                continue;
            }
            let place = Self::place(&shots[f], pair);
            let here = |q: &&Sprite| q.is_near(place) && ours.contains_key(&q.kind());
            let away = |q: &&Sprite| !q.is_near(place) && witness.kinds.contains(&q.kind());
            let n = shots[f].sprites.iter().filter(here).count();
            certain[f] = shots[f]
                .sprites
                .iter()
                .filter(here)
                .any(|q| self.moved.contains(&q.kind()) && witness.kinds.contains(&q.kind()));
            if self.lively[f].iter().filter(away).count() < n {
                count[f] = n;
            }
        }
        let mut ok: Vec<bool> = (0..frames).map(|f| vouched[f] && certain[f]).collect();
        let goes_on = |a: usize, b: usize| {
            let (p, q) = (Self::place(&shots[a], pair), Self::place(&shots[b], pair));
            let far = 8 * a.abs_diff(b) as i32;
            wrap(p.0 - q.0, 256).abs() <= far && wrap(p.1 - q.1, 256).abs() <= far
        };
        for forward in [true, false] {
            let mut last: Option<usize> = None;
            for n in 0..frames {
                let f = if forward { n } else { frames - 1 - n };
                if count[f] == 0 {
                    if last.is_some_and(|l| l.abs_diff(f) > 6) {
                        last = None;
                    }
                    continue;
                }
                // Sprites that never answered may follow the player, never come
                // before: a word on the screen does.
                let leads = !forward && !certain[f] && !ok[f];
                let linked = last.is_some_and(|l| l.abs_diff(f) <= 6 && goes_on(l, f));
                ok[f] |= linked && !leads;
                last = ok[f].then_some(f);
            }
        }
        let shown: Vec<usize> = (first..frames).filter(|&f| ok[f] && count[f] > 0).collect();
        let mut sizes: Vec<usize> = shown.iter().map(|&f| count[f]).collect();
        sizes.sort_unstable();
        let usual = sizes.get(sizes.len() / 2).copied().unwrap_or(1);
        for f in shown {
            self.taken[f] |= count[f] * 2 >= usual;
        }
        let tests = &self.play.tests;
        self.live.retain(|&t| {
            let same = |&u: &usize| tests[u].at.abs_diff(tests[t].at) <= SCENE;
            !witness.tests.iter().any(same)
        });
    }
}

/// As many of `kinds`, each with its mark and how often it was seen at the place, as a
/// map has room for ([`MAX_KINDS`]). A game that changes its sprite patterns while it runs
/// can use one tile number for many pictures and come to more.
///
/// What goes first is what says least: poses, which only ever follow, then steered
/// kinds, then certain ones; among equals the ones seen least. The ghost lacks those
/// sprites, or is not drawn where it has no others.
pub(super) fn most_telling(kinds: impl Iterator<Item = (Kind, Mark, u32)>) -> BTreeMap<Kind, Mark> {
    let mut kinds: Vec<_> = kinds.collect();
    kinds.sort_by_key(|&(kind, mark, seen)| (Reverse(mark), Reverse(seen), kind));
    kinds.truncate(MAX_KINDS);
    kinds.into_iter().map(|(k, m, _)| (k, m)).collect()
}

/// What `parts` mark in each frame of `play`, looking only back: what a race draws. Of
/// more than [`super::player::MAX_PARTS`] the first ones count, as in a race.
#[must_use]
pub fn marks(play: &Play, parts: &[Part]) -> Vec<u64> {
    let mut follower = Follower::default();
    let mut read = Vec::with_capacity(parts.len());
    let shots = play.shots.iter().enumerate();
    shots
        .map(|(f, s)| {
            if f < play.first {
                return 0;
            }
            read.clear();
            read.extend(parts.iter().map(|p| {
                // A map can name cartridge RAM, which a shot does not have.
                p.read(|at| s.ram.get(usize::from(at)).copied().unwrap_or(0))
            }));
            follower.step(parts, f, &read, s.camera, &s.sprites)
        })
        .collect()
}

/// In how many frames both of two [`marks`] show somebody, and in how many of those
/// the same.
#[must_use]
pub fn agree(play: &Play, a: &[u64], b: &[u64]) -> (usize, usize) {
    let middle = |shot: &Shot, mask: u64| {
        let r = outline(&shot.sprites, mask, 8)?;
        Some((r[0].midpoint(r[2]), r[1].midpoint(r[3])))
    };
    let (mut both, mut same) = (0, 0);
    for (shot, (&a, &b)) in play.shots.iter().zip(a.iter().zip(b)) {
        if let (Some(p), Some(q)) = (middle(shot, a), middle(shot, b)) {
            both += 1;
            same += usize::from((p.0 - q.0).pow(2) + (p.1 - q.1).pow(2) <= 400);
        }
    }
    (both, same)
}

/// The box around the sprites of `mask`, `height` pixels tall each: left, top, right
/// and bottom, the last two just outside.
#[must_use]
pub fn outline(sprites: &[Sprite], mask: u64, height: i32) -> Option<[i32; 4]> {
    let mine = sprites.iter().filter(|s| mask >> (s.slot & 63) & 1 == 1);
    mine.map(|s| {
        let (x, y) = s.at();
        [x, y, x + 8, y + height]
    })
    .reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}

/// The kinds of sprite the buttons never matter to, and those they were seen to move.
///
/// A status bar, and an enemy that does not mind the player, are in the same place
/// whichever button was held: on the screen, or in the world where the camera went
/// another way.
fn kinds_by_test(tests: &[Test]) -> (BTreeSet<Kind>, BTreeSet<Kind>) {
    let mut minds: BTreeMap<Kind, (u32, u32)> = BTreeMap::new();
    for t in tests {
        for (a, b) in [ACROSS, DOWN, JUMP] {
            let (a, b) = (&t.ends[a], &t.ends[b]);
            // The two are the same but for the copies of the buttons: the game is
            // paused, or shows something.
            if a.ram.iter().zip(&b.ram).filter(|(p, q)| p != q).count() <= 6 {
                continue;
            }
            let (Some(ca), Some(cb)) = (a.camera, b.camera) else {
                continue;
            };
            let d = (wrap(ca.0 - cb.0, TURN.0), wrap(ca.1 - cb.1, TURN.1));
            let mut moved: BTreeMap<Kind, bool> = BTreeMap::new();
            for (p, q, d) in [(a, b, d), (b, a, (-d.0, -d.1))] {
                for s in &p.sprites {
                    let stays = q.sprites.iter().any(|t| {
                        let (dx, dy) = (t.at().0 - s.at().0, t.at().1 - s.at().1);
                        t.tile == s.tile
                            && t.attr == s.attr
                            && ((dx, dy) == (0, 0) || (dx, dy) == d)
                    });
                    *moved.entry(s.kind()).or_default() |= !stays;
                }
            }
            for (kind, moved) in moved {
                let (n, all) = minds.entry(kind).or_default();
                *all += 1;
                *n += u32::from(moved);
            }
        }
    }
    let pick = |f: fn(u32, u32) -> bool| {
        let mine = minds.iter().filter(|&(_, &(n, all))| f(n, all));
        mine.map(|(k, _)| *k).collect()
    };
    (
        pick(|n, all| all >= 6 && n * 5 < all),
        pick(|n, all| n >= 1 && n * 5 >= all),
    )
}

/// The pages of RAM the game builds its sprite table in. A sprite's own bytes are not
/// the player's place.
pub(super) fn table_copies(play: &Play, lively: &[Vec<Sprite>]) -> [bool; RAM / 256] {
    std::array::from_fn(|page| {
        let (mut same, mut all) = (0, 0);
        for (s, sprites) in play.shots.iter().zip(lively).skip(play.first).step_by(37) {
            for q in sprites {
                let entry = &s.ram[page * 256 + usize::from(q.slot) * 4..][..4];
                all += 1;
                same += usize::from(entry[1] == q.tile && entry[3] == q.x);
            }
        }
        all > 0 && same * 2 > all
    })
}

#[cfg(test)]
mod tests {
    //! On small made-up games, a few numbers each, so that what a rule is for can be
    //! put in a game and taken out again. The whole way, on a console, is in
    //! `super::super::find`; how it does on real games is in `docs/ghost-racing.md`.

    use super::*;

    const RIGHT: usize = 0;
    const LEFT: usize = 1;
    const UP: usize = 2;
    const DOWN_: usize = 3;
    const A: usize = 4;
    const NOTHING: usize = 5;

    /// What a made-up game is like.
    #[derive(Clone, Copy, Default)]
    #[allow(clippy::struct_excessive_bools)] // each a thing to leave out
    struct Game {
        /// The buttons do nothing.
        deaf: bool,
        /// X is held as twelve bits and four of fraction, high byte first.
        fine: bool,
        /// The player's place is nowhere but in the copy of the sprite table.
        unwritten: bool,
        /// An enemy goes after the player.
        chased: bool,
        /// Nobody is on the screen but a word in the middle of it.
        word: bool,
        /// Nothing but A moves the player, up, and it falls back by itself.
        only_jumps: bool,
        /// The player is knocked down now and then, and looks another way for it.
        clumsy: bool,
        /// From this frame on it is a map screen.
        map_from: Option<usize>,
    }

    #[derive(Clone, Copy)]
    struct State {
        frame: usize,
        x: i32,
        y: i32,
        camera: i32,
        enemy: i32,
        drift: i32,
        map: (i32, i32),
    }

    const START: State = State {
        frame: 0,
        x: 300,
        y: 100,
        camera: 180,
        enemy: 290,
        drift: 0,
        map: (100, 100),
    };

    impl State {
        fn is_down(&self) -> bool {
            self.frame % 200 > 180
        }

        fn is_map(&self, game: &Game) -> bool {
            game.map_from.is_some_and(|f| self.frame >= f)
        }

        fn step(mut self, game: &Game, held: usize) -> Self {
            self.frame += 1;
            self.drift += 1;
            if game.deaf || (game.clumsy && self.is_down()) {
                return self;
            }
            if game.only_jumps {
                let dy = if held == A { -3 } else { 2 };
                self.y = (self.y + dy).clamp(40, 180);
                return self;
            }
            let (dx, dy) = match held {
                RIGHT => (2, 0),
                LEFT => (-2, 0),
                UP => (0, -2),
                DOWN_ => (0, 2),
                A => (0, -3),
                _ => (0, 0),
            };
            if self.is_map(game) {
                self.map.0 = (self.map.0 + dx).clamp(16, 230);
                self.map.1 = (self.map.1 + dy).clamp(30, 200);
                return self;
            }
            self.x = (self.x + dx).clamp(20, 1900);
            self.y = (self.y + dy).clamp(40, 180);
            // It follows once the player is off the middle of the screen.
            self.camera = self.camera.clamp(self.x - 160, self.x - 80).max(0);
            self.enemy += (self.x - self.enemy).clamp(-2, 2);
            self
        }

        fn camera(&self, game: &Game) -> i32 {
            if self.is_map(game) { 0 } else { self.camera }
        }

        fn shot(&self, game: &Game, held: usize) -> Shot {
            let camera = self.camera(game);
            let mut sprites = Vec::new();
            let mut put = |x: i32, y: i32, tile: u8, attr: u8| {
                if (0..249).contains(&x) {
                    let (x, y, slot) = (x as u8, y as u8, sprites.len() as u8);
                    sprites.push(Sprite {
                        x,
                        y,
                        tile,
                        attr,
                        slot,
                    });
                }
            };
            // A status bar, and an enemy with a mind of its own.
            put(20, 20, 30, 2);
            put(28, 20, 31, 2);
            put(self.drift & 255, 60, 20, 1);
            let four = [(0, 0), (8, 0), (0, 8), (8, 8)];
            if self.is_map(game) {
                put(self.map.0, self.map.1, 40, 3);
            } else if game.word {
                for i in 0..5 {
                    put(104 + i * 8, 112, 50, 0);
                }
            } else {
                for (i, (dx, dy)) in (1..).zip(four) {
                    let (tile, attr) = if game.clumsy && self.is_down() {
                        (9, 1)
                    } else {
                        (i, 0)
                    };
                    put(self.x - camera + dx, self.y + dy, tile, attr);
                }
                if game.chased {
                    for (dx, dy) in four {
                        put(self.enemy - camera + dx, 150 + dy, 25, 1);
                    }
                }
            }
            let mut ram = vec![0u8; RAM].into_boxed_slice();
            for (i, s) in sprites.iter().enumerate() {
                ram[0x200 + i * 4..][..4].copy_from_slice(&[s.y - 1, s.tile, s.attr, s.x]);
            }
            let low = |v: i32| (v & 255) as u8;
            if !game.unwritten {
                if game.fine {
                    let x = (self.x as u16) << 4 | (self.frame % 16) as u16;
                    ram[0x10..0x12].copy_from_slice(&x.to_be_bytes());
                } else {
                    ram[0x10] = low(self.x);
                }
                ram[0x12] = low(self.y);
            }
            // Beside the player's X, something else altogether.
            ram[0x0F] = low(self.drift * 7);
            ram[0x13] = low(camera);
            if game.chased {
                ram[0x50] = low(self.enemy);
            }
            ram[0x60] = low(self.map.0);
            ram[0x61] = low(self.map.1);
            ram[0x70] = low(self.drift);
            ram[0x71] = low(self.frame as i32);
            // The pad, as games keep it. In the game with one button only that is in it, so
            // that nothing answers to left and right.
            let pad = if game.only_jumps {
                u8::from(held == A)
            } else {
                1 << held
            };
            ram[0x80..0x88].fill(pad);
            Shot {
                camera: Some((camera % 512, 0)),
                sprites,
                ram,
            }
        }
    }

    /// Somebody plays `game` for 20 seconds, with a test every 20 frames.
    fn play(game: Game) -> Play {
        let mut p = Play::default();
        let (mut s, mut seed) = (START, 7u32);
        let mut held = RIGHT;
        for f in 0..1200 {
            if f % 24 == 0 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                held =
                    [RIGHT, RIGHT, LEFT, UP, DOWN_, A, RIGHT, NOTHING][(seed >> 16) as usize % 8];
            }
            if f % 20 == 0 {
                let ends = std::array::from_fn(|b| {
                    let last = (0..15).fold(s, |s, _| s.step(&game, b));
                    last.shot(&game, b)
                });
                p.tests.push(Test { at: f, ends });
            }
            p.shots.push(s.shot(&game, held));
            s = s.step(&game, held);
        }
        p
    }

    fn answers(game: Game) -> (Play, Vec<Found>) {
        let play = play(game);
        let found = search(&play, &|| false).expect("not stopped");
        (play, found)
    }

    fn kinds(part: &Part, mark: Mark) -> Vec<u8> {
        let of = part.kinds.iter().filter(|(_, m)| **m == mark);
        of.map(|(k, _)| k.tile).collect()
    }

    fn shown(found: &Found) -> usize {
        found.marks.iter().filter(|m| **m != 0).count()
    }

    #[test]
    fn the_player_is_what_goes_where_it_is_steered() {
        let (play, found) = answers(Game::default());
        assert_eq!(found.len(), 1);
        let part = &found[0].part;
        assert_eq!((part.x.source, part.x.world), (Source::Byte(0x10), true));
        assert_eq!((part.y.source, part.y.world), (Source::Byte(0x12), false));
        assert_eq!(kinds(part, Mark::Certain), [1, 2, 3, 4]);
        assert_eq!(part.kinds.len(), 4, "no enemy and no status bar");
        // Every frame, all four and nobody else.
        for (f, (s, &marks)) in play.shots.iter().zip(&found[0].marks).enumerate() {
            let mine = s.sprites.iter().filter(|q| q.tile <= 4);
            assert_eq!(marks, mine.fold(0, |m, q| m | 1 << q.slot), "frame {f}");
        }
    }

    #[test]
    fn a_position_with_a_fraction_is_read_across_two_bytes() {
        let (_, found) = answers(Game {
            fine: true,
            ..Game::default()
        });
        let word = Source::Word {
            lo: 0x11,
            hi: 0x10,
            shift: 4,
        };
        assert_eq!(found[0].part.x.source, word);
        assert_eq!(shown(&found[0]), 1200);
    }

    /// Nothing to go by is no answer, and not a guess: a film, a game that keeps the
    /// player only in its sprite table, and a word over a background that moves as the
    /// buttons say.
    #[test]
    fn nobody_is_made_up() {
        let game = Game::default();
        for (what, game) in [
            ("deaf", Game { deaf: true, ..game }),
            (
                "unwritten",
                Game {
                    unwritten: true,
                    ..game
                },
            ),
            ("a word", Game { word: true, ..game }),
        ] {
            assert_eq!(answers(game).1, [], "{what}");
        }
        assert_eq!(search(&Play::default(), &|| false), Some(vec![]));
    }

    /// An enemy that goes after the player goes where the player is steered too. Both
    /// are offered, as rivals: only the player knows.
    #[test]
    fn a_pursuer_is_a_rival_and_not_a_second_player() {
        let (_, found) = answers(Game {
            chased: true,
            ..Game::default()
        });
        assert!(found.iter().all(|f| f.round == 0));
        let looks: Vec<_> = found
            .iter()
            .map(|f| kinds(&f.part, Mark::Certain))
            .collect();
        assert!(looks.contains(&vec![1, 2, 3, 4]), "{looks:?}");
        assert!(looks.contains(&vec![25]), "{looks:?}");
    }

    /// The buttons do nothing while the player is down: that look is the player's
    /// too, but it only follows.
    #[test]
    fn a_helpless_pose_is_the_players_and_marked_so() {
        let (play, found) = answers(Game {
            clumsy: true,
            ..Game::default()
        });
        let part = &found[0].part;
        assert_eq!(kinds(part, Mark::Certain), [1, 2, 3, 4]);
        assert_eq!(kinds(part, Mark::Pose), [9]);
        let down = |f: &usize| play.shots[*f].sprites.iter().any(|q| q.tile == 9);
        let frames: Vec<_> = (0..1200).filter(down).collect();
        assert!(frames.len() > 80);
        assert!(frames.iter().all(|&f| found[0].marks[f] != 0));
    }

    /// The figure on a map screen is another part, asked about after the first.
    #[test]
    fn another_part_of_the_game_is_another_round() {
        let (_, found) = answers(Game {
            map_from: Some(500),
            ..Game::default()
        });
        let mut parts: Vec<_> = found
            .iter()
            .map(|f| (f.round, kinds(&f.part, Mark::Certain)))
            .collect();
        parts.sort();
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[0].0, parts[1].0), (0, 1));
        let looks: BTreeSet<_> = parts.into_iter().map(|p| p.1).collect();
        assert_eq!(looks, [vec![1, 2, 3, 4], vec![40]].into());
        // Together they are one rule, that sees the player in both.
        let play = play(Game {
            map_from: Some(500),
            ..Game::default()
        });
        let parts: Vec<_> = found.iter().map(|f| f.part.clone()).collect();
        assert!(marks(&play, &parts).iter().all(|m| *m != 0));
    }

    /// A map holds 256 kinds in a part. Of more, those that say least go first: poses
    /// before kinds that were steered, and those before certain ones; among equals the
    /// ones seen least.
    #[test]
    fn more_kinds_than_a_map_holds_are_cut_to_those_that_say_most() {
        let kind = |i: usize| Kind {
            tile: (i % 256) as u8,
            palette: (i / 256) as u8,
        };
        let marks = [Mark::Certain, Mark::Steered, Mark::Pose];
        // 100 of each, one after another, seen 0 to 99 times.
        let all = (0..300).map(|i| (kind(i), marks[i % 3], (i / 3) as u32));
        let kept = most_telling(all.clone());
        assert_eq!(kept.len(), MAX_KINDS);
        for (kind, mark, seen) in all {
            let is_kept = mark != Mark::Pose || seen >= 44;
            assert_eq!(kept.get(&kind), is_kept.then_some(&mark), "{mark:?} {seen}");
        }
    }

    /// A player that stays in its column and only A lifts is looked for as well.
    #[test]
    fn a_player_that_only_jumps_is_found() {
        let (_, found) = answers(Game {
            only_jumps: true,
            ..Game::default()
        });
        let part = &found.first().expect("somebody").part;
        assert_eq!(
            (part.x.source, part.y.source),
            (Source::Fixed, Source::Byte(0x12))
        );
        assert_eq!(kinds(part, Mark::Certain), [1, 2, 3, 4]);
    }

    /// What was not recorded here is looked at before it is relied on.
    #[test]
    fn a_play_that_is_not_sound_has_nobody_in_it() {
        let good = play(Game::default());
        assert!(good.is_sound() && Play::default().is_sound());
        let spoil: [fn(&mut Play); 5] = [
            |p| p.first = p.shots.len() + 1,
            |p| p.shots[3].ram = vec![0; RAM - 1].into(),
            |p| p.shots[3].sprites[0].slot = 64,
            |p| p.tests[2].ends[5].ram = vec![0; 5].into(),
            |p| p.tests[2].at = p.shots.len(),
        ];
        for bad in spoil {
            let mut p = good.clone();
            bad(&mut p);
            assert!(!p.is_sound());
            assert_eq!(search(&p, &|| false), Some(vec![]));
        }
        let more = vec![1; good.shots.len() + 5];
        assert_eq!(agree(&good, &more, &more).0, good.shots.len());
    }

    /// Asked to stop, it stops wherever it is.
    #[test]
    fn a_stopped_search_has_no_answer() {
        let play = play(Game::default());
        let asked = std::cell::Cell::new(0u32);
        let count = |limit: u32| {
            asked.set(0);
            search(&play, &|| {
                asked.set(asked.get() + 1);
                asked.get() > limit
            })
        };
        assert!(count(u32::MAX).is_some());
        let all = asked.get();
        assert!(all > 50, "asked {all} times");
        for limit in [0, 1, all / 2, all - 1] {
            assert_eq!(count(limit), None, "{limit} of {all}");
            assert_eq!(asked.get(), limit + 1, "and at once");
        }
    }

    /// One sprite on a stage: where it is on the screen, what the byte at $10 says and
    /// where the camera is, in frame `f`, `by` being how far right the last 15 frames
    /// of buttons took things (-15, 0 or 15).
    type Stage = fn(f: i32, by: i32) -> (i32, i32, i32);

    fn on_stage(stage: Stage) -> Play {
        let shot = |f: i32, by: i32| {
            let (x, byte, camera) = stage(f, by);
            let mut ram = vec![0u8; RAM].into_boxed_slice();
            ram[0x10] = (byte & 255) as u8;
            Shot {
                camera: Some((camera.rem_euclid(512), 0)),
                sprites: vec![Sprite {
                    x: x as u8,
                    y: 100,
                    tile: 1,
                    attr: 0,
                    slot: 0,
                }],
                ram,
            }
        };
        let test = |f: i32| Test {
            at: f as usize,
            ends: [15, -15, 0, 0, 0, 0].map(|by| shot(f, by)),
        };
        Play {
            shots: (0..600).map(|f| shot(f, 0)).collect(),
            first: 0,
            tests: (0..600).step_by(20).map(test).collect(),
        }
    }

    /// The cameras of `play` as the finder would have followed them.
    fn follow(play: &mut Play) {
        let mut way = super::super::player::Way::default();
        for s in &mut play.shots {
            s.camera = way.follow(s.camera);
        }
        play.follow_ends();
    }

    /// There and back, 0 to `top`.
    fn sway(f: i32, top: i32) -> i32 {
        top - (f % (2 * top) - top).abs()
    }

    /// Each thing the sprites are asked, by a stage on which only that one goes wrong.
    #[test]
    fn the_sprites_have_to_bear_the_memory_out() {
        let stands = |stage: Stage, world: bool| {
            let play = on_stage(stage);
            let search = Search::new(&play, &|| false);
            let frames: Vec<usize> = (0..600).collect();
            let sample: Vec<usize> = frames.iter().copied().step_by(3).collect();
            let pair = Pair {
                x: (0x10, 0, world),
                y: (0, FIXED, false),
                offset: (0, 96),
                score: 1.0,
            };
            search.witness(&pair, &frames, &sample).is_some()
        };
        let player: Stage = |f, by| (40 + sway(f, 150) + by, 40 + sway(f, 150) + by, 0);
        assert!(stands(player, false));
        // It goes 4 pixels where the memory goes 30, and stays within reach of it.
        let lazy: Stage = |f, by| (40 + sway(f, 150) + by / 7, 40 + sway(f, 150) + by, 0);
        assert!(!stands(lazy, false), "not as far");
        // It never leaves its corner of the screen.
        let cornered: Stage = |f, by| (100 + sway(f, 18) + by / 5, 100 + sway(f, 18) + by / 5, 0);
        assert!(!stands(cornered, false), "nowhere to be seen going");
        // The buttons move the camera; the word on the screen goes its own way.
        let word: Stage = |f, by| {
            (
                40 + sway(f, 150),
                40 + sway(f, 150) + 2 * f + by,
                2 * f + by,
            )
        };
        assert!(!stands(word, true), "only the world moves");
        let runner: Stage = |f, by| {
            (
                40 + sway(f, 150) + by,
                40 + sway(f, 150) + 2 * f + by,
                2 * f,
            )
        };
        assert!(stands(runner, true), "and somebody in that world does");
    }

    /// The PPU's scroll starts again after 512 pixels across and 480 down, and 480 is
    /// not a round number of bytes: a step over either seam is as long as any other.
    #[test]
    fn a_step_over_the_seam_of_the_scroll_is_a_step() {
        let went = |down: bool, from: i32, to: i32| {
            let mut play = on_stage(|_, _| (100, 100, 0));
            let at = |c: i32| Some(if down { (0, c) } else { (c, 0) });
            play.tests[0].ends[0].camera = at(to);
            play.tests[0].ends[1].camera = at(from);
            Search::new(&play, &|| false).went(0, (0x10, 0, false), down, (0, 1))
        };
        for (down, turn) in [(false, 512), (true, 480)] {
            for (from, to, by) in [
                (turn - 1, 0, 1),
                (0, turn - 1, -1),
                (turn - 20, 10, 30),
                (10, turn - 20, -30),
                // The middle is no seam, though it is one of the byte's or the screen's.
                (239, 240, 1),
                (240, 239, -1),
                (256, 255, -1),
                (200, 230, 30),
            ] {
                assert_eq!(went(down, from, to), by, "down {down}: {from} to {to}");
            }
        }
    }

    /// The same for the sprites' own way: somebody who climbs where the scroll starts
    /// again is borne out by them like anybody else.
    #[test]
    fn a_climber_at_the_seam_is_borne_out() {
        for (down, turn) in [(false, 512), (true, 480)] {
            for near in [-5, 5, 200] {
                let mut play = on_stage(|f, by| {
                    let camera = sway(f, 10) + by * 2 / 3;
                    (
                        40 + sway(f, 150) + by / 3,
                        40 + sway(f, 150) + by + sway(f, 10),
                        camera,
                    )
                });
                let turned = |s: &mut Shot| {
                    let q = &mut s.sprites[0];
                    let (x, _) = s.camera.unwrap();
                    let c = (wrap(x, 512) + near).rem_euclid(turn);
                    s.ram[0x10] = s.ram[0x10].wrapping_add(near as u8);
                    if down {
                        (q.x, q.y) = (q.y, q.x);
                    }
                    s.camera = Some(if down { (0, c) } else { (c, 0) });
                };
                play.shots.iter_mut().for_each(turned);
                for t in &mut play.tests {
                    if down {
                        // Up, down and the jump instead of right and left.
                        let [right, left, none, ..] = t.ends.clone();
                        t.ends = [none.clone(), none.clone(), left.clone(), right, left, none];
                    }
                    t.ends.iter_mut().for_each(turned);
                }
                follow(&mut play);
                let search = Search::new(&play, &|| false);
                let frames: Vec<usize> = (0..600).collect();
                let sample: Vec<usize> = frames.iter().copied().step_by(3).collect();
                let (moves, still) = ((0x10, 0, true), (0, FIXED, false));
                // Where the scroll was when it was first seen is a part of the offset.
                let begins = if near < 0 { turn & 255 } else { 0 };
                let pair = Pair {
                    x: if down { still } else { moves },
                    y: if down { moves } else { still },
                    offset: if down { (96, begins) } else { (begins, 96) },
                    score: 1.0,
                };
                let stands = search.witness(&pair, &frames, &sample).is_some();
                assert!(stands, "down {down}, {near} from the seam");
            }
        }
    }

    /// A sprite that is always there is near any byte that hardly moves. The same byte
    /// at another time does as well, which is what gives it away.
    #[test]
    fn a_place_has_to_do_better_than_chance() {
        let pairs = |stage: Stage| {
            let play = on_stage(stage);
            let sample: Vec<usize> = (0..600).step_by(3).collect();
            let x = [((0x10, 0, false), 20)];
            let y = [((0, FIXED, false), 0)];
            let found = Search::new(&play, &|| false).pairs(&x, &y, &sample);
            found.expect("not stopped").len()
        };
        assert_eq!(
            pairs(|f, by| (40 + sway(f, 150) + by, sway(f, 150) + by, 0)),
            1
        );
        assert_eq!(pairs(|_, by| (100, 90 + by, 0)), 0);
    }

    #[test]
    fn two_marks_agree_when_they_are_near() {
        let game = Game::default();
        let shot = |dx: i32| {
            let mut s = START.shot(&game, NOTHING);
            s.sprites.truncate(2);
            s.sprites[1].x = (i32::from(s.sprites[0].x) + dx) as u8;
            s
        };
        let play = Play {
            shots: [0, 20, 21].map(shot).into(),
            ..Play::default()
        };
        assert_eq!(agree(&play, &[1; 3], &[2; 3]), (3, 2));
        assert_eq!(agree(&play, &[1, 0, 1], &[2, 2, 0]), (1, 1));
        assert_eq!(outline(&play.shots[0].sprites, 0, 8), None);
        assert_eq!(
            outline(&play.shots[1].sprites, 3, 16),
            Some([20, 20, 48, 36])
        );
    }
}
