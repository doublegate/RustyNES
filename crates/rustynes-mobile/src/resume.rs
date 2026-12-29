// SPDX-License-Identifier: GPL-3.0-or-later
//! The automatic state: "resume where I left off" (v3.8.3).
//!
//! An app writes a save state when it goes to the background and loads it when the
//! game is opened again. Such a state holds the cartridge's battery RAM, or the disk,
//! as well as the machine, so it is a second copy of the player's in-game save, and it
//! can be the wrong one:
//!
//! - it is from BEFORE the save on file: the player came back, saved in the game, and
//!   closed it without the app going to the background again;
//! - it is not the player's at all: it was taken while a movie or a netplay session had
//!   the console, with the session's empty RAM in it.
//!
//! Loaded over the save, it looks like a change the game has just made, and a second
//! later the app writes it to the file. Both hosts would have to know all that, so the
//! rule is here: [`NesController::auto_state`] gives no state that is not the player's,
//! and [`NesController::resume_auto_state`] takes none that would replace a save on file.
//!
//! What decides is the content and not a time: a state follows from the save on file
//! exactly when it holds the same save. That also covers a state that came from another
//! device, one that an earlier version wrote, and a clock that was changed.

use super::{MobileError, NesController, hardcore_active, timeline_refusal, with_cabinet};
use rustynes_core::Nes;

/// What became of an automatic state.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResumeOutcome {
    /// The game goes on from it.
    Resumed,
    /// It holds another save than the file does, so it was not loaded. The game starts
    /// from its save, as it was before the call.
    SaveIsNewer,
}

/// An automatic state, with the battery RAM that is in it.
#[derive(uniffi::Record, Clone, Debug)]
pub struct AutoState {
    /// The state, for [`NesController::resume_auto_state`].
    pub state: Vec<u8>,
    /// The battery RAM of the same moment, as [`NesController::battery_ram`] gives it:
    /// empty without a battery. Write the save file from THIS. A game that changes its
    /// battery RAM all the time has other bytes by the next call, and the state would
    /// then not be the save's.
    pub battery: Vec<u8>,
}

/// The save that `nes` holds: its battery RAM and its disk, as far as it has them.
fn save_in(nes: &Nes) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    (
        nes.has_battery().then(|| nes.save_data().to_vec()),
        (nes.disk_side_count() != 0).then(|| nes.disk_image_bytes()),
    )
}

#[uniffi::export]
impl NesController {
    /// The state to keep for the next time this game is opened, or `None` when the one
    /// that is kept already must stay.
    ///
    /// `None` while a movie or a netplay session runs, and after one until the player
    /// has their own save back (a power cycle): until then the console holds the
    /// session's. `None` as well for a machine that an internal error has stopped.
    pub fn auto_state(&self) -> Option<AutoState> {
        let mut g = self.lock();
        let held = g.battery_held.is_some() || g.disk_held.is_some();
        if g.frozen || held || timeline_refusal(&g).is_some() {
            return None;
        }
        let battery = Self::held_battery(&g).unwrap_or_default();
        let state = with_cabinet(&mut g, |cab| cab.snapshot()).unwrap_or_else(|| g.nes.snapshot());
        drop(g);
        Some(AutoState { state, battery })
    }

    /// Go on from `state`, right after the game was opened and its save on file loaded.
    ///
    /// `save_on_file`: there is a save on file, which this console holds now. A state
    /// with another save is then not loaded ([`ResumeOutcome::SaveIsNewer`]). Without
    /// one there is nothing that the state could replace.
    ///
    /// # Errors
    /// As [`Self::load_state`]. The console is then as it was.
    pub fn resume_auto_state(
        &self,
        state: Vec<u8>,
        save_on_file: bool,
    ) -> Result<ResumeOutcome, MobileError> {
        let refused = |reason: String| MobileError::SaveState { reason };
        let mut g = self.lock();
        if hardcore_active(&g) {
            drop(g);
            return Err(MobileError::HardcoreBlocked);
        }
        if let Some(why) = timeline_refusal(&g) {
            drop(g);
            return Err(refused(format!("state load refused: {why}")));
        }
        // A cabinet's boards have no battery and no disk.
        if let Some(loaded) = with_cabinet(&mut g, |cab| cab.restore(&state)) {
            drop(g);
            return loaded
                .map(|()| ResumeOutcome::Resumed)
                .map_err(|e| refused(e.to_string()));
        }
        let (on_file, before, powered_on) = (save_in(&g.nes), g.nes.snapshot(), g.power_on);
        let mut outcome = g
            .nes
            .restore(&state)
            .map(|()| ResumeOutcome::Resumed)
            .map_err(|e| refused(e.to_string()));
        if outcome.is_ok() && save_on_file && save_in(&g.nes) != on_file {
            outcome = g
                .nes
                .restore(&before)
                .map(|()| ResumeOutcome::SaveIsNewer)
                .map_err(|e| refused(e.to_string()));
            // The restores moved the timeline on, and nobody has played the game yet.
            g.power_on = powered_on.map(|_| super::moment(&g.nes));
        }
        drop(g);
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_SAMPLE_RATE;
    use crate::tests::{battery_nrom, disk_writing_game, put_other_disk_in, synthetic_fds_disk};
    use std::sync::Arc;

    const AT: usize = 0x10; // `battery_nrom` never writes $6010

    /// A battery game with `mark` in its save, and what a host puts on file.
    fn game(mark: u8) -> (Arc<NesController>, Vec<u8>) {
        let ctrl = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        let mut save = ctrl.battery_ram();
        save[AT] = mark;
        ctrl.load_battery_ram(save.clone()).expect("the save");
        (ctrl, save)
    }

    /// What the Android app does when a game is opened, and a second later.
    fn opened_again(file: &[u8], auto: Vec<u8>) -> (ResumeOutcome, Vec<u8>) {
        let ctrl = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.load_battery_ram(file.to_vec()).expect("the file");
        let outcome = ctrl.resume_auto_state(auto, true).expect("an answer");
        ctrl.step_frame();
        (outcome, ctrl.battery_ram())
    }

    /// In the background at progress A, back, saved at B, closed. The state is A's.
    #[test]
    fn an_automatic_state_from_before_the_save_is_not_loaded() {
        let (ctrl, _) = game(0xA1);
        ctrl.step_frame();
        let auto = ctrl.auto_state().expect("the player's own");
        let (outcome, now) = opened_again(&auto.battery, auto.state.clone());
        assert_eq!((outcome, now[AT]), (ResumeOutcome::Resumed, 0xA1));

        ctrl.lock().nes.save_data_mut()[AT] = 0xB2;
        let file = ctrl.battery_ram();
        let (outcome, now) = opened_again(&file, auto.state);
        assert_eq!(outcome, ResumeOutcome::SaveIsNewer);
        assert_eq!(now[AT], 0xB2, "the newer save is still there");
    }

    /// A refused state leaves nothing behind: the game starts as if there were none.
    #[test]
    fn after_a_refused_state_the_game_starts_from_its_save() {
        let (old, _) = game(1);
        old.step_frame();
        let auto = old.auto_state().unwrap().state;
        let (with, _) = game(2);
        let (without, _) = game(2);
        let outcome = with.resume_auto_state(auto.clone(), true).unwrap();
        assert_eq!(outcome, ResumeOutcome::SaveIsNewer);
        let played = |c: &NesController| {
            let g = c.lock();
            g.power_on != Some(crate::moment(&g.nes))
        };
        assert!(!played(&with), "hardcore need not restart it");
        for _ in 0..3 {
            assert!(with.run_frame() == without.run_frame());
        }
        assert!(with.battery_ram() == without.battery_ram());
        // With no save on file there is none to protect.
        let (fresh, _) = game(2);
        let outcome = fresh.resume_auto_state(auto, false).unwrap();
        assert_eq!(outcome, ResumeOutcome::Resumed);
        assert!(played(&fresh));
        assert!(fresh.resume_auto_state(vec![1, 2, 3], true).is_err());
    }

    /// While a movie or a netplay session has the console, and after it until the
    /// player's own save is back, there is no state to keep.
    #[test]
    fn a_session_leaves_no_automatic_state() {
        let (ctrl, _) = game(7);
        ctrl.movie_record_from_power_on();
        ctrl.step_frame();
        assert!(ctrl.auto_state().is_none(), "recording");
        let movie = ctrl.movie_stop_recording();
        assert!(
            ctrl.auto_state().is_none(),
            "the movie's RAM is still in it"
        );
        ctrl.power_cycle();
        assert_eq!(ctrl.auto_state().expect("their own").battery[AT], 7);
        ctrl.movie_play(movie).expect("plays");
        assert!(ctrl.auto_state().is_none(), "playing");

        let (ctrl, _) = game(7);
        ctrl.np_host(0, 2).expect("hosts");
        assert!(ctrl.auto_state().is_none(), "connecting");
        ctrl.np_leave();
        assert!(ctrl.auto_state().is_some(), "it never began");
    }

    /// The same for a disk, whose image is the save.
    #[test]
    fn an_automatic_state_with_another_disk_is_not_loaded() {
        let (ctrl, bios) = disk_writing_game();
        let auto = ctrl.auto_state().expect("a state").state;
        let open = |saved: &[u8]| {
            let disk = synthetic_fds_disk(1);
            let again =
                NesController::new_with_fds_bios(disk, Some(bios.clone()), DEFAULT_SAMPLE_RATE)
                    .expect("disk loads");
            again.boot_saved_disk(saved.to_vec()).expect("boots");
            again
        };
        let same = open(&ctrl.disk_image_bytes());
        let outcome = same.resume_auto_state(auto.clone(), true).unwrap();
        assert_eq!(outcome, ResumeOutcome::Resumed);

        // The game has written to its disk since.
        put_other_disk_in(&ctrl, &bios);
        let saved = ctrl.disk_image_bytes();
        let later = open(&saved);
        assert!(saved != synthetic_fds_disk(1), "another disk");
        let outcome = later.resume_auto_state(auto, true).unwrap();
        assert_eq!(outcome, ResumeOutcome::SaveIsNewer);
        assert!(
            later.disk_image_bytes() == saved,
            "the save is in the drive"
        );
    }
}
