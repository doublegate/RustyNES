// SPDX-License-Identifier: GPL-3.0-or-later
//! Leaving a game, or the program, without losing anything (v3.8.3).
//!
//! Quit, File > Close ROM and opening another game all end what is running. Before
//! v3.8.3 they did so at once: a movie being recorded went with a quit, a `TAStudio`
//! project with any of the three, an A/V recording had both its captures deleted, and
//! a save the disk had no room for was let go together with the only copy of it.
//!
//! The rules this file holds to:
//!
//! - What would be lost is counted first ([`App::unfinished`]). With nothing on the
//!   list the game goes at once, and nobody is asked anything.
//! - With something on it the shell shows a question with one row for each thing and a
//!   way to save it. The game runs on behind it. "Keep playing" changes nothing.
//! - While the question stands nothing has been ended or let go: a file chooser that is
//!   cancelled, or a write that fails, leaves the row where it was.
//! - Where nobody can be asked (the event loop has ended by itself) what is unsaved is
//!   written to the `recovered` folder of the data directory.
//! - All of it runs on the window's thread, and the emulator lock is never held across a
//!   file chooser or an encode.

use std::path::{Path, PathBuf};

use sha2::Digest as _;

use super::App;
use crate::ui_shell::{LeaveAnswer, LeaveRow, LeaveView, StatusMessage};

/// What the player wants, once nothing is lost by it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Leave {
    /// End the program.
    Quit,
    /// Close the game.
    CloseRom,
    /// Open another one, or the same one again.
    Open { path: PathBuf, slot: usize },
    /// Nothing: a movie could not be written, and is still there to be.
    No,
}

/// What the player has let go of (v3.8.3): the leave they said it for, and what stood on the
/// list. It is for that leave alone, and [`App::may_leave`] takes it up with every call, so
/// it cannot be left behind for another one. What was not on the list is asked about.
pub(super) struct LetGo {
    leave: Leave,
    rows: Vec<LeaveRow>,
}

impl LetGo {
    /// Whether `row` is something the player has seen on the list. A recording that has got
    /// longer since is; a shorter one is another.
    fn covers(&self, row: &LeaveRow) -> bool {
        use LeaveRow::{Encoding, Movie, Pack, Project, Save};
        self.rows.iter().any(|seen| match (seen, row) {
            (Save(_), Save(_)) | (Project, Project) | (Encoding, Encoding) => true,
            (Pack(seen), Pack(now)) => seen <= now,
            (
                Movie { frames: seen, kept },
                Movie {
                    frames: now,
                    kept: which,
                },
            ) => kept == which && seen <= now,
            _ => false,
        })
    }
}

/// The emulation thread runs no frame while this lives. Between the last write of a disk
/// and the console that was built from it there must not be another write.
#[must_use = "the game runs on when this is dropped"]
pub(super) struct Held {
    #[cfg(feature = "emu-thread")]
    control: Option<std::sync::Arc<crate::emu_thread::EmuControl>>,
}

#[cfg(feature = "emu-thread")]
impl Drop for Held {
    fn drop(&mut self) {
        if let Some(control) = &self.control {
            control.set_changing_game(false);
        }
    }
}

impl App {
    /// Hold the game still, and wait until it is.
    #[cfg_attr(
        not(feature = "emu-thread"),
        allow(clippy::unused_self, clippy::missing_const_for_fn)
    )]
    fn hold_game(&self) -> Held {
        #[cfg(feature = "emu-thread")]
        {
            let control = self.emu_thread.as_ref().map(|t| {
                t.control().set_changing_game(true);
                std::sync::Arc::clone(t.control())
            });
            // A frame that has begun ends first.
            drop(self.emu.lock());
            Held { control }
        }
        #[cfg(not(feature = "emu-thread"))]
        Held {}
    }

    /// Whether the running game may go for `what` now. If so its save is written and it
    /// stands still for as long as the answer is kept; if not, the question is on the
    /// screen, and the caller does nothing.
    pub(super) fn may_leave_game(&mut self, what: &Leave) -> Option<Held> {
        let held = self.hold_game();
        self.may_leave(what).then_some(held)
    }

    /// Ask, or see that there is nothing to ask.
    ///
    /// The game's save is written in any case ([`Self::unfinished`]), also when the player
    /// has let go of something: the game has run on behind the question, and the same disk
    /// opened again would come back as it was before that.
    fn may_leave(&mut self, what: &Leave) -> bool {
        // Whatever was let go of is used up by this, or void: see `LetGo`.
        let let_go = self.let_go.take().filter(|given| given.leave == *what);
        let mut rows = self.unfinished(what);
        // All of it or none: a list of only what is new would be all that the next answer
        // is for, and what was let go of before would be asked about again after it.
        if let Some(given) = &let_go
            && rows.iter().all(|row| given.covers(row))
        {
            rows.clear();
        }
        #[cfg(feature = "av-record")]
        if *what == Leave::Quit {
            // Last, when nothing else can keep the program running: this ends it.
            if rows.is_empty() {
                self.finish_av_recording();
            }
            if !self.av_finalize.is_empty() {
                rows.push(LeaveRow::Encoding);
            }
        }
        // The one leave that is not over with this call. It ends the program, or waits for
        // an encode and comes here again.
        if *what == Leave::Quit && rows.iter().all(|row| *row == LeaveRow::Encoding) {
            self.let_go = let_go;
        }
        // Without a window there is nobody to answer: what is unsaved is recovered.
        let go = rows.is_empty() || !self.can_ask();
        self.leaving = (!go).then(|| what.clone());
        self.ui.leave = (!go).then(|| LeaveView {
            rows,
            quitting: *what == Leave::Quit,
        });
        if !go && let Some(gfx) = self.gfx.as_ref() {
            gfx.window.request_redraw();
        }
        go
    }

    /// Whether the question can be shown. The overlay draws the shell, this window
    /// included, and is there as soon as there is a picture to draw it on.
    const fn can_ask(&self) -> bool {
        self.debugger.is_some() || cfg!(test)
    }

    /// What would be lost by `what`, but for an A/V recording, which is always finished.
    /// The game's save is written here; it is on the list if that fails.
    fn unfinished(&self, what: &Leave) -> Vec<LeaveRow> {
        let mut rows = Vec::new();
        if *what != Leave::No {
            let written = self.emu.lock().write_save_now();
            if let Err(why) = written {
                rows.push(LeaveRow::Save(why));
            }
            if self.unsaved_project().is_some() {
                rows.push(LeaveRow::Project);
            }
        }
        if matches!(what, Leave::Quit | Leave::No) {
            let kept = self.kept_movies.iter().enumerate();
            rows.extend(kept.map(|(i, m)| LeaveRow::Movie {
                frames: m.len(),
                kept: Some(i),
            }));
        }
        if *what == Leave::Quit {
            // A race's own recording is no movie of the player's.
            let emu = self.emu.lock();
            let frames = emu.movie.status().cursor;
            if emu.movie.is_recording() && !emu.race.is_active() && frames > 0 {
                rows.push(LeaveRow::Movie { frames, kept: None });
            }
        }
        #[cfg(feature = "hd-pack")]
        if *what == Leave::Quit
            && let Some(builder) = &self.hd_pack_builder
            && builder.tile_count() > 0
        {
            rows.push(LeaveRow::Pack(builder.tile_count()));
        }
        rows
    }

    /// The `TAStudio` project, if it holds something that is in no file.
    pub(super) fn unsaved_project(&self) -> Option<Vec<u8>> {
        #[cfg(test)]
        let editor = self.editor_in_test.as_ref();
        #[cfg(not(test))]
        let editor = None;
        let editor = editor.or_else(|| self.debugger.as_ref()?.tas_editor())?;
        if editor.is_empty() && editor.branch_count() == 0 {
            return None;
        }
        let bytes = editor.to_rnmproj();
        (self.project_in_file != Some(sha2::Sha256::digest(&bytes).into())).then_some(bytes)
    }

    /// `bytes` is what a file holds of the project.
    pub(super) fn project_is_in_file(&mut self, bytes: &[u8]) {
        self.project_in_file = Some(sha2::Sha256::digest(bytes).into());
    }

    /// The player wants to end the program. Nothing ends before the event loop comes to
    /// [`Self::about_to_quit`], which it does right after.
    pub(super) const fn ask_to_quit(&mut self) {
        self.quit_asked = true;
    }

    /// From `about_to_wait`: whether the program ends now. If so it has been shut down, with
    /// the game held since its save was written: a frame in between could write into a save
    /// that then fails, with nobody left to ask.
    pub(super) fn about_to_quit(&mut self) -> bool {
        if std::mem::take(&mut self.quit_asked) {
            let _still = self.hold_game();
            if self.may_leave(&Leave::Quit) {
                self.should_exit = true;
                self.shut_down();
            }
        }
        self.should_exit
    }

    /// Try again what the question is about: something on its list may be done.
    pub(super) fn settle_leaving(&mut self) {
        match self.leaving.take() {
            None => return,
            // The event loop comes to it (`about_to_quit`).
            Some(Leave::Quit) => return self.ask_to_quit(),
            Some(Leave::CloseRom) => self.close_rom(),
            Some(Leave::Open { path, slot }) => self.load_rom_at(&path, slot),
            Some(Leave::No) => {
                self.may_leave(&Leave::No);
            }
        }
        // That was the try, also if it ended before the question: the file was gone.
        self.let_go = None;
        if self.leaving.is_none() {
            self.ui.leave = None;
        }
    }

    /// The player's answer to the question.
    pub(super) fn answer_leaving(&mut self, answer: LeaveAnswer) {
        match answer {
            LeaveAnswer::Stay => {
                self.leaving = None;
                self.ui.leave = None;
                // What it waited for may have ended just now, and asked to quit again.
                self.quit_asked = false;
                self.let_go = None;
            }
            LeaveAnswer::GoOn => {
                if self.leaving == Some(Leave::No) {
                    self.kept_movies.clear();
                    self.ui
                        .set_status(StatusMessage::info(crate::t!(MovieNotSaved)));
                }
                if let (Some(leave), Some(view)) = (&self.leaving, &self.ui.leave) {
                    self.let_go = Some(LetGo {
                        leave: leave.clone(),
                        rows: view.rows.clone(),
                    });
                }
                self.settle_leaving();
            }
            LeaveAnswer::Save(row) => {
                match row {
                    // Asking again writes it.
                    LeaveRow::Save(_) | LeaveRow::Encoding => {}
                    LeaveRow::Movie { kept, .. } => {
                        let path = self.ask_for_movie_file();
                        self.save_movie_to_leave(kept, path.as_deref());
                    }
                    LeaveRow::Project => self.save_tas_project(),
                    #[cfg(feature = "hd-pack")]
                    LeaveRow::Pack(_) => self.hd_pack_builder_stop(),
                    #[cfg(not(feature = "hd-pack"))]
                    LeaveRow::Pack(_) => {}
                }
                self.settle_leaving();
            }
        }
    }

    /// Write one movie of the list to `path`: the kept one of this number, or the recording
    /// under way, which ends. With no path chosen it goes on; one that cannot be written is
    /// kept. (New ones are put at the end, so a number holds while the list stands.)
    pub(super) fn save_movie_to_leave(&mut self, kept: Option<usize>, path: Option<&Path>) {
        let Some(path) = path else { return };
        let movie = if let Some(i) = kept {
            (i < self.kept_movies.len()).then(|| self.kept_movies.remove(i))
        } else {
            let movie = self.race_change_picture(crate::emu::EmuCore::finish_recording);
            self.give_back_genie_codes();
            movie
        };
        if let Some(movie) = movie {
            self.write_movie(movie, path);
        }
    }

    /// Write `movie` and say how it went. One that cannot be written is kept, and
    /// [`Self::offer_kept_movie`] asks what to do with it.
    pub(super) fn write_movie(&mut self, movie: rustynes_core::Movie, path: &Path) {
        let bytes = movie.serialize();
        let status = match crate::atomic_write::write_atomic(path, &bytes) {
            Ok(()) => {
                eprintln!(
                    "rustynes: movie saved ({} frames, {} bytes) -> {}",
                    movie.len(),
                    bytes.len(),
                    path.display()
                );
                super::movie_saved_status(&movie)
            }
            Err(e) => {
                eprintln!("rustynes: movie save failed {}: {e}", path.display());
                self.kept_movies.push(movie);
                StatusMessage::error(crate::tf!(MovieSaveFailed, e))
            }
        };
        self.ui.set_status(status);
    }

    /// Offer a finished recording for saving. Cancelling the chooser gives it up.
    pub(super) fn deliver_movie(&mut self, movie: rustynes_core::Movie) {
        if let Some(path) = self.ask_for_movie_file() {
            self.write_movie(movie, &path);
            self.offer_kept_movie();
        } else {
            eprintln!("rustynes: movie save cancelled; recording discarded");
            self.ui
                .set_status(StatusMessage::info(crate::t!(MovieNotSaved)));
        }
    }

    /// Ask about the movies that could not be written, unless a question stands already.
    /// Returns whether there are any. A new recording asks first: after "keep playing"
    /// nothing else would before the program ends.
    pub(super) fn offer_kept_movie(&mut self) -> bool {
        if !self.kept_movies.is_empty() && self.leaving.is_none() {
            self.may_leave(&Leave::No);
        }
        !self.kept_movies.is_empty()
    }

    /// The last things the program does, once, whichever way the event loop ended. Until
    /// v3.8.3 they were part of `about_to_wait`, which the loop need not come to again
    /// after it has been told to end.
    pub(super) fn shut_down(&mut self) {
        if std::mem::replace(&mut self.is_shut_down, true) {
            return;
        }
        // Stop and join the emulation thread first, so it cannot produce mid-teardown.
        #[cfg(feature = "emu-thread")]
        if let Some(mut thread) = self.emu_thread.take() {
            thread.shutdown();
        }
        // The spectators of a match that is published get its end.
        self.end_netplay();
        self.emu.lock().detach_battery();
        // A race finished since the last redraw is still kept.
        self.race_collect_result();
        self.race_keep_waiting(true);
        // Only a quit that came about was asked about everything there is. A loop that ends
        // while one waits for an encode was not: the game went on behind that.
        if !self.should_exit || self.let_go.is_none() {
            self.recover_unsaved();
        }
        #[cfg(feature = "av-record")]
        {
            self.finish_av_recording();
            self.poll_av_finalize(true);
        }
        // No-op when no RetroAchievements session or game.
        #[cfg(feature = "retroachievements")]
        self.save_ra_progress();
    }

    /// Write what nobody was asked about to `<data_dir>/recovered/`.
    fn recover_unsaved(&mut self) {
        let mut movies = std::mem::take(&mut self.kept_movies);
        {
            let mut emu = self.emu.lock();
            movies.extend(emu.take_interrupted_recording());
            if !emu.race.is_active() {
                movies.extend(emu.finish_recording());
            }
        }
        movies.retain(|m| !m.is_empty());
        let project = self.unsaved_project();
        #[cfg(feature = "hd-pack")]
        let pack = self.hd_pack_builder.take().filter(|b| b.tile_count() > 0);
        #[cfg(not(feature = "hd-pack"))]
        let pack: Option<()> = None;
        if movies.is_empty() && project.is_none() && pack.is_none() {
            return;
        }
        let Some(dir) = self.data_dir.as_ref().map(|d| d.join("recovered")) else {
            return;
        };
        // The time to a person, and the process and the rest of the time so that no other
        // copy of the program takes the same name and replaces the file.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let (seconds, rest) = (now.as_secs(), now.subsec_nanos());
        let stamp = format!("{seconds}-{}-{rest:x}", std::process::id());
        let say = |path: &Path, wrote: Result<(), String>| match wrote {
            Ok(()) => eprintln!("rustynes: unsaved work written to {}", path.display()),
            Err(e) => eprintln!("rustynes: unsaved work lost, {}: {e}", path.display()),
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return say(&dir, Err(e.to_string()));
        }
        let movies = movies.iter().map(|m| (m.serialize(), "rnm"));
        let files = movies.chain(project.map(|bytes| (bytes, "rnmproj")));
        for (n, (bytes, kind)) in files.enumerate() {
            let path = dir.join(format!("{stamp}-{n}.{kind}"));
            let wrote = crate::atomic_write::write_atomic(&path, &bytes);
            say(&path, wrote.map_err(|e| e.to_string()));
        }
        #[cfg(feature = "hd-pack")]
        if let Some(builder) = pack {
            let path = dir.join(format!("{stamp}-hd-pack"));
            let wrote = std::fs::create_dir_all(&path)
                .map_err(|e| e.to_string())
                .and_then(|()| builder.write_pack(&path).map_err(|e| e.to_string()));
            say(&path, wrote.map(|_| ()));
        }
    }
}
