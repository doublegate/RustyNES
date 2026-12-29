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
    /// Which save is in it ([`NesController::save_print`]).
    pub save_print: String,
}

/// What became of a state from another device, and which save is in it.
#[derive(uniffi::Record, Clone, Debug)]
pub struct CloudResume {
    /// As for an automatic state. [`ResumeOutcome::SaveIsNewer`] means here that neither
    /// is known to follow from the other, and that the player has to say.
    pub outcome: ResumeOutcome,
    /// [`NesController::save_print`] of the state's save.
    pub save_print: String,
}

/// The save that `nes` holds: its battery RAM and its disk, as far as it has them.
type Save = (Option<Vec<u8>>, Option<Vec<u8>>);

fn save_in(nes: &Nes) -> Save {
    let battery = nes.has_battery().then(|| nes.save_data().to_vec());
    (battery, disk_in(nes))
}

pub fn disk_in(nes: &Nes) -> Option<Vec<u8>> {
    (nes.disk_side_count() != 0).then(|| nes.disk_image_bytes())
}

/// A save's name: the SHA-256 of its parts, each with its length before it.
fn print_of(save: &Save) -> String {
    use sha2::{Digest as _, Sha256};
    let mut all = Vec::new();
    for part in [&save.0, &save.1] {
        let part = part.as_deref().unwrap_or_default();
        all.extend_from_slice(&(part.len() as u64).to_le_bytes());
        all.extend_from_slice(part);
    }
    Sha256::digest(&all)
        .iter()
        .fold(String::new(), |mut hex, b| {
            use std::fmt::Write as _;
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

/// Put `state` into the console if `may_replace` says so of the save that is there. The
/// second value is the save in the state. A refused state leaves the console as it was.
fn resume(
    ctrl: &NesController,
    state: &[u8],
    may_replace: &dyn Fn(&Save) -> bool,
) -> Result<(ResumeOutcome, Save), MobileError> {
    let refused = |reason: String| MobileError::SaveState { reason };
    let mut g = ctrl.lock();
    if hardcore_active(&g) {
        drop(g);
        return Err(MobileError::HardcoreBlocked);
    }
    if let Some(why) = timeline_refusal(&g) {
        drop(g);
        return Err(refused(format!("state load refused: {why}")));
    }
    // A cabinet's boards have no battery and no disk.
    if let Some(loaded) = with_cabinet(&mut g, |cab| cab.restore(state)) {
        drop(g);
        return loaded
            .map(|()| (ResumeOutcome::Resumed, (None, None)))
            .map_err(|e| refused(e.to_string()));
    }
    let (own, before) = (save_in(&g.nes), g.nes.snapshot());
    // Nobody has played it since it was switched on.
    let fresh = g.power_on == Some(super::moment(&g.nes));
    // The state is only looked at by loading it. What the host has not collected of the
    // sound is in no snapshot, so it is put aside for a refusal.
    let mut sound = g.nes.drain_audio();
    if let Err(e) = g.nes.restore(state) {
        g.audio_kept.append(&mut sound);
        drop(g);
        return Err(refused(e.to_string()));
    }
    let brought = save_in(&g.nes);
    if brought == own || may_replace(&own) {
        g.disk_from_state |= brought.1 != own.1;
        drop(g);
        return Ok((ResumeOutcome::Resumed, brought));
    }
    let back = g.nes.restore(&before).map_err(|e| refused(e.to_string()));
    g.audio_kept.append(&mut sound);
    if fresh {
        // The restores moved the timeline on, and it is still as it was switched on.
        g.power_on = Some(super::moment(&g.nes));
    }
    drop(g);
    back.map(|()| (ResumeOutcome::SaveIsNewer, brought))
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
        let save_print = print_of(&save_in(&g.nes));
        drop(g);
        Some(AutoState {
            state,
            battery,
            save_print,
        })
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
        resume(self, &state, &|_| !save_on_file).map(|(outcome, _)| outcome)
    }

    /// Go on from `state`, which came from another device while this game was open.
    ///
    /// Which of two different saves is the newer cannot be read off them, and the clocks
    /// of two devices do not say it. So the state's replaces this console's only where
    /// this one's is known to be older: there was none (`save_on_file` is false), or it
    /// is `synced`, the save that this device and the others last had in common
    /// ([`Self::save_print`]), and only the other side has gone on since.
    ///
    /// # Errors
    /// As [`Self::load_state`]. The console is then as it was.
    pub fn resume_cloud_state(
        &self,
        state: Vec<u8>,
        save_on_file: bool,
        synced: Option<String>,
    ) -> Result<CloudResume, MobileError> {
        let older = |own: &Save| !save_on_file || synced.as_deref() == Some(&print_of(own));
        let (outcome, save) = resume(self, &state, &older)?;
        Ok(CloudResume {
            outcome,
            save_print: print_of(&save),
        })
    }

    /// A name for the save this console holds, the same on every device: a hash of its
    /// battery RAM and its disk.
    pub fn save_print(&self) -> String {
        print_of(&save_in(&self.lock().nes))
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

    /// A state from another device. This device's save gives way only where it is known
    /// to be the older one, and the player is asked where it is not.
    #[test]
    fn a_state_from_another_device_replaces_only_an_older_save() {
        let (theirs, _) = game(0xC3);
        theirs.step_frame();
        let cloud = theirs.auto_state().expect("a state");
        assert_eq!(cloud.save_print, theirs.save_print());
        let ask = |on_file: bool, synced: Option<String>| {
            let (ours, _) = game(0xA1);
            let got = ours
                .resume_cloud_state(cloud.state.clone(), on_file, synced)
                .expect("an answer");
            assert_eq!(got.save_print, cloud.save_print);
            (got.outcome, ours.battery_ram()[AT])
        };
        let (ours, _) = game(0xA1);
        let common = Some(ours.save_print());
        assert_ne!(common, Some(cloud.save_print.clone()));
        // A new device; and one that has not saved since the two were the same.
        assert_eq!(ask(false, None), (ResumeOutcome::Resumed, 0xC3));
        assert_eq!(ask(true, common), (ResumeOutcome::Resumed, 0xC3));
        // Both have gone on, or nothing is known.
        for synced in [None, Some(cloud.save_print.clone()), Some(String::new())] {
            assert_eq!(ask(true, synced), (ResumeOutcome::SaveIsNewer, 0xA1));
        }
        let same = theirs.resume_cloud_state(cloud.state.clone(), true, None);
        assert_eq!(same.unwrap().outcome, ResumeOutcome::Resumed);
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
        let second = ctrl.save_print();
        ctrl.load_state(first.state.clone()).expect("loads");
        assert_eq!(ctrl.save_print(), first.save_print);
        assert!(ctrl.disk_is_dirty(), "another disk than the file has");
        ctrl.clear_disk_dirty();
        assert!(!ctrl.disk_is_dirty());

        put_other_disk_in(&ctrl, &bios);
        ctrl.clear_disk_dirty();
        let got = ctrl.resume_cloud_state(first.state, true, Some(second));
        assert_eq!(got.unwrap().outcome, ResumeOutcome::Resumed);
        assert!(ctrl.disk_is_dirty());
        // Over a movie, whose disk is not the player's.
        ctrl.movie_record_from_power_on();
        ctrl.movie_stop();
        ctrl.power_cycle();
        assert!(ctrl.disk_is_dirty(), "still to be stored");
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
