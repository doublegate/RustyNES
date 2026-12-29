// SPDX-License-Identifier: GPL-3.0-or-later
//! `App`'s side of "Find my character" (v3.8.2, ADR 0058): start the search, ask the
//! player about what it found, and keep the answer as the game's ghost map.
//!
//! The rules this file holds to:
//!
//! - Nothing found is drawn or saved before the player says yes.
//! - A map the player installed or loaded is theirs. With one, nothing is searched,
//!   and it is never written over.
//! - "That's not me" hides the ghost at once and takes the answer back. The race, its
//!   recording and its result go on as they are.
//! - The emulator lock is held only to copy a pointer to the recording. The search
//!   itself never asks for it.

use std::sync::Arc;

use super::race_ops::RaceUi;
use super::{App, AppEvent};
use crate::debugger::find_view::{FindRequest, FindView, MarkRequest, MarkView, Marked};
use crate::emu::EmuCore;
use crate::race::GhostRun;
use crate::race::clicks::{self, Answer, Marking, Next, Outcome};
use crate::race::find::{Candidate, Finder, Picture, Played, Task};
use crate::race::map::GhostMap;
use crate::race::player::{self, Part};
use crate::race::store::{KeptRun, RaceStore};

/// Why a search cannot start: there is nothing to search.
const NO_RECORDING: &str = "Record a run of this game first, and end it.";

/// The questions left to ask.
struct Asking {
    candidates: Vec<Candidate>,
    /// Which one the player is asked about.
    at: usize,
    /// One has been confirmed.
    saved: bool,
    /// It is what the player's own clicks led to.
    marked: Option<Marked>,
}

impl Asking {
    fn new(candidates: Vec<Candidate>) -> Option<Self> {
        (!candidates.is_empty()).then_some(Self {
            candidates,
            at: 0,
            saved: false,
            marked: None,
        })
    }

    /// The question after a yes to this one: about another part of the game, since
    /// at most one of the rivals for a part is right.
    fn after_yes(&self) -> Option<usize> {
        let round = self.candidates[self.at].round;
        (self.at + 1..self.candidates.len()).find(|&i| self.candidates[i].round != round)
    }

    /// The question after a no.
    const fn after_no(&self) -> Option<usize> {
        let next = self.at + 1;
        if next < self.candidates.len() {
            Some(next)
        } else {
            None
        }
    }
}

/// "Mark my character", from the button to the result.
#[derive(Default)]
struct MarkUi {
    /// The frames asked about and the answers, once the recording has been played.
    marking: Option<Marking>,
    work: Option<Work>,
    /// Why the frame on show is asked about, or why the click was not taken.
    note: &'static str,
    /// What the game's map had when the clicks were held against it.
    known: Vec<Part>,
}

/// What a thread is at for it.
enum Work {
    Play(Task<Played>),
    Solve(Task<Outcome>),
}

/// The search, or the question it led to. All of it belongs to one game.
#[derive(Default)]
pub(super) struct FindUi {
    search: Option<Finder>,
    asking: Option<Asking>,
    mark: Option<MarkUi>,
    /// What the player took back with "That's not me", not to be suggested again
    /// while the game is loaded.
    refused: Vec<Part>,
    /// The answer that is on the disk, as far as this window knows. It can be there while
    /// a map the player loaded is the one in use, and after it could not be removed.
    pub(super) saved: Option<Arc<GhostMap>>,
}

impl FindUi {
    /// Forget a search or a question: the player has brought a map.
    pub(super) fn stop(&mut self) {
        self.search = None;
        self.asking = None;
        self.mark = None;
    }
}

/// `map` with `part` in it as well: a new one for a game that has none.
fn with_part(map: Option<&GhostMap>, rom: [u8; 32], part: &Part) -> Result<GhostMap, String> {
    let mut parts = map.map_or_else(Vec::new, |m| m.parts().to_vec());
    player::add(&mut parts, part)?;
    Ok(GhostMap::of_player(rom, parts))
}

/// Keep `map` in place of `before`, and say what became of it. An error is a map that must
/// not be used.
fn keep(store: &RaceStore, map: &GhostMap, before: Option<&GhostMap>) -> Result<String, String> {
    match store.keep_found_map(map, before) {
        Ok(None) => Ok("Saved for this game.".to_string()),
        Ok(Some(warning)) => Ok(format!("Saved for this game, with a warning: {warning}.")),
        Err(e) => Err(format!("Your answer could not be saved: {e}")),
    }
}

impl RaceUi {
    /// The map in use, if `RustyNES` made it from an answer.
    pub(super) fn found_map(&self) -> Option<&Arc<GhostMap>> {
        self.map.as_ref().filter(|m| m.is_found())
    }

    /// Read the game's map from the disk. It is used unless the player loaded one of
    /// their own; the saved answer is known either way.
    pub(super) fn read_map(&mut self, store: &RaceStore, rom: &[u8; 32]) {
        match store.map(rom) {
            Ok(map) => {
                let map = map.map(Arc::new);
                self.find.saved = map.as_ref().filter(|m| m.is_found()).cloned();
                if self.map.as_ref().is_none_or(|m| m.is_found()) {
                    self.map = map;
                }
                if self.map.as_ref().is_some_and(|m| !m.is_found()) {
                    // The player has a map of their own, put there meanwhile: there is
                    // nothing left to look for or to ask.
                    self.find.stop();
                }
            }
            Err(e) => self.message = format!("The ghost map was refused: {e}"),
        }
    }

    /// Whether there is an answer to take back: the map in use, or one on the disk behind
    /// a map the player loaded.
    pub(super) fn has_answer(&self) -> bool {
        self.found_map().is_some() || self.find.saved.is_some()
    }

    /// What the window shows of the search. `recorded`: there is something to search.
    pub(super) fn find_view(&self, recorded: bool) -> FindView {
        if let Some(search) = &self.find.search {
            return FindView::Searching(search.progress());
        }
        if let Some(asking) = &self.find.asking {
            return FindView::Asking {
                pictures: asking.candidates[asking.at].pictures.clone(),
                more: asking.after_no().is_some(),
                saved: asking.saved,
                marked: asking.marked,
            };
        }
        if let Some(mark) = &self.find.mark {
            return mark.view();
        }
        if self.map.is_some() && self.found_map().is_none() {
            return FindView::OwnMap;
        }
        FindView::Offer {
            blocked: (!recorded).then_some(NO_RECORDING),
            more: self.map.is_some(),
        }
    }

    /// The player says the one they are asked about is them. Returns what to tell them.
    fn find_yes(&mut self, store: Option<&RaceStore>) -> Option<String> {
        let (asking, rom) = (self.find.asking.as_mut()?, self.rom?);
        // What the clicks contradict does not stay beside what they led to.
        let replaces = asking.marked.is_some_and(|m| m.replaces);
        let base = (self.map.as_ref()).filter(|m| m.is_found() && !replaces);
        let made = with_part(
            base.map(Arc::as_ref),
            rom,
            &asking.candidates[asking.at].part,
        )
        .and_then(|map| {
            let map = Arc::new(map);
            let said = if let Some(store) = store {
                let said = keep(store, &map, self.find.saved.as_deref())?;
                self.find.saved = Some(Arc::clone(&map));
                said
            } else {
                "There is no data folder to save this in, so it lasts until the game is closed."
                    .to_string()
            };
            Ok((map, said))
        });
        let (map, said) = match made {
            Ok(made) => made,
            Err(why) => {
                self.find.asking = None;
                return Some(why);
            }
        };
        // They say so now, whatever they took back before.
        (self.find.refused).retain(|r| !map.parts().iter().any(|p| p.is_at(r)));
        self.map = Some(map);
        if let Some(next) = asking.after_yes() {
            asking.at = next;
            asking.saved = true;
        } else {
            self.find.asking = None;
            self.find.mark = None;
        }
        Some(format!("{said} Start a race to see your ghost."))
    }

    /// The clicks behind the question, if the game's map is no longer the one they were held
    /// against: another copy of the program has saved an answer meanwhile, and the game was
    /// loaded again. What to keep of the map was decided for the old one.
    fn marked_beside_another_map(&self) -> Option<Marking> {
        self.find.asking.as_ref()?.marked?;
        let mark = self.find.mark.as_ref()?;
        // One of the player's own has no parts to compare. Working the clicks out again says
        // what is to be said to it.
        let is_own = self.map.is_some() && self.found_map().is_none();
        let now = self.map.as_ref().map_or(&[][..], |m| m.parts());
        (is_own || now != mark.known).then(|| mark.marking.clone())?
    }

    /// The player says it is not.
    fn find_no(&mut self) -> Option<String> {
        let asking = self.find.asking.as_mut()?;
        if asking.marked.is_some() {
            self.find.asking = None;
            return Some(self.mark_one_more().to_string());
        }
        if let Some(next) = asking.after_no() {
            asking.at = next;
            return Some(String::new());
        }
        let saved = asking.saved;
        self.find.asking = None;
        Some(if saved {
            "That was all that was found.".to_string()
        } else {
            "Nobody else was found, so the ghost stays hidden. The race and its times work \
             as before."
                .to_string()
        })
    }

    /// What the clicks led to is not the character: ask about another frame.
    fn mark_one_more(&mut self) -> &'static str {
        let more = (self.find.mark.as_mut())
            .is_some_and(|mark| mark.marking.as_mut().is_some_and(Marking::ask_more));
        if let (true, Some(mark)) = (more, &mut self.find.mark) {
            mark.note = crate::t!(MarkOneMore);
            return "";
        }
        self.find.mark = None;
        crate::t!(MarkRefused)
    }

    /// Take what the player says to the frame on show. Returns what is left to do or to
    /// say.
    fn mark_answer(&mut self, req: MarkRequest) -> Marks {
        let Some(mark) = &mut self.find.mark else {
            return Marks::Ask;
        };
        // While the result is asked about, or something is worked out, no frame is on show.
        if self.find.asking.is_some() {
            return Marks::Ask;
        }
        let (Some(marking), None) = (&mut mark.marking, &mark.work) else {
            return Marks::Ask;
        };
        let answer = match req {
            MarkRequest::Here(x, y) => Answer::Here(x, y),
            MarkRequest::Absent => Answer::Absent,
            MarkRequest::Skip => Answer::Skipped,
            MarkRequest::Back => {
                marking.back();
                mark.note = "";
                return Marks::Ask;
            }
            MarkRequest::Start => return Marks::Ask,
        };
        match marking.answer(answer) {
            Err(why) => mark.note = why,
            Ok(Next::Ask) => mark.note = "",
            Ok(Next::Solve) => {
                // v3.8.3 — also if it cannot start: what was said is of the last frame.
                mark.note = "";
                return Marks::Solve(marking.clone());
            }
            Ok(Next::End) => {
                self.find.mark = None;
                return Marks::Say(crate::t!(MarkNoFrames));
            }
        }
        Marks::Ask
    }

    /// The recording has been played, or why not.
    fn mark_played(&mut self, played: Result<Played, String>) -> Option<String> {
        let mark = self.find.mark.as_mut()?;
        mark.work = None;
        match played.map(|p| Marking::new(Arc::new(p))) {
            Ok(Some(marking)) => {
                mark.marking = Some(marking);
                None
            }
            Ok(None) => {
                self.find.mark = None;
                Some(crate::t!(MarkNoFrames).to_string())
            }
            Err(why) => {
                self.find.mark = None;
                Some(why)
            }
        }
    }

    /// The clicks have been worked out. Returns what to say.
    fn mark_solved(&mut self, outcome: Result<Outcome, String>) -> Option<String> {
        let mark = self.find.mark.as_mut()?;
        mark.work = None;
        let marking = mark.marking.as_mut()?;
        let more = marking.can_ask_more();
        let (again, note) = match outcome {
            Ok(Outcome::Found(found)) => {
                let candidate = Candidate {
                    part: found.part,
                    round: 0,
                    pictures: found.pictures,
                };
                self.find.asking = Asking::new(vec![candidate]);
                if let Some(asking) = &mut self.find.asking {
                    asking.marked = Some(Marked {
                        shown: found.shown,
                        replaces: found.replaces,
                        more,
                    });
                }
                return Some(crate::t!(MarkResult).to_string());
            }
            Ok(Outcome::Undecided(n)) => (n, crate::t!(MarkUndecided)),
            Ok(Outcome::Doubtful(n)) => (n, crate::t!(MarkDoubtful)),
            Ok(done @ (Outcome::Nothing | Outcome::Full)) => {
                self.find.mark = None;
                let say = if done == Outcome::Full {
                    crate::t!(MarkFull)
                } else {
                    crate::t!(MarkNothing)
                };
                return Some(say.to_string());
            }
            Err(why) => {
                self.find.mark = None;
                return Some(why);
            }
        };
        if marking.ask_about(again) {
            mark.note = note;
            return None;
        }
        self.find.mark = None;
        Some(crate::t!(MarkNothing).to_string())
    }

    /// Take the answer back. Returns what to tell the player. `race` is the map of the
    /// race whose ghost was on, if it was a found one.
    fn find_not_me(&mut self, store: Option<&RaceStore>, race: Option<&GhostMap>) -> String {
        self.find.stop();
        let mine = self.found_map().cloned();
        let was_saved = self.find.saved.clone();
        for map in (mine.as_deref().into_iter().chain(race)).chain(was_saved.as_deref()) {
            for part in map.parts() {
                if !self.find.refused.iter().any(|r| r.is_at(part)) {
                    self.find.refused.push(part.clone());
                }
            }
        }
        // A map of the player's own, loaded since, stays.
        if mine.is_some() {
            self.map = None;
        }
        let dropped = match (store, &self.rom) {
            (Some(store), Some(rom)) => store.drop_found_map(rom, was_saved.as_deref()),
            _ => Ok(true),
        };
        // Not known to be gone: the button stays, to try again.
        if dropped.is_ok() {
            self.find.saved = None;
        }
        match dropped {
            // v3.8.3 — it was removed with this one.
            Ok(false) => "Your answer is taken back here. Another RustyNES has saved a newer \
                          one for this game, which stays; load the game again to use it."
                .to_string(),
            Ok(true) if race.is_some() => {
                "The ghost is hidden and your answer is taken back. Your run is not \
                                affected."
                    .to_string()
            }
            Ok(true) => "Your answer for this game is taken back.".to_string(),
            Err(e) => {
                let hidden = race.map_or("Your", |_| "The ghost is hidden, but your");
                format!(
                    "{hidden} saved answer could not be removed. Unless you press That's not me \
                     again and it can, it will be back when the game is next loaded: {e}"
                )
            }
        }
    }
}

/// What an answer to a frame leads to.
enum Marks {
    /// A frame is on show, this one or the next.
    Ask,
    /// The clicks are to be worked out.
    Solve(Marking),
    /// It is over.
    Say(&'static str),
}

impl MarkUi {
    /// What the window shows of it.
    fn view(&self) -> FindView {
        let marking = match (&self.work, &self.marking) {
            (Some(Work::Play(task)), _) => return FindView::Preparing(Some(task.progress())),
            (Some(Work::Solve(_)), _) | (None, None) => return FindView::Preparing(None),
            (None, Some(marking)) => marking,
        };
        let (frame, rgb) = marking.asked();
        FindView::Marking(MarkView {
            picture: Picture {
                frame,
                rgb: Arc::clone(rgb),
                outline: [0; 4],
            },
            clicks: marking.clicks(),
            note: self.note.to_string(),
            can_back: !marking.said().is_empty(),
        })
    }
}

/// The first of the runs on the disk that could be read and will `do_it`, or why the
/// first could not. With none that will do, the first that could be read: what it is used
/// for says why it does not.
fn first_that_loads<T>(
    kept: impl Iterator<Item = Result<T, String>>,
    will_do: impl Fn(&T) -> bool,
) -> Result<T, String> {
    let (mut why, mut read) = (None, None);
    for run in kept {
        match run {
            Ok(run) if will_do(&run) => return Ok(run),
            Ok(run) => _ = read.get_or_insert(run),
            Err(e) => _ = why.get_or_insert(e),
        }
    }
    if let Some(run) = read {
        return Ok(run);
    }
    Err(why.map_or_else(
        || NO_RECORDING.to_string(),
        |e| format!("No saved run of this game can be read: {e}"),
    ))
}

impl App {
    /// The recording to search: of the ghost that was not drawn, else of the last run, else
    /// the best one kept. v3.8.3: one too short to search only if there is no other; it hid
    /// a longer one behind it.
    fn find_recording(&self) -> Result<GhostRun, String> {
        let recent = {
            let emu = self.emu.lock();
            let ghost = emu.race.setup().and_then(|s| s.ghost.clone());
            let last = emu.race.last().map(crate::race::RaceResult::as_ghost);
            [ghost, last]
        };
        // From the disk, without the lock, and only as far as needed.
        let kept = self.race_ui.kept.iter().map(KeptRun::load);
        first_that_loads(recent.into_iter().flatten().map(Ok).chain(kept), |run| {
            crate::race::find::is_long_enough(&run.movie)
        })
    }

    /// Take the answer the player gave in the Ghost Race window, if there is one. Called
    /// where the queue of [`crate::after_ui`] is run, for the same reasons: in the turn it
    /// was given, before the game changes and before the program ends. A window of its
    /// own would otherwise have it wait for the main window's next redraw.
    pub(super) fn race_settle_answer(&mut self) {
        let answer = (self.debugger.as_mut()).and_then(|d| d.race_ui.take_find_answer());
        if let Some(answer) = answer {
            self.race_answer(answer);
            // What the window shows has changed. Not with a redraw of the main window alone:
            // one that is minimised or covered may get none.
            self.race_ui.view_due = None;
            self.find_wake()();
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.window.request_redraw();
            }
        }
    }

    /// Act on `answer`, unless another game runs than the one it is about.
    fn race_answer(&mut self, answer: FindRequest) {
        let runs = (self.emu.lock().nes.as_ref()).map(|n| *n.rom_sha256());
        if runs.is_some() && runs == self.race_ui.rom {
            self.handle_find_request(answer);
        }
    }

    /// Act on one request. It may write a file, and is never called from an interface
    /// pass or with the emulator lock held.
    pub(super) fn handle_find_request(&mut self, req: FindRequest) {
        crate::after_ui::not_in_a_pass("an answer about the player was acted on");
        let store = self.race_store();
        let say = match req {
            FindRequest::Start => self.find_start().err(),
            FindRequest::Cancel => {
                self.race_ui.find.stop();
                Some(String::new())
            }
            FindRequest::Yes => match self.race_ui.marked_beside_another_map() {
                Some(marking) => {
                    self.race_ui.find.asking = None;
                    let failed = self.mark_solve(marking).err();
                    if failed.is_some() {
                        self.race_ui.find.mark = None;
                    }
                    Some(failed.unwrap_or_else(|| crate::t!(MarkMapChanged).to_string()))
                }
                None => self.race_ui.find_yes(store.as_ref()),
            },
            FindRequest::No => self.race_ui.find_no(),
            FindRequest::Mark(MarkRequest::Start) => self.mark_start().err(),
            FindRequest::Mark(req) => match self.race_ui.mark_answer(req) {
                Marks::Ask => None,
                Marks::Solve(marking) => {
                    let failed = self.mark_solve(marking).err();
                    let mark = self.race_ui.find.mark.as_mut().filter(|_| failed.is_some());
                    if let Some(marking) = mark.and_then(|m| m.marking.as_mut()) {
                        // Its frame is still the one on show, to be answered again.
                        marking.back();
                    }
                    failed
                }
                Marks::Say(text) => Some(text.to_string()),
            },
            FindRequest::NotMe => {
                let race = self.emu.lock().race.found_ghost();
                if race.is_none() && !self.race_ui.has_answer() {
                    self.race_say("The ghost is not drawn from an answer of yours");
                    return;
                }
                // The ghost first: what follows writes to the disk.
                if race.is_some() {
                    self.race_change_picture(EmuCore::race_ghost_off);
                }
                Some(self.race_ui.find_not_me(store.as_ref(), race.as_deref()))
            }
        };
        match say {
            Some(text) if text.is_empty() => self.race_ui.message.clear(),
            Some(text) => self.race_say(text),
            None => {}
        }
    }

    /// The menu starts it too, and the window is where it goes on, or is going on already.
    fn find_open(&mut self) {
        if let Some(d) = self.debugger.as_mut() {
            d.open_panel(crate::debugger::ToolPanel::GhostRace);
        }
    }

    /// What the game's map says of the player already.
    ///
    /// # Errors
    ///
    /// The map is the player's own.
    fn find_known(&self) -> Result<Vec<Part>, String> {
        match &self.race_ui.map {
            None => Ok(Vec::new()),
            Some(map) if map.is_found() => Ok(map.parts().to_vec()),
            Some(_) => Err(crate::t!(MarkOwnMap).to_string()),
        }
    }

    /// For a thread to have the window look at what it has done.
    fn find_wake(&self) -> impl FnOnce() + Send + 'static {
        let proxy = self.event_proxy.clone();
        move || {
            if let Some(p) = proxy {
                let _ = p.send_event(AppEvent::RaceJobDone);
            }
        }
    }

    /// Have a recording played for the player to mark themselves in.
    fn mark_start(&mut self) -> Result<(), String> {
        self.find_open();
        if self.race_ui.find.mark.is_some() && self.race_ui.find.asking.is_none() {
            return Ok(());
        }
        self.find_known()?;
        let run = self.find_recording()?;
        let rom = self.rom_bytes.as_slice().into();
        let task = Task::to_mark(rom, run, self.find_wake())?;
        self.race_ui.find.stop();
        self.race_ui.find.mark = Some(MarkUi {
            work: Some(Work::Play(task)),
            ..MarkUi::default()
        });
        self.race_ui.message.clear();
        Ok(())
    }

    /// Have the clicks of `marking` worked out.
    fn mark_solve(&mut self, marking: Marking) -> Result<(), String> {
        let known = self.find_known()?;
        let beside = known.clone();
        let work = move |stop: &dyn Fn() -> bool| clicks::solve(&marking, &beside, stop);
        let task = Task::of(work, self.find_wake())?;
        if let Some(mark) = &mut self.race_ui.find.mark {
            mark.known = known;
            mark.work = Some(Work::Solve(task));
        }
        Ok(())
    }

    /// Once a redraw: a thread may be done with what the marking waits for.
    fn mark_collect(&mut self) {
        let work = (self.race_ui.find.mark.as_ref()).and_then(|m| m.work.as_ref());
        let say = match work {
            None => return,
            Some(Work::Play(task)) => match task.collect() {
                None => return,
                Some(played) => self.race_ui.mark_played(played),
            },
            Some(Work::Solve(task)) => match task.collect() {
                None => return,
                Some(outcome) => self.race_ui.mark_solved(outcome),
            },
        };
        self.race_ui.view_due = None;
        if let Some(say) = say {
            self.race_say(say);
        }
        if self.race_ui.find.asking.is_some() {
            // The status bar has it; in the window the question itself is there.
            self.race_ui.message.clear();
        }
    }

    fn find_start(&mut self) -> Result<(), String> {
        self.find_open();
        if self.race_ui.find.search.is_some() {
            return Ok(());
        }
        let known = self.find_known()?;
        let run = self.find_recording()?;
        let wake = self.find_wake();
        let rom = self.rom_bytes.as_slice().into();
        let refused = self.race_ui.find.refused.clone();
        let search = Finder::start(rom, run, known, refused, wake)?;
        self.race_ui.find.stop();
        self.race_ui.find.search = Some(search);
        self.race_ui.message.clear();
        Ok(())
    }

    /// Once a redraw: the search may be over.
    pub(super) fn find_collect(&mut self) {
        self.mark_collect();
        let search = self.race_ui.find.search.as_ref();
        let Some(answer) = search.and_then(Finder::collect) else {
            return;
        };
        self.race_ui.find.search = None;
        self.race_ui.view_due = None;
        let say = match answer {
            Err(why) => why,
            Ok(found) => {
                self.race_ui.find.asking = Asking::new(found);
                match (&self.race_ui.find.asking, &self.race_ui.map) {
                    (Some(_), _) => "Someone was found. Is it you? See the Ghost Race window.",
                    (None, None) => {
                        "Your character was not found in this recording. A longer one may help; \
                         some games cannot be read this way."
                    }
                    (None, Some(_)) => "No other character was found in this recording.",
                }
                .to_string()
            }
        };
        self.race_say(say);
        if self.race_ui.find.asking.is_some() {
            // The status bar has it; in the window the question itself is there.
            self.race_ui.message.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::player::{Axis, Kind, Mark, Source};

    const ROM: [u8; 32] = [7; 32];

    fn part(at: u16, tile: u8) -> Part {
        let axis = |at| Axis {
            source: Source::Byte(at),
            world: false,
            offset: 0,
        };
        let look = Kind { tile, palette: 0 };
        Part {
            x: axis(at),
            y: axis(at + 1),
            kinds: [(look, Mark::Certain)].into(),
        }
    }

    fn candidate(at: u16, round: usize) -> Candidate {
        Candidate {
            part: part(at, 1),
            round,
            pictures: Vec::new(),
        }
    }

    /// A game with no map whose search found two rivals and another part.
    fn asked() -> (tempfile::TempDir, RaceStore, RaceUi) {
        let dir = tempfile::tempdir().expect("a folder");
        let store = RaceStore::new(dir.path().to_path_buf());
        let mut ui = RaceUi::default();
        ui.rom = Some(ROM);
        let found = vec![candidate(0x10, 0), candidate(0x20, 0), candidate(0x30, 1)];
        ui.find.asking = Asking::new(found);
        (dir, store, ui)
    }

    fn saved(store: &RaceStore) -> Option<GhostMap> {
        store.map(&ROM).expect("readable")
    }

    fn asked_about(ui: &RaceUi) -> Option<(u16, bool, bool)> {
        let FindView::Asking { more, saved, .. } = ui.find_view(true) else {
            return None;
        };
        let asking = ui.find.asking.as_ref().expect("asking");
        let Source::Byte(at) = asking.candidates[asking.at].part.x.source else {
            panic!("a byte")
        };
        Some((at, more, saved))
    }

    /// The gate of ADR 0058: until the player says yes there is no map, on the disk or
    /// in use; and "no" to all of them leaves it so.
    #[test]
    fn nothing_is_used_or_saved_before_a_yes() {
        let (dir, store, mut ui) = asked();
        let nothing = |ui: &RaceUi| {
            assert!(ui.map.is_none() && saved(&store).is_none());
            assert_eq!(std::fs::read_dir(dir.path()).expect("there").count(), 0);
        };
        assert_eq!(asked_about(&ui), Some((0x10, true, false)));
        nothing(&ui);
        ui.find_no();
        assert_eq!(asked_about(&ui), Some((0x20, true, false)));
        nothing(&ui);
        ui.find_no();
        assert_eq!(asked_about(&ui), Some((0x30, false, false)));
        let said = ui.find_no().expect("said");
        assert!(said.contains("stays hidden"), "{said}");
        nothing(&ui);
        let offer = FindView::Offer {
            blocked: None,
            more: false,
        };
        assert_eq!(ui.find_view(true), offer);
        assert_eq!(ui.find_yes(Some(&store)), None, "nobody is asked about");
        ui.find.asking = Asking::new(vec![candidate(1, 0)]);
        ui.find.stop();
        nothing(&ui);
    }

    /// Yes saves, and goes on to another part of the game, past the rivals of this
    /// one. What is saved is what is used, now and when the game is loaded again.
    #[test]
    fn a_yes_is_kept_as_the_games_map() {
        let (_dir, store, mut ui) = asked();
        let said = ui.find_yes(Some(&store)).expect("said");
        assert!(
            said.contains("Saved") && said.contains("Start a race"),
            "{said}"
        );
        assert_eq!(asked_about(&ui), Some((0x30, false, true)));
        let map = saved(&store).expect("kept");
        assert!(map.is_found() && ui.map.as_deref() == Some(&map));
        assert_eq!(map.parts(), [part(0x10, 1)]);
        ui.find_yes(Some(&store));
        assert_eq!(asked_about(&ui), None);
        let both = [part(0x10, 1), part(0x30, 1)];
        assert_eq!(saved(&store).expect("kept").parts(), both);
        // Another character of the player's, later: the bytes are the same.
        ui.find.asking = Asking::new(vec![Candidate {
            part: part(0x10, 9),
            ..candidate(0, 0)
        }]);
        ui.find_yes(Some(&store));
        let map = saved(&store).expect("kept");
        assert_eq!((map.parts().len(), map.parts()[0].kinds.len()), (2, 2));
        assert_eq!(
            ui.find_view(true),
            FindView::Offer {
                blocked: None,
                more: true
            }
        );
    }

    /// A map the player installed is never written over, whether it was there before
    /// the search or put there during it; nor one of ours they have changed since.
    #[test]
    fn the_players_own_map_is_left_alone() {
        let (dir, store, mut ui) = asked();
        ui.find_yes(Some(&store));
        let folder = dir.path().join("ghost-maps");
        let name = std::fs::read_dir(&folder).expect("made").next();
        let path = name.expect("one").expect("readable").path();
        let ours = std::fs::read_to_string(&path).expect("text");
        let theirs = ours.replace("Your character", "Mine");
        assert_ne!(ours, theirs);
        std::fs::write(&path, &theirs).expect("written");
        let map = saved(&store).expect("kept");
        assert!(!map.is_found());

        let said = ui.find_yes(Some(&store)).expect("said");
        assert!(said.contains("could not be saved"), "{said}");
        assert_eq!(ui.map.as_ref().expect("as before").parts().len(), 1);
        assert_eq!(asked_about(&ui), None);
        let said = ui.find_not_me(Some(&store), None);
        assert!(said.contains("taken back"), "{said}");
        assert_eq!(std::fs::read_to_string(&path).expect("there"), theirs);
        ui.map = Some(Arc::new(map));
        assert_eq!(
            ui.find_view(true),
            FindView::OwnMap,
            "and is not searched for"
        );
    }

    /// "That's not me": the map goes from use and from the disk, and is not suggested
    /// again; the offer to look is back.
    #[test]
    fn an_answer_can_be_taken_back() {
        let (_dir, store, mut ui) = asked();
        ui.find_yes(Some(&store));
        let race = ui.map.clone().expect("found");
        ui.find_not_me(Some(&store), Some(&race));
        assert!(ui.map.is_none() && saved(&store).is_none());
        assert_eq!(ui.find.refused, [part(0x10, 1)], "once");
        assert!(matches!(
            ui.find_view(true),
            FindView::Offer { more: false, .. }
        ));
        // A race still runs on the answer after the player has loaded a map of their
        // own: the answer goes, their map stays.
        let own = "format = 1\nrom_sha256 = \"0707070707070707070707070707070707070707070707070707070707070707\"\n[sprites]\nslots = [4]\n";
        let own = GhostMap::parse_for(own, &ROM).expect("valid");
        ui.map = Some(Arc::new(own.clone()));
        ui.find_not_me(Some(&store), Some(&race));
        assert_eq!(ui.map.as_deref(), Some(&own));
    }

    /// An answer is about the game it was given in: after a change of game it neither
    /// saves a map nor removes the other game's.
    #[test]
    fn an_answer_is_not_for_the_next_game() {
        let (dir, store, ui) = asked();
        let mut app = App::new_native(None, crate::config::Config::default(), None, None);
        app.data_dir = Some(dir.path().to_path_buf());
        app.race_ui = ui;
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        rom.resize(16 + 0x4000 + 0x2000, 0);
        let nes = rustynes_core::Nes::from_rom(&rom).expect("loads");
        let sha = *nes.rom_sha256();
        app.emu.lock().nes = Some(nes);
        app.race_answer(FindRequest::Yes);
        assert_eq!((saved(&store), app.race_ui.map.is_none()), (None, true));
        assert!(app.race_ui.find.asking.is_some(), "it still is a question");
        app.race_ui.rom = Some(sha);
        app.race_answer(FindRequest::Yes);
        assert!(store.map(&sha).expect("readable").is_some());
        app.race_ui.rom = Some(ROM);
        app.race_answer(FindRequest::NotMe);
        assert!(store.map(&sha).expect("readable").is_some());
        app.race_ui.rom = Some(sha);
        app.race_answer(FindRequest::NotMe);
        assert_eq!(store.map(&sha), Ok(None));
    }

    /// Two windows on one data folder: loading the game again brings in what the other
    /// saved, as the message about it says, and leaves a map the player loaded alone.
    #[test]
    fn loading_the_game_again_reads_the_answer_again() {
        let (_dir, store, mut ui) = asked();
        let (_, _, mut other) = asked();
        ui.find_yes(Some(&store)).expect("said");
        let refused = other.find_yes(Some(&store)).expect("said");
        assert!(refused.contains("load the game again"), "{refused}");
        other.read_map(&store, &ROM);
        assert_eq!(other.map.as_deref(), saved(&store).as_ref());
        assert_eq!(other.find.saved, other.map);
        let found = vec![candidate(0x40, 0)];
        other.find.asking = Asking::new(found);
        other.find_yes(Some(&store)).expect("said");
        assert_eq!(
            other.map.as_deref(),
            saved(&store).as_ref(),
            "and it is kept"
        );

        let own = Arc::new(GhostMap::whole_screen());
        ui.map = Some(Arc::clone(&own));
        ui.read_map(&store, &ROM);
        assert_eq!(ui.map, Some(own));
        assert_eq!(ui.find.saved, other.find.saved);
        let known = other.find.saved.as_deref();
        assert_eq!(store.drop_found_map(&ROM, known), Ok(true));
        other.read_map(&store, &ROM);
        assert_eq!((other.map, other.find.saved), (None, None));
    }

    /// The player put a map of their own in the folder while a question was open, and
    /// loaded the game again: the question is over, as when they load one by hand.
    #[test]
    fn a_map_of_the_players_own_ends_the_question() {
        let (dir, store, mut ui) = asked();
        ui.read_map(&store, &ROM);
        assert!(ui.find.asking.is_some(), "nothing new");
        let text = GhostMap::of_player(ROM, vec![part(0x50, 1)])
            .to_toml()
            .expect("ours");
        let maps = dir.path().join("ghost-maps");
        std::fs::create_dir_all(&maps).expect("made");
        std::fs::write(maps.join(format!("{}.toml", hex::encode(ROM))), text).expect("written");
        ui.read_map(&store, &ROM);
        assert!(ui.map.as_ref().is_some_and(|m| !m.is_found()));
        assert!(ui.find.asking.is_none() && ui.find.search.is_none());
        assert!(!matches!(ui.find_view(true), FindView::Asking { .. }));
    }

    /// Runs that are there and cannot be read are not runs still to be recorded.
    #[test]
    fn a_run_that_cannot_be_read_says_so() {
        let read = |kept: &[Result<u8, &str>]| {
            first_that_loads(kept.iter().map(|k| k.map_err(String::from)), |k| *k > 5)
        };
        assert_eq!(read(&[]), Err(NO_RECORDING.to_string()));
        assert_eq!(read(&[Err("damaged"), Ok(7), Ok(8)]), Ok(7));
        assert_eq!(
            read(&[Err("damaged"), Err("too new")]),
            Err("No saved run of this game can be read: damaged".to_string())
        );
        // Too short to be of use, unless there is nothing else.
        assert_eq!(read(&[Ok(3), Err("damaged"), Ok(6)]), Ok(6));
        assert_eq!(read(&[Err("damaged"), Ok(3), Ok(4)]), Ok(3));
    }

    /// v3.8.3 — "That's not me" in one window does not remove what another has saved since.
    #[test]
    fn a_no_does_not_remove_a_newer_answer() {
        let (_dir, store, mut ui) = asked();
        let (_, _, mut other) = asked();
        ui.find_yes(Some(&store)).expect("said");
        other.read_map(&store, &ROM);
        other.find.asking = Asking::new(vec![candidate(0x40, 0)]);
        other.find_yes(Some(&store)).expect("said");
        let newer = saved(&store);
        assert_ne!(newer.as_ref(), ui.map.as_deref());
        let said = ui.find_not_me(Some(&store), None);
        assert!(said.contains("newer"), "{said}");
        assert_eq!(saved(&store), newer);
        assert!(ui.map.is_none() && !ui.has_answer(), "gone here");
    }

    #[test]
    fn with_no_recording_the_offer_says_what_to_do() {
        let ui = RaceUi::default();
        let FindView::Offer { blocked, more } = ui.find_view(false) else {
            panic!("offered")
        };
        assert_eq!((blocked, more), (Some(NO_RECORDING), false));
    }

    #[test]
    fn with_no_data_folder_an_answer_lasts_for_the_session() {
        let (_dir, _store, mut ui) = asked();
        let said = ui.find_yes(None).expect("said");
        assert!(said.contains("until the game is closed"), "{said}");
        assert!(ui.map.is_some());
        assert!(ui.find_not_me(None, None).contains("taken back"));
        assert!(ui.map.is_none());
    }

    /// After a race with a found ghost the player loads a map of their own. The answer is
    /// still on the disk, and can still be taken back; their map stays in use.
    #[test]
    fn an_answer_behind_a_loaded_map_can_be_taken_back() {
        let (_dir, store, mut ui) = asked();
        ui.find_yes(Some(&store));
        ui.find.stop();
        let own = Arc::new(GhostMap::whole_screen());
        ui.map = Some(Arc::clone(&own));
        assert!(ui.has_answer() && ui.found_map().is_none());
        let said = ui.find_not_me(Some(&store), None);
        assert!(!said.contains("hidden"), "their ghost is on: {said}");
        assert!(!ui.has_answer() && saved(&store).is_none());
        assert_eq!(ui.map, Some(own));
        assert_eq!(ui.find.refused, [part(0x10, 1)]);
    }

    /// An answer that cannot be removed is out of use, and the button stays until it can.
    #[cfg(unix)]
    #[test]
    fn taking_back_can_be_tried_again() {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, store, mut ui) = asked();
        ui.find_yes(Some(&store));
        let folder = dir.path().join("ghost-maps");
        let mode = |m| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m));
        mode(0o500).expect("made read-only");
        let is_root = std::fs::write(folder.join("probe"), b"").is_ok();
        let race = ui.map.clone().expect("found");
        let said = ui.find_not_me(Some(&store), Some(&race));
        let again = ui.find_not_me(Some(&store), None);
        mode(0o700).expect("made writable");
        if is_root {
            return;
        }
        assert!(said.contains("ghost is hidden, but your saved"), "{said}");
        assert!(again.starts_with("Your saved answer could not"), "{again}");
        assert!(ui.map.is_none() && ui.has_answer());
        ui.find_not_me(Some(&store), None);
        assert!(!ui.has_answer() && saved(&store).is_none());
        // And another answer may take its place.
        ui.find.asking = Asking::new(vec![candidate(0x40, 0)]);
        assert!(ui.find_yes(Some(&store)).expect("said").contains("Saved"));
    }

    /// From the window to the disk: whoever is outlined when the player says yes is the
    /// one that is saved, whatever they said before, in the first question, after a
    /// "no", after a "yes", in a later search, and in a window popped out.
    #[test]
    fn a_yes_saves_the_one_outlined() {
        use crate::debugger::find_view::headless::Window;
        use crate::race::find::Picture;
        const YES: usize = 1;
        const NO: usize = 2;
        let frames: Vec<Arc<[u8]>> = (0..4u8).map(|i| vec![i; 256 * 240 * 3].into()).collect();
        // Each is outlined at the X its RAM address says, in the same four frames.
        let candidate = |at: u16, round| {
            let left = i32::from(at);
            let picture = |(i, rgb): (usize, &Arc<[u8]>)| Picture {
                frame: i * 60,
                rgb: Arc::clone(rgb),
                outline: [left, 100, left + 16, 116],
            };
            Candidate {
                pictures: frames.iter().enumerate().map(picture).collect(),
                ..candidate(at, round)
            }
        };
        let at = |p: &Part| match p.x.source {
            Source::Byte(at) => i32::from(at),
            _ => panic!("a byte"),
        };
        for popped_out in [false, true] {
            let (_dir, store, mut ui) = asked();
            let mut window = Window::default();
            let mut confirmed = Vec::new();
            for (found, answers) in [
                (
                    vec![(20, 0), (50, 0), (90, 1), (130, 1)],
                    &[NO, YES, NO, YES][..],
                ),
                (vec![(160, 0), (200, 0)], &[NO, YES]),
            ] {
                let found = found.into_iter().map(|(at, round)| candidate(at, round));
                ui.find.asking = Asking::new(found.collect());
                for &answer in answers {
                    if popped_out {
                        window.ctx = egui::Context::default();
                    }
                    let (asked, shown) = window.answer(&ui.find_view(true), answer);
                    assert_eq!(shown.len(), 4);
                    match (answer, asked) {
                        (YES, Some(FindRequest::Yes)) => {
                            confirmed.push(shown[0][0]);
                            ui.find_yes(Some(&store)).expect("said");
                        }
                        (NO, Some(FindRequest::No)) => {
                            ui.find_no().expect("said");
                        }
                        other => panic!("{other:?}"),
                    }
                }
            }
            let map = saved(&store).expect("kept");
            let kept: Vec<i32> = map.parts().iter().map(at).collect();
            assert_eq!(kept, confirmed, "popped out: {popped_out}");
            assert_eq!(kept, [50, 130, 200]);
        }
    }

    /// The demo, an `App` that runs it with no window, and fifteen seconds of it recorded.
    fn recorded() -> (tempfile::TempDir, App) {
        use rustynes_core::Buttons;
        let demo = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/roms/ghost/ghost_demo.nes"
        );
        let rom = std::fs::read(demo).expect("committed");
        let dir = tempfile::tempdir().expect("a folder");
        // Whatever the picture on the screen is made to look like, a frame that is clicked
        // is the console's own.
        let mut config = crate::config::Config::default();
        config.ui.pixel_aspect_correction = !config.ui.pixel_aspect_correction;
        config.graphics.hide_overscan = !config.graphics.hide_overscan;
        let mut app = App::new_native(None, config, None, None);
        app.data_dir = Some(dir.path().to_path_buf());
        app.rom_bytes = rom;
        let nes = rustynes_core::Nes::from_rom(&app.rom_bytes).expect("loads");
        app.emu.lock().set_nes(nes);
        app.handle_race_request(crate::debugger::race_panel::RaceRequest::Record);
        let mut inputs = app.frame_inputs();
        {
            let mut emu = app.emu.lock();
            assert!(emu.race.is_active());
            emu.finish_getting_ready();
            for f in 0..900 {
                inputs.buttons[0] = match f / 40 % 9 {
                    0 | 1 | 5 => Buttons::RIGHT | Buttons::A,
                    2 => Buttons::DOWN | Buttons::A,
                    3 => Buttons::RIGHT | Buttons::UP,
                    4 => Buttons::LEFT | Buttons::A,
                    6 => Buttons::UP | Buttons::A,
                    7 => Buttons::LEFT | Buttons::DOWN | Buttons::A,
                    _ => Buttons::empty(),
                };
                emu.latch(&inputs);
                let mut sinks = crate::emu::FrameSinks {
                    audio: None,
                    #[cfg(feature = "retroachievements")]
                    ra: None,
                };
                emu.produce_one_frame(&inputs, &mut sinks);
            }
            emu.race_end();
            assert!(emu.race.last().is_some());
        }
        (dir, app)
    }

    /// Wait for the thread that works for the window, as the window does.
    fn until(app: &mut App, there: impl Fn(&FindView) -> bool) -> FindView {
        loop {
            app.find_collect();
            let view = app.race_ui.find_view(true);
            if there(&view) {
                return view;
            }
            assert!(
                matches!(view, FindView::Preparing(_)),
                "{view:?} {}",
                app.race_ui.message
            );
            std::thread::yield_now();
        }
    }

    /// Where the demo draws its player: tile 1 of its sprites, in the frame on show.
    fn player_in(app: &App) -> (u8, u8) {
        let marking = app
            .race_ui
            .find
            .mark
            .as_ref()
            .and_then(|m| m.marking.as_ref());
        let marking = marking.expect("a frame is on show");
        let played = marking.played();
        let shot = &played.play.shots[marking.asked().0 - played.from];
        let first = shot.sprites.iter().find(|s| s.tile == 1).expect("there");
        (first.x + 8, first.y + 8)
    }

    fn mark(app: &mut App, req: MarkRequest) {
        app.handle_find_request(FindRequest::Mark(req));
    }

    /// From the button to the map on the disk, by the requests the window makes: a skipped
    /// frame, an answer taken back, a click beside anybody, and at the end the ghost of the
    /// recording drawn by the map.
    #[test]
    fn the_character_is_marked_and_kept() {
        let (_dir, mut app) = recorded();
        let store = app.race_store().expect("a folder");
        mark(&mut app, MarkRequest::Start);
        let is_marking = |v: &FindView| matches!(v, FindView::Marking(_));
        let FindView::Marking(first) = until(&mut app, is_marking) else {
            unreachable!()
        };
        assert_eq!((first.clicks.0, first.can_back), (0, false));
        // The picture is the console's own, whatever the settings are.
        let recording = app.find_recording().expect("the run");
        let mut nes = crate::hdpack_off::console(rustynes_core::Nes::from_rom(&app.rom_bytes))
            .expect("a console");
        recording.movie.seek_to_start(&mut nes).expect("starts");
        for input in &recording.movie.frames[..=first.picture.frame] {
            input.apply_to(&mut nes);
            nes.run_frame();
        }
        let own: Vec<u8> = (nes.framebuffer().chunks(4))
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        assert!(own[..] == first.picture.rgb[..], "not printed: it is long");

        mark(&mut app, MarkRequest::Skip);
        mark(&mut app, MarkRequest::Here(0, 0));
        let FindView::Marking(view) = app.race_ui.find_view(true) else {
            panic!("still asked")
        };
        assert_eq!(view.note, crate::t!(MarkNoSprite));
        let (x, y) = player_in(&app);
        mark(&mut app, MarkRequest::Here(x, y));
        let FindView::Marking(view) = app.race_ui.find_view(true) else {
            panic!("the next one")
        };
        assert_eq!((view.clicks.0, view.can_back), (1, true));
        assert_eq!(view.note, "");
        mark(&mut app, MarkRequest::Back);
        let asked = loop {
            let view = until(&mut app, |v| !matches!(v, FindView::Preparing(_)));
            if !is_marking(&view) {
                break view;
            }
            let (x, y) = player_in(&app);
            mark(&mut app, MarkRequest::Here(x + 3, y - 2));
        };
        let FindView::Asking { marked, .. } = asked else {
            panic!("{asked:?} {}", app.race_ui.message)
        };
        assert!(marked.is_some_and(|m| m.shown >= 98 && !m.replaces));
        assert!(app.race_ui.map.is_none(), "nothing before a yes");
        let sha = app.race_ui.rom.expect("a game");
        assert_eq!(store.map(&sha), Ok(None));
        app.handle_find_request(FindRequest::Yes);
        assert_eq!(app.race_ui.find_view(true), {
            FindView::Offer {
                blocked: None,
                more: true,
            }
        });
        let kept = store.map(&sha).expect("readable").expect("kept");
        assert!(kept.is_found() && app.race_ui.map.as_deref() == Some(&kept));
        // It is taken back like any other answer.
        app.handle_find_request(FindRequest::NotMe);
        assert_eq!(store.map(&sha), Ok(None));
    }

    /// Cancel, at every step: the window is as it was before, the thread stops, and nothing
    /// is kept.
    #[test]
    fn marking_can_be_given_up_at_every_step() {
        let (dir, mut app) = recorded();
        let offer = app.race_ui.find_view(true);
        for steps in 0..3 {
            mark(&mut app, MarkRequest::Start);
            assert!(matches!(
                app.race_ui.find_view(true),
                FindView::Preparing(Some(_))
            ));
            if steps > 0 {
                until(&mut app, |v| matches!(v, FindView::Marking(_)));
            }
            while steps > 1 && matches!(app.race_ui.find_view(true), FindView::Marking(_)) {
                let (x, y) = player_in(&app);
                mark(&mut app, MarkRequest::Here(x, y));
            }
            app.handle_find_request(FindRequest::Cancel);
            assert_eq!(app.race_ui.find_view(true), offer, "after {steps}");
            app.find_collect();
            assert!(app.race_ui.find.mark.is_none() && app.race_ui.map.is_none());
        }
        assert!(!dir.path().join("ghost-maps").exists());
    }

    /// With a ghost map of their own nothing is marked, and the window says what to do.
    #[test]
    fn a_map_of_the_players_own_is_not_marked_over() {
        let mut app = App::new_native(None, crate::config::Config::default(), None, None);
        app.race_ui.map = Some(Arc::new(GhostMap::whole_screen()));
        assert_eq!(app.race_ui.find_view(true), FindView::OwnMap);
        let why = app.mark_start().expect_err("refused");
        assert!(why.contains(crate::t!(RaceMapRemove)), "{why}");
        assert!(app.race_ui.find.mark.is_none());
    }

    /// "No, mark another frame" goes on from the clicks there are; and a "yes" in place of
    /// an answer they contradict leaves only the new one.
    #[test]
    fn what_the_clicks_led_to_can_be_refused_or_take_the_place_of_an_answer() {
        let (_dir, store, mut ui) = asked();
        ui.find_yes(Some(&store)).expect("said");
        assert_eq!(saved(&store).expect("kept").parts(), [part(0x10, 1)]);
        let from_clicks = |replaces| {
            let mut asking = Asking::new(vec![candidate(0x40, 0)]).expect("one");
            asking.marked = Some(Marked {
                shown: 90,
                replaces,
                more: true,
            });
            Some(asking)
        };
        ui.find.asking = from_clicks(false);
        // With no marking under it there is no frame left to ask about.
        assert_eq!(ui.find_no().as_deref(), Some(crate::t!(MarkRefused)));
        assert!(ui.find.asking.is_none());
        ui.find.asking = from_clicks(true);
        ui.find.refused = vec![part(0x40, 1)];
        ui.find_yes(Some(&store)).expect("said");
        assert_eq!(saved(&store).expect("kept").parts(), [part(0x40, 1)]);
        assert!(ui.find.refused.is_empty(), "they say so now");
        ui.find.asking = from_clicks(false);
        if let Some(asking) = &mut ui.find.asking {
            asking.candidates = vec![candidate(0x50, 0)];
        }
        ui.find_yes(Some(&store)).expect("said");
        assert_eq!(saved(&store).expect("kept").parts().len(), 2);
    }

    /// The clicks could not be worked out: the last one is asked for again, and is not there
    /// twice.
    #[test]
    fn a_click_that_led_to_nothing_is_not_kept_twice() {
        let (_dir, mut app) = recorded();
        mark(&mut app, MarkRequest::Start);
        until(&mut app, |v| matches!(v, FindView::Marking(_)));
        for _ in 0..3 {
            let (x, y) = player_in(&app);
            mark(&mut app, MarkRequest::Here(x, y));
        }
        // Whatever keeps the thread from starting: here a map of the player's own.
        app.race_ui.map = Some(Arc::new(GhostMap::whole_screen()));
        for _ in 0..2 {
            let (x, y) = player_in(&app);
            mark(&mut app, MarkRequest::Here(x, y));
            assert!(!app.race_ui.message.is_empty(), "it is said");
            let marking = app
                .race_ui
                .find
                .mark
                .as_ref()
                .and_then(|m| m.marking.as_ref());
            assert_eq!(marking.expect("still asked").clicks().0, 3);
        }
    }

    /// Another copy of the program has saved an answer since the clicks were worked out, and
    /// the game was loaded again: what was decided about the old one is not done to the new
    /// one. The clicks are worked out again.
    #[test]
    fn a_yes_is_about_the_answer_the_clicks_were_held_against() {
        let (_dir, mut app) = recorded();
        let store = app.race_store().expect("a folder");
        mark(&mut app, MarkRequest::Start);
        let asked = loop {
            let view = until(&mut app, |v| !matches!(v, FindView::Preparing(_)));
            if !matches!(view, FindView::Marking(_)) {
                break view;
            }
            let (x, y) = player_in(&app);
            mark(&mut app, MarkRequest::Here(x, y));
        };
        assert!(matches!(asked, FindView::Asking { .. }), "{asked:?}");
        let sha = app.race_ui.rom.expect("a game");
        let other = GhostMap::of_player(sha, vec![part(0x300, 9)]);
        store
            .keep_found_map(&other, None)
            .expect("the other window");
        app.race_ui.reread_map(&store, &sha);
        app.handle_find_request(FindRequest::Yes);
        assert_eq!(store.map(&sha), Ok(Some(other)), "not yet");
        let again = until(&mut app, |v| !matches!(v, FindView::Preparing(_)));
        assert!(matches!(again, FindView::Asking { .. }), "{again:?}");
        // A map of the player's own has no parts, and so differs from none by them.
        let (map, known) = (app.race_ui.map.take(), {
            let mark = app.race_ui.find.mark.as_mut().expect("still there");
            std::mem::take(&mut mark.known)
        });
        app.race_ui.map = Some(Arc::new(GhostMap::whole_screen()));
        assert!(app.race_ui.marked_beside_another_map().is_some());
        app.race_ui.map = map;
        app.race_ui.find.mark.as_mut().expect("still there").known = known;
        app.handle_find_request(FindRequest::Yes);
        let kept = store.map(&sha).expect("readable").expect("kept");
        assert_eq!(
            kept.parts().len(),
            2,
            "beside the new one, which it does not contradict"
        );
    }

    /// While the result is asked about no frame is on show, and an answer to one changes
    /// nothing. And the result says whether a no has another frame to go on with.
    #[test]
    fn a_result_is_not_a_frame_and_says_if_there_is_another() {
        let (_dir, mut app) = recorded();
        mark(&mut app, MarkRequest::Start);
        until(&mut app, |v| matches!(v, FindView::Marking(_)));
        let found = || {
            Ok(Outcome::Found(clicks::Solution {
                part: part(0x40, 1),
                pictures: Vec::new(),
                shown: 50,
                replaces: false,
            }))
        };
        let ui = &mut app.race_ui;
        let more = |ui: &RaceUi| {
            ui.find
                .asking
                .as_ref()
                .and_then(|a| a.marked)
                .map(|m| m.more)
        };
        ui.mark_solved(found()).expect("said");
        assert_eq!(more(ui), Some(true));
        assert!(matches!(ui.mark_answer(MarkRequest::Skip), Marks::Ask));
        let marking = |ui: &mut RaceUi| ui.find.mark.as_mut().and_then(|m| m.marking.take());
        let mut asked = marking(ui).expect("still there");
        assert!(asked.said().is_empty(), "the frame was not on show");
        // As many as there may be.
        while asked.ask_about(1) {}
        ui.find.mark.as_mut().expect("still there").marking = Some(asked);
        ui.mark_solved(found()).expect("said");
        assert_eq!(more(ui), Some(false));
        assert_eq!(ui.find_no().as_deref(), Some(crate::t!(MarkRefused)));
        assert!(ui.find.mark.is_none());
    }
}
