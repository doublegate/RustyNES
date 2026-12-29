// SPDX-License-Identifier: GPL-3.0-or-later
//! "Find my character": search a recording for the player, on a thread of its own
//! (v3.8.2, ADR 0058).
//!
//! [`super::search`] has the reasoning. This module plays the recording for it, tries
//! the buttons, and turns its answers into [`Candidate`]s: a rule, and a few pictures
//! of the recording with what the rule marks outlined. Nothing here is drawn in a race
//! or saved: that is for the player to decide (`app/find_ops.rs`).
//!
//! # It touches nothing
//!
//! A [`Finder`] owns the consoles it uses, built from the ROM image, and shares a copy
//! of the recording that it only reads. It is given no way to the running game, and takes
//! no lock of the emulator's. The player can go on playing, or racing, meanwhile.
//!
//! One console plays the recording. At each test it hands its state to a **helper**, a
//! thread with a console of its own, which tries the buttons from there (`helpers`).
//! A test depends on nothing but that state, and the tests are put in order before
//! anything looks at them, so how many helpers there are, and which is done first,
//! changes how long it takes and not what comes out.
//!
//! # Its size is fixed
//!
//! | | |
//! | --- | --- |
//! | Looked at | one minute of play at most (`SPAN`); from power-on the first 15 seconds are passed over if the run is long enough (`SKIP`) |
//! | Shorter runs | all of it, with the tests closer together, down to five seconds (`SHORTEST`); less is refused |
//! | Button tests | 90 at most, 40 frames apart or closer, each six futures of 16 frames |
//! | Frames run | 13,140 at most, on two to four consoles |
//! | Memory | about 20 MB while it runs; four pictures for each answer after |
//!
//! There is no time limit, because one would make the answer depend on the machine.
//! Dropping the [`Finder`] stops it within one frame's work.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, channel, sync_channel};
use std::sync::{Mutex, PoisonError};

use rustynes_core::rustynes_ppu::SpriteOwnerFrame;
use rustynes_core::{Buttons, FrameInput, Movie, Nes, StartPoint};

use super::GhostRun;
use super::camera::camera_of;
use super::player::{Part, Sprite, Way};
use super::record::state_hash;
use super::search::{self, Play, Shot, Test};

/// The most of a recording that is looked at, in frames.
const SPAN: usize = 60 * 60;
/// Frames passed over at the start of a long run from power-on: titles and menus.
const SKIP: usize = 60 * 15;
/// The shortest stretch worth looking at.
const SHORTEST: usize = 60 * 5;
/// Button tests in a run of [`SPAN`].
const TESTS: usize = 90;
/// Frames between two tests.
const EVERY: (usize, usize) = (12, 40);
/// Frames a button is held in a test.
const HOLD: usize = 16;
/// Frames before the first one looked at that the first test looks back on.
const LEAD: usize = 20;
/// Pictures kept of the stretch, to choose from.
const KEEP: usize = 37;
/// The same for the player to point at themselves in: two a second of the longest stretch,
/// 22 MB.
const KEEP_TO_MARK: usize = 120;
/// Pictures shown with each answer.
pub const PICTURES: usize = 4;
/// An answer that would show less than this is not worth asking about.
const FEWEST: (usize, usize) = (60, 3);

const TOO_SHORT: &str =
    "The recording is too short to search: play for at least five seconds, better a minute";

/// What a test holds, in the order of [`Test::ends`].
const HELD: [Buttons; 6] = [
    Buttons::RIGHT,
    Buttons::LEFT,
    Buttons::UP,
    Buttons::DOWN,
    Buttons::A,
    Buttons::empty(),
];

/// A frame of the recording with the character outlined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// Which frame, counting from 0.
    pub frame: usize,
    /// 256x240 pixels, three bytes each.
    pub rgb: Arc<[u8]>,
    /// The box around the sprites: left, top, right and bottom, the last two just
    /// outside. It can reach past the picture.
    pub outline: [i32; 4],
}

/// Someone who may be the player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The rule that would draw them.
    pub part: Part,
    /// Candidates of one number are rivals: at most one of them is right.
    pub round: usize,
    /// [`PICTURES`] frames, or fewer, in order.
    pub pictures: Vec<Picture>,
}

/// Why there is no answer.
enum Stop {
    /// Nobody wants one any more.
    Cancelled,
    Why(String),
}

impl<T: ToString> From<T> for Stop {
    fn from(why: T) -> Self {
        Self::Why(why.to_string())
    }
}

/// What the search and the one waiting for it share.
#[derive(Debug, Default)]
struct Job {
    /// Frames run, and frames there are to run.
    done: AtomicU32,
    work: AtomicU32,
    cancelled: AtomicBool,
}

impl Job {
    fn go_on(&self) -> Result<(), Stop> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Another frame is about to be run.
    fn step(&self) -> Result<(), Stop> {
        self.done.fetch_add(1, Ordering::Relaxed);
        self.go_on()
    }
}

/// Which frames of a recording are looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    first: usize,
    /// Just after the last.
    end: usize,
    /// Frames between two button tests; 0 for none.
    every: usize,
    /// Pictures kept, to choose from.
    pictures: usize,
}

/// Whether there is enough in `movie` to search, or to be marked in.
pub fn is_long_enough(movie: &Movie) -> bool {
    Plan::new(movie).is_some()
}

impl Plan {
    fn new(movie: &Movie) -> Option<Self> {
        let frames = movie.len();
        let skip = match movie.start {
            StartPoint::PowerOn => SKIP,
            // It begins in the middle of play.
            StartPoint::SaveState(_) => 0,
        };
        let first = frames.saturating_sub(SPAN).min(skip);
        let end = frames.min(first + SPAN);
        (end - first >= SHORTEST).then(|| Self {
            first,
            end,
            every: ((end - first) / TESTS).clamp(EVERY.0, EVERY.1),
            pictures: KEEP,
        })
    }

    /// The same stretch with no button tried and more pictures: for the player to point at
    /// themselves in ([`super::clicks`]).
    fn to_mark(movie: &Movie) -> Option<Self> {
        Self::new(movie).map(|plan| Self {
            every: 0,
            pictures: KEEP_TO_MARK,
            ..plan
        })
    }

    /// From one picture kept to the next, in frames.
    fn picture_every(&self) -> usize {
        (self.end - self.first).div_ceil(self.pictures).max(1)
    }

    const fn is_test(&self, frame: usize) -> bool {
        self.every > 0 && frame >= self.first && (frame - self.first).is_multiple_of(self.every)
    }

    /// Frames both consoles run.
    const fn work(&self) -> usize {
        let tests = match self.every {
            0 => 0,
            every => (self.end - self.first).div_ceil(every),
        };
        self.end + tests * HELD.len() * HOLD
    }
}

/// A console at the start of `movie`, with the capture the search reads armed.
fn console(rom: &[u8], movie: &Movie) -> Result<Box<Nes>, Stop> {
    let mut nes = Box::new(crate::hdpack_off::console(Nes::from_rom(rom))?);
    movie.seek_to_start_any_epoch(&mut nes)?;
    nes.set_sprite_owner_capture(true);
    Ok(nes)
}

/// Run one frame with `input` and take down what it was made of. `None` when the CPU
/// stopped.
fn run_one(nes: &mut Nes, input: &FrameInput, audio: &mut Vec<f32>) -> Option<Shot> {
    let sprites = Sprite::table(&nes.oam());
    let ram = nes.wram().into();
    input.apply_to(nes);
    nes.run_frame();
    super::discard_audio(nes, audio);
    let lines = nes.sprite_owner_frame().map(SpriteOwnerFrame::lines);
    (!nes.is_jammed()).then(|| Shot {
        camera: lines.and_then(camera_of),
        sprites,
        ram,
    })
}

/// The slots that drew a pixel of the frame that just ran.
fn seen(nes: &Nes) -> u64 {
    let pixels = nes.sprite_owner_frame().map_or(&[][..], |f| f.pixels());
    slots(pixels.iter().map(|p| p.owner))
}

fn slots(owners: impl Iterator<Item = u8>) -> u64 {
    // Above 63 is no slot: nobody's pixel, or one whose sprite the PPU cannot name.
    owners.filter(|o| *o < 64).fold(0, |all, o| all | 1 << o)
}

/// A stretch of a recording as it was played for the search, with the buttons tried.
/// `examples/finder_lab.rs` keeps these to search again and again.
#[derive(Clone, Debug, Default)]
pub struct Played {
    /// What the search reads.
    pub play: Play,
    /// The frame of the recording that is the first of `play`.
    pub from: usize,
    /// Whether its sprites were 16 lines tall, for each frame of `play`.
    pub tall: Vec<bool>,
    /// The slots with a pixel in the picture, for each frame of `play`, as a bit each.
    /// Games park sprites with a blank pattern where nobody is.
    pub seen: Vec<u64>,
    /// Frames of `play` and their pictures ([`Picture::rgb`]).
    pub pictures: Vec<(usize, Arc<[u8]>)>,
}

impl Played {
    /// Play `run`, a recording of the game `rom`, here and now.
    ///
    /// # Errors
    ///
    /// Why it cannot be searched.
    pub fn new(rom: &[u8], run: &GhostRun) -> Result<Self, String> {
        match play(rom, run, &Job::default(), helpers()) {
            Ok(played) => Ok(played),
            Err(Stop::Why(why)) => Err(why),
            Err(Stop::Cancelled) => Err("cancelled".to_string()),
        }
    }

    /// Who may be the player, in the order to ask. `known` is what the game's map has
    /// already, and `refused` what the player took back. `None` when `stop` said so.
    #[must_use]
    pub fn candidates(
        &self,
        known: &[Part],
        refused: &[Part],
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<Candidate>> {
        let found = search::search(&self.play, stop)?;
        let already = search::marks(&self.play, known);
        let mut out = Vec::new();
        for f in found {
            let shown = f.marks.iter().filter(|m| **m != 0).count();
            // The map draws these as it is.
            let (_, same) = search::agree(&self.play, &already, &f.marks);
            if refused.iter().any(|r| r.is_at(&f.part))
                || shown < FEWEST.0
                || same * 10 >= shown * 8
            {
                continue;
            }
            let pictures = self.pictures_of(&f.marks);
            if pictures.len() >= FEWEST.1 {
                out.push(Candidate {
                    part: f.part,
                    round: f.round,
                    pictures,
                });
            }
        }
        Some(out)
    }

    /// What of `marks` can be seen: a blank sprite is drawn by no race.
    #[must_use]
    pub fn visible(&self, marks: &[u64]) -> Vec<u64> {
        marks.iter().zip(&self.seen).map(|(m, s)| m & s).collect()
    }

    /// Up to [`PICTURES`] frames in which `marks` shows somebody, spread over all there
    /// are. A frame that `marks` does not reach shows nobody.
    #[must_use]
    pub fn pictures_of(&self, marks: &[u64]) -> Vec<Picture> {
        let outlined = |(n, rgb): &(usize, Arc<[u8]>)| {
            let tall = if *self.tall.get(*n)? { 16 } else { 8 };
            let sprites = &self.play.shots.get(*n)?.sprites;
            let outline = search::outline(sprites, *marks.get(*n)?, tall)?;
            Some(Picture {
                frame: self.from + n,
                rgb: Arc::clone(rgb),
                outline,
            })
        };
        let all: Vec<Picture> = self.pictures.iter().filter_map(outlined).collect();
        if all.len() <= PICTURES {
            return all;
        }
        (0..PICTURES)
            .map(|i| all[(2 * i + 1) * all.len() / (2 * PICTURES)].clone())
            .collect()
    }
}

/// Threads that try the buttons beside the one that plays the recording: a quarter of
/// the machine at most, so that a game being played meanwhile keeps its share.
fn helpers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).clamp(1, 3))
}

/// A moment to try the buttons at.
struct Moment {
    /// [`Test::at`].
    at: usize,
    state: Vec<u8>,
    /// What was held there. All but the first controller stays as it was.
    input: FrameInput,
}

/// A helper: try the buttons at each moment that comes, on `nes`.
fn help(
    mut nes: Box<Nes>,
    moments: &Mutex<Receiver<Moment>>,
    job: &Job,
) -> Result<Vec<Test>, Stop> {
    let (mut out, mut audio) = (Ok(Vec::new()), Vec::new());
    loop {
        let next = moments
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv();
        let Ok(moment) = next else { return out };
        // After a failure too the rest is taken, so that nobody waits to hand it over.
        if let Ok(tests) = &mut out {
            match try_buttons(&mut nes, &moment, &mut audio, job) {
                Ok(test) => tests.extend(test),
                Err(why) => out = Err(why),
            }
        }
    }
}

/// The six futures of `moment`, or `None` if the game crashes in one: that says nothing
/// about the player.
fn try_buttons(
    nes: &mut Nes,
    moment: &Moment,
    audio: &mut Vec<f32>,
    job: &Job,
) -> Result<Option<Test>, Stop> {
    let mut ends = Vec::with_capacity(HELD.len());
    for held in HELD {
        nes.restore_quiet(&moment.state)?;
        let mut input = moment.input;
        input.p1 = held;
        let mut end = None;
        for _ in 0..HOLD {
            job.step()?;
            end = run_one(nes, &input, audio);
            if end.is_none() {
                break;
            }
        }
        // The other futures say nothing without this one (v3.8.3: they were played too).
        let Some(end) = end else {
            return Ok(None);
        };
        ends.push(end);
    }
    let ends = ends.try_into().ok();
    Ok(ends.map(|ends| Test {
        at: moment.at,
        ends,
    }))
}

/// Play `run` and try the buttons on the way, with `helpers` helpers.
fn play(rom: &[u8], run: &GhostRun, job: &Job, helpers: usize) -> Result<Played, Stop> {
    super::replayable(&run.movie)?;
    let plan = Plan::new(&run.movie).ok_or(TOO_SHORT)?;
    play_by(plan, rom, run, job, helpers)
}

/// Play `run` for the player to point at themselves in.
fn play_to_mark(rom: &[u8], run: &GhostRun, job: &Job) -> Result<Played, Stop> {
    super::replayable(&run.movie)?;
    let plan = Plan::to_mark(&run.movie).ok_or(TOO_SHORT)?;
    play_by(plan, rom, run, job, 0)
}

/// [`play`] the part of `run` that `plan` says.
fn play_by(
    plan: Plan,
    rom: &[u8],
    run: &GhostRun,
    job: &Job,
    helpers: usize,
) -> Result<Played, Stop> {
    let movie = &run.movie;
    job.work.store(plan.work() as u32, Ordering::Relaxed);
    let nes = console(rom, movie)?;
    let others = (0..helpers).map(|_| console(rom, movie));
    let others = others.collect::<Result<Vec<_>, _>>()?;
    let (moments, taken) = sync_channel(1);
    // Theirs alone: when the last is gone, handing over fails instead of waiting.
    let taken = Arc::new(Mutex::new(taken));
    std::thread::scope(|s| {
        let hands: Vec<_> = others
            .into_iter()
            .map(|nes| {
                let taken = Arc::clone(&taken);
                s.spawn(move || help(nes, &taken, job))
            })
            .collect();
        drop(taken);
        let played = play_through(nes, run, plan, job, &moments);
        // However that ended, there is no more to come, and the helpers finish.
        drop(moments);
        let mut tests = Vec::new();
        for hand in hands {
            tests.extend(hand.join().map_err(|_| "The search failed")??);
        }
        let mut played = played?;
        tests.retain(|t| t.at < played.play.shots.len());
        tests.sort_by_key(|t| t.at);
        played.play.tests = tests;
        played.play.follow_ends();
        Ok(played)
    })
}

/// Play the recording itself, handing over each moment to try the buttons at.
fn play_through(
    mut nes: Box<Nes>,
    run: &GhostRun,
    plan: Plan,
    job: &Job,
    moments: &SyncSender<Moment>,
) -> Result<Played, Stop> {
    let from = plan.first.saturating_sub(LEAD);
    let picture_every = plan.picture_every();
    let mut p = Played {
        play: Play {
            first: plan.first - from,
            ..Play::default()
        },
        from,
        tall: Vec::new(),
        seen: Vec::new(),
        pictures: Vec::new(),
    };
    let mut audio = Vec::new();
    // Followed from the first frame, as the ghost of a race follows it.
    let mut way = Way::default();
    // Frames known to play back as they were recorded, and those that a checkpoint has
    // said so of.
    let (mut good, mut confirmed) = (plan.end, 0);
    let mut crashed = false;
    for (f, input) in run.movie.frames[..plan.end].iter().enumerate() {
        job.step()?;
        if plan.is_test(f) {
            let moment = Moment {
                at: f - from,
                state: nes.snapshot(),
                input: *input,
            };
            moments.send(moment).map_err(|_| "The search failed")?;
        }
        let tall = nes.ppu_snapshot().sprite_size_16;
        let Some(mut shot) = run_one(&mut nes, input, &mut audio) else {
            good = f;
            crashed = true;
            break;
        };
        shot.camera = way.follow(shot.camera);
        if f >= from {
            p.play.shots.push(shot);
            p.tall.push(tall);
            p.seen.push(seen(&nes));
        }
        if f >= plan.first && (f - plan.first).is_multiple_of(picture_every) {
            let rgb = nes.framebuffer().as_chunks::<4>().0.iter();
            let rgb = rgb.flat_map(|&[r, g, b, _]| [r, g, b]).collect();
            p.pictures.push((f - from, rgb));
        }
        let kept = run.record.as_ref().and_then(|r| r.at(f + 1));
        match kept.map(|kept| kept == state_hash(&nes)) {
            Some(true) => confirmed = f + 1,
            // The run was made by a version that emulated differently. What came
            // after the last checkpoint that matched is not what the player did.
            Some(false) => {
                good = confirmed;
                break;
            }
            None => {}
        }
    }
    if good < plan.first + SHORTEST {
        return Err(if crashed {
            "The game crashes in this recording before there is enough of it to search".into()
        } else {
            "The recording does not play back on this version, so it cannot be searched".into()
        });
    }
    let len = good - from;
    p.play.shots.truncate(len);
    p.tall.truncate(len);
    p.seen.truncate(len);
    p.pictures.retain(|(f, _)| *f < len);
    Ok(p)
}

/// Search `run`, a recording of the game `rom`, for its player. `known` is what the
/// game's map has already, and `refused` what the player took back.
fn find(
    rom: &[u8],
    run: &GhostRun,
    known: &[Part],
    refused: &[Part],
    job: &Job,
) -> Result<Vec<Candidate>, Stop> {
    let played = play(rom, run, job, helpers())?;
    let stop = || job.go_on().is_err();
    played
        .candidates(known, refused, &stop)
        .ok_or(Stop::Cancelled)
}

/// Work on a recording, on a thread of its own. Dropping it stops the work.
#[derive(Debug)]
pub struct Task<T> {
    job: Arc<Job>,
    answer: Receiver<Result<T, String>>,
}

/// A search under way.
pub type Finder = Task<Vec<Candidate>>;

impl Finder {
    /// Search `run`, a recording of the game `rom`, and call `wake` when there is an
    /// answer. `known` is what the game's map has already and `refused` what the
    /// player took back: neither is suggested again.
    ///
    /// # Errors
    ///
    /// There is no thread to be had.
    pub fn start(
        rom: Arc<[u8]>,
        run: GhostRun,
        known: Vec<Part>,
        refused: Vec<Part>,
        wake: impl FnOnce() + Send + 'static,
    ) -> Result<Self, String> {
        Self::run(move |job| find(&rom, &run, &known, &refused, job), wake)
    }
}

impl Task<Played> {
    /// Play `run`, a recording of the game `rom`, for the player to point at themselves
    /// in, and call `wake` when that is done.
    ///
    /// # Errors
    ///
    /// There is no thread to be had.
    pub fn to_mark(
        rom: Arc<[u8]>,
        run: GhostRun,
        wake: impl FnOnce() + Send + 'static,
    ) -> Result<Self, String> {
        Self::run(move |job| play_to_mark(&rom, &run, job), wake)
    }
}

impl<T: Send + 'static> Task<T> {
    /// Do `work`, which asks whether anybody still wants it, and call `wake` when there is
    /// an answer. `None` is for one that was asked to stop.
    ///
    /// # Errors
    ///
    /// There is no thread to be had.
    pub fn of(
        work: impl FnOnce(&dyn Fn() -> bool) -> Option<T> + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> Result<Self, String> {
        Self::run(
            |job| work(&|| job.go_on().is_err()).ok_or(Stop::Cancelled),
            wake,
        )
    }

    fn run(
        work: impl FnOnce(&Job) -> Result<T, Stop> + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> Result<Self, String> {
        let job = Arc::new(Job::default());
        let (send, answer) = channel();
        let shared = Arc::clone(&job);
        #[cfg(test)]
        let every = super::record::interval();
        // Not joined: a search that is dropped ends by itself within a frame.
        std::thread::Builder::new()
            .name("rustynes-find".into())
            .spawn(move || {
                #[cfg(test)]
                super::record::set_interval(every);
                let answer = match work(&shared) {
                    Ok(found) => Ok(found),
                    Err(Stop::Why(why)) => Err(why),
                    Err(Stop::Cancelled) => return,
                };
                // Nobody to wake when the search was dropped meanwhile.
                if send.send(answer).is_ok() {
                    wake();
                }
            })
            .map_err(|e| format!("The recording could not be looked at: {e}"))?;
        Ok(Self { job, answer })
    }
}

impl<T> Task<T> {
    /// How much of the work is done, 0 to 1.
    #[must_use]
    pub fn progress(&self) -> f32 {
        let at = |n: &AtomicU32| f64::from(n.load(Ordering::Relaxed));
        // The last twentieth is for the search itself.
        let part = at(&self.job.done) / at(&self.job.work).max(1.0);
        (part.min(1.0) * 0.95) as f32
    }

    /// The answer, or why there is none, once the work is over. The candidates of a
    /// [`Finder`] are in the order to offer them.
    pub fn collect(&self) -> Option<Result<T, String>> {
        match self.answer.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("The search failed".to_string())),
        }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.job.cancelled.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::super::player::{Kind, Mark, Source};
    use super::super::record::RunRecord;
    use super::super::tests::rom;
    use super::*;

    fn power_on() -> Movie {
        let nes = Nes::from_rom(&rom()).expect("loads");
        rustynes_core::MovieRecorder::power_on(&nes).finish()
    }

    /// Somebody playing the demo: five and a half seconds of going about its room,
    /// a second in each direction or two.
    fn walk() -> GhostRun {
        let mut movie = power_on();
        movie.frames = (0..330)
            .map(|f| {
                let mut input = FrameInput::default();
                input.p1 = match f / 30 % 8 {
                    0 | 1 => Buttons::RIGHT | Buttons::A,
                    2 => Buttons::DOWN | Buttons::A,
                    3 => Buttons::RIGHT | Buttons::A | Buttons::UP,
                    4 => Buttons::LEFT | Buttons::A,
                    5 => Buttons::UP | Buttons::A,
                    6 => Buttons::RIGHT | Buttons::DOWN | Buttons::A,
                    _ => Buttons::LEFT,
                };
                input
            })
            .collect();
        GhostRun {
            movie: Arc::new(movie),
            record: None,
        }
    }

    /// No more pictures are kept than were asked for, however long the recording is.
    #[test]
    fn no_more_pictures_than_there_should_be() {
        for frames in [300, 359, 479, 1_000, 3_600] {
            for pictures in [KEEP, KEEP_TO_MARK] {
                let plan = Plan {
                    first: 0,
                    end: frames,
                    every: 0,
                    pictures,
                };
                let kept = frames.div_ceil(plan.picture_every());
                assert!(
                    (pictures * 2 / 3..=pictures).contains(&kept),
                    "{frames}: {kept}"
                );
            }
        }
    }

    /// A pixel whose sprite the PPU cannot name is nobody's, and not slot 62's.
    #[test]
    fn a_pixel_of_no_known_sprite_is_nobodys() {
        use rustynes_core::rustynes_ppu::{SPRITE_OWNER_NONE, SPRITE_OWNER_UNKNOWN};
        let known = [0, 5, 62, 63];
        let all = known
            .into_iter()
            .chain([SPRITE_OWNER_UNKNOWN, SPRITE_OWNER_NONE]);
        assert_eq!(slots(all), 1 | 1 << 5 | 1 << 62 | 1 << 63);
        assert_eq!(slots([SPRITE_OWNER_UNKNOWN].into_iter()), 0);
    }

    /// The camera is followed from the first frame of the recording, as a ghost's is, and
    /// not from the first that is searched; and the futures belong to that same camera.
    #[test]
    fn the_camera_is_followed_from_the_start() {
        let rom = super::super::tests::climbing_rom();
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        movie.frames = vec![FrameInput::default(); 500];
        let run = GhostRun {
            movie: Arc::new(movie),
            record: None,
        };
        let plan = Plan {
            first: 200,
            end: 500,
            every: 100,
            pictures: KEEP,
        };
        let Ok(played) = play_by(plan, &rom, &run, &Job::default(), 2) else {
            panic!("it plays");
        };
        let y = |s: &Shot| s.camera.expect("a playfield").1;
        // Up to frame 180 it has been over the seam and past the top once more.
        assert!((-300..-100).contains(&y(&played.play.shots[0])));
        for (i, s) in played.play.shots.windows(2).enumerate() {
            // Now and then the game misses a vertical blank.
            assert!([0, -4].contains(&(y(&s[1]) - y(&s[0]))), "after {i}");
        }
        assert!(y(played.play.shots.last().expect("many")) < -1000);
        assert_eq!(played.play.tests.len(), 3);
        for t in &played.play.tests {
            let from = y(&played.play.shots[t.at]);
            for end in &t.ends {
                assert!((from - 64..from - 48).contains(&y(end)), "at {}", t.at);
            }
        }
    }

    /// The answer for [`walk`], worked out once.
    fn answer() -> &'static [Candidate] {
        static ANSWER: LazyLock<Vec<Candidate>> =
            LazyLock::new(|| ok(find(&rom(), &walk(), &[], &[], &Job::default())));
        &ANSWER
    }

    #[track_caller]
    fn ok(r: Result<Vec<Candidate>, Stop>) -> Vec<Candidate> {
        match r {
            Ok(found) => found,
            Err(Stop::Why(why)) => panic!("{why}"),
            Err(Stop::Cancelled) => panic!("cancelled"),
        }
    }

    /// The demo has a player of four sprites and a hazard that drifts by itself. The
    /// first answer is the player, all of it and nothing else, on every picture.
    #[test]
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn the_player_of_the_demo_is_found() {
        let found = answer();
        let first = &found[0];
        let player = Kind {
            tile: 1,
            palette: 0,
        };
        let kinds: Vec<_> = first.part.kinds.iter().collect();
        assert_eq!(kinds, [(&player, &Mark::Certain)]);
        // $10 is its X in the world, $1B on the screen; $12 its Y.
        let x = first.part.x.source;
        assert!(
            matches!(x, Source::Byte(0x10 | 0x1B)),
            "{x:?}, not the player's X"
        );
        assert_eq!(first.part.y.source, Source::Byte(0x12));
        assert_eq!(first.pictures.len(), PICTURES);
        for p in &first.pictures {
            let [left, top, right, bottom] = p.outline;
            assert_eq!((right - left, bottom - top), (16, 16), "the four sprites");
            // The outlined pixels are the player's: solid, and of its colours.
            let at = |x: i32, y: i32| &p.rgb[((y * 256 + x) * 3) as usize..][..3];
            assert_eq!(at(left, top), at(right - 1, bottom - 1));
            assert_ne!(at(left, top), at(left - 1, top), "frame {}", p.frame);
        }
        let frames: Vec<_> = first.pictures.iter().map(|p| p.frame).collect();
        assert!(frames.is_sorted() && frames[0] < 100 && frames[3] > 230);
    }

    /// Gate: one recording has one answer, on whatever thread and beside whatever
    /// else runs; and what is known or was taken back is not offered again.
    #[test]
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn the_same_recording_has_the_same_answer() {
        let mine = answer()[0].part.clone();
        let (woken, wake) = channel();
        let start = |known, refused| {
            let woken = woken.clone();
            Finder::start(rom(), walk(), known, refused, move || {
                let _ = woken.send(());
            })
            .expect("starts")
        };
        let finders = [
            start(vec![], vec![]),
            start(vec![mine.clone()], vec![]),
            start(vec![], vec![mine.clone()]),
        ];
        for _ in &finders {
            wake.recv().expect("woken");
        }
        let [same, known, refused] = finders.map(|f| {
            assert!(f.progress() > 0.94);
            f.collect().expect("over").expect("searched")
        });
        assert_eq!(same, answer());
        assert!(known.iter().chain(&refused).all(|c| !c.part.is_at(&mine)));
    }

    /// Gate: how many helpers there are changes nothing.
    #[test]
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn helpers_do_not_change_what_is_seen() {
        let seen = |helpers| {
            let Ok(p) = play(&rom(), &walk(), &Job::default(), helpers) else {
                panic!("played")
            };
            assert!(p.play.tests.is_sorted_by_key(|t| t.at));
            format!("{:?} {:?}", p.play, p.pictures.last())
        };
        let (one, three) = (seen(1), seen(3));
        assert!(one == three, "not printed: they are long");
    }

    /// Cancel is heard within a frame, wherever the search is.
    #[test]
    fn a_cancelled_search_stops_at_once() {
        let run = walk();
        for at in [0, 5, 200] {
            let job = Job::default();
            job.cancelled.store(at == 0, Ordering::Relaxed);
            std::thread::scope(|s| {
                let search = s.spawn(|| find(&rom(), &run, &[], &[], &job).is_err());
                while job.done.load(Ordering::Relaxed) < at {
                    std::thread::yield_now();
                }
                job.cancelled.store(true, Ordering::Relaxed);
                assert!(search.join().expect("no panic"), "no answer");
            });
            let done = job.done.load(Ordering::Relaxed);
            let all = job.work.load(Ordering::Relaxed);
            // This thread may be slow to ask; nobody plays three hundred frames in that.
            assert!(
                done < at + 300 && all > 2500,
                "{done} of {all}, asked at {at}"
            );
        }
        let finder = Finder::start(rom(), run, vec![], vec![], || panic!("never woken"));
        let finder = finder.expect("starts");
        assert_eq!(finder.collect(), None, "not yet");
        let job = Arc::downgrade(&finder.job);
        drop(finder);
        while job.strong_count() > 0 {
            std::thread::yield_now();
        }
    }

    #[test]
    fn what_is_looked_at_depends_on_the_length() {
        let plan = |frames: usize, state: bool| {
            let mut m = power_on();
            m.frames = vec![FrameInput::default(); frames];
            if state {
                m.start = StartPoint::SaveState(vec![]);
            }
            Plan::new(&m).map(|p| (p.first, p.end, p.every, p.work()))
        };
        assert_eq!(plan(299, false), None);
        // And that is what a kept run is chosen by (v3.8.3).
        for (frames, enough) in [(299, false), (300, true)] {
            let mut m = power_on();
            m.frames = vec![FrameInput::default(); frames];
            assert_eq!(is_long_enough(&m), enough, "{frames}");
        }
        let choose = include_str!("../app/find_ops.rs");
        assert!(
            choose
                .contains("            crate::race::find::is_long_enough(&run.movie)\n        })")
        );
        assert_eq!(plan(300, false), Some((0, 300, 12, 300 + 25 * 96)));
        assert_eq!(plan(1800, false), Some((0, 1800, 20, 1800 + 90 * 96)));
        assert_eq!(plan(3600, false), Some((0, 3600, 40, 3600 + 90 * 96)));
        // Titles are passed over as far as there is enough after them.
        assert_eq!(plan(3700, false), Some((100, 3700, 40, 3700 + 90 * 96)));
        assert_eq!(plan(200_000, false), Some((900, 4500, 40, 13_140)));
        assert_eq!(plan(200_000, true), Some((0, 3600, 40, 12_240)));
    }

    /// A run that does not play back is searched as far as it does, and not at all if
    /// that is too little; one that ends in a crash, up to there.
    #[test]
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn only_what_plays_back_is_looked_at() {
        let run = walk();
        let good = RunRecord::replayed(&rom(), &run.movie);
        let with = |r: RunRecord| GhostRun {
            record: Some(Arc::new(r)),
            ..run.clone()
        };
        let looked = |r: RunRecord| play(&rom(), &with(r), &Job::default(), 2);
        // Checkpoints are 5 frames apart here: this one is after frame 310.
        let Ok(p) = looked(good.clone().spoil(61)) else {
            panic!("300 frames and more are enough")
        };
        assert_eq!(p.play.shots.len(), 305, "up to the checkpoint before");
        assert_eq!(p.tall.len(), 305, "one for each frame");
        assert_eq!((p.play.first, p.play.tests.len()), (0, 26));
        assert!(p.play.tests.iter().all(|t| t.at < 305));
        // The last checkpoint is at the end, wherever that is: 303 is 3 after the one
        // before, which leaves the 300 that are enough.
        let mut short = (*run.movie).clone();
        short.frames.truncate(303);
        let record = RunRecord::replayed(&rom(), &short).spoil(60);
        let odd = GhostRun {
            movie: Arc::new(short),
            record: Some(Arc::new(record)),
        };
        let Ok(p) = play(&rom(), &odd, &Job::default(), 2) else {
            panic!("300 frames are enough")
        };
        assert_eq!(p.play.shots.len(), 300);
        let Err(Stop::Why(why)) = looked(good.spoil(39)) else {
            panic!("too little")
        };
        assert!(why.contains("does not play back"), "{why}");
    }

    /// A game that crashes is no fault of the version.
    #[test]
    fn a_crash_is_not_said_to_be_another_version() {
        let rom = super::super::tests::crashing_rom(200);
        let nes = Nes::from_rom(&rom).expect("loads");
        let mut movie = rustynes_core::MovieRecorder::power_on(&nes).finish();
        movie.frames = vec![FrameInput::default(); 400];
        let run = GhostRun {
            movie: Arc::new(movie),
            record: None,
        };
        let Err(Stop::Why(why)) = play(&rom, &run, &Job::default(), 1) else {
            panic!("there is nothing to search")
        };
        assert!(why.contains("crashes"), "{why}");
    }

    #[test]
    fn a_recording_that_says_nothing_has_a_reason() {
        let mut run = walk();
        Arc::make_mut(&mut run.movie).frames.truncate(200);
        let Err(Stop::Why(why)) = find(&rom(), &run, &[], &[], &Job::default()) else {
            panic!("too short")
        };
        assert!(why.contains("too short"), "{why}");
    }
}
