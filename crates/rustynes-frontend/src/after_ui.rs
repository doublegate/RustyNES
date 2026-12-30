//! v3.8.2 (S3.6): file work a panel asks for, done after the interface pass.
//!
//! The egui pass draws panels that read the console, so for as long as one of
//! those is open the pass holds the emulator lock (`App`'s `needs_nes` branch).
//! Until v3.8.2 nine buttons in those panels opened a file chooser there and then,
//! and every settings, cheat and per-game save wrote its file there, `fsync`
//! included. The emulation thread stood still, sound and all, for as long as the
//! player browsed.
//!
//! So a panel does not touch a file or open a chooser. It queues what is to be
//! done, together with everything that needs, copied out of the console while the
//! lock is there anyway, and `App` runs the queue when the pass is over and the
//! lock is dropped ([`run`], from `about_to_wait`, where nothing can hold it).
//!
//! * [`Chooser::ask`]: a chooser and what follows it. It runs on a thread of its
//!   own, so the window goes on too: with display-synchronised pacing it is the
//!   window's thread that runs the game. macOS allows a chooser on the main thread
//!   only, so there it runs inline, with the lock free.
//! * [`write()`]: a short write whose order matters (two quick edits of a
//!   cheat list must not land the wrong way round). On the window's thread, in the
//!   order asked for.
//! * [`save_config`]: `config.toml`. However many controls ask in one pass, it is
//!   written once.
//!
//! ## What becomes of the outcome
//!
//! Whoever asks hands over the second half with the first: `then`, which gets the
//! outcome and the panels' state ([`Panels`]). A panel does not come back for it.
//! In the first version of this module each did, while it was drawn, and that was
//! wrong in three ways: an outcome could reach another game than it was for, wait
//! for ever in a window that had been closed, or meet a newer request of the same
//! button. So:
//!
//! * [`For`] says whose it is, and [`settle`] throws an outcome away whose game no
//!   longer runs;
//! * `App` settles all of them in one place, in the same turn as a write, whatever
//!   windows are open, and before it changes the game;
//! * the outcome belongs to the request that made it, and there is no slot for two
//!   of them to share.
//!
//! Debug builds refuse the old way: the pass is marked ([`UiPass`]), and a chooser
//! or an atomic write inside one is a failed assertion.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustynes_core::Nes;

use crate::debugger::Panels;

/// Whose an outcome is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// The program's, whichever game runs: a setting, a file the player named.
    Program,
    /// That of the game with this SHA-256, and no other's: its cheats, its row in the
    /// ROM database, a measurement of it.
    Game([u8; 32]),
}

impl For {
    /// The game in `nes`.
    #[must_use]
    pub const fn game(nes: &Nes) -> Self {
        Self::Game(*nes.rom_sha256())
    }
}

/// Work that has been done, and what is to follow from it.
struct Outcome {
    whose: For,
    then: Box<dyn FnOnce(&mut Panels<'_>) + Send>,
}

type Job = Box<dyn FnOnce() -> Outcome + Send>;
/// Told how the save of the config went.
type SaveThen = Box<dyn FnOnce(Result<(), String>, &mut Panels<'_>) + Send>;

/// What the window's thread shares with the choosers'.
#[derive(Default)]
struct Shared {
    /// Not settled yet, in the order they came about.
    outcomes: Mutex<Vec<Outcome>>,
    /// How many files the player has chosen whose reading or writing is not over.
    accepted: Mutex<usize>,
    /// `accepted` went down.
    done: Condvar,
}

fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the passes since the last [`run`] have asked for.
#[derive(Default)]
struct Queue {
    choosers: Vec<Job>,
    writes: Vec<Job>,
    save: bool,
    /// Who wants to know how the save went.
    save_thens: Vec<(For, SaveThen)>,
}

thread_local! {
    static QUEUE: RefCell<Queue> = RefCell::default();
    static IN_PASS: Cell<bool> = const { Cell::new(false) };
    static SHARED: RefCell<Arc<Shared>> = RefCell::default();
    /// On a chooser's thread while its job runs, and whether a file has been chosen.
    static CHOOSING: RefCell<Option<(Arc<Shared>, bool)>> = const { RefCell::new(None) };
}

/// Marks an interface pass on this thread for as long as it lives.
#[derive(Debug)]
pub struct UiPass {
    outer: bool,
}

impl UiPass {
    /// Begin the pass.
    #[must_use]
    pub fn enter() -> Self {
        Self {
            outer: IN_PASS.replace(true),
        }
    }
}

impl Drop for UiPass {
    fn drop(&mut self) {
        IN_PASS.set(self.outer);
    }
}

/// Fail a debug build when called from inside an interface pass. `what` is what
/// must not happen there.
pub fn not_in_a_pass(what: &str) {
    debug_assert!(
        !IN_PASS.get(),
        "{what} inside an interface pass, which can hold the emulator lock: \
         queue it with `after_ui` instead"
    );
}

/// A button that opens a chooser: it knows whether its chooser is still open.
#[derive(Debug, Default)]
pub struct Chooser(Arc<()>);

impl Chooser {
    /// Whether what the last press asked for is not over yet. A panel whose state the
    /// outcome will replace takes no edits meanwhile.
    #[must_use]
    pub fn is_open(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }

    /// Queue a chooser and the reading or writing that follows it (`job`), and what
    /// that means for the panels (`then`). Pressing the button again while the chooser
    /// is open does nothing.
    pub fn ask<T: Send + 'static>(
        &self,
        whose: For,
        job: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(T, &mut Panels<'_>) + Send + 'static,
    ) {
        if self.is_open() {
            return;
        }
        // Lives as long as the job, and then as the outcome. A job that dies takes it
        // along, and the button works again.
        let open = Arc::clone(&self.0);
        let job = outcome_of(whose, job, move |value, panels| {
            drop(open);
            then(value, panels);
        });
        QUEUE.with_borrow_mut(|q| q.choosers.push(job));
    }
}

/// Queue a write, and what follows from how it went. Every one asked for is done, in
/// order.
pub fn write<T: Send + 'static>(
    whose: For,
    job: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T, &mut Panels<'_>) + Send + 'static,
) {
    let job = outcome_of(whose, job, then);
    QUEUE.with_borrow_mut(|q| q.writes.push(job));
}

fn outcome_of<T: Send + 'static>(
    whose: For,
    job: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T, &mut Panels<'_>) + Send + 'static,
) -> Job {
    Box::new(move || {
        let value = job();
        Outcome {
            whose,
            then: Box::new(move |panels| then(value, panels)),
        }
    })
}

/// Have `config.toml` written once this pass is over. A failure is printed.
pub fn save_config() {
    QUEUE.with_borrow_mut(|q| q.save = true);
}

/// [`save_config`], and hand `then` how it went.
pub fn save_config_and_tell(
    whose: For,
    then: impl FnOnce(Result<(), String>, &mut Panels<'_>) + Send + 'static,
) {
    QUEUE.with_borrow_mut(|q| {
        q.save = true;
        q.save_thens.push((whose, Box::new(then)));
    });
}

/// Whether there is something for [`run`] to do.
#[must_use]
pub fn is_queued() -> bool {
    QUEUE.with_borrow(|q| q.save || !q.writes.is_empty() || !q.choosers.is_empty())
}

/// Whether there is something for [`settle`] to do.
#[must_use]
pub fn is_unsettled() -> bool {
    SHARED.with_borrow(|s| !locked(&s.outcomes).is_empty())
}

/// Do what follows from the work that is done. Nothing does for a game that no longer
/// runs.
pub fn settle(panels: &mut Panels<'_>) {
    let running = panels.game();
    let outcomes = SHARED.with_borrow(|s| core::mem::take(&mut *locked(&s.outcomes)));
    for Outcome { whose, then } in outcomes {
        if whose == For::Program || Some(whose) == running {
            then(panels);
        }
    }
}

/// There are no panels: nothing follows from anything.
pub fn forget_outcomes() {
    SHARED.with_borrow(|s| locked(&s.outcomes).clear());
}

/// What [`run`] does with the choosers asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choosers {
    /// Open them.
    Open,
    /// Nobody is left to answer one: the program ends.
    Drop,
}

/// Do what was queued. The caller holds no lock.
///
/// `save` writes `config.toml`. `wake` makes the window's thread take another turn, in
/// which it settles; it is called from a chooser's thread. What the writes and the save
/// led to can be settled when this returns.
pub fn run(
    choosers: Choosers,
    save: impl FnOnce() -> Result<(), String>,
    wake: impl Fn() + Clone + Send + 'static,
) {
    if is_queued() {
        not_in_a_pass("the queue was run");
    }
    let queue = QUEUE.take();
    let shared = SHARED.with_borrow(Arc::clone);
    for write in queue.writes {
        let outcome = write();
        locked(&shared.outcomes).push(outcome);
    }
    if queue.save {
        let result = save();
        if let Err(e) = &result {
            eprintln!("rustynes: failed to save config: {e}");
        }
        for (whose, then) in queue.save_thens {
            let result = result.clone();
            locked(&shared.outcomes).push(Outcome {
                whose,
                then: Box::new(move |panels| then(result, panels)),
            });
        }
    }
    if choosers == Choosers::Drop {
        return;
    }
    for chooser in queue.choosers {
        let (wake, shared) = (wake.clone(), Arc::clone(&shared));
        let job = move || {
            choose(&shared, chooser);
            wake();
        };
        if cfg!(target_os = "macos") {
            job();
        } else if let Err(e) = std::thread::Builder::new()
            .name("rustynes-chooser".into())
            .spawn(job)
        {
            eprintln!("rustynes: the file chooser could not be opened: {e}");
        }
    }
}

/// Run a chooser's `job` on this thread. From the moment a file is chosen until the
/// outcome is there, [`wait_for_accepted`] waits for it.
fn choose(shared: &Arc<Shared>, job: Job) {
    /// Also when the job panics.
    struct Over;
    impl Drop for Over {
        fn drop(&mut self) {
            if let Some((shared, true)) = CHOOSING.take() {
                *locked(&shared.accepted) -= 1;
                shared.done.notify_all();
            }
        }
    }
    CHOOSING.set(Some((Arc::clone(shared), false)));
    let _over = Over;
    let outcome = job();
    locked(&shared.outcomes).push(outcome);
}

/// The player has chosen a file: what is done with it now is not given up when the
/// program ends.
fn accepted() {
    CHOOSING.with_borrow_mut(|choosing| {
        if let Some((shared, counted @ false)) = choosing {
            *locked(&shared.accepted) += 1;
            *counted = true;
        }
    });
}

/// The program ends: wait until every file the player has chosen is read or written,
/// for `limit` at most. A chooser still open is not waited for. Returns how many were
/// not done in time.
#[must_use]
pub fn wait_for_accepted(limit: Duration) -> usize {
    let shared = SHARED.with_borrow(Arc::clone);
    let waiting = locked(&shared.accepted);
    let (left, _) = shared
        .done
        .wait_timeout_while(waiting, limit, |n| *n > 0)
        .unwrap_or_else(PoisonError::into_inner);
    *left
}

/// Ask for a file to open. For use inside [`Chooser::ask`].
#[must_use]
pub fn choose_file(filter: &str, extensions: &[&str]) -> Option<PathBuf> {
    not_in_a_pass("a file chooser was opened");
    let path = crate::dialogs::FileDialog::new()
        .add_filter(filter, extensions)
        .pick_file()?;
    accepted();
    Some(path)
}

/// Ask where to save a file. For use inside [`Chooser::ask`].
#[must_use]
pub fn choose_where_to_save(
    title: Option<&str>,
    filter: &str,
    extensions: &[&str],
    name: &str,
) -> Option<PathBuf> {
    not_in_a_pass("a file chooser was opened");
    let mut dialog = crate::dialogs::FileDialog::new()
        .add_filter(filter, extensions)
        .set_file_name(name);
    if let Some(title) = title {
        dialog = dialog.set_title(title);
    }
    let path = dialog.save_file()?;
    accepted();
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debugger::PanelStates;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{Receiver, channel};

    const LONG: Duration = Duration::from_secs(60);

    /// Drop what earlier tests left. With `--test-threads=1` they all run on one
    /// thread, and the queue is the thread's.
    fn nothing_queued() {
        drop(QUEUE.take());
        SHARED.set(Arc::default());
    }

    fn no_save() -> Result<(), String> {
        panic!("nobody asked for a save")
    }

    fn game(byte: u8) -> Nes {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        rom.extend([byte; 0x4000]);
        rom.extend([0u8; 0x2000]);
        Nes::from_rom(&rom).expect("loads")
    }

    fn settled(nes: Option<&mut Nes>) {
        settle(&mut PanelStates::default().panels(nes));
    }

    /// The acceptance of S3.6. A panel asks for a chooser in a pass that holds the
    /// emulator lock. While the chooser is open the lock is free, the window's
    /// thread is free, and the game runs.
    #[test]
    #[cfg_attr(target_os = "macos", ignore = "the chooser is inline there")]
    fn the_game_runs_while_a_chooser_is_open() {
        nothing_queued();
        let emu = crate::emu::EmuHandle::new(crate::emu::EmuCore::new());
        let button = Chooser::default();
        let (opened, is_open) = channel();
        let (close, closed) = channel::<()>();
        let (say, said) = channel();
        let (say_too, _said_too) = channel();
        {
            let _lock = emu.lock();
            let _pass = UiPass::enter();
            button.ask(
                For::Program,
                move || {
                    not_in_a_pass("this thread runs no pass, so this must be allowed");
                    opened.send(()).expect("the test waits");
                    closed.recv_timeout(LONG).expect("closed");
                    7
                },
                move |n, _| say.send(n).expect("the test waits"),
            );
            assert!(is_open.try_recv().is_err(), "nothing opens inside the pass");
        }
        let (woken, wakes) = channel();
        run(Choosers::Open, no_save, move || {
            let _ = woken.send(());
        });
        is_open.recv_timeout(LONG).expect("it opens");
        // Open, and here we are: the window's thread, with the lock to be had.
        assert!(emu.try_lock().is_some());
        assert!(button.is_open() && !is_unsettled());
        // A second press meanwhile is not a second chooser.
        button.ask(
            For::Program,
            || 8,
            move |n: i32, _| say_too.send(n).unwrap(),
        );
        assert!(!is_queued(), "a second chooser");
        close.send(()).expect("it waits");
        wakes.recv_timeout(LONG).expect("the window is woken");
        assert!(is_unsettled());
        settled(None);
        assert_eq!(said.try_iter().collect::<Vec<_>>(), [7]);
        assert!(!button.is_open(), "it can be pressed again");
    }

    #[test]
    fn writes_are_done_in_order_and_the_config_once() {
        nothing_queued();
        let done = Arc::new(Mutex::new(Vec::new()));
        let (say, said) = channel();
        {
            let _pass = UiPass::enter();
            for n in [1, 2, 3] {
                let (done, say) = (Arc::clone(&done), say.clone());
                write(
                    For::Program,
                    move || {
                        done.lock().unwrap().push(n);
                        n
                    },
                    move |n, _| say.send(Ok(n)).unwrap(),
                );
            }
            save_config();
            for _ in 0..2 {
                let say = say.clone();
                save_config_and_tell(For::Program, move |r, _| say.send(Err(r)).unwrap());
            }
        }
        assert!(done.lock().unwrap().is_empty());
        let saves = AtomicU32::new(0);
        run(
            Choosers::Open,
            || {
                saves.fetch_add(1, Ordering::Relaxed);
                Err("disk full".into())
            },
            || panic!("the caller settles, there is nobody to wake"),
        );
        assert_eq!(*done.lock().unwrap(), [1, 2, 3]);
        assert_eq!(saves.load(Ordering::Relaxed), 1);
        assert!(said.try_recv().is_err(), "not before it is settled");
        settled(None);
        let full = || Err(Err("disk full".to_string()));
        let expected = [Ok(1), Ok(2), Ok(3), full(), full()];
        assert_eq!(said.try_iter().collect::<Vec<_>>(), expected);
        assert!(!is_queued() && !is_unsettled());
    }

    /// An outcome reaches the game it is for. Another one, or none, never hears of it,
    /// also not when the first comes back later.
    #[test]
    fn an_outcome_is_for_one_game() {
        nothing_queued();
        let (mut a, mut b) = (game(0xEA), game(0x4C));
        let (say, said) = channel();
        let ask = |of: &Nes| {
            for (whose, name) in [(For::game(of), "game"), (For::Program, "program")] {
                let (say, too) = (say.clone(), say.clone());
                write(whose, || (), move |(), _| say.send(name).unwrap());
                save_config_and_tell(whose, move |_, _| too.send(name).unwrap());
            }
            run(Choosers::Open, || Ok(()), || {});
        };
        let heard = |from: &Receiver<&'static str>| from.try_iter().collect::<Vec<_>>();
        ask(&a);
        settled(Some(&mut a));
        assert_eq!(heard(&said), ["game", "program", "game", "program"]);
        ask(&a);
        settled(Some(&mut b));
        settled(Some(&mut a));
        assert_eq!(heard(&said), ["program"; 2]);
        ask(&a);
        settled(None);
        assert_eq!(heard(&said), ["program"; 2]);
    }

    /// Work that never answers leaves a button that can be pressed again.
    #[test]
    fn a_job_that_dies_frees_its_button() {
        nothing_queued();
        let button = Chooser::default();
        button.ask(For::Program, || (), |(), _| {});
        assert!(button.is_open());
        drop(QUEUE.take());
        assert!(!button.is_open());
        button.ask(For::Program, || panic!("it dies"), |(), _| {});
        let job = QUEUE.take().choosers.pop().expect("asked for");
        let shared = SHARED.with_borrow(Arc::clone);
        std::thread::spawn(move || choose(&shared, job))
            .join()
            .expect_err("it died");
        assert!(!button.is_open() && !is_unsettled());
        assert_eq!(wait_for_accepted(Duration::ZERO), 0);
    }

    /// When the program ends, a file the player has chosen is still read or written to
    /// the end; a chooser nobody has answered is not waited for, and none is opened.
    #[test]
    #[cfg_attr(target_os = "macos", ignore = "the chooser is inline there")]
    fn what_the_player_has_chosen_is_finished() {
        nothing_queued();
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("export");
        let (export, unanswered, late) =
            (Chooser::default(), Chooser::default(), Chooser::default());
        let (choose, chosen) = channel();
        let (go, wait) = channel::<()>();
        let (_never, answer) = channel::<()>();
        let to = file.clone();
        export.ask(
            For::Program,
            move || {
                accepted();
                choose.send(()).unwrap();
                wait.recv_timeout(LONG).unwrap();
                std::thread::sleep(Duration::from_millis(50));
                std::fs::write(to, b"whole").unwrap();
            },
            |(), _| {},
        );
        unanswered.ask(For::Program, move || answer.recv().is_ok(), |_, _| {});
        run(Choosers::Open, no_save, || {});
        chosen.recv_timeout(LONG).expect("chosen");
        assert_eq!(wait_for_accepted(Duration::from_millis(20)), 1, "a bound");
        assert!(!file.exists());
        late.ask(For::Program, || panic!("opened at the end"), |(), _| {});
        run(Choosers::Drop, no_save, || {});
        assert!(!late.is_open());
        go.send(()).unwrap();
        assert_eq!(wait_for_accepted(LONG), 0);
        assert_eq!(std::fs::read(&file).unwrap(), b"whole");
        assert!(is_unsettled() && unanswered.is_open());
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "inside an interface pass")]
    fn a_write_inside_a_pass_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let _pass = UiPass::enter();
        let _ = crate::atomic_write::write_atomic(&dir.path().join("x"), b"x");
    }

    /// No panel opens a chooser or writes a file itself. The assertion above says
    /// so when one tries; this says so when nobody has pressed the button.
    #[test]
    fn no_panel_does_its_own_file_work() {
        // The save-state files are read by `read_slots`, which `App` calls before the pass.
        let states = include_str!("save_states_ui.rs");
        assert_eq!(states.matches("save_state::slot_meta(").count(), 1);
        let app = include_str!("app.rs");
        let read = app.find("self.save_states_ui.read_slots(").expect("read");
        assert!(read < app.find("save_states_ui.show(").expect("shown"));
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src.join("ui_shell.rs"), src.join("save_states_ui.rs")];
        for entry in std::fs::read_dir(src.join("debugger")).expect("there") {
            let path = entry.expect("readable").path();
            if path.extension().is_some_and(|x| x == "rs") {
                files.push(path);
            }
        }
        assert!(files.len() > 40, "{} files", files.len());
        let mut found = Vec::new();
        let has_word = crate::dialogs::has_word;
        for file in files {
            let text = std::fs::read_to_string(&file).expect("text");
            let production = text.split("\n#[cfg(test)]\nmod ").next().expect("one");
            for (n, line) in production.lines().enumerate() {
                let code = line.split("//").next().expect("one");
                // This one runs as a queued write, and asserts that it does.
                if file.ends_with("debugger/header_editor.rs") && code.contains("OpenOptions") {
                    assert!(production.contains("not_in_a_pass(\"a ROM's header was written\")"));
                    continue;
                }
                // The achievements' pictures come from the network, for no game's state.
                if file.ends_with("debugger/badge_cache.rs")
                    && ["thread::", "mpsc::"].iter().any(|w| code.contains(w))
                {
                    continue;
                }
                // So do these, in one place (`TableEdit::write`).
                let edits_table = ["upsert_user_entry(", "remove_user_entry("];
                if file.ends_with("debugger/game_db_panel.rs")
                    && edits_table.iter().any(|w| code.contains(w))
                {
                    let guard = "not_in_a_pass(\"the ROM database was written\")";
                    let write = production.find(guard).expect("guarded");
                    for w in edits_table {
                        assert_eq!(production.matches(w).count(), 1, "{w}");
                        assert!(production.find(w).expect("there") > write, "{w}");
                    }
                    continue;
                }
                if [
                    "OpenOptions::new(",
                    "config.save()",
                    "fs::write(",
                    "File::create(",
                    "temp_dir(",
                    "load_from_slot(",
                    "upsert_user_entry(",
                    "remove_user_entry(",
                    // And what it does elsewhere than in the pass goes through this
                    // module, which knows whose it is and when to settle it.
                    "thread::spawn",
                    "thread::Builder",
                    "mpsc::",
                ]
                .iter()
                .any(|w| code.contains(w))
                    || ["rfd", "dialogs"].iter().any(|w| has_word(code, w))
                {
                    let name = file.file_name().expect("a file").to_string_lossy();
                    found.push(format!("{name}:{}: {}", n + 1, line.trim()));
                }
            }
        }
        assert!(found.is_empty(), "{found:#?}");
    }
}
