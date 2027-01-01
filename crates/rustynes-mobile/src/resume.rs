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
//! exactly when it holds the same save. That also covers a state that an earlier version wrote, and a clock that was changed.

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

/// The save that `nes` holds: its battery RAM and its disk, as far as it has them. Without
/// the Datach's memory: that is the adapter's, and the host gives it to the game after a
/// resume ([`NesController::open_main_unit`]).
type Save = (Option<Vec<u8>>, Option<Vec<u8>>);

fn save_in(nes: &Nes) -> Save {
    let battery = nes
        .has_battery()
        .then(|| nes.save_data()[nes.shared_save_len()..].to_vec());
    (battery, disk_in(nes))
}

fn disk_in(nes: &Nes) -> Option<Vec<u8>> {
    (nes.disk_side_count() != 0).then(|| nes.disk_image_bytes())
}

/// Put `state` into the console if `may_replace` says so of the save that is there and the
/// one in the state. A refused state leaves the console as it was.
///
/// Every state a host loads comes through here, [`NesController::load_state`] included, so
/// that what has to follow a load does for each.
pub fn load(
    ctrl: &NesController,
    state: &[u8],
    may_replace: &dyn Fn(&Save, &Save) -> bool,
) -> Result<ResumeOutcome, MobileError> {
    let refused = |reason: String| MobileError::SaveState { reason };
    let mut g = ctrl.lock();
    // v1.8.6 - loading a state is what hardcore forbids.
    if hardcore_active(&g) {
        drop(g);
        return Err(MobileError::HardcoreBlocked);
    }
    // v2.9.9 (NF-18) - nor during a movie or a netplay session.
    if let Some(why) = timeline_refusal(&g) {
        drop(g);
        return Err(refused(format!("state load refused: {why}")));
    }
    let restore = |g: &mut super::Inner, state: &[u8]| {
        with_cabinet(g, |cab| cab.restore(state)).unwrap_or_else(|| g.nes.restore(state))
    };
    let own = save_in(&g.nes);
    let before = with_cabinet(&mut g, |cab| cab.snapshot()).unwrap_or_else(|| g.nes.snapshot());
    // Nobody has played it since it was switched on.
    let fresh = g.power_on == Some(super::moment(&g.nes));
    let waited = g.nes.disk_is_dirty();
    // The state is only looked at by loading it. What the host has not collected of the
    // sound is in no snapshot, so it is put aside for a refusal.
    let mut sound = g.nes.drain_audio();
    if let Err(e) = restore(&mut g, state) {
        g.audio_kept.append(&mut sound);
        drop(g);
        return Err(refused(e.to_string()));
    }
    let brought = save_in(&g.nes);
    if may_replace(&own, &brought) {
        // The whole machine is another one now: neither what stopped the last nor its
        // sound is this one's. The snapshot's controller latch is not seen: every frame
        // latches the buttons that are held before it runs (MOB-01).
        g.frozen = false;
        g.audio_kept.clear();
        drop(g);
        return Ok(ResumeOutcome::Resumed);
    }
    let back = restore(&mut g, &before).map_err(|e| refused(e.to_string()));
    g.audio_kept.append(&mut sound);
    if !waited {
        // The core has seen the disk change twice (`Nes::disk_is_dirty`), and it is the
        // one from before again.
        g.nes.clear_disk_dirty();
    }
    if fresh {
        // The restores moved the timeline on, and it is still as it was switched on.
        g.power_on = Some(super::moment(&g.nes));
    }
    drop(g);
    back.map(|()| ResumeOutcome::SaveIsNewer)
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
        let battery = rustynes_core::shared_save::image(&g.own_head, &battery);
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
        load(self, &state, &|own, brought| {
            !save_on_file || brought == own
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_SAMPLE_RATE;
    use crate::tests::{
        battery_nrom, disk_writing_game, put_other_disk_in, run_until_disk_dirty,
        synthetic_dual_cabinet, synthetic_fds_disk, tiny_nrom,
    };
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

    /// A save of all the RAM of an MMC5 whose iNES 1.0 header cannot say how much there is, and
    /// one of 8 KiB: the phone stores what it loaded, as long as it was, also after a movie, a
    /// power cycle and a state of either kind (v3.8.4).
    #[test]
    fn an_mmc5_save_keeps_the_length_it_came_with() {
        const BANK: usize = 0x2000;
        let mut rom = battery_nrom(true);
        rom[6] = 0x52;
        let open = |file: &[u8]| {
            let ctrl = NesController::new(rom.clone(), DEFAULT_SAMPLE_RATE).expect("load");
            assert!(ctrl.accepts_battery_ram_len(file.len() as u64));
            ctrl.load_battery_ram(file.to_vec()).expect("the file");
            ctrl
        };
        let of_other_length =
            |len: usize| open(&vec![0x77; if len == BANK { 8 * BANK } else { BANK }]);
        for len in [8 * BANK, BANK] {
            let mut file = vec![0x31u8; len];
            let ctrl = open(&file);
            assert!(ctrl.battery_ram() == file, "{len}");
            // A change in the last bank alone.
            *ctrl.lock().nes.save_data_mut().last_mut().unwrap() = 0x99;
            *file.last_mut().unwrap() = 0x99;
            assert!(ctrl.battery_ram() == file, "{len}");
            let auto = ctrl.auto_state().expect("a state");
            assert!(auto.battery == file);

            ctrl.movie_record_from_power_on();
            ctrl.step_frame();
            assert!(ctrl.battery_ram() == file, "held");
            ctrl.movie_stop();
            ctrl.power_cycle();
            assert!(ctrl.battery_ram() == file, "and back");

            // Opened again: the state of this save is taken, and that of another is not.
            let again = open(&file);
            let outcome = again.resume_auto_state(auto.state, true).unwrap();
            assert_eq!(outcome, ResumeOutcome::Resumed);
            assert!(again.battery_ram() == file);
            let other = of_other_length(len).auto_state().expect("a state");
            let outcome = again.resume_auto_state(other.state.clone(), true).unwrap();
            assert_eq!(outcome, ResumeOutcome::SaveIsNewer);
            assert!(again.battery_ram() == file);
            // Nor is one that is another in its last byte alone.
            let mut other_end = file.clone();
            *other_end.last_mut().unwrap() ^= 1;
            let state = open(&other_end).auto_state().expect("a state").state;
            let outcome = again.resume_auto_state(state, true).unwrap();
            assert_eq!(outcome, ResumeOutcome::SaveIsNewer);
            assert!(again.battery_ram() == file);
            // One that the player loads brings its bytes, and no other length.
            again.load_state(other.state).expect("loads");
            assert_eq!(again.battery_ram().len(), len);
        }
    }

    /// A disk that a state brought is another save, and is said to be still to store:
    /// the file would otherwise keep the one from before, and win at the next start.
    #[test]
    fn a_disk_that_a_state_brought_is_to_be_stored() {
        let (ctrl, bios) = disk_writing_game();
        ctrl.clear_disk_dirty();
        let first = ctrl.auto_state().expect("a state");
        ctrl.load_state(first.state.clone()).expect("the same disk");
        assert!(!ctrl.disk_is_dirty(), "nothing new");
        put_other_disk_in(&ctrl, &bios);
        ctrl.clear_disk_dirty();
        ctrl.load_state(first.state.clone()).expect("loads");
        assert!(ctrl.disk_is_dirty(), "another disk than the file has");
        ctrl.clear_disk_dirty();
        assert!(!ctrl.disk_is_dirty());

        put_other_disk_in(&ctrl, &bios);
        ctrl.clear_disk_dirty();
        let got = ctrl.resume_auto_state(first.state, false);
        assert_eq!(got.unwrap(), ResumeOutcome::Resumed);
        assert!(ctrl.disk_is_dirty());
        // Over a movie, whose disk is not the player's.
        ctrl.movie_record_from_power_on();
        ctrl.movie_stop();
        ctrl.power_cycle();
        assert!(ctrl.disk_is_dirty(), "still to be stored");
    }

    /// What the game wrote and the host has not stored yet is still to be stored, whatever
    /// becomes of a state: refused, unreadable, or taken with the very same disk in it.
    #[test]
    fn a_disk_write_that_waits_outlives_a_loaded_state() {
        type Load = fn(&NesController, Vec<u8>);
        let (ctrl, bios) = disk_writing_game();
        run_until_disk_dirty(&ctrl);
        let waiting = ctrl.save_state();
        ctrl.clear_disk_dirty();
        let same = ctrl.auto_state().expect("a state").state;
        let (other, _) = disk_writing_game();
        put_other_disk_in(&other, &bios);
        let other = other.auto_state().expect("a state").state;
        let loads: [(&str, Vec<u8>, Load); 4] = [
            ("refused", other.clone(), |c, s| {
                let got = c.resume_auto_state(s, true).unwrap();
                assert_eq!(got, ResumeOutcome::SaveIsNewer);
            }),
            ("unreadable", vec![1, 2, 3], |c, s| {
                c.load_state(s).unwrap_err();
            }),
            ("the same disk", same.clone(), |c, s| {
                let got = c.resume_auto_state(s, true).unwrap();
                assert_eq!(got, ResumeOutcome::Resumed);
            }),
            ("loaded by hand", same, |c, s| c.load_state(s).unwrap()),
        ];
        for (what, state, load) in loads {
            ctrl.lock().nes.restore_quiet(&waiting).unwrap();
            let disk = ctrl.disk_image_bytes();
            load(&ctrl, state);
            assert!(ctrl.disk_image_bytes() == disk, "{what}");
            assert!(ctrl.disk_is_dirty(), "{what}: still to be stored");
            ctrl.clear_disk_dirty();
            assert!(!ctrl.disk_is_dirty(), "{what}");
        }
        let got = ctrl.resume_auto_state(other, true).unwrap();
        assert_eq!(got, ResumeOutcome::SaveIsNewer);
        assert!(!ctrl.disk_is_dirty(), "a refusal leaves nothing to store");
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

    /// Nor does the refusal show in a game that has been played for a while, as when the
    /// answer from the cloud takes its time: no sound is missing, and hardcore still
    /// restarts it.
    #[test]
    fn a_refused_state_leaves_a_running_game_as_it_was() {
        let (theirs, _) = game(1);
        let other = theirs.auto_state().unwrap().state;
        let sound = |refuse: &dyn Fn(&NesController)| {
            let (ours, _) = game(2);
            for _ in 0..5 {
                let _ = ours.run_frame();
                let _ = ours.drain_audio();
            }
            let _ = ours.run_frame();
            refuse(&ours);
            {
                let g = ours.lock();
                assert_ne!(g.power_on, Some(crate::moment(&g.nes)), "it was played");
            }
            let mut heard = ours.drain_audio();
            let _ = ours.run_frame();
            heard.extend(ours.drain_audio());
            heard
        };
        let undisturbed = sound(&|_| ());
        assert_ne!(undisturbed.len(), 0);
        let refused = sound(&|c| {
            let outcome = c.resume_auto_state(other.clone(), true).unwrap();
            assert_eq!(outcome, ResumeOutcome::SaveIsNewer);
        });
        assert_eq!(refused, undisturbed);
        let broken = sound(&|c| {
            c.resume_auto_state(vec![1, 2, 3], true).unwrap_err();
        });
        assert_eq!(broken, undisturbed);
    }

    /// A state that is taken up starts afresh, by whichever call: a game that an internal
    /// error had stopped runs again, and nothing is heard from before it.
    #[test]
    fn every_loaded_state_leaves_the_past_behind() {
        type Load = fn(&NesController, Vec<u8>);
        let loads: [(&str, Load); 2] = [
            ("load_state", |c, s| c.load_state(s).unwrap()),
            ("auto", |c, s| {
                assert_eq!(
                    c.resume_auto_state(s, false).unwrap(),
                    ResumeOutcome::Resumed
                );
            }),
        ];
        for (name, load) in loads {
            let (ctrl, _) = game(3);
            let own = ctrl.auto_state().unwrap().state;
            let other = game(4).0.auto_state().unwrap().state;
            ctrl.set_buttons(0, 0x81).unwrap();
            for _ in 0..5 {
                ctrl.run_frame();
            }
            // A refusal keeps what was not collected yet.
            let refused = ctrl.resume_auto_state(other, true).unwrap();
            assert_eq!(refused, ResumeOutcome::SaveIsNewer);
            assert_ne!(ctrl.lock().audio_kept.len(), 0, "{name}");
            crate::panic_in_next_frame();
            ctrl.run_frame();
            assert!(ctrl.lock().frozen, "{name}");

            load(&ctrl, own.clone());
            assert_eq!(ctrl.drain_audio().len(), 0, "{name}: old sound");
            assert!(!ctrl.lock().frozen, "{name}: still stopped");
            // The buttons are what is held now, and not what was when it was taken.
            let (fresh, _) = game(3);
            fresh.load_state(own).unwrap();
            fresh.set_buttons(0, 0x81).unwrap();
            for _ in 0..3 {
                assert!(ctrl.run_frame() == fresh.run_frame(), "{name}");
            }
            assert_eq!(ctrl.drain_audio(), fresh.drain_audio(), "{name}");
        }
    }

    /// A game that cannot save has no file that its state could contradict, so it is always
    /// taken up again; one that cannot be read leaves the console as it was.
    #[test]
    fn a_game_without_a_save_goes_on_from_its_state() {
        for rom in [tiny_nrom(), synthetic_dual_cabinet()] {
            let open = || NesController::new(rom.clone(), DEFAULT_SAMPLE_RATE).unwrap();
            let played = open();
            played.step_frame();
            let state = played.auto_state().unwrap().state;
            let again = open();
            let before = again.save_state();
            again.resume_auto_state(vec![1, 2], true).unwrap_err();
            assert!(again.save_state() == before);
            let outcome = again.resume_auto_state(state.clone(), true).unwrap();
            assert_eq!(outcome, ResumeOutcome::Resumed);
            assert!(again.save_state() == state);
        }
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
