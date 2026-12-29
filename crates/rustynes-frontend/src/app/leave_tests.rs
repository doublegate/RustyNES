// SPDX-License-Identifier: GPL-3.0-or-later
//! What becomes of unsaved work when the game or the program ends (`leave_ops`), through
//! `App`. Everything is written into a temporary directory, and no file chooser opens:
//! the tests answer the question with what does without one, or give the path themselves.

#[path = "../../../rustynes-core/tests/support/disk_game.rs"]
#[allow(clippy::duplicate_mod)] // `hardcore_tests` has it too, with another feature set
mod disk_game;

use std::path::{Path, PathBuf};

use super::App;
use crate::ui_shell::{LeaveAnswer, LeaveRow};

/// A battery-backed cartridge that does nothing: `$C000: JMP $C000`.
fn rom(mark: u8) -> Vec<u8> {
    let mut rom = b"NES\x1A\x01\x01\x02\0\0\0\0\0\0\0\0\0".to_vec();
    let mut prg = vec![0xEAu8; 0x4000];
    prg[..3].copy_from_slice(&[0x4C, 0x00, 0xC0]);
    prg[0x10] = mark;
    prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
    rom.extend_from_slice(&prg);
    rom.resize(rom.len() + 0x2000, 0);
    rom
}

struct Desk {
    dir: tempfile::TempDir,
    app: App,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new_native(None, crate::config::Config::default(), None, None);
        app.data_dir = Some(dir.path().join("data"));
        Self { dir, app }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        crate::atomic_write::write_atomic(&path, bytes).unwrap();
        path
    }

    /// Load the cartridge, play a little and save in it.
    fn play(&mut self) {
        let path = self.file("game.nes", &rom(1));
        self.app.load_rom_at(&path, 0);
        self.save_in_game(1);
    }

    fn save_in_game(&self, value: u8) {
        let mut emu = self.app.emu.lock();
        emu.nes.as_mut().expect("a game").sram_mut()[7] = value;
    }

    /// Nothing can be written below the data directory, or it can again. A file in the
    /// place of the folder stops every user, root too.
    fn block_saves(&self, folder: &str, on: bool) {
        let path = self.app.data_dir.as_ref().unwrap().join(folder);
        if on {
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"in the way").unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
    }

    fn saved(&self, folder: &str) -> Vec<Vec<u8>> {
        let path = self.app.data_dir.as_ref().unwrap().join(folder);
        let Ok(entries) = std::fs::read_dir(path) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|e| std::fs::read(e.path()).ok())
            .collect()
    }

    fn rows(&self) -> &[LeaveRow] {
        self.app.ui.leave.as_ref().map_or(&[], |v| &v.rows)
    }

    fn has_game(&self) -> bool {
        self.app.emu.lock().nes.is_some()
    }

    fn record(&mut self, frames: usize) {
        {
            let mut emu = self.app.emu.lock();
            let emu = &mut *emu;
            emu.movie
                .start_recording_branch(emu.nes.as_mut().unwrap(), false);
        }
        for _ in 0..frames {
            self.app.produce_one_frame();
        }
    }

    /// An encode that runs until what is returned is dropped.
    #[cfg(feature = "av-record")]
    fn encode(&mut self) -> std::sync::mpsc::Sender<()> {
        let out = self.dir.path().join("a.gif");
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            let _ = wait.recv();
            Ok(crate::av_record::Saved {
                path: out,
                lost: None,
            })
        });
        self.app.av_finalize.push(super::AvFinalize {
            handle,
            frames: 1,
            broke_off: None,
        });
        stop
    }

    /// One turn of the event loop after the player asked to quit.
    fn quit(&mut self) -> bool {
        self.app.ask_to_quit();
        self.app.about_to_quit()
    }
}

/// A save that cannot be written keeps the game, whichever way it is asked to go, and is
/// written once it can be.
#[test]
fn a_save_that_cannot_be_written_keeps_the_game() {
    type Go = fn(&mut Desk);
    let goes: [Go; 3] = [
        |d| d.app.close_rom(),
        |d| {
            let other = d.file("other.nes", &rom(2));
            d.app.load_rom_at(&other, 0);
        },
        |d| {
            let _ = d.quit();
        },
    ];
    for go in goes {
        let mut d = Desk::new();
        d.play();
        d.block_saves("battery", true);
        let before = d.app.emu.lock().installs();
        go(&mut d);
        assert!(!d.app.should_exit);
        assert_eq!(d.app.emu.lock().installs(), before, "the same game");
        let row = match d.rows() {
            [row @ LeaveRow::Save(_)] => row.clone(),
            other => panic!("{other:?}"),
        };
        // It cannot be written yet.
        d.app.answer_leaving(LeaveAnswer::Save(row.clone()));
        assert!(!d.app.about_to_quit());
        assert_eq!(d.rows().len(), 1);
        assert_eq!(d.app.emu.lock().installs(), before);
        // Now it can.
        d.block_saves("battery", false);
        d.app.answer_leaving(LeaveAnswer::Save(row));
        let quits = d.app.about_to_quit();
        assert!(d.app.ui.leave.is_none());
        assert!(quits || d.app.emu.lock().installs() != before, "it went");
        assert!(
            d.saved("battery").iter().any(|f| f[7] == 1),
            "with its save"
        );
    }
}

/// "Keep playing" changes nothing, and "go on" goes without it.
#[test]
fn the_player_may_stay_or_let_the_save_go() {
    let mut d = Desk::new();
    d.play();
    d.block_saves("battery", true);
    d.app.close_rom();
    d.app.answer_leaving(LeaveAnswer::Stay);
    assert!(d.has_game() && d.app.ui.leave.is_none());
    d.app.close_rom();
    d.app.answer_leaving(LeaveAnswer::GoOn);
    assert!(!d.has_game() && d.app.ui.leave.is_none());
    assert!(d.app.let_go.is_none(), "for that once");
}

/// Opening the running disk again builds the console from what the game has written by
/// then, though its save file is older or not there at all.
#[test]
fn a_disk_opened_again_has_its_latest_save() {
    let mut d = Desk::new();
    d.app.config.fds.bios_path = Some(d.file("bios.bin", &disk_game::bios()));
    let disk = d.file("game.fds", &disk_game::disk());
    d.app.load_rom_at(&disk, 0);
    disk_game::play(d.app.emu.lock().nes.as_mut().unwrap());
    assert_eq!(d.saved("fds-saves").len(), 0, "not written yet");
    let before = d.app.emu.lock().installs();
    d.app.load_rom_at(&disk, 0);
    let emu = d.app.emu.lock();
    assert_ne!(emu.installs(), before);
    let image = emu.nes.as_ref().unwrap().disk_image_bytes();
    drop(emu);
    assert!(disk_game::is_saved(&image), "in the new console");
    assert!(d.saved("fds-saves").iter().any(|f| disk_game::is_saved(f)));
}

/// Also when the player was asked about something else first, and the disk was written to
/// behind the question: "go on" lets go of that, and not of the disk.
#[test]
fn letting_go_of_a_project_keeps_the_disk() {
    let mut d = Desk::new();
    d.app.config.fds.bios_path = Some(d.file("bios.bin", &disk_game::bios()));
    let disk = d.file("game.fds", &disk_game::disk());
    d.app.load_rom_at(&disk, 0);
    let mut project =
        crate::tastudio::TasEditor::new(d.app.emu.lock().nes.as_ref().unwrap(), 1 << 20, 10);
    project.stamp_macro(0, &[rustynes_core::FrameInput::default(); 3]);
    d.app.editor_in_test = Some(project);
    d.app.load_rom_at(&disk, 0);
    assert_eq!(d.rows(), [LeaveRow::Project]);
    disk_game::play(d.app.emu.lock().nes.as_mut().unwrap());
    let before = d.app.emu.lock().installs();
    d.app.answer_leaving(LeaveAnswer::GoOn);
    let emu = d.app.emu.lock();
    assert_ne!(emu.installs(), before);
    let image = emu.nes.as_ref().unwrap().disk_image_bytes();
    assert!(disk_game::is_saved(&image), "in the new console");
}

/// Every movie that could not be written is there until it is saved or given up, and no
/// two copies of the program recover theirs under one name.
#[test]
fn no_kept_movie_takes_the_place_of_another() {
    let data = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        let mut d = Desk::new();
        d.app.data_dir = Some(data.path().into());
        d.play();
        let nowhere = d.file("plain", b"x").join("a.rnm");
        for frames in [3, 4] {
            d.record(frames);
            let movie = d.app.emu.lock().finish_recording().unwrap();
            d.app.write_movie(movie, &nowhere);
        }
        d.record(5);
        d.app.shut_down();
    }
    let mut frames: Vec<_> = std::fs::read_dir(data.path().join("recovered"))
        .unwrap()
        .map(|f| frames_in(&f.unwrap().path()))
        .collect();
    frames.sort_unstable();
    assert_eq!(frames, [3, 3, 4, 4, 5, 5]);
}

/// While a game is replaced the emulation thread runs no frame of the old one.
#[cfg(feature = "emu-thread")]
#[test]
fn the_game_stands_still_while_it_is_replaced() {
    use super::leave_ops::Leave;
    use crate::emu_thread::EmuThread;
    let mut d = Desk::new();
    d.play();
    d.app.emu_thread = Some(EmuThread::without_thread());
    let turn = |app: &App| app.emu_thread.as_ref().unwrap().turn(&app.emu);
    let still = d.app.may_leave_game(&Leave::CloseRom).expect("saved");
    assert!(!turn(&d.app));
    drop(still);
    assert!(turn(&d.app));
    // And it goes on when the player has to be asked.
    d.save_in_game(9);
    d.block_saves("battery", true);
    assert!(d.app.may_leave_game(&Leave::CloseRom).is_none());
    assert!(turn(&d.app));
}

/// So it does when the program ends: a frame between the last look at its save and the end
/// could write into a save that then fails, and nobody would be asked. When the quit does
/// not come about, the game goes on.
#[cfg(feature = "emu-thread")]
#[test]
fn no_frame_runs_between_the_last_save_and_the_end() {
    use crate::emu_thread::EmuThread;
    let mut d = Desk::new();
    d.play();
    d.app.emu_thread = Some(EmuThread::without_thread());
    let turn = |app: &App| {
        let thread = app.emu_thread.as_ref();
        thread.is_some_and(|t| t.turn(&app.emu))
    };
    assert!(turn(&d.app));
    d.save_in_game(9);
    d.block_saves("battery", true);
    assert!(!d.quit());
    assert!(turn(&d.app), "it goes on behind the question");
    d.app.answer_leaving(LeaveAnswer::Stay);
    d.block_saves("battery", false);
    // The quit takes the hold and gives it back, which clears one that was there.
    let control = std::sync::Arc::clone(d.app.emu_thread.as_ref().unwrap().control());
    control.set_changing_game(true);
    assert!(d.quit());
    assert!(!control.is_changing_game(), "the game was not held");
    assert!(!turn(&d.app), "a frame after the save");
    assert!(d.saved("battery").iter().any(|f| f[7] == 9));
}

/// A quit during a movie recording asks. The recording goes on until it is saved, and a
/// file that cannot be written loses nothing.
#[test]
fn a_quit_asks_about_the_movie() {
    let mut d = Desk::new();
    d.play();
    d.record(12);
    assert!(!d.quit());
    assert_eq!(d.rows(), [row(12, None)]);
    assert!(d.app.emu.lock().movie.is_recording(), "it goes on");
    // The chooser was cancelled.
    d.app.save_movie_to_leave(None, None);
    assert!(d.app.emu.lock().movie.is_recording());
    // A file in the place of the folder.
    let nowhere = d.file("plain", b"x").join("a.rnm");
    d.app.save_movie_to_leave(None, Some(&nowhere));
    assert!(!d.quit());
    assert_eq!(d.rows(), [row(12, Some(0))], "still there to be saved");
    let file = d.dir.path().join("a.rnm");
    d.app.save_movie_to_leave(Some(0), Some(&file));
    assert_eq!(frames_in(&file), 12);
    assert!(d.quit());
}

const fn row(frames: usize, kept: Option<usize>) -> LeaveRow {
    LeaveRow::Movie { frames, kept }
}

fn frames_in(file: &Path) -> usize {
    rustynes_core::Movie::deserialize(&std::fs::read(file).unwrap())
        .unwrap()
        .len()
}

/// A movie that cannot be written when it is stopped is offered again, on its own.
#[test]
fn a_movie_that_cannot_be_written_is_offered_again() {
    let mut d = Desk::new();
    d.play();
    d.record(5);
    let movie = d.app.emu.lock().finish_recording().unwrap();
    let nowhere = d.file("plain", b"x").join("a.rnm");
    d.app.write_movie(movie, &nowhere);
    d.app.offer_kept_movie();
    assert_eq!(d.rows(), [row(5, Some(0))]);
    assert!(!d.app.ui.leave.as_ref().unwrap().quitting);
    let file = d.dir.path().join("a.rnm");
    // "Keep playing" keeps it, and the next recording asks again before it starts.
    d.app.answer_leaving(LeaveAnswer::Stay);
    d.app.handle_movie_record_toggle();
    d.app.handle_movie_branch();
    assert!(!d.app.emu.lock().movie.is_recording());
    assert_eq!(d.rows(), [row(5, Some(0))]);
    d.app.save_movie_to_leave(Some(0), Some(&file));
    d.app.settle_leaving();
    assert_eq!(frames_in(&file), 5);
    assert!(d.app.ui.leave.is_none() && d.has_game());
}

/// A `TAStudio` project counts as unsaved until it is in a file, and again after a change.
#[test]
fn a_changed_project_is_asked_about() {
    use rustynes_core::FrameInput;
    let mut d = Desk::new();
    d.play();
    let editor = |app: &App| {
        crate::tastudio::TasEditor::new(app.emu.lock().nes.as_ref().unwrap(), 1 << 20, 10)
    };
    d.app.editor_in_test = Some(editor(&d.app));
    assert_eq!(d.app.unsaved_project(), None, "an empty one is no work");
    let ed = d.app.editor_in_test.as_mut().unwrap();
    ed.stamp_macro(0, &[FrameInput::default(); 3]);
    assert!(!d.quit());
    assert_eq!(d.rows(), [LeaveRow::Project]);
    d.app.close_rom();
    assert!(d.has_game());
    let bytes = d.app.unsaved_project().expect("unsaved");
    d.app.project_is_in_file(&bytes);
    assert!(d.quit());
    let ed = d.app.editor_in_test.as_mut().unwrap();
    ed.set_marker(1, "here");
    assert!(d.app.unsaved_project().is_some());
}

/// The loop ended without a quit: nobody could be asked, so what is unsaved is written to
/// the data directory. After "quit without saving" it is not.
#[test]
fn what_nobody_was_asked_about_is_recovered() {
    for let_go in [false, true] {
        let mut d = Desk::new();
        d.play();
        d.record(7);
        if let_go {
            assert!(!d.quit());
            d.app.answer_leaving(LeaveAnswer::GoOn);
            assert!(d.app.about_to_quit());
        }
        d.app.shut_down();
        d.app.shut_down();
        assert_eq!(d.saved("recovered").len(), usize::from(!let_go));
        assert_eq!(d.saved("battery").len(), 1, "the save either way");
    }
}

/// An A/V recording does not outlive its game, and is finished on a quit. What became of
/// it is up to ffmpeg, which may not be there: then the captures are.
#[cfg(feature = "av-record")]
#[test]
fn an_av_recording_ends_with_its_game_and_is_kept() {
    type Go = fn(&mut Desk);
    let goes: [Go; 3] = [
        |d| d.app.close_rom(),
        |d| d.app.load_rom_at(&d.dir.path().join("game.nes"), 0),
        // The question stands until the encode is done, and then it goes by itself.
        |d| {
            let mut asked = false;
            let mut quits = d.quit();
            while !quits {
                asked = true;
                assert_eq!(d.rows(), [LeaveRow::Encoding]);
                std::thread::yield_now();
                d.app.poll_av_finalize(false);
                quits = d.app.about_to_quit();
            }
            assert!(asked);
        },
    ];
    for go in goes {
        let mut d = Desk::new();
        d.play();
        let out = d.dir.path().join("av/take.mkv");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        let params = crate::av_record::AvParams::new(
            out.clone(),
            44_100,
            60_099,
            1_000,
            crate::av_record::AvRecordOptions::default(),
        );
        let recorder = crate::av_record::AvRecorder::open(params).unwrap();
        d.app.emu.lock().av_recorder = Some(recorder);
        d.app.av_armed = true;
        for _ in 0..10 {
            d.app.produce_one_frame();
        }
        go(&mut d);
        assert!(d.app.emu.lock().av_recorder.is_none(), "it ended");
        d.app.shut_down();
        let left: Vec<_> = std::fs::read_dir(out.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.metadata().unwrap().len())
            .collect();
        assert!(left.len() == 1 || left.len() == 2, "{left:?}");
        assert!(left.iter().all(|len| *len > 0), "{left:?}");
    }
}

/// F7 and F8 do not throw a recording away.
#[test]
fn a_movie_key_does_not_end_a_recording() {
    let mut d = Desk::new();
    d.play();
    d.record(3);
    let same = |d: &Desk| {
        let emu = d.app.emu.lock();
        assert!(emu.movie.is_recording());
        assert_eq!(emu.movie.status().cursor, 3, "the same one");
    };
    d.app.handle_movie_branch();
    // First: a build that lets this through would open a file chooser below.
    same(&d);
    d.app.handle_movie_play_toggle();
    same(&d);
}

/// "Keep playing" also takes back a quit that was about to go on by itself, and lets go of
/// nothing for later.
#[test]
fn staying_takes_the_quit_back() {
    let mut d = Desk::new();
    d.play();
    d.save_in_game(9);
    d.block_saves("battery", true);
    assert!(!d.quit());
    d.block_saves("battery", false);
    // As when what it waited for has ended, before the player answers.
    d.app.settle_leaving();
    d.app.answer_leaving(LeaveAnswer::Stay);
    assert!(!d.app.about_to_quit(), "it quits all the same");
    assert!(d.app.let_go.is_none());
}

/// Letting go of one thing is not letting go of a save that fails only then.
#[test]
fn a_save_that_fails_only_now_is_asked_about() {
    let mut d = Desk::new();
    d.play();
    d.record(4);
    assert!(!d.quit());
    assert_eq!(d.rows().len(), 1, "the movie");
    d.save_in_game(9);
    d.block_saves("battery", true);
    d.app.answer_leaving(LeaveAnswer::GoOn);
    assert!(!d.app.about_to_quit(), "the save went without a word");
    // The movie is on the list again: the next answer is for the list as it is read.
    assert!(matches!(
        d.rows(),
        [LeaveRow::Movie { .. }, LeaveRow::Save(_)] | [LeaveRow::Save(_), LeaveRow::Movie { .. }]
    ));
    d.app.answer_leaving(LeaveAnswer::GoOn);
    assert!(d.app.about_to_quit(), "it asks for ever: {:?}", d.rows());
}

/// Two movies of one length are two: the row that is pressed is the one that is saved.
#[test]
fn the_movie_that_is_picked_is_the_one_saved() {
    let mut d = Desk::new();
    d.play();
    let nowhere = d.file("plain", b"x").join("a.rnm");
    let mut starts = Vec::new();
    for value in [1, 2] {
        d.record(6);
        let mut movie = d.app.emu.lock().finish_recording().unwrap();
        movie.frames[0].p1 = rustynes_core::Buttons::from_bits_truncate(value);
        starts.push(movie.frames[0].p1);
        d.app.write_movie(movie, &nowhere);
    }
    d.record(6);
    assert!(!d.quit());
    let kept = [Some(0), Some(1), None].map(|kept| row(6, kept));
    assert_eq!(d.rows(), kept);
    let file = d.dir.path().join("second.rnm");
    d.app.save_movie_to_leave(Some(1), Some(&file));
    let saved = rustynes_core::Movie::deserialize(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved.frames[0].p1, starts[1]);
    assert!(d.app.emu.lock().movie.is_recording(), "the other goes on");
    assert_eq!(d.app.kept_movies.len(), 1);
}

/// Permission to lose something is for one leave. The quit it was given for does not come
/// about, because the save fails only then; the player closes the game instead; and what
/// they do after that is asked about again, and recovered.
#[test]
fn permission_does_not_outlive_its_quit() {
    let mut d = Desk::new();
    d.play();
    d.record(4);
    assert!(!d.quit());
    d.save_in_game(9);
    d.block_saves("battery", true);
    d.app.answer_leaving(LeaveAnswer::GoOn);
    assert!(!d.app.about_to_quit());
    d.block_saves("battery", false);
    // The recording is the old game's, and has its own way out.
    drop(d.app.emu.lock().finish_recording());
    d.app.close_rom();
    assert!(!d.has_game());
    d.play();
    d.record(5);
    assert!(!d.quit(), "it quits without a word");
    assert_eq!(d.rows(), [row(5, None)]);
    d.app.answer_leaving(LeaveAnswer::Stay);
    d.app.shut_down();
    assert_eq!(d.saved("recovered").len(), 1);
}

/// Nor a try that ends before it comes to the question: the file to open has gone. The game
/// stays, with its work, and the list of what would be lost does not.
#[test]
fn permission_ends_with_an_open_that_fails() {
    let mut d = Desk::new();
    d.play();
    d.record(4);
    let mut ed =
        crate::tastudio::TasEditor::new(d.app.emu.lock().nes.as_ref().unwrap(), 1 << 20, 10);
    ed.stamp_macro(0, &[rustynes_core::FrameInput::default(); 3]);
    d.app.editor_in_test = Some(ed);
    let path = d.file("other.nes", &rom(1));
    d.app.load_rom_at(&path, 0);
    assert_eq!(d.rows(), [LeaveRow::Project]);
    std::fs::remove_file(&path).unwrap();
    d.app.answer_leaving(LeaveAnswer::GoOn);
    assert!(d.has_game());
    assert!(d.app.ui.leave.is_none(), "its buttons do nothing any more");
    d.file("other.nes", &rom(1));
    d.app.load_rom_at(&path, 0);
    assert_eq!(d.rows(), [LeaveRow::Project], "not asked");
    std::fs::remove_file(&path).unwrap();
    d.app.answer_leaving(LeaveAnswer::GoOn);
    d.app.shut_down();
    assert_eq!(d.saved("recovered").len(), 2, "the movie and the project");
}

/// The same for every leave, every answer to it and every leave that may follow: one after
/// those, with work that is not saved, asks.
#[test]
fn after_any_answer_a_later_leave_asks_again() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Way {
        Quit,
        Close,
        Open,
        No,
    }
    let project = |d: &mut Desk| {
        let mut ed =
            crate::tastudio::TasEditor::new(d.app.emu.lock().nes.as_ref().unwrap(), 1 << 20, 10);
        ed.stamp_macro(0, &[rustynes_core::FrameInput::default(); 3]);
        d.app.editor_in_test = Some(ed);
    };
    // Returns whether the program ends.
    let go = |d: &mut Desk, way: Way| -> bool {
        match way {
            Way::Quit => return d.quit(),
            Way::Close => d.app.close_rom(),
            Way::Open => {
                let path = d.file("game.nes", &rom(1));
                d.app.load_rom_at(&path, 0);
            }
            Way::No => {}
        }
        false
    };
    let mut walked = 0;
    for first in [Way::Quit, Way::Close, Way::Open] {
        for answer in [LeaveAnswer::GoOn, LeaveAnswer::Stay] {
            // Whether the save fails between the question and the answer.
            for fails in [false, true] {
                for next in [Way::No, Way::Quit, Way::Close, Way::Open] {
                    for last in [Way::Quit, Way::Close, Way::Open] {
                        let name = format!("{first:?} {answer:?} {fails} {next:?} {last:?}");
                        let mut d = Desk::new();
                        d.play();
                        project(&mut d);
                        assert!(!go(&mut d, first), "{name}");
                        assert_eq!(d.rows(), [LeaveRow::Project], "{name}");
                        if fails {
                            d.save_in_game(9);
                            d.block_saves("battery", true);
                        }
                        d.app.answer_leaving(answer.clone());
                        let ends = d.app.about_to_quit();
                        if fails {
                            assert!(!ends, "{name}: the save went without a word");
                            d.block_saves("battery", false);
                        }
                        if ends || go(&mut d, next) {
                            continue;
                        }
                        // A game again, with work that nobody has been asked about.
                        // A question that stands is not answered: a file is dropped on it.
                        d.app.editor_in_test = None;
                        d.play();
                        project(&mut d);
                        assert!(!go(&mut d, last), "{name}: it ends");
                        assert_eq!(d.rows(), [LeaveRow::Project], "{name}: not asked");
                        walked += 1;
                    }
                }
            }
        }
    }
    assert!(walked > 100, "{walked}");
}

/// A quit that waits for an encode shows that it does, also after "quit without saving",
/// and what was let go of is not asked about a second time when it is done.
#[cfg(feature = "av-record")]
#[test]
fn a_quit_waits_for_an_encode_in_sight() {
    let mut d = Desk::new();
    d.play();
    d.record(4);
    let stop = d.encode();
    assert!(!d.quit());
    assert_eq!(d.rows(), [row(4, None), LeaveRow::Encoding]);
    d.app.answer_leaving(LeaveAnswer::GoOn);
    assert!(!d.app.about_to_quit(), "the window would stand still");
    assert_eq!(d.rows(), [LeaveRow::Encoding]);
    drop(stop);
    d.app.poll_av_finalize(true);
    assert!(d.app.about_to_quit(), "{:?}", d.rows());
}

/// While a quit waits for an encode the game goes on. What was let go of for it is not let
/// go of for another leave, nor after "keep playing", nor if the program ends in some other
/// way meanwhile, nor is a movie begun since.
#[cfg(feature = "av-record")]
#[test]
fn what_happens_during_the_encode_is_not_let_go_of() {
    type Then = fn(&mut Desk);
    let project = |d: &mut Desk| {
        let nes = d.app.emu.lock().nes.take().unwrap();
        let mut ed = crate::tastudio::TasEditor::new(&nes, 1 << 20, 10);
        d.app.emu.lock().nes = Some(nes);
        ed.stamp_macro(0, &[rustynes_core::FrameInput::default(); 3]);
        d.app.editor_in_test = Some(ed);
    };
    let cases: [(&str, Then); 4] = [
        ("closes the game", |d| {
            d.app.close_rom();
            assert_eq!(d.rows(), [LeaveRow::Project]);
        }),
        ("keeps playing", |d| {
            d.app.answer_leaving(LeaveAnswer::Stay);
            assert!(!d.quit());
            assert_eq!(
                d.rows(),
                [LeaveRow::Project, row(8, None), LeaveRow::Encoding]
            );
        }),
        ("records another", |d| {
            drop(d.app.emu.lock().finish_recording());
            d.record(3);
            assert!(!d.quit());
            assert_eq!(
                d.rows(),
                [LeaveRow::Project, row(3, None), LeaveRow::Encoding]
            );
        }),
        ("is ended", |d| {
            d.app.shut_down();
            assert_eq!(d.saved("recovered").len(), 2);
        }),
    ];
    for (name, then) in cases {
        println!("{name}");
        let mut d = Desk::new();
        d.play();
        d.record(8);
        project(&mut d);
        let stop = d.encode();
        assert!(!d.quit());
        d.app.answer_leaving(LeaveAnswer::GoOn);
        assert!(!d.app.about_to_quit());
        assert_eq!(d.rows(), [LeaveRow::Encoding]);
        drop(stop);
        then(&mut d);
    }
}
