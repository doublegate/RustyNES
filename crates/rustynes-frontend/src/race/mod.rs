// SPDX-License-Identifier: GPL-3.0-or-later
//! Ghost racing and same-seed challenges (`T-GHOST-RACE`, v3.8.0, ADR 0053).
//!
//! A **race** is the player's run, recorded from a known start, with an
//! optional ghost beside it: a second console replaying an earlier run of the
//! same start. Everything here works with no network. The modules:
//!
//! - `map`: the per-game file naming the player's sprites, the camera and the
//!   finish line;
//! - `player`: the rule of a map that says what the player looks like and where
//!   RAM holds its place (ADR 0058);
//! - `camera`: the camera of a game whose map names none, from the scroll the PPU
//!   used;
//! - `search`: finding that rule in a recording; `find`: playing the recording for
//!   it, on a thread of its own, and the pictures the player is asked about;
//! - `clicks`: the same rule from the player pointing at themselves (ADR 0059);
//! - `challenge`: a start two people can share, its file, and the check of a
//!   finished run;
//! - `record`: a run's time and the checkpoints that say whether it still plays
//!   back, so a run outlives the version that made it;
//! - `ghost`: the second console and the cut-out of its sprites;
//! - `store`: personal bests and kept challenges in the data directory;
//! - `online` (the `race-online` feature): the daily challenge and the result
//!   board on the hosted service. It depends on the others; nothing depends on
//!   it, so a build without the feature keeps all of local racing.
//!
//! This module owns the running race: [`RaceHost`], which `EmuCore` carries and
//! calls around each persistent frame.
//!
//! # How a race sits in the produce path
//!
//! The run is an ordinary recording (`MovieUi`), started from the race's start,
//! so everything a recording already refuses (state loads, resets, RAM cheats,
//! debugger writes, run-ahead) is refused in a race with no rule of its own. The
//! ghost relies on the last of those: its camera correction needs the RAM of the
//! very frame shown. One rule is added, in `EmuCore::produce_one_frame`: no
//! rewind, because it would take the run off its own recording.
//!
//! [`RaceHost::after_frame`] runs last: after the frame's audio has been
//! taken, after the frame has been folded into the recording's attestation. So
//! the ghost can only change what is shown.
//!
//! # What a replay is made of
//!
//! The ghost, a challenge's lead-in and the check of a result replay a movie
//! exactly as movie playback and `TAStudio` do: `Movie::seek_to_start`, then
//! `FrameInput::apply_to` before every frame, the one function that gives a
//! console a frame's input. What a recorded session can hold, and how it gets
//! there:
//!
//! | | Replayed by |
//! |---|---|
//! | Four controllers, and the Four Score that polls the last two | `apply_to`; the Four Score is a hardware option |
//! | Zapper, Vaus, Power Pad, Family Trainer, mouse, keyboards, Hyper Shots, Hori Track, network controller, microphone | `apply_to` (`FrameInput::extra`), plugging in and unplugging included |
//! | Vs. coins and service button, Datach barcodes | `apply_to`. The DIP switches and the Vs. PPU are hardware options |
//! | FDS disk side | `apply_to`, but disks cannot be raced: the app offers no race for one |
//! | Data Recorder | `apply_to`, except what is on the tape. [`replayable`] refuses a run that plays one |
//! | Hardware options, Game Genie codes, mirroring override | Set at the start, and held: `MovieUi::before_frame` puts them back every frame, so none changes mid-run |
//! | Reset, power cycle, loaded state, rewind | Not in a movie. They end the race at the last checkpoint, or are refused |
//! | Header corrections (game database, per-game file) | Already in the image both consoles are built from; `same_board` compares the two |
//! | RAM and ROM edits, raw cheats, script writes | Refused while anything records |
//!
//! Core's `every_field_of_a_movie_reaches_a_replay` does not compile when a
//! field is added to the format until it has been decided there, and
//! `every_device_is_replayed_wherever_a_run_is` runs each device through all
//! three.
//!
//! # What ends a race
//!
//! While a race runs the console, its options and the recorder are the race's.
//! Faults came from each other part of the program taking them back in its own
//! way, so one place decides for every event from outside, in one of four ways:
//!
//! | Event while racing | Outcome | Where |
//! |---|---|---|
//! | Movie played or imported, branch, netplay, `TAStudio` | Refused; the race goes on | `EmuCore::session_refusal`, `EmuCore::recording_refusal` |
//! | Another race that cannot start, or a save that cannot be written | Refused; the race goes on | [`Prepared::new`], [`RaceHost::begin`], `EmuCore::start_race` |
//! | Another race that starts (Restart included) | Replaced: the unfinished run is dropped, as asked | [`RaceHost::start`] |
//! | End run, the goal, the limit, hardcore mode | Kept as the last run | [`RaceHost::stop`], [`RaceHost::cut_short`] |
//! | Reset, power cycle, loaded state, breakpoint in a frame | Kept up to the last checkpoint | `RaceHost::leave` |
//! | The recording stopped from the Movie menu | Handed over, to be saved as a movie | `EmuCore::finish_recording` |
//! | Another game, the same one reloaded, Close ROM | Handed over the same way; a run already finished is still kept | `EmuCore::end_movie_session`, [`RaceHost::unload`] |
//! | Quit | A run already finished is still kept; an unfinished one is not | `App::race_collect_result` |
//!
//! In every case the player's options are back before anything else runs, their
//! save file holds their own progress, and nothing of the race stays on show.
//! The test `every_event_from_outside_leaves_nothing_behind` walks each event in
//! each state of a race. A new way to start or end something belongs in the
//! table and in that test.
//!
//! # Native only
//!
//! The browser and mobile builds have no ghost racing; `docs/ghost-racing.md`
//! has the table.
#![allow(
    clippy::cast_possible_truncation, // screen coordinates and tile numbers
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use std::fmt::Write as _;
use std::sync::Arc;

use rustynes_core::{BoardDescription, EMULATION_EPOCH, HardwareOptions, Movie, Nes, StartPoint};

use crate::movie_ui::{MovieMode, MovieUi};

pub mod camera;
pub mod challenge;
pub mod clicks;
pub mod find;
mod ghost;
pub mod map;
#[cfg(feature = "race-online")]
pub mod online;
pub mod player;
pub mod record;
pub mod search;
pub mod store;

use camera::Eye;
use challenge::{Challenge, GoalClock, Here, start_of};
pub use ghost::Look;
use ghost::{Ghost, Ready, Step};
use map::{GhostMap, RamSampler};
use record::{Checkpoints, RunRecord, interval};

/// Ask for a priority just below the emulation thread's for the calling thread. The
/// ghost has to be made as reliably as the game it is raced against; without this a
/// busy machine starves it first. It works without a pause until its queue is full,
/// so only where that leaves most of the machine to everything else. Returns whether
/// the thread is now real-time.
#[cfg_attr(not(feature = "emu-thread"), allow(clippy::missing_const_for_fn))]
fn raise_priority() -> bool {
    // Not in tests, which run many ghosts at once beside each other.
    #[cfg(feature = "emu-thread")]
    if !cfg!(test) && std::thread::available_parallelism().is_ok_and(|n| n.get() >= 8) {
        return crate::emu_thread::raise_ghost_priority();
    }
    false
}

/// Throw away the samples `nes` has buffered, reusing `sink`.
/// (`drain_audio_into` keeps what does not fit, hence the loop.)
fn discard_audio(nes: &mut Nes, sink: &mut Vec<f32>) {
    sink.resize(4096, 0.0);
    while nes.drain_audio_into(sink) == sink.len() {}
}

/// A recorded run to race against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostRun {
    /// The recording.
    pub movie: Arc<Movie>,
    /// Its time and checkpoints, when it has them.
    pub record: Option<Arc<RunRecord>>,
}

impl GhostRun {
    /// A run from another emulation epoch, with no checkpoints to show whether
    /// it still plays back. It is raced only once the player has been told.
    #[must_use]
    pub fn is_uncheckable(&self) -> bool {
        self.movie.epoch != EMULATION_EPOCH && self.record.is_none()
    }
}

/// What the player is told before an uncheckable ghost is raced.
pub const UNCHECKED_NOTICE: &str = "This run was recorded by a version of RustyNES that emulates \
     differently, and it has no checkpoints, so nothing can tell whether its ghost still plays \
     back as it was. It may go wrong without a warning.";

/// Why nothing else may start while a race runs (`EmuCore::session_refusal`).
pub const RACE_RUNS: &str = "a ghost race is running; end the run first";
const LEFT_TIMELINE: &str = "The race ended: the game left its recorded timeline";
const CRASHED: &str = "The race ended: the game crashed";
/// The player stopped the recording itself, from the Movie menu.
pub const RECORDING_ENDED: &str = "The race ended with its recording";

/// Whether replaying `movie` frame by frame is enough to play it again.
///
/// The module's "What a replay is made of" lists what a movie holds. The one
/// input it names without holding is what is on a Data Recorder's tape.
///
/// # Errors
///
/// What is missing, in words.
pub fn replayable(movie: &Movie) -> Result<(), String> {
    let plays = |f: &rustynes_core::FrameInput| {
        f.extra
            .is_some_and(|e| e.tape == Some(rustynes_core::data_recorder::TapeMode::Playing))
    };
    if movie.frames.iter().any(plays) {
        return Err(
            "that run plays a Data Recorder tape, and a recording does not hold what is on it"
                .to_string(),
        );
    }
    Ok(())
}

/// Whether `movie` starts at `start`. An old or imported movie may not say what
/// board it was made on; `seek_to_start` then takes the one it finds, and so
/// does this.
fn starts_at(movie: &Movie, start: &Movie) -> bool {
    let mut own = start_of(movie);
    if own.board.is_none() {
        own.board = start.board;
    }
    challenge::same_start(&own, start)
}

/// What a console was built as.
#[derive(Clone, Copy, Debug)]
struct Machine {
    rom_sha256: [u8; 32],
    region: rustynes_core::Region,
    board: BoardDescription,
}

impl Machine {
    fn of(nes: &Nes) -> Self {
        Self {
            rom_sha256: *nes.rom_sha256(),
            region: nes.region(),
            board: BoardDescription::capture(nes),
        }
    }

    /// Whether the player's console was built as this one. Both are built from the
    /// image as the app loaded it, header corrections included, so this holds unless
    /// some way of loading a game forgets that; then the race is refused rather than
    /// run on two different boards.
    fn same_as(&self, player: &Self) -> Result<(), String> {
        let differs = if player.rom_sha256 != self.rom_sha256 {
            Some("another ROM")
        } else if player.region != self.region {
            Some("region")
        } else {
            player.board.first_difference(&self.board)
        };
        differs.map_or(Ok(()), |what| {
            Err(format!(
                "the ghost's console would not be the same machine as yours ({what})"
            ))
        })
    }
}

/// Everything needed to start a race, kept so it can be started again.
#[derive(Clone, Debug)]
pub struct RaceSetup {
    /// The cartridge image the player's console was built from.
    pub rom: Arc<[u8]>,
    /// Where the run starts: a movie with no frames.
    pub start: Arc<Movie>,
    /// The run to race against.
    pub ghost: Option<GhostRun>,
    /// The player has seen [`UNCHECKED_NOTICE`] and wants the ghost anyway.
    pub accept_unchecked: bool,
    /// How to draw it.
    pub map: Arc<GhostMap>,
    /// The finish condition; `None` for a run the player ends by hand.
    pub goal: Option<String>,
    /// The longest run, in frames.
    pub limit_frames: Option<u32>,
    /// The challenge being run, if it is one.
    pub challenge: Option<Arc<Challenge>>,
    /// The file name of `ghost` among the kept runs, if it is one of them.
    pub kept: Option<String>,
}

impl RaceSetup {
    /// A run from power-on under the options `nes` has now, as Record does.
    #[must_use]
    pub fn from_console(rom: Arc<[u8]>, nes: &Nes, map: Arc<GhostMap>) -> Self {
        let mut start = start_of(&rustynes_core::MovieRecorder::power_on(nes).finish());
        // A recording runs at stock timing (`MovieUi::start_recording_power_on`).
        start.options.extra_scanlines = 0;
        Self {
            rom,
            start: Arc::new(start),
            ghost: None,
            accept_unchecked: false,
            goal: map.goal.clone(),
            limit_frames: map.limit_frames,
            map,
            challenge: None,
            kept: None,
        }
    }

    /// The same run under `options`, at the stock timing a recording has.
    #[must_use]
    pub fn with_options(mut self, options: &HardwareOptions) -> Self {
        let start = Arc::make_mut(&mut self.start);
        start.options = options.clone();
        start.options.extra_scanlines = 0;
        self
    }

    /// A race against `run`, from the point it starts at.
    #[must_use]
    pub fn against(rom: Arc<[u8]>, run: GhostRun, map: Arc<GhostMap>) -> Self {
        // A run's own goal, which a challenge may have set, or that it had none;
        // the map's only for a recording that says nothing about it.
        let record = run.record.as_ref();
        let goal = record.map_or_else(|| map.goal.clone(), |r| r.goal.clone());
        // What the recording of this race will say, so that it can be raced too.
        let mut start = start_of(&run.movie);
        if start.board.is_none() {
            start.board = crate::hdpack_off::console(Nes::from_rom(&rom))
                .ok()
                .map(|n| BoardDescription::capture(&n));
        }
        // And its own limit and challenge; the map's limit, for a recording that has none
        // of its own, does not end the race before the ghost is home.
        let of = record.and_then(|r| r.challenge.as_ref());
        let challenge = of.and_then(|of| Challenge::from_run(&rom, &run.movie, goal.clone(), of));
        let length = u32::try_from(run.movie.len()).unwrap_or(u32::MAX);
        let limit_frames = of.map_or_else(
            || map.limit_frames.map(|limit| limit.max(length)),
            |of| Some(of.limit_frames),
        );
        Self {
            rom,
            start: Arc::new(start),
            ghost: Some(run),
            accept_unchecked: false,
            goal,
            limit_frames,
            map,
            challenge: challenge.map(Arc::new),
            kept: None,
        }
    }

    /// A run of `challenge`.
    ///
    /// # Errors
    ///
    /// The challenge is for another ROM, or this version cannot rebuild its
    /// start ([`Challenge::start_movie`]).
    pub fn for_challenge(
        rom: Arc<[u8]>,
        challenge: Arc<Challenge>,
        map: Arc<GhostMap>,
    ) -> Result<Self, String> {
        Self::for_challenge_while(rom, challenge, map, &|| true)
    }

    /// [`Self::for_challenge`], given up within a frame once `wanted` says no.
    ///
    /// # Errors
    ///
    /// As [`Self::for_challenge`], or [`challenge::NOT_WANTED`].
    pub fn for_challenge_while(
        rom: Arc<[u8]>,
        challenge: Arc<Challenge>,
        map: Arc<GhostMap>,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Self, String> {
        // First, for the start can take minutes to rebuild.
        if let Some(goal) = &challenge.goal {
            map::check_goal_reads(goal)?;
        }
        Ok(Self {
            start: Arc::new(challenge.start_movie_while(&rom, wanted)?),
            rom,
            ghost: None,
            accept_unchecked: false,
            goal: challenge.goal.clone(),
            limit_frames: Some(challenge.limit_frames),
            map,
            challenge: Some(challenge),
            kept: None,
        })
    }

    /// A run of the challenge that starts where the game is ([`Here`]), at once.
    ///
    /// # Errors
    ///
    /// The goal cannot be used, or `rom` is another game.
    pub fn from_here(
        rom: Arc<[u8]>,
        here: Here,
        goal: Option<String>,
        limit_frames: u32,
        map: Arc<GhostMap>,
    ) -> Result<Self, String> {
        if let Some(goal) = &goal {
            map::check_goal_reads(goal)?;
        }
        let (challenge, start) = here.challenge(&rom, goal, limit_frames)?;
        Ok(Self {
            start: Arc::new(start),
            rom,
            ghost: None,
            accept_unchecked: false,
            goal: challenge.goal.clone(),
            limit_frames: Some(limit_frames),
            map,
            challenge: Some(Arc::new(challenge)),
            kept: None,
        })
    }

    /// The same race against `run`.
    ///
    /// # Errors
    ///
    /// `run` does not start where this race does.
    pub fn with_ghost(mut self, run: GhostRun) -> Result<Self, String> {
        if !starts_at(&run.movie, &self.start) {
            return Err("that run starts somewhere else, so it cannot race this one".to_string());
        }
        self.ghost = Some(run);
        self.kept = None;
        // What the player accepted was the last one.
        self.accept_unchecked = false;
        Ok(self)
    }
}

/// A race that can begin: everything about it is checked, and its ghost is at work.
///
/// All that takes a console or a replay happens here, before anybody holds
/// the emulator, because the game, its sound and the window wait for whoever does.
pub struct Prepared {
    setup: Arc<RaceSetup>,
    goal: Option<GoalClock>,
    ghost: Option<Ghost>,
    ghost_state: GhostState,
    /// What the ghost's console is, or one that tried the start for a race without.
    machine: Machine,
}

impl Prepared {
    /// Make every check the player's console would, on another, so that a refusal
    /// leaves the player's game running.
    ///
    /// # Errors
    ///
    /// The reason the race cannot start.
    pub fn new(setup: Arc<RaceSetup>) -> Result<Self, String> {
        // A recording always runs at stock timing, so it could not keep step
        // with a movie that does not.
        if setup.start.options.extra_scanlines != 0 {
            return Err("that run was made with extra scanlines, so it cannot be raced".into());
        }
        let goal = setup.goal.as_deref().map(GoalClock::new).transpose()?;
        let (machine, ghost, ghost_state) = match &setup.ghost {
            None => {
                let mut other = crate::hdpack_off::console(Nes::from_rom(&setup.rom))
                    .map_err(|e| e.to_string())?;
                setup
                    .start
                    .seek_to_start(&mut other)
                    .map_err(|e| e.to_string())?;
                (Machine::of(&other), None, GhostState::Off)
            }
            Some(g) if !starts_at(&g.movie, &setup.start) => {
                return Err("that run starts somewhere else".to_string());
            }
            Some(g) if g.movie.is_empty() => return Err("that run has no frames".to_string()),
            Some(g) if g.is_uncheckable() && !setup.accept_unchecked => {
                return Err(UNCHECKED_NOTICE.to_string());
            }
            Some(g) => {
                let (movie, record) = (Arc::clone(&g.movie), g.record.clone());
                let state = if g.is_uncheckable() {
                    GhostState::Unchecked
                } else {
                    GhostState::Racing
                };
                replayable(&movie)?;
                let map = Arc::clone(&setup.map);
                let (machine, ghost) = Ghost::new(&setup.rom, movie, record, map)?;
                (machine, Some(ghost), state)
            }
        };
        Ok(Self {
            setup,
            goal,
            ghost,
            ghost_state,
            machine,
        })
    }

    /// Whether it was made ready on the machine `nes` is.
    ///
    /// # Errors
    ///
    /// What differs.
    pub fn fits(&self, nes: &Nes) -> Result<(), String> {
        self.machine.same_as(&Machine::of(nes))
    }
}

/// Why a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaceEnd {
    /// The goal was reached.
    Finished,
    /// The frame limit passed first.
    OutOfTime,
    /// The player ended it.
    Stopped,
}

/// A run that ended with its recording intact.
#[derive(Clone, Debug)]
pub struct RaceResult {
    /// Why it ended.
    pub end: RaceEnd,
    /// The run. Its start is the race's, and its length is its time.
    pub movie: Arc<Movie>,
    /// Its time and checkpoints.
    pub record: Arc<RunRecord>,
    /// The race it was a run of.
    pub setup: Arc<RaceSetup>,
    /// The ghost's length in frames, when there was one.
    pub ghost_frames: Option<usize>,
    /// How the ghost was doing at the end.
    pub ghost: GhostState,
}

impl RaceResult {
    /// The run, to be raced against.
    #[must_use]
    pub fn as_ghost(&self) -> GhostRun {
        GhostRun {
            movie: Arc::clone(&self.movie),
            record: Some(Arc::clone(&self.record)),
        }
    }

    /// The kept run this one was against, if it did not play back exactly.
    #[must_use]
    pub fn diverged_run(&self) -> Option<String> {
        diverged_run(self.ghost, &self.setup)
    }
}

/// The challenge a run counts for. One that was ended before the goal has a record with
/// no goal, and is no run of a challenge that has one.
fn of_challenge(setup: &RaceSetup, record: &RunRecord) -> Option<record::RunOf> {
    let challenge = setup.challenge.as_ref()?;
    (record.goal == challenge.goal).then(|| challenge.of_run())
}

fn diverged_run(ghost: GhostState, setup: &RaceSetup) -> Option<String> {
    let diverged = matches!(ghost, GhostState::Diverged(_));
    setup.kept.clone().filter(|_| diverged)
}

/// How the ghost is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GhostState {
    /// There is none, or it was turned off.
    #[default]
    Off,
    /// It is being drawn, and every frame of it has been confirmed or is from
    /// this emulation epoch.
    Racing,
    /// It is being drawn, and nothing can confirm it ([`UNCHECKED_NOTICE`]).
    Unchecked,
    /// Its recording has ended.
    Done,
    /// It stopped matching its checkpoints, the first of them at this frame,
    /// and is no longer drawn.
    Diverged(usize),
}

/// The running race.
struct RaceSession {
    setup: Arc<RaceSetup>,
    ghost: Option<Ghost>,
    ghost_state: GhostState,
    /// This frame's ghost was not ready ([`Step::Late`]).
    ghost_late: bool,
    /// How many were not.
    late_frames: u32,
    checkpoints: Checkpoints,
    goal: Option<GoalClock>,
    frames: u32,
    /// `Nes::timeline_generation` at the start: it moves when a state load, a
    /// rewind, a reset or a power cycle takes the console off this run.
    generation: u64,
    ram: RamSampler,
    /// Follows the player's camera, for a map that does not say where it is.
    eye: Eye,
    /// The player's own options, put back when the race ends.
    player_options: HardwareOptions,
}

impl RaceSession {
    /// Whether the player's camera has to be found by looking at each picture.
    fn looks(&self) -> bool {
        self.ghost.is_some() && self.setup.map.has_seen_camera()
    }
}

/// What the panel shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // separate facts, each a line in the window
pub struct RaceStatus {
    /// A race is running.
    pub active: bool,
    /// It has not begun: the ghost is taking its head start.
    pub getting_ready: bool,
    /// Frames run.
    pub frames: u32,
    /// The ghost's length, while there is a ghost.
    pub ghost_frames: Option<usize>,
    /// How it is doing.
    pub ghost: GhostState,
    /// This computer has not made the ghost's frame in time, so it is not drawn
    /// until it has caught up.
    pub ghost_late: bool,
    /// The race can be started again.
    pub can_restart: bool,
    /// The last result: how it ended and its length.
    pub last: Option<(RaceEnd, usize)>,
    /// The last thing worth telling the player.
    pub note: String,
}

/// The race, as far as the clock over the picture shows it ([`RaceHost::clock`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// It has not begun.
    pub getting_ready: bool,
    /// Frames run.
    pub frames: u32,
    /// There is a ghost, and a map to draw it by.
    pub has_ghost: bool,
    /// This computer has not made its frame in time.
    pub ghost_late: bool,
}

/// The race slot `EmuCore` carries: at most one running race, and the last
/// result.
#[derive(Default)]
pub struct RaceHost {
    session: Option<RaceSession>,
    /// The last race started, for Restart.
    setup: Option<Arc<RaceSetup>>,
    last: Option<RaceResult>,
    /// The results the app has not collected yet ([`Self::take_result`]), oldest
    /// first: more than one when a short race follows another between two
    /// redraws. They outlive the game they are of, so that no finished run is
    /// lost with it.
    pending: Vec<RaceResult>,
    note: String,
    /// How the player wants a ghost drawn.
    pub look: Look,
    /// `Nes::timeline_generation` when the last run ended with its result, until the next
    /// race: see [`Self::restart_loses_nothing`].
    ended_at: Option<u64>,
}

impl RaceHost {
    /// A race is running.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.session.is_some()
    }

    /// Whether a key pressed by mistake may restart the race: one is running, or its run
    /// has ended and the game is still where that left it. Once the game was reset,
    /// loaded or put in another state it is the player's again, and only the window or
    /// the menu throws it away for a race.
    #[must_use]
    pub fn restart_loses_nothing(&self, nes: &Nes) -> bool {
        self.is_active() || self.ended_at == Some(nes.timeline_generation())
    }

    /// What the clock over the picture shows; `None` without a race.
    #[must_use]
    pub fn clock(&self) -> Option<Clock> {
        let s = self.session.as_ref()?;
        Some(Clock {
            getting_ready: self.is_getting_ready(),
            frames: s.frames,
            has_ghost: s.ghost.is_some() && s.setup.map.draws(),
            ghost_late: s.ghost_late && s.setup.map.draws(),
        })
    }

    /// The last race started.
    #[must_use]
    pub fn setup(&self) -> Option<Arc<RaceSetup>> {
        self.setup.clone()
    }

    /// The last result.
    #[must_use]
    pub const fn last(&self) -> Option<&RaceResult> {
        self.last.as_ref()
    }

    /// Whether [`Self::take_result`] has one.
    #[must_use]
    pub const fn has_result(&self) -> bool {
        !self.pending.is_empty()
    }

    /// The oldest result not handed over yet: so the app can keep each personal
    /// best once.
    pub fn take_result(&mut self) -> Option<RaceResult> {
        (!self.pending.is_empty()).then(|| self.pending.remove(0))
    }

    /// The kept run being raced, if it has turned out not to play back exactly.
    #[must_use]
    pub fn diverged_run(&self) -> Option<String> {
        let s = self.session.as_ref()?;
        diverged_run(s.ghost_state, &s.setup)
    }

    /// Tells whether the ghost's thread has ended, also after the race has: letting go
    /// of a ghost does not wait for it. For `benches/frame_turn.rs`.
    pub fn ghost_has_ended(&self) -> impl Fn() -> bool + 'static {
        let ghost = self.session.as_ref().and_then(|s| s.ghost.as_ref());
        let ended = ghost.map(Ghost::worker_has_ended);
        move || ended.as_ref().is_none_or(|ended| ended())
    }

    /// Whether a performance log is written: without one the ghost measures nothing.
    pub fn measure(&self, on: bool) {
        if let Some(ghost) = self.session.as_ref().and_then(|s| s.ghost.as_ref()) {
            ghost.measure(on);
        }
    }

    /// The race's own part of a row of the performance log.
    pub fn fill_perf(&self, perf: &mut crate::perf::RacePerf) {
        let Some(s) = self.session.as_ref() else {
            return;
        };
        perf.race = if self.is_getting_ready() {
            "ready"
        } else {
            "racing"
        };
        perf.frames = s.frames;
        perf.ghost = match s.ghost_state {
            GhostState::Off => "none",
            GhostState::Racing => "racing",
            GhostState::Unchecked => "unchecked",
            GhostState::Done => "done",
            GhostState::Diverged(_) => "diverged",
        };
        perf.ghost_late = s.late_frames;
        if let Some(ghost) = &s.ghost {
            (perf.ghost_ahead, perf.ghost_frame) = ghost.cost();
        }
    }

    /// What the panel shows.
    #[must_use]
    pub fn status(&self) -> RaceStatus {
        let s = self.session.as_ref();
        RaceStatus {
            active: s.is_some(),
            getting_ready: self.is_getting_ready(),
            frames: s.map_or(0, |s| s.frames),
            ghost_frames: s.and_then(|s| {
                s.ghost
                    .as_ref()
                    .and(s.setup.ghost.as_ref())
                    .map(|g| g.movie.len())
            }),
            ghost: s.map_or(GhostState::Off, |s| s.ghost_state),
            // A ghost that is not drawn at all is not "hidden until it catches up".
            ghost_late: s.is_some_and(|s| s.ghost_late && s.setup.map.draws()),
            can_restart: self.setup.is_some(),
            last: self.last.as_ref().map(|r| (r.end, r.movie.len())),
            note: self.note.clone(),
        }
    }

    /// Start a race: put the player's console at the start, begin recording,
    /// and stand the ghost beside it. A race already running is abandoned.
    ///
    /// [`Prepared::new`] and [`Self::begin`] in one, for a caller that keeps nobody
    /// waiting.
    ///
    /// # Errors
    ///
    /// The reason it cannot start. The console, any movie and a race already
    /// running are then as they were.
    pub fn start(
        &mut self,
        nes: &mut Nes,
        movie: &mut MovieUi,
        setup: Arc<RaceSetup>,
    ) -> Result<(), String> {
        self.begin(nes, movie, Prepared::new(setup)?)
    }

    /// Start the race that is ready.
    ///
    /// # Errors
    ///
    /// As [`Self::start`].
    pub fn begin(
        &mut self,
        nes: &mut Nes,
        movie: &mut MovieUi,
        race: Prepared,
    ) -> Result<(), String> {
        if movie.mode() != MovieMode::Idle && !self.is_active() {
            return Err("stop the movie first".to_string());
        }
        race.fits(nes)?;
        let Prepared {
            setup,
            goal,
            ghost,
            ghost_state,
            ..
        } = race;
        self.abandon(Some(nes), movie, "");
        let player_options = HardwareOptions::capture(nes);
        setup.start.seek_to_start(nes).map_err(|e| e.to_string())?;
        match setup.start.start {
            StartPoint::PowerOn => movie.start_recording_power_on(nes, true),
            StartPoint::SaveState(_) => movie.start_recording_branch(nes, true),
        }
        self.session = Some(RaceSession {
            ghost,
            ghost_state,
            ghost_late: false,
            late_frames: 0,
            checkpoints: Checkpoints::default(),
            goal,
            frames: 0,
            generation: nes.timeline_generation(),
            ram: RamSampler::default(),
            eye: Eye::default(),
            player_options,
            setup: Arc::clone(&setup),
        });
        self.setup = Some(setup);
        self.ended_at = None;
        self.note.clear();
        Ok(())
    }

    /// The map of the ghost that is racing now, if it is one `RustyNES` found: what "That's
    /// not me" is about. None for a race without a ghost, or whose ghost was turned off.
    #[must_use]
    pub fn found_ghost(&self) -> Option<Arc<GhostMap>> {
        let race = self.session.as_ref().filter(|s| s.ghost.is_some())?;
        Some(Arc::clone(&race.setup.map)).filter(|m| m.is_found())
    }

    /// Take the ghost off the screen; the run goes on.
    pub fn ghost_off(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.ghost = None;
            s.ghost_state = GhostState::Off;
            s.ghost_late = false;
        }
    }

    /// The options the player had before the race under way.
    #[must_use]
    pub fn player_options(&self) -> Option<&HardwareOptions> {
        self.session.as_ref().map(|s| &s.player_options)
    }

    /// End the run by hand, keeping it as the last result.
    pub fn stop(&mut self, nes: &mut Nes, movie: &mut MovieUi) {
        // As `after_frame` would find, had another frame run.
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.generation != nes.timeline_generation())
        {
            self.leave(nes, movie, LEFT_TIMELINE);
            return;
        }
        self.finish(nes, movie, RaceEnd::Stopped);
    }

    /// End the run for `why`, which the player did not choose: kept as
    /// [`Self::stop`] keeps it.
    pub fn cut_short(&mut self, nes: &mut Nes, movie: &mut MovieUi, why: &str) {
        self.stop(nes, movie);
        self.note = why.to_string();
    }

    /// The console is no longer where the run was: a reset, a power cycle, a
    /// loaded state, a breakpoint or a crash part-way through a frame. What was
    /// recorded up to the last checkpoint is still a run, and is kept as the last
    /// one.
    fn leave(&mut self, nes: &mut Nes, movie: &mut MovieUi, why: &str) {
        let Some(s) = self.session.take() else {
            return;
        };
        let run = movie.finish_recording();
        Self::give_back_options(&s.player_options, nes);
        self.note = why.to_string();
        let whole = s.frames as usize / interval() * interval();
        let Some(mut run) = run.filter(|m| whole > 0 && m.len() >= whole) else {
            return;
        };
        run.cut_at(whole);
        run.start = s.setup.start.start.clone();
        let _ = write!(
            self.note,
            ". The {whole} frames before that are the last run"
        );
        // A whole number of checkpoints, so the console is not asked for one.
        let mut record = s.checkpoints.finish(nes, &run, None);
        record.challenge = of_challenge(&s.setup, &record);
        let result = RaceResult {
            end: RaceEnd::Stopped,
            movie: Arc::new(run),
            record: Arc::new(record),
            ghost_frames: s.setup.ghost.as_ref().map(|g| g.movie.len()),
            ghost: s.ghost_state,
            setup: s.setup,
        };
        self.pending.push(result.clone());
        self.last = Some(result);
    }

    /// Forget everything about the game being unloaded, except a result the app
    /// has yet to collect. The unfinished recording is left for
    /// `EmuCore::end_movie_session` to offer for saving.
    pub fn unload(&mut self) {
        *self = Self {
            pending: std::mem::take(&mut self.pending),
            look: self.look,
            ..Self::default()
        };
    }

    /// The ghost is taking its head start, so the race has not begun.
    #[must_use]
    pub fn is_getting_ready(&self) -> bool {
        let ghost = self.session.as_ref().and_then(|s| s.ghost.as_ref());
        ghost.is_some_and(Ghost::is_getting_ready)
    }

    /// Call instead of producing a frame: true while the race must wait for the
    /// ghost's first frames, about a tenth of a second in which the player's
    /// console does not move and `picture` (what was on show) is dimmed.
    pub fn get_ready(&mut self, picture: &mut [u8]) -> bool {
        let Some(s) = self.session.as_mut() else {
            return false;
        };
        match s.ghost.as_mut().map_or(Ready::Yes, Ghost::get_ready) {
            Ready::Yes => false,
            Ready::Waiting => true,
            Ready::First => {
                for px in picture.as_chunks_mut::<4>().0 {
                    for c in &mut px[..3] {
                        *c /= 3;
                    }
                }
                true
            }
        }
    }

    /// Wait for the ghost here and now (`Ghost::finish_getting_ready`).
    pub fn finish_getting_ready(&mut self) {
        if let Some(ghost) = self.session.as_mut().and_then(|s| s.ghost.as_mut()) {
            ghost.finish_getting_ready();
        }
    }

    /// Call before each persistent frame, once its input is latched.
    pub fn before_frame(&mut self, nes: &mut Nes) {
        if let Some(s) = self.session.as_mut() {
            s.ram.sample(&s.setup.map, nes);
            nes.set_sprite_owner_capture(s.looks());
        }
    }

    /// Call after each persistent frame, when nothing else will read
    /// `picture` but the presenter. `interrupted` says a breakpoint stopped
    /// the frame part-way.
    pub fn after_frame(
        &mut self,
        nes: &mut Nes,
        movie: &mut MovieUi,
        picture: &mut [u8],
        interrupted: bool,
    ) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        if !movie.is_recording() {
            // Stopped through the movie menu, which has the recording.
            self.abandon(Some(nes), movie, RECORDING_ENDED);
            return;
        }
        if interrupted || nes.timeline_generation() != s.generation {
            self.leave(nes, movie, LEFT_TIMELINE);
            return;
        }
        if nes.is_jammed() {
            // `run_frame` came back early, so nothing was reached in this frame.
            self.leave(nes, movie, CRASHED);
            return;
        }
        s.frames += 1;
        s.checkpoints.frame(nes, s.frames);
        let view = if s.looks() { s.eye.look(nes) } else { None };
        if let Some(ghost) = s.ghost.as_mut() {
            let step = ghost.step();
            s.ghost_late = step == Step::Late;
            s.late_frames += u32::from(s.ghost_late);
            match step {
                // Not drawn, and the race goes on.
                Step::Late => {}
                Step::Shown => {
                    if let Some(player) = s.ram.shown(&s.setup.map) {
                        ghost.draw(
                            &s.setup.map,
                            &player,
                            view.as_ref(),
                            nes,
                            self.look,
                            picture,
                        );
                    }
                }
                Step::Over => s.ghost_state = GhostState::Done,
                Step::Crashed(at) => {
                    // It runs ahead, so not the frame the race is at.
                    self.note = format!(
                        "The ghost was stopped: the game crashed at frame {at} of its recording"
                    );
                    s.ghost_state = GhostState::Off;
                    s.ghost = None;
                }
                Step::Diverged(at) => {
                    s.ghost_state = GhostState::Diverged(at);
                    s.ghost = None;
                    let by = s.setup.ghost.as_ref().and_then(|g| g.record.as_ref());
                    let by = by.map_or("?", |r| r.version.as_str());
                    self.note = format!(
                        "The ghost was stopped: this recording (made with v{by}) no longer plays \
                         back exactly on this version. Its time still stands."
                    );
                }
            }
        }
        if s.goal.as_mut().is_some_and(|g| g.reached(nes)) {
            self.finish(nes, movie, RaceEnd::Finished);
        } else if s.setup.limit_frames.is_some_and(|l| s.frames >= l) {
            self.finish(nes, movie, RaceEnd::OutOfTime);
        }
    }

    fn finish(&mut self, nes: &mut Nes, movie: &mut MovieUi, end: RaceEnd) {
        let Some(s) = self.session.take() else {
            return;
        };
        let Some(mut run) = movie.finish_recording().filter(|m| !m.is_empty()) else {
            // Stopped through the movie menu, or ended before its first frame:
            // nothing to keep, and the options go back all the same.
            Self::give_back_options(&s.player_options, nes);
            self.note = "The run was ended with nothing recorded".to_string();
            return;
        };
        // A recording from a state embeds its own snapshot of the state it was
        // restored from. The run keeps the race's copy, so runs of one start
        // compare equal there.
        run.start = s.setup.start.start.clone();
        let ghost_frames = s.setup.ghost.as_ref().map(|g| g.movie.len());
        let goal = s.setup.goal.clone().filter(|_| end == RaceEnd::Finished);
        // Before the options go back: they may rewrite nothing the hash reads,
        // but the record is of the run as it ended.
        let mut record = s.checkpoints.finish(nes, &run, goal);
        record.challenge = of_challenge(&s.setup, &record);
        Self::give_back_options(&s.player_options, nes);
        self.ended_at = Some(nes.timeline_generation());
        // Why the ghost went, if it did, is news whenever the run ends.
        let ghost = matches!(s.ghost_state, GhostState::Diverged(_))
            .then(|| std::mem::take(&mut self.note));
        self.note = match end {
            RaceEnd::Finished => format!("Finished in {} frames", run.len()),
            RaceEnd::OutOfTime => "Out of time".to_string(),
            RaceEnd::Stopped => format!("Run ended after {} frames", run.len()),
        };
        if let Some(ghost) = ghost {
            let _ = write!(self.note, ". {ghost}");
        }
        let result = RaceResult {
            end,
            movie: Arc::new(run),
            record: Arc::new(record),
            setup: s.setup,
            ghost_frames,
            ghost: s.ghost_state,
        };
        self.pending.push(result.clone());
        self.last = Some(result);
    }

    /// Drop the running race without a result.
    pub fn abandon(&mut self, nes: Option<&mut Nes>, movie: &mut MovieUi, note: &str) {
        if let Some(s) = self.session.take() {
            let _ = movie.finish_recording();
            if let Some(nes) = nes {
                Self::give_back_options(&s.player_options, nes);
            }
            self.note = note.to_string();
        }
    }

    fn give_back_options(player: &HardwareOptions, nes: &mut Nes) {
        nes.set_sprite_owner_capture(false);
        // The codes were valid when captured from this console.
        let restored = player.restore_after_playback(nes);
        if let Err(e) = &restored {
            eprintln!("rustynes: the race's options were not given back: {e}");
        }
        debug_assert!(restored.is_ok(), "player options re-apply");
    }
}

#[cfg(test)]
pub use tests::{a_part, a_taped_and_a_plain_run, waiting};

#[cfg(test)]
mod tests {
    //! The local path end to end, with no network: record, race, restart, keep a
    //! best, exchange a challenge. Run on the purpose-built
    //! `tests/roms/ghost/ghost_demo.nes` (CC0) and its example map.
    //!
    //! # Keep them short
    //!
    //! A frame costs 40 ms where CI measures coverage, and six times that while
    //! three other threads run frames too, because they all count in the same
    //! memory. So a test asks for a [`first_run`] instead of playing one, runs
    //! only the frames that show its fault, and has checkpoints five frames apart
    //! (`record::interval`) unless it calls `record::shipped_interval`. The few
    //! long ones are left out of the coverage job; the `test` job runs them all.
    // One index drives two consoles; the extensions are ones this module writes.
    #![allow(clippy::many_single_char_names, clippy::needless_range_loop)]
    #![allow(clippy::case_sensitive_file_extension_comparisons)]

    use std::path::PathBuf;
    use std::sync::{LazyLock, OnceLock};

    use rustynes_core::rustynes_mappers::Mmc5Revision;
    use rustynes_core::{Buttons, PowerOnRam};

    use super::challenge::{ChallengeStart, verify_run};
    use super::store::{
        KEEP_CHALLENGES, KEEP_RUNS, Kept, RaceStore, load_challenge, load_run, save_run,
    };
    use super::*;
    use crate::config::ExpansionDevice;
    use crate::emu::{EmuCore, FrameInputs, FrameSinks};

    /// More frames than any run here takes, so no loop can run away.
    const FRAME_CAP: usize = 1200;

    fn fixture(name: &str) -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/roms/ghost")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    pub(super) fn rom() -> Arc<[u8]> {
        static ROM: LazyLock<Arc<[u8]>> = LazyLock::new(|| fixture("ghost_demo.nes").into());
        ROM.clone()
    }

    /// The map as it is given out with the demo: the goal is the post at X 480,
    /// four seconds away.
    pub(super) fn example_map() -> Arc<GhostMap> {
        static MAP: LazyLock<Arc<GhostMap>> = LazyLock::new(|| {
            let nes = Nes::from_rom(&rom()).expect("loads");
            let text = String::from_utf8(fixture("ghost_demo.toml")).expect("text");
            Arc::new(GhostMap::parse_for(&text, nes.rom_sha256()).expect("the map is valid"))
        });
        MAP.clone()
    }

    /// The same with the goal a few steps from the start, at X 44.
    fn demo_map() -> Arc<GhostMap> {
        let mut map = (*example_map()).clone();
        // Y is 120 once the game has set it; before that RAM may be anything.
        map.goal = Some("0xH0010=44_0xH0012=120".to_string());
        Arc::new(map)
    }

    /// The demo's player as "Find my character" has it: its X in the world, its Y on
    /// the screen, and the look of its sprites. Nothing about the camera or the room.
    pub(super) fn found_map() -> Arc<GhostMap> {
        use player::{Axis, Kind, Mark, Part, Source};
        let axis = |at, world| Axis {
            source: Source::Byte(at),
            world,
            offset: 0,
        };
        let look = Kind {
            tile: 1,
            palette: 0,
        };
        let part = Part {
            x: axis(0x10, true),
            y: axis(0x12, false),
            kinds: [(look, Mark::Certain)].into(),
        };
        let mut map = GhostMap::of_player(sha(), vec![part]);
        map.goal = demo_map().goal.clone();
        Arc::new(map)
    }

    /// The map that comes of clicking the demo's player ([`clicks`]).
    fn marked_map() -> Arc<GhostMap> {
        let mut map = GhostMap::of_player(sha(), vec![clicks::tests::part_from_clicks()]);
        map.goal = demo_map().goal.clone();
        Arc::new(map)
    }

    fn core() -> EmuCore {
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom()).expect("loads"));
        core
    }

    fn inputs(buttons: Buttons) -> FrameInputs {
        FrameInputs {
            buttons: [
                buttons,
                Buttons::empty(),
                Buttons::empty(),
                Buttons::empty(),
            ],
            four_score: false,
            microphone: false,
            rewind_held: false,
            hardcore_blocked: false,
            run_ahead: 0,
            expansion: ExpansionDevice::None,
            mouse_nes: (u16::MAX, u16::MAX),
            mouse_pressed: false,
            turbo_mask: Buttons::empty(),
            turbo_period: 1,
            opposing_directions: false,
            power_pad: 0,
            mouse_delta: (0, 0),
            mouse_right: false,
            mouse_sensitivity: 0,
            family_keyboard: [0; 9],
            konami_hyper_shot: 0,
            bandai_hyper_shot: 0,
            network_keys: 0,
        }
    }

    /// Collects what would reach the speakers.
    #[derive(Default)]
    struct Speakers(Vec<f32>);

    impl crate::audio::AudioSink for Speakers {
        fn push_samples(&mut self, samples: &[f32]) {
            self.0.extend_from_slice(samples);
        }
        fn sample_rate(&self) -> u32 {
            44_100
        }
    }

    fn frame_with(core: &mut EmuCore, inputs: &FrameInputs, out: &mut Speakers) {
        core.latch(inputs);
        core.produce_one_frame(
            inputs,
            &mut FrameSinks {
                audio: Some(out),
                #[cfg(feature = "retroachievements")]
                ra: None,
            },
        );
    }

    fn frame(core: &mut EmuCore, buttons: Buttons) {
        frame_with(core, &inputs(buttons), &mut Speakers::default());
    }

    fn start(core: &mut EmuCore, setup: RaceSetup) -> Result<(), String> {
        let nes = core.nes.as_mut().expect("loaded");
        core.race.start(nes, &mut core.movie, Arc::new(setup))?;
        while core.race.get_ready(&mut []) {}
        Ok(())
    }

    /// The race waits for its ghost without anything being run in its place: the
    /// player's console stands still, the picture is dimmed once, and no frame is
    /// counted. (Until v3.7.x the ghost's first frames ran inside `start`, which
    /// froze the picture for 100 ms and more.)
    #[test]
    fn the_player_waits_with_a_dimmed_picture_until_the_ghost_is_ready() {
        record::shipped_interval();
        // A recording of 722 frames, with the record it was released with.
        let run = load_run(&old_run().1).expect("loads");
        let mut core = core();
        for _ in 0..5 {
            frame(&mut core, Buttons::empty());
        }
        let raced = RaceSetup::against(rom(), run, demo_map());
        let nes = core.nes.as_mut().unwrap();
        core.race
            .start(nes, &mut core.movie, Arc::new(raced))
            .unwrap();
        let at = core.nes.as_ref().unwrap().cycle();
        let shown = core.present_fb.clone();
        assert!(shown.iter().any(|&p| p > 2));
        frame(&mut core, Buttons::RIGHT);
        assert!(core.race_held_frame && core.race.status().getting_ready);
        for (now, was) in core.present_fb.chunks(4).zip(shown.chunks(4)) {
            assert_eq!(now, [was[0] / 3, was[1] / 3, was[2] / 3, was[3]]);
        }
        assert_eq!(core.race.status().frames, 0, "the race has not begun");
        assert_eq!(core.nes.as_ref().unwrap().cycle(), at, "nor has the player");
        frame(&mut core, Buttons::RIGHT);
        assert!(!core.race_held_frame && !core.race.status().getting_ready);
        assert_eq!(core.race.status().frames, 1);
    }

    /// "Get ready" does not starve the speakers: the sound device goes on taking its 735
    /// samples a frame out of a queue that holds four frames, and never finds it short.
    /// Until v3.8.2 the held turns gave it nothing.
    #[test]
    fn getting_ready_does_not_run_the_sound_dry() {
        struct Device(crate::audio::SampleQueue);
        impl crate::audio::AudioSink for Device {
            fn push_samples(&mut self, samples: &[f32]) {
                self.0.push(samples);
            }
            fn sample_rate(&self) -> u32 {
                44_100
            }
        }
        let mut core = waiting();
        // A ghost that takes as long as it may.
        let ghost = core.race.session.as_mut().unwrap().ghost.as_mut().unwrap();
        ghost.stall();
        let queue = crate::audio::SampleQueue::new();
        queue.push(&[0.1; 4 * 735]);
        let mut device = Device(queue.clone());
        let mut out = [0.0; 735];
        let idle = inputs(Buttons::empty());
        let (mut held, mut most) = (0, 0);
        for _ in 0..130 {
            core.latch(&idle);
            core.produce_one_frame(
                &idle,
                &mut FrameSinks {
                    audio: Some(&mut device),
                    #[cfg(feature = "retroachievements")]
                    ra: None,
                },
            );
            held += usize::from(core.race_held_frame);
            queue.pop_or_silence(&mut out);
            most = most.max(queue.len());
        }
        assert!(held > 100, "{held}");
        assert_eq!(queue.underruns(), 0);
        assert!(most < 6 * 735, "nor does it fill up: {most}");
    }

    /// Whoever begins or ends a race holds the emulator, and does nothing there that
    /// grows with the recording or builds a console.
    #[test]
    fn no_console_is_built_and_no_recording_hashed_under_the_lock() {
        let mut core = core();
        let setup = plain_setup(&core)
            .with_ghost(first_run(0).as_ghost())
            .unwrap();
        let race = Prepared::new(Arc::new(setup)).expect("ready");
        let built = crate::hdpack_off::built();
        core.begin_race(race).expect("starts");
        core.finish_getting_ready();
        let run = run_to_goal(&mut core, 0);
        assert_eq!(crate::hdpack_off::built(), built, "no console");
        assert!(
            !run.record.describes(&run.movie.serialize()),
            "not hashed yet"
        );
        let bytes = run.movie.serialize();
        let text = run.record.to_file(&run.movie, &bytes).expect("written");
        assert!(
            RunRecord::from_toml(&text)
                .expect("reads")
                .describes(&bytes)
        );
        // The app does it in this order.
        let src = include_str!("../app/race_ops.rs");
        let start = src.split("fn start_race_over(").nth(1).expect("there");
        let start = start.split("\n    }\n").next().expect("one function");
        let at = |what: &str| start.find(what).expect(what);
        assert!(at("Prepared::new(") < at("write_battery(true)"));
        assert!(at("write_battery(true)") < at("begin_race("));
        assert!(at("write_battery(true)") < at("let mut guard = self.emu.lock()"));
        // A recording ends only for a race that nothing refuses.
        assert!(at("Prepared::new(") < at("race_may_end_recording("));
        assert!(at("race_may_end_recording(") < at("end_recording_for_race()"));
        assert!(at("end_recording_for_race()") < at("begin_race("));
        assert_eq!(src.matches("self.end_recording_for_race()").count(), 1);
    }

    /// "Start from here" over a recording: whatever would refuse the race is found while
    /// the recording still runs, and it goes on.
    #[test]
    fn a_race_that_is_refused_ends_no_recording() {
        let mut core = core();
        core.start_rom_patch(&rom());
        let ready = |core: &EmuCore| Prepared::new(Arc::new(plain_setup(core))).expect("ready");
        let nes = core.nes.as_mut().expect("loaded");
        core.movie.start_recording_power_on(nes, true);
        frame(&mut core, Buttons::RIGHT);
        let race = ready(&core);
        assert_eq!(core.race_may_end_recording(&race), Ok(()));
        // Another machine.
        let mut other = ready(&core);
        other.machine.region = rustynes_core::Region::Pal;
        let why = core.race_may_end_recording(&other).expect_err("refused");
        assert!(why.contains("region"), "{why}");
        // TAStudio.
        core.tas_session_active = true;
        assert!(core.race_may_end_recording(&race).is_err());
        core.tas_session_active = false;
        // An edit of the ROM, which the reason for a recording would hide.
        let patch = core.rom_patch.as_mut().expect("kept");
        patch.set_prg(0x100, 0x42).expect("in range");
        let why = core.race_may_end_recording(&race).expect_err("refused");
        assert_eq!(why, crate::emu::SESSION_REFUSED_FOR_ROM_EDITS);
        assert!(core.movie.is_recording(), "none of it ended the recording");
        frame(&mut core, Buttons::RIGHT);
        let movie = core.finish_recording().expect("still there");
        assert_eq!(movie.len(), 2);
        // With no recording either.
        assert!(core.race_may_end_recording(&race).is_err());
    }

    /// The restart key works from the start of a race until the game is taken elsewhere.
    #[test]
    fn a_restart_loses_nothing_until_the_game_moves_on() {
        let safe = |core: &EmuCore| {
            let nes = core.nes.as_ref().expect("loaded");
            core.race.restart_loses_nothing(nes)
        };
        let mut core = core();
        assert!(!safe(&core), "no race yet");
        core.start_race(plain_setup(&core)).expect("starts");
        assert!(safe(&core));
        for _ in 0..6 {
            frame(&mut core, Buttons::RIGHT);
        }
        stop(&mut core);
        frame(&mut core, Buttons::RIGHT);
        assert!(safe(&core), "right after it");
        let state = core.nes.as_ref().expect("loaded").snapshot();
        core.nes
            .as_mut()
            .expect("loaded")
            .restore(&state)
            .expect("its own");
        assert!(!safe(&core), "the player has loaded a state and plays on");
        core.start_race(plain_setup(&core)).expect("starts");
        core.nes.as_mut().expect("loaded").reset();
        frame(&mut core, Buttons::empty());
        assert!(!core.race.is_active() && !safe(&core));
    }

    /// The player's choice of strength reaches the next frame, and outlives the game.
    #[test]
    fn the_ghost_is_drawn_as_strongly_as_asked() {
        let mut core = core();
        let setup = plain_setup(&core)
            .with_ghost(first_run(0).as_ghost())
            .unwrap();
        start(&mut core, setup).expect("starts");
        for _ in 0..9 {
            frame(&mut core, Buttons::empty());
        }
        let far = |core: &EmuCore| -> u32 {
            let own = core.nes.as_ref().unwrap().framebuffer();
            let by = core.present_fb.iter().zip(own);
            by.map(|(a, b)| u32::from(a.abs_diff(*b))).sum()
        };
        let half = far(&core);
        core.race.look = Look::new(100, crate::config::GhostTint::None);
        frame(&mut core, Buttons::empty());
        assert!(far(&core) > half * 3 / 2, "{} {half}", far(&core));
        core.clear_rom();
        assert_eq!(
            core.race.look,
            Look::new(100, crate::config::GhostTint::None)
        );
    }

    /// The performance log's race columns: measured only while a log is written, of the
    /// time since the row before, and telling a late ghost from a slow race.
    #[test]
    fn the_log_says_what_a_race_costs() {
        let mut core = core();
        let setup = plain_setup(&core)
            .with_ghost(first_run(0).as_ghost())
            .unwrap();
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race_perf, None, "no log, nothing measured");
        assert_eq!(core.race_perf_row(true, true).race, "no");
        core.start_race(setup).expect("starts");
        let ghost = core.race.session.as_ref().unwrap().ghost.as_ref().unwrap();
        assert!(ghost.measures(), "at once, for a log is written");
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race_perf_row(true, true).race, "ready");
        core.finish_getting_ready();
        for _ in 0..4 {
            frame(&mut core, Buttons::empty());
        }
        core.race_perf_row(true, false);
        let row = core.race_perf_row(true, true);
        assert_eq!((row.race, row.frames), ("racing", 4));
        assert_eq!((row.ghost, row.ghost_late), ("racing", 0));
        // (What a ghost frame costs is `ghost::tests`'s: this ghost may have made all of
        // its few frames before the log was opened.)
        for (what, cost) in [("step", row.step), ("history", row.history)] {
            assert!(cost.ms().0 > 0.0 && cost.ms().1 >= cost.ms().0, "{what}");
        }
        let again = core.race_perf_row(true, true);
        assert_eq!(again.step, crate::perf::Cost::default(), "counted once");
        let ghost = core.race.session.as_mut().unwrap().ghost.as_mut().unwrap();
        ghost.stall();
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race_perf_row(true, true).ghost_late, 1);
        core.race_perf_row(false, false);
        assert_eq!(core.race_perf, None, "the log was closed");
        let ghost = core.race.session.as_ref().unwrap().ghost.as_ref().unwrap();
        assert!(!ghost.measures());
    }

    /// A ghost the machine cannot keep up with costs the race nothing: the run
    /// recorded is the one made with no ghost, and the panel is told.
    #[test]
    fn a_late_ghost_does_not_touch_the_race() {
        let run = first_run(0);
        let mut core = core();
        let setup = plain_setup(&core).with_ghost(run.as_ghost()).unwrap();
        start(&mut core, setup).expect("starts");
        let ghost = core.race.session.as_mut().unwrap().ghost.as_mut().unwrap();
        ghost.stall();
        frame(&mut core, Buttons::RIGHT | Buttons::A);
        let status = core.race.status();
        assert!(status.ghost_late && status.ghost == GhostState::Racing);
        let own = core.nes.as_ref().unwrap().framebuffer();
        assert_eq!(core.present_fb, own, "nothing is drawn");
        let again = run_to_goal(&mut core, 0);
        assert_eq!(again.movie.frames, run.movie.frames);
        assert_eq!(again.record, run.record);
    }

    /// The recording starts with the race, not with its head start, so the same
    /// input gives the same run.
    #[test]
    fn a_run_is_the_same_whatever_waited_for_it() {
        let run = first_run(0);
        let mut core = core();
        let setup = plain_setup(&core).with_ghost(run.as_ghost()).unwrap();
        core.start_race(setup).expect("starts");
        frame(&mut core, Buttons::RIGHT);
        assert!(core.race_held_frame, "that frame was not one of the race");
        core.finish_getting_ready();
        let again = run_to_goal(&mut core, 0);
        assert_eq!(again.movie.frames, run.movie.frames);
        assert_eq!(again.record, run.record);
    }

    /// Run right, at full speed from frame `from`, until the race ends.
    fn run_to_goal(core: &mut EmuCore, from: usize) -> RaceResult {
        for i in 0..FRAME_CAP {
            let b = if i < from {
                Buttons::RIGHT
            } else {
                Buttons::RIGHT | Buttons::A
            };
            frame(core, b);
            if let Some(r) = core.race.take_result() {
                return r;
            }
        }
        panic!("no result in {FRAME_CAP} frames");
    }

    pub(super) fn sha() -> [u8; 32] {
        example_map().rom_sha256.expect("named")
    }

    fn plain_setup(core: &EmuCore) -> RaceSetup {
        RaceSetup::from_console(rom(), core.nes.as_ref().expect("loaded"), demo_map())
    }

    /// A game whose race is about to wait for its ghost.
    pub fn waiting() -> EmuCore {
        let mut core = core();
        let setup = RaceSetup::against(rom(), first_run(0).as_ghost(), demo_map());
        core.start_race(setup).expect("starts");
        core
    }

    /// What "Find my character" finds in the demo.
    pub fn a_part() -> Vec<player::Part> {
        found_map().parts().to_vec()
    }

    /// Two runs of one start and goal, the faster of which plays a tape.
    pub fn a_taped_and_a_plain_run() -> (RaceResult, RaceResult) {
        let plain = first_run(0);
        let mut taped = lasting(&plain, plain.movie.len() - 1);
        let mut m = (*taped.movie).clone();
        let mut extra = m.frames[9].extra.expect("recorded");
        extra.tape = Some(rustynes_core::data_recorder::TapeMode::Playing);
        m.frames[9].extra = Some(extra);
        pad(&mut taped, m);
        (taped, plain)
    }

    /// A first run with no ghost, from power-on, about 14 frames long. Each is
    /// played once, for every test that asks for it.
    fn first_run(from: usize) -> RaceResult {
        static RUNS: [OnceLock<RaceResult>; 2] = [const { OnceLock::new() }; 2];
        assert_ne!(interval(), record::INTERVAL, "its checkpoints are others");
        let run = match from {
            0 => &RUNS[0],
            10 => &RUNS[1],
            _ => panic!("use `lasting` for a run of another length"),
        };
        let played = run.get_or_init(|| {
            let mut core = core();
            let setup = plain_setup(&core);
            start(&mut core, setup).expect("starts");
            run_to_goal(&mut core, from)
        });
        assert!(
            played.movie.len() > 11 && !played.movie.len().is_multiple_of(interval()),
            "three checkpoints and an end of its own"
        );
        played.clone()
    }

    /// `r` as it is read back from its files.
    fn filed(r: &RaceResult) -> GhostRun {
        GhostRun {
            movie: Arc::clone(&r.movie),
            record: Some(Arc::new(r.record.of_file(&r.movie.serialize()))),
        }
    }

    /// `r` as if it had taken `frames` frames, for tests that never play it.
    fn lasting(r: &RaceResult, frames: usize) -> RaceResult {
        let mut m = (*r.movie).clone();
        let input = m.frames[0];
        m.frames.resize(frames, input);
        let mut r = r.clone();
        pad(&mut r, m);
        r
    }

    /// A race from the middle of the long room, where the camera follows the
    /// player, with a ghost that runs right for 14 frames.
    fn mid_room() -> RaceSetup {
        static SETUP: LazyLock<RaceSetup> = LazyLock::new(|| {
            let mut core = core();
            for _ in 0..5 {
                frame(&mut core, Buttons::empty());
            }
            let nes = core.nes.as_mut().expect("loaded");
            nes.poke_ram(0x10, 250);
            let start = ChallengeStart::State(nes.snapshot());
            let mut c = Challenge::from_seed(*nes.rom_sha256(), 0, None, 14);
            c.start = start;
            let run = run_challenge(Arc::new(c), 0);
            let mut setup = (*run.setup).clone();
            setup.limit_frames = None;
            setup.with_ghost(run.as_ghost()).expect("the same start")
        });
        SETUP.clone()
    }

    /// The recording and record of the released v3.7.5, as files.
    fn old_run() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("old.rnm");
        std::fs::write(&path, fixture("v3.7.5-run.rnm")).expect("write");
        let record = fixture("v3.7.5-run.race.toml");
        std::fs::write(path.with_extension("race.toml"), record).expect("write");
        (dir, path)
    }

    /// Where the demo's player is, and its camera.
    fn at(nes: &Nes) -> (i32, i32) {
        let word = |a: usize| i32::from(u16::from_le_bytes([nes.wram()[a], nes.wram()[a + 1]]));
        (word(0x10), word(0x13))
    }

    /// A finished run of `challenge`.
    pub(super) fn run_challenge(challenge: Arc<Challenge>, from: usize) -> RaceResult {
        let mut core = core();
        let setup = RaceSetup::for_challenge(rom(), challenge, demo_map()).expect("same ROM");
        start(&mut core, setup).expect("starts");
        run_to_goal(&mut core, from)
    }

    /// A finished run of a challenge as the service would give it.
    #[cfg(feature = "race-online")]
    pub(super) fn challenge_run() -> RaceResult {
        static RUN: LazyLock<RaceResult> = LazyLock::new(|| {
            let mut c = Challenge::from_seed(sha(), 42, demo_map().goal.clone(), 900);
            c.id = Some("r-ABCD2345".into());
            run_challenge(Arc::new(c), 0)
        });
        RUN.clone()
    }

    #[test]
    fn a_run_ends_on_the_frame_the_goal_is_reached_and_carries_a_valid_attestation() {
        let r = first_run(0);
        assert_eq!(r.end, RaceEnd::Finished);
        let mut nes = Nes::from_rom(&rom()).expect("loads");
        assert!(matches!(
            r.movie.verify(&mut nes),
            Ok(rustynes_core::VerifyOutcome::Match { .. })
        ));
        assert_eq!(at(&nes).0, 44, "the goal holds at its end");
    }

    /// The demo as it is given out, from power-on to the post, with the shipped
    /// checkpoints: the player's run, and the same run as a ghost.
    #[test]
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn the_example_is_raced_from_end_to_end() {
        record::shipped_interval();
        let mut core = core();
        let nes = core.nes.as_ref().expect("loaded");
        let setup = RaceSetup::from_console(rom(), nes, example_map());
        core.start_race(setup.clone()).expect("starts");
        let r = run_to_goal(&mut core, 0);
        // 456 pixels at two a frame, and a few frames of boot.
        assert!((228..260).contains(&r.movie.len()), "{}", r.movie.len());
        let nes = core.nes.as_ref().expect("loaded");
        assert_eq!(nes.wram()[0x15], 1, "the goal holds at its end");
        core.start_race(setup.with_ghost(r.as_ghost()).expect("the same start"))
            .expect("starts");
        core.finish_getting_ready();
        for f in 1..=r.movie.len() {
            frame(&mut core, Buttons::empty());
            assert_eq!(core.race.status().ghost, GhostState::Racing, "{f}");
        }
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race.status().ghost, GhostState::Done);
    }

    /// Gate: the ghost stays frame-locked to its source movie for a whole run: on
    /// every frame of the race it draws what an independent replay of the movie,
    /// cut the same way, has at that frame. (`ghost::tests` holds the console
    /// behind it to a replay too.)
    #[test]
    fn the_ghost_is_frame_locked_for_a_whole_run() {
        let r = first_run(0);
        let mut core = core();
        let unrecorded = GhostRun {
            movie: r.movie.clone(),
            record: None,
        };
        start(&mut core, RaceSetup::against(rom(), unrecorded, demo_map())).expect("starts");
        let mut replay = ghost::replay(&rom(), &r.movie, demo_map());
        // Dawdle, so the race outlasts the ghost.
        for i in 0..r.movie.len() {
            frame(&mut core, Buttons::empty());
            let ghost = core.race.session.as_ref().expect("running").ghost.as_ref();
            assert!(ghost.expect("there").shows(&replay()), "frame {i}");
        }
        assert_eq!(core.race.status().ghost, GhostState::Racing);
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race.status().ghost, GhostState::Done);
        assert!(core.race.is_active(), "the player's run goes on");
    }

    /// Gate: the player's frames, samples and state are byte-identical with and
    /// without a ghost.
    #[test]
    fn the_players_run_is_identical_with_and_without_a_ghost() {
        let ghost = first_run(0).as_ghost();
        let play = |map: Option<Arc<GhostMap>>| {
            let mut core = core();
            let mut setup = plain_setup(&core);
            if let Some(map) = map {
                setup = setup.with_ghost(ghost.clone()).expect("same start");
                setup.map = map;
            }
            start(&mut core, setup).expect("starts");
            let (mut frames, mut shown, mut sound) = (Vec::new(), Vec::new(), Speakers::default());
            for i in 0..15 {
                let b = if i % 7 < 4 {
                    Buttons::RIGHT
                } else {
                    Buttons::DOWN
                };
                frame_with(&mut core, &inputs(b), &mut sound);
                let nes = core.nes.as_ref().expect("loaded");
                frames.push(nes.framebuffer().to_vec());
                shown.push(core.present_fb.clone());
            }
            let state = core.nes.as_ref().expect("loaded").snapshot();
            let run = core.movie.recording_snapshot().expect("recording");
            (frames, sound.0, state, run, shown)
        };
        let (fa, sa, ta, ra, pa) = play(None);
        assert!(ra.attestation.is_some());
        assert!(pa == fa, "with no ghost the picture is the console's");
        // The second map has the player's console looked at too, at every frame.
        for map in [demo_map(), found_map(), marked_map()] {
            let (fb, sb, tb, rb, pb) = play(Some(map));
            assert!(fa == fb, "framebuffers");
            assert!(!sa.is_empty() && sa == sb, "samples");
            assert!(ta == tb, "machine state");
            assert!(ra == rb, "the recording, attestation included");
            assert!(pb != fb, "with one, the ghost is on it");
        }
    }

    /// Where the ghost is drawn: the pixels that are not the player's own picture.
    fn drawn(core: &EmuCore) -> Vec<(i32, i32)> {
        let own = core.nes.as_ref().expect("loaded").framebuffer();
        own.as_chunks::<4>()
            .0
            .iter()
            .zip(core.present_fb.as_chunks::<4>().0.iter())
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(n, _)| ((n % 256) as i32, (n / 256) as i32))
            .collect()
    }

    /// The ghost's pixels are its player sprites, where the player's camera sees
    /// them, and nothing else: here both run right, the player at half speed.
    #[test]
    fn only_the_players_sprites_are_drawn_and_they_follow_the_camera() {
        for map in [demo_map(), found_map(), marked_map()] {
            the_players_sprites_follow_the_camera(map);
        }
    }

    fn the_players_sprites_follow_the_camera(map: Arc<GhostMap>) {
        let mut setup = mid_room();
        setup.map = map;
        let ghost = setup.ghost.as_ref().expect("one").movie.clone();
        let mut core = core();
        start(&mut core, setup).expect("starts");
        let mut reference = Nes::from_rom(&rom()).expect("loads");
        ghost.seek_to_start(&mut reference).expect("seeks");
        let mut checked = 0;
        for i in 0..11 {
            // The frame shows the positions RAM held one boundary earlier.
            let left = at(&reference).0 - at(core.nes.as_ref().expect("loaded")).1;
            frame(&mut core, Buttons::RIGHT);
            ghost.frames[i].apply_to(&mut reference);
            reference.run_frame();
            // RAM is one frame ahead of the picture in this game, so compare with
            // a frame's tolerance here; the exact case is the next test.
            let pixels = drawn(&core);
            for &(x, y) in &pixels {
                assert!(
                    (left - 4..left + 20).contains(&x) && (121..137).contains(&y),
                    "frame {i}: ({x}, {y}) is not the ghost's player at {left}"
                );
            }
            checked += usize::from(!pixels.is_empty());
        }
        assert!(checked > 6, "the ghost was drawn on only {checked} frames");
    }

    /// With both runs making the same moves the ghost sits exactly on the player,
    /// so only the player's own pixels are blended, with themselves: the picture
    /// does not change. A wrong `ram_delay`, a wrong OAM sample or an off-by-one
    /// in the lockstep each break this.
    #[test]
    fn a_ghost_of_the_same_run_sits_exactly_on_the_player() {
        for map in [demo_map(), found_map(), marked_map()] {
            let mut core = core();
            let mut setup = mid_room();
            setup.map = map;
            start(&mut core, setup).expect("starts");
            for i in 0..8 {
                frame(&mut core, Buttons::RIGHT | Buttons::A);
                assert!(
                    core.present_fb == core.nes.as_ref().expect("loaded").framebuffer(),
                    "frame {i}"
                );
            }
        }
    }

    /// The exact placement when the cameras differ: the player runs left while
    /// the ghost runs right, so the ghost must appear at its WORLD position,
    /// marching off the right-hand edge.
    #[test]
    fn the_camera_correction_is_exact() {
        for map in [demo_map(), found_map(), marked_map()] {
            the_correction_is_exact(map);
        }
    }

    /// The map that names no camera has to come to the very same place, from the
    /// scroll of two consoles one of which has just been moved by hand.
    fn the_correction_is_exact(map: Arc<GhostMap>) {
        let mut setup = mid_room();
        setup.map = map;
        let ghost = setup.ghost.as_ref().expect("one").movie.clone();
        let mut core = core();
        start(&mut core, setup).expect("starts");
        let mut reference = Nes::from_rom(&rom()).expect("loads");
        ghost.seek_to_start(&mut reference).expect("seeks");
        let mut xs = Vec::new();
        let mut gone = 0;
        // The RAM of a frame describes the next one's picture.
        let mut next = None;
        for i in 0..14 {
            // The player is suddenly further behind: first to bring the ghost clear
            // of them, then to take it over the edge.
            if let Some(back) = [(2, 30), (9, 66)].iter().find(|b| b.0 == i) {
                let nes = core.nes.as_mut().expect("loaded");
                let x = nes.wram()[0x10];
                nes.poke_ram(0x10, x - back.1);
            }
            let now = at(&reference).0 - at(core.nes.as_ref().expect("loaded")).1;
            let want = next.replace(now).unwrap_or_default();
            ghost.frames[i].apply_to(&mut reference);
            reference.run_frame();
            frame(&mut core, Buttons::LEFT | Buttons::A);
            let pixels = drawn(&core);
            // Clear of the player, who is 120 pixels in, and still on screen.
            if (137..240).contains(&want) {
                let left = pixels.iter().map(|p| p.0).min();
                assert_eq!(left, Some(want), "frame {i}");
                // The whole 16x16 player, and not a pixel more or less.
                assert_eq!(pixels.len(), 256, "frame {i}");
                assert_eq!((pixels[0].1, pixels[255].1), (121, 136), "frame {i}");
                xs.push(want);
            } else if want > 256 {
                assert!(pixels.is_empty(), "frame {i}: off screen at {want}");
                gone += 1;
            }
        }
        assert!(xs.len() > 5 && xs.last() > Some(&180), "{xs:?}");
        assert!(gone > 1, "{gone}");
    }

    #[test]
    fn a_ghost_in_another_room_is_not_drawn() {
        let mut core = core();
        let setup = RaceSetup::against(rom(), first_run(0).as_ghost(), demo_map());
        start(&mut core, setup).expect("starts");
        let seen = |core: &mut EmuCore, room: u8| {
            core.nes.as_mut().expect("loaded").poke_ram(0x16, room);
            // The map reads RAM a frame late (`ram_delay = 1`).
            frame(core, Buttons::empty());
            frame(core, Buttons::empty());
            core.present_fb != core.nes.as_ref().expect("loaded").framebuffer()
        };
        for _ in 0..8 {
            frame(&mut core, Buttons::empty());
        }
        assert!(seen(&mut core, 0));
        assert!(!seen(&mut core, 1));
        assert!(seen(&mut core, 0));
    }

    /// The ghost wears the player's colours, also when they choose others while the race
    /// runs. Here every colour is made the same one, so that nothing is left to see of a
    /// ghost that is there.
    #[test]
    fn the_ghost_is_drawn_in_the_players_palette() {
        let mut core = core();
        let setup = RaceSetup::against(rom(), first_run(0).as_ghost(), demo_map());
        start(&mut core, setup).expect("starts");
        for _ in 0..9 {
            frame(&mut core, Buttons::empty());
        }
        assert_ne!(drawn(&core).len(), 0, "the ghost is ahead");
        let palette = |core: &mut EmuCore, p| core.nes.as_mut().unwrap().set_custom_palette(p);
        palette(&mut core, Some([[200, 60, 10]; 64]));
        frame(&mut core, Buttons::empty());
        assert_eq!(drawn(&core), []);
        palette(&mut core, None);
        frame(&mut core, Buttons::empty());
        assert_ne!(drawn(&core).len(), 0);
    }

    /// A goal outside the console's memory was met on the first frame, and the run kept
    /// as the best there can be.
    #[test]
    fn a_goal_outside_memory_starts_no_race() {
        let bad = Some("0xH10000=0".to_string());
        let mut core = core();
        let mut setup = plain_setup(&core);
        setup.goal.clone_from(&bad);
        let why = start(&mut core, setup).expect_err("refused");
        assert!(why.contains("0x10000"), "{why}");
        assert!(!core.race.is_active() && !core.movie.is_recording());
        let c = Arc::new(Challenge::from_seed(sha(), 7, bad, 60));
        assert!(RaceSetup::for_challenge(rom(), c, demo_map()).is_err());
    }

    /// A clip from the History Viewer is of one timeline: the race's own frames, or the
    /// played movie's, and none from before.
    #[test]
    fn a_history_clip_does_not_join_two_timelines() {
        type Jump = fn(&mut EmuCore);
        let ways: [(&str, Jump); 3] = [
            ("a race", |c| {
                c.start_race(plain_setup(c)).expect("starts");
            }),
            ("a movie", |c| {
                let movie = (*first_run(0).movie).clone();
                assert!(c.start_sandboxed_session(|c| {
                    let nes = c.nes.as_mut().expect("loaded");
                    c.movie.start_playback(nes, movie).is_ok()
                }));
            }),
            ("a recording", |c| {
                assert!(c.start_sandboxed_session(|c| {
                    c.prepare_power_on_recording();
                    let nes = c.nes.as_mut().expect("loaded");
                    c.movie.start_recording_power_on(nes, false);
                    true
                }));
            }),
        ];
        for (what, jump) in ways {
            let mut core = core();
            for _ in 0..9 {
                frame(&mut core, Buttons::LEFT);
            }
            jump(&mut core);
            for _ in 0..7 {
                frame(&mut core, Buttons::RIGHT);
            }
            assert_eq!(core.history.len(), 7, "{what}");
            let clip = core
                .history
                .export_last_seconds(60.0, 60.0)
                .expect("a clip");
            let mut nes = Nes::from_rom(&rom()).expect("loads");
            clip.seek_to_start(&mut nes).expect("seeks");
            for input in &clip.frames {
                input.apply_to(&mut nes);
                nes.run_frame();
            }
            let now = core.nes.as_ref().expect("loaded");
            assert_eq!(nes.wram(), now.wram(), "{what}: the clip replays");
        }
    }

    /// What was refused has left the game where it was, and the timeline goes on over it.
    #[test]
    fn a_refused_state_or_movie_leaves_the_history_alone() {
        let mut core = core();
        for _ in 0..9 {
            frame(&mut core, Buttons::LEFT);
        }
        let mut bad = core.nes.as_ref().expect("loaded").snapshot();
        bad.truncate(bad.len() / 2);
        assert!(core.restore_state_blob(&bad).is_err());
        frame(&mut core, Buttons::LEFT);
        assert_eq!(core.history.len(), 10, "a state");
        let mut movie = (*first_run(0).movie).clone();
        movie.start = StartPoint::SaveState(bad);
        assert!(!core.start_sandboxed_session(|c| {
            let nes = c.nes.as_mut().expect("loaded");
            c.movie.start_playback(nes, movie).is_ok()
        }));
        frame(&mut core, Buttons::LEFT);
        assert_eq!(core.history.len(), 11, "a movie");
        let clip = core
            .history
            .export_last_seconds(60.0, 60.0)
            .expect("a clip");
        let mut nes = Nes::from_rom(&rom()).expect("loads");
        clip.seek_to_start(&mut nes).expect("seeks");
        for input in &clip.frames {
            input.apply_to(&mut nes);
            nes.run_frame();
        }
        assert_eq!(nes.wram(), core.nes.as_ref().expect("loaded").wram());
    }

    /// An edit made in the debugger just before a race or a movie begins reaches neither,
    /// nor the game after it, though the app has not yet said that writes are locked.
    #[test]
    fn a_debugger_write_in_the_queue_does_not_land_in_a_race() {
        use crate::emu::DebugPoke;
        const AT: u16 = 0x0700;
        let poke = || DebugPoke::CpuRam {
            addr: AT,
            value: 0xA5,
        };
        let there = |core: &mut EmuCore| core.nes.as_mut().expect("loaded").peek(AT) == 0xA5;
        let mut core = core();
        core.debug_pokes.push(poke());
        frame(&mut core, Buttons::empty());
        assert!(there(&mut core), "it does land in plain play");
        core.debug_pokes.push(poke());
        core.start_race(plain_setup(&core)).expect("starts");
        assert_eq!(core.debug_pokes.len(), 0);
        // One queued while the race runs, before the app has published the lock.
        core.debug_pokes.push(poke());
        assert!(!core.writes_locked);
        frame(&mut core, Buttons::empty());
        assert!(core.race.is_active() && !there(&mut core));
        stop(&mut core);
        frame(&mut core, Buttons::empty());
        assert!(!there(&mut core), "nor afterwards");
    }

    /// The player's console is watched only while a race needs it, whatever ends it.
    #[test]
    fn the_players_console_is_not_watched_after_the_race() {
        let watched = |core: &EmuCore| {
            let nes = core.nes.as_ref().expect("loaded");
            nes.sprite_owner_frame().is_some()
        };
        let race = |map| {
            let mut core = core();
            let mut setup = RaceSetup::against(rom(), first_run(0).as_ghost(), demo_map());
            setup.map = map;
            start(&mut core, setup).expect("starts");
            frame(&mut core, Buttons::empty());
            core
        };
        assert!(!watched(&race(demo_map())), "a map that names the camera");
        let mut core = race(found_map());
        assert!(watched(&core));
        assert_eq!(core.race.found_ghost(), Some(found_map()));
        core.race.ghost_off();
        assert_eq!(core.race.found_ghost(), None, "it is not on any more");
        frame(&mut core, Buttons::empty());
        assert!(!watched(&core), "no ghost");
        assert_eq!(race(demo_map()).race.found_ghost(), None, "not RustyNES's");
        let mut core = race(found_map());
        stop(&mut core);
        assert_eq!(core.race.found_ghost(), None);
        assert!(!watched(&core), "ended");
    }

    #[test]
    fn restart_begins_the_same_race_again() {
        let ghost = first_run(0).as_ghost();
        let mut core = core();
        start(&mut core, RaceSetup::against(rom(), ghost, demo_map())).expect("starts");
        let begin = core.nes.as_ref().expect("loaded").snapshot();
        for _ in 0..7 {
            frame(&mut core, Buttons::RIGHT);
        }
        assert_eq!(core.race.status().frames, 7);
        let again = core.race.setup().expect("kept");
        start(&mut core, (*again).clone()).expect("restarts");
        assert!(core.nes.as_ref().expect("loaded").snapshot() == begin);
        let s = core.race.status();
        assert_eq!((s.frames, s.active, s.ghost), (0, true, GhostState::Racing));
        let r = run_to_goal(&mut core, 0);
        assert_eq!(r.end, RaceEnd::Finished);
        assert_eq!(r.ghost_frames, Some(r.movie.len()), "a dead heat");
    }

    #[test]
    fn turning_the_ghost_off_leaves_the_run_going() {
        let ghost = first_run(0).as_ghost();
        let mut core = core();
        start(&mut core, RaceSetup::against(rom(), ghost, demo_map())).expect("starts");
        for _ in 0..8 {
            frame(&mut core, Buttons::empty());
        }
        core.race.ghost_off();
        frame(&mut core, Buttons::empty());
        assert!(core.race.is_active());
        assert_eq!(core.race.status().ghost_frames, None);
        assert!(core.present_fb == core.nes.as_ref().expect("loaded").framebuffer());
        let nes = core.nes.as_mut().expect("loaded");
        core.race.stop(nes, &mut core.movie);
        let r = core.race.take_result().expect("kept");
        assert_eq!((r.end, r.movie.len()), (RaceEnd::Stopped, 9));
        assert!(core.race.take_result().is_none(), "handed over once");
        assert!(core.race.last().is_some(), "and still there to race");
    }

    /// No run-ahead and no rewind while a race runs; both work again after it.
    #[test]
    fn a_race_holds_off_run_ahead_and_rewind() {
        let mut core = core();
        core.nes.as_mut().expect("loaded").enable_rewind();
        let setup = plain_setup(&core);
        start(&mut core, setup).expect("starts");
        let held = FrameInputs {
            rewind_held: true,
            run_ahead: 2,
            ..inputs(Buttons::RIGHT)
        };
        for _ in 0..20 {
            frame_with(&mut core, &held, &mut Speakers::default());
        }
        assert_eq!(core.race.status().frames, 20);
        let run = core.movie.recording_snapshot().expect("recording");
        assert_eq!(run.attestation.map(|a| a.frame_count), Some(20));
        let nes = core.nes.as_mut().expect("loaded");
        core.race.stop(nes, &mut core.movie);
        let before = core.nes.as_ref().expect("loaded").frame();
        for _ in 0..5 {
            frame_with(&mut core, &held, &mut Speakers::default());
        }
        assert!(
            core.nes.as_ref().expect("loaded").frame() < before,
            "rewinds"
        );
    }

    #[test]
    fn a_race_ends_when_the_game_leaves_its_timeline() {
        let mut core = core();
        let setup = plain_setup(&core);
        start(&mut core, setup.clone()).expect("starts");
        frame(&mut core, Buttons::empty());
        core.nes.as_mut().expect("loaded").reset();
        frame(&mut core, Buttons::empty());
        assert!(!core.race.is_active());
        assert!(!core.movie.is_recording());
        assert!(
            core.race
                .status()
                .note
                .contains("left its recorded timeline")
        );
        assert!(core.race.take_result().is_none());

        // Hardcore ends it too.
        start(&mut core, setup.clone()).expect("starts");
        let hardcore = FrameInputs {
            hardcore_blocked: true,
            ..inputs(Buttons::empty())
        };
        frame_with(&mut core, &hardcore, &mut Speakers::default());
        assert!(!core.race.is_active());

        // A recording stopped from the movie menu ends it, and is the menu's.
        start(&mut core, setup.clone()).expect("starts");
        frame(&mut core, Buttons::empty());
        assert_eq!(core.movie.finish_recording().map(|m| m.len()), Some(1));
        frame(&mut core, Buttons::empty());
        assert!(!core.race.is_active());

        // Unloading the game forgets it, and the recording is offered for saving.
        start(&mut core, setup).expect("starts");
        frame(&mut core, Buttons::empty());
        core.clear_rom();
        assert!(!core.race.is_active() && core.race.setup().is_none());
        assert_eq!(core.take_interrupted_recording().map(|m| m.len()), Some(1));
    }

    /// The player's own options come back when the race ends.
    #[test]
    fn the_players_options_return_after_a_race() {
        let challenge = Arc::new(Challenge::from_seed(sha(), 7, None, 100));
        let mut core = core();
        core.nes.as_mut().expect("loaded").set_four_score(true);
        let before = HardwareOptions::capture(core.nes.as_ref().expect("loaded"));
        let setup = RaceSetup::for_challenge(rom(), challenge, demo_map()).expect("same ROM");
        start(&mut core, setup).expect("starts");
        let during = HardwareOptions::capture(core.nes.as_ref().expect("loaded"));
        assert_eq!(during.power_on_ram, PowerOnRam::Seeded(7));
        assert!(!during.four_score);
        let nes = core.nes.as_mut().expect("loaded");
        core.race.stop(nes, &mut core.movie);
        assert_eq!(
            HardwareOptions::capture(core.nes.as_ref().expect("loaded")),
            before
        );
    }

    /// The challenge of [`the_players_options_return_after_a_race`].
    fn seeded_setup(goal: Option<&str>) -> RaceSetup {
        let sha = sha();
        let c = Challenge::from_seed(sha, 7, goal.map(str::to_string), 3600);
        RaceSetup::for_challenge(rom(), Arc::new(c), demo_map()).expect("same ROM")
    }

    fn options(core: &EmuCore) -> HardwareOptions {
        HardwareOptions::capture(core.nes.as_ref().expect("loaded"))
    }

    fn stop(core: &mut EmuCore) {
        let nes = core.nes.as_mut().expect("loaded");
        core.race.stop(nes, &mut core.movie);
    }

    /// Every way out of a race gives the player's options back, with no frame
    /// in between: the game may be paused.
    #[test]
    fn the_players_options_return_whatever_ends_the_race() {
        type Leave = fn(&mut EmuCore);
        let ways: [(&str, Leave); 3] = [
            ("the movie menu, then End run", |c| {
                assert!(c.movie.finish_recording().is_some());
                stop(c);
            }),
            ("the movie menu alone", |c| {
                assert!(c.finish_recording().is_some(), "offered for saving");
            }),
            ("a power cycle, then End run", |c| {
                c.nes.as_mut().expect("loaded").power_cycle();
                stop(c);
                // 7 frames ran: the part up to a checkpoint is a run.
                assert_eq!(c.race.last().map(|r| r.movie.len()), Some(5));
            }),
        ];
        for (way, leave) in ways {
            let mut core = core();
            let nes = core.nes.as_mut().expect("loaded");
            nes.set_four_score(true);
            nes.set_dmc_unexpected_reload(true);
            nes.set_mmc5_revision(Mmc5Revision::Mmc5A);
            let before = options(&core);
            start(&mut core, seeded_setup(None)).expect("starts");
            let during = options(&core);
            assert!(
                !during.dmc_unexpected_reload,
                "a seed starts the stock console"
            );
            assert_eq!(during.mmc5_revision, Mmc5Revision::Mmc5);
            for _ in 0..7 {
                frame(&mut core, Buttons::RIGHT);
            }
            assert_ne!(options(&core), before);
            leave(&mut core);
            assert_eq!(options(&core), before, "{way}");
            assert!(!core.race.is_active(), "{way}");
            assert!(!core.movie.is_recording(), "{way}");
        }
    }

    /// "Record a run" and "Race personal best" look for the player's own start
    /// while another race holds the console to its options.
    #[test]
    fn the_players_own_start_is_found_during_a_race() {
        let mut core = core();
        core.nes.as_mut().expect("loaded").set_four_score(true);
        let own = plain_setup(&core);
        start(&mut core, seeded_setup(None)).expect("starts");
        let during = plain_setup(&core);
        assert_ne!(during.start, own.start);
        let player = core.race.player_options().expect("racing");
        assert_eq!(during.with_options(player).start, own.start);
    }

    /// Every event from outside, in every state of a race (the module's table).
    /// After each: no save lost, no run lost, the player's options back, nothing
    /// of the race left on show.
    #[test]
    #[allow(clippy::too_many_lines)] // two tables and one check
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn every_event_from_outside_leaves_nothing_behind() {
        /// What becomes of a race under way.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Outcome {
            GoesOn,
            Replaced,
            /// The result has all of it, or all but the part after the last
            /// checkpoint.
            Kept,
            HandedOver,
        }
        use Outcome::{GoesOn, HandedOver, Kept as KeptRun, Replaced};
        /// Does what the app's handler does, and returns a recording it would
        /// offer for saving.
        type Event = fn(&mut EmuCore) -> Option<Movie>;
        const MINE: u8 = 0x5A;

        fn battery_rom() -> Vec<u8> {
            let mut rom = rom().to_vec();
            rom[6] |= 2;
            rom
        }
        fn own_movie(core: &EmuCore) -> Movie {
            let mut m = (*plain_setup(core).start).clone();
            m.frames = vec![rustynes_core::FrameInput::default(); 5];
            m
        }
        fn play(core: &mut EmuCore, movie: Movie) {
            if core.session_refusal().is_none() {
                let _ = core.start_sandboxed_session(|c| {
                    let nes = c.nes.as_mut().expect("loaded");
                    c.movie.start_playback(nes, movie).is_ok()
                });
            }
        }
        fn install(core: &mut EmuCore, rom: &[u8]) -> Option<Movie> {
            core.detach_battery();
            core.set_nes(Nes::from_rom(rom).expect("loads"));
            core.take_interrupted_recording()
        }
        let events: [(&str, Outcome, Event); 20] = [
            ("a frame", GoesOn, |_| None),
            ("a frame advance", GoesOn, |c| {
                c.finish_getting_ready();
                None
            }),
            ("play a movie", GoesOn, |c| {
                let movie = own_movie(c);
                play(c, movie);
                None
            }),
            ("play another game's movie", GoesOn, |c| {
                let mut movie = own_movie(c);
                movie.rom_sha256 = [1; 32];
                play(c, movie);
                None
            }),
            ("branch", GoesOn, |c| {
                if c.recording_refusal().is_none() {
                    c.sync_idle_player_options();
                    let nes = c.nes.as_mut().expect("loaded");
                    c.movie.start_recording_branch(nes, false);
                }
                None
            }),
            ("netplay", GoesOn, |c| {
                if c.session_refusal().is_none() {
                    assert!(c.netplay_identity().is_some());
                }
                None
            }),
            ("TAStudio", GoesOn, |c| {
                assert_eq!(c.recording_refusal().is_some(), c.race.is_active());
                None
            }),
            ("a race that is refused", GoesOn, |c| {
                let mut movie = own_movie(c);
                movie.frames.clear();
                let run = GhostRun {
                    movie: Arc::new(movie),
                    record: None,
                };
                let setup = RaceSetup::against(battery_rom().into(), run, demo_map());
                c.start_race(setup).expect_err("no frames");
                None
            }),
            ("ghost off", GoesOn, |c| {
                c.race.ghost_off();
                None
            }),
            ("another race", Replaced, |c| {
                let mut setup = plain_setup(c);
                setup.rom = battery_rom().into();
                c.start_race(setup).expect("starts");
                None
            }),
            ("End run", KeptRun, |c| {
                stop(c);
                None
            }),
            ("reset", KeptRun, |c| {
                c.nes.as_mut().expect("loaded").reset();
                None
            }),
            ("reset, then End run", KeptRun, |c| {
                c.nes.as_mut().expect("loaded").reset();
                stop(c);
                None
            }),
            ("power cycle", KeptRun, |c| {
                c.nes.as_mut().expect("loaded").power_cycle();
                None
            }),
            ("load a state", KeptRun, |c| {
                let nes = c.nes.as_mut().expect("loaded");
                let state = nes.snapshot();
                nes.restore(&state).expect("its own");
                None
            }),
            ("a breakpoint", KeptRun, |c| {
                let nes = c.nes.as_mut().expect("loaded");
                c.race.after_frame(nes, &mut c.movie, &mut [], true);
                None
            }),
            ("hardcore mode", KeptRun, |c| {
                c.finish_getting_ready();
                let hardcore = FrameInputs {
                    hardcore_blocked: true,
                    ..inputs(Buttons::RIGHT)
                };
                frame_with(c, &hardcore, &mut Speakers::default());
                None
            }),
            ("stop the recording", HandedOver, EmuCore::finish_recording),
            ("reload the game", HandedOver, |c| {
                install(c, &battery_rom())
            }),
            ("close the game", HandedOver, |c| {
                c.detach_battery();
                c.clear_rom();
                c.take_interrupted_recording()
            }),
        ];

        // A run to race against, and a goal run to finish with.
        let best = {
            let mut core = EmuCore::new();
            core.set_nes(Nes::from_rom(&battery_rom()).expect("loads"));
            let mut setup = plain_setup(&core);
            // A few steps, as this is run often.
            setup.goal = Some("0xH0010>=36".to_string());
            setup.rom = battery_rom().into();
            core.start_race(setup).expect("starts");
            run_to_goal(&mut core, 0)
        };
        let length = best.movie.len();
        assert!((8..15).contains(&length), "{length}");
        for state in [
            "no race",
            "getting ready",
            "racing",
            "ghost off",
            "finished",
        ] {
            for (event, outcome, act) in events {
                let what = format!("{event}, {state}");
                let dir = tempfile::tempdir().expect("tempdir");
                let mut core = EmuCore::new();
                core.set_nes(Nes::from_rom(&battery_rom()).expect("loads"));
                assert!(core.attach_battery(Some(dir.path())).is_none());
                let save = core.battery.as_ref().expect("bound").path().to_path_buf();
                let nes = core.nes.as_mut().expect("loaded");
                // The player's progress, not yet in the file, and an option that
                // the race's start does not have.
                nes.sram_mut()[0] = MINE;
                nes.set_four_score(true);
                let own = options(&core);
                if state != "no race" {
                    let mut setup =
                        RaceSetup::against(battery_rom().into(), best.as_ghost(), demo_map());
                    setup.limit_frames = None;
                    core.start_race(setup).expect("starts");
                    assert_ne!(options(&core), own, "{what}");
                }
                let ran = match state {
                    "racing" | "ghost off" => 7,
                    "finished" => length,
                    _ => 0,
                };
                if ran > 0 {
                    core.finish_getting_ready();
                }
                for _ in 0..ran {
                    frame(&mut core, Buttons::RIGHT | Buttons::A);
                }
                if state == "ghost off" {
                    core.race.ghost_off();
                }
                let racing = core.race.is_active();
                assert_eq!(racing, !matches!(state, "no race" | "finished"), "{what}");

                let handed = act(&mut core);
                // The game may be paused: what is decided at once is decided now.
                let mut at_once = core.race.is_active();
                if core.nes.is_some() {
                    frame(&mut core, Buttons::RIGHT | Buttons::A);
                    if matches!(event, "reset" | "power cycle" | "load a state") {
                        // These the race finds out by itself, with the next frame.
                        core.finish_getting_ready();
                        frame(&mut core, Buttons::RIGHT | Buttons::A);
                        at_once = core.race.is_active();
                    }
                }
                let still = core.race.is_active();
                if racing {
                    assert_eq!(at_once, still, "{what}");
                    assert_eq!(still, matches!(outcome, GoesOn | Replaced), "{what}");
                } else {
                    assert_eq!(still, outcome == Replaced, "{what}");
                }

                // No run lost.
                let result = core.race.take_result();
                if state == "finished" {
                    let r = result.unwrap_or_else(|| panic!("{what}: the finished run is lost"));
                    assert_eq!(
                        (r.end, r.movie.len()),
                        (RaceEnd::Finished, length),
                        "{what}"
                    );
                } else if racing && ran > 0 {
                    match outcome {
                        GoesOn => assert!(core.race.status().frames as usize > ran, "{what}"),
                        Replaced => {}
                        KeptRun => {
                            let r = result.unwrap_or_else(|| panic!("{what}: the run is lost"));
                            assert!(r.movie.len() >= ran / interval() * interval(), "{what}");
                            let bytes = r.movie.serialize();
                            r.record.to_file(&r.movie, &bytes).expect("reads back");
                            let mut again = EmuCore::new();
                            again.set_nes(Nes::from_rom(&battery_rom()).expect("loads"));
                            let run = r.as_ghost();
                            let len = r.movie.len();
                            let map = demo_map();
                            let setup = RaceSetup::against(battery_rom().into(), run, map);
                            again.start_race(setup).expect("can be raced");
                            again.finish_getting_ready();
                            for _ in 0..len {
                                frame(&mut again, Buttons::empty());
                                assert_eq!(again.race.status().ghost, GhostState::Racing, "{what}");
                            }
                        }
                        HandedOver => {
                            let m = handed.unwrap_or_else(|| panic!("{what}: the run is lost"));
                            assert_eq!(m.len(), ran, "{what}");
                        }
                    }
                } else if racing {
                    assert!(handed.is_none_or(|m| m.is_empty()), "{what}: nothing ran");
                }

                // The player's options, unless the console is another one.
                let idle = !still && !core.movie.is_playing();
                if idle && core.nes.is_some() && event != "reload the game" {
                    assert_eq!(options(&core), own, "{what}");
                }
                // Nothing of the race on show.
                let status = core.race.status();
                if !still {
                    assert_eq!(status.ghost, GhostState::Off, "{what}");
                    assert!(
                        !status.getting_ready && status.ghost_frames.is_none(),
                        "{what}"
                    );
                }
                if outcome == HandedOver && event != "stop the recording" {
                    assert!(
                        core.race.setup().is_none() && status.last.is_none(),
                        "{what}"
                    );
                }
                // The save, as quitting would leave it.
                core.detach_battery();
                assert_eq!(std::fs::read(&save).expect("written")[0], MINE, "{what}");
            }
        }
    }

    /// The player's progress is only in memory while its file cannot be written,
    /// so a race, which clears that memory, does not start; nor does a movie.
    #[test]
    fn a_race_does_not_start_over_a_save_that_cannot_be_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        std::fs::create_dir(&data).expect("made");
        let mut rom = rom().to_vec();
        rom[6] |= 2;
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom).expect("loads"));
        assert!(core.attach_battery(Some(&data)).is_none());
        let save = core.battery.as_ref().expect("bound").path().to_path_buf();
        core.nes.as_mut().expect("loaded").sram_mut()[0] = 0x5A;
        // A file where the folder was: nothing can be written into it.
        let away = dir.path().join("away");
        std::fs::rename(&data, &away).expect("moved");
        std::fs::write(&data, b"in the way").expect("write");
        let mut setup = plain_setup(&core);
        setup.rom = rom.clone().into();
        let why = core.start_race(setup.clone()).expect_err("refused");
        assert_eq!(why, crate::emu::SAVE_UNWRITTEN);
        assert!(core.save_is_unwritten());
        assert!(!core.start_sandboxed_session(|_| panic!("nothing starts")));
        assert!(!core.race.is_active() && !core.movie.is_recording());
        assert_eq!(core.nes.as_ref().expect("loaded").sram()[0], 0x5A);
        // It is still bound, so the next chance is taken.
        std::fs::remove_file(&data).expect("removed");
        std::fs::rename(&away, &data).expect("back");
        assert!(!core.saving_is_off());
        core.start_race(setup).expect("starts");
        assert_eq!(std::fs::read(&save).expect("written")[0], 0x5A);
        // The RAM is the race's from here on, after its end too, until the game
        // is loaded again and has its own save back.
        core.nes.as_mut().expect("loaded").sram_mut()[0] = 0x11;
        stop(&mut core);
        assert!(core.saving_is_off(), "and the status bar says so");
        core.detach_battery();
        core.set_nes(Nes::from_rom(&rom).expect("loads"));
        assert!(core.attach_battery(Some(&data)).is_none());
        assert!(!core.saving_is_off());
        assert_eq!(core.nes.as_ref().expect("loaded").sram()[0], 0x5A);
    }

    /// One frame advance is one frame of the game, the head start included.
    #[test]
    fn a_frame_advance_is_not_spent_on_the_head_start() {
        let mut core = core();
        let setup = plain_setup(&core);
        let raced = setup
            .with_ghost(first_run(0).as_ghost())
            .expect("same start");
        core.start_race(raced).expect("starts");
        core.finish_getting_ready();
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race.status().frames, 1);
        assert_eq!(core.race.status().ghost, GhostState::Racing);
    }

    /// With `ram_delay = 1` the first frame has no RAM before it, so nothing says
    /// which sprites are the player's. All 64 from slot zero is not an answer.
    #[test]
    fn a_ghost_is_not_drawn_before_there_is_ram_to_go_by() {
        let map = demo_map();
        let mut nes = Nes::from_rom(&rom()).expect("loads");
        let mut ram = RamSampler::default();
        assert!(ram.shown(&map).is_none());
        ram.sample(&map, &mut nes);
        assert!(ram.shown(&map).is_none());
        ram.sample(&map, &mut nes);
        assert!(ram.shown(&map).is_some());
        let mut now = RamSampler::default();
        now.sample(&GhostMap::fallback(), &mut nes);
        assert!(now.shown(&GhostMap::fallback()).is_some());
    }

    /// A cartridge of our own that reads everything on both controller ports,
    /// sixteen times a frame and more, and mixes it into RAM, so that any input
    /// a replay leaves out is seen at the next checkpoint. `$20` counts frames.
    fn port_reader() -> Arc<[u8]> {
        let mut rom = b"NES\x1A".to_vec();
        rom.extend_from_slice(&[1, 1, 0, 0]);
        rom.resize(16, 0);
        let mut prg = vec![0xEAu8; 0x4000];
        let code: &[u8] = &[
            0x78, 0xD8, 0xA2, 0xFF, 0x9A, // SEI, CLD, LDX #$FF, TXS
            0x2C, 0x02, 0x20, 0x10, 0xFB, // BIT $2002, BPL -5
            0x2C, 0x02, 0x20, 0x10, 0xFB, // BIT $2002, BPL -5
            0xA9, 0x3F, 0x8D, 0x06, 0x20, // LDA #$3F, STA $2006
            0xA9, 0x00, 0x8D, 0x06, 0x20, // LDA #$00, STA $2006
            0xA9, 0x30, 0x8D, 0x07, 0x20, // LDA #$30, STA $2007: a white backdrop
            0xA9, 0x80, 0x8D, 0x00, 0x20, // LDA #$80, STA $2000
            0xA9, 0x0A, 0x8D, 0x01, 0x20, // LDA #$0A, STA $2001
            0xA5, 0x20, 0xC5, 0x20, 0xF0, 0xFC, // LDA $20, CMP $20, BEQ -4
            0xA9, 0x01, 0x8D, 0x16, 0x40, // LDA #1, STA $4016
            0xA9, 0x00, 0x8D, 0x16, 0x40, // LDA #0, STA $4016
            0xA2, 0x40, // LDX #64
            0xAD, 0x16, 0x40, // LDA $4016
            0x18, 0x65, 0x10, 0x2A, 0x85, 0x10, // CLC, ADC $10, ROL, STA $10
            0xAD, 0x17, 0x40, // LDA $4017
            0x45, 0x11, 0x65, 0x10, 0x85, 0x11, // EOR $11, ADC $10, STA $11
            0xCA, 0xD0, 0xEB, // DEX, BNE -21
            0x4C, 0x28, 0xC0, // JMP the frame wait
        ];
        prg[..code.len()].copy_from_slice(code);
        prg[0x100..0x103].copy_from_slice(&[0xE6, 0x20, 0x40]); // INC $20, RTI
        prg[0x3FFA..].copy_from_slice(&[0x00, 0xC1, 0x00, 0xC0, 0x00, 0xC1]);
        rom.extend_from_slice(&prg);
        rom.resize(16 + 0x4000 + 0x2000, 0);
        rom.into()
    }

    /// What is held on every input the window has, changing from frame to frame.
    fn fiddling(device: ExpansionDevice, f: usize) -> FrameInputs {
        let n = f as u16;
        FrameInputs {
            four_score: false,
            microphone: f % 7 < 3,
            expansion: device,
            mouse_nes: (n * 3 % 256, n * 5 % 240),
            mouse_pressed: f % 11 < 4,
            mouse_delta: (n as i16 % 9 - 4, n as i16 % 5 - 2),
            mouse_right: f.is_multiple_of(3),
            mouse_sensitivity: 1,
            power_pad: n.wrapping_mul(37) & 0xFFF,
            family_keyboard: [n as u8; 9],
            konami_hyper_shot: n as u8 & 0xF,
            bandai_hyper_shot: n as u8,
            network_keys: n.wrapping_mul(13),
            ..inputs(Buttons::from_bits_truncate(n as u8))
        }
    }

    /// A header corrected when the game was loaded is corrected for the ghost as
    /// well, since both consoles are built from the corrected image; so is a
    /// mirroring override, which is a hardware option. A way of loading that
    /// forgot the first would be refused, with a race already running left alone.
    #[test]
    fn the_ghost_gets_the_board_the_player_has() {
        let file = rom();
        let mut corrected = file.to_vec();
        corrected[6] ^= 1; // the other mirroring
        let corrected: Arc<[u8]> = corrected.into();
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&corrected).expect("loads"));
        core.nes
            .as_mut()
            .expect("loaded")
            .set_mirroring_override(Some(rustynes_core::rustynes_mappers::Mirroring::FourScreen));
        let nes = core.nes.as_ref().expect("loaded");
        let own = RaceSetup::from_console(corrected, nes, demo_map());
        core.start_race(own.clone()).expect("starts");
        let run = run_to_goal(&mut core, 0);
        assert!(run.movie.options.mirroring_override.is_some());
        let raced = own.clone().with_ghost(run.as_ghost()).expect("same start");
        core.start_race(raced.clone()).expect("starts");
        core.finish_getting_ready();
        for _ in 0..run.movie.len() - 1 {
            frame(&mut core, Buttons::empty());
            assert_eq!(core.race.status().ghost, GhostState::Racing);
        }
        let frames = core.race.status().frames;

        // The file's own header, with a ghost and without one.
        for mut wrong in [raced, own] {
            wrong.rom = file.clone();
            let why = core.start_race(wrong).expect_err("another board");
            assert!(why.contains("mirroring"), "{why}");
            assert_eq!(core.race.status().frames, frames, "the race goes on");
        }
    }

    /// What is on a Data Recorder's tape is not in a recording, so a run that
    /// plays one is refused in each place that would replay it.
    #[test]
    fn a_run_that_plays_a_tape_is_refused_with_the_reason() {
        use rustynes_core::data_recorder::TapeMode;
        let taped = |mode| {
            let mut m = (*first_run(0).movie).clone();
            let mut extra = m.frames[9].extra.expect("recorded");
            extra.tape = Some(mode);
            m.frames[9].extra = Some(extra);
            m
        };
        assert!(replayable(&taped(TapeMode::Stopped)).is_ok());
        assert!(
            replayable(&taped(TapeMode::Recording)).is_ok(),
            "to a blank one"
        );
        let movie = taped(TapeMode::Playing);
        let run = GhostRun {
            movie: Arc::new(movie.clone()),
            record: None,
        };
        let mut core = core();
        let setup = RaceSetup::against(rom(), run, demo_map());
        assert!(
            start(&mut core, setup)
                .expect_err("refused")
                .contains("tape")
        );
        // A check of the same movie as a challenge's result: from its start, and
        // with the goal a result needs.
        let setup = seeded_setup(demo_map().goal.as_deref());
        let mut result = (*setup.start).clone();
        result.frames.clone_from(&movie.frames);
        let c = setup.challenge.expect("one");
        assert!(
            verify_run(&rom(), &c, &result)
                .expect_err("refused")
                .contains("tape")
        );
        let here = challenge_here(&mut core, Some(movie), None).0;
        assert!(
            matches!(here.start, ChallengeStart::State(_)),
            "not by replay"
        );
    }

    /// A race for another ROM than the one loaded is refused before anything is
    /// given up for it, with a ghost that would have run on that ROM too.
    #[test]
    fn a_start_for_another_rom_leaves_the_race_running() {
        let mut other = rom().to_vec();
        *other.last_mut().expect("bytes") ^= 1;
        let other: Arc<[u8]> = other.into();
        let mut theirs = EmuCore::new();
        theirs.set_nes(Nes::from_rom(&other).expect("loads"));
        let nes = theirs.nes.as_ref().expect("loaded");
        let alone = RaceSetup::from_console(other.clone(), nes, demo_map());
        theirs.start_race(alone.clone()).expect("starts");
        let run = run_to_goal(&mut theirs, 0);
        let raced = RaceSetup::against(other, run.as_ghost(), demo_map());
        let mut core = core();
        let own = options(&core);
        start(&mut core, seeded_setup(None)).expect("starts");
        for wrong in [alone, raced] {
            let why = core.start_race(wrong).expect_err("another ROM");
            assert!(why.contains("another ROM"), "{why}");
            frame(&mut core, Buttons::RIGHT);
            assert!(core.race.is_active());
        }
        assert_eq!(core.race.status().frames, 2);
        stop(&mut core);
        assert_eq!(options(&core), own);
    }

    /// A movie that does not name its board can be raced, and so can the run made
    /// against it.
    #[test]
    fn the_run_against_a_movie_with_no_board_can_be_raced() {
        let mut old = (*first_run(0).movie).clone();
        old.board = None;
        let run = GhostRun {
            movie: Arc::new(old),
            record: None,
        };
        let mut core = core();
        let setup = RaceSetup::against(rom(), run.clone(), demo_map());
        assert!(setup.clone().with_ghost(run).is_ok());
        core.start_race(setup.clone()).expect("starts");
        let mine = run_to_goal(&mut core, 0);
        assert!(mine.movie.board.is_some());
        let again = setup.with_ghost(mine.as_ghost()).expect("the same start");
        core.start_race(again).expect("starts");
    }

    /// "Start from here" while a movie is being recorded: the recording becomes
    /// the way to the start, and is handed over whole when the race begins.
    #[test]
    fn a_recording_becomes_the_way_to_the_start() {
        let mut core = core();
        core.prepare_power_on_recording();
        let nes = core.nes.as_mut().expect("loaded");
        core.movie.start_recording_power_on(nes, true);
        for _ in 0..12 {
            frame(&mut core, Buttons::RIGHT);
        }
        let so_far = core.movie.recording_snapshot();
        let nes = core.nes.as_mut().expect("loaded");
        assert!(core.movie.recording_leads_to(nes));
        let here = challenge_here(&mut core, so_far, None).0;
        assert!(matches!(here.start, ChallengeStart::Inputs { .. }));
        // The worker replays it while the recording goes on.
        for _ in 0..3 {
            frame(&mut core, Buttons::empty());
        }
        let setup = RaceSetup::for_challenge(rom(), Arc::new(here), demo_map()).expect("rebuilt");
        let why = core.start_race(setup.clone()).expect_err("still recording");
        assert!(why.contains("recording"), "{why}");
        assert!(core.movie.is_recording(), "and it still is");
        let movie = core.finish_recording().expect("handed over");
        assert_eq!(movie.len(), 15, "all of it");
        core.start_race(setup).expect("starts");
        frame(&mut core, Buttons::RIGHT);
        assert!(core.race.is_active());
    }

    /// What owns the console's timeline keeps a race off it, and a race does not
    /// keep off another.
    #[test]
    fn a_race_starts_only_on_a_free_console() {
        let mut core = core();
        assert_eq!(core.race_start_refusal(), None);
        let movie = (*first_run(0).movie).clone();
        let nes = core.nes.as_mut().expect("loaded");
        core.movie.start_playback(nes, movie).expect("plays");
        let why = core.start_race(plain_setup(&core)).expect_err("playing");
        assert!(why.contains("movie") && core.movie.is_playing(), "{why}");
        core.movie.stop_playback(core.nes.as_mut());
        core.start_race(plain_setup(&core)).expect("starts");
        assert_eq!(core.race_start_refusal(), None);
    }

    /// The ghost and the dimming are only in the picture, so they go with it, and
    /// do not wait for a frame the paused game will not run.
    #[test]
    fn a_ghost_turned_off_while_paused_leaves_the_picture() {
        let run = first_run(0);
        let own = |core: &EmuCore| core.nes.as_ref().expect("loaded").framebuffer().to_vec();
        for (what, end) in [("off", false), ("end", true)] {
            let mut core = core();
            let setup = RaceSetup::against(rom(), run.as_ghost(), demo_map());
            start(&mut core, setup).expect("starts");
            for _ in 0..8 {
                frame(&mut core, Buttons::empty());
            }
            assert_ne!(core.present_fb, own(&core), "{what}: a ghost is drawn");
            if end {
                core.race_end();
            } else {
                core.race_ghost_off();
            }
            assert_eq!(core.present_fb, own(&core), "{what}");
            assert_eq!(core.race.is_active(), !end);
        }
        // During the head start the picture is dimmed, and no frame is counted.
        let mut core = core();
        frame(&mut core, Buttons::empty());
        core.start_race(RaceSetup::against(rom(), run.as_ghost(), demo_map()))
            .expect("starts");
        frame(&mut core, Buttons::empty());
        assert!(core.race_held_frame && core.race.is_getting_ready());
        core.race_end();
        assert_eq!(core.present_fb, own(&core));
        frame(&mut core, Buttons::empty());
        assert!(!core.race_held_frame);
    }

    /// Stopping the recording from the Movie menu ends its race, picture and all.
    #[test]
    fn a_race_stopped_from_the_movie_menu_leaves_the_picture() {
        let run = first_run(0);
        let own = |core: &EmuCore| core.nes.as_ref().expect("loaded").framebuffer().to_vec();
        for waiting in [false, true] {
            let mut core = core();
            frame(&mut core, Buttons::empty());
            core.start_race(RaceSetup::against(rom(), run.as_ghost(), demo_map()))
                .expect("starts");
            frame(&mut core, Buttons::empty());
            while !waiting && core.race.status().frames < 8 {
                frame(&mut core, Buttons::empty());
            }
            assert_ne!(core.present_fb, own(&core), "waiting: {waiting}");
            core.finish_recording().expect("the menu has it");
            assert!(!core.race.is_active());
            assert_eq!(core.present_fb, own(&core), "waiting: {waiting}");
        }
    }

    /// A game of one sprite that climbs for ever, four pixels a frame, and stays in the
    /// middle of the picture. RAM $10 is the low byte of its place in the world, 0 at
    /// power-on, when the scroll is 0 as well.
    pub(super) fn climbing_rom() -> Arc<[u8]> {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        let code = [
            0x78, 0xD8, 0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10,
            0xFB, // two frames
            0xA9, 0x00, 0x85, 0x10, 0x85, 0x11, 0x85, 0x12, // place, scroll, screen
            0x2C, 0x02, 0x20, 0x10, 0xFB, // $C014: the next vertical blank
            0xA9, 0x00, 0x8D, 0x03, 0x20, // the sprite: 99, tile 1, 0, 100
            0xA9, 0x63, 0x8D, 0x04, 0x20, 0xA9, 0x01, 0x8D, 0x04, 0x20, //
            0xA9, 0x00, 0x8D, 0x04, 0x20, 0xA9, 0x64, 0x8D, 0x04, 0x20, //
            0x38, 0xA5, 0x10, 0xE9, 0x04, 0x85, 0x10, // four up
            0xA5, 0x11, 0xD0, 0x08, // at 0: the other screen, from 240
            0xA5, 0x12, 0x49, 0x02, 0x85, 0x12, 0xA9, 0xF0, //
            0x38, 0xE9, 0x04, 0x85, 0x11, //
            0xA5, 0x12, 0x8D, 0x00, 0x20, 0xA9, 0x00, 0x8D, 0x05, 0x20, // the scroll
            0xA5, 0x11, 0x8D, 0x05, 0x20, 0xA9, 0x1E, 0x8D, 0x01, 0x20, //
            0x4C, 0x14, 0xC0,
        ];
        prg[..code.len()].copy_from_slice(&code);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        // Solid tiles, or the sprite would not be seen.
        rom.resize(rom.len() + 0x2000, 0xFF);
        rom.into()
    }

    /// A game that sets RAM $10 to 1 and runs into a JAM at once, part-way through
    /// a frame some `spin` times 256 loops after power-on.
    pub(super) fn crashing_rom(spin: u8) -> Arc<[u8]> {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..12].copy_from_slice(&[
            0xA0, spin, 0xCA, 0xD0, 0xFD, 0x88, 0xD0, 0xFA, 0xA9, 0x01, 0x85, 0x10,
        ]);
        prg[12] = 0x02;
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        rom.into()
    }

    /// The frame the CPU stops in is not a whole one, so nothing is reached in it:
    /// not in the race, and not where a run is checked.
    #[test]
    fn a_game_that_crashes_has_not_reached_its_goal() {
        let rom = crashing_rom(250);
        let goal = Some("0xH0010=1".to_string());
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom).expect("loads"));
        let nes = core.nes.as_ref().expect("loaded");
        let mut setup = RaceSetup::from_console(rom.clone(), nes, Arc::new(GhostMap::fallback()));
        setup.goal = goal.clone();
        start(&mut core, setup).expect("starts");
        let mut whole = 0;
        while core.race.is_active() {
            whole = core.race.status().frames;
            assert!(whole < 60, "it goes on after the crash");
            frame(&mut core, Buttons::empty());
        }
        let nes = core.nes.as_mut().expect("loaded");
        assert!(nes.is_jammed());
        assert_eq!(nes.cpu_bus_peek(0x10), 1);
        assert!(whole as usize > interval());
        let r = core.race.take_result().expect("what was whole is a run");
        assert_eq!(r.end, RaceEnd::Stopped);
        assert_eq!(r.movie.len(), whole as usize / interval() * interval());
        let note = core.race.status().note;
        assert!(note.contains("the game crashed"), "{note}");

        let sha = *core.nes.as_ref().expect("loaded").rom_sha256();
        let c = Challenge::from_seed(sha, 0, goal, 60);
        let mut run = c.start_movie(&rom).expect("stands");
        run.frames = vec![rustynes_core::FrameInput::default(); whole as usize + 1];
        let e = verify_run(&rom, &c, &run).expect_err("not reached");
        assert!(e.contains("crashes"), "{e}");
    }

    /// The picture is dimmed once, and the player does not wait for a head start
    /// that cannot go on.
    #[test]
    fn a_ghost_that_crashes_at_once_dims_the_picture_once() {
        let rom = crashing_rom(250);
        let mut nes = Nes::from_rom(&rom).expect("loads");
        // The last moment before the frame it stops in.
        let mut state = nes.snapshot();
        while !nes.is_jammed() {
            state = nes.snapshot();
            nes.run_frame();
        }
        let mut c = Challenge::from_seed(*nes.rom_sha256(), 0, None, 60);
        c.start = ChallengeStart::State(state);
        let map = Arc::new(GhostMap::fallback());
        let mut setup = RaceSetup::for_challenge(rom.clone(), Arc::new(c), map).expect("stands");
        let mut core = EmuCore::new();
        core.set_nes(Nes::from_rom(&rom).expect("loads"));
        let nes = core.nes.as_mut().expect("loaded");
        let mut movie = (*setup.start).clone();
        movie.frames = vec![rustynes_core::FrameInput::default(); 60];
        setup.ghost = Some(GhostRun {
            record: Some(Arc::new(RunRecord::made_up(&movie))),
            movie: Arc::new(movie),
        });
        core.race
            .start(nes, &mut core.movie, Arc::new(setup))
            .expect("starts");
        let mut picture = [90, 90, 90, 255];
        let mut waits = 0;
        while core.race.get_ready(&mut picture) {
            waits += 1;
        }
        assert_eq!((picture, waits), ([30, 30, 30, 255], 1));
    }

    /// What the player puts in the store's folder is theirs, whatever it is called:
    /// never written over, and never dropped to make room.
    #[test]
    fn the_players_files_in_the_stores_own_folder_are_theirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let timed = first_run(0);
        let mut untimed = timed.clone();
        Arc::make_mut(&mut untimed.setup).goal = None;
        store.keep(&timed).expect("kept");
        store.keep(&untimed).expect("kept");
        let record = |r: &store::KeptRun| r.path.with_extension("race.toml");
        let kept = store.runs(&sha());
        let all = |what: &[PathBuf]| -> Vec<Vec<u8>> {
            let read = |p| std::fs::read(p).expect("there");
            what.iter().map(read).collect()
        };

        // Another run's record where one would be written: beside a kept run that
        // has lost its own, and at a name that is still free.
        let folder = kept[0].path.parent().expect("a folder");
        let other = dir.path().join("other.rnm");
        save_run(&other, &first_run(10)).expect("saves");
        let notes = std::fs::read(dir.path().join("other.race.toml")).expect("there");
        let free = lasting(&timed, 40);
        let free_record = folder.join(
            kept[0]
                .file
                .replace(&format!("{:010}", timed.movie.len()), "0000000040")
                .replace(".rnm", ".race.toml"),
        );
        let next_record = folder.join(
            kept[1]
                .file
                .replace("0000000001.rnm", "0000000002.race.toml"),
        );
        let theirs = [record(&kept[0]), free_record, next_record];
        for p in &theirs {
            std::fs::write(p, &notes).expect("write");
        }
        for r in [&timed, &free] {
            let e = store.keep(r).expect_err("in the way");
            assert!(e.contains("in the way"), "{e}");
        }
        assert_eq!(all(&theirs), vec![notes.clone(); 3]);
        assert_eq!(store.runs(&sha()).len(), 2, "and no half of a pair");
        // A run with no time takes the next name.
        let untimed_next = lasting(&untimed, 20);
        assert_eq!(store.keep(&untimed_next), Ok(Kept::Best));
        assert_eq!(all(&theirs), vec![notes; 3]);
        assert!(
            store.runs_of(&untimed.movie, None)[0]
                .file
                .contains("0000000003")
        );

        // Runs of their own under the store's kind of name, past the cap, with a
        // record and without; and one of the store's that they replaced.
        let first = store
            .runs_of(&untimed.movie, None)
            .pop()
            .expect("the first");
        let mut theirs = Vec::new();
        for n in [4, 5] {
            let name = first.file.replace("0000000001", &format!("{n:010}"));
            theirs.push(folder.join(name));
        }
        save_run(&theirs[0], &lasting(&untimed, 21)).expect("saves");
        std::fs::write(&theirs[1], lasting(&untimed, 22).movie.serialize()).expect("write");
        save_run(&first.path, &lasting(&untimed, 23)).expect("saves");
        theirs.extend([first.path.clone(), record(&first)]);
        // And a copy of one the store wrote, record and all.
        for end in [".rnm", ".race.toml"] {
            let at = |n: &str| folder.join(first.file.replace("0000000001.rnm", n) + end);
            std::fs::copy(at("0000000003"), at("0000000006")).expect("copied");
            theirs.push(at("0000000006"));
        }
        let was = all(&theirs);
        for n in 24..24 + store::KEEP_RUNS + 2 {
            assert_eq!(store.keep(&lasting(&untimed, n)), Ok(Kept::Best));
        }
        assert_eq!(all(&theirs), was);
        let kept = store.runs_of(&untimed.movie, None);
        assert!(kept.len() <= store::KEEP_RUNS + 4, "{}", kept.len());
    }

    /// A recording that cannot be deleted keeps its record.
    #[test]
    fn a_run_that_cannot_be_dropped_stays_whole() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        store.keep(&first_run(0)).expect("kept");
        let path = store.runs(&sha())[0].path.clone();
        let refuse = |p: &std::path::Path| {
            if p == path {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                std::fs::remove_file(p)
            }
        };
        store::drop_run(&path, refuse);
        assert_eq!(load_run(&path), Ok(filed(&first_run(0))));
        store::drop_run(&path, |p| std::fs::remove_file(p));
        let left = std::fs::read_dir(path.parent().expect("a folder")).expect("there");
        assert_eq!(left.count(), 0);
    }

    /// A link has the contents of what it points to, but is not a file the store
    /// made: not the recording, not its record, not a challenge.
    #[cfg(unix)]
    #[test]
    fn a_link_in_the_stores_folder_is_the_players() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = |store: &str| {
            let at = dir.path().join(store).join("races");
            let at = at.join(hex::encode(sha()));
            std::fs::create_dir_all(&at).expect("made");
            at
        };
        let is_link = |p: &PathBuf| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink());
        let mut untimed = first_run(0);
        Arc::make_mut(&mut untimed.setup).goal = None;
        let mut c = Challenge::from_seed(sha(), 3, demo_map().goal.clone(), 900);
        // A run and a challenge in another store.
        let other = RaceStore::new(dir.path().join("other"));
        other.keep(&untimed).expect("kept");
        c.id = Some("d-20261201".into());
        other.keep_challenge(&c).expect("kept");
        for (what, record_too) in [("both", true), ("recording", false)] {
            let store = RaceStore::new(dir.path().join(what));
            let mut links = Vec::new();
            for e in std::fs::read_dir(folder("other")).expect("there") {
                let e = e.expect("reads");
                let to = folder(what).join(e.file_name());
                let name = e.file_name().into_string().expect("utf-8");
                if name.ends_with(".race.toml") && !record_too {
                    std::fs::copy(e.path(), to).expect("copied");
                } else {
                    symlink(e.path(), &to).expect("linked");
                    links.push(to);
                }
            }
            assert_eq!(links.len(), if record_too { 3 } else { 2 });
            for n in 20..=20 + store::KEEP_RUNS {
                assert_eq!(store.keep(&lasting(&untimed, n)), Ok(Kept::Best));
            }
            // Nor is one written through, or over.
            c.id = Some("d-20261201".into());
            c.limit_frames = 901;
            store.keep_challenge(&c).expect_err("in the way");
            c.limit_frames = 900;
            store.keep_challenge(&c).expect("as it is there already");
            for day in 2..KEEP_CHALLENGES + 4 {
                c.id = Some(format!("d-202612{day:02}"));
                store.keep_challenge(&c).expect("writes");
            }
            assert!(links.iter().all(is_link), "{what}");
        }
    }

    /// What the store needs no more goes, also when it was stopped half-way; and a
    /// name it could not read back is never given out.
    #[test]
    fn the_store_tidies_after_itself_and_gives_out_only_its_own_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let mut untimed = first_run(0);
        Arc::make_mut(&mut untimed.setup).goal = None;
        store.keep(&untimed).expect("kept");
        store.keep(&lasting(&untimed, 20)).expect("kept");
        let runs = store.runs(&sha());
        let record = |r: &store::KeptRun| r.path.with_extension("race.toml");
        let [second, first] = &runs[..] else {
            panic!("two runs");
        };
        // Stopped between the two halves of a removal; and a record of theirs.
        std::fs::remove_file(&first.path).expect("removed");
        let theirs = first
            .path
            .with_file_name(first.file.replace("0000000001.rnm", "0000000009.race.toml"));
        std::fs::copy(record(first), &theirs).expect("copied");
        store.keep(&lasting(&untimed, 21)).expect("kept");
        assert!(!record(first).exists() && record(second).exists());
        assert!(theirs.exists());

        // An empty file is a file too, if it is not one the store leaves.
        let timed = first_run(0);
        assert_eq!(store.keep(&timed), Ok(Kept::Best));
        let timed_run = store.runs(&sha()).remove(0);
        std::fs::remove_file(&timed_run.path).expect("removed");
        std::fs::write(record(&timed_run), b"").expect("write");
        let e = store.keep(&timed).expect_err("in the way");
        assert!(e.contains("in the way"), "{e}");

        let last = first.file.replace("0000000001", "9999999999");
        std::fs::write(first.path.with_file_name(last), b"theirs").expect("write");
        let before = std::fs::read_dir(first.path.parent().expect("a folder"));
        let before = before.expect("there").count();
        let e = store.keep(&lasting(&untimed, 22)).expect_err("no name");
        assert!(e.contains("no name is left"), "{e}");
        let after = std::fs::read_dir(first.path.parent().expect("a folder"));
        assert_eq!(after.expect("there").count(), before);
    }

    /// The same for challenges.
    #[test]
    fn the_players_challenges_are_never_written_over_or_dropped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let mut c = Challenge::from_seed(sha(), 3, demo_map().goal.clone(), 900);
        c.id = Some("d-20261201".into());
        store.keep_challenge(&c).expect("kept");
        let folder = dir.path().join("races").join(hex::encode(sha()));
        let path = std::fs::read_dir(&folder)
            .expect("there")
            .next()
            .expect("one")
            .expect("reads")
            .path();
        // The kept one, with a limit of their own.
        let text = std::fs::read_to_string(&path).expect("there");
        let mine = text.replace("900", "800");
        assert_ne!(mine, text);
        std::fs::write(&path, &mine).expect("write");
        c.limit_frames = 901;
        let e = store.keep_challenge(&c).expect_err("theirs");
        assert!(e.contains("in the way"), "{e}");
        for day in 2..KEEP_CHALLENGES + 4 {
            c.id = Some(format!("d-202612{day:02}"));
            store.keep_challenge(&c).expect("writes");
        }
        assert_eq!(std::fs::read_to_string(&path).expect("there"), mine);

        // The same challenge is no conflict, with the store's first line or not.
        let (_, own) = text.split_once('\n').expect("a first line");
        std::fs::write(&path, own).expect("write");
        c.id = Some("d-20261201".into());
        c.limit_frames = 900;
        store.keep_challenge(&c).expect("it is there already");
        assert_eq!(std::fs::read_to_string(&path).expect("there"), own);
    }

    /// A record beside the file being replaced is replaced with it only if it is
    /// that file's own; and a folder is no run, whatever its name.
    #[test]
    fn saving_a_run_leaves_the_record_of_another_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let at = |name: &str| dir.path().join(name);
        let (a, b) = (first_run(0), first_run(10));
        save_run(&at("a.rnm"), &a).expect("saves");
        save_run(&at("a.rnm"), &b).expect("its own pair is replaced");
        // The record of `a` next to another recording, and next to none.
        let record = std::fs::read(at("a.race.toml")).expect("there");
        save_run(&at("b.rnm"), &a).expect("saves");
        for name in ["b", "c"] {
            let beside = at(&format!("{name}.race.toml"));
            std::fs::write(&beside, &record).expect("copied");
            let e = save_run(&at(&format!("{name}.rnm")), &a).expect_err("refused");
            assert!(e.contains("in the way"), "{e}");
            assert_eq!(std::fs::read(&beside).expect("there"), record);
        }
        assert!(!at("c.rnm").exists());

        let store = RaceStore::new(dir.path().join("data"));
        assert_eq!(store.keep(&b), Ok(Kept::Best));
        let sha = b.movie.rom_sha256;
        let [kept] = &store.runs(&sha)[..] else {
            panic!("one run");
        };
        let path = kept.path.clone();
        std::fs::remove_file(&path).expect("removed");
        std::fs::create_dir(&path).expect("a folder in its place");
        assert_eq!(store.runs(&sha).len(), 0);
    }

    /// A list that cannot be read is not an empty one, and a name that is taken is
    /// not free because the list did not show it: nothing is written either way.
    #[test]
    fn a_run_is_never_kept_over_another() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let timed = first_run(0);
        let mut untimed = timed.clone();
        Arc::make_mut(&mut untimed.setup).goal = None;
        let mut c = Challenge::from_seed(sha(), 3, demo_map().goal.clone(), 900);
        c.id = Some("d-20261218".into());

        // A file where the folder would be.
        let folder = dir.path().join("races").join(hex::encode(sha()));
        std::fs::create_dir_all(dir.path().join("races")).expect("made");
        std::fs::write(&folder, b"in the way").expect("write");
        for e in [
            store.keep(&timed).expect_err("timed"),
            store.keep(&untimed).expect_err("untimed"),
            store.keep_challenge(&c).expect_err("a challenge"),
        ] {
            assert!(e.contains("cannot read"), "{e}");
        }
        assert_eq!(std::fs::read(&folder).expect("there"), b"in the way");
        assert_eq!(store.runs(&sha()).len(), 0);
        std::fs::remove_file(&folder).expect("removed");

        // Names that are taken by what the list leaves out, here a folder.
        for r in [&timed, &untimed] {
            store.keep(r).expect("kept");
        }
        let paths: Vec<_> = store.runs(&sha()).iter().map(|r| r.path.clone()).collect();
        assert_eq!(paths.len(), 2);
        for path in &paths {
            std::fs::remove_file(path).expect("removed");
            std::fs::create_dir(path).expect("made");
        }
        let e = store.keep(&timed).expect_err("taken");
        assert!(e.contains("cannot keep the run in"), "{e}");
        // A run with no time takes the next name.
        assert_eq!(store.keep(&untimed), Ok(Kept::Best));
        let [next] = &store.runs(&sha())[..] else {
            panic!("one run");
        };
        assert!(next.file.ends_with("-0000000002.rnm"), "{}", next.file);
        std::fs::remove_file(&next.path).expect("removed");
        assert!(paths.iter().all(|p| p.is_dir()));
        for path in &paths {
            std::fs::remove_dir(path).expect("removed");
            // What a crash leaves of a run being kept is no run, nor in the way.
            std::fs::write(path, b"").expect("write");
        }
        assert_eq!(store.runs(&sha()).len(), 0);
        for r in [&timed, &untimed] {
            assert_eq!(store.keep(r), Ok(Kept::Best));
        }

        // A run that appears after the list was made.
        let was = std::fs::read(&paths[0]).expect("there");
        assert!(store::claim(&paths[0]).is_err());
        assert_eq!(std::fs::read(&paths[0]).expect("there"), was);

        // A folder that can be written to and not listed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |m| {
                let m = std::fs::Permissions::from_mode(m);
                std::fs::set_permissions(&folder, m).expect("set");
            };
            let was = std::fs::read(&paths[1]).expect("there");
            let other = lasting(&untimed, 20);
            mode(0o300);
            if std::fs::read_dir(&folder).is_err() {
                assert!(store.keep(&other).is_err());
            }
            mode(0o700);
            assert_eq!(std::fs::read(&paths[1]).expect("there"), was);
        }
    }

    /// Two races can end between two looks at the results. Both are handed over,
    /// each with the kept run it was against.
    #[test]
    fn a_result_waits_behind_the_one_before_it() {
        let mut core = core();
        let mut lengths = Vec::new();
        for kept in ["a.rnm", "b.rnm"] {
            let mut setup = plain_setup(&core);
            setup.limit_frames = Some(6 + lengths.len() as u32);
            setup.kept = Some(kept.to_string());
            start(&mut core, setup).expect("starts");
            while core.race.is_active() {
                frame(&mut core, Buttons::empty());
            }
            lengths.push(core.race.last().expect("ended").movie.len());
        }
        for (kept, length) in ["a.rnm", "b.rnm"].iter().zip(lengths) {
            let mut r = core.race.take_result().expect("kept");
            assert_eq!(r.movie.len(), length);
            assert_eq!(r.diverged_run(), None);
            r.ghost = GhostState::Diverged(5);
            assert_eq!(r.diverged_run().as_deref(), Some(*kept));
        }
        assert!(core.race.take_result().is_none());
    }

    /// A run ended by hand had no goal, and racing it has none, whatever the map
    /// installed since says. A bare recording goes by the map.
    #[test]
    fn a_run_without_a_goal_is_raced_without_one() {
        let map = demo_map();
        assert!(map.goal.is_some());
        let mut run = first_run(0).as_ghost();
        let goal = |run: &GhostRun| RaceSetup::against(rom(), run.clone(), demo_map()).goal;
        assert_eq!(goal(&run), map.goal);
        let mut record = (**run.record.as_ref().expect("recorded")).clone();
        record.goal = None;
        run.record = Some(Arc::new(record));
        assert_eq!(goal(&run), None);
        run.record = None;
        assert_eq!(goal(&run), map.goal);
    }

    /// A race and a `TAStudio` project both own the console's timeline.
    #[test]
    fn a_race_does_not_start_under_tastudio() {
        let mut core = core();
        core.tas_session_active = true;
        let why = core.start_race(plain_setup(&core)).expect_err("refused");
        assert!(why.contains("TAStudio"), "{why}");
        assert!(!core.movie.is_recording());
    }

    /// Keeping the same run with no goal twice keeps it once, and costs no other.
    #[test]
    fn an_untimed_run_is_kept_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let untimed = |from| {
            let mut r = first_run(from);
            r.setup = Arc::new(RaceSetup {
                goal: None,
                ..(*r.setup).clone()
            });
            r
        };
        let (a, b) = (untimed(0), untimed(10));
        assert_eq!(store.keep(&a), Ok(Kept::Best));
        assert_eq!(store.keep(&b), Ok(Kept::Best));
        for _ in 0..KEEP_RUNS {
            assert_eq!(store.keep(&b), Ok(Kept::Kept));
            assert_eq!(store.keep(&a), Ok(Kept::Kept));
        }
        assert_eq!(store.runs(&a.movie.rom_sha256).len(), 2);
    }

    /// What the player accepted for one ghost is not accepted for the next.
    #[test]
    fn consent_does_not_pass_to_another_ghost() {
        let mut setup = plain_setup(&core());
        setup.accept_unchecked = true;
        let next = setup
            .with_ghost(first_run(0).as_ghost())
            .expect("same start");
        assert!(!next.accept_unchecked);
    }

    /// Everything a frame was played with is replayed by the ghost, by the
    /// rebuilding of a start and by the check of a result, for every device the
    /// program can plug in, and goes with the frames when a run is cut.
    #[test]
    #[allow(clippy::too_many_lines)] // one run, through all three replays
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn every_device_is_replayed_wherever_a_run_is() {
        use ExpansionDevice as D;
        let rom = port_reader();
        let sha = *Nes::from_rom(&rom).expect("loads").rom_sha256();
        let map = Arc::new(GhostMap::fallback());
        let fresh = || {
            let mut core = EmuCore::new();
            core.set_nes(Nes::from_rom(&rom).expect("loads"));
            core
        };
        let seeded = |goal| Challenge::from_seed(sha, 7, goal, 600);
        let goal = {
            // The frame count goes on from whatever the seed put there.
            let mut nes = Nes::from_rom(&rom).expect("loads");
            let start = seeded(None).start_movie(&rom).expect("starts");
            start.seek_to_start(&mut nes).expect("seeks");
            format!("0xH0020={}", nes.wram()[0x20].wrapping_add(9))
        };
        let devices = [
            D::None,
            D::Zapper,
            D::Vaus,
            D::PowerPad,
            D::SnesMouse,
            D::FamilyKeyboard,
            D::FamilyTrainer,
            D::SuborKeyboard,
            D::KonamiHyperShot,
            D::BandaiHyperShot,
            D::HoriTrack,
            D::NetworkController,
        ];
        for device in devices {
            // No `_`: a device added later has to be added above.
            match device {
                D::None
                | D::Zapper
                | D::Vaus
                | D::PowerPad
                | D::SnesMouse
                | D::FamilyKeyboard
                | D::FamilyTrainer
                | D::SuborKeyboard
                | D::KonamiHyperShot
                | D::BandaiHyperShot
                | D::HoriTrack
                | D::NetworkController => {}
            }
            let what = format!("{device:?}");
            let challenge = Arc::new(seeded(Some(goal.clone())));
            let setup = RaceSetup::for_challenge(rom.clone(), challenge.clone(), map.clone())
                .expect("same ROM");
            let mut core = fresh();
            core.start_race(setup.clone()).expect("starts");
            let mut run = None;
            for f in 0..60 {
                frame_with(&mut core, &fiddling(device, f), &mut Speakers::default());
                run = core.race.take_result();
                if run.is_some() {
                    break;
                }
            }
            let run = run.unwrap_or_else(|| panic!("{what}: no finish"));
            assert_eq!(run.end, RaceEnd::Finished, "{what}");

            // As a file, the way a friend gets it.
            let movie = Movie::deserialize(&run.movie.serialize()).expect("reads");
            assert_eq!(movie, *run.movie, "{what}");
            assert_eq!(
                verify_run(&rom, &challenge, &movie),
                Ok(movie.len() as u32),
                "{what}"
            );
            let ghost = run.as_ghost();
            let mut core = fresh();
            let raced = setup.clone().with_ghost(ghost).expect("same start");
            core.start_race(raced).expect("starts");
            core.finish_getting_ready();
            for f in 0..movie.len() - 1 {
                frame(&mut core, Buttons::empty());
                assert_eq!(core.race.status().ghost, GhostState::Racing, "{what}, {f}");
            }

            // The same run with the devices left out is another run: the check
            // above is able to fail.
            let mut without = movie.clone();
            for f in &mut without.frames {
                f.extra = None;
            }
            let record = run
                .record
                .as_ref()
                .clone()
                .of_epoch(EMULATION_EPOCH, &without);
            let forgot = GhostRun {
                movie: Arc::new(without),
                record: Some(Arc::new(record)),
            };
            let mut core = fresh();
            let raced = setup.with_ghost(forgot).expect("same start");
            core.start_race(raced).expect("starts");
            core.finish_getting_ready();
            for _ in 0..movie.len() {
                frame(&mut core, Buttons::empty());
            }
            assert!(
                matches!(core.race.status().ghost, GhostState::Diverged(_))
                    || core
                        .race
                        .last()
                        .is_some_and(|r| matches!(r.ghost, GhostState::Diverged(_))),
                "{what}: the program does not see the device"
            );

            // As a lead-in, and cut at a checkpoint by a reset.
            let mut core = fresh();
            let own = RaceSetup::from_console(
                rom.clone(),
                core.nes.as_ref().expect("loaded"),
                map.clone(),
            );
            core.start_race(own).expect("starts");
            for f in 0..7 {
                frame_with(&mut core, &fiddling(device, f), &mut Speakers::default());
            }
            let lead_in = core.movie.recording_snapshot().expect("recording");
            let nes = core.nes.as_mut().expect("loaded");
            let here = Here::of(nes, Some(lead_in.clone()), true);
            let (here, start) = here.challenge(&rom, None, 600).expect("the same game");
            assert!(matches!(here.start, ChallengeStart::Inputs { .. }));
            let rebuilt = here
                .start_movie(&rom)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(rebuilt == start, "{what}");
            core.nes.as_mut().expect("loaded").reset();
            stop(&mut core);
            let cut = core.race.last().expect("kept").clone();
            assert_eq!(cut.movie.len(), 5, "{what}");
            assert_eq!(cut.movie.frames[..], lead_in.frames[..5], "{what}");
            let bytes = cut.movie.serialize();
            assert_eq!(
                Movie::deserialize(&bytes).expect("reads"),
                *cut.movie,
                "{what}"
            );
            let mut core = fresh();
            let raced = RaceSetup::against(rom.clone(), cut.as_ghost(), map.clone());
            core.start_race(raced).expect("starts");
            core.finish_getting_ready();
            for f in 0..5 {
                frame(&mut core, Buttons::empty());
                assert_eq!(core.race.status().ghost, GhostState::Racing, "{what}, {f}");
            }
        }
    }

    /// A run ended before its first frame (paused, or while the ghost takes its
    /// head start) is nothing to keep, and its options go back all the same.
    #[test]
    fn a_run_of_no_frames_is_not_a_result() {
        let mut core = core();
        let before = options(&core);
        start(&mut core, seeded_setup(None)).expect("starts");
        stop(&mut core);
        assert!(core.race.last().is_none() && core.race.take_result().is_none());
        assert_eq!(options(&core), before);
        assert!(!core.movie.is_recording());
    }

    /// Nothing the reader refuses is ever written, or displaces anything.
    #[test]
    fn a_record_that_would_not_read_back_is_never_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().join("data"));
        let mut good = first_run(0);
        good.setup = Arc::new(RaceSetup {
            goal: None,
            ..(*good.setup).clone()
        });
        for n in 0..KEEP_RUNS {
            let mut m = (*good.movie).clone();
            m.rerecord_count = n as u32;
            let mut r = good.clone();
            pad(&mut r, m);
            store.keep(&r).expect("kept");
        }
        let kept = store.runs(&good.movie.rom_sha256);
        assert_eq!(kept.len(), KEEP_RUNS);

        let mut none = (*good.movie).clone();
        none.frames.clear();
        // More checkpoints than the reader takes.
        let mut endless = (*good.movie).clone();
        let input = endless.frames[0];
        endless.frames.resize(interval() * 60_000, input);
        let mut shorter = (*good.movie).clone();
        shorter.frames.truncate(9);
        let with = |movie: Movie, record: RunRecord| RaceResult {
            movie: Arc::new(movie),
            record: Arc::new(record),
            ..good.clone()
        };
        for (what, bad) in [
            ("no frames", with(none.clone(), RunRecord::made_up(&none))),
            (
                "too long",
                with(endless.clone(), RunRecord::made_up(&endless)),
            ),
            ("another run's", with(shorter, (*good.record).clone())),
        ] {
            assert!(store.keep(&bad).is_err(), "{what}");
            assert_eq!(store.runs(&good.movie.rom_sha256), kept, "{what}");
        }
        let path = dir.path().join("run.rnm");
        let empty = with(none.clone(), RunRecord::made_up(&none));
        let why = save_run(&path, &empty).expect_err("nothing to save");
        assert!(why.contains("no frames"), "{why}");
        assert!(!path.exists() && !path.with_extension("race.toml").exists());
        save_run(&path, &good).expect("the path is still free");
        assert!(load_run(&path).expect("loads").record.is_some());
    }

    /// A record that names the right file and describes another run is not one.
    #[test]
    fn a_record_of_another_length_or_epoch_is_ignored() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("run.rnm");
        let run = first_run(0);
        save_run(&path, &run).expect("saves");
        let beside = path.with_extension("race.toml");
        let text = std::fs::read_to_string(&beside).expect("there");
        let frames = run.movie.len();
        assert!(!frames.is_multiple_of(interval()));
        for (from, to) in [
            (
                format!("frames = {frames}"),
                format!("frames = {}", frames + 1),
            ),
            (
                format!("epoch = {EMULATION_EPOCH}"),
                "epoch = 1".to_string(),
            ),
        ] {
            let crafted = text.replacen(&from, &to, 1);
            assert_ne!(crafted, text);
            assert!(RunRecord::from_toml(&crafted).is_ok(), "well formed");
            std::fs::write(&beside, crafted).expect("write");
            assert_eq!(load_run(&path).expect("loads").record, None, "{to}");
        }
    }

    /// A start that is refused costs nothing, the race under way included.
    #[test]
    fn a_refused_start_leaves_the_race_running() {
        let mut core = core();
        start(&mut core, seeded_setup(None)).expect("starts");
        for _ in 0..6 {
            frame(&mut core, Buttons::RIGHT);
        }
        let mut empty = (*first_run(0).movie).clone();
        empty.frames.clear();
        let run = GhostRun {
            movie: Arc::new(empty),
            record: None,
        };
        let refused = RaceSetup::against(rom(), run, demo_map());
        start(&mut core, refused).expect_err("no frames");
        frame(&mut core, Buttons::RIGHT);
        assert_eq!(core.race.status().frames, 7);
        stop(&mut core);
        assert_eq!(core.race.last().expect("a result").movie.len(), 7);
    }

    #[test]
    fn a_movie_that_cannot_be_raced_is_refused_and_the_game_goes_on() {
        let good = first_run(0).movie;
        let mut core = core();
        for _ in 0..3 {
            frame(&mut core, Buttons::RIGHT);
        }
        let before = core.nes.as_ref().expect("loaded").snapshot();
        let refuse = |core: &mut EmuCore, movie: Movie, why: &str| {
            let run = GhostRun {
                movie: Arc::new(movie),
                record: None,
            };
            let e = start(core, RaceSetup::against(rom(), run, demo_map())).expect_err("refused");
            assert!(e.contains(why), "{e}");
            assert!(!core.race.is_active() && !core.movie.is_recording());
            assert!(core.nes.as_ref().expect("loaded").snapshot() == before);
        };
        let mut other_rom = (*good).clone();
        other_rom.rom_sha256 = [1; 32];
        refuse(&mut core, other_rom, "different ROM");
        // From another version with nothing to check it by: only once told.
        let mut uncheckable = (*good).clone();
        uncheckable.epoch -= 1;
        refuse(&mut core, uncheckable, UNCHECKED_NOTICE);
        let mut overclocked = (*good).clone();
        overclocked.options.extra_scanlines = 10;
        refuse(&mut core, overclocked, "extra scanlines");
        let mut empty = (*good).clone();
        empty.frames.clear();
        refuse(&mut core, empty, "no frames");
        let mut bad_state = (*good).clone();
        bad_state.start = StartPoint::SaveState(vec![0; 64]);
        refuse(&mut core, bad_state, "save state");

        // Malformed files.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bad.rnm");
        let bytes = good.serialize();
        std::fs::write(&path, &bytes[..40]).expect("write");
        assert!(load_run(&path).expect_err("short").contains("truncated"));
        let mut old_format = bytes;
        old_format[8] = 8;
        std::fs::write(&path, &old_format).expect("write");
        assert!(
            load_run(&path)
                .expect_err("format")
                .contains("format version 8")
        );
        std::fs::write(
            &path,
            b"not a movie, and longer than a header would need to be.....",
        )
        .expect("write");
        assert!(load_run(&path).expect_err("magic").contains("magic"));
    }

    /// Gate: two entrants given the same challenge file start from byte-identical
    /// states, whatever each had configured and played; another seed differs.
    #[test]
    fn two_entrants_of_one_challenge_start_byte_identical() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("friend.rnchallenge");
        let sha = sha();
        let seeded = Challenge::from_seed(sha, 0xDEAD_BEEF, demo_map().goal.clone(), 900);
        let enter = |path: &std::path::Path, prepare: &dyn Fn(&mut EmuCore)| {
            let mut core = core();
            prepare(&mut core);
            let c = Arc::new(load_challenge(path).expect("loads"));
            let setup = RaceSetup::for_challenge(rom(), c, demo_map()).expect("same ROM");
            start(&mut core, setup).expect("starts");
            core
        };
        let plain = |_: &mut EmuCore| {};
        let busy = |core: &mut EmuCore| {
            let nes = core.nes.as_mut().expect("loaded");
            nes.set_power_on_ram(PowerOnRam::Seeded(99));
            nes.set_cpu_overclock(2);
            nes.add_genie_code("SXIOPO").expect("a valid code");
            for _ in 0..7 {
                frame(core, Buttons::RIGHT);
            }
        };
        let state = |c: &EmuCore| c.nes.as_ref().expect("loaded").snapshot();

        std::fs::write(&path, seeded.to_toml()).expect("write");
        let (mut a, mut b) = (enter(&path, &plain), enter(&path, &busy));
        assert!(state(&a) == state(&b), "a seed start");
        let by_seed = enter(&path, &plain);
        // ... and stay equal under equal play, options included.
        for _ in 0..8 {
            frame(&mut a, Buttons::RIGHT);
            frame(&mut b, Buttons::RIGHT);
        }
        assert!(state(&a) == state(&b));
        assert_eq!(
            a.nes.as_mut().expect("loaded").peek(0x0300),
            b.nes.as_mut().expect("loaded").peek(0x0300)
        );

        // The same from a save state.
        let mut from_state = seeded.clone();
        from_state.start = ChallengeStart::State(state(&a));
        std::fs::write(&path, from_state.to_toml()).expect("write");
        let (a, b) = (enter(&path, &plain), enter(&path, &busy));
        assert!(state(&a) == state(&b), "a state start");
        assert!(a.nes.as_ref().expect("loaded").frame() > 6, "mid-game");

        // ... and from a recorded lead-in, which is what a run in progress gives,
        // made under another epoch.
        let recording = a.movie.recording_snapshot().expect("recording");
        assert!(matches!(recording.start, StartPoint::SaveState(_)));
        let mut c = {
            let mut core = core();
            let setup = plain_setup(&core);
            start(&mut core, setup).expect("starts");
            for _ in 0..8 {
                frame(&mut core, Buttons::RIGHT);
            }
            core
        };
        let lead_in = c.movie.recording_snapshot().expect("recording");
        let here = state(&c);
        let mut by_inputs = challenge_here(&mut c, Some(lead_in), demo_map().goal.clone()).0;
        assert!(matches!(by_inputs.start, ChallengeStart::Inputs { .. }));
        by_inputs.epoch -= 1;
        std::fs::write(&path, by_inputs.to_toml()).expect("write");
        let (mut d, e) = (enter(&path, &plain), enter(&path, &busy));
        assert!(state(&d) == state(&e), "a lead-in start");
        assert!(state(&d) == here, "and it is where the recording was");
        frame(&mut c, Buttons::empty());

        // A start that cannot be rebuilt here says so.
        let refused = |c: &Challenge| {
            let c = Arc::new(Challenge::from_toml(&c.to_toml()).expect("parses"));
            RaceSetup::for_challenge(rom(), c, demo_map()).expect_err("refused")
        };
        if let ChallengeStart::Inputs { check, .. } = &mut by_inputs.start {
            *check ^= 1;
        }
        assert!(refused(&by_inputs).contains("cannot be rebuilt exactly"));
        let mut unloadable = seeded.clone();
        let mut old = here;
        old[8..10].copy_from_slice(&2u16.to_le_bytes());
        unloadable.start = ChallengeStart::State(old);
        // It names both versions' epochs, so that the two players can see whose is
        // the older one.
        unloadable.epoch = EMULATION_EPOCH + 1;
        let why = refused(&unloadable);
        assert!(why.contains("starts from a seed"), "{why}");
        let epochs = format!(
            "epoch {}; this one is {EMULATION_EPOCH}",
            EMULATION_EPOCH + 1
        );
        assert!(why.contains(&epochs), "{why}");
        // The epoch is the challenge's. Its state can be younger, made here by
        // replaying an older challenge's recorded start.
        assert!(why.contains("The challenge was made under"), "{why}");
        // With no recording from power-on, the state itself is embedded.
        let embedded = challenge_here(&mut d, None, None).0;
        assert!(matches!(embedded.start, ChallengeStart::State(_)));

        let mut other = seeded;
        other.start = ChallengeStart::Seed(1);
        std::fs::write(&path, other.to_toml()).expect("write");
        let c = enter(&path, &plain);
        let ram = |c: &EmuCore| c.nes.as_ref().expect("loaded").wram()[0x300..].to_vec();
        assert!(
            ram(&c) != ram(&core()) && ram(&c) != ram(&by_seed),
            "another seed"
        );
    }

    /// "Start from here": the challenge, and the start this machine makes of it.
    fn challenge_here(
        core: &mut EmuCore,
        recording: Option<Movie>,
        goal: Option<String>,
    ) -> (Challenge, Movie) {
        let nes = core.nes.as_mut().expect("loaded");
        let here = Here::of(nes, recording, true);
        here.challenge(&rom(), goal, 900).expect("the same game")
    }

    /// Whoever is given the challenge starts from the bytes its maker started from,
    /// though the maker's console has played before and the other's plays the recording:
    /// so the maker need not wait for a replay. On boards of several kinds.
    #[test]
    fn the_maker_of_a_challenge_starts_where_everyone_else_will() {
        let roms = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms");
        for (name, frames) in [
            ("ghost/ghost_demo.nes", 25),
            ("nestest/nestest.nes", 25),
            ("accuracycoin/AccuracyCoin.nes", 40),
            ("blargg/mmc3_test_2/1-clocking.nes", 40),
            ("mmc5/mapper_mmc5test_v2.nes", 40),
            ("rambo1/g6_raster.nes", 40),
            ("blargg/apu_test/1-len_ctr.nes", 40),
        ] {
            let rom = std::fs::read(roms.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut core = EmuCore::new();
            core.set_nes(Nes::from_rom(&rom).expect("loads"));
            for _ in 0..13 {
                frame(&mut core, Buttons::START);
            }
            core.prepare_power_on_recording();
            let nes = core.nes.as_mut().expect("loaded");
            core.movie.start_recording_power_on(nes, false);
            for n in 0..frames {
                let held = [Buttons::RIGHT, Buttons::START, Buttons::A][n / 3 % 3];
                frame(&mut core, held);
            }
            let recording = core.movie.recording_snapshot();
            let nes = core.nes.as_mut().expect("loaded");
            let here = Here::of(nes, recording, true);
            let (challenge, start) = here.challenge(&rom, None, 900).expect("the same game");
            assert!(matches!(challenge.start, ChallengeStart::Inputs { .. }));
            let theirs = Challenge::from_toml(&challenge.to_toml()).expect("parses");
            assert!(theirs.start_movie(&rom) == Ok(start), "{name}");
        }
    }

    /// After a rewind the recording still has every input, and playing it leads
    /// somewhere else.
    #[test]
    fn a_recording_that_was_rewound_is_no_way_to_the_start() {
        let mut core = core();
        core.nes.as_mut().expect("loaded").enable_rewind();
        core.prepare_power_on_recording();
        let nes = core.nes.as_mut().expect("loaded");
        core.movie.start_recording_power_on(nes, false);
        for _ in 0..20 {
            frame(&mut core, Buttons::RIGHT);
        }
        let leads = |core: &EmuCore| {
            let nes = core.nes.as_ref().expect("loaded");
            core.movie.recording_leads_to(nes)
        };
        assert!(leads(&core));
        let back = FrameInputs {
            rewind_held: true,
            ..inputs(Buttons::empty())
        };
        frame_with(&mut core, &back, &mut Speakers::default());
        assert!(core.movie.is_recording() && !leads(&core));
        let recording = core.movie.recording_snapshot();
        let nes = core.nes.as_mut().expect("loaded");
        let here = Here::of(nes, recording, false);
        let c = here.challenge(&rom(), None, 60).expect("a state").0;
        assert!(matches!(c.start, ChallengeStart::State(_)));
    }

    /// The replay of a long lead-in, and of a result, is given up at the next frame.
    #[test]
    fn a_replay_that_is_not_wanted_any_more_stops() {
        let asked = std::cell::Cell::new(0);
        let wanted = || {
            asked.set(asked.get() + 1);
            asked.get() < 5
        };
        let mut c = Challenge::from_seed(sha(), 1, None, 900);
        c.start = ChallengeStart::Inputs {
            lead_in: first_run(0).movie.serialize(),
            check: 0,
        };
        let c = Arc::new(c);
        let e = RaceSetup::for_challenge_while(rom(), c, demo_map(), &wanted).expect_err("stopped");
        assert_eq!((e.as_str(), asked.get()), (challenge::NOT_WANTED, 5));
        asked.set(0);
        let setup = seeded_setup(demo_map().goal.as_deref());
        let mut movie = (*setup.start).clone();
        movie.frames.clone_from(&first_run(0).movie.frames);
        let c = setup.challenge.expect("one");
        let e = challenge::verify_run_while(&rom(), &c, &movie, &wanted).expect_err("stopped");
        assert_eq!((e.as_str(), asked.get()), (challenge::NOT_WANTED, 5));
    }

    /// A recording made with codes or an overclock is no start to hand out: its maker is
    /// told, rather than given a file others cannot open. And a run kept from a start that
    /// v3.8.1 let through has its limit, and no challenge to save.
    #[test]
    fn a_start_with_help_in_it_is_not_made_into_a_challenge() {
        type Set = fn(&mut Nes);
        let ways: [(&str, Set); 2] = [
            ("Game Genie", |n| n.add_genie_code("SXIOPO").expect("valid")),
            ("overclock", |n| n.set_cpu_overclock(2)),
        ];
        for (what, set) in ways {
            let mut core = core();
            let nes = core.nes.as_mut().expect("loaded");
            set(nes);
            core.movie.start_recording_power_on(nes, false);
            for _ in 0..12 {
                frame(&mut core, Buttons::RIGHT);
            }
            let recording = core.movie.recording_snapshot();
            let nes = core.nes.as_mut().expect("loaded");
            let here = Here::of(nes, recording.clone(), true);
            let e = RaceSetup::from_here(rom(), here, None, 60, demo_map()).expect_err("refused");
            assert!(e.contains(what), "{e}");

            let mut start = start_of(&recording.expect("recorded"));
            start.start = StartPoint::SaveState(core.nes.as_ref().unwrap().snapshot());
            start.frames = vec![rustynes_core::FrameInput::default(); 9];
            let mut record = RunRecord::made_up(&start);
            record.challenge = Some(Challenge::from_seed(sha(), 1, None, 60).of_run());
            let run = GhostRun {
                movie: Arc::new(start),
                record: Some(Arc::new(record)),
            };
            let setup = RaceSetup::against(rom(), run, demo_map());
            assert_eq!(setup.limit_frames, Some(60));
            assert!(setup.challenge.is_none(), "{what}");
        }
    }

    /// Stopped at a breakpoint inside a frame the recording is one input ahead of the
    /// console, so the start is sent as the state it is.
    #[test]
    fn a_recording_stopped_inside_a_frame_is_no_way_to_the_start() {
        let mut core = core();
        let nes = core.nes.as_mut().expect("loaded");
        core.movie.start_recording_power_on(nes, false);
        for _ in 0..9 {
            frame(&mut core, Buttons::RIGHT);
        }
        let nes = core.nes.as_mut().expect("loaded");
        assert!(core.movie.recording_leads_to(nes));
        let pc = nes.cpu().pc;
        nes.add_breakpoint(pc);
        nes.set_breakpoints_enabled(true);
        frame(&mut core, Buttons::RIGHT);
        let nes = core.nes.as_mut().expect("loaded");
        assert!(nes.is_mid_frame(), "it stopped");
        assert!(!core.movie.recording_leads_to(nes));
    }

    /// Whatever else keeps it from being a lead-in: a branch, one that is too long, one
    /// with a tape in it, one that was rewound. It is not made into a state instead.
    #[test]
    fn no_recording_with_help_in_it_becomes_a_state() {
        let mut core = core();
        let nes = core.nes.as_mut().expect("loaded");
        nes.set_cpu_overclock(2);
        core.movie.start_recording_power_on(nes, false);
        for _ in 0..12 {
            frame(&mut core, Buttons::RIGHT);
        }
        let good = core.movie.recording_snapshot().expect("recorded");
        let nes = core.nes.as_mut().expect("loaded");
        let mut branch = good.clone();
        branch.start = StartPoint::SaveState(nes.snapshot());
        let mut long = good.clone();
        long.frames.resize(36_001, good.frames[0]);
        let mut taped = good.clone();
        let mut extra = taped.frames[3].extra.expect("recorded");
        extra.tape = Some(rustynes_core::data_recorder::TapeMode::Playing);
        taped.frames[3].extra = Some(extra);
        for (what, recording, leads) in [
            ("branch", branch, true),
            ("long", long, true),
            ("tape", taped, true),
            ("rewound", good, false),
        ] {
            let here = Here::of(nes, Some(recording), leads);
            let e = here
                .challenge(&rom(), None, 60)
                .map(|_| ())
                .expect_err(what);
            assert!(e.contains("overclock"), "{what}: {e}");
        }
    }

    /// The run of a challenge that was ended before its goal is saved without the
    /// challenge: raced again it would be one with an id and no goal, which nobody can
    /// finish and no board takes. One made to be ended by hand keeps it.
    #[test]
    fn an_unfinished_run_is_not_one_of_its_challenge() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("run.rnm");
        let goal = demo_map().goal.clone();
        for (goal, id, whole) in [
            (goal.clone(), Some("r-ABCD2345"), false),
            (goal, None, false),
            (None, None, true),
        ] {
            for left in [false, true] {
                let mut c = Challenge::from_seed(sha(), 42, goal.clone(), 900);
                c.id = id.map(str::to_string);
                if id.is_none() {
                    c = c.on_this_machine(&rom()).expect("loads");
                }
                let setup = RaceSetup::for_challenge(rom(), Arc::new(c.clone()), demo_map());
                let mut core = core();
                start(&mut core, setup.expect("same ROM")).expect("starts");
                for _ in 0..7 {
                    frame(&mut core, Buttons::empty());
                }
                if left {
                    core.nes.as_mut().expect("loaded").reset();
                }
                stop(&mut core);
                let run = core.race.take_result().expect("kept as the last run");
                save_run(&path, &run).expect("saves");
                let run = load_run(&path).expect("reads");
                let setup = RaceSetup::against(rom(), run, demo_map());
                assert_eq!(setup.challenge.is_some(), whole, "{id:?} {left}");
                if whole {
                    assert_eq!(setup.challenge.as_deref(), Some(&c));
                    assert_eq!(setup.goal, None);
                }
            }
        }
        // Nor one whose record was changed by hand to say so.
        let mut online = Challenge::from_seed(sha(), 42, None, 900);
        online.id = Some("r-ABCD2345".into());
        let start = online.start_movie(&rom()).expect("starts");
        assert_eq!(
            Challenge::from_run(&rom(), &start, None, &online.of_run()),
            None
        );
        // Or whose recording starts from a state, which the service has no challenge of.
        let mut core = core();
        frame(&mut core, Buttons::empty());
        let state = challenge_here(&mut core, None, None).1;
        let goal = demo_map().goal.clone();
        let of = online.of_run();
        assert_eq!(Challenge::from_run(&rom(), &state, goal.clone(), &of), None);
        let local = record::RunOf { id: None, ..of };
        assert!(Challenge::from_run(&rom(), &state, goal, &local).is_some());
    }

    /// Two copies of a game with the same hash and other headers are two machines. The
    /// player with the other one is told before anything starts, and a file from before
    /// v3.8.2, which cannot tell, runs as it did.
    #[test]
    fn a_challenge_is_refused_on_another_machine() {
        let mut other = rom().to_vec();
        other[6] ^= 1; // the mirroring
        let other: Arc<[u8]> = other.into();
        let made = Challenge::from_seed(sha(), 5, None, 60);
        let old = Arc::new(Challenge::from_toml(&made.to_toml()).expect("parses"));
        assert_eq!(old.machine, None);
        assert!(RaceSetup::for_challenge(other.clone(), old, demo_map()).is_ok());
        let mut core = core();
        for _ in 0..8 {
            frame(&mut core, Buttons::empty());
        }
        let from_state = challenge_here(&mut core, None, None).0;
        for c in [made.on_this_machine(&rom()).expect("loads"), from_state] {
            let c = Arc::new(Challenge::from_toml(&c.to_file().expect("good")).expect("parses"));
            assert!(c.machine.is_some());
            let e = RaceSetup::for_challenge(other.clone(), c.clone(), demo_map());
            let e = e.expect_err("another machine");
            assert!(e.contains("mirroring"), "{e}");
            let mine = RaceSetup::for_challenge(rom(), c.clone(), demo_map()).expect("the same");
            // A stock console of another version may have other options: the file's count.
            let mut machine = (**c.machine.as_ref().expect("there")).clone();
            machine.options.four_score = !machine.options.four_score;
            let mut c = (*c).clone();
            c.machine = Some(Arc::new(machine));
            let theirs = c.start_movie(&rom()).expect("starts");
            assert_ne!(theirs.options.four_score, mine.start.options.four_score);
        }
    }

    /// Said before the lead-in is replayed, which can take ten minutes of frames.
    #[test]
    fn a_lead_in_with_extra_scanlines_is_refused() {
        let mut lead_in = (*first_run(0).movie).clone();
        lead_in.options.extra_scanlines = 10;
        let mut c = Challenge::from_seed(sha(), 1, None, 900);
        c.start = ChallengeStart::Inputs {
            lead_in: lead_in.serialize(),
            check: 0,
        };
        let e = RaceSetup::for_challenge(rom(), Arc::new(c), demo_map()).expect_err("refused");
        assert!(e.contains("extra scanlines"), "{e}");
    }

    #[test]
    fn a_run_is_checked_by_replaying_it() {
        let sha = sha();
        let challenge = Arc::new(Challenge::from_seed(
            sha,
            42,
            Some("0xH0010=28_0xH0012=120".into()),
            900,
        ));
        for c in [challenge.clone(), {
            // The same game, from a state part-way through.
            let mut core = core();
            for _ in 0..8 {
                frame(&mut core, Buttons::empty());
            }
            let mut c = (*challenge).clone();
            // Encoded without the optional thumbnail, so it is not the bytes a
            // recording of it embeds.
            let mut state = Vec::new();
            let nes = core.nes.as_ref().expect("loaded");
            nes.snapshot_core_into(&mut state);
            c.start = ChallengeStart::State(state);
            Arc::new(c)
        }] {
            let run = run_challenge(c.clone(), 0).movie;
            let n = run.len() as u32;
            // As it would arrive: through bytes.
            let run = Movie::deserialize(&run.serialize()).expect("parses");
            assert_eq!(verify_run(&rom(), &c, &run), Ok(n));

            let reject = |m: &Movie, why: &str| {
                let e = verify_run(&rom(), &c, m).expect_err(why);
                assert!(e.contains(why), "{e}");
            };
            let mut short = run.clone();
            short.frames.pop();
            reject(&short, "does not reach");
            let mut long = run.clone();
            long.frames.push(rustynes_core::FrameInput::default());
            reject(&long, "met earlier");
            let mut cheat = run.clone();
            cheat.options.genie_codes = vec!["SXIOPO".into()];
            reject(&cheat, "does not start");
            let mut idle = run;
            idle.frames = vec![rustynes_core::FrameInput::default(); n as usize];
            reject(&idle, "does not reach");
            let mut other = (*c).clone();
            other.limit_frames = n - 1;
            assert!(verify_run(&rom(), &other, &short).is_err());
            let mut over = (*c).clone();
            over.limit_frames = n - 1;
            assert!(
                verify_run(&rom(), &over, &long)
                    .expect_err("over")
                    .contains("limit")
            );
        }
    }

    #[test]
    fn running_out_of_time_is_not_a_finish() {
        let sha = sha();
        let c = Arc::new(Challenge::from_seed(sha, 42, demo_map().goal.clone(), 6));
        let mut core = core();
        start(
            &mut core,
            RaceSetup::for_challenge(rom(), c, demo_map()).expect("same ROM"),
        )
        .expect("starts");
        let r = run_to_goal(&mut core, 0);
        assert_eq!((r.end, r.movie.len()), (RaceEnd::OutOfTime, 6));
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        assert!(store.keep(&r).is_err());
    }

    /// Record, keep, quit, come back and race the best: the common case.
    #[test]
    fn a_personal_best_is_kept_per_start_and_raced_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let fast = first_run(0);
        let slow = lasting(&fast, 40);
        assert!(fast.movie.len() < slow.movie.len());
        let goal = demo_map().goal.clone();
        let goal = goal.as_deref();
        let begin = (*slow.setup.start).clone();
        assert_eq!(store.runs_of(&begin, goal).len(), 0);
        assert_eq!(store.keep(&slow), Ok(Kept::Best));
        assert_eq!(store.keep(&slow), Ok(Kept::Slower), "the same time again");
        assert_eq!(store.keep(&fast), Ok(Kept::Best));
        assert_eq!(store.keep(&first_run(10)), Ok(Kept::Kept));
        let runs = store.runs_of(&begin, goal);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].frames, Some(fast.movie.len() as u32));
        assert_eq!(runs[0].version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        let best = runs[0].load().expect("reads");
        assert_eq!(best, filed(&fast));
        // Another start and another goal have bests of their own.
        let mut elsewhere = begin.clone();
        elsewhere.options.power_on_ram = PowerOnRam::Seeded(5);
        assert_eq!(store.runs_of(&elsewhere, goal).len(), 0);
        assert_eq!(store.runs_of(&begin, Some("0xH0016=9")).len(), 0);

        // A new session races it.
        let mut core = core();
        let setup = plain_setup(&core).with_ghost(best).expect("same start");
        start(&mut core, setup).expect("starts");
        assert_eq!(run_to_goal(&mut core, 0).movie, fast.movie);
    }

    /// `r` as if another version had made it.
    fn from_another_version(r: &RaceResult) -> RaceResult {
        let mut movie = (*r.movie).clone();
        movie.epoch -= 1;
        RaceResult {
            record: Arc::new((*r.record).clone().of_epoch(movie.epoch, &movie)),
            movie: Arc::new(movie),
            ..r.clone()
        }
    }

    /// A best from an older version stays on record with its time and version, is
    /// still raced, and is not displaced by newer runs, faster or slower.
    #[test]
    fn a_personal_best_outlives_the_version_that_made_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let old = from_another_version(&first_run(10));
        let goal = demo_map().goal.clone();
        let goal = goal.as_deref();
        let begin = (*old.setup.start).clone();
        assert_eq!(store.keep(&old), Ok(Kept::Best));
        assert_eq!(
            store.keep(&lasting(&first_run(0), 40)),
            Ok(Kept::Kept),
            "behind the old best"
        );
        for longer in [0, 1, 2, 12, 13] {
            let frames = first_run(0).movie.len() + longer;
            let kept = store.keep(&lasting(&first_run(0), frames)).expect("writes");
            let want = if longer == 0 { Kept::Best } else { Kept::Kept };
            assert_eq!(kept, want, "{longer}");
        }
        let runs = store.runs_of(&begin, goal);
        let theirs: Vec<_> = runs.iter().filter(|r| r.epoch == old.movie.epoch).collect();
        assert_eq!((runs.len(), theirs.len()), (KEEP_RUNS + 1, 1));
        assert_eq!(theirs[0].version.as_deref(), Some("3.7.5"));
        assert_eq!(theirs[0].frames, Some(old.movie.len() as u32));

        // It races to the end, checked.
        let run = theirs[0].load().expect("another epoch is no bar");
        assert!(!run.is_uncheckable());
        let mut core = core();
        let setup = plain_setup(&core).with_ghost(run).expect("same start");
        start(&mut core, setup).expect("starts");
        for _ in 0..=old.movie.len() {
            assert_eq!(core.race.status().ghost, GhostState::Racing);
            frame(&mut core, Buttons::empty());
        }
        assert_eq!(core.race.status().ghost, GhostState::Done);

        // A recording this version cannot read at all keeps its time too.
        let path = dir
            .path()
            .join("races")
            .join(hex::encode(old.movie.rom_sha256))
            .join(&theirs[0].file);
        std::fs::write(&path, b"unreadable").expect("write");
        let runs = store.runs(&old.movie.rom_sha256);
        let listed = runs
            .iter()
            .find(|r| r.file == theirs[0].file)
            .expect("listed");
        assert_eq!(listed.frames, theirs[0].frames);
        assert!(listed.load().is_err());
    }

    /// A ghost that diverges is drawn up to its last good checkpoint and not one
    /// frame further, the player's run is untouched, and the time stands.
    #[test]
    fn a_ghost_that_no_longer_plays_back_is_stopped_before_a_wrong_frame_is_shown() {
        let setup = mid_room();
        let mut made = setup.ghost.clone().expect("one");
        let movie = Arc::make_mut(&mut made.movie);
        movie.epoch -= 1;
        let record = made.record.take().expect("recorded");
        let record = (*record).clone().of_epoch(movie.epoch, movie);
        made.record = Some(Arc::new(record.clone()));
        let play = |ghost: Option<GhostRun>| {
            let mut core = core();
            let mut setup = setup.clone();
            setup.ghost = ghost;
            start(&mut core, setup).expect("starts");
            let mut sound = Speakers::default();
            let mut drawn = Vec::new();
            let mut states = Vec::new();
            for _ in 0..6 {
                frame_with(&mut core, &inputs(Buttons::DOWN), &mut sound);
                let nes = core.nes.as_ref().expect("loaded");
                drawn.push(core.present_fb != nes.framebuffer());
                states.push(core.race.status().ghost);
            }
            let state = core.nes.as_ref().expect("loaded").snapshot();
            let run = core.movie.recording_snapshot().expect("recording");
            (state, run, sound.0, drawn, states, core.race.status().note)
        };
        let alone = play(None);
        let good = play(Some(made.clone()));
        // Checkpoint 1 is the one after frame 10.
        let spoiled = GhostRun {
            record: Some(Arc::new(record.spoil(1))),
            ..made
        };
        let bad = play(Some(spoiled));
        for other in [&good, &bad] {
            assert!(alone.0 == other.0 && alone.1 == other.1 && alone.2 == other.2);
        }
        assert!(good.3[5..].iter().any(|&d| d), "the good one is drawn on");
        assert!(good.5.is_empty(), "{}", good.5);
        assert_eq!(
            good.3[..5],
            bad.3[..5],
            "the same up to the last good checkpoint"
        );
        assert!(bad.3[4], "which is drawn");
        assert!(bad.3[5..].iter().all(|&d| !d), "and nothing after it");
        assert_eq!(bad.4[4], GhostState::Racing);
        assert_eq!(bad.4[5], GhostState::Diverged(10));
        assert!(
            bad.5.contains("3.7.5") && bad.5.contains("time still stands"),
            "{}",
            bad.5
        );
    }

    /// The app learns of a stopped ghost from the result when the race ends before
    /// it next looks.
    #[test]
    fn a_result_says_how_its_ghost_ended() {
        let made = from_another_version(&first_run(0));
        let spoiled = GhostRun {
            record: Some(Arc::new((*made.record).clone().spoil(1))),
            ..made.as_ghost()
        };
        let mut core = core();
        let setup = plain_setup(&core).with_ghost(spoiled).expect("same start");
        start(&mut core, setup).expect("starts");
        for _ in 0..6 {
            frame(&mut core, Buttons::DOWN);
        }
        stop(&mut core);
        let last = core.race.last().expect("a result");
        assert_eq!(last.ghost, GhostState::Diverged(10));
        let note = core.race.status().note;
        assert!(note.contains("6 frames") && note.contains("The ghost was stopped"));
    }

    /// A real divergence, not a spoiled record: a ROM whose program differs plays
    /// the same input into different RAM.
    #[test]
    fn a_changed_emulation_is_what_the_checkpoints_catch() {
        let made = first_run(0);
        let mut movie = (*made.movie).clone();
        // Another version's run, whose input at frame 8 differs: its work RAM
        // from there on is not what this replay produces.
        movie.epoch -= 1;
        movie.frames[8].p1 = Buttons::empty();
        let run = GhostRun {
            record: Some(Arc::new(
                (*made.record).clone().of_epoch(movie.epoch, &movie),
            )),
            movie: Arc::new(movie),
        };
        let mut core = core();
        start(&mut core, RaceSetup::against(rom(), run, demo_map())).expect("starts");
        for i in 0..6 {
            frame(&mut core, Buttons::empty());
            let want = if i < 5 {
                GhostState::Racing
            } else {
                GhostState::Diverged(10)
            };
            assert_eq!(core.race.status().ghost, want, "frame {i}");
        }
    }

    /// Checked and unchecked ghosts draw the same thing on the same frame: the
    /// head start is invisible.
    #[test]
    fn the_head_start_does_not_shift_the_ghost() {
        let r = first_run(0);
        let play = |run: GhostRun| {
            let mut core = core();
            start(&mut core, RaceSetup::against(rom(), run, demo_map())).expect("starts");
            (0..10)
                .map(|_| {
                    frame(&mut core, Buttons::empty());
                    (core.present_fb.clone(), core.race.status().ghost)
                })
                .collect::<Vec<_>>()
        };
        let unrecorded = GhostRun {
            record: None,
            ..r.as_ghost()
        };
        assert!(play(r.as_ghost()) == play(unrecorded), "the same pictures");
    }

    /// A recording made by the released v3.7.5 (movie format 9, epoch 12), and
    /// the checkpoints that version's core gives it. Format 9 knows two hardware
    /// options fewer, which are off in it, as that version ran.
    #[test]
    fn a_format_9_recording_is_raced_and_nothing_else_reads_it() {
        record::shipped_interval();
        let bytes = fixture("v3.7.5-run.rnm");
        assert_eq!(bytes[8..10], 9u16.to_le_bytes());
        let refused = Movie::deserialize(&bytes).expect_err("playback, TAS and netplay");
        assert!(
            refused.to_string().contains("format version 9"),
            "{refused}"
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("old.rnm");
        std::fs::write(&path, &bytes).expect("write");
        let bare = load_run(&path).expect("a ghost may be this old");
        assert_eq!((bare.movie.epoch, bare.movie.len()), (12, 722));
        assert!(bare.record.is_none() && bare.is_uncheckable());
        assert!(!bare.movie.options.dmc_unexpected_reload);
        assert_eq!(bare.movie.options.mmc5_revision, Mmc5Revision::Mmc5);
        std::fs::write(
            path.with_extension("race.toml"),
            fixture("v3.7.5-run.race.toml"),
        )
        .expect("write");
        let checked = load_run(&path).expect("loads");
        assert!(checked.record.is_some() && !checked.is_uncheckable());

        let mut core = core();
        let mut unsure = RaceSetup::against(rom(), bare, demo_map());
        assert_eq!(
            start(&mut core, unsure.clone()),
            Err(UNCHECKED_NOTICE.to_string())
        );
        unsure.accept_unchecked = true;
        start(&mut core, unsure).expect("starts");
        for _ in 0..4 {
            frame(&mut core, Buttons::empty());
            assert_eq!(core.race.status().ghost, GhostState::Unchecked);
        }
        // The head start is up to the first checkpoint, which that version made.
        start(&mut core, RaceSetup::against(rom(), checked, demo_map())).expect("starts");
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race.status().ghost, GhostState::Racing);
    }

    /// The same recording to its end, with every one of its checkpoints.
    #[test]
    #[cfg_attr(coverage, ignore = "long; the `test` job runs it")]
    fn a_format_9_recording_plays_back_to_its_end() {
        record::shipped_interval();
        let mut core = core();
        let run = load_run(&old_run().1).expect("loads");
        start(&mut core, RaceSetup::against(rom(), run, demo_map())).expect("starts");
        for f in 1..=722 {
            frame(&mut core, Buttons::empty());
            assert_eq!(core.race.status().ghost, GhostState::Racing, "frame {f}");
        }
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race.status().ghost, GhostState::Done);
    }

    /// A kept run is raced to the goal it was run to, which a challenge may have
    /// set, and not to whatever the map says now.
    #[test]
    fn a_kept_run_is_raced_to_its_own_goal() {
        let run = first_run(0);
        let bare = Arc::new(GhostMap::fallback());
        let setup = RaceSetup::against(rom(), run.as_ghost(), bare.clone());
        assert_eq!(setup.goal, demo_map().goal);
        assert!(setup.goal.is_some());
        let unknown = GhostRun {
            record: None,
            ..run.as_ghost()
        };
        let setup = RaceSetup::against(rom(), unknown.clone(), bare);
        assert_eq!(setup.goal, None);
        let setup = RaceSetup::against(rom(), unknown, demo_map());
        assert_eq!(setup.goal, demo_map().goal, "else the map's");
    }

    /// The run of a challenge, kept, read back and raced, is raced in that challenge: to
    /// its limit, and with a result that counts for it. From each kind of start.
    #[test]
    fn a_kept_challenge_run_is_raced_in_its_challenge() {
        let goal = demo_map().goal.clone();
        let mut online = Challenge::from_seed(sha(), 42, goal.clone(), 900);
        online.id = Some("r-ABCD2345".into());
        online.closes_at = Some(9);
        let local = Challenge::from_seed(sha(), 43, goal.clone(), 901);
        let local = local.on_this_machine(&rom()).expect("loads");
        let by_state = {
            let mut core = core();
            core.nes.as_mut().expect("loaded").set_four_score(true);
            for _ in 0..6 {
                frame(&mut core, Buttons::empty());
            }
            challenge_here(&mut core, None, goal).0
        };
        // A map with a limit of its own, and one shorter than any run.
        let mut map = (*demo_map()).clone();
        map.limit_frames = Some(3);
        let map = Arc::new(map);
        for c in [online, local, by_state] {
            let dir = tempfile::tempdir().expect("tempdir");
            let store = RaceStore::new(dir.path().to_path_buf());
            let run = run_challenge(Arc::new(c.clone()), 0);
            store.keep(&run).expect("kept");
            let kept = store.runs(&sha())[0].load().expect("reads");
            assert_eq!(kept, filed(&run));
            let setup = RaceSetup::against(rom(), kept, map.clone());
            assert_eq!(setup.limit_frames, Some(c.limit_frames));
            assert_eq!(setup.challenge.as_deref(), Some(&c));
            let mut core = core();
            start(&mut core, setup).expect("starts");
            let again = run_to_goal(&mut core, 0);
            assert_eq!(again.end, RaceEnd::Finished);
            let counts = verify_run(
                &rom(),
                again.setup.challenge.as_ref().unwrap(),
                &again.movie,
            );
            assert_eq!(counts, Ok(again.movie.len() as u32));
            // One changed by hand to name a challenge the run is not of has none, and
            // keeps its limit.
            let mut other = run.as_ghost();
            let mut movie = (*other.movie).clone();
            movie.options.four_score = !movie.options.four_score;
            other.movie = Arc::new(movie);
            let setup = RaceSetup::against(rom(), other, map.clone());
            assert_eq!(setup.challenge.is_none(), c.id.is_some());
            assert_eq!(setup.limit_frames, Some(c.limit_frames));
        }
        // A run from before v3.8.2 says nothing of a limit, and the map's does not cut
        // the race short.
        let run = first_run(0);
        let setup = RaceSetup::against(rom(), run.as_ghost(), map);
        assert_eq!(setup.limit_frames, Some(run.movie.len() as u32));
    }

    /// The hardware options of movie format 10 are recorded with a run, held
    /// during a race against it, and the player's own given back afterwards.
    #[test]
    fn a_run_keeps_the_chip_revisions_it_was_made_with() {
        type Set = fn(&mut Nes);
        let each: [Set; 2] = [
            |n| n.set_dmc_unexpected_reload(true),
            |n| {
                n.set_mmc5_revision(Mmc5Revision::Mmc5A);
            },
        ];
        let dir = tempfile::tempdir().expect("tempdir");
        let stock = plain_setup(&core()).start;
        for (i, set) in each.into_iter().enumerate() {
            let mut theirs = core();
            set(theirs.nes.as_mut().expect("loaded"));
            let mut setup = plain_setup(&theirs);
            setup.limit_frames = Some(7);
            assert_ne!(setup.start.options, stock.options);
            assert_ne!(
                challenge::start_key(&setup.start),
                challenge::start_key(&stock),
                "another start, so another list of best times"
            );
            start(&mut theirs, setup.clone()).expect("starts");
            let run = run_to_goal(&mut theirs, 0);
            let path = dir.path().join(format!("{i}.rnm"));
            save_run(&path, &run).expect("saves");
            let ghost = load_run(&path).expect("loads");
            assert_eq!(ghost, filed(&run));
            assert_eq!(ghost.movie.options, setup.start.options);

            // A challenge from where this game is, sent to someone with neither.
            let c = challenge_here(&mut theirs, Some((*run.movie).clone()), None).0;
            let c = Challenge::from_toml(&c.to_file().expect("writes")).expect("reads");
            let started = c.start_movie(&rom()).expect("starts");
            assert_eq!(started.options, setup.start.options);

            let mut ours = core();
            let before = options(&ours);
            start(&mut ours, RaceSetup::against(rom(), ghost, demo_map())).expect("starts");
            assert_eq!(options(&ours), setup.start.options);
            for _ in 0..6 {
                frame(&mut ours, Buttons::RIGHT);
                assert_eq!(ours.race.status().ghost, GhostState::Racing);
            }
            stop(&mut ours);
            assert_eq!(options(&ours), before);
        }
    }

    #[test]
    fn an_uncheckable_ghost_is_raced_only_after_the_notice() {
        let old = from_another_version(&first_run(0));
        let run = GhostRun {
            record: None,
            ..old.as_ghost()
        };
        let mut core = core();
        let mut setup = RaceSetup::against(rom(), run, demo_map());
        assert_eq!(
            start(&mut core, setup.clone()),
            Err(UNCHECKED_NOTICE.to_string())
        );
        setup.accept_unchecked = true;
        start(&mut core, setup).expect("starts");
        for _ in 0..old.movie.len() {
            frame(&mut core, Buttons::empty());
            assert_eq!(core.race.status().ghost, GhostState::Unchecked);
        }
        frame(&mut core, Buttons::empty());
        assert_eq!(core.race.status().ghost, GhostState::Done);
    }

    /// The epoch exception is for ghosts: nothing outside this module may use the
    /// entry points that carry it (ADR 0045 stands for playback, TAS and netplay).
    #[test]
    fn only_ghosts_may_ignore_the_emulation_epoch() {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut stack = vec![src];
        let mut seen = 0;
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).expect("readable") {
                let path = e.expect("entry").path();
                if path.is_dir() {
                    if path
                        .file_name()
                        .is_some_and(|n| n != "target" && n != "node_modules")
                    {
                        stack.push(path);
                    }
                } else if path.extension().is_some_and(|x| x == "rs") {
                    seen += 1;
                    let text = std::fs::read_to_string(&path).expect("text");
                    let allowed = path.ends_with("rustynes-core/src/movie.rs")
                        || path.parent().is_some_and(|p| p.ends_with("src/race"));
                    assert!(
                        allowed || !text.contains("_any_epoch"),
                        "{} uses the ghost-only entry point",
                        path.display()
                    );
                }
            }
        }
        assert!(seen > 200, "the sweep found the workspace");
    }

    /// A run and its record are written together or not at all.
    #[test]
    fn a_failed_record_write_leaves_what_was_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("run.rnm");
        let beside = path.with_extension("race.toml");
        // A name with a dot in it and no ending of ours has a record of its own.
        let (dotted, other) = (dir.path().join("v3.7.5"), dir.path().join("v3.7.rnm"));
        save_run(&other, &first_run(10)).expect("saves");
        save_run(&dotted, &first_run(0)).expect("saves");
        for p in [&dotted, &other] {
            assert!(
                load_run(p).expect("loads").record.is_some(),
                "{}",
                p.display()
            );
        }
        let (old, new) = (first_run(10), first_run(0));
        // A folder in the record's place: the second write fails.
        let block = |on: bool| {
            if on {
                let _ = std::fs::remove_file(&beside);
                std::fs::create_dir_all(beside.join("x")).expect("made");
            } else {
                std::fs::remove_dir_all(&beside).expect("removed");
            }
        };
        block(true);
        let write = |r: &RaceResult| {
            let bytes = r.movie.serialize();
            let text = r.record.to_file(&r.movie, &bytes).expect("good");
            store::write_pair(&path, &bytes, &text)
        };
        assert!(write(&new).is_err());
        assert!(!path.exists(), "no half of a pair");
        block(false);
        save_run(&path, &old).expect("saves");
        block(true);
        assert!(write(&new).is_err());
        assert_eq!(load_run(&path).expect("loads").movie, old.movie);
    }

    /// A kept run whose record was lost gets it back when the same run is kept
    /// again; another run of the same time does not touch it.
    #[test]
    fn keeping_a_run_again_repairs_its_record() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let run = first_run(0);
        store.keep(&run).expect("kept");
        let kept = store.runs(&run.movie.rom_sha256);
        let folder = dir
            .path()
            .join("races")
            .join(hex::encode(run.movie.rom_sha256));
        let beside = folder.join(&kept[0].file).with_extension("race.toml");
        std::fs::remove_file(&beside).expect("removed");
        let mut tie = run.clone();
        let mut m = (*run.movie).clone();
        m.frames[3].p2 = Buttons::A;
        pad(&mut tie, m);
        assert_eq!(store.keep(&tie), Ok(Kept::Slower));
        assert!(!beside.exists());
        assert_eq!(store.keep(&run), Ok(Kept::Kept));
        assert_eq!(store.runs(&run.movie.rom_sha256), kept);
        assert_eq!(store.keep(&run), Ok(Kept::Slower), "nothing to repair");
    }

    /// Runs with no goal are listed newest first, and a later version's run is
    /// newer than any of an earlier one.
    #[test]
    fn untimed_runs_of_a_later_version_come_first() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let mut now = first_run(0);
        now.setup = Arc::new(RaceSetup {
            goal: None,
            ..(*now.setup).clone()
        });
        let mut old = now.clone();
        let mut m = (*now.movie).clone();
        m.epoch -= 1;
        pad(&mut old, m);
        let mut older = old.clone();
        let mut m = (*old.movie).clone();
        m.rerecord_count = 1;
        pad(&mut older, m);
        for r in [&older, &old, &now] {
            store.keep(r).expect("kept");
        }
        let epochs: Vec<u32> = store
            .runs(&now.movie.rom_sha256)
            .iter()
            .map(|r| r.epoch)
            .collect();
        assert_eq!(
            epochs,
            [EMULATION_EPOCH, EMULATION_EPOCH - 1, EMULATION_EPOCH - 1]
        );
    }

    #[test]
    fn a_saved_run_carries_its_record_and_replaces_only_its_own_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("for a friend.rnm");
        let r = first_run(0);
        save_run(&path, &r).expect("saves");
        assert_eq!(load_run(&path), Ok(filed(&r)));
        save_run(&path, &r).expect("replaces its own");
        // A record copied beside another recording is not believed.
        let mut other = (*r.movie).clone();
        other.rerecord_count = 9;
        std::fs::write(&path, other.serialize()).expect("write");
        assert_eq!(load_run(&path).expect("loads").record, None);
        let beside = dir.path().join("for a friend.race.toml");
        std::fs::write(&beside, b"my notes").expect("write");
        assert!(
            save_run(&path, &r)
                .expect_err("in the way")
                .contains("in the way")
        );
        assert_eq!(std::fs::read(&beside).expect("kept"), b"my notes");
    }

    /// Make `m` the run of `r`, with a record that fits it.
    fn pad(r: &mut RaceResult, m: Movie) {
        r.record = Arc::new(RunRecord::made_up(&m));
        r.movie = Arc::new(m);
    }

    #[test]
    fn the_store_is_bounded_and_leaves_other_files_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let mut r = first_run(0);
        assert_eq!(store.keep(&r), Ok(Kept::Best));
        let folder = dir
            .path()
            .join("races")
            .join(hex::encode(r.movie.rom_sha256));
        let ours = || {
            let mut v: Vec<String> = std::fs::read_dir(&folder)
                .expect("there")
                .map(|e| e.expect("entry").file_name().into_string().expect("utf-8"))
                .collect();
            v.sort();
            v
        };
        let pb = ours()
            .into_iter()
            .find(|n| n.ends_with(".rnm"))
            .expect("kept");
        // The player's own files, some of them nearly named like ours.
        let theirs = [
            "my run.rnm".to_string(),
            pb.replace(".rnm", " (copy).rnm"),
            pb.replace("pb-", "PB-"),
            pb.replace("-0000", "-"),
            "challenge-mine.toml".to_string(),
        ];
        for t in &theirs {
            std::fs::write(folder.join(t), b"mine").expect("write");
        }
        // Pad the run to fake other times: the store orders by length alone.
        let base = (*r.movie).clone();
        for extra in (1..=8).rev() {
            let mut m = base.clone();
            m.frames.resize(base.len() + extra, base.frames[0]);
            pad(&mut r, m);
            let kept = store.keep(&r).expect("writes");
            assert_eq!(kept, Kept::Kept, "{extra}");
        }
        let mut m = base.clone();
        m.frames.resize(base.len() + 9, base.frames[0]);
        pad(&mut r, m);
        assert_eq!(store.keep(&r), Ok(Kept::Slower));
        let ours_now: Vec<String> = ours().into_iter().filter(|n| !theirs.contains(n)).collect();
        assert_eq!(ours_now.len(), 2 * KEEP_RUNS, "a run and its record each");
        let runs: Vec<&String> = ours_now.iter().filter(|n| n.ends_with(".rnm")).collect();
        assert_eq!(*runs[0], pb, "the best is never the one dropped");
        for t in &theirs {
            assert_eq!(std::fs::read(folder.join(t)).expect("kept"), b"mine", "{t}");
        }

        // Runs with no goal are kept newest first.
        let mut setup = (*r.setup).clone();
        setup.goal = None;
        r.setup = Arc::new(setup);
        for n in 1..=KEEP_RUNS + 2 {
            let mut m = base.clone();
            m.frames.truncate(n);
            pad(&mut r, m);
            assert_eq!(store.keep(&r), Ok(Kept::Best));
        }
        let kept = store.runs_of(&base, None);
        assert_eq!(kept.len(), KEEP_RUNS);
        let newest = kept[0].load().expect("reads");
        assert_eq!(newest.movie.len(), KEEP_RUNS + 2);
        assert!(
            store.runs(&base.rom_sha256)[0].file.starts_with("pb-"),
            "timed first"
        );
    }

    #[test]
    fn a_full_store_refuses_a_new_start_rather_than_drop_an_old_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let mut r = first_run(0);
        for seed in 0..store::KEEP_STARTS as u64 {
            let mut m = (*r.movie).clone();
            m.options.power_on_ram = PowerOnRam::Seeded(seed);
            pad(&mut r, m);
            assert_eq!(store.keep(&r), Ok(Kept::Best), "{seed}");
        }
        let mut m = (*r.movie).clone();
        m.options.power_on_ram = PowerOnRam::Seeded(u64::MAX);
        pad(&mut r, m);
        assert!(store.keep(&r).expect_err("full").contains("64 different"));
    }

    #[test]
    fn downloaded_challenges_stay_playable_and_are_bounded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let sha = sha();
        let mut c = Challenge::from_seed(sha, 3, demo_map().goal.clone(), 900);
        assert!(
            store.keep_challenge(&c).is_err(),
            "a hand-made one is theirs"
        );
        // The player's own copies, which only look like ours.
        let folder = dir.path().join("races").join(hex::encode(sha));
        std::fs::create_dir_all(&folder).expect("made");
        let theirs = [
            "challenge-d-20261218-mybackup.toml",
            "challenge-d-ABCDEFGH-00000000.toml",
            "challenge-r-00001111-00000000.toml",
        ]
        .map(|n| folder.join(n));
        for t in &theirs {
            std::fs::write(t, b"mine").expect("write");
        }
        for day in 1..=KEEP_CHALLENGES + 3 {
            c.id = Some(format!("d-202612{day:02}"));
            store.keep_challenge(&c).expect("writes");
            store.keep_challenge(&c).expect("again");
        }
        // The same day and goal with another limit, from a changed map.
        let limit = c.limit_frames;
        c.limit_frames = 901;
        store.keep_challenge(&c).expect("writes");
        assert_eq!(store.challenges(&sha)[0].limit_frames, 901);
        // A damaged copy is not taken for the one kept, nor for the store's.
        let ours = folder.join(format!(
            "challenge-{}-{}.toml",
            c.id.as_deref().expect("set"),
            &hex::encode(<sha2::Sha256 as sha2::Digest>::digest(
                c.goal.as_deref().expect("set")
            ))[..8]
        ));
        for damage in [&b"not toml"[..], &[0xFF, 0xFE]] {
            std::fs::write(&ours, damage).expect("write");
            store.keep_challenge(&c).expect_err("in the way");
            assert_eq!(std::fs::read(&ours).expect("there"), damage);
        }
        std::fs::remove_file(&ours).expect("removed");
        c.limit_frames = limit;
        store.keep_challenge(&c).expect("writes");
        // v3.8.3: two copies of the game with other headers have a challenge each, and
        // both are counted with the others.
        for (n, print) in ["0a".repeat(16), "0b".repeat(16)].into_iter().enumerate() {
            c.print = Some(print);
            store.keep_challenge(&c).expect("writes");
            store.keep_challenge(&c).expect("again");
            let kept = store.challenges(&sha);
            assert_eq!(kept.len(), KEEP_CHALLENGES, "counted with the others");
            assert_eq!(kept.iter().filter(|k| k.print.is_some()).count(), n + 1);
        }
        c.print = None;
        let kept = store.challenges(&sha);
        assert_eq!(kept.len(), KEEP_CHALLENGES);
        assert_eq!(kept[0].as_ref(), &c, "the newest is first");
        // Those of one day in one order, whatever the folder lists first.
        let prints = |n: usize| kept[n].print.as_deref().map(|p| p[..2].to_owned());
        assert_eq!([prints(1), prints(2)], ["0a", "0b"].map(|p| Some(p.into())));
        assert_eq!(kept[1].id, c.id);
        assert!(theirs.iter().all(|t| t.exists()), "not ours to delete");
        let setup = RaceSetup::for_challenge(rom(), kept[0].clone(), demo_map()).expect("same ROM");
        start(&mut core(), setup).expect("playable with no network");
        assert_eq!(store.challenges(&[0; 32]).len(), 0);
    }

    /// Files of one instant, as a copied folder has them or a file system with a coarse
    /// clock: the oldest day still goes first, and the list has one order. It was the
    /// folder's, which differs between file systems (v3.8.3).
    #[test]
    fn challenges_of_one_instant_are_kept_by_their_day() {
        let sha = sha();
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_hours(500_000);
        let prints = [None, Some("0a".repeat(16)), Some("0b".repeat(16))];
        for backwards in [false, true] {
            let dir = tempfile::tempdir().expect("tempdir");
            let store = RaceStore::new(dir.path().to_path_buf());
            let folder = dir.path().join("races").join(hex::encode(sha));
            let mut c = Challenge::from_seed(sha, 3, demo_map().goal.clone(), 900);
            let mut all: Vec<_> = (1..=KEEP_CHALLENGES / 3)
                .flat_map(|day| prints.clone().map(|p| (format!("d-202612{day:02}"), p)))
                .collect();
            let expected: Vec<_> = {
                let mut e = all.clone();
                e.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                e
            };
            if backwards {
                all.reverse();
            }
            for (id, print) in all {
                (c.id, c.print) = (Some(id), print);
                store.keep_challenge(&c).expect("writes");
            }
            for file in std::fs::read_dir(&folder).expect("there").flatten() {
                let file = std::fs::File::options()
                    .append(true)
                    .open(file.path())
                    .expect("ours");
                file.set_modified(at).expect("set");
            }
            let listed = || -> Vec<_> {
                let kept = store.challenges(&sha);
                kept.iter()
                    .map(|c| (c.id.clone().expect("set"), c.print.clone()))
                    .collect()
            };
            assert_eq!(listed(), expected, "backwards: {backwards}");
            // Three more, each of which costs one of the oldest day.
            for (n, print) in prints.iter().enumerate() {
                (c.id, c.print) = (Some("d-20261231".into()), print.clone());
                store.keep_challenge(&c).expect("writes");
                let now = listed();
                assert_eq!(now.len(), KEEP_CHALLENGES);
                let oldest = now.iter().filter(|(id, _)| id == "d-20261201").count();
                assert_eq!(oldest, 2 - n, "backwards: {backwards}");
            }
        }
    }

    #[test]
    fn an_installed_map_is_found_by_rom() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = RaceStore::new(dir.path().to_path_buf());
        let sha = sha();
        assert_eq!(store.map(&sha), Ok(None));
        let maps = dir.path().join("ghost-maps");
        std::fs::create_dir_all(&maps).expect("mkdir");
        let path = maps.join(format!("{}.toml", hex::encode(sha)));
        std::fs::write(&path, fixture("ghost_demo.toml")).expect("write");
        assert_eq!(store.map(&sha), Ok(Some((*example_map()).clone())));
        std::fs::write(&path, b"format = 1").expect("write");
        assert!(store.map(&sha).is_err());
    }

    /// With no map nothing says which sprites are the player, so none is drawn: not
    /// one pixel, in a room with a hazard moving through it. The race itself is
    /// what it is with a map. The ghost's whole screen is there for the asking.
    #[test]
    fn without_a_map_no_ghost_is_drawn_unless_its_whole_screen_is_asked_for() {
        let run = first_run(0);
        for (map, wanted) in [
            (GhostMap::fallback(), false),
            (GhostMap::whole_screen(), true),
        ] {
            let ghost = GhostRun {
                record: None,
                ..run.as_ghost()
            };
            let mut core = core();
            let mut setup = RaceSetup::against(rom(), ghost, Arc::new(map));
            assert_eq!(setup.goal, None, "no finish line without a map or a record");
            setup.goal.clone_from(&demo_map().goal);
            start(&mut core, setup).expect("starts");
            let mut drawn = 0;
            for _ in 0..13 {
                frame(&mut core, Buttons::empty());
                let nes = core.nes.as_ref().expect("loaded");
                drawn += usize::from(core.present_fb != nes.framebuffer());
            }
            assert_eq!(drawn > 6, wanted, "{drawn}");
            assert_eq!(drawn == 0, !wanted, "{drawn}");
            assert_eq!(core.race.status().ghost, GhostState::Racing);
            let r = run_to_goal(&mut core, 0);
            assert_eq!(r.end, RaceEnd::Finished, "timed as ever");
        }
    }

    /// Runs are grouped by where they start, not by the version that made them, so
    /// the key must not move with the epoch.
    #[test]
    fn a_start_is_named_without_its_epoch() {
        let r = first_run(0);
        let mut start = challenge::start_of(&r.movie);
        // Nor with what v3.8.3 added to the board.
        start.board.as_mut().expect("said").format = None;
        let mut bytes = start.serialize();
        bytes[8..14].fill(0);
        let want = <sha2::Sha256 as sha2::Digest>::digest(&bytes);
        assert_eq!(challenge::start_key(&r.movie), hex::encode(&want[..8]));
    }

    /// Kept times are filed under this name, so it must outlive every change to
    /// the movie format. If this fails because an option was added to
    /// `HardwareOptions`, do not write a new value here: make `start_key` leave
    /// the new option out while it is at its default, or every time kept so far
    /// drops out of its list.
    #[test]
    fn a_starts_name_never_changes() {
        let old = Movie::deserialize_any_epoch(&fixture("v3.7.5-run.rnm")).expect("reads");
        assert_eq!(challenge::start_key(&old), "a5d0089aaa2a3994");
        let mut now = first_run(0);
        let m = Arc::make_mut(&mut now.movie);
        m.options = old.options.clone();
        assert_eq!(challenge::start_key(m), "a5d0089aaa2a3994");
        // The run of v3.7.5 does not say which format its header had, this one does, and
        // the two start the same; two that say different things do not.
        assert!(old.board.is_some_and(|b| b.format.is_none()));
        assert!(m.board.is_some_and(|b| b.format.is_some()));
        assert!(starts_at(&old, &challenge::start_of(m)));
        assert!(starts_at(m, &challenge::start_of(&old)));
        let mut other = challenge::start_of(m);
        let format = other.board.as_mut().and_then(|b| b.format.as_mut());
        format.expect("said").epsm = true;
        assert!(!starts_at(m, &other));
    }

    /// A setup put together by hand is checked like any other.
    #[test]
    fn a_ghost_from_another_start_cannot_be_raced() {
        let run = first_run(0).as_ghost();
        let mut core = core();
        let mut setup = plain_setup(&core);
        let mut elsewhere = (*setup.start).clone();
        elsewhere.options.power_on_ram = PowerOnRam::Seeded(5);
        setup.start = Arc::new(elsewhere);
        let e = setup.clone().with_ghost(run.clone()).expect_err("refused");
        assert!(e.contains("starts somewhere else"));
        setup.ghost = Some(run);
        let e = start(&mut core, setup).expect_err("refused");
        assert!(e.contains("starts somewhere else"));
    }

    /// Leftovers below the stack pointer do not decide a run; the rest of RAM does.
    #[test]
    fn a_checkpoint_ignores_only_the_dead_part_of_the_stack() {
        let mut nes = Nes::from_rom(&rom()).expect("loads");
        for _ in 0..20 {
            nes.run_frame();
        }
        let s = usize::from(nes.cpu().s);
        assert!((0x80..0xFF).contains(&s), "some stack is live: {s:#x}");
        let before = record::state_hash(&nes);
        let after_flipping = |nes: &mut Nes, at: usize| {
            nes.wram_mut()[at] ^= 1;
            let h = record::state_hash(nes);
            nes.wram_mut()[at] ^= 1;
            h
        };
        for dead in [0x100, 0x100 + s] {
            assert_eq!(after_flipping(&mut nes, dead), before, "{dead:#x}");
        }
        for live in [0x00, 0xFF, 0x101 + s, 0x1FF, 0x200, 0x7FF] {
            assert_ne!(after_flipping(&mut nes, live), before, "{live:#x}");
        }
    }
}
