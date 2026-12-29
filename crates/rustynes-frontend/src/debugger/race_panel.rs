// SPDX-License-Identifier: GPL-3.0-or-later
//! The **Ghost Race** window (`T-GHOST-RACE`, v3.8.0).
//!
//! Like the netplay and replay windows this is a command and view surface: it
//! draws the [`RaceView`] the app pushes and queues one [`RaceRequest`] for the
//! app to act on (`app/race_ops.rs`). It owns nothing of the race.
//!
//! Everything in the upper part works with no network. The "Online challenges"
//! part is only in a build with the `race-online` feature, and its buttons
//! appear only once the player has switched it on.

use super::find_view::{FindPanel, FindRequest, FindView, MarkRequest};
use crate::config::GhostTint;
use crate::race::{Clock, GhostState, RaceEnd, RaceStatus};

/// What the player asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RaceRequest {
    /// Open this window.
    Open,
    /// A run from power-on with no ghost.
    Record,
    /// Race the best run kept for a power-on start.
    RaceBest,
    /// Race the last run of this session.
    RaceLast,
    /// Race a kept run, by its file name.
    RaceKept(String),
    /// Choose a `.rnm` and race it.
    RaceFile,
    /// Race the ghost the notice is about, unchecked.
    AcceptUnchecked,
    /// Start the same race again.
    Restart,
    /// Give up what the worker thread is at.
    CancelWork,
    /// Take the ghost off the screen.
    GhostOff,
    /// End the run.
    End,
    /// Save the last run to a chosen file.
    SaveLast,
    /// Keep the last run in the store (a run with no goal).
    KeepLast,
    /// Choose a ghost map for this game.
    LoadMap,
    /// Keep the map loaded for the session as the game's own.
    InstallMap,
    /// Stop using the map in use.
    RemoveMap,
    /// With no map, draw the ghost's whole screen (true) or no ghost.
    WholeScreen(bool),
    /// Draw the ghost so.
    Look {
        /// In percent.
        strength: u8,
        /// Its tint.
        tint: GhostTint,
        /// The slider was let go: keep it.
        settled: bool,
    },
    /// Show the time over the picture.
    Clock(bool),
    /// Something for "Find my character".
    Find(FindRequest),
    /// Run a new challenge from a seed (empty: a random one).
    NewSeed {
        /// 16 hex digits, or empty.
        seed: String,
        /// The goal condition, or empty.
        goal: String,
    },
    /// Run a new challenge from where the game is now.
    FromHere {
        /// The goal condition, or empty.
        goal: String,
    },
    /// Choose a challenge file and run it.
    OpenChallenge,
    /// Save the current challenge to a chosen file.
    SaveChallenge,
    /// Run a challenge kept from the service, by its position in the list.
    RunKeptChallenge(usize),
    /// Something for the online service.
    #[cfg(feature = "race-online")]
    Online(OnlineRequest),
}

impl RaceRequest {
    /// Whether this ends in a race, at once or after a worker thread's work.
    #[must_use]
    pub const fn leads_to_a_race(&self) -> bool {
        #[cfg(feature = "race-online")]
        if let Self::Online(
            OnlineRequest::Daily { .. }
            | OnlineRequest::Create { .. }
            | OnlineRequest::Join(_)
            | OnlineRequest::Check { race: true, .. },
        ) = self
        {
            return true;
        }
        self.starts_a_race()
            || matches!(
                self,
                Self::NewSeed { .. }
                    | Self::FromHere { .. }
                    | Self::OpenChallenge
                    | Self::RunKeptChallenge(_)
            )
    }

    /// Whether this starts a race at once, with no worker thread.
    #[must_use]
    pub const fn starts_a_race(&self) -> bool {
        // At once when the result has been checked already.
        #[cfg(feature = "race-online")]
        if let Self::Online(OnlineRequest::Check { race: true, .. }) = self {
            return true;
        }
        matches!(
            self,
            Self::Record
                | Self::RaceBest
                | Self::RaceLast
                | Self::RaceKept(_)
                | Self::RaceFile
                | Self::AcceptUnchecked
                | Self::Restart
        )
    }
}

/// What the player asked of the online service.
#[cfg(feature = "race-online")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnlineRequest {
    /// Turn online challenges on or off.
    Enable(bool),
    /// Set the display name.
    Name(String),
    /// Run today's challenge.
    Daily {
        /// The goal condition.
        goal: String,
    },
    /// Create a race to share.
    Create {
        /// The goal condition.
        goal: String,
    },
    /// Join a race by its id.
    Join(String),
    /// Fetch the current challenge's board.
    Board,
    /// Send the last run.
    Submit,
    /// Download a result's run and check it; then race it, if asked.
    Check {
        /// Its position in the list.
        row: usize,
        /// Race it once it checks out.
        race: bool,
    },
}

/// A kept run, as a line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeptRow {
    /// The file name, to ask for it by.
    pub file: String,
    /// Its time.
    pub time: String,
    /// The version that made it.
    pub version: String,
    /// It is of the same start and goal as the last race started.
    pub current: bool,
    /// Why it cannot be raced here, once that is known.
    pub retired: bool,
}

/// One line of a result board.
#[cfg(feature = "race-online")]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BoardRow {
    /// The sender's chosen name.
    pub name: String,
    /// The claimed time.
    pub time: String,
    /// `None` until checked; then whether it replays to that time, or why not.
    pub check: Option<Result<(), String>>,
}

/// The online part of the view.
#[cfg(feature = "race-online")]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OnlineView {
    /// The player has turned it on.
    pub on: bool,
    /// The display name.
    pub name: String,
    /// A service address is known to this build or configuration.
    pub has_base: bool,
    /// The current challenge has a board.
    pub has_board: bool,
    /// The last run can be sent.
    pub can_submit: bool,
    /// The board last fetched.
    pub board: Vec<BoardRow>,
}

/// Everything the window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RaceView {
    /// The game it is about.
    pub rom: Option<[u8; 32]>,
    /// A cartridge game is loaded.
    pub ready: bool,
    /// The running race.
    pub status: RaceStatus,
    /// Frames a second, for times.
    pub hz: f64,
    /// The ghost map's name, when the game has one.
    pub map: Option<String>,
    /// "Find my character".
    pub find: FindView,
    /// It was loaded for the session and is not installed.
    pub map_loaded: bool,
    /// It is for the next race: the ghost of the one under way is still drawn by the map
    /// that one began with.
    pub map_waits: bool,
    /// The map is an answer the player gave.
    pub confirmed: bool,
    /// The ghost on show, or of the next race, is drawn from such an answer, or one is
    /// saved behind the map in use: they can take it back.
    pub not_me: bool,
    /// With no map, the ghost's whole screen is asked for.
    pub whole_screen: bool,
    /// The time is shown over the picture.
    pub clock: bool,
    /// How much of the ghost is seen, in percent.
    pub strength: u8,
    /// Its tint.
    pub tint: GhostTint,
    /// What keeps a ghost from being seen at all, if anything does.
    pub hidden_by: Option<HiddenBy>,
    /// With no map, whether the ghost of the race under way is drawn, or of the next
    /// one when there is none.
    pub draws: bool,
    /// The map's goal, offered as the default.
    pub goal: String,
    /// Kept runs, best first.
    pub kept: Vec<KeptRow>,
    /// Some run is kept for this game.
    pub has_best: bool,
    /// Challenges kept from the service.
    pub challenges: Vec<String>,
    /// The challenge being run or last run.
    pub challenge: Option<String>,
    /// Its id at the service, by which others join it.
    pub challenge_id: Option<String>,
    /// A notice to accept before an uncheckable ghost is raced.
    pub unchecked_notice: bool,
    /// Work is under way on the worker thread.
    pub busy: bool,
    /// It can still be given up.
    pub can_cancel: bool,
    /// The last message.
    pub message: String,
    /// The online part.
    #[cfg(feature = "race-online")]
    pub online: OnlineView,
}

/// What draws its picture without the ghost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenBy {
    /// A filter or shader that works from the console's colour numbers.
    Filter,
    /// An HD pack.
    HdPack,
}

impl HiddenBy {
    /// In words, with what to do.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Filter => crate::t!(RaceHiddenByFilter),
            Self::HdPack => crate::t!(RaceHiddenByHdPack),
        }
    }
}

/// What is shown over the picture while a race runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RaceOsd {
    /// The time, or "Get ready".
    pub clock: String,
    /// Why there is no ghost to be seen, if there should be one.
    pub note: Option<&'static str>,
}

impl RaceOsd {
    /// For a race that is at `clock`, at `hz` frames a second.
    #[must_use]
    pub fn new(clock: Clock, hz: f64, hidden_by: Option<HiddenBy>) -> Self {
        let note = match hidden_by {
            _ if !clock.has_ghost || clock.getting_ready => None,
            Some(by) => Some(by.label()),
            None if clock.ghost_late => Some(crate::t!(RaceGhostLate)),
            None => None,
        };
        Self {
            clock: if clock.getting_ready {
                crate::t!(RaceGetReady).to_string()
            } else {
                fmt_clock(clock.frames, hz)
            },
            note,
        }
    }

    /// Draw it at the top right of the picture, under every window. It takes no clicks.
    pub fn show(&self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("race_osd"))
            .order(egui::Order::Background)
            .anchor(egui::Align2::RIGHT_TOP, [-12.0, 40.0])
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_black_alpha(150))
                    .corner_radius(4.0)
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.set_max_width(260.0);
                        let time = egui::RichText::new(&self.clock).size(22.0).monospace();
                        ui.label(time.color(egui::Color32::WHITE));
                        if let Some(note) = self.note {
                            ui.label(egui::RichText::new(note).color(egui::Color32::LIGHT_YELLOW));
                        }
                    });
            });
    }
}

/// The window's own state.
#[derive(Debug, Default)]
pub struct RacePanelState {
    view: RaceView,
    request: Option<RaceRequest>,
    seed: String,
    goal: String,
    /// The goal last offered by a map, so a new game refreshes the field.
    offered: String,
    pub(super) find: FindPanel,
    #[cfg(feature = "race-online")]
    join: String,
    #[cfg(feature = "race-online")]
    name: Option<String>,
}

impl RacePanelState {
    /// Show `view` from the next frame on. Returns whether it is a new one.
    pub fn set(&mut self, view: RaceView) -> bool {
        // A goal typed for one game is not another's, though neither has a map.
        if view.goal != self.offered || view.rom != self.view.rom {
            self.goal.clone_from(&view.goal);
            self.offered.clone_from(&view.goal);
        }
        let new = view != self.view;
        self.view = view;
        new
    }

    /// The pending request, once.
    pub const fn take_request(&mut self) -> Option<RaceRequest> {
        self.request.take()
    }

    /// Whether the player asks for the work to be given up, once.
    pub fn take_cancel(&mut self) -> bool {
        self.request
            .take_if(|r| matches!(r, RaceRequest::CancelWork))
            .is_some()
    }

    /// The pending request, once, if it answers whose the outlined character or the
    /// ghost is, or says something to a frame being marked. Such an answer may write to the
    /// disk, and is about the game that runs. What starts something is not among them: it
    /// can be refused.
    pub fn take_find_answer(&mut self) -> Option<FindRequest> {
        match self.request {
            Some(RaceRequest::Find(
                answer @ (FindRequest::Yes
                | FindRequest::No
                | FindRequest::NotMe
                | FindRequest::Cancel
                | FindRequest::Mark(
                    MarkRequest::Here(..)
                    | MarkRequest::Absent
                    | MarkRequest::Skip
                    | MarkRequest::Back,
                )),
            )) => {
                self.request = None;
                Some(answer)
            }
            _ => None,
        }
    }
}

/// `frames` as a time: `1:02.35 (3748 frames)`.
#[must_use]
pub fn fmt_time(frames: u32, hz: f64) -> String {
    format!("{} ({frames} frames)", fmt_clock(frames, hz))
}

/// `frames` as a time alone: `1:02.35`.
#[must_use]
pub fn fmt_clock(frames: u32, hz: f64) -> String {
    let hundredths = (f64::from(frames) * 100.0 / hz).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // small and positive
    let h = hundredths as u64;
    format!("{}:{:02}.{:02}", h / 6000, h / 100 % 60, h % 100)
}

/// Draw the window.
pub(super) fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut RacePanelState,
) {
    if state.view.busy || state.view.find.is_moving() {
        // The worker's answer arrives between frames; look for it while paused.
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    super::detachable_window(
        ctx,
        detached,
        "ghost_race",
        "Ghost Race",
        super::WindowCfg {
            default_size: Some([420.0, 640.0]),
            ..Default::default()
        },
        open,
        |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| body(ui, state));
        },
    );
}

fn body(ui: &mut egui::Ui, state: &mut RacePanelState) {
    let view = state.view.clone();
    if !view.ready {
        ui.weak("Load a cartridge game to race.");
        return;
    }
    let mut ask = None;
    // What is asked for without `button`, which holds `ask`.
    let mut other = None;
    let mut button = |ui: &mut egui::Ui, enabled: bool, text: &str, r: RaceRequest| {
        if ui.add_enabled(enabled, egui::Button::new(text)).clicked() {
            ask = Some(r);
        }
    };
    status(ui, &view);
    if view.unchecked_notice {
        ui.colored_label(ui.visuals().warn_fg_color, crate::race::UNCHECKED_NOTICE);
        button(
            ui,
            !view.busy,
            "Race it anyway",
            RaceRequest::AcceptUnchecked,
        );
    }
    if !view.message.is_empty() {
        ui.label(&view.message);
    }
    if view.can_cancel {
        button(ui, true, crate::t!(ButtonCancel), RaceRequest::CancelWork);
    }
    if view.find.is_open() {
        // First, so that the question and its answers are on show without scrolling.
        let find = state.find.show(ui, &view.find, view.hz);
        other = find.map(RaceRequest::Find);
    }
    let active = view.status.active;
    ui.horizontal_wrapped(|ui| {
        button(ui, !view.busy, "Record a run", RaceRequest::Record);
        button(
            ui,
            view.has_best && !view.busy,
            "Race personal best",
            RaceRequest::RaceBest,
        );
        button(
            ui,
            view.status.last.is_some() && !view.busy,
            "Race last run",
            RaceRequest::RaceLast,
        );
        button(ui, !view.busy, "Race a file...", RaceRequest::RaceFile);
    });
    ui.horizontal_wrapped(|ui| {
        let can_restart = view.status.can_restart && !view.busy;
        button(ui, can_restart, "Restart", RaceRequest::Restart);
        let has_ghost = matches!(
            view.status.ghost,
            GhostState::Racing | GhostState::Unchecked
        );
        button(ui, has_ghost, "Turn ghost off", RaceRequest::GhostOff);
        button(ui, active, "End run", RaceRequest::End);
        let has_last = view.status.last.is_some();
        button(ui, has_last, "Save last run...", RaceRequest::SaveLast);
        button(ui, has_last, "Keep last run", RaceRequest::KeepLast);
        // Last in the row: when it goes, no other button comes under the pointer, where
        // a second click would end the run.
        if view.not_me {
            let not_me = ui.button("That's not me").on_hover_text(
                "Hides the ghost, takes back the answer you gave for this game and offers to \
                 look again. Your run is not affected.",
            );
            other = not_me
                .clicked()
                .then_some(RaceRequest::Find(FindRequest::NotMe))
                .or_else(|| other.take());
        }
    });

    ui.separator();
    ui.horizontal_wrapped(|ui| {
        match &view.map {
            Some(_) if view.confirmed => ui
                .label("The ghost is the character you confirmed.")
                .on_hover_text("It is hidden wherever it is not certain to be right."),
            Some(name) if name.is_empty() => ui.label("Ghost map loaded."),
            Some(name) => ui.label(format!("Ghost map: {name}")),
            None if view.draws => ui.weak("No ghost map: its whole screen is drawn."),
            None => ui.weak("No ghost map: no ghost is drawn.").on_hover_text(
                "Nothing says which sprites are the player. The race is timed as usual.",
            ),
        };
        button(ui, true, "Load map...", RaceRequest::LoadMap);
        if view.map_loaded {
            let install = crate::t!(RaceMapInstall);
            button(ui, true, install, RaceRequest::InstallMap);
        }
        // An answer is taken back with "That's not me", which also has it not asked again.
        if view.map.is_some() && !view.confirmed {
            let remove = crate::t!(RaceMapRemove);
            button(ui, true, remove, RaceRequest::RemoveMap);
        }
    });
    if let Some(rom) = &view.rom {
        ui.horizontal(|ui| {
            // What a map for this game has to name.
            let hash = hex::encode(rom);
            ui.weak(crate::tf!(RaceRomHash, &hash[..12]))
                .on_hover_text(&hash);
            if ui.small_button(crate::t!(RaceCopyHash)).clicked() {
                ui.ctx().copy_text(hash);
            }
        });
    }
    if view.map_waits {
        ui.colored_label(ui.visuals().warn_fg_color, crate::t!(RaceMapWaits));
    }
    if view.map.is_none() {
        let mut on = view.whole_screen;
        let text = "Show its whole screen (enemies too)";
        let changed = ui
            .checkbox(&mut on, text)
            .on_hover_text("Right only for a game that does not scroll")
            .changed();
        other = changed.then_some(RaceRequest::WholeScreen(on)).or(other);
    }
    if !view.find.is_open() {
        let find = state.find.show(ui, &view.find, view.hz);
        other = find.map(RaceRequest::Find).or(other);
    }
    other = look(ui, &view).or(other);

    if !view.kept.is_empty() {
        ui.collapsing("Kept runs", |ui| {
            for row in &view.kept {
                ui.horizontal(|ui| {
                    let text = format!("{}  by {}", row.time, row.version);
                    if row.current {
                        ui.strong(text);
                    } else {
                        ui.label(text).on_hover_text("From another start or goal");
                    }
                    if row.retired {
                        ui.weak(crate::t!(RaceCannotHere));
                    } else {
                        button(
                            ui,
                            !view.busy,
                            "Race",
                            RaceRequest::RaceKept(row.file.clone()),
                        );
                    }
                });
            }
        });
    }

    ui.separator();
    ui.strong("Same-seed challenge");
    if let Some(c) = &view.challenge {
        ui.label(c);
    }
    if let Some(id) = &view.challenge_id
        && ui
            .button(crate::t!(RaceCopyId))
            .on_hover_text(crate::t!(RaceCopyIdHint))
            .clicked()
    {
        ui.ctx().copy_text(id.clone());
    }
    ui.horizontal(|ui| {
        ui.label("Seed");
        ui.add(egui::TextEdit::singleline(&mut state.seed).hint_text("random"));
    });
    ui.horizontal(|ui| {
        ui.label("Goal");
        ui.add(egui::TextEdit::singleline(&mut state.goal).hint_text("none: end the run by hand"));
    });
    let goal = state.goal.trim().to_string();
    ui.horizontal_wrapped(|ui| {
        let seed = state.seed.trim().to_string();
        let new = RaceRequest::NewSeed {
            seed,
            goal: goal.clone(),
        };
        button(ui, !view.busy, "Start from seed", new);
        let here = RaceRequest::FromHere { goal: goal.clone() };
        button(ui, !view.busy, "Start from here", here);
        button(
            ui,
            !view.busy,
            "Open challenge...",
            RaceRequest::OpenChallenge,
        );
        let can_save = view.challenge.is_some();
        button(
            ui,
            can_save,
            "Save challenge...",
            RaceRequest::SaveChallenge,
        );
    });
    if !view.challenges.is_empty() {
        ui.collapsing("Downloaded challenges", |ui| {
            for (i, c) in view.challenges.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(c);
                    button(ui, !view.busy, "Run", RaceRequest::RunKeptChallenge(i));
                });
            }
        });
    }
    #[cfg(feature = "race-online")]
    if let Some(r) = online(ui, &view, state, &goal) {
        ask = Some(RaceRequest::Online(r));
    }
    #[cfg(not(feature = "race-online"))]
    ui.weak("This build has no online challenges; a daily challenge needs them.");
    let ask = ask.or(other);
    if ask.is_some() {
        state.request = ask;
    }
}

/// How the ghost and the clock are shown.
fn look(ui: &mut egui::Ui, view: &RaceView) -> Option<RaceRequest> {
    let mut ask = None;
    if let Some(by) = view.hidden_by {
        ui.colored_label(ui.visuals().warn_fg_color, by.label());
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(crate::t!(RaceStrength));
        let mut strength = view.strength;
        let slider = egui::Slider::new(&mut strength, 10..=100).suffix("%");
        // By what the player does: a value it does not like is no wish of theirs.
        let slider = ui.add(slider.clamping(egui::SliderClamping::Edits));
        let mut tint = view.tint;
        ui.label(crate::t!(RaceTint));
        egui::ComboBox::from_id_salt("race_tint")
            .selected_text(tint.label())
            .show_ui(ui, |ui| {
                for choice in GhostTint::ALL {
                    ui.selectable_value(&mut tint, choice, choice.label());
                }
            });
        // A drag asks at every step, and once more when it ends, to be kept.
        let settled = !slider.dragged();
        if slider.changed() || slider.drag_stopped() || tint != view.tint {
            ask = Some(RaceRequest::Look {
                strength,
                tint,
                settled,
            });
        }
    });
    let mut on = view.clock;
    if ui.checkbox(&mut on, crate::t!(RaceClock)).changed() {
        ask = Some(RaceRequest::Clock(on));
    }
    ask
}

fn status(ui: &mut egui::Ui, view: &RaceView) {
    let s = &view.status;
    if s.active {
        if s.getting_ready {
            ui.strong("Get ready...");
        } else {
            ui.strong(format!("Racing: {}", fmt_time(s.frames, view.hz)));
        }
        let ghost = s.ghost_frames.unwrap_or_default();
        #[allow(clippy::cast_possible_truncation)] // a run is far under 2^32 frames
        let time = || fmt_time(ghost as u32, view.hz);
        match s.ghost {
            GhostState::Off => {}
            GhostState::Racing => {
                ui.label(format!("Ghost: {}", time()));
            }
            GhostState::Unchecked => {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("Ghost: {} (cannot be checked on this version)", time()),
                );
            }
            GhostState::Done => {
                ui.label(format!("The ghost has finished: {}", time()));
            }
            GhostState::Diverged(_) => {
                ui.colored_label(ui.visuals().warn_fg_color, "The ghost was stopped.");
            }
        }
        if s.ghost_late {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "The ghost is hidden until this computer catches up. Your run is not affected.",
            );
        }
    } else if let Some((end, frames)) = s.last {
        #[allow(clippy::cast_possible_truncation)]
        let time = fmt_time(frames as u32, view.hz);
        ui.label(match end {
            RaceEnd::Finished => format!("Finished: {time}"),
            RaceEnd::OutOfTime => format!("Out of time: {time}"),
            RaceEnd::Stopped => format!("Run ended: {time}"),
        });
    }
    if !s.note.is_empty() {
        ui.label(&s.note);
    }
}

#[cfg(feature = "race-online")]
fn online(
    ui: &mut egui::Ui,
    view: &RaceView,
    state: &mut RacePanelState,
    goal: &str,
) -> Option<OnlineRequest> {
    let o = &view.online;
    let mut ask = None;
    ui.separator();
    ui.strong("Online challenges");
    let mut on = o.on;
    if ui
        .checkbox(&mut on, "Use the online challenge service")
        .on_hover_text(
            "Off by default. When on, the buttons below contact the service: it sees your \
             address, and what you send is public under the name you choose.",
        )
        .changed()
    {
        ask = Some(OnlineRequest::Enable(on));
    }
    if !o.on {
        ui.weak("Off. A new daily challenge needs it; everything above works without it.");
        return ask;
    }
    if !o.has_base {
        ui.weak("No service address: set [netplay] hosted_base_url in the configuration.");
        return ask;
    }
    let mut button = |ui: &mut egui::Ui, enabled: bool, text: &str, r: OnlineRequest| {
        if ui
            .add_enabled(enabled && !view.busy, egui::Button::new(text))
            .clicked()
        {
            ask = Some(r);
        }
    };
    ui.horizontal(|ui| {
        ui.label("Display name");
        let name = state.name.get_or_insert_with(|| o.name.clone());
        ui.add(egui::TextEdit::singleline(name).char_limit(16));
        button(
            ui,
            name.trim() != o.name,
            "Set",
            OnlineRequest::Name(name.trim().to_string()),
        );
    });
    ui.horizontal_wrapped(|ui| {
        let daily = OnlineRequest::Daily {
            goal: goal.to_string(),
        };
        button(ui, !goal.is_empty(), "Today's challenge", daily);
        let create = OnlineRequest::Create {
            goal: goal.to_string(),
        };
        button(ui, !goal.is_empty(), "Create a race", create);
        ui.add(
            egui::TextEdit::singleline(&mut state.join)
                .hint_text("r-ABCD2345")
                .desired_width(90.0),
        );
        let join = state.join.trim().to_string();
        button(ui, !join.is_empty(), "Join", OnlineRequest::Join(join));
    });
    if goal.is_empty() {
        ui.weak("The daily challenge and shared races need a goal (a ghost map can supply one).");
    }
    ui.horizontal_wrapped(|ui| {
        button(ui, o.has_board, "Show results", OnlineRequest::Board);
        button(ui, o.can_submit, "Send my last run", OnlineRequest::Submit);
    });
    if o.has_board && !o.board.is_empty() {
        ui.weak(
            "These times are claims: the service lists what it is sent and cannot check it. \
             \"Check\" replays the run on your own copy of the game.",
        );
        egui::Grid::new("race_board").num_columns(4).show(ui, |ui| {
            for (row, r) in o.board.iter().enumerate() {
                ui.label(&r.name);
                ui.label(&r.time);
                match &r.check {
                    None => ui.weak("unverified"),
                    Some(Ok(())) => ui.label("checked"),
                    Some(Err(why)) => ui
                        .colored_label(ui.visuals().error_fg_color, "rejected")
                        .on_hover_text(why),
                };
                ui.horizontal(|ui| {
                    if r.check.is_none() {
                        let check = OnlineRequest::Check { row, race: false };
                        button(ui, true, "Check", check);
                    }
                    if !matches!(r.check, Some(Err(_))) {
                        let race = OnlineRequest::Check { row, race: true };
                        button(ui, true, "Race", race);
                    }
                });
                ui.end_row();
            }
        });
    }
    ask
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Over the picture: "Get ready", then the time, and why the ghost is not to be seen
    /// when there is one that should be.
    #[test]
    fn the_clock_over_the_picture_says_what_the_race_is_at() {
        let at = Clock {
            getting_ready: false,
            frames: 600,
            has_ghost: true,
            ghost_late: false,
        };
        let osd = |clock, by| RaceOsd::new(clock, 60.0, by);
        assert_eq!(osd(at, None).clock, "0:10.00");
        assert_eq!(osd(at, None).note, None);
        let ready = Clock {
            getting_ready: true,
            ..at
        };
        assert_eq!(osd(ready, Some(HiddenBy::Filter)).clock, "Get ready");
        let late = Clock {
            ghost_late: true,
            ..at
        };
        assert!(osd(late, None).note.expect("said").contains("catches up"));
        for by in [HiddenBy::Filter, HiddenBy::HdPack] {
            assert_eq!(osd(at, Some(by)).note, Some(by.label()));
            let alone = Clock {
                has_ghost: false,
                ..at
            };
            assert_eq!(osd(alone, Some(by)).note, None, "nothing to miss");
        }
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            osd(late, None).show(ui.ctx());
        });
        out.textures_delta.clear();
    }

    /// The game's hash is there for whoever writes a map, and each map has its buttons.
    #[test]
    fn a_map_can_be_kept_and_removed_and_the_hash_is_shown() {
        let mut view = ready();
        view.rom = Some([0xAB; 32]);
        let text = drawn(view.clone());
        assert!(text.contains("ROM abababababab..."), "{text}");
        assert!(!text.contains("Remove map") && !text.contains("Keep for this game"));
        view.map = Some("Mine".into());
        assert!(drawn(view.clone()).contains("Remove map"));
        view.map_loaded = true;
        assert!(drawn(view.clone()).contains("Keep for this game"));
        view.map_loaded = false;
        view.confirmed = true;
        assert!(
            !drawn(view).contains("Remove map"),
            "That's not me is for that"
        );
    }

    /// Each control is in the window, and what hides a ghost is said there.
    #[test]
    fn the_window_has_the_ghosts_look_the_clock_and_the_id() {
        let mut view = ready();
        view.strength = 50;
        let text = drawn(view.clone());
        assert!(
            text.contains("Ghost strength") && text.contains("Tint"),
            "{text}"
        );
        assert!(text.contains("Show the time over the picture"), "{text}");
        assert!(!text.contains("Copy ID"), "only for a race others can join");
        assert!(!text.contains("does not show a ghost"), "{text}");
        view.challenge = Some("Challenge r-ABCD2345".into());
        view.challenge_id = Some("r-ABCD2345".into());
        view.hidden_by = Some(HiddenBy::HdPack);
        let text = drawn(view);
        assert!(text.contains("Copy ID"), "{text}");
        assert!(text.contains("An HD pack does not show a ghost"), "{text}");
    }

    #[test]
    fn times_are_rounded_to_hundredths() {
        assert_eq!(fmt_time(0, 60.0), "0:00.00 (0 frames)");
        assert_eq!(fmt_time(3748, 60.0), "1:02.47 (3748 frames)");
        assert_eq!(fmt_time(3600, 60.0), "1:00.00 (3600 frames)");
    }

    /// Run the window once headless and return the text it drew.
    fn drawn(view: RaceView) -> String {
        let mut state = RacePanelState::default();
        state.set(view);
        let ctx = egui::Context::default();
        let mut text = String::new();
        // Twice: a window sizes itself on its first pass.
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 1400.0),
                )),
                ..Default::default()
            };
            let mut open = true;
            let mut out = ctx.run_ui(input, |ui| {
                show(
                    ui.ctx(),
                    &mut std::collections::HashSet::new(),
                    &mut open,
                    &mut state,
                );
            });
            out.textures_delta.clear();
            text.clear();
            let mut stack: Vec<egui::Shape> = out.shapes.into_iter().map(|s| s.shape).collect();
            while let Some(s) = stack.pop() {
                match s {
                    egui::Shape::Text(t) => {
                        text.push_str(t.galley.text());
                        text.push('\n');
                    }
                    egui::Shape::Vec(v) => stack.extend(v),
                    _ => {}
                }
            }
        }
        text
    }

    fn ready() -> RaceView {
        RaceView {
            ready: true,
            hz: 60.0,
            ..RaceView::default()
        }
    }

    /// Two games with no map both offer no goal: what was typed for the first is
    /// not the second's. The same game's view coming again changes nothing.
    #[test]
    fn a_typed_goal_stays_with_its_game() {
        let view = |rom: u8| RaceView {
            rom: Some([rom; 32]),
            ..ready()
        };
        let mut state = RacePanelState::default();
        assert!(state.set(view(1)), "a new view");
        state.goal = "0xH0000=1".to_string();
        assert!(!state.set(view(1)), "the same one");
        assert_eq!(state.goal, "0xH0000=1");
        assert!(state.set(view(2)));
        assert_eq!(state.goal, "");
    }

    #[test]
    fn local_racing_is_offered_whatever_the_online_setting() {
        let t = drawn(ready());
        for want in [
            "Record a run",
            "Race a file...",
            "Restart",
            "Turn ghost off",
            "Start from seed",
            "Open challenge...",
            "daily challenge needs",
        ] {
            assert!(t.contains(want), "{want:?} not in {t}");
        }
        assert!(!t.contains("Today's challenge"), "online is off");
        assert!(drawn(RaceView::default()).contains("Load a cartridge game"));
    }

    /// A game with no map says why there is no ghost, and offers the old view. One
    /// with a map needs neither.
    #[test]
    fn a_game_without_a_map_says_what_its_ghost_shows() {
        let mut v = ready();
        v.map = None;
        let t = drawn(v.clone());
        assert!(t.contains("no ghost is drawn") && t.contains("enemies too"));
        // Ticked during a race: the picture is what it was, and so is what is said.
        v.whole_screen = true;
        assert!(drawn(v.clone()).contains("no ghost is drawn"));
        v.draws = true;
        assert!(drawn(v.clone()).contains("whole screen is drawn"));
        v.map = Some("Demo".into());
        let t = drawn(v);
        assert!(t.contains("Ghost map: Demo") && !t.contains("enemies too"));
    }

    /// The way back from a wrong answer is there exactly while a ghost is drawn from
    /// one, before the race, during it and after.
    #[test]
    fn an_answer_can_be_taken_back_from_the_window() {
        let mut v = ready();
        v.map = Some("Your character".into());
        assert!(!drawn(v.clone()).contains("That's not me"));
        v.not_me = true;
        assert!(
            !drawn(v.clone()).contains("you confirmed"),
            "behind another map"
        );
        v.confirmed = true;
        for active in [false, true] {
            v.status.active = active;
            let t = drawn(v.clone());
            assert!(t.contains("That's not me") && t.contains("you confirmed"));
        }
        let mut v = ready();
        v.find = FindView::Offer {
            blocked: None,
            more: false,
        };
        assert!(drawn(v).contains("Find my character"));
    }

    /// Every answer reaches the app from the whole window, whatever else is on it, with
    /// the keyboard alone.
    #[test]
    fn a_question_in_the_window_is_heard() {
        let mut view = ready();
        view.map = Some("Your character".into());
        view.not_me = true;
        view.status.active = true;
        view.find = FindView::Asking {
            marked: None,
            pictures: Vec::new(),
            more: true,
            saved: true,
        };
        let mut heard = Vec::new();
        for tabs in 0..16 {
            let (ctx, mut state) = (egui::Context::default(), RacePanelState::default());
            state.set(view.clone());
            let mut keys = vec![None, None];
            keys.extend(vec![Some(egui::Key::Tab); tabs]);
            keys.extend([None, Some(egui::Key::Enter)]);
            for key in keys {
                let press = |key| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                let size = egui::vec2(900.0, 1400.0);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events: key.map(press).into_iter().collect(),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    let (mut detached, mut open) = (std::collections::HashSet::new(), true);
                    show(ui.ctx(), &mut detached, &mut open, &mut state);
                });
                out.textures_delta.clear();
            }
            heard.extend(state.take_request());
        }
        for want in [
            RaceRequest::Find(FindRequest::Yes),
            RaceRequest::Find(FindRequest::No),
            RaceRequest::Find(FindRequest::Cancel),
            RaceRequest::Find(FindRequest::NotMe),
            RaceRequest::End,
        ] {
            assert!(heard.contains(&want), "{want:?} not in {heard:?}");
        }
    }

    /// A ghost this computer cannot keep up with is said to be hidden.
    #[test]
    fn a_late_ghost_is_said_to_be_hidden() {
        let mut v = ready();
        v.status.active = true;
        assert!(!drawn(v.clone()).contains("catches up"));
        v.status.ghost_late = true;
        assert!(drawn(v).contains("hidden until this computer catches up"));
    }

    #[test]
    fn a_stopped_and_an_uncheckable_ghost_are_said_to_be_so() {
        let mut v = ready();
        v.status.active = true;
        v.status.ghost = GhostState::Diverged(90);
        v.status.note = "no longer plays back exactly".into();
        let t = drawn(v);
        assert!(t.contains("The ghost was stopped.") && t.contains("no longer plays back"));
        let mut v = ready();
        v.unchecked_notice = true;
        assert!(drawn(v).contains("Race it anyway"));
        let mut v = ready();
        v.kept = vec![KeptRow {
            time: "0:04.00 (240 frames)".into(),
            version: "3.7.5".into(),
            retired: true,
            ..KeptRow::default()
        }];
        // Collapsed by default, so only its header shows; the rows are built.
        assert!(drawn(v).contains("Kept runs"));
    }

    /// An answer is taken as soon as the pass is over; anything else waits for the tick.
    #[test]
    fn only_an_answer_is_taken_early() {
        let mut state = RacePanelState::default();
        let mut taken = |r| {
            state.request = Some(r);
            let early = state.take_find_answer();
            assert_eq!(early.is_none(), state.take_request().is_some());
            early
        };
        for answer in [
            FindRequest::Yes,
            FindRequest::No,
            FindRequest::NotMe,
            FindRequest::Cancel,
            FindRequest::Mark(MarkRequest::Here(1, 2)),
            FindRequest::Mark(MarkRequest::Absent),
            FindRequest::Mark(MarkRequest::Skip),
            FindRequest::Mark(MarkRequest::Back),
        ] {
            assert_eq!(taken(RaceRequest::Find(answer)), Some(answer));
        }
        // These can be refused, and the reason is given where they are acted on.
        for start in [FindRequest::Start, FindRequest::Mark(MarkRequest::Start)] {
            assert_eq!(taken(RaceRequest::Find(start)), None);
        }
        assert_eq!(taken(RaceRequest::Record), None);
    }

    #[cfg(feature = "race-online")]
    #[test]
    fn a_board_says_its_times_are_not_checked() {
        let mut v = ready();
        v.online = OnlineView {
            on: true,
            has_base: true,
            has_board: true,
            board: vec![BoardRow {
                name: "Ada".into(),
                time: "0:04.00".into(),
                check: None,
            }],
            ..OnlineView::default()
        };
        let t = drawn(v.clone());
        for want in ["Today's challenge", "cannot check it", "unverified"] {
            assert!(t.contains(want), "{want:?} not in {t}");
        }
        v.online.board[0].check = Some(Err("no".into()));
        assert!(drawn(v.clone()).contains("rejected"));
        v.online.has_board = false;
        assert!(
            !drawn(v).contains("Ada"),
            "the race is of another challenge"
        );
    }
}
