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
//! * [`Reply::ask`]: a chooser and what follows it. It runs on a thread of its
//!   own, so the window goes on too: with display-synchronised pacing it is the
//!   window's thread that runs the game. macOS allows a chooser on the main thread
//!   only, so there it runs inline, with the lock free.
//! * [`Reply::write`]: a short write whose order matters (two quick edits of a
//!   cheat list must not land the wrong way round). On the window's thread, in the
//!   order asked for.
//! * [`save_config`]: `config.toml`. However many controls ask in one pass, it is
//!   written once.
//!
//! The answer comes back through the panel's [`Reply`], which it reads on the next
//! pass.
//!
//! Debug builds refuse the old way: the pass is marked ([`UiPass`]), and a chooser
//! or an atomic write inside one is a failed assertion.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

type Job = Box<dyn FnOnce() + Send>;
/// Told how the save of the config went.
type SaveReply = Box<dyn FnOnce(Result<(), String>)>;

/// What the passes since the last [`run`] have asked for.
#[derive(Default)]
struct Queue {
    choosers: Vec<Job>,
    writes: Vec<Job>,
    save: bool,
    /// Who wants to know how the save went.
    save_replies: Vec<SaveReply>,
}

thread_local! {
    static QUEUE: RefCell<Queue> = RefCell::default();
    static IN_PASS: Cell<bool> = const { Cell::new(false) };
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

/// Where the outcome of queued work arrives. A panel keeps one for each button.
#[derive(Debug)]
pub struct Reply<T>(Arc<Mutex<Slot<T>>>);

#[derive(Debug, Default)]
enum Slot<T> {
    #[default]
    Idle,
    /// The work is queued or running.
    Out,
    Here(T),
}

impl<T> Default for Reply<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Slot::Idle)))
    }
}

/// The working end of a [`Reply`]. Dropped without an answer (the thread could not
/// be started, or the work panicked), it makes the button work again.
struct Out<T>(Arc<Mutex<Slot<T>>>);

fn slot<T>(of: &Mutex<Slot<T>>) -> std::sync::MutexGuard<'_, Slot<T>> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T> Out<T> {
    fn answer(self, value: T) {
        *slot(&self.0) = Slot::Here(value);
    }
}

impl<T> Drop for Out<T> {
    fn drop(&mut self) {
        let mut slot = slot(&self.0);
        if matches!(*slot, Slot::Out) {
            *slot = Slot::Idle;
        }
    }
}

impl<T: Send + 'static> Reply<T> {
    /// Queue a chooser and what follows it. Pressing the button again while the
    /// chooser is open does nothing.
    pub fn ask(&self, job: impl FnOnce() -> T + Send + 'static) {
        if matches!(*slot(&self.0), Slot::Out) {
            return;
        }
        let out = self.out();
        QUEUE.with_borrow_mut(|q| q.choosers.push(Box::new(move || out.answer(job()))));
    }

    /// Queue a write. Every one asked for is done, in order; the reply is the
    /// last one's.
    pub fn write(&self, job: impl FnOnce() -> T + Send + 'static) {
        let out = self.out();
        QUEUE.with_borrow_mut(|q| q.writes.push(Box::new(move || out.answer(job()))));
    }

    /// The outcome, once.
    pub fn take(&self) -> Option<T> {
        let mut slot = slot(&self.0);
        match core::mem::take(&mut *slot) {
            Slot::Here(value) => Some(value),
            other => {
                *slot = other;
                None
            }
        }
    }

    fn out(&self) -> Out<T> {
        *slot(&self.0) = Slot::Out;
        Out(Arc::clone(&self.0))
    }
}

/// Have `config.toml` written once this pass is over. A failure is printed.
pub fn save_config() {
    QUEUE.with_borrow_mut(|q| q.save = true);
}

/// [`save_config`], and say in `reply` how it went.
pub fn save_config_and_tell(reply: &Reply<Result<(), String>>) {
    let out = reply.out();
    QUEUE.with_borrow_mut(|q| {
        q.save = true;
        q.save_replies.push(Box::new(move |r| out.answer(r)));
    });
}

/// Do what was queued. The caller holds no lock.
///
/// `save` writes `config.toml`. `wake` makes the window draw again, so that the
/// panels see their replies; it is called from the chooser's thread too.
pub fn run(save: impl FnOnce() -> Result<(), String>, wake: impl Fn() + Clone + Send + 'static) {
    let queue = QUEUE.take();
    if !queue.choosers.is_empty() || !queue.writes.is_empty() || queue.save {
        not_in_a_pass("the queue was run");
    }
    let answered = !queue.writes.is_empty() || !queue.save_replies.is_empty();
    for write in queue.writes {
        write();
    }
    if queue.save {
        let result = save();
        if let Err(e) = &result {
            eprintln!("rustynes: failed to save config: {e}");
        }
        for reply in queue.save_replies {
            reply(result.clone());
        }
    }
    if answered {
        wake();
    }
    for chooser in queue.choosers {
        let wake = wake.clone();
        let job = move || {
            chooser();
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

/// Ask for a file to open. For use inside [`Reply::ask`].
#[must_use]
pub fn choose_file(filter: &str, extensions: &[&str]) -> Option<PathBuf> {
    not_in_a_pass("a file chooser was opened");
    rfd::FileDialog::new()
        .add_filter(filter, extensions)
        .pick_file()
}

/// Ask where to save a file. For use inside [`Reply::ask`].
#[must_use]
pub fn choose_where_to_save(
    title: Option<&str>,
    filter: &str,
    extensions: &[&str],
    name: &str,
) -> Option<PathBuf> {
    not_in_a_pass("a file chooser was opened");
    let mut dialog = rfd::FileDialog::new()
        .add_filter(filter, extensions)
        .set_file_name(name);
    if let Some(title) = title {
        dialog = dialog.set_title(title);
    }
    dialog.save_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// Drop what earlier tests left. With `--test-threads=1` they all run on one
    /// thread, and the queue is the thread's.
    fn nothing_queued() {
        drop(QUEUE.take());
    }

    fn no_save() -> Result<(), String> {
        panic!("nobody asked for a save")
    }

    /// The acceptance of S3.6. A panel asks for a chooser in a pass that holds the
    /// emulator lock. While the chooser is open the lock is free, the window's
    /// thread is free, and the game runs.
    #[test]
    #[cfg_attr(target_os = "macos", ignore = "the chooser is inline there")]
    fn the_game_runs_while_a_chooser_is_open() {
        nothing_queued();
        let emu = crate::emu::EmuHandle::new(crate::emu::EmuCore::new());
        let reply = Reply::<u32>::default();
        let (opened, is_open) = channel();
        let (close, closed) = channel::<()>();
        {
            let _lock = emu.lock();
            let _pass = UiPass::enter();
            reply.ask(move || {
                not_in_a_pass("this thread runs no pass, so this must be allowed");
                opened.send(()).expect("the test waits");
                closed
                    .recv_timeout(Duration::from_secs(60))
                    .expect("closed");
                7
            });
            assert!(is_open.try_recv().is_err(), "nothing opens inside the pass");
        }
        let (woken, wakes) = channel();
        run(no_save, move || {
            let _ = woken.send(());
        });
        is_open
            .recv_timeout(Duration::from_secs(60))
            .expect("it opens");
        // Open, and here we are: the window's thread, with the lock to be had.
        assert!(emu.try_lock().is_some());
        assert_eq!(reply.take(), None);
        // A second press meanwhile is not a second chooser.
        reply.ask(|| 8);
        QUEUE.with_borrow(|q| assert!(q.choosers.is_empty(), "a second chooser"));
        close.send(()).expect("it waits");
        wakes
            .recv_timeout(Duration::from_secs(60))
            .expect("the window is woken");
        assert_eq!(reply.take(), Some(7));
        assert_eq!(reply.take(), None, "once");
    }

    #[test]
    fn writes_are_done_in_order_and_the_config_once() {
        nothing_queued();
        let done = Arc::new(Mutex::new(Vec::new()));
        let (a, b) = (Reply::<u32>::default(), Reply::<u32>::default());
        let (first, second) = (Reply::default(), Reply::default());
        {
            let _pass = UiPass::enter();
            for (reply, n) in [(&a, 1), (&b, 2), (&a, 3)] {
                let done = Arc::clone(&done);
                reply.write(move || {
                    done.lock().unwrap().push(n);
                    n
                });
            }
            save_config();
            save_config_and_tell(&first);
            save_config_and_tell(&second);
        }
        assert!(done.lock().unwrap().is_empty());
        let (saves, wakes) = (AtomicU32::new(0), Arc::new(AtomicU32::new(0)));
        let woken = Arc::clone(&wakes);
        run(
            || {
                saves.fetch_add(1, Ordering::Relaxed);
                Err("disk full".into())
            },
            move || {
                woken.fetch_add(1, Ordering::Relaxed);
            },
        );
        assert_eq!(*done.lock().unwrap(), [1, 2, 3]);
        assert_eq!((a.take(), b.take()), (Some(3), Some(2)));
        assert_eq!(saves.load(Ordering::Relaxed), 1);
        assert_eq!(first.take(), Some(Err("disk full".into())));
        assert_eq!(second.take(), Some(Err("disk full".into())));
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        // Nothing asked for, nothing done.
        run(no_save, || panic!("nothing to show"));
    }

    /// Work that never answers leaves a button that can be pressed again.
    #[test]
    fn a_job_that_dies_frees_its_button() {
        nothing_queued();
        let reply = Reply::<u32>::default();
        reply.ask(|| 1);
        drop(QUEUE.take());
        reply.ask(|| 2);
        assert_eq!(QUEUE.take().choosers.len(), 1);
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
                    "rfd::",
                    "config.save()",
                    "fs::write(",
                    "File::create(",
                    "temp_dir(",
                    "upsert_user_entry(",
                    "remove_user_entry(",
                ]
                .iter()
                .any(|w| code.contains(w))
                {
                    let name = file.file_name().expect("a file").to_string_lossy();
                    found.push(format!("{name}:{}: {}", n + 1, line.trim()));
                }
            }
        }
        assert!(found.is_empty(), "{found:#?}");
    }
}
