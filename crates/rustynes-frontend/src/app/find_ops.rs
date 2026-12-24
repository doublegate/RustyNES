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
use crate::debugger::find_view::{FindRequest, FindView};
use crate::emu::EmuCore;
use crate::race::GhostRun;
use crate::race::find::{Candidate, Finder};
use crate::race::map::GhostMap;
use crate::race::player::{self, Part};
use crate::race::store::RaceStore;

/// Why a search cannot start: there is nothing to search.
const NO_RECORDING: &str = "Record a run of this game first, and end it.";

/// The questions left to ask.
struct Asking {
    candidates: Vec<Candidate>,
    /// Which one the player is asked about.
    at: usize,
    /// One has been confirmed.
    saved: bool,
}

impl Asking {
    fn new(candidates: Vec<Candidate>) -> Option<Self> {
        (!candidates.is_empty()).then_some(Self {
            candidates,
            at: 0,
            saved: false,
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

/// The search, or the question it led to. All of it belongs to one game.
#[derive(Default)]
pub(super) struct FindUi {
    search: Option<Finder>,
    asking: Option<Asking>,
    /// What the player took back with "That's not me", not to be suggested again
    /// while the game is loaded.
    refused: Vec<Part>,
}

impl FindUi {
    /// Forget a search or a question: the player has brought a map.
    pub(super) fn stop(&mut self) {
        self.search = None;
        self.asking = None;
    }
}

/// `map` with `part` in it as well: a new one for a game that has none.
fn with_part(map: Option<&GhostMap>, rom: [u8; 32], part: &Part) -> Result<GhostMap, String> {
    let mut parts = map.map_or_else(Vec::new, |m| m.parts().to_vec());
    player::add(&mut parts, part)?;
    Ok(GhostMap::of_player(rom, parts))
}

/// Keep `map`, and say what became of it. An error is a map that must not be used.
fn keep(store: Option<&RaceStore>, map: &GhostMap) -> Result<&'static str, String> {
    let Some(store) = store else {
        return Ok(
            "There is no data folder to save this in, so it lasts until the game is closed.",
        );
    };
    store
        .keep_found_map(map)
        .map(|()| "Saved for this game.")
        .map_err(|e| format!("Your answer could not be saved: {e}"))
}

impl RaceUi {
    /// The map in use, if `RustyNES` made it from an answer.
    fn found_map(&self) -> Option<&Arc<GhostMap>> {
        self.map.as_ref().filter(|m| m.is_found())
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
            };
        }
        if self.map.is_some() && self.found_map().is_none() {
            return FindView::Hidden;
        }
        FindView::Offer {
            blocked: (!recorded).then_some(NO_RECORDING),
            more: self.map.is_some(),
        }
    }

    /// The player says the one they are asked about is them. Returns what to tell them.
    fn find_yes(&mut self, store: Option<&RaceStore>) -> Option<String> {
        let (asking, rom) = (self.find.asking.as_mut()?, self.rom?);
        let base = self.map.as_ref().filter(|m| m.is_found());
        let made = with_part(
            base.map(Arc::as_ref),
            rom,
            &asking.candidates[asking.at].part,
        )
        .and_then(|map| keep(store, &map).map(|said| (map, said)));
        let (map, said) = match made {
            Ok(made) => made,
            Err(why) => {
                self.find.asking = None;
                return Some(why);
            }
        };
        self.map = Some(Arc::new(map));
        if let Some(next) = asking.after_yes() {
            asking.at = next;
            asking.saved = true;
        } else {
            self.find.asking = None;
        }
        Some(format!("{said} Start a race to see your ghost."))
    }

    /// The player says it is not.
    fn find_no(&mut self) -> Option<String> {
        let asking = self.find.asking.as_mut()?;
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

    /// Take the answer back. Returns what to tell the player. `race` is the map of the
    /// race whose ghost was on, if it was a found one.
    fn find_not_me(&mut self, store: Option<&RaceStore>, race: Option<&GhostMap>) -> String {
        self.find.stop();
        let mine = self.found_map().cloned();
        for map in mine.as_deref().into_iter().chain(race) {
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
            (Some(store), Some(rom)) => store.drop_found_map(rom),
            _ => Ok(()),
        };
        match dropped {
            Ok(()) => "The ghost is hidden and your answer is taken back. Your run is not \
                       affected."
                .to_string(),
            Err(e) => format!(
                "The ghost is hidden, but the saved answer could not be removed, and will be \
                 back when the game is next loaded: {e}"
            ),
        }
    }
}

impl App {
    /// The recording to search: of the ghost that was not drawn, else of the last run.
    fn find_recording(&self) -> Option<GhostRun> {
        let recent = {
            let emu = self.emu.lock();
            let ghost = emu.race.setup().and_then(|s| s.ghost.clone());
            ghost.or_else(|| emu.race.last().map(crate::race::RaceResult::as_ghost))
        };
        // From the disk, without the lock.
        recent.or_else(|| self.race_ui.kept.iter().find_map(|k| k.load().ok()))
    }

    /// Act on one request.
    pub(super) fn handle_find_request(&mut self, req: FindRequest) {
        let store = self.race_store();
        let say = match req {
            FindRequest::Start => self.find_start().err(),
            FindRequest::Cancel => {
                self.race_ui.find.stop();
                Some(String::new())
            }
            FindRequest::Yes => self.race_ui.find_yes(store.as_ref()),
            FindRequest::No => self.race_ui.find_no(),
            FindRequest::NotMe => {
                let race = {
                    let emu = self.emu.lock();
                    let drawn = emu.race.is_active().then(|| emu.race.setup()).flatten();
                    drawn.map(|s| Arc::clone(&s.map)).filter(|m| m.is_found())
                };
                if race.is_none() && self.race_ui.found_map().is_none() {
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

    fn find_start(&mut self) -> Result<(), String> {
        if self.race_ui.find.search.is_some() {
            return Ok(());
        }
        let known = match &self.race_ui.map {
            None => Vec::new(),
            Some(map) if map.is_found() => map.parts().to_vec(),
            Some(_) => return Err("This game has a ghost map of your own already".to_string()),
        };
        let run = self.find_recording().ok_or(NO_RECORDING)?;
        let proxy = self.event_proxy.clone();
        let wake = move || {
            if let Some(p) = proxy {
                let _ = p.send_event(AppEvent::RaceJobDone);
            }
        };
        let rom = self.rom_bytes.as_slice().into();
        let refused = self.race_ui.find.refused.clone();
        self.race_ui.find.asking = None;
        self.race_ui.find.search = Some(Finder::start(rom, run, known, refused, wake)?);
        self.race_ui.message.clear();
        // The menu starts it too, and this is where it goes on.
        if let Some(d) = self.debugger.as_mut() {
            d.open_panel(crate::debugger::ToolPanel::GhostRace);
        }
        Ok(())
    }

    /// Once a redraw: the search may be over.
    pub(super) fn find_collect(&mut self) {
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
            FindView::Hidden,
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
}
