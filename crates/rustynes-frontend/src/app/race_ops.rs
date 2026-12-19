// SPDX-License-Identifier: GPL-3.0-or-later
//! `App`'s side of ghost racing (`T-GHOST-RACE`): act on the Ghost Race
//! window and menu, keep personal bests, and run the slow parts on a thread.
//!
//! A child module of `app`, so it reaches `App`'s fields without widening them,
//! and kept out of `app.rs` itself. The race is `crate::race`.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use super::{App, HardcoreFeature, is_fds_image, is_nsf_image};
#[cfg(feature = "race-online")]
use crate::debugger::race_panel::{BoardRow, OnlineRequest, OnlineView};
use crate::debugger::race_panel::{KeptRow, RaceRequest, RaceView, fmt_time};
use crate::race::challenge::{Challenge, ChallengeStart, DEFAULT_LIMIT_FRAMES, parse_hex64};
use crate::race::map::{GhostMap, clean_goal};
use crate::race::store::{self, Kept, KeptRun, RaceStore};
use crate::race::{GhostRun, GhostState, RaceEnd, RaceResult, RaceSetup};
use crate::ui_shell::StatusMessage;

/// What a worker thread hands back.
enum Done {
    /// A challenge is ready to run; `true` to keep it for offline.
    Setup(Box<RaceSetup>, bool),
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
    /// The game the rest describes.
    rom: Option<[u8; 32]>,
    /// The console it was installed on ([`crate::emu::EmuCore::installs`]).
    install: u32,
    map: Option<Arc<GhostMap>>,
    kept: Vec<KeptRun>,
    challenges: Vec<Arc<Challenge>>,
    /// Kept runs whose ghost diverged on this version, this session.
    retired: HashSet<String>,
    /// The kept run being raced.
    racing: Option<String>,
    /// A race waiting for the player to accept an uncheckable ghost, with the
    /// kept run it is against.
    waiting: Option<(RaceSetup, Option<String>)>,
    job: Option<Receiver<Result<Done, String>>>,
    message: String,
    #[cfg(feature = "race-online")]
    board: Option<crate::race::online::Results>,
}

impl App {
    /// Once a redraw: collect a finished run and a finished job, act on the
    /// window, and refresh what it shows.
    pub(super) fn race_tick(&mut self) {
        // The result first: it may be of the game that has just gone.
        self.race_collect_result();
        self.race_follow_rom();
        self.race_collect_job();
        if let Some(r) = self
            .debugger
            .as_mut()
            .and_then(|d| d.race_ui.take_request())
        {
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

    fn race_store(&self) -> Option<RaceStore> {
        self.data_dir.clone().map(RaceStore::new)
    }

    /// Forget the last game's map, runs and challenges when the game changes.
    fn race_follow_rom(&mut self) {
        let (rom, install) = {
            let emu = self.emu.lock();
            (emu.nes.as_ref().map(|n| *n.rom_sha256()), emu.installs())
        };
        let rom = rom.filter(|_| !is_fds_image(&self.rom_bytes) && !is_nsf_image(&self.rom_bytes));
        if rom == self.race_ui.rom {
            if install != self.race_ui.install {
                // The same game on a new console: what was about to start was
                // asked for on the old one.
                self.race_ui.install = install;
                self.race_ui.job = None;
                self.race_ui.waiting = None;
                self.race_ui.racing = None;
                self.race_ui.message.clear();
            }
            return;
        }
        self.race_ui = RaceUi {
            rom,
            install,
            ..RaceUi::default()
        };
        let (Some(rom), Some(store)) = (rom, self.race_store()) else {
            return;
        };
        match store.map(&rom) {
            Ok(map) => self.race_ui.map = map.map(Arc::new),
            Err(e) => self.race_ui.message = format!("The ghost map was refused: {e}"),
        }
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
        self.race_ui
            .map
            .clone()
            .unwrap_or_else(|| Arc::new(GhostMap::fallback()))
    }

    fn race_say(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.ui.set_status(StatusMessage::info(text.clone()));
        self.race_ui.message = text;
    }

    /// Keep a finished run, and remember a ghost that diverged.
    pub(super) fn race_collect_result(&mut self) {
        let (result, ghost) = {
            let mut emu = self.emu.lock();
            let result = emu.race.take_result();
            // A finished race has no ghost any more; its result says how it went.
            let ghost = result
                .as_ref()
                .map_or_else(|| emu.race.status().ghost, |r| r.ghost);
            (result, ghost)
        };
        if matches!(ghost, GhostState::Diverged(_))
            && let Some(file) = self.race_ui.racing.take()
        {
            self.race_ui.retired.insert(file);
        }
        let Some(r) = result else {
            return;
        };
        if r.end != RaceEnd::Finished {
            return;
        }
        let time = fmt_time(r.record.frames, Self::race_hz(&r));
        let kept = self.race_store().map(|s| s.keep(&r));
        self.race_say(match kept {
            Some(Ok(Kept::Best)) => format!("New personal best: {time}"),
            Some(Err(e)) => format!("Finished in {time}; {e}"),
            _ => format!("Finished in {time}"),
        });
        self.race_reload();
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

    /// The checks every recording and playback makes, with the reason said if
    /// one refuses.
    fn race_allowed(&mut self) -> bool {
        if self.netplay.is_active() {
            self.race_say("Leave netplay before racing");
            return false;
        }
        // A ghost is a recording played beside the game, and a challenge may
        // start from a save state.
        if self.refuse_hardcore(HardcoreFeature::MoviePlayback) {
            return false;
        }
        let refused = {
            let emu = self.emu.lock();
            // The overlay knows of an editor before the next redraw publishes it.
            let editor = self
                .debugger
                .as_ref()
                .is_some_and(crate::debugger::DebuggerOverlay::tas_active);
            if editor || emu.tas_session_active {
                Some("Close TAStudio before racing".to_string())
            } else {
                emu.rom_edit_refusal()
                    .map(|why| format!("Race refused: {why}"))
            }
        };
        let allowed = refused.is_none();
        if let Some(why) = refused {
            self.race_say(why);
        }
        allowed
    }

    /// Start `setup`, which is against the kept run `kept` if it is. A race
    /// under way goes on if this one is refused.
    fn start_race(&mut self, setup: RaceSetup, kept: Option<String>) {
        self.race_ui.waiting = None;
        if !self.race_allowed() {
            return;
        }
        if setup.ghost.as_ref().is_some_and(GhostRun::is_uncheckable) && !setup.accept_unchecked {
            self.race_ui.waiting = Some((setup, kept));
            self.race_ui.message.clear();
            if let Some(d) = self.debugger.as_mut() {
                d.open_panel(crate::debugger::ToolPanel::GhostRace);
            }
            return;
        }
        // A run that has just ended is kept before another takes its place.
        self.race_collect_result();
        let challenge = setup.challenge.is_some();
        let mut guard = self.emu.lock();
        let refused = guard.start_race(setup).err();
        guard.next_frame_time = Some(Instant::now());
        drop(guard);
        if refused.is_none() {
            self.race_ui.racing = kept;
        }
        match refused {
            Some(why) => self.race_say(format!("Race refused: {why}")),
            None if challenge => self.race_say("Challenge started"),
            None => self.race_say("Race started"),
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

    /// Run `work` on a thread, unless one is already at it.
    fn race_job(&mut self, work: impl FnOnce() -> Result<Done, String> + Send + 'static) {
        if self.race_ui.job.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("rustynes-race".to_string())
            .spawn(move || {
                let _ = tx.send(work());
            });
        match spawned {
            Ok(_) => {
                self.race_ui.job = Some(rx);
                self.race_ui.message = "Working...".to_string();
            }
            Err(e) => self.race_say(format!("Cannot start a worker thread: {e}")),
        }
    }

    fn race_collect_job(&mut self) {
        let Some(rx) = self.race_ui.job.as_ref() else {
            return;
        };
        let done = match rx.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            // The thread panicked: say so rather than wait for ever.
            Err(TryRecvError::Disconnected) => Err("the operation failed".to_string()),
        };
        self.race_ui.job = None;
        self.race_ui.message.clear();
        match done {
            Err(why) => self.race_say(why),
            Ok(Done::Setup(setup, keep)) => {
                if keep
                    && let (Some(c), Some(store)) = (&setup.challenge, self.race_store())
                    && let Err(e) = store.keep_challenge(c)
                {
                    eprintln!("rustynes: {e}");
                }
                self.race_reload();
                self.start_race(*setup, None);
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
        self.race_job(move || {
            let setup = RaceSetup::for_challenge(rom, challenge, map)?;
            Ok(Done::Setup(Box::new(setup), false))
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
        self.race_follow_rom();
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
        // What the worker is at ends in a race of its own, or in a board of the
        // challenge being raced now.
        if self.race_ui.job.is_some() && req.starts_a_race() {
            self.race_say("Still working; try again in a moment");
            return;
        }
        // Before any dialog, download or replay that would end in a refusal.
        if req.leads_to_a_race() && !self.race_allowed() {
            return;
        }
        match req {
            RaceRequest::Open => {}
            RaceRequest::Record => {
                if let Some(setup) = self.race_from_power_on() {
                    self.start_race(setup, None);
                }
            }
            RaceRequest::RaceBest => {
                let Some(setup) = self.race_from_power_on() else {
                    return;
                };
                let best = self.race_best_of(&setup);
                match best {
                    Some(file) => self.race_kept(&file),
                    None => self.race_say("No personal best is kept for this start and goal yet"),
                }
            }
            RaceRequest::RaceKept(file) => self.race_kept(&file),
            RaceRequest::RaceLast => {
                let last = self.emu.lock().race.last().cloned();
                if let Some(r) = last {
                    match (*r.setup).clone().with_ghost(r.as_ghost()) {
                        Ok(setup) => self.start_race(setup, None),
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
                if let Some((mut setup, kept)) = self.race_ui.waiting.take() {
                    setup.accept_unchecked = true;
                    self.start_race(setup, kept);
                }
            }
            RaceRequest::Restart => {
                let setup = self.emu.lock().race.setup();
                match setup {
                    Some(s) => {
                        let mut setup = (*s).clone();
                        // A map loaded since then is drawn by from now on.
                        setup.map = self.race_map();
                        self.start_race(setup, self.race_ui.racing.clone());
                    }
                    None => self.race_say("There is no race to restart"),
                }
            }
            RaceRequest::GhostOff => self.emu.lock().race.ghost_off(),
            RaceRequest::End => {
                let mut guard = self.emu.lock();
                let emu = &mut *guard;
                if let Some(nes) = emu.nes.as_mut() {
                    emu.race.stop(nes, &mut emu.movie);
                }
            }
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
                match store::load_map(&path, &rom_sha) {
                    Ok(map) => {
                        self.race_ui.map = Some(Arc::new(map));
                        self.race_say("Ghost map loaded for this session");
                    }
                    Err(e) => self.race_say(format!("The ghost map was refused: {e}")),
                }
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
                        self.race_challenge(Arc::new(c));
                    }
                    Err(e) => self.race_say(e),
                }
            }
            RaceRequest::FromHere { goal } => match parse_goal(&goal) {
                Ok(goal) => {
                    let limit = self.race_limit();
                    let challenge = {
                        let mut emu = self.emu.lock();
                        let recording = emu.movie.recording_snapshot();
                        emu.nes
                            .as_mut()
                            .map(|n| Challenge::from_here(n, recording.as_ref(), goal, limit))
                    };
                    if let Some(c) = challenge {
                        self.race_challenge(Arc::new(c));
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

    /// The best kept run `setup` could race that has not diverged here.
    fn race_best_of(&self, setup: &RaceSetup) -> Option<String> {
        self.race_store()?
            .runs_of(&setup.start, setup.goal.as_deref())
            .into_iter()
            .map(|r| r.file)
            .find(|f| !self.race_ui.retired.contains(f))
    }

    fn race_kept(&mut self, file: &str) {
        let Some(kept) = self.race_ui.kept.iter().find(|r| r.file == file).cloned() else {
            return;
        };
        match kept.load() {
            Ok(run) => self.race_against(run, Some(kept.file)),
            Err(e) => {
                self.race_ui.retired.insert(kept.file);
                self.race_say(format!(
                    "That run cannot be raced on this version ({e}). Its time stays on record."
                ));
            }
        }
    }

    fn race_against(&mut self, run: GhostRun, kept: Option<String>) {
        let rom = Arc::from(self.rom_bytes.as_slice());
        self.start_race(RaceSetup::against(rom, run, self.race_map()), kept);
    }

    /// What the window shows.
    fn race_view(&self) -> RaceView {
        let u = &self.race_ui;
        let emu = self.emu.lock();
        let status = emu.race.status();
        let hz = Self::region_hz(
            emu.nes
                .as_ref()
                .map_or(rustynes_core::Region::Ntsc, rustynes_core::Nes::region),
        );
        let goal = u.map.as_ref().and_then(|m| m.goal.clone());
        let race = emu.race.setup().map(|s| (s.start.clone(), s.goal.clone()));
        let challenge = emu.race.setup().and_then(|s| s.challenge.clone());
        #[cfg(feature = "race-online")]
        let can_submit = emu.race.last().is_some_and(|r| {
            r.end == RaceEnd::Finished && r.setup.challenge.as_ref().is_some_and(|c| c.id.is_some())
        });
        drop(emu);
        RaceView {
            rom: u.rom,
            ready: u.rom.is_some(),
            status,
            hz,
            map: u.map.as_ref().map(|m| m.name.clone()),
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
                    current: race
                        .as_ref()
                        .is_some_and(|(start, goal)| r.is_of(start, goal.as_deref())),
                    retired: u.retired.contains(&r.file),
                })
                .collect(),
            has_best: !u.kept.is_empty(),
            challenges: u.challenges.iter().map(|c| describe(c)).collect(),
            challenge: challenge.as_ref().map(|c| describe(c)),
            unchecked_notice: u.waiting.is_some(),
            busy: u.job.is_some(),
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
            Ok(setup) => self.start_race(setup, None),
            Err(e) => self.race_say(e),
        }
    }

    #[cfg(feature = "race-online")]
    fn handle_online_race(&mut self, req: OnlineRequest, rom_sha: [u8; 32]) {
        use crate::race::online;
        match req {
            OnlineRequest::Enable(on) => {
                self.config.race.online = on;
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
            RaceSetup::for_challenge(rom, Arc::new(c), map).map(|s| Done::Setup(Box::new(s), true))
        };
        match req {
            OnlineRequest::Enable(_) | OnlineRequest::Name(_) => {}
            OnlineRequest::Daily { goal } => {
                let goal = match clean_goal(&goal) {
                    Ok(goal) => goal,
                    Err(e) => return self.race_say(e),
                };
                self.race_job(move || run(online::daily(&base, &rom_sha, &goal, limit)?, rom, map));
            }
            OnlineRequest::Create { goal } => {
                let goal = match clean_goal(&goal) {
                    Ok(goal) => goal,
                    Err(e) => return self.race_say(e),
                };
                self.race_job(move || {
                    run(online::create(&base, &rom_sha, &goal, limit)?, rom, map)
                });
            }
            OnlineRequest::Join(id) => {
                self.race_job(move || run(online::join(&base, &rom_sha, &id)?, rom, map));
            }
            OnlineRequest::Board => {
                if let Some(c) = current {
                    self.race_job(move || online::board(&base, &c).map(Done::Board));
                }
            }
            OnlineRequest::Submit => {
                let last = self.emu.lock().race.last().cloned();
                let name = self.config.race.display_name.clone();
                if let Some(r) = last {
                    self.race_job(move || {
                        online::submit(&base, &rom, &name, &r)
                            .map(|()| Done::Said("Run sent".to_string()))
                    });
                }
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
                    self.race_job(move || {
                        let run = online::checked_run(&base, &rom, &c, &entry);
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

fn parse_goal(goal: &str) -> Result<Option<String>, String> {
    if goal.is_empty() {
        return Ok(None);
    }
    clean_goal(goal).map(Some)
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
