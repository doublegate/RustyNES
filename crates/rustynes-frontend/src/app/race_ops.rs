// SPDX-License-Identifier: GPL-3.0-or-later
//! `App`'s side of ghost racing (`T-GHOST-RACE`): act on the Ghost Race
//! window and menu, keep personal bests, and run the slow parts on a thread.
//!
//! A child module of `app`, so it reaches `App`'s fields without widening them,
//! and kept out of `app.rs` itself. The race is `crate::race`.

use std::collections::HashSet;
use std::sync::Arc;
#[cfg(feature = "race-online")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use winit::event_loop::{ActiveEventLoop, ControlFlow};

use super::{App, AppEvent, HardcoreFeature, is_fds_image, is_nsf_image};
use crate::debugger::find_view::{FindRequest, MarkRequest};
#[cfg(feature = "race-online")]
use crate::debugger::race_panel::{BoardRow, OnlineRequest, OnlineView};
use crate::debugger::race_panel::{HiddenBy, KeptRow, RaceOsd, RaceRequest, RaceView, fmt_time};
use crate::emu::EmuCore;
#[cfg(any(test, feature = "race-online"))]
use crate::race::challenge::NOT_WANTED;
use crate::race::challenge::{Challenge, ChallengeStart, DEFAULT_LIMIT_FRAMES, Here, parse_hex64};
use crate::race::map::{GhostMap, typed_goal};
use crate::race::store::{self, Kept, KeptRun, RaceStore};
use crate::race::{GhostRun, GhostState, Look, Prepared, RaceEnd, RaceResult, RaceSetup};
use crate::ui_shell::StatusMessage;

/// What a worker thread hands back.
enum Done {
    /// A challenge is ready to run.
    Setup {
        setup: Box<RaceSetup>,
        /// Keep it for offline.
        keep: bool,
    },
    /// The board of the current challenge.
    #[cfg(feature = "race-online")]
    Board(crate::race::online::Results),
    /// A result was checked.
    #[cfg(feature = "race-online")]
    Checked {
        challenge: Arc<Challenge>,
        row: usize,
        race: bool,
        run: Result<GhostRun, String>,
    },
    /// Nothing but this to say.
    #[cfg(feature = "race-online")]
    Said(String),
}

/// The app's racing state that is not the race.
#[derive(Default)]
pub(super) struct RaceUi {
    /// Raised each time the player turns the service off. A job for it goes on only
    /// while this is what it was when the job began, so turning the service on
    /// again does not bring an ended job back.
    #[cfg(feature = "race-online")]
    online: Arc<AtomicU64>,
    /// The game the rest describes.
    pub(super) rom: Option<[u8; 32]>,
    /// The console it was installed on ([`crate::emu::EmuCore::installs`]).
    install: u32,
    pub(super) map: Option<Arc<GhostMap>>,
    /// The text of `map`, if it was loaded for the session and is not the game's
    /// installed one.
    pub(super) loaded: Option<String>,
    pub(super) kept: Vec<KeptRun>,
    challenges: Vec<Arc<Challenge>>,
    /// Kept runs whose ghost diverged on this version, this session.
    retired: HashSet<String>,
    /// A race waiting for the player to accept an uncheckable ghost.
    waiting: Option<RaceSetup>,
    worker: Worker<Done>,
    pub(super) message: String,
    /// "Find my character" (`super::find_ops`).
    pub(super) find: super::find_ops::FindUi,
    /// The group ([`store::group_of`]) of the last race's start and goal, with the
    /// race it was worked out for. Reading a start can mean hashing a save state.
    group: Option<(Arc<RaceSetup>, String)>,
    /// When the window is next brought up to date while a race runs
    /// ([`VIEW_EVERY`]).
    pub(super) view_due: Option<Instant>,
    /// What is shown over the picture while a race runs.
    pub(super) osd: Option<RaceOsd>,
    /// Finished runs another copy of the program kept from being kept.
    unkept: Unkept,
    /// What this has cost the window's thread (the performance log).
    cost: crate::perf::Cost,
    #[cfg(feature = "race-online")]
    board: Option<crate::race::online::Results>,
}

/// How long a finished run waits for another copy of the program to be done.
const KEEP_PATIENCE: Duration = Duration::from_secs(2);

/// How often it asks meanwhile.
const KEEP_AGAIN: Duration = Duration::from_millis(50);

/// Finished runs that wait to be kept, each with the time it began to.
#[derive(Default)]
struct Unkept {
    runs: Vec<(RaceResult, Instant)>,
    /// When to ask again.
    again: Option<Instant>,
}

impl Unkept {
    fn push(&mut self, run: RaceResult, since: Instant, now: Instant) {
        self.runs.push((run, since));
        self.again = Some(now + KEEP_AGAIN);
    }

    /// The runs, if it is time to try them again.
    fn take_due(&mut self, now: Instant) -> Vec<(RaceResult, Instant)> {
        if self.again.is_some_and(|again| now < again) {
            return Vec::new();
        }
        self.again = None;
        std::mem::take(&mut self.runs)
    }

    /// It is time to try them again.
    fn is_due(&self, now: Instant) -> bool {
        self.again.is_some_and(|again| again <= now)
    }

    /// What the event loop, which would do `flow`, does so that they are tried in time.
    fn wake(&self, flow: ControlFlow) -> ControlFlow {
        match (self.again, flow) {
            (Some(again), ControlFlow::Wait) => ControlFlow::WaitUntil(again),
            (Some(again), ControlFlow::WaitUntil(t)) => ControlFlow::WaitUntil(t.min(again)),
            (None, _) | (Some(_), ControlFlow::Poll) => flow,
        }
    }
}

/// How often the window follows a running race.
const VIEW_EVERY: Duration = Duration::from_millis(100);

impl RaceUi {
    /// Keep the map loaded for the session as the game's own. Returns what to say.
    fn install_map(&mut self, store: Option<&RaceStore>) -> String {
        let (Some(store), Some(rom), Some(text)) = (store, self.rom, &self.loaded) else {
            return crate::t!(RaceMapNoFolder).to_string();
        };
        match store.install_map(text, &rom) {
            Ok(unsure) => {
                self.loaded = None;
                unsure.map_or_else(
                    || crate::t!(RaceMapInstalled).to_string(),
                    |why| crate::tf!(RaceMapInstalledUnsure, why),
                )
            }
            Err(e) => crate::tf!(RaceMapNotInstalled, e),
        }
    }

    /// The game was loaded again: the map is what is on the disk now, whatever it was,
    /// except for one the player has loaded for the session.
    pub(super) fn reread_map(&mut self, store: &RaceStore, rom: &[u8; 32]) {
        if self.loaded.is_none() {
            self.map = None;
        }
        self.read_map(store, rom);
    }

    /// Stop using the map in use: one loaded for the session is forgotten, and the
    /// game's installed one counts again; without such a one the installed one is set
    /// aside. An answer of the player's goes by "That's not me". Returns what to say.
    fn remove_map(&mut self, store: Option<&RaceStore>) -> String {
        let Some(rom) = self.rom else {
            return String::new();
        };
        if self.loaded.take().is_some() {
            self.map = None;
            if let Some(store) = store {
                self.message.clear();
                self.read_map(store, &rom);
                if !self.message.is_empty() {
                    // What is installed was refused, with the reason.
                    return self.message.clone();
                }
            }
            if self.map.is_some() {
                return crate::t!(RaceMapBack).to_string();
            }
            return crate::t!(RaceMapForgotten).to_string();
        }
        let chosen = self.map.clone();
        match store
            .zip(chosen)
            .map(|(store, map)| store.set_map_aside(&rom, &map))
        {
            Some(Ok(Some(at))) => {
                self.map = None;
                crate::tf!(RaceMapSetAside, at.display())
            }
            Some(Err(e)) => crate::tf!(RaceMapNotRemoved, e),
            Some(Ok(None)) | None => {
                // Gone already, by another hand.
                self.map = self.found_map().cloned();
                crate::t!(RaceMapForgotten).to_string()
            }
        }
    }

    /// Keep [`Self::group`] that of `setup`, working it out only for a race it
    /// does not know. A setup in an `Arc` never changes, so the same one has the
    /// same group.
    fn follow_group(&mut self, setup: Option<&Arc<RaceSetup>>) {
        let known = self.group.as_ref().map(|(s, _)| s);
        if known.map(Arc::as_ptr) != setup.map(Arc::as_ptr) {
            self.group = setup.map(|s| {
                let group = store::group_of(&s.start, s.goal.as_deref());
                (Arc::clone(s), group)
            });
        }
    }
}

/// The one background thread racing uses at a time.
struct Worker<T> {
    /// Where its outcome arrives, while anyone still wants it.
    job: Option<Receiver<Result<T, String>>>,
    /// The thread holds the other end until its work is over, wanted or not.
    running: std::sync::Weak<()>,
    /// The player has given the work up; the thread looks at every frame it replays.
    cancelled: Arc<AtomicBool>,
}

impl<T> Default for Worker<T> {
    fn default() -> Self {
        Self {
            job: None,
            running: std::sync::Weak::new(),
            cancelled: Arc::default(),
        }
    }
}

impl<T: Send + 'static> Worker<T> {
    /// Run `work`, then `wake`, on a thread. `work` is given something to ask whether
    /// it is still wanted.
    ///
    /// # Errors
    ///
    /// Why not: the last piece of work is still going, even if its outcome is no
    /// longer wanted, or there is no thread to be had.
    fn start(
        &mut self,
        work: impl FnOnce(&dyn Fn() -> bool) -> Result<T, String> + Send + 'static,
        wake: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        if self.is_busy() {
            return Err(STILL_WORKING.to_string());
        }
        let (tx, rx) = channel();
        let running = Arc::new(());
        self.running = Arc::downgrade(&running);
        // One of its own, so that a job forgotten before stays cancelled.
        self.cancelled = Arc::default();
        let cancelled = Arc::clone(&self.cancelled);
        std::thread::Builder::new()
            .name("rustynes-race".to_string())
            .spawn(move || {
                let done = work(&|| !cancelled.load(Ordering::Relaxed));
                drop(running);
                let _ = tx.send(done);
                wake();
            })
            .map_err(|e| format!("Cannot start a worker thread: {e}"))?;
        self.job = Some(rx);
        Ok(())
    }

    /// Work is going on, or its outcome waits to be collected.
    fn is_busy(&self) -> bool {
        self.job.is_some() || self.running.strong_count() > 0
    }

    /// The outcome, once there is one.
    fn collect(&mut self) -> Option<Result<T, String>> {
        let done = match self.job.as_ref()?.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return None,
            // The thread panicked: say so rather than wait for ever.
            Err(TryRecvError::Disconnected) => Err("the operation failed".to_string()),
        };
        self.job = None;
        Some(done)
    }

    /// Ask the work to stop. Its outcome is still to be collected: what it did before
    /// it stopped, such as sending a run, it did.
    ///
    /// Returns whether there was any. A job that has been collected a moment before
    /// leaves nothing that would say that it has stopped.
    fn cancel(&self) -> bool {
        self.cancelled.store(true, Ordering::Relaxed);
        self.job.is_some()
    }

    fn is_cancelled(&self) -> bool {
        self.job.is_some() && self.cancelled.load(Ordering::Relaxed)
    }

    /// The outcome is of no use any more. The work stops as soon as it asks, and keeps
    /// the next from starting until then.
    fn forget(&mut self) {
        self.cancel();
        self.job = None;
    }
}

const STILL_WORKING: &str = "Still working; try again in a moment";
const NO_HARDCORE: &str = "RetroAchievements hardcore mode allows no ghosts or challenges";

/// What the program is at that a race would have to wait for.
#[derive(Clone, Copy, Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // independent facts, each from its own owner
struct Busy {
    netplay: bool,
    /// `RetroAchievements` hardcore allows no recorded input and no save states.
    hardcore: bool,
    tastudio: bool,
    /// An ordinary recording is running, not a race's.
    recording: bool,
    /// What the console itself says ([`crate::emu::EmuCore::race_start_refusal`]).
    console: Option<&'static str>,
    /// The worker thread has something in hand, which ends in a race of its own
    /// or in a board of the challenge being raced now.
    working: bool,
}

impl Busy {
    /// Why `req` is refused now, or `None`. Asked before anything is done about
    /// it: a file dialog, a replay, a request to the service.
    const fn refuses(self, req: &RaceRequest) -> Option<&'static str> {
        // It plays a recording and reads the game's memory, for a ghost that hardcore
        // does not allow. The answers only keep or drop a file.
        if self.hardcore
            && matches!(
                req,
                RaceRequest::Find(FindRequest::Start | FindRequest::Mark(MarkRequest::Start))
            )
        {
            return Some(NO_HARDCORE);
        }
        if !req.leads_to_a_race() {
            return None;
        }
        if self.working {
            return Some(STILL_WORKING);
        }
        // "Start from here" is for a game that is being recorded: the recording
        // becomes the way to the start.
        self.refuses_a_race(matches!(req, RaceRequest::FromHere { .. }))
    }

    /// Why no race may start now, or `None`. `over_recording` says that one may
    /// take the place of an ordinary recording.
    const fn refuses_a_race(self, over_recording: bool) -> Option<&'static str> {
        if self.netplay {
            Some("Leave netplay before racing")
        } else if self.hardcore {
            Some(NO_HARDCORE)
        } else if self.tastudio {
            Some("Close TAStudio before racing")
        } else if self.recording && over_recording {
            None
        } else {
            self.console
        }
    }
}

impl App {
    /// What the window's thread has spent on the race since this was last asked, and how
    /// often the window has been drawn in one of its own.
    pub(super) fn take_race_ui_cost(&mut self) -> (crate::perf::Cost, u64) {
        let cost = std::mem::take(&mut self.race_ui.cost);
        (cost, self.detached.race_presents())
    }

    /// Once a redraw: [`Self::race_turn`], timed while the performance log is written.
    pub(super) fn race_tick(&mut self) {
        let began = self.perf_logger.is_active().then(Instant::now);
        self.race_turn();
        match began {
            Some(began) => self.race_ui.cost.add(began.elapsed()),
            // What the last log left over is no part of the next one.
            None => self.race_ui.cost = crate::perf::Cost::default(),
        }
    }

    /// Collect a finished run and a finished job, act on the window, and refresh what it
    /// shows.
    fn race_turn(&mut self) {
        // One look at the console for all of it, because this happens at every
        // redraw and the emulation thread wants the lock too.
        let (result, clock, region, rom, install) = {
            let emu = self.emu.lock();
            let rom = emu.nes.as_ref().map(|n| *n.rom_sha256());
            let region = emu.nes.as_ref().map(rustynes_core::Nes::region);
            (
                emu.race.has_result(),
                emu.race.clock(),
                region,
                rom,
                emu.installs(),
            )
        };
        let active = clock.is_some();
        let clock = clock.filter(|_| self.config.race.clock);
        self.race_ui.osd = clock.zip(region).map(|(clock, region)| {
            RaceOsd::new(clock, Self::region_hz(region), self.ghost_hidden_by())
        });
        // The result first: it may be of the game that has just gone.
        if result {
            self.race_collect_result();
            self.race_ui.view_due = None;
        }
        // An answer to a question about the last game is nothing to the next one.
        self.race_settle_answer();
        self.race_follow_rom(rom, install);
        // Before the outcome is collected, which may be there by now and would start a race.
        let cancel = (self.debugger.as_mut()).is_some_and(|d| d.race_ui.take_cancel());
        if cancel {
            self.handle_race_request(RaceRequest::CancelWork);
        }
        self.race_keep_waiting(false);
        self.race_collect_job();
        self.find_collect();
        let request = self
            .debugger
            .as_mut()
            .and_then(|d| d.race_ui.take_request());
        // The clock of a running race changes at every frame, and a window of its
        // own is drawn again for every change: ten times a second is enough.
        let now = Instant::now();
        if active && request.is_none() && self.race_ui.view_due.is_some_and(|due| now < due) {
            return;
        }
        self.race_ui.view_due = active.then(|| now + VIEW_EVERY);
        if let Some(r) = request {
            self.handle_race_request(r);
        }
        let open = self
            .debugger
            .as_ref()
            .is_some_and(crate::debugger::DebuggerOverlay::race_open);
        if open {
            let view = self.race_view();
            if let Some(d) = self.debugger.as_mut()
                && d.race_ui.set(view)
            {
                // In a window of its own nothing else redraws it while the game
                // is paused.
                self.detached.request_redraw_panel("ghost_race");
            }
        }
    }

    pub(super) fn race_store(&self) -> Option<RaceStore> {
        self.data_dir.clone().map(RaceStore::new)
    }

    /// Forget the last game's map, runs and challenges when the game changes.
    fn race_follow_rom(&mut self, rom: Option<[u8; 32]>, install: u32) {
        let rom = rom.filter(|_| !is_fds_image(&self.rom_bytes) && !is_nsf_image(&self.rom_bytes));
        if rom == self.race_ui.rom {
            if install != self.race_ui.install {
                // The same game on a new console: what was about to start was
                // asked for on the old one.
                self.race_ui.install = install;
                self.race_ui.worker.forget();
                self.race_ui.waiting = None;
                self.race_ui.message.clear();
                // And another window may have answered for this game meanwhile.
                if let (Some(rom), Some(store)) = (rom, self.race_store()) {
                    self.race_ui.reread_map(&store, &rom);
                }
            }
            return;
        }
        let mut worker = std::mem::take(&mut self.race_ui.worker);
        worker.forget();
        self.race_ui = RaceUi {
            #[cfg(feature = "race-online")]
            online: Arc::clone(&self.race_ui.online),
            rom,
            install,
            worker,
            // Of the last game, and still to be kept.
            unkept: std::mem::take(&mut self.race_ui.unkept),
            ..RaceUi::default()
        };
        let (Some(rom), Some(store)) = (rom, self.race_store()) else {
            return;
        };
        self.race_ui.read_map(&store, &rom);
        self.race_reload();
    }

    /// Read the kept runs and challenges again.
    fn race_reload(&mut self) {
        if let (Some(rom), Some(store)) = (self.race_ui.rom, self.race_store()) {
            self.race_ui.kept = store.runs(&rom);
            self.race_ui.challenges = store.challenges(&rom);
        }
    }

    fn race_map(&self) -> Arc<GhostMap> {
        self.race_ui.map.clone().unwrap_or_else(|| {
            Arc::new(if self.config.race.whole_screen {
                GhostMap::whole_screen()
            } else {
                GhostMap::fallback()
            })
        })
    }

    pub(super) fn race_say(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.ui.set_status(StatusMessage::info(text.clone()));
        self.race_ui.message = text;
    }

    /// Keep a finished run, and remember a ghost that diverged.
    pub(super) fn race_collect_result(&mut self) {
        let (results, diverged) = {
            let mut emu = self.emu.lock();
            let results: Vec<_> = std::iter::from_fn(|| emu.race.take_result()).collect();
            let mut diverged: Vec<_> = results
                .iter()
                .filter_map(RaceResult::diverged_run)
                .collect();
            diverged.extend(emu.race.diverged_run());
            (results, diverged)
        };
        self.race_ui.retired.extend(diverged);
        for r in results {
            self.race_keep(r, Instant::now());
        }
    }

    /// Try again to keep the runs another copy was in the way of. `now_or_never` as the
    /// program ends: then a moment is waited for, for nothing else is.
    pub(super) fn race_keep_waiting(&mut self, now_or_never: bool) {
        let until = Instant::now() + KEEP_PATIENCE;
        loop {
            for (r, since) in self.race_ui.unkept.take_due(Instant::now()) {
                self.race_keep(r, since);
            }
            if !now_or_never || self.race_ui.unkept.runs.is_empty() || Instant::now() > until {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if now_or_never {
            // Whatever is between two tries now has its last one, and says what came of it.
            for (r, _) in std::mem::take(&mut self.race_ui.unkept).runs {
                self.race_keep_for(r, KEEP_PATIENCE);
            }
        }
    }

    /// Before the event loop waits: try a run that waits again when it is time. Here and not
    /// in the redraw, for a window that is covered or minimised may get none.
    pub(super) fn race_wake(&mut self, event_loop: &ActiveEventLoop) {
        let flow = self.race_try_waiting(event_loop.control_flow());
        event_loop.set_control_flow(flow);
    }

    /// [`Self::race_wake`] with what the event loop would do, and returns what it does.
    fn race_try_waiting(&mut self, flow: ControlFlow) -> ControlFlow {
        if self.race_ui.unkept.is_due(Instant::now()) {
            self.race_keep_waiting(false);
            // What came of it is to be seen.
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.window.request_redraw();
            }
        }
        self.race_ui.unkept.wake(flow)
    }

    /// Keep a run that reached its goal, if it is fast enough. One that another copy is
    /// in the way of waits its turn, from `since` on for [`KEEP_PATIENCE`].
    fn race_keep(&mut self, r: RaceResult, since: Instant) {
        if let Some(r) = self.race_keep_for(r, since.elapsed()) {
            self.race_ui.unkept.push(r, since, Instant::now());
        }
    }

    /// [`Self::race_keep`] for one that has waited for `waited`. Returns it if it is to be
    /// tried again.
    fn race_keep_for(&mut self, r: RaceResult, waited: Duration) -> Option<RaceResult> {
        if r.end != RaceEnd::Finished {
            return None;
        }
        let kept = self.race_store().map(|s| s.keep(&r));
        if still_waits(kept.as_ref(), waited) {
            return Some(r);
        }
        let time = fmt_time(r.record.frames, Self::race_hz(&r));
        self.race_say(match kept {
            Some(Ok(Kept::Best)) => format!("New personal best: {time}"),
            Some(Err(e)) => format!("Finished in {time}; {e}"),
            _ => format!("Finished in {time}"),
        });
        self.race_reload();
        None
    }

    fn race_hz(r: &RaceResult) -> f64 {
        Self::region_hz(r.movie.region)
    }

    fn region_hz(region: rustynes_core::Region) -> f64 {
        let frame = match region {
            rustynes_core::Region::Ntsc => rustynes_core::FRAME_DURATION_NTSC,
            _ => rustynes_core::FRAME_DURATION_PAL,
        };
        1.0 / frame.as_secs_f64()
    }

    /// A key for the race. It asks what the window's buttons ask (hardcore and netplay
    /// refuse a race in [`Busy`]), and besides that it takes no game away: a key is easily
    /// hit.
    pub(super) fn race_key(&mut self, key: crate::input::SysAction) {
        let (racing, has_ghost, may_restart) = {
            let emu = self.emu.lock();
            let nes = emu.nes.as_ref();
            (
                emu.race.is_active(),
                emu.race.status().ghost_frames.is_some(),
                nes.is_some_and(|nes| emu.race.restart_loses_nothing(nes)),
            )
        };
        match race_key(key, racing && has_ghost, may_restart) {
            Ok(req) => self.handle_race_request(req),
            Err(why) => self.ui.set_status(StatusMessage::info(why)),
        }
    }

    /// Draw the ghost as the settings say, from the next frame on.
    fn race_look(&self) -> Look {
        Look::new(self.config.race.ghost_strength, self.config.race.ghost_tint)
    }

    /// What in the picture settings keeps a ghost from being seen: these draw from the
    /// console's own picture data and not from the finished picture it is drawn into.
    fn ghost_hidden_by(&self) -> Option<HiddenBy> {
        #[cfg(feature = "hd-pack")]
        if self.hd_compositor.is_some() {
            return Some(HiddenBy::HdPack);
        }
        self.gfx
            .as_ref()
            .is_some_and(|g| g.ntsc_bisqwit_active() || g.shader_stack_needs_index())
            .then_some(HiddenBy::Filter)
    }

    /// What else the program is at.
    fn race_busy(&self) -> Busy {
        let emu = self.emu.lock();
        Busy {
            netplay: self.netplay.is_active(),
            hardcore: crate::session_policy::hardcore::refuses(
                HardcoreFeature::MoviePlayback,
                self.ra_hardcore_blocks(),
            ),
            // The overlay knows of an editor before the next redraw publishes it.
            tastudio: self
                .debugger
                .as_ref()
                .is_some_and(crate::debugger::DebuggerOverlay::tas_active),
            recording: emu.movie.is_recording() && !emu.race.is_active(),
            console: emu.race_start_refusal(),
            working: self.race_ui.worker.is_busy(),
        }
    }

    /// End the recording a challenge was just made from, and offer it for saving
    /// as stopping it does. The challenge has its copy of the input.
    fn end_recording_for_race(&mut self) {
        let movie = {
            let mut emu = self.emu.lock();
            if emu.race.is_active() {
                return; // the race's own recording, which the next race replaces
            }
            emu.finish_recording()
        };
        if let Some(movie) = movie.filter(|m| !m.is_empty()) {
            let outcome = self.movie_save_dialog(&movie);
            self.ui.set_status(outcome);
        }
    }

    /// Start `setup`. A race under way goes on if this one is refused.
    fn start_race(&mut self, setup: RaceSetup) {
        self.start_race_over(setup, false);
    }

    /// [`Self::start_race`], with `over_recording` in place of an ordinary recording under
    /// way, which is ended and offered for saving once nothing refuses the race any more.
    fn start_race_over(&mut self, mut setup: RaceSetup, over_recording: bool) {
        // Drawn by the map installed now, which may have been loaded since the
        // setup was made. The goal and the limit stay the setup's own.
        setup.map = self.race_map();
        self.race_ui.waiting = None;
        // Asked again: a download or a dialog may have come in between.
        if let Some(why) = self.race_busy().refuses_a_race(over_recording) {
            self.race_say(why);
            return;
        }
        // Before the question below, which would be for nothing.
        let ghost_rom = setup.ghost.as_ref().map(|g| g.movie.rom_sha256);
        if ghost_rom.is_some_and(|rom| Some(rom) != self.race_ui.rom) {
            self.race_say("Race refused: that run is for a different ROM");
            return;
        }
        if setup.ghost.as_ref().is_some_and(GhostRun::is_uncheckable) && !setup.accept_unchecked {
            self.race_ui.waiting = Some(setup);
            self.race_ui.message.clear();
            if let Some(d) = self.debugger.as_mut() {
                d.open_panel(crate::debugger::ToolPanel::GhostRace);
            }
            return;
        }
        // A run that has just ended is kept before another takes its place.
        self.race_collect_result();
        let challenge = setup.challenge.is_some();
        let seen = setup.ghost.is_some() && setup.map.draws();
        // What takes long comes before the lock: the consoles, and the game's save, which
        // `begin_race` then finds written.
        let ready = Prepared::new(Arc::new(setup)).and_then(|race| {
            self.write_battery(true);
            if over_recording {
                self.emu.lock().race_may_end_recording(&race)?;
                self.end_recording_for_race();
                // The game went on while the player was asked where to save it.
                self.write_battery(true);
                // And so did the rest of the program.
                if let Some(why) = self.race_busy().refuses_a_race(false) {
                    return Err(why.to_string());
                }
            }
            Ok(race)
        });
        let refused = match ready {
            Err(why) => Some(why),
            Ok(race) => {
                let look = self.race_look();
                let mut guard = self.emu.lock();
                guard.race.look = look;
                let refused = guard.begin_race(race).err();
                guard.next_frame_time = Some(Instant::now());
                drop(guard);
                refused
            }
        };
        if refused.is_none() {
            // As after every other jump of the console: the achievement runtime
            // compares each frame with the one before.
            #[cfg(feature = "retroachievements")]
            self.reset_ra();
        }
        let hidden = self.ghost_hidden_by().filter(|_| seen);
        match (refused, hidden) {
            (Some(why), _) => self.race_say(format!("Race refused: {why}")),
            (None, Some(by)) => self.race_say(by.label()),
            (None, None) if challenge => self.race_say("Challenge started"),
            (None, None) => self.race_say("Race started"),
        }
    }

    /// A run from power-on under the player's own options.
    fn race_from_power_on(&self) -> Option<RaceSetup> {
        let map = self.race_map();
        let rom: Arc<[u8]> = self.rom_bytes.as_slice().into();
        let mut emu = self.emu.lock();
        emu.sync_idle_player_options();
        let setup = RaceSetup::from_console(rom, emu.nes.as_ref()?, map);
        // A race under way holds the console to its own options, and goes on
        // until the new one starts.
        Some(match emu.race.player_options() {
            Some(player) => setup.with_options(player),
            None => setup,
        })
    }

    /// Do `change`, which takes the ghost out of the picture, and show the result
    /// at once: while the game is paused no frame would.
    pub(super) fn race_change_picture<R>(&self, change: fn(&mut EmuCore) -> R) -> R {
        let done = {
            let mut emu = self.emu.lock();
            let done = change(&mut emu);
            #[cfg(feature = "emu-thread")]
            self.present_buffer.publish(&emu.present_fb);
            done
        };
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.window.request_redraw();
        }
        done
    }

    /// Run `work` on a thread, unless one is already at it.
    fn race_job(
        &mut self,
        work: impl FnOnce(&dyn Fn() -> bool) -> Result<Done, String> + Send + 'static,
    ) {
        // The racing window may be the only one being drawn, and then nothing
        // else would come to collect the outcome.
        let proxy = self.event_proxy.clone();
        let wake = move || {
            if let Some(p) = proxy {
                let _ = p.send_event(AppEvent::RaceJobDone);
            }
        };
        match self.race_ui.worker.start(work, wake) {
            Ok(()) => self.race_ui.message = "Working...".to_string(),
            Err(e) => self.race_say(e),
        }
    }

    /// [`Self::race_job`] for a job that fetches from the service: if the player
    /// turns the service off before it is done, what it fetched is dropped.
    /// (Sending a run asks for itself, so that a run that was sent is said to be.)
    #[cfg(feature = "race-online")]
    fn race_online_job(
        &mut self,
        work: impl FnOnce(&dyn Fn() -> bool) -> Result<Done, String> + Send + 'static,
    ) {
        let allowed = crate::race::online::while_unchanged(&self.race_ui.online);
        self.race_job(move |wanted| {
            let wanted = || allowed() && wanted();
            until_off(&allowed, || work(&wanted))
        });
    }

    fn race_collect_job(&mut self) {
        let cancelled = self.race_ui.worker.is_cancelled();
        let Some(done) = self.race_ui.worker.collect() else {
            return;
        };
        self.race_ui.message.clear();
        let done = if cancelled {
            // First, for what was done all the same may have more to say.
            self.race_say(crate::t!(RaceCancelled));
            match after_cancel(done) {
                Some(done) => Ok(done),
                None => return,
            }
        } else {
            done
        };
        match done {
            Err(why) => self.race_say(why),
            Ok(Done::Setup { setup, keep }) => {
                let unkept = match (&setup.challenge, self.race_store()) {
                    (Some(c), Some(store)) if keep => store.keep_challenge(c).err(),
                    _ => None,
                };
                self.race_reload();
                self.start_race(*setup);
                if let Some(e) = unkept {
                    eprintln!("rustynes: {e}");
                    self.race_say(format!(
                        "{}. No copy was kept for offline ({e}); Save challenge... makes one",
                        self.race_ui.message
                    ));
                }
            }
            #[cfg(feature = "race-online")]
            Ok(Done::Board(list)) => {
                let current = self.race_current_challenge();
                if list.rows(current.as_deref()).is_empty() {
                    self.race_say("No results yet");
                }
                self.race_ui.board = Some(list);
            }
            #[cfg(feature = "race-online")]
            Ok(Done::Checked {
                challenge,
                row,
                race,
                run,
            }) => {
                if let Some(b) = self.race_ui.board.as_mut() {
                    b.checked(&challenge, row, run.clone());
                }
                match run {
                    Ok(ghost) if race => self.race_against_result(ghost),
                    Ok(_) => {}
                    Err(e) => self.race_say(format!("Rejected: {e}")),
                }
            }
            #[cfg(feature = "race-online")]
            Ok(Done::Said(text)) => self.race_say(text),
        }
    }

    /// Run `challenge`, rebuilding its start on the worker.
    fn race_challenge(&mut self, challenge: Arc<Challenge>) {
        let (rom, map) = (Arc::from(self.rom_bytes.as_slice()), self.race_map());
        self.race_job(move |wanted| {
            let setup = RaceSetup::for_challenge_while(rom, challenge, map, wanted)?;
            Ok(Done::Setup {
                setup: Box::new(setup),
                keep: false,
            })
        });
    }

    /// The last race's challenge, if it was one.
    fn race_current_challenge(&self) -> Option<Arc<Challenge>> {
        self.emu.lock().race.setup()?.challenge.clone()
    }

    fn race_dialog(&self, filter: (&str, &str), dir: &str) -> rfd::FileDialog {
        let dir = self.data_dir.as_ref().map(|d| d.join(dir));
        let dialog = rfd::FileDialog::new().add_filter(filter.0, &[filter.1]);
        // Made on first use, as the movie dialogs do: otherwise the dialog opens
        // wherever the program was started.
        match dir.filter(|d| std::fs::create_dir_all(d).is_ok()) {
            Some(d) => dialog.set_directory(d),
            None => dialog,
        }
    }

    /// Act on one request from the window or the menu.
    #[allow(clippy::too_many_lines)] // one arm per button
    pub(super) fn handle_race_request(&mut self, req: RaceRequest) {
        const RUN: (&str, &str) = ("RustyNES movie", "rnm");
        const CHALLENGE: (&str, &str) = ("RustyNES challenge", "rnchallenge");
        // A menu comes here without a `race_tick` before it: a run that has just
        // ended is kept before the request looks at what is kept.
        self.race_collect_result();
        // What it changes is shown at the next redraw.
        self.race_ui.view_due = None;
        let (rom, install) = {
            let emu = self.emu.lock();
            (emu.nes.as_ref().map(|n| *n.rom_sha256()), emu.installs())
        };
        self.race_follow_rom(rom, install);
        if matches!(req, RaceRequest::Open) {
            if let Some(d) = self.debugger.as_mut() {
                d.open_panel(crate::debugger::ToolPanel::GhostRace);
            }
            return;
        }
        let Some(rom_sha) = self.race_ui.rom else {
            self.race_say("Ghost racing needs a cartridge game");
            return;
        };
        // Before any dialog, download or replay that would end in a refusal.
        if let Some(why) = self.race_busy().refuses(&req) {
            self.race_say(why);
            return;
        }
        match req {
            RaceRequest::WholeScreen(on) => {
                self.config.race.whole_screen = on;
                // Only where a restart changes something: a race with a ghost and no map,
                // begun under the other setting (`start_race` takes the map anew).
                let stale = {
                    let emu = self.emu.lock();
                    emu.race.is_active()
                        && emu.race.setup().is_some_and(|s| {
                            s.ghost.is_some() && s.map.is_fallback() && s.map.draws() != on
                        })
                };
                if stale {
                    self.race_say("Restart the race to see the change");
                }
                // Last, so that a refusal to save is what stays on the screen.
                self.save_config_or_warn();
            }
            RaceRequest::Look {
                strength,
                tint,
                settled,
            } => {
                self.config.race.ghost_strength = strength;
                self.config.race.ghost_tint = tint;
                let look = self.race_look();
                self.emu.lock().race.look = look;
                // Not at every step of a slider.
                if settled {
                    self.save_config_or_warn();
                }
            }
            RaceRequest::Clock(on) => {
                self.config.race.clock = on;
                self.save_config_or_warn();
            }
            RaceRequest::Open => {}
            RaceRequest::Find(req) => self.handle_find_request(req),
            RaceRequest::Record => {
                if let Some(setup) = self.race_from_power_on() {
                    self.start_race(setup);
                }
            }
            RaceRequest::RaceBest => {
                let Some(setup) = self.race_from_power_on() else {
                    return;
                };
                let runs = self.race_store().map_or_else(Vec::new, |store| {
                    store.runs_of(&setup.start, setup.goal.as_deref())
                });
                match first_to_race(runs, &mut self.race_ui.retired) {
                    Ok((file, run)) => self.race_against(run, Some(file)),
                    Err(why) => self.race_say(why),
                }
            }
            RaceRequest::RaceKept(file) => {
                let kept = self.race_ui.kept.iter().find(|r| r.file == file).cloned();
                match kept {
                    Some(run) => self.race_kept(run),
                    None => self.race_say("That run is not kept any more"),
                }
            }
            RaceRequest::RaceLast => {
                let last = self.emu.lock().race.last().cloned();
                if let Some(r) = last {
                    match (*r.setup).clone().with_ghost(r.as_ghost()) {
                        Ok(setup) => self.start_race(setup),
                        Err(e) => self.race_say(e),
                    }
                }
            }
            RaceRequest::RaceFile => {
                let Some(path) = self.race_dialog(RUN, "movies").pick_file() else {
                    return;
                };
                match store::load_run(&path) {
                    Ok(run) => self.race_against(run, None),
                    Err(e) => self.race_say(format!("That run was refused: {e}")),
                }
            }
            RaceRequest::AcceptUnchecked => {
                if let Some(mut setup) = self.race_ui.waiting.take() {
                    setup.accept_unchecked = true;
                    self.start_race(setup);
                }
            }
            RaceRequest::Restart => {
                let setup = self.emu.lock().race.setup();
                match setup {
                    Some(s) => self.start_race((*s).clone()),
                    None => self.race_say("There is no race to restart"),
                }
            }
            RaceRequest::CancelWork => {
                if self.race_ui.worker.cancel() {
                    self.race_ui.message = crate::t!(RaceCancelling).to_string();
                }
            }
            RaceRequest::GhostOff => self.race_change_picture(EmuCore::race_ghost_off),
            RaceRequest::End => self.race_change_picture(EmuCore::race_end),
            RaceRequest::SaveLast => {
                let last = self.emu.lock().race.last().cloned();
                let Some(r) = last else { return };
                let dialog = self.race_dialog(RUN, "movies").set_file_name("run.rnm");
                if let Some(path) = dialog.save_file() {
                    self.race_say(match store::save_run(&path, &r) {
                        Ok(()) => "Run saved".to_string(),
                        Err(e) => e,
                    });
                }
            }
            RaceRequest::KeepLast => {
                let last = self.emu.lock().race.last().cloned();
                if let (Some(r), Some(store)) = (last, self.race_store()) {
                    self.race_say(match store.keep(&r) {
                        Ok(Kept::Slower) => "Already kept, or slower than the runs kept".into(),
                        Ok(_) => "Run kept".to_string(),
                        Err(e) => e,
                    });
                    self.race_reload();
                } else {
                    self.race_say("There is no run, or no data folder, to keep");
                }
            }
            RaceRequest::LoadMap => {
                let Some(path) = self
                    .race_dialog(("Ghost map", "toml"), "ghost-maps")
                    .pick_file()
                else {
                    return;
                };
                match store::load_map_text(&path, &rom_sha) {
                    Ok((map, text)) => {
                        self.race_ui.find.stop();
                        self.race_ui.map = Some(Arc::new(map));
                        self.race_ui.loaded = Some(text);
                        let waits = {
                            let next = self.race_map();
                            let emu = self.emu.lock();
                            let setup = emu.race.setup();
                            let running = setup.as_ref().map(|s| &*s.map);
                            map_waits(emu.race.status().ghost, running, &next)
                        };
                        self.race_say(if waits {
                            crate::t!(RaceMapLoadedWaits)
                        } else {
                            crate::t!(RaceMapLoaded)
                        });
                    }
                    Err(e) => self.race_say(format!("The ghost map was refused: {e}")),
                }
            }
            RaceRequest::InstallMap => {
                let said = self.race_ui.install_map(self.race_store().as_ref());
                self.race_say(said);
            }
            RaceRequest::RemoveMap => {
                let said = self.race_ui.remove_map(self.race_store().as_ref());
                self.race_say(said);
            }
            RaceRequest::NewSeed { seed, goal } => {
                let seed = if seed.is_empty() {
                    Ok(random_seed())
                } else {
                    parse_hex64(&seed)
                };
                match seed.and_then(|s| Ok((s, parse_goal(&goal)?))) {
                    Ok((seed, goal)) => {
                        let limit = self.race_limit();
                        let c = Challenge::from_seed(rom_sha, seed, goal, limit);
                        match c.on_this_machine(&self.rom_bytes) {
                            Ok(c) => self.race_challenge(Arc::new(c)),
                            Err(e) => self.race_say(e),
                        }
                    }
                    Err(e) => self.race_say(e),
                }
            }
            RaceRequest::FromHere { goal } => match parse_goal(&goal) {
                Ok(goal) => {
                    let limit = self.race_limit();
                    let here = {
                        let mut emu = self.emu.lock();
                        let EmuCore { nes, movie, .. } = &mut *emu;
                        nes.as_mut().map(|nes| {
                            let leads = movie.recording_leads_to(nes);
                            Here::of(nes, movie.recording_snapshot(), leads)
                        })
                    };
                    let Some(here) = here else { return };
                    let (rom, map) = (Arc::from(self.rom_bytes.as_slice()), self.race_map());
                    match RaceSetup::from_here(rom, here, goal, limit, map) {
                        Ok(setup) => {
                            self.start_race_over(setup, true);
                        }
                        Err(e) => self.race_say(e),
                    }
                }
                Err(e) => self.race_say(e),
            },
            RaceRequest::OpenChallenge => {
                let Some(path) = self.race_dialog(CHALLENGE, "movies").pick_file() else {
                    return;
                };
                match store::load_challenge(&path) {
                    Ok(c) => self.race_challenge(Arc::new(c)),
                    Err(e) => self.race_say(format!("That challenge was refused: {e}")),
                }
            }
            RaceRequest::SaveChallenge => {
                let Some(c) = self.race_current_challenge() else {
                    return;
                };
                let dialog = self
                    .race_dialog(CHALLENGE, "movies")
                    .set_file_name("challenge.rnchallenge");
                if let Some(path) = dialog.save_file() {
                    let saved = c.to_file().and_then(|text| {
                        crate::atomic_write::write_atomic(&path, text.as_bytes())
                            .map_err(|e| e.to_string())
                    });
                    self.race_say(match saved {
                        Ok(()) => "Challenge saved".to_string(),
                        Err(e) => format!("Cannot save the challenge: {e}"),
                    });
                }
            }
            RaceRequest::RunKeptChallenge(i) => {
                if let Some(c) = self.race_ui.challenges.get(i).cloned() {
                    self.race_challenge(c);
                }
            }
            #[cfg(feature = "race-online")]
            RaceRequest::Online(o) => self.handle_online_race(o, rom_sha),
        }
    }

    fn race_limit(&self) -> u32 {
        self.race_map().limit_frames.unwrap_or(DEFAULT_LIMIT_FRAMES)
    }

    fn race_kept(&mut self, kept: KeptRun) {
        match kept.load_to_race() {
            Ok(run) => self.race_against(run, Some(kept.file)),
            Err(e) => {
                self.race_ui.retired.insert(kept.file);
                self.race_say(not_raced(&e));
            }
        }
    }

    fn race_against(&mut self, run: GhostRun, kept: Option<String>) {
        let rom = Arc::from(self.rom_bytes.as_slice());
        let mut setup = RaceSetup::against(rom, run, self.race_map());
        setup.kept = kept;
        self.start_race(setup);
    }

    /// What the window shows.
    fn race_view(&mut self) -> RaceView {
        let emu = self.emu.lock();
        let setup = emu.race.setup();
        let status = emu.race.status();
        let found_ghost = emu.race.found_ghost().is_some();
        let recorded =
            emu.race.last().is_some() || setup.as_ref().is_some_and(|s| s.ghost.is_some());
        let hz = Self::region_hz(
            emu.nes
                .as_ref()
                .map_or(rustynes_core::Region::Ntsc, rustynes_core::Nes::region),
        );
        #[cfg(feature = "race-online")]
        let can_submit = emu.race.last().is_some_and(|r| {
            r.end == RaceEnd::Finished && r.setup.challenge.as_ref().is_some_and(|c| c.id.is_some())
        });
        drop(emu);
        self.race_ui.follow_group(setup.as_ref());
        let running = setup
            .as_ref()
            .filter(|_| status.active)
            .map(|s| Arc::clone(&s.map));
        let challenge = setup.and_then(|s| s.challenge.clone());
        let u = &self.race_ui;
        let goal = u.map.as_ref().and_then(|m| m.goal.clone());
        let map_waits = map_waits(status.ghost, running.as_deref(), &self.race_map());
        RaceView {
            map_waits,
            rom: u.rom,
            ready: u.rom.is_some(),
            status,
            hz,
            map: u.map.as_ref().map(|m| m.name.clone()),
            map_loaded: u.loaded.is_some(),
            find: u.find_view(recorded || !u.kept.is_empty()),
            confirmed: u.found_map().is_some(),
            not_me: u.has_answer() || found_ghost,
            whole_screen: self.config.race.whole_screen,
            clock: self.config.race.clock,
            strength: self.config.race.ghost_strength.clamp(10, 100),
            tint: self.config.race.ghost_tint,
            hidden_by: self.ghost_hidden_by(),
            draws: shows_all(running.as_deref(), self.config.race.whole_screen),
            goal: goal.unwrap_or_default(),
            kept: u
                .kept
                .iter()
                .map(|r| KeptRow {
                    file: r.file.clone(),
                    time: r
                        .frames
                        .map_or_else(|| "time unknown".to_string(), |f| fmt_time(f, hz)),
                    version: r
                        .version
                        .as_ref()
                        .map_or_else(|| "an unknown version".to_string(), |v| format!("v{v}")),
                    current: u.group.as_ref().is_some_and(|(_, g)| r.is_in(g)),
                    retired: u.retired.contains(&r.file),
                })
                .collect(),
            has_best: !u.kept.is_empty(),
            challenges: u.challenges.iter().map(|c| describe(c)).collect(),
            challenge: challenge.as_ref().map(|c| describe(c)),
            challenge_id: challenge.as_ref().and_then(|c| c.id.clone()),
            unchecked_notice: u.waiting.is_some(),
            busy: u.worker.is_busy(),
            can_cancel: u.worker.job.is_some() && !u.worker.is_cancelled(),
            message: u.message.clone(),
            #[cfg(feature = "race-online")]
            online: OnlineView {
                on: self.config.race.online,
                name: self.config.race.display_name.clone(),
                has_base: self.config.netplay.hosted_base().is_some(),
                has_board: challenge.as_ref().is_some_and(|c| c.id.is_some()),
                can_submit,
                board: u
                    .board
                    .as_ref()
                    .map_or(&[][..], |b| b.rows(challenge.as_deref()))
                    .iter()
                    .map(|(e, check)| BoardRow {
                        name: e.name.clone(),
                        time: fmt_time(e.frames, hz),
                        check: check.as_ref().map(|c| c.clone().map(|_| ())),
                    })
                    .collect(),
            },
        }
    }

    /// Race a checked result of the current challenge.
    #[cfg(feature = "race-online")]
    fn race_against_result(&mut self, ghost: GhostRun) {
        let Some(setup) = self.emu.lock().race.setup() else {
            return;
        };
        match (*setup).clone().with_ghost(ghost) {
            Ok(setup) => self.start_race(setup),
            Err(e) => self.race_say(e),
        }
    }

    #[cfg(feature = "race-online")]
    #[allow(clippy::too_many_lines)] // one arm per online request
    fn handle_online_race(&mut self, req: OnlineRequest, rom_sha: [u8; 32]) {
        use crate::race::online;
        match req {
            OnlineRequest::Enable(on) => {
                self.config.race.online = on;
                // Off ends what is under way for good (`online::while_unchanged`).
                let off = u64::from(!on);
                self.race_ui.online.fetch_add(off, Ordering::AcqRel);
                self.save_config_or_warn();
                return;
            }
            OnlineRequest::Name(name) => {
                if rustynes_netplay::challenge::valid_name(&name) {
                    self.config.race.display_name = name;
                    self.save_config_or_warn();
                } else {
                    self.race_say("A display name is 1 to 16 letters, digits, spaces, _ and -");
                }
                return;
            }
            _ => {}
        }
        // The one gate every request to the network passes.
        let Some(base) = self
            .config
            .netplay
            .hosted_base()
            .filter(|_| self.config.race.online)
        else {
            self.race_say("Online challenges are off");
            return;
        };
        let rom: Arc<[u8]> = self.rom_bytes.as_slice().into();
        let map = self.race_map();
        let limit = self.race_limit();
        let current = self.race_current_challenge();
        let run = move |c: Challenge, rom, map| {
            RaceSetup::for_challenge(rom, Arc::new(c), map).map(|s| Done::Setup {
                setup: Box::new(s),
                keep: true,
            })
        };
        match req {
            OnlineRequest::Enable(_) | OnlineRequest::Name(_) => {}
            OnlineRequest::Daily { goal } => {
                let goal = match typed_goal(&goal) {
                    Ok(goal) => goal,
                    Err(e) => return self.race_say(e),
                };
                self.race_online_job(move |_| {
                    let print = crate::race::challenge::machine_print(&rom)?;
                    run(
                        online::daily(&base, &rom_sha, print, &goal, limit)?,
                        rom,
                        map,
                    )
                });
            }
            OnlineRequest::Create { goal } => {
                let goal = match typed_goal(&goal) {
                    Ok(goal) => goal,
                    Err(e) => return self.race_say(e),
                };
                self.race_online_job(move |_| {
                    let print = crate::race::challenge::machine_print(&rom)?;
                    run(
                        online::create(&base, &rom_sha, &print, &goal, limit)?,
                        rom,
                        map,
                    )
                });
            }
            OnlineRequest::Join(id) => {
                self.race_online_job(move |_| run(online::join(&base, &rom_sha, &id)?, rom, map));
            }
            OnlineRequest::Board => {
                if let Some(c) = current {
                    self.race_online_job(move |_| online::board(&base, &c).map(Done::Board));
                }
            }
            OnlineRequest::Submit => {
                let Some(r) = self.emu.lock().race.last().cloned() else {
                    return;
                };
                let name = self.config.race.display_name.clone();
                let allowed = online::while_unchanged(&self.race_ui.online);
                self.race_job(move |wanted| {
                    online::submit(&base, &rom, &name, &r, &|| allowed() && wanted())
                        .map(|()| Done::Said("Run sent".to_string()))
                });
            }
            OnlineRequest::Check { row, race } => {
                let rows = self.race_ui.board.as_ref();
                let rows = rows.map_or(&[][..], |b| b.rows(current.as_deref()));
                let Some((entry, checked)) = rows.get(row).cloned() else {
                    return;
                };
                if let (Some(Ok(ghost)), true) = (checked, race) {
                    self.race_against_result(ghost);
                } else if let Some(c) = current {
                    self.race_online_job(move |wanted| {
                        let run = online::checked_run(&base, &rom, &c, &entry, wanted);
                        if !wanted() {
                            // Not a verdict on the run.
                            return Err(NOT_WANTED.to_string());
                        }
                        Ok(Done::Checked {
                            challenge: c,
                            row,
                            race,
                            run,
                        })
                    });
                }
            }
        }
    }
}

/// What `work` comes to, if `allowed` holds before it and after it.
#[cfg(feature = "race-online")]
fn until_off<T>(
    allowed: &dyn Fn() -> bool,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let off = || Err(crate::race::online::TURNED_OFF.to_string());
    if !allowed() {
        return off();
    }
    let done = work();
    if allowed() { done } else { off() }
}

/// What is said of a kept run that `why` keeps from being raced.
fn not_raced(why: &str) -> String {
    crate::tf!(RaceNotRaced, why)
}

/// The first of `runs`, best first, that can be raced, with its file name. One that
/// cannot joins `retired`, so that it does not stand in the way of the next.
///
/// # Errors
///
/// What to say if there is none.
fn first_to_race(
    runs: Vec<KeptRun>,
    retired: &mut HashSet<String>,
) -> Result<(String, GhostRun), String> {
    let mut why = None;
    for kept in runs {
        if retired.contains(&kept.file) {
            // They are there, and were found out before.
            why.get_or_insert_with(|| crate::t!(RaceAllRetired).to_string());
            continue;
        }
        match kept.load_to_race() {
            Ok(run) => return Ok((kept.file, run)),
            Err(e) => {
                why.get_or_insert_with(|| not_raced(&e));
                retired.insert(kept.file);
            }
        }
    }
    Err(why.unwrap_or_else(|| "No personal best is kept for this start and goal yet".to_string()))
}

/// Whether a ghost with no map shows its whole screen: that of the race under way,
/// which keeps the map it began with (`running`), or else of the next one. A race that
/// began with a map the player has taken back since says nothing about it.
fn shows_all(running: Option<&GhostMap>, setting: bool) -> bool {
    let without = running.filter(|m| m.is_fallback());
    without.map_or(setting, GhostMap::draws)
}

/// Whether a run that was to be kept is to be tried again, after `waited`.
fn still_waits(kept: Option<&Result<Kept, String>>, waited: Duration) -> bool {
    matches!(kept, Some(Err(e)) if e == store::BUSY) && waited < KEEP_PATIENCE
}

/// What is left of a finished job whose player had given it up: no race starts of it, and
/// what it has found out or sent, it has.
#[cfg_attr(
    not(feature = "race-online"),
    allow(clippy::missing_const_for_fn, clippy::needless_pass_by_value)
)]
fn after_cancel(done: Result<Done, String>) -> Option<Done> {
    match done {
        Err(_) | Ok(Done::Setup { .. }) => None,
        #[cfg(feature = "race-online")]
        Ok(Done::Checked {
            challenge,
            row,
            run,
            ..
        }) => Some(Done::Checked {
            challenge,
            row,
            race: false,
            run,
        }),
        #[cfg(feature = "race-online")]
        Ok(done) => Some(done),
    }
}

/// What a key comes to, or what to say instead.
fn race_key(
    key: crate::input::SysAction,
    has_ghost: bool,
    may_restart: bool,
) -> Result<RaceRequest, &'static str> {
    use crate::input::SysAction;
    match key {
        SysAction::RaceRestart if may_restart => Ok(RaceRequest::Restart),
        SysAction::RaceRestart => Err(crate::t!(RaceKeyNoRestart)),
        _ if has_ghost => Ok(RaceRequest::GhostOff),
        _ => Err(crate::t!(RaceKeyNoGhost)),
    }
}

/// Whether the ghost of the race under way is still drawn by the map the race began with
/// (`running`), and the next one will be by another. Its console is ahead of the race and
/// has cut out by the old map what the queue holds, so a new one is for the next start.
fn map_waits(ghost: GhostState, running: Option<&GhostMap>, next: &GhostMap) -> bool {
    matches!(ghost, GhostState::Racing | GhostState::Unchecked)
        && running.is_some_and(|map| map != next)
}

fn parse_goal(goal: &str) -> Result<Option<String>, String> {
    if goal.is_empty() {
        return Ok(None);
    }
    typed_goal(goal).map(Some)
}

/// A challenge, as a line.
fn describe(c: &Challenge) -> String {
    let id = c.id.as_deref().unwrap_or("local");
    let start = match &c.start {
        ChallengeStart::Seed(s) => format!("seed {s:016x}"),
        ChallengeStart::Inputs { .. } => "from a recorded start".to_string(),
        ChallengeStart::State(_) => "from a save state".to_string(),
    };
    // Every daily challenge of one day has the same id and seed.
    let goal = c.goal.as_ref().map(|g| format!(", goal {g}"));
    format!("Challenge {id}: {start}{}", goal.unwrap_or_default())
}

/// 64 unpredictable bits from the standard library's own hasher keys; a seed
/// is public, so it needs to differ, not to be secret.
fn random_seed() -> u64 {
    use std::hash::{BuildHasher as _, Hasher as _};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_differ_and_goals_are_optional() {
        assert_ne!(random_seed(), random_seed());
        assert_eq!(parse_goal(""), Ok(None));
        assert_eq!(parse_goal("0xH0000=1"), Ok(Some("0xH0000=1".into())));
        assert!(parse_goal("junk").is_err());
        assert!(parse_goal("0xH10000=0").is_err(), "met on the first frame");
    }

    /// The best run may play a tape, or be one this version cannot read. It keeps its
    /// time, and the next best is raced.
    #[test]
    fn a_best_that_cannot_be_raced_does_not_block_the_next() {
        let dir = tempfile::tempdir().expect("a folder");
        let store = RaceStore::new(dir.path().to_path_buf());
        let (taped, plain) = crate::race::a_taped_and_a_plain_run();
        for r in [&taped, &plain] {
            store.keep(r).expect("kept");
        }
        let start = &plain.setup.start;
        let runs = || store.runs_of(start, plain.setup.goal.as_deref());
        assert_eq!(runs().len(), 2);
        assert!(runs()[0].frames < runs()[1].frames, "the taped one is best");
        let mut retired = HashSet::new();
        let (file, run) = first_to_race(runs(), &mut retired).expect("the other one");
        assert_eq!((&file, &run.movie), (&runs()[1].file, &plain.movie));
        assert!(retired.contains(&runs()[0].file), "and is not tried again");
        retired.insert(file);
        let why = first_to_race(runs(), &mut retired).expect_err("none left");
        assert_eq!(why, crate::t!(RaceAllRetired), "they are kept all the same");
        let why = first_to_race(Vec::new(), &mut retired).expect_err("none at all");
        assert!(why.contains("No personal best is kept"), "{why}");
        let mut only = runs();
        only.truncate(1);
        let why = first_to_race(only, &mut HashSet::new()).expect_err("the taped one");
        assert!(
            why.contains("tape") && why.contains("stays on record"),
            "{why}"
        );
        assert_eq!(runs().len(), 2, "both times are still listed");
    }

    #[test]
    fn what_a_ghost_without_a_map_shows_is_that_of_the_race_under_way() {
        let (none, all) = (GhostMap::fallback(), GhostMap::whole_screen());
        for setting in [false, true] {
            assert!(!shows_all(Some(&none), setting));
            assert!(shows_all(Some(&all), setting));
            assert_eq!(shows_all(None, setting), setting);
            // Taken back in mid-race: its ghost is off, and drew no whole screen.
            let found = GhostMap::of_player([1; 32], Vec::new());
            assert_eq!(shows_all(Some(&found), setting), setting);
        }
    }

    /// From loaded to installed to removed, and back to what was installed before.
    #[test]
    fn a_map_is_kept_and_removed_from_the_window() {
        let dir = tempfile::tempdir().expect("a folder");
        let store = RaceStore::new(dir.path().to_path_buf());
        let rom = [7; 32];
        let text = |slot: u8| {
            let rom = hex::encode(rom);
            format!(
                "format = 1\nrom_sha256 = \"{rom}\"\nname = \"{slot}\"\n[sprites]\nslots = [{slot}]\n"
            )
        };
        let mut ui = RaceUi {
            rom: Some(rom),
            ..RaceUi::default()
        };
        let load = |ui: &mut RaceUi, slot| {
            let map = GhostMap::parse_for(&text(slot), &rom).expect("valid");
            ui.map = Some(Arc::new(map));
            ui.loaded = Some(text(slot));
        };
        let name = |ui: &RaceUi| ui.map.as_ref().map(|m| m.name.clone());
        load(&mut ui, 1);
        assert!(ui.install_map(None).contains("no data folder"));
        assert!(ui.install_map(Some(&store)).contains("is kept"));
        assert!(ui.loaded.is_none() && store.map(&rom).expect("reads").is_some());
        // Another one for the session, which cannot take its place unasked.
        load(&mut ui, 2);
        assert!(ui.install_map(Some(&store)).contains("already"));
        assert!(ui.loaded.is_some(), "still there to try again");
        let said = ui.remove_map(Some(&store));
        assert!(said.contains("is again"), "{said}");
        assert_eq!(
            name(&ui).as_deref(),
            Some("1"),
            "the installed one counts again"
        );
        let said = ui.remove_map(Some(&store));
        assert!(said.contains("removed-1.toml"), "{said}");
        assert_eq!(name(&ui), None);
        assert_eq!(store.map(&rom), Ok(None));
        ui.remove_map(Some(&store));
        assert_eq!(name(&ui), None);
    }

    /// Loading the game again shows the map that is on the disk now, as the refusal to
    /// remove another one says it does. One loaded for the session stays.
    #[test]
    fn loading_the_game_again_reads_its_map_again() {
        let dir = tempfile::tempdir().expect("a folder");
        let store = RaceStore::new(dir.path().to_path_buf());
        let rom = [7; 32];
        let text = |slot: u8| {
            let rom = hex::encode(rom);
            format!("format = 1\nrom_sha256 = \"{rom}\"\n[sprites]\nslots = [{slot}]\n")
        };
        let map = |slot| GhostMap::parse_for(&text(slot), &rom).expect("valid");
        store.install_map(&text(1), &rom).expect("installed");
        let mut ui = RaceUi {
            rom: Some(rom),
            ..RaceUi::default()
        };
        ui.reread_map(&store, &rom);
        assert_eq!(ui.map.as_deref(), Some(&map(1)));
        // Another window puts another one there.
        store.set_map_aside(&rom, &map(1)).expect("moved");
        store.install_map(&text(2), &rom).expect("installed");
        let said = ui.remove_map(Some(&store));
        assert!(said.contains("load the game again"), "{said}");
        ui.reread_map(&store, &rom);
        assert_eq!(ui.map.as_deref(), Some(&map(2)));
        ui.map = Some(Arc::new(map(3)));
        ui.loaded = Some(text(3));
        ui.reread_map(&store, &rom);
        assert_eq!(ui.map.as_deref(), Some(&map(3)), "the player's for now");
        ui.loaded = None;
        ui.map = Some(Arc::new(map(2)));
        assert!(ui.remove_map(Some(&store)).contains("removed-"));
        ui.map = Some(Arc::new(map(2)));
        ui.reread_map(&store, &rom);
        assert_eq!(ui.map, None, "gone from the disk, and so from here");
        // The app does it so.
        let src = include_str!("race_ops.rs");
        let follow = src.split("fn race_follow_rom(").nth(1).expect("there");
        let again = follow.split("return;").next().expect("the same game");
        assert!(again.contains("self.race_ui.reread_map(&store, &rom)"));
    }

    /// A map that is in its place while the system would not confirm it is the installed
    /// one from then on: **Remove map** sets it aside.
    #[cfg(unix)]
    #[test]
    fn a_map_that_is_installed_but_unsure_is_installed() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("a folder");
        let store = RaceStore::new(dir.path().to_path_buf());
        let rom = [7; 32];
        let text = format!(
            "format = 1\nrom_sha256 = \"{}\"\n[sprites]\nslots = [4]\n",
            hex::encode(rom)
        );
        let mut ui = RaceUi {
            rom: Some(rom),
            map: Some(Arc::new(GhostMap::parse_for(&text, &rom).expect("valid"))),
            loaded: Some(text),
            ..RaceUi::default()
        };
        let maps = dir.path().join("ghost-maps");
        std::fs::create_dir_all(&maps).expect("made");
        let mode = |m| {
            let m = std::fs::Permissions::from_mode(m);
            std::fs::set_permissions(&maps, m).expect("allowed");
        };
        // It can be written to and not opened, so the last step of a write fails.
        mode(0o300);
        let opens = std::fs::File::open(&maps).is_ok();
        let said = ui.install_map(Some(&store));
        mode(0o700);
        if opens {
            return; // modes mean nothing here
        }
        assert!(said.contains("with a warning"), "{said}");
        assert!(ui.loaded.is_none());
        let said = ui.remove_map(Some(&store));
        assert!(said.contains("removed-1.toml"), "{said}");
    }

    /// An `App` with a cartridge game that does nothing, and no window.
    fn app_with_a_game() -> App {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..3].copy_from_slice(&[0x4C, 0x00, 0xC0]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        let mut app = App::new_native(None, crate::config::Config::default(), None, None);
        {
            let mut emu = app.emu.lock();
            emu.set_nes(rustynes_core::Nes::from_rom(&rom).expect("loads"));
            emu.start_rom_patch(&rom);
        }
        app.rom_bytes = rom;
        app
    }

    /// A performance log that stops with every panel closed takes the race's measuring with
    /// it at the next turn.
    #[test]
    fn a_log_that_stops_stops_the_measuring_with_no_panel_open() {
        let mut app = app_with_a_game();
        app.emu.lock().race_perf_row(true, false);
        assert!(app.emu.lock().race_perf.is_some(), "a log is written");
        assert!(!app.perf_logger.is_active(), "and is no more");
        assert!(!app.perf_view_wanted(), "and nobody looks");
        app.post_produce_housekeeping();
        assert_eq!(app.emu.lock().race_perf, None);
        let setup = app.race_from_power_on().expect("a game");
        app.start_race(setup);
        let emu = app.emu.lock();
        assert!(emu.race.is_active() && emu.race_perf.is_none());
    }

    /// "Start from here" ends the recording under way only for a race that begins. (The
    /// recording has no frames, so that nothing is ever offered for saving here.)
    #[test]
    fn start_from_here_ends_no_recording_for_a_race_that_is_refused() {
        let mut app = app_with_a_game();
        {
            let mut emu = app.emu.lock();
            let emu = &mut *emu;
            let nes = emu.nes.as_mut().expect("loaded");
            emu.movie.start_recording_power_on(nes, true);
            let patch = emu.rom_patch.as_mut().expect("kept");
            patch.set_prg(0x100, 0x42).expect("in range");
            assert!(emu.has_rom_edits());
        }
        let here = || RaceRequest::FromHere {
            goal: String::new(),
        };
        app.handle_race_request(here());
        let said = &app.race_ui.message;
        assert!(said.contains("Race refused: the ROM has live"), "{said}");
        {
            let mut emu = app.emu.lock();
            assert!(emu.movie.is_recording() && !emu.race.is_active());
            let emu = &mut *emu;
            let nes = emu.nes.as_mut().expect("loaded");
            crate::emu::revert_rom_edits(nes, emu.rom_patch.as_mut()).expect("reverted");
        }
        app.handle_race_request(here());
        assert!(app.emu.lock().race.is_active(), "{}", app.race_ui.message);
    }

    /// A run that waits for the store is tried every so often and not at every redraw, and
    /// the event loop wakes for it, once.
    #[test]
    fn a_waiting_run_does_not_spin_the_window() {
        let run = crate::race::a_taped_and_a_plain_run().1;
        let now = Instant::now();
        let mut unkept = Unkept::default();
        let flows = [
            ControlFlow::Wait,
            ControlFlow::Poll,
            ControlFlow::WaitUntil(now),
        ];
        for flow in flows {
            assert_eq!(unkept.wake(flow), flow, "nothing waits");
        }
        assert!(!unkept.is_due(now));
        unkept.push(run, now, now);
        let (soon, due) = (now + KEEP_AGAIN / 2, now + KEEP_AGAIN);
        assert!(unkept.take_due(soon).is_empty() && unkept.runs.len() == 1);
        let until = ControlFlow::WaitUntil;
        for (flow, then) in [
            (ControlFlow::Wait, until(due)),
            (until(due), until(due)),
            (until(due + KEEP_AGAIN), until(due)),
            (until(soon), until(soon)),
            (ControlFlow::Poll, ControlFlow::Poll),
        ] {
            assert_eq!(unkept.wake(flow), then);
        }
        assert!(!unkept.is_due(soon) && unkept.is_due(due));
        assert_eq!(unkept.take_due(due).len(), 1);
        assert!(!unkept.is_due(due));
        assert_eq!(unkept.wake(ControlFlow::Wait), ControlFlow::Wait);
    }

    /// A finished run that waits, while `other` has the store. `None`: no locks here.
    fn app_with_a_run_that_waits() -> Option<(tempfile::TempDir, App, std::fs::File)> {
        let dir = tempfile::tempdir().expect("a folder");
        let mut app = App::new_native(None, crate::config::Config::default(), None, None);
        app.data_dir = Some(dir.path().to_path_buf());
        std::fs::create_dir_all(dir.path().join("races")).expect("made");
        let other = std::fs::File::create(dir.path().join("races/.lock")).expect("made");
        other.try_lock().ok()?;
        let run = crate::race::a_taped_and_a_plain_run().1;
        app.race_keep(run, Instant::now());
        assert_eq!(app.race_ui.unkept.runs.len(), 1);
        Some((dir, app, other))
    }

    /// At quit a run that is between two tries has one more, however short before the end
    /// the last one was, and is not dropped without a word.
    #[test]
    fn at_quit_a_waiting_run_has_a_last_try() {
        for free in [false, true] {
            let Some((_dir, mut app, other)) = app_with_a_run_that_waits() else {
                return;
            };
            if free {
                drop(other);
            }
            // The next one would be after the program has ended.
            app.race_ui.unkept.again = Some(Instant::now() + Duration::from_secs(3600));
            app.race_ui.message.clear();
            app.race_keep_waiting(true);
            assert!(app.race_ui.unkept.runs.is_empty());
            assert_eq!(
                app.race_ui.unkept.again, None,
                "nothing is left to wait for"
            );
            let said = &app.race_ui.message;
            let want = if free {
                "New personal best"
            } else {
                store::BUSY
            };
            assert!(said.contains(want), "{said}");
        }
    }

    /// A window that is covered gets no redraws: a run that waits is kept all the same.
    #[test]
    fn a_waiting_run_needs_no_redraw() {
        let Some((_dir, mut app, other)) = app_with_a_run_that_waits() else {
            return;
        };
        let due = app.race_ui.unkept.again.expect("it waits");
        let flow = app.race_try_waiting(ControlFlow::Wait);
        assert_eq!(flow, ControlFlow::WaitUntil(due));
        drop(other);
        app.race_ui.unkept.again = Some(Instant::now());
        assert_eq!(app.race_try_waiting(ControlFlow::Wait), ControlFlow::Wait);
        assert!(app.race_ui.unkept.runs.is_empty());
        assert!(app.race_ui.message.contains("New personal best"));
    }

    /// The text of a loaded map goes with the map: while one is in use nobody can be found
    /// or confirmed in its place.
    #[test]
    fn a_loaded_map_and_its_text_go_together() {
        let text = format!(
            "format = 1\nrom_sha256 = \"{}\"\n[sprites]\nslots = [4]\n",
            hex::encode([7; 32])
        );
        let mut ui = RaceUi {
            rom: Some([7; 32]),
            map: Some(Arc::new(GhostMap::parse(&text).expect("valid"))),
            loaded: Some(text),
            ..RaceUi::default()
        };
        assert_eq!(
            ui.find_view(true),
            crate::debugger::find_view::FindView::OwnMap
        );
        let dir = tempfile::tempdir().expect("a folder");
        let store = RaceStore::new(dir.path().to_path_buf());
        // An answer another window has saved meanwhile does not take its place either.
        let found = GhostMap::of_player([7; 32], crate::race::a_part());
        store.keep_found_map(&found, None).expect("saved");
        ui.read_map(&store, &[7; 32]);
        assert!(ui.loaded.is_some() && ui.found_map().is_none());
        ui.remove_map(Some(&store));
        assert!(ui.loaded.is_none() && ui.found_map().is_some());
    }

    /// A key does what the button does, and does not throw away a game that is not the
    /// race's: `race::tests` has when that is.
    #[test]
    fn a_race_key_takes_no_game_away() {
        use crate::input::SysAction::{RaceGhostOff, RaceRestart};
        assert_eq!(race_key(RaceRestart, false, true), Ok(RaceRequest::Restart));
        assert!(race_key(RaceRestart, true, false).is_err());
        assert_eq!(
            race_key(RaceGhostOff, true, true),
            Ok(RaceRequest::GhostOff)
        );
        assert!(race_key(RaceGhostOff, false, true).is_err());
        // What it comes to is asked of hardcore and netplay like any other request.
        for refusal in [
            Busy {
                netplay: true,
                ..Busy::default()
            },
            Busy {
                hardcore: true,
                ..Busy::default()
            },
        ] {
            assert!(refusal.refuses(&RaceRequest::Restart).is_some());
        }
        // Marking makes a ghost, as finding does.
        let hardcore = Busy {
            hardcore: true,
            ..Busy::default()
        };
        for find in [FindRequest::Start, FindRequest::Mark(MarkRequest::Start)] {
            assert_eq!(
                hardcore.refuses(&RaceRequest::Find(find)),
                Some(NO_HARDCORE)
            );
        }
        let src = include_str!("race_ops.rs");
        let key = src.split("fn race_key(&mut self").nth(1).expect("there");
        let key = key.split("\n    }\n").next().expect("one function");
        assert!(key.contains("Ok(req) => self.handle_race_request(req)"));
    }

    #[test]
    fn a_map_that_is_not_in_use_yet_says_so() {
        let (none, all) = (GhostMap::fallback(), GhostMap::whole_screen());
        for ghost in [GhostState::Racing, GhostState::Unchecked] {
            assert!(map_waits(ghost, Some(&none), &all));
            assert!(!map_waits(ghost, Some(&all), &all), "the one in use");
            assert!(!map_waits(ghost, None, &all), "no race");
        }
        for gone in [GhostState::Off, GhostState::Done, GhostState::Diverged(3)] {
            assert!(!map_waits(gone, Some(&none), &all), "nothing left to draw");
        }
    }

    /// The window is brought up to date ten times a second, with one row per kept
    /// run, so the start of the race is read once per race and not per row.
    #[test]
    fn a_races_group_is_worked_out_once() {
        let emu = crate::race::waiting();
        let setup = emu.race.setup().expect("started");
        let mut ui = RaceUi::default();
        ui.follow_group(Some(&setup));
        let group = store::group_of(&setup.start, setup.goal.as_deref());
        assert_eq!(ui.group.as_ref().expect("known").1, group);
        ui.group.as_mut().expect("known").1 = "kept".into();
        ui.follow_group(Some(&setup));
        assert_eq!(ui.group.as_ref().expect("known").1, "kept", "not again");
        let mut other = (*setup).clone();
        other.goal = None;
        let other = Arc::new(other);
        ui.follow_group(Some(&other));
        let of_other = &ui.group.as_ref().expect("known").1;
        assert_eq!(*of_other, store::group_of(&other.start, None));
        assert_ne!(*of_other, group);
        ui.follow_group(None);
        assert!(ui.group.is_none());
    }

    /// Off and on again is off for what was under way, and on for what comes after.
    #[cfg(feature = "race-online")]
    #[test]
    fn turning_the_service_off_ends_the_jobs_before_it_for_good() {
        use crate::race::online::{TURNED_OFF, while_unchanged};
        let generation = Arc::new(AtomicU64::new(0));
        let before = while_unchanged(&generation);
        let off = Err(TURNED_OFF.to_string());
        let ended = until_off(&before, || {
            generation.fetch_add(1, Ordering::AcqRel); // off; on changes nothing
            Ok(1)
        });
        assert_eq!(ended, off);
        let never = until_off(&before, || -> Result<i32, _> { panic!("not begun") });
        assert_eq!(never, off);
        assert_eq!(until_off(&while_unchanged(&generation), || Ok(2)), Ok(2));
    }

    /// Loading the game again forgets what the thread is at, but the thread goes
    /// on, and no second one starts beside it.
    #[test]
    fn one_worker_thread_runs_at_a_time() {
        let (go, wait) = channel::<()>();
        let (woken, wake) = channel();
        let mut w = Worker::default();
        let first = move |_: &dyn Fn() -> bool| {
            let _ = wait.recv();
            Ok(1)
        };
        let signal = woken.clone();
        w.start(first, move || signal.send(()).expect("heard"))
            .expect("starts");
        w.forget();
        assert!(w.is_busy() && w.collect().is_none());
        assert_eq!(w.start(|_| Ok(2), || ()), Err(STILL_WORKING.to_string()));
        go.send(()).expect("sent");
        wake.recv().expect("woken");
        assert!(!w.is_busy(), "and its outcome is dropped");
        w.start(|_| Ok(3), move || woken.send(()).expect("heard"))
            .expect("starts");
        wake.recv().expect("woken");
        assert!(w.is_busy(), "not collected yet");
        assert_eq!(w.collect(), Some(Ok(3)));
        assert!(!w.is_busy());
        w.start(|_| panic!("as a fault in a replay would"), || ())
            .expect("starts");
        let failed = loop {
            if let Some(done) = w.collect() {
                break done;
            }
            std::thread::yield_now();
        };
        assert!(failed.is_err());
    }

    /// Another copy of the program at the store costs a finished run nothing but a moment:
    /// it is tried again, not lost and not waited for.
    #[test]
    fn a_run_waits_its_turn_to_be_kept() {
        let dir = tempfile::tempdir().expect("a folder");
        let store = RaceStore::new(dir.path().to_path_buf());
        let run = crate::race::a_taped_and_a_plain_run().1;
        let races = dir.path().join("races");
        std::fs::create_dir_all(&races).expect("made");
        let other = std::fs::File::create(races.join(".lock")).expect("made");
        if other.try_lock().is_err() {
            return; // no locks here
        }
        let kept = Some(store.keep(&run));
        assert!(still_waits(kept.as_ref(), Duration::ZERO), "{kept:?}");
        assert!(
            !still_waits(kept.as_ref(), KEEP_PATIENCE),
            "and then it is said"
        );
        // Nothing is made of the run for that: one whose record is wrong is not found out.
        let mut wrong = run.clone();
        let mut longer = (*run.movie).clone();
        longer.frames.push(longer.frames[0]);
        wrong.movie = Arc::new(longer);
        assert_eq!(store.keep(&wrong), Err(store::BUSY.to_string()));
        drop(other);
        assert_ne!(store.keep(&wrong), Err(store::BUSY.to_string()));
        assert_eq!(store.keep(&run), Ok(Kept::Best));
        for done in [None, Some(Ok(Kept::Best)), Some(Err("no room".into()))] {
            assert!(!still_waits(done.as_ref(), Duration::ZERO));
        }
        // Cancel comes before what it cancels.
        let src = include_str!("race_ops.rs");
        let turn = src.split("fn race_turn(").nth(1).expect("there");
        let at = |what: &str| turn.find(what).expect(what);
        assert!(at("take_cancel()") < at("self.race_collect_job()"));
        let mut panel = crate::debugger::race_panel::RacePanelState::default();
        assert!(!panel.take_cancel());
    }

    /// Work that is given up ends by itself, soon, and says what came of it. A job
    /// forgotten with its game is given up too.
    #[test]
    fn work_that_is_cancelled_stops() {
        let until_stopped = |wanted: &dyn Fn() -> bool| {
            while wanted() {
                std::thread::yield_now();
            }
            Err::<i32, _>(NOT_WANTED.to_string())
        };
        let mut w = Worker::default();
        w.start(until_stopped, || ()).expect("starts");
        assert!(!w.is_cancelled() && w.collect().is_none());
        assert!(w.cancel() && w.is_cancelled());
        let said = loop {
            if let Some(done) = w.collect() {
                break done;
            }
            std::thread::yield_now();
        };
        assert_eq!(said, Err(NOT_WANTED.to_string()));
        assert!(!w.is_cancelled(), "it is over");
        assert!(!w.cancel(), "and there is nothing left to cancel");
        while w.is_busy() {
            std::thread::yield_now();
        }
        w.start(until_stopped, || ())
            .expect("starts, not cancelled");
        w.forget();
        while w.is_busy() {
            std::thread::yield_now();
        }
    }

    /// A result that checks out in the moment its player gives up is checked, and no race
    /// against it starts.
    #[cfg(feature = "race-online")]
    #[test]
    fn a_job_that_ends_as_it_is_cancelled_starts_no_race() {
        let run = crate::race::a_taped_and_a_plain_run().1;
        let setup = Done::Setup {
            setup: Box::new((*run.setup).clone()),
            keep: false,
        };
        assert!(after_cancel(Ok(setup)).is_none());
        assert!(after_cancel(Err("why".into())).is_none());
        let checked = Done::Checked {
            challenge: Arc::new(Challenge::from_seed([1; 32], 1, None, 60)),
            row: 3,
            race: true,
            run: Ok(run.as_ghost()),
        };
        let Some(Done::Checked { row, race, run, .. }) = after_cancel(Ok(checked)) else {
            panic!("the check counts");
        };
        assert!(row == 3 && !race && run.is_ok());
        let sent = after_cancel(Ok(Done::Said("Run sent".into())));
        assert!(matches!(sent, Some(Done::Said(_))), "it was");
        // Both of these go through it.
        let src = include_str!("race_ops.rs");
        let collect = src.split("fn race_collect_job").nth(1).expect("there");
        let at = |what: &str| collect.find(what).expect(what);
        assert!(at("after_cancel(done)") < at("self.race_against_result"));
    }

    /// Every request, in every state of the rest of the program: what would end
    /// in a race, or sends something on the way to one, is refused before it
    /// does anything at all. `handle_race_request` asks first, which the next
    /// assertions read from its source, because `App` needs a window.
    #[test]
    #[allow(clippy::too_many_lines)] // two lists and one check
    fn what_cannot_end_in_a_race_is_refused_before_it_starts() {
        let goal = String::new;
        #[allow(unused_mut)]
        let mut race = vec![
            RaceRequest::Record,
            RaceRequest::RaceBest,
            RaceRequest::RaceLast,
            RaceRequest::RaceKept("run".into()),
            RaceRequest::RaceFile,
            RaceRequest::AcceptUnchecked,
            RaceRequest::Restart,
            RaceRequest::NewSeed {
                seed: goal(),
                goal: goal(),
            },
            RaceRequest::OpenChallenge,
            RaceRequest::RunKeptChallenge(0),
        ];
        #[allow(unused_mut)]
        let mut other = vec![
            RaceRequest::Open,
            RaceRequest::CancelWork,
            RaceRequest::GhostOff,
            RaceRequest::End,
            RaceRequest::SaveLast,
            RaceRequest::KeepLast,
            RaceRequest::LoadMap,
            RaceRequest::InstallMap,
            RaceRequest::RemoveMap,
            RaceRequest::SaveChallenge,
        ];
        #[cfg(feature = "race-online")]
        {
            use OnlineRequest as O;
            race.extend(
                [
                    O::Daily { goal: goal() },
                    O::Create { goal: goal() },
                    O::Join("r-ABCD2345".into()),
                    O::Check { row: 0, race: true },
                ]
                .map(RaceRequest::Online),
            );
            // These read or send a result, whatever the console is at.
            other.extend(
                [
                    O::Enable(true),
                    O::Name(goal()),
                    O::Board,
                    O::Submit,
                    O::Check {
                        row: 0,
                        race: false,
                    },
                ]
                .map(RaceRequest::Online),
            );
        }
        let here = RaceRequest::FromHere { goal: goal() };
        let free = Busy::default();
        let states = [
            (
                "netplay",
                Busy {
                    netplay: true,
                    ..free
                },
                false,
            ),
            (
                "hardcore",
                Busy {
                    hardcore: true,
                    ..free
                },
                false,
            ),
            (
                "TAStudio",
                Busy {
                    tastudio: true,
                    ..free
                },
                false,
            ),
            (
                "working",
                Busy {
                    working: true,
                    ..free
                },
                false,
            ),
            (
                "a movie plays",
                Busy {
                    console: Some("movie"),
                    ..free
                },
                false,
            ),
            (
                "a recording runs",
                Busy {
                    recording: true,
                    console: Some("recording"),
                    ..free
                },
                true,
            ),
        ];
        for (what, busy, from_here) in states {
            for req in &race {
                assert!(busy.refuses(req).is_some(), "{req:?}, {what}");
                assert!(free.refuses(req).is_none(), "{req:?}");
            }
            for req in &other {
                assert!(busy.refuses(req).is_none(), "{req:?}, {what}");
            }
            assert_eq!(
                busy.refuses(&here).is_none(),
                from_here,
                "from here, {what}"
            );
        }
        assert!(free.refuses(&here).is_none());

        let src = include_str!("race_ops.rs")
            .split("mod tests {")
            .next()
            .expect("code");
        let handler = src.split("fn handle_race_request").nth(1).expect("there");
        let asked = handler.find(".refuses(&req)").expect("asked");
        for act in [
            "match req {",
            "race_dialog(",
            "race_job(",
            "race_online_job(",
            "start_race(",
        ] {
            assert!(asked < handler.find(act).expect(act), "{act} comes after");
        }
    }

    /// Every request to the service is behind the one gate, and only this file
    /// calls it, so nothing is sent before the player turns online on.
    #[cfg(feature = "race-online")]
    #[test]
    fn nothing_reaches_the_service_until_online_is_on() {
        assert!(!crate::config::Config::default().race.online);
        let src = include_str!("race_ops.rs")
            .split("mod tests {")
            .next()
            .expect("code");
        let gate = src
            .find(".filter(|_| self.config.race.online)")
            .expect("the gate");
        let first = src.find("online::daily(").expect("the calls");
        assert!(gate < first);
        for f in ["daily", "create", "join", "board", "submit", "checked_run"] {
            assert_eq!(src.matches(&format!("online::{f}(")).count(), 1, "{f}");
        }
        assert!(!include_str!("../app.rs").contains("race::online"));
    }
}
