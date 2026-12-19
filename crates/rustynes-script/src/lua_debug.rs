// SPDX-License-Identifier: GPL-3.0-or-later
//! Source-level debugging of a loaded Lua script (v3.7.4 `DB-4`).
//!
//! Behind the `lua-debug` feature, native (mlua) backend only. The host that
//! wants to debug a script builds its engine with
//! [`crate::ScriptEngine::new_debuggable`], which returns the engine and a
//! [`LuaDebugger`] handle; it loads the script with
//! [`crate::ScriptEngine::load_chunk`] under a chunk name it chose (the DAP
//! adapter uses `@` plus the script's path), sets line breakpoints on that
//! chunk name, and registers a [`LuaStopHandler`]. Nothing else in the crate
//! changes: [`crate::ScriptEngine::new`] builds exactly the engine it always
//! built, and no host but `rustynes-dap` asks for a debuggable one.
//!
//! # The hook is the budget hook, widened in this engine only
//!
//! Lua 5.4 has one hook per state. The sandbox already owns it: every entry
//! point (`load`, `on_frame`, the host-fired events) installs a count hook
//! every 10,000 VM instructions that enforces the per-frame instruction
//! budget, and removes it on the way out. The debugger does not add a second
//! hook; in a debuggable engine every install also asks for line events, and
//! a line event runs `on_line` only while something is armed
//! (`State::armed`, one atomic load, kept current by `CtlGuard`). The mask is
//! constant because Lua copies it into each coroutine when the coroutine is
//! created: a mask that followed the arming would leave earlier coroutines
//! deaf to a later breakpoint. Count events keep their budget meaning, and
//! waiting at a stop runs no VM instruction, so a stop never charges the
//! budget. An engine built by `ScriptEngine::new` is untouched.
//!
//! # A stop blocks inside the hook
//!
//! A stop is served on the hook's own stack: `on_line` hands a [`LuaStop`]
//! to the handler, and the handler answers the client's requests (stack,
//! scopes, variables, evaluate) through it until the client resumes. The Lua
//! state is single-threaded and the script's frame is live only while the
//! hook runs, so this is the one place its locals can be read. Lua disables
//! hooks while a hook runs, so the inspection calls below cannot re-enter
//! the debugger.
//!
//! # Locals and upvalues come from Lua's own `debug` library
//!
//! mlua's safe API exposes a frame's source, line and function, but not its
//! locals or upvalues; those are `debug.getlocal` and `debug.getupvalue`,
//! and mlua refuses to load the `debug` library into a safe state. So the
//! debuggable engine is the one place this crate builds its state with
//! `Lua::unsafe_new_with` (see [`crate::ScriptEngine::new_debuggable`] for
//! the safety argument): it keeps `getlocal`, `getupvalue` and `getinfo`
//! as host-held function handles and then removes `debug` from the globals,
//! exactly as the ordinary sandbox does, before any script code runs. The
//! script cannot reach the library; only this module calls those three, and
//! only to read.
//!
//! # Inspection never runs script code
//!
//! Values are rendered without metamethods: a table is walked with raw
//! `next` (no `__pairs`, no `__index`), and nothing calls `tostring`, so a
//! `__tostring` or `__index` written by the script never runs while the
//! script is stopped. What a client sees is the frame as it is.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mlua::debug::Debug;
use mlua::thread::ThreadStatus;
use mlua::{Function, Lua, Table, Thread, Value, VmState};

/// The most frames a stack trace walks.
pub const MAX_FRAMES: usize = 64;
/// The most locals or upvalues read from one frame.
pub const MAX_VARS: usize = 200;
/// The most `getlocal` / `getupvalue` slots scanned: Lua 5.4's register
/// file (255) bounds the slots, temporaries included, so every named local or
/// upvalue is reached even when temporaries take slots; [`MAX_VARS`] caps
/// what is shown.
const MAX_SLOTS: usize = 255;
/// The most entries one table expansion lists.
pub const MAX_CHILDREN: usize = 256;
/// The most distinct tables one stop hands out handles for (a client walking
/// a cyclic structure gets the same handle back for a table it has seen).
pub const MAX_HANDLES: usize = 4096;
/// The most characters of a string value shown.
pub const MAX_STRING_CHARS: usize = 200;
/// The deepest level probed when matching `debug.getlocal`'s level numbering
/// to the hook's (see [`LuaStop::level_offset`]).
const MAX_LEVEL_PROBE: usize = 8;

/// Why a script stopped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LuaStopReason {
    /// A line breakpoint.
    Breakpoint,
    /// A step finished.
    Step,
    /// The client asked the Lua thread to pause; it stopped at the next line
    /// of a debugged chunk.
    Pause,
}

/// How the handler resumes a stopped script.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LuaResume {
    /// Run until the next breakpoint.
    Continue,
    /// Stop at the next line of a debugged chunk, entering calls.
    StepIn,
    /// Stop at the next line in this function or a caller.
    StepOver,
    /// Stop at the next line in a caller.
    StepOut,
    /// End the session: the current script call fails with
    /// [`ABORTED`] and every later stop is suppressed.
    Abort,
}

/// The error message a script call fails with after [`LuaResume::Abort`].
pub const ABORTED: &str = "the Lua debugger ended the session";

/// One frame of a Lua stack trace (innermost first).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LuaFrame {
    /// The function's name, as Lua reports it, or a placeholder.
    pub name: String,
    /// The chunk name of the function's source (`@path`, `=name`, ...).
    pub source: String,
    /// The current line, for a Lua function.
    pub line: Option<u32>,
    /// Whether the frame is in a chunk loaded with
    /// [`crate::ScriptEngine::load_chunk`] (the script being debugged), as
    /// opposed to the sandbox's own Lua or a host function.
    pub debugged: bool,
}

/// One variable, rendered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LuaVar {
    /// The name (a local's or upvalue's name, or a table key).
    pub name: String,
    /// The value as text.
    pub value: String,
    /// Lua's type name (`number`, `table`, ...).
    pub type_name: &'static str,
    /// A handle for [`LuaStop::children`] when the value is a table.
    pub children: Option<usize>,
}

/// Serves one stop. Implemented by the host (the DAP adapter).
pub trait LuaStopHandler: Send {
    /// The script is stopped; answer the client through `stop` until it
    /// resumes.
    fn on_stop(&mut self, stop: &mut LuaStop<'_>) -> LuaResume;
}

/// A pending step.
enum Step {
    None,
    In,
    /// Stop at the next line of this frame or of a caller.
    Over(Origin),
    /// Stop at the next line of a caller.
    Out(Origin),
}

/// The frame a step over or out began in.
///
/// Depth alone does not identify it: each coroutine has a stack of its own, a
/// tail call puts the callee where the frame was, and the host calls one
/// callback after another at the same depth.
struct Origin {
    /// The coroutine the frame is on.
    thread: Thread,
    /// That coroutine's stack depth with the frame on top.
    depth: usize,
    /// The frame's function, and whether a tail call had entered it.
    func: usize,
    tail: bool,
    /// No Lua function called the frame: the host did, or it is the first
    /// function of its coroutine.
    outermost: bool,
    /// Who resumes the coroutine.
    resumer: Resumer,
}

/// Who resumes the coroutine a step began in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Resumer {
    /// The script.
    Script,
    /// The host, once a frame (`emu.run`'s driver), so nothing in the script is
    /// its caller.
    Host,
}

/// Where the running line is, relative to a step's [`Origin`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Place {
    /// In something the frame called, or waiting for a hosted coroutine.
    Inside,
    /// In the frame itself.
    Frame,
    /// The frame has returned, or its coroutine has yielded to this code.
    Outside,
}

impl Origin {
    /// The frame now on top of the running stack. `hosted` is the coroutine
    /// the host is resuming, if it is.
    fn here(lua: &Lua, hosted: Option<&Thread>) -> Self {
        let thread = lua.current_thread();
        let (func, tail) = lua
            .inspect_stack(0, |d| {
                (d.function().to_pointer() as usize, d.is_tail_call())
            })
            .unwrap_or((0, false));
        let depth = depth(lua);
        let outermost = !(1..depth.min(MAX_FRAMES)).any(|n| {
            lua.inspect_stack(n, |d| d.source().what != "C")
                .unwrap_or(false)
        });
        Self {
            resumer: if hosted == Some(&thread) {
                Resumer::Host
            } else {
                Resumer::Script
            },
            thread,
            depth,
            func,
            tail,
            outermost,
        }
    }

    fn place(&self, lua: &Lua, fns: &DebugFns, debug: &Debug) -> Place {
        if lua.current_thread() != self.thread {
            return match self.thread.status() {
                // It resumed the running coroutine, or a host callback did
                // after the frame had returned: the frame is still there when
                // its level is. Level numbers count from the top, so level
                // `depth - 1` exists only on a stack at least that deep.
                ThreadStatus::Normal | ThreadStatus::Running => {
                    let level = self.depth.saturating_sub(1);
                    let alive = fns
                        .getinfo
                        .call::<Option<Table>>((self.thread.clone(), level, ""))
                        .is_ok_and(|i| i.is_some());
                    if alive { Place::Inside } else { Place::Outside }
                }
                // Suspended. The script that resumed it runs on, unless that
                // was the host: then the step waits for the next resume.
                ThreadStatus::Resumable if self.resumer != Resumer::Script => Place::Inside,
                _ => Place::Outside,
            };
        }
        if !depth_at_most(lua, self.depth) {
            return Place::Inside;
        }
        if depth_at_most(lua, self.depth.saturating_sub(1)) {
            return Place::Outside;
        }
        // Same depth: this frame, or one that took its place.
        let same = debug.function().to_pointer() as usize == self.func;
        if debug.is_tail_call() && !(same && self.tail) {
            // `return f(x)`: the callee runs where the frame was. (A function
            // that was itself tail-called and tail-calls itself looks the
            // same as before; Lua records no more.)
            Place::Inside
        } else if same {
            Place::Frame
        } else if self.outermost {
            // The host's next callback.
            Place::Outside
        } else {
            // The frame has returned, and its caller has called this on the
            // same line (`g(f())`): the step goes on to the caller's next line,
            // as it does past a coroutine resumed there.
            Place::Inside
        }
    }
}

struct Ctl {
    breakpoints: HashMap<String, BTreeSet<u32>>,
    chunks: BTreeSet<String>,
    step: Step,
    pause: bool,
    aborted: bool,
    /// The coroutine the host is resuming (see [`State::host_resumes`]).
    hosted: Option<Thread>,
}

/// The handler slot.
struct Slot {
    handler: Option<Box<dyn LuaStopHandler>>,
    /// The engine is gone: no handler is taken any more.
    closed: bool,
}

/// The `debug` library functions the debugger keeps (never script-visible).
pub(crate) struct DebugFns {
    pub(crate) getlocal: Function,
    pub(crate) getupvalue: Function,
    pub(crate) getinfo: Function,
}

/// The debugger state the hook and the [`LuaDebugger`] handle share.
pub(crate) struct State {
    ctl: Mutex<Ctl>,
    handler: Mutex<Slot>,
    fns: DebugFns,
    /// Line events served. The hook asks for them always, but one that arrives
    /// while nothing is armed returns before it is counted, so this stays 0
    /// until something is.
    line_events: AtomicU64,
    /// The engine's `print` / `emu.log` queue, so a stop can hand the host
    /// what the script printed before it stopped ([`LuaStop::drain_log`]).
    log: crate::Shared<Vec<String>>,
    /// Whether a handler is installed (one that is serving a stop counts).
    /// Written only under `handler`'s lock, so it cannot disagree with the
    /// slot.
    has_handler: AtomicBool,
    /// [`State::armed`], recomputed whenever the control state changes (see
    /// [`CtlGuard`]): the hook reads it on every line, so the unarmed case
    /// costs one atomic load, not a lock.
    armed_now: AtomicBool,
}

/// Exclusive access to the control state; recomputes `armed_now` when
/// dropped, so no change can leave it stale.
struct CtlGuard<'a> {
    g: MutexGuard<'a, Ctl>,
    state: &'a State,
}

impl std::ops::Deref for CtlGuard<'_> {
    type Target = Ctl;
    fn deref(&self) -> &Ctl {
        &self.g
    }
}

impl std::ops::DerefMut for CtlGuard<'_> {
    fn deref_mut(&mut self) -> &mut Ctl {
        &mut self.g
    }
}

impl Drop for CtlGuard<'_> {
    fn drop(&mut self) {
        let c = &*self.g;
        let armed = c.aborted
            || ((c.pause
                || !matches!(c.step, Step::None)
                || c.breakpoints.values().any(|s| !s.is_empty()))
                && self.state.has_handler.load(Ordering::Acquire));
        self.state.armed_now.store(armed, Ordering::Release);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    pub(crate) fn new(fns: DebugFns, log: crate::Shared<Vec<String>>) -> Self {
        Self {
            ctl: Mutex::new(Ctl {
                breakpoints: HashMap::new(),
                chunks: BTreeSet::new(),
                step: Step::None,
                pause: false,
                aborted: false,
                hosted: None,
            }),
            handler: Mutex::new(Slot {
                handler: None,
                closed: false,
            }),
            fns,
            line_events: AtomicU64::new(0),
            log,
            has_handler: AtomicBool::new(false),
            armed_now: AtomicBool::new(false),
        }
    }

    /// Whether line events are served: a breakpoint is set, a step is
    /// pending, or a pause was requested (and a handler is there to serve the
    /// stop). When this is `false` a line event returns at once. After an
    /// abort it stays `true`, so every later line fails with
    /// [`ABORTED`]: a script `pcall` can catch one such error, but not the
    /// next line's, and the abort reaches the host.
    pub(crate) fn armed(&self) -> bool {
        self.armed_now.load(Ordering::Acquire)
    }

    /// The control state, for a change (see [`CtlGuard`]).
    fn ctl(&self) -> CtlGuard<'_> {
        CtlGuard {
            g: lock(&self.ctl),
            state: self,
        }
    }

    /// A script entry returned to the host. A pending step over or out
    /// becomes a step in: the function it measured depth against has
    /// returned, so the step finishes at the script's next line, in its next
    /// entry. Left as it was, a step out of a callback's outermost frame
    /// could never complete and kept the line hook armed for good.
    ///
    /// The exception is a step in the `emu.run` driver, which the host resumes
    /// every frame: it has yielded, not returned, and the step waits for it.
    /// `driver` is the one the host will resume next. A driver the script has
    /// replaced since is not resumed again, so its step ends as the others do.
    pub(crate) fn end_entry(&self, driver: Option<&Thread>) {
        let mut ctl = self.ctl();
        if let Step::Over(o) | Step::Out(o) = &ctl.step
            && !(o.resumer == Resumer::Host
                && driver == Some(&o.thread)
                && o.thread.status() == ThreadStatus::Resumable)
        {
            ctl.step = Step::In;
        }
    }

    /// The host is about to resume `thread` itself: the `emu.run` driver's turn
    /// in a frame, which lasts until the returned guard is dropped.
    ///
    /// A step that waits for another driver ends in this one: a callback has
    /// replaced that driver since [`Self::end_entry`] looked, and it is not
    /// resumed again.
    pub(crate) fn host_resumes(&self, thread: &Thread) -> HostTurn<'_> {
        let mut ctl = self.ctl();
        if let Step::Over(o) | Step::Out(o) = &ctl.step
            && o.resumer == Resumer::Host
            && o.thread != *thread
        {
            ctl.step = Step::In;
        }
        ctl.hosted = Some(thread.clone());
        drop(ctl);
        HostTurn(self)
    }

    pub(crate) fn register_chunk(&self, name: &str) {
        self.ctl().chunks.insert(name.to_owned());
    }

    /// Put `handler` in the handler slot, returning what was there. Only
    /// [`State::teardown`] empties it, for good, and [`Serving`] for a stop.
    /// The old handler comes back to the caller rather than being dropped under
    /// the slot's lock: its destructor may hold a [`LuaDebugger`] clone and call
    /// [`LuaDebugger::set_handler`], which takes the same lock. After
    /// [`State::teardown`] the slot stays empty and `handler` itself comes back.
    fn swap_handler(&self, handler: Box<dyn LuaStopHandler>) -> Option<Box<dyn LuaStopHandler>> {
        let old = {
            let mut slot = lock(&self.handler);
            if slot.closed {
                Some(handler)
            } else {
                self.has_handler.store(true, Ordering::Release);
                slot.handler.replace(handler)
            }
        };
        // Recompute `armed_now` for the new handler state.
        drop(self.ctl());
        old
    }

    /// The engine is going away: drop the handler. A handler that holds a
    /// [`LuaDebugger`] clone (to change breakpoints, or to replace itself,
    /// from inside a stop) would otherwise keep this state, and the `debug`
    /// functions it holds, alive in a reference cycle after the engine and
    /// every host handle are gone. Never called during a stop: a stop runs
    /// inside a script call on the engine, which cannot be dropped then.
    ///
    /// The slot is closed first: the old handler's destructor may install
    /// another one, which would form the cycle again with nothing left to
    /// break it.
    pub(crate) fn teardown(&self) {
        let old = {
            let mut slot = lock(&self.handler);
            slot.closed = true;
            self.has_handler.store(false, Ordering::Release);
            slot.handler.take()
        };
        {
            // These hold the Lua state too.
            let mut ctl = self.ctl();
            ctl.step = Step::None;
            ctl.hosted = None;
        }
        drop(old);
    }
}

/// The `emu.run` driver's turn ([`State::host_resumes`]). A guard, so that it
/// also ends when a handler's panic unwinds through the resume.
pub(crate) struct HostTurn<'a>(&'a State);

impl Drop for HostTurn<'_> {
    fn drop(&mut self) {
        self.0.ctl().hosted = None;
    }
}

/// The handler while it serves a stop. Dropping this puts it back, unless it
/// replaced itself during the stop (a `set_handler` from inside `on_stop`
/// installs the new one).
///
/// A handler that panics is dropped instead, and the debugger disarms: its
/// state is unknown, and a host that catches the unwind would otherwise keep a
/// debugger that believes it has a handler.
struct Serving<'a> {
    state: &'a State,
    handler: Option<Box<dyn LuaStopHandler>>,
}

impl Drop for Serving<'_> {
    fn drop(&mut self) {
        let unwinding = std::thread::panicking();
        let dropped = {
            let mut slot = lock(&self.state.handler);
            if slot.handler.is_some() || slot.closed {
                self.handler.take()
            } else if unwinding {
                self.state.has_handler.store(false, Ordering::Release);
                self.handler.take()
            } else {
                slot.handler = self.handler.take();
                None
            }
        };
        if unwinding {
            drop(self.state.ctl());
        }
        drop(dropped);
    }
}

/// The host's handle on a debuggable engine's debugger.
#[derive(Clone)]
pub struct LuaDebugger(pub(crate) Arc<State>);

impl LuaDebugger {
    /// Replace the line breakpoints of one chunk (its name as given to
    /// [`crate::ScriptEngine::load_chunk`]). Lines are 1-based. Takes effect
    /// at the next line event (the hook's mask is constant; the armed state
    /// is read per line).
    pub fn set_breakpoints(&self, chunk: &str, lines: &[u32]) {
        replace_breakpoints(&mut self.0.ctl(), chunk, lines);
    }

    /// Install the handler that serves stops. A handler installed from
    /// inside its own `on_stop` replaces itself (the stop does not put the
    /// old one back). The engine drops its handler when it is dropped, so a
    /// handler may hold a clone of this handle without keeping the debugger
    /// alive; from then on no handler is taken, and `handler` is dropped.
    pub fn set_handler(&self, handler: Box<dyn LuaStopHandler>) {
        // The previous handler is dropped here, after the slot's lock is
        // released and the armed state is published: its destructor may
        // call back into this handle.
        drop(self.0.swap_handler(handler));
    }

    /// Stop at the next line of a debugged chunk.
    pub fn request_pause(&self) {
        self.0.ctl().pause = true;
    }

    /// Stop at the next line of a debugged chunk, reported as a step (a
    /// client stepping the Lua thread while the script is not running).
    pub fn request_step(&self) {
        self.0.ctl().step = Step::In;
    }

    /// Whether line events are served (a breakpoint, a step or a pause is
    /// armed). `false` means each line event returns after one atomic load.
    #[must_use]
    pub fn armed(&self) -> bool {
        self.0.armed()
    }

    /// How many line events the debugger has served so far. Zero for a
    /// session that never armed anything: an unarmed line event returns
    /// before it is counted.
    #[must_use]
    pub fn line_events(&self) -> u64 {
        self.0.line_events.load(Ordering::Relaxed)
    }

    /// Whether a handler ended the session with [`LuaResume::Abort`].
    #[must_use]
    pub fn aborted(&self) -> bool {
        lock(&self.0.ctl).aborted
    }
}

/// Replace one chunk's breakpoints. Line 0 is not a line (Lua numbers from
/// 1, and a frame with no line information is never matched).
fn replace_breakpoints(ctl: &mut Ctl, chunk: &str, lines: &[u32]) {
    let set: BTreeSet<u32> = lines.iter().copied().filter(|&l| l > 0).collect();
    if set.is_empty() {
        ctl.breakpoints.remove(chunk);
    } else {
        ctl.breakpoints.insert(chunk.to_owned(), set);
    }
}

/// The depth of the current stack (every level, Lua and host).
fn depth(lua: &Lua) -> usize {
    // `inspect_stack(n)` walks n links, so probing every level is quadratic
    // in the depth. Find the first missing level by doubling, then a binary
    // search: O(d log d) walks, once per step taken.
    let has = |n: usize| lua.inspect_stack(n, |_| ()).is_some();
    if !has(0) {
        return 0;
    }
    let (mut lo, mut hi) = (0usize, 1usize);
    while hi < 1 << 20 && has(hi) {
        lo = hi;
        hi *= 2;
    }
    // `lo` exists, `hi` does not (or is the cap).
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if has(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo + 1
}

/// Whether the stack is no deeper than `d`: level `d` is absent. One probe
/// (O(d) link walks) per line during a step, not a full depth count.
fn depth_at_most(lua: &Lua, d: usize) -> bool {
    lua.inspect_stack(d, |_| ()).is_none()
}

/// The line hook: decide whether to stop here, and serve the stop.
///
/// # Errors
///
/// [`ABORTED`] after the handler ends the session, which fails the script
/// call that was running.
pub(crate) fn on_line(state: &Arc<State>, lua: &Lua, debug: &Debug) -> mlua::Result<VmState> {
    state.line_events.fetch_add(1, Ordering::Relaxed);
    // Borrowed: this runs on every line while anything is armed.
    let from = debug.source();
    let source = from.source.as_deref().unwrap_or_default();
    let line = debug
        .current_line()
        .and_then(|l| u32::try_from(l).ok())
        .filter(|&l| l > 0);
    let reason = {
        let mut ctl = state.ctl();
        if ctl.aborted {
            return Err(mlua::Error::RuntimeError(ABORTED.into()));
        }
        // Only the debugged chunks stop: the sandbox's own Lua (its `pcall`
        // wrappers, the prelude) is stepped through, never shown as a stop.
        if !ctl.chunks.contains(source) {
            return Ok(VmState::Continue);
        }
        let step_done = match &ctl.step {
            Step::None => false,
            Step::In => true,
            Step::Over(o) => o.place(lua, &state.fns, debug) != Place::Inside,
            Step::Out(o) => o.place(lua, &state.fns, debug) == Place::Outside,
        };
        if ctl.pause {
            ctl.pause = false;
            Some(LuaStopReason::Pause)
        } else if step_done {
            Some(LuaStopReason::Step)
        } else if let Some(line) = line
            && ctl
                .breakpoints
                .get(source)
                .is_some_and(|s| s.contains(&line))
        {
            Some(LuaStopReason::Breakpoint)
        } else {
            None
        }
    };
    let Some(reason) = reason else {
        return Ok(VmState::Continue);
    };
    // Take the handler out while it runs, so a handler that touches the
    // debugger handle (a breakpoint change during the stop) cannot deadlock.
    let taken = lock(&state.handler).handler.take();
    if taken.is_none() {
        return Ok(VmState::Continue);
    }
    let mut serving = Serving {
        state,
        handler: taken,
    };
    let resume = {
        let chunks = lock(&state.ctl).chunks.clone();
        let mut stop = LuaStop::new(lua, state, reason, &chunks);
        serving
            .handler
            .as_mut()
            .map_or(LuaResume::Continue, |h| h.on_stop(&mut stop))
    };
    drop(serving);
    let origin = || {
        let hosted = lock(&state.ctl).hosted.clone();
        Origin::here(lua, hosted.as_ref())
    };
    let step = match resume {
        LuaResume::Continue => Step::None,
        LuaResume::StepIn => Step::In,
        LuaResume::StepOver => Step::Over(origin()),
        LuaResume::StepOut => Step::Out(origin()),
        LuaResume::Abort => {
            let mut ctl = state.ctl();
            ctl.aborted = true;
            ctl.step = Step::None;
            drop(ctl);
            return Err(mlua::Error::RuntimeError(ABORTED.into()));
        }
    };
    state.ctl().step = step;
    Ok(VmState::Continue)
}

struct FrameInfo {
    view: LuaFrame,
    func: Function,
    is_lua: bool,
}

/// A stopped script, valid while the handler runs.
pub struct LuaStop<'a> {
    lua: &'a Lua,
    fns: &'a DebugFns,
    state: &'a State,
    log: &'a crate::Shared<Vec<String>>,
    reason: LuaStopReason,
    frames: Vec<FrameInfo>,
    handles: Vec<Table>,
    /// A table's address to its handle, so a table seen again (a cycle, or a
    /// repeated `variables` request) reuses its handle.
    handle_of: HashMap<usize, usize>,
    thread: Thread,
    /// The level `debug.getinfo(thread, level)` gives the stopped frame
    /// (see [`LuaStop::level_offset`]); `None`: locals are unavailable.
    offset: Option<usize>,
}

impl<'a> LuaStop<'a> {
    fn new(
        lua: &'a Lua,
        state: &'a State,
        reason: LuaStopReason,
        chunks: &BTreeSet<String>,
    ) -> Self {
        let fns = &state.fns;
        let mut frames = Vec::new();
        for level in 0..MAX_FRAMES {
            let Some(f) = lua.inspect_stack(level, |d| {
                let src = d.source();
                let source = src.source.as_deref().map_or_default(str::to_owned);
                let is_lua = src.what != "C";
                let name = d.names().name.map_or_else(
                    || {
                        if src.what == "main" {
                            "(main chunk)".to_owned()
                        } else if is_lua {
                            "(anonymous function)".to_owned()
                        } else {
                            "(host function)".to_owned()
                        }
                    },
                    std::borrow::Cow::into_owned,
                );
                let line = d
                    .current_line()
                    .and_then(|l| u32::try_from(l).ok())
                    .filter(|&l| l > 0);
                FrameInfo {
                    view: LuaFrame {
                        debugged: chunks.contains(&source),
                        name,
                        source,
                        line,
                    },
                    func: d.function(),
                    is_lua,
                }
            }) else {
                break;
            };
            frames.push(f);
        }
        let mut stop = Self {
            lua,
            fns,
            state,
            log: &state.log,
            reason,
            frames,
            handles: Vec::new(),
            handle_of: HashMap::new(),
            thread: lua.current_thread(),
            offset: None,
        };
        stop.offset = stop.level_offset();
        stop
    }

    /// Match `debug.getinfo`'s level numbering to the hook's: the level at
    /// which `getinfo` reports the stopped function is the offset every
    /// `getlocal` call adds. It is found, not assumed, because it depends on
    /// how the host's call into `getinfo` sits on the Lua stack. Every call
    /// also names the running thread. That is belt and braces: mlua already
    /// runs a call made from a coroutine's hook on that coroutine, and a
    /// variant without the argument passes the coroutine test too. A frame
    /// is identified by its
    /// function's address, so recursion cannot confuse it (the innermost
    /// match is the stopped frame).
    fn level_offset(&self) -> Option<usize> {
        let top = self.frames.first()?;
        let want = top.func.to_pointer();
        let matches = |info: mlua::Result<Option<Table>>| {
            info.ok()
                .flatten()
                .and_then(|t| t.raw_get::<Option<Function>>("func").ok().flatten())
                .is_some_and(|f| f.to_pointer() == want)
        };
        for k in 0..MAX_LEVEL_PROBE {
            let info = self
                .fns
                .getinfo
                .call::<Option<Table>>((self.thread.clone(), k, "f"));
            if matches(info) {
                return Some(k);
            }
        }
        None
    }

    /// Replace one chunk's line breakpoints while stopped (a client may edit
    /// them at a stop); they apply from the next line event.
    pub fn set_breakpoints(&self, chunk: &str, lines: &[u32]) {
        replace_breakpoints(&mut self.state.ctl(), chunk, lines);
    }

    /// What the script printed (`print`, `emu.log`) since its host last
    /// drained the log: a stop hands it to the client before reporting the
    /// stop, so the output that led to a breakpoint is on screen with it.
    #[must_use]
    pub fn drain_log(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }

    /// Why the script stopped.
    #[must_use]
    pub const fn reason(&self) -> LuaStopReason {
        self.reason
    }

    /// How many frames [`Self::frames`] lists.
    #[must_use]
    pub const fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// The stack, innermost first.
    #[must_use]
    pub fn frames(&self) -> Vec<LuaFrame> {
        self.frames.iter().map(|f| f.view.clone()).collect()
    }

    /// The locals of frame `frame` (an index into [`Self::frames`]), in
    /// declaration order. Lua's internal temporaries (names starting `(`)
    /// are left out. At most [`MAX_VARS`], then a [`MORE`] entry if there are
    /// others.
    ///
    /// # Errors
    ///
    /// No such frame, or the locals cannot be addressed at this stop.
    pub fn locals(&mut self, frame: usize) -> Result<Vec<LuaVar>, String> {
        if frame >= self.frames.len() {
            return Err(format!("no Lua frame {frame}"));
        }
        if !self.frames[frame].is_lua {
            return Ok(Vec::new());
        }
        let Some(k) = self.offset else {
            return Err("locals are unavailable at this stop".into());
        };
        let mut out = Vec::new();
        for n in 1..=MAX_SLOTS {
            let r: mlua::Result<(Option<String>, Value)> =
                self.fns.getlocal.call((self.thread.clone(), k + frame, n));
            let (name, value) = r.map_err(|e| e.to_string())?;
            let Some(name) = name else { break };
            if name.starts_with('(') {
                continue;
            }
            if out.len() >= MAX_VARS {
                out.push(more(MAX_VARS));
                break;
            }
            out.push(self.render(name, &value));
        }
        Ok(out)
    }

    /// The upvalues of frame `frame`'s function (`_ENV`, the globals, is
    /// left out), bounded as [`Self::locals`].
    ///
    /// # Errors
    ///
    /// No such frame.
    pub fn upvalues(&mut self, frame: usize) -> Result<Vec<LuaVar>, String> {
        let Some(f) = self.frames.get(frame) else {
            return Err(format!("no Lua frame {frame}"));
        };
        // A host function's upvalues are mlua's own (the boxed Rust
        // callback); they are not the script's and are never shown.
        if !f.is_lua {
            return Ok(Vec::new());
        }
        let func = f.func.clone();
        let mut out = Vec::new();
        for n in 1..=MAX_SLOTS {
            let (name, value): (Option<String>, Value) = self
                .fns
                .getupvalue
                .call((func.clone(), n))
                .map_err(|e| e.to_string())?;
            let Some(name) = name else { break };
            if name == "_ENV" {
                continue;
            }
            if out.len() >= MAX_VARS {
                out.push(more(MAX_VARS));
                break;
            }
            out.push(self.render(name, &value));
        }
        Ok(out)
    }

    /// The entries of a table a [`LuaVar::children`] handle names, read raw
    /// (no metamethod runs), at most [`MAX_CHILDREN`], array part first, then a
    /// [`MORE`] entry if the table has others.
    ///
    /// # Errors
    ///
    /// The handle is not one this stop issued.
    pub fn children(&mut self, handle: usize) -> Result<Vec<LuaVar>, String> {
        let t = self
            .handles
            .get(handle)
            .cloned()
            .ok_or_else(|| format!("no Lua table handle {handle}"))?;
        let mut entries: Vec<(Value, Value)> = Vec::new();
        let mut cut = false;
        for pair in t.pairs::<Value, Value>() {
            let (k, v) = pair.map_err(|e| e.to_string())?;
            if entries.len() >= MAX_CHILDREN {
                cut = true;
                break;
            }
            entries.push((k, v));
        }
        entries.sort_by_key(|(k, _)| key_order(k));
        Ok(entries
            .into_iter()
            .map(|(k, v)| {
                let name = match &k {
                    Value::String(s) => {
                        let (mut short, more) = bounded_text(s);
                        if more {
                            short.push_str("...");
                        }
                        short
                    }
                    Value::Integer(i) => format!("[{i}]"),
                    other => format!("[{}]", plain(other)),
                };
                self.render(name, &v)
            })
            .chain(cut.then(|| more(MAX_CHILDREN)))
            .collect())
    }

    /// Evaluate a name or a dotted path (`player.pos.x`) in frame `frame`:
    /// the innermost local of that name, then an upvalue, then a global;
    /// each `.field` is a raw table read. Nothing else is evaluated: an
    /// expression could run script code.
    ///
    /// # Errors
    ///
    /// Not a name, or a name or field that does not resolve.
    pub fn evaluate(&mut self, frame: usize, expr: &str) -> Result<LuaVar, String> {
        let mut parts = expr.trim().split('.');
        let head = parts.next().unwrap_or("");
        let is_name = |s: &str| {
            !s.is_empty()
                && !s.starts_with(|c: char| c.is_ascii_digit())
                && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        if !is_name(head) {
            return Err(format!("`{expr}` is not a Lua name or a dotted path"));
        }
        let mut value = self.lookup(frame, head)?;
        for field in parts {
            if !is_name(field) {
                return Err(format!("`{field}` is not a field name"));
            }
            let Value::Table(t) = &value else {
                return Err(format!("not a table before `.{field}`"));
            };
            value = t.raw_get(field).map_err(|e| e.to_string())?;
        }
        Ok(self.render(expr.trim().to_owned(), &value))
    }

    fn lookup(&self, frame: usize, name: &str) -> Result<Value, String> {
        let Some(f) = self.frames.get(frame) else {
            return Err(format!("no Lua frame {frame}"));
        };
        // The environment a global name resolves in: the frame's own `_ENV`
        // (a local or upvalue a script may rebind, as in
        // `local _ENV = {...}`), else the globals table.
        let mut env: Option<Value> = None;
        if f.is_lua {
            // The innermost binding wins: Lua's later local of a name shadows
            // an earlier one, and `getlocal` lists them in declaration order.
            let mut found = None;
            // Without the level offset the locals cannot be read; resolving
            // the name as an upvalue or global instead could show a binding
            // a local shadows.
            let Some(k) = self.offset else {
                return Err("locals are unavailable at this stop".into());
            };
            for n in 1..=MAX_SLOTS {
                let r: mlua::Result<(Option<String>, Value)> =
                    self.fns.getlocal.call((self.thread.clone(), k + frame, n));
                // An error is reported, not taken for the end of the
                // list (that could resolve a shadowed outer binding).
                let (Some(n2), v) = r.map_err(|e| e.to_string())? else {
                    break;
                };
                if n2 == name {
                    found = Some(v);
                } else if n2 == "_ENV" {
                    env = Some(v);
                }
            }
            if let Some(v) = found {
                return Ok(v);
            }
            let func = f.func.clone();
            for n in 1..=MAX_SLOTS {
                let r: mlua::Result<(Option<String>, Value)> =
                    self.fns.getupvalue.call((func.clone(), n));
                let (Some(n2), v) = r.map_err(|e| e.to_string())? else {
                    break;
                };
                if n2 == name {
                    return Ok(v);
                }
                if n2 == "_ENV" && env.is_none() {
                    env = Some(v);
                }
            }
        }
        let g: Value = match env {
            Some(Value::Table(t)) => t.raw_get(name),
            // An `_ENV` that is not a table: a global read would raise in the
            // script; here it simply does not resolve.
            Some(_) => Ok(Value::Nil),
            None => self.lua.globals().raw_get(name),
        }
        .map_err(|e| e.to_string())?;
        if g.is_nil() {
            Err(format!(
                "`{name}` is not a local, an upvalue or a global here"
            ))
        } else {
            Ok(g)
        }
    }

    fn render(&mut self, name: String, value: &Value) -> LuaVar {
        let type_name = value.type_name();
        let children = if let Value::Table(t) = value {
            let key = t.to_pointer() as usize;
            if let Some(&h) = self.handle_of.get(&key) {
                Some(h)
            } else if self.handles.len() < MAX_HANDLES {
                self.handles.push(t.clone());
                let h = self.handles.len() - 1;
                self.handle_of.insert(key, h);
                Some(h)
            } else {
                // Past the cap the table is still shown, not expandable.
                None
            }
        } else {
            None
        };
        let text = match value {
            Value::Table(t) => {
                let n = t.raw_len();
                if n > 0 {
                    format!("table [{n}]")
                } else {
                    "table".to_owned()
                }
            }
            other => plain(other),
        };
        LuaVar {
            name,
            value: text,
            type_name,
            children,
        }
    }
}

/// The name of the entry that stands for what a capped list left out. It has
/// no type and no children. `...` is not a name Lua gives a local or an
/// upvalue, so it cannot be mistaken for one.
pub const MORE: &str = "...";

fn more(shown: usize) -> LuaVar {
    LuaVar {
        name: MORE.to_owned(),
        value: format!("more not shown (the first {shown} are)"),
        type_name: "",
        children: None,
    }
}

/// A Lua string as at most [`MAX_STRING_CHARS`] characters, converting only
/// a bounded prefix (a script string can be as large as the heap limit), cut
/// at a character boundary; `true` when something was cut.
fn bounded_text(s: &mlua::LuaString) -> (String, bool) {
    let bytes = s.as_bytes();
    let mut cut = &bytes[..bytes.len().min(MAX_STRING_CHARS * 4)];
    // Do not split a UTF-8 sequence at the cut (that would show a stray
    // replacement character); invalid bytes elsewhere still show as one.
    if cut.len() < bytes.len()
        && let Err(e) = std::str::from_utf8(cut)
        && e.error_len().is_none()
    {
        cut = &cut[..e.valid_up_to()];
    }
    let text = String::from_utf8_lossy(cut);
    let short: String = text.chars().take(MAX_STRING_CHARS).collect();
    let more = text.chars().nth(MAX_STRING_CHARS).is_some() || cut.len() < bytes.len();
    (short, more)
}

/// A scalar rendered without metamethods.
fn plain(v: &Value) -> String {
    match v {
        Value::Nil => "nil".into(),
        Value::Boolean(b) => b.to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => {
            if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{n:.1}")
            } else {
                n.to_string()
            }
        }
        Value::String(s) => {
            let (mut short, more) = bounded_text(s);
            if more {
                short.push_str("...");
            }
            format!("{short:?}")
        }
        other => other.type_name().to_owned(),
    }
}

/// Sort key: integer keys in numeric order, then everything else by text.
fn key_order(k: &Value) -> (u8, i64, String) {
    match k {
        Value::Integer(i) => (0, *i, String::new()),
        Value::String(s) => (1, 0, bounded_text(s).0),
        other => (2, 0, plain(other)),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::ScriptEngine;

    /// What one stop showed.
    #[derive(Clone, Debug)]
    struct Seen {
        reason: LuaStopReason,
        line: Option<u32>,
        frames: Vec<LuaFrame>,
        locals: Vec<(String, String)>,
        upvalues: Vec<(String, String)>,
        /// The children of the first table-valued local, if any.
        children: Vec<(String, String)>,
        eval: Vec<Result<String, String>>,
    }

    /// Records each stop and resumes as scripted (then `Continue`).
    struct Recorder {
        seen: Arc<Mutex<Vec<Seen>>>,
        resumes: VecDeque<LuaResume>,
        evals: Vec<&'static str>,
    }

    impl LuaStopHandler for Recorder {
        fn on_stop(&mut self, stop: &mut LuaStop<'_>) -> LuaResume {
            let frames = stop.frames();
            assert_eq!(stop.frame_count(), frames.len());
            let locals = stop.locals(0).expect("locals");
            let upvalues = stop.upvalues(0).expect("upvalues");
            let children = locals
                .iter()
                .find_map(|v| v.children)
                .map_or_default(|h| stop.children(h).expect("children"));
            let eval = self
                .evals
                .iter()
                .map(|e| stop.evaluate(0, e).map(|v| v.value))
                .collect();
            let pairs = |v: Vec<LuaVar>| v.into_iter().map(|v| (v.name, v.value)).collect();
            lock(&self.seen).push(Seen {
                reason: stop.reason(),
                line: frames.first().and_then(|f| f.line),
                frames,
                locals: pairs(locals),
                upvalues: pairs(upvalues),
                children: pairs(children),
                eval,
            });
            self.resumes.pop_front().unwrap_or(LuaResume::Continue)
        }
    }

    /// Run a test body with a deadline: a hook or loop that never yields
    /// fails the test after 60 s instead of spinning for good.
    fn within(f: impl FnOnce() + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            f();
            let _ = tx.send(());
        });
        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(()) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                panic!("the test did not finish within 60 s (a hung hook or loop)")
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                panic!("the test body panicked (its message is above)")
            }
        }
    }

    const CHUNK: &str = "@demo.lua";

    /// Lines are numbered from 1; each `--Lx` comment is that line's number.
    const SCRIPT: &str = "\
local scale = 3                       --L1
local function add(a, b)              --L2
  local sum = a + b                   --L3
  return sum * scale                  --L4
end                                   --L5
local t = { 10, 20, name = 'pt' }     --L6
local r = add(t[1], t[2])             --L7
total = r                             --L8
local done = true                     --L9
";

    fn session(
        resumes: &[LuaResume],
        evals: &[&'static str],
    ) -> (ScriptEngine, LuaDebugger, Arc<Mutex<Vec<Seen>>>) {
        let (engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        let seen = Arc::new(Mutex::new(Vec::new()));
        dbg.set_handler(Box::new(Recorder {
            seen: seen.clone(),
            resumes: resumes.iter().copied().collect(),
            evals: evals.to_vec(),
        }));
        (engine, dbg, seen)
    }

    fn lines(seen: &Arc<Mutex<Vec<Seen>>>) -> Vec<Option<u32>> {
        lock(seen).iter().map(|s| s.line).collect()
    }

    #[test]
    fn a_breakpoint_stops_with_locals_upvalues_and_tables() {
        let (mut engine, dbg, seen) = session(&[], &["sum", "a", "scale", "nope"]);
        dbg.set_breakpoints(CHUNK, &[4]);
        engine.load_chunk(SCRIPT, CHUNK).expect("load");
        let seen = lock(&seen).clone();
        assert_eq!(seen.len(), 1, "{seen:?}");
        let s = &seen[0];
        assert_eq!(s.reason, LuaStopReason::Breakpoint);
        assert_eq!(s.line, Some(4));
        // The innermost frame is `add`, called from the main chunk.
        assert_eq!(s.frames[0].name, "add");
        assert!(s.frames[0].debugged);
        assert_eq!(s.frames[0].source, CHUNK);
        assert!(
            s.frames
                .iter()
                .any(|f| f.name == "(main chunk)" && f.line == Some(7))
        );
        assert_eq!(
            s.locals,
            [
                ("a".into(), "10".into()),
                ("b".into(), "20".into()),
                ("sum".into(), "30".into())
            ]
        );
        assert_eq!(s.upvalues, [("scale".to_owned(), "3".to_owned())]);
        assert_eq!(
            s.eval,
            [
                Ok("30".to_owned()),
                Ok("10".to_owned()),
                Ok("3".to_owned()),
                Err("`nope` is not a local, an upvalue or a global here".to_owned())
            ]
        );
    }

    #[test]
    fn a_table_local_expands_raw_and_a_dotted_path_evaluates() {
        let (mut engine, dbg, seen) = session(&[], &["t.name", "t"]);
        dbg.set_breakpoints(CHUNK, &[7]);
        engine.load_chunk(SCRIPT, CHUNK).expect("load");
        let seen = lock(&seen).clone();
        assert_eq!(seen.len(), 1);
        let s = &seen[0];
        assert_eq!(s.line, Some(7));
        assert_eq!(
            s.children,
            [
                ("[1]".to_owned(), "10".to_owned()),
                ("[2]".to_owned(), "20".to_owned()),
                ("name".to_owned(), "\"pt\"".to_owned())
            ]
        );
        assert_eq!(
            s.eval,
            [Ok("\"pt\"".to_owned()), Ok("table [2]".to_owned())]
        );
    }

    #[test]
    fn step_over_stays_in_the_caller() {
        let (mut engine, dbg, seen) = session(&[LuaResume::StepOver, LuaResume::StepOver], &[]);
        dbg.set_breakpoints(CHUNK, &[7]);
        engine.load_chunk(SCRIPT, CHUNK).expect("load");
        assert_eq!(lines(&seen), [Some(7), Some(8), Some(9)]);
        let seen = lock(&seen).clone();
        assert_eq!(seen[1].reason, LuaStopReason::Step);
        // At line 8 `r` holds `add`'s result.
        assert!(
            seen[1].locals.contains(&("r".to_owned(), "90".to_owned())),
            "{:?}",
            seen[1].locals
        );
    }

    #[test]
    fn step_in_enters_the_callee_and_step_out_returns() {
        let (mut engine, dbg, seen) = session(&[LuaResume::StepIn, LuaResume::StepOut], &[]);
        dbg.set_breakpoints(CHUNK, &[7]);
        engine.load_chunk(SCRIPT, CHUNK).expect("load");
        let seen = lock(&seen).clone();
        let got: Vec<_> = seen
            .iter()
            .map(|s| (s.line, s.frames[0].name.clone()))
            .collect();
        // In: line 3 of `add`. Out: back in the main chunk, still on line 7
        // (the assignment of `add`'s result finishes there).
        assert_eq!(got[0], (Some(7), "(main chunk)".to_owned()));
        assert_eq!(got[1], (Some(3), "add".to_owned()));
        assert_eq!(got[2].1, "(main chunk)");
        assert!(matches!(got[2].0, Some(7 | 8)), "{got:?}");
    }

    #[test]
    fn a_pause_request_stops_at_the_next_line() {
        let (mut engine, dbg, seen) = session(&[], &[]);
        dbg.request_pause();
        assert!(dbg.armed());
        engine.load_chunk(SCRIPT, CHUNK).expect("load");
        let seen = lock(&seen).clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].reason, LuaStopReason::Pause);
        assert_eq!(seen[0].line, Some(1));
        assert!(!dbg.armed(), "the pause is spent");
    }

    #[test]
    fn nothing_is_armed_without_a_breakpoint_step_or_pause() {
        let (mut engine, dbg, seen) = session(&[], &[]);
        assert!(!dbg.armed());
        engine.load_chunk(SCRIPT, CHUNK).expect("load");
        assert!(lock(&seen).is_empty());
        // Unarmed, a line event returns before it is served or counted.
        assert_eq!(dbg.line_events(), 0);
        // Armed by a breakpoint on a line that never runs: line events flow,
        // nothing stops.
        dbg.set_breakpoints(CHUNK, &[100]);
        engine.load_chunk(SCRIPT, CHUNK).expect("load");
        assert!(dbg.line_events() > 0);
        assert!(lock(&seen).is_empty());
        dbg.set_breakpoints(CHUNK, &[]);
        // A breakpoint in another chunk name arms the hook but never stops
        // in this one; clearing it disarms.
        dbg.set_breakpoints("@other.lua", &[1]);
        assert!(dbg.armed());
        dbg.set_breakpoints("@other.lua", &[]);
        assert!(!dbg.armed());
    }

    #[test]
    fn a_handler_installed_after_the_breakpoints_arms_them() {
        let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        dbg.set_breakpoints(CHUNK, &[7]);
        assert!(!dbg.armed());
        let seen = Arc::new(Mutex::new(Vec::new()));
        dbg.set_handler(Box::new(Recorder {
            seen: seen.clone(),
            resumes: VecDeque::new(),
            evals: Vec::new(),
        }));
        assert!(dbg.armed(), "installing the handler arms the breakpoints");
        engine.load_chunk(SCRIPT, CHUNK).expect("load");
        assert_eq!(lines(&seen), [Some(7)]);
    }

    #[test]
    fn a_long_string_is_cut_without_converting_it_all() {
        let lua = Lua::new();
        let long = lua.create_string("x".repeat(1_000_000)).expect("string");
        let text = plain(&Value::String(long));
        assert_eq!(
            text,
            format!("{:?}", format!("{}...", "x".repeat(MAX_STRING_CHARS)))
        );
        let short = lua.create_string("ab").expect("string");
        assert_eq!(plain(&Value::String(short)), "\"ab\"");
    }

    #[test]
    fn without_the_level_offset_a_name_is_not_resolved_past_its_local() {
        struct NoOffset(Arc<Mutex<Vec<Result<String, String>>>>);
        impl LuaStopHandler for NoOffset {
            fn on_stop(&mut self, stop: &mut LuaStop<'_>) -> LuaResume {
                stop.offset = None;
                let r = stop.evaluate(0, "x").map(|v| v.value);
                lock(&self.0).push(r);
                LuaResume::Continue
            }
        }
        let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        let got = Arc::new(Mutex::new(Vec::new()));
        dbg.set_handler(Box::new(NoOffset(got.clone())));
        dbg.set_breakpoints(CHUNK, &[3]);
        engine
            .load_chunk("x = 'global'\nlocal x = 'local'\nlocal y = 1\n", CHUNK)
            .expect("load");
        let got = lock(&got).clone();
        assert_eq!(got.len(), 1);
        assert!(
            got[0].is_err(),
            "resolved past the shadowing local: {:?}",
            got[0]
        );
    }

    #[test]
    fn long_keys_and_multibyte_strings_are_cut_cleanly() {
        let lua = Lua::new();
        // 300 four-byte characters: the cut must not split one.
        let emoji = lua.create_string("\u{1F600}".repeat(300)).expect("string");
        let (short, more) = bounded_text(&emoji);
        assert!(more);
        assert_eq!(short.chars().count(), MAX_STRING_CHARS);
        assert!(!short.contains('\u{FFFD}'), "a split character");
        // A table key a megabyte long lists bounded.
        let t = lua.create_table().expect("table");
        t.raw_set("k".repeat(1_000_000), 1).expect("set");
        let key = Value::String(lua.create_string("k".repeat(1_000_000)).expect("key"));
        assert!(key_order(&key).2.len() <= MAX_STRING_CHARS);
    }

    #[test]
    fn a_handler_that_replaces_itself_at_a_stop_stays_replaced() {
        struct First(LuaDebugger, Arc<Mutex<Vec<&'static str>>>);
        struct Second(Arc<Mutex<Vec<&'static str>>>);
        impl LuaStopHandler for First {
            fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                lock(&self.1).push("first");
                self.0.set_handler(Box::new(Second(self.1.clone())));
                LuaResume::Continue
            }
        }
        impl LuaStopHandler for Second {
            fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                lock(&self.0).push("second");
                LuaResume::Continue
            }
        }
        let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        let got = Arc::new(Mutex::new(Vec::new()));
        dbg.set_handler(Box::new(First(dbg.clone(), got.clone())));
        dbg.set_breakpoints(CHUNK, &[1, 2]);
        engine
            .load_chunk("local a = 1\nlocal b = 2\n", CHUNK)
            .expect("load");
        assert_eq!(*lock(&got), ["first", "second"]);
    }

    /// A handler that holds a debugger handle and, when dropped, installs
    /// another handler through it.
    struct Reinstalls(LuaDebugger);

    impl LuaStopHandler for Reinstalls {
        fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
            LuaResume::Continue
        }
    }

    impl Drop for Reinstalls {
        fn drop(&mut self) {
            struct Quiet;
            impl LuaStopHandler for Quiet {
                fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                    LuaResume::Continue
                }
            }
            self.0.set_handler(Box::new(Quiet));
        }
    }

    #[test]
    fn a_replaced_handler_is_dropped_outside_the_handler_lock() {
        // Dropping the old handler under the slot's lock deadlocked here:
        // its destructor calls `set_handler`, which takes that lock.
        within(|| {
            let (_engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
            dbg.set_handler(Box::new(Reinstalls(dbg.clone())));
            dbg.set_handler(Box::new(Recorder {
                seen: Arc::new(Mutex::new(Vec::new())),
                resumes: VecDeque::new(),
                evals: Vec::new(),
            }));
            dbg.set_breakpoints(CHUNK, &[1]);
            assert!(dbg.armed(), "a handler is installed");
        });
    }

    /// The engine's teardown drops the handler; if that handler's destructor
    /// installs another one holding the debugger, the cycle the teardown broke
    /// must not form again.
    #[test]
    fn a_handler_installed_by_the_teardowns_drop_is_refused() {
        struct Holds {
            _held: LuaDebugger,
        }
        impl LuaStopHandler for Holds {
            fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                LuaResume::Continue
            }
        }
        struct Regrows(LuaDebugger);
        impl LuaStopHandler for Regrows {
            fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                LuaResume::Continue
            }
        }
        impl Drop for Regrows {
            fn drop(&mut self) {
                self.0.set_handler(Box::new(Holds {
                    _held: self.0.clone(),
                }));
            }
        }
        let (engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        let weak = Arc::downgrade(&dbg.0);
        dbg.set_breakpoints(CHUNK, &[1]);
        dbg.set_handler(Box::new(Regrows(dbg.clone())));
        assert!(dbg.armed());
        drop(engine);
        assert!(!dbg.armed(), "no handler after the engine is gone");
        drop(dbg);
        assert!(weak.upgrade().is_none(), "the debugger state leaked");
    }

    /// A handler that panics into a host that catches it is gone, and the
    /// debugger knows: nothing is armed until another is installed.
    #[test]
    fn a_handler_that_panics_disarms_the_debugger() {
        struct Panics;
        impl LuaStopHandler for Panics {
            fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                panic!("a handler's bug (expected by this test)");
            }
        }
        within(|| {
            let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
            dbg.set_handler(Box::new(Panics));
            dbg.set_breakpoints(CHUNK, &[1]);
            assert!(dbg.armed());
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = engine.load_chunk("local a = 1\n", CHUNK);
            }));
            assert!(caught.is_err(), "the panic reaches the host");
            assert!(!dbg.armed(), "no handler, so nothing is armed");
            let seen = Arc::new(Mutex::new(Vec::new()));
            dbg.set_handler(Box::new(Recorder {
                seen: seen.clone(),
                resumes: VecDeque::new(),
                evals: Vec::new(),
            }));
            engine.load_chunk("local a = 1\n", CHUNK).expect("load");
            assert_eq!(lines(&seen), [Some(1)]);
        });
    }

    /// The same while the host resumes the `emu.run` driver: the coroutine is
    /// not left marked as the one being resumed.
    #[test]
    fn a_handler_that_panics_in_the_driver_ends_its_turn() {
        struct Panics;
        impl LuaStopHandler for Panics {
            fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                panic!("a handler's bug (expected by this test)");
            }
        }
        within(|| {
            let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
            dbg.set_handler(Box::new(Panics));
            dbg.set_breakpoints(CHUNK, &[6]);
            engine.load_chunk(DRIVER, CHUNK).expect("load");
            let mut nes = synth_nes();
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = engine.on_frame(&mut nes);
            }));
            assert!(caught.is_err(), "the panic reaches the host");
            assert!(lock(&dbg.0.ctl).hosted.is_none());
        });
    }

    /// Stepping from a function whose result a coroutine is then resumed with,
    /// on the caller's line: the step ends on the caller's next line, not
    /// inside the coroutine, which the function did not call and the caller
    /// did.
    #[test]
    fn a_step_out_passes_a_coroutine_resumed_on_the_same_line() {
        let script = "\
local co = coroutine.wrap(function(x)  --L1
  local a = x                          --L2
  return a                             --L3
end)                                   --L4
local function foo()                   --L5
  return 1                             --L6
end                                    --L7
local function caller()                --L8
  local v = co(foo())                  --L9
  return v                             --L10
end                                    --L11
local r = caller()                     --L12
";
        for resume in [LuaResume::StepOut, LuaResume::StepOver] {
            let (mut engine, dbg, seen) = session(&[resume], &[]);
            dbg.set_breakpoints(CHUNK, &[6]);
            engine.load_chunk(script, CHUNK).expect("load");
            assert_eq!(lines(&seen), [Some(6), Some(10)], "{resume:?}");
        }
    }

    /// `g(f())`: stepping over or out of the end of `f` goes to the caller's
    /// next line, not into `g`, which is at `f`'s depth.
    #[test]
    fn a_step_passes_a_function_called_on_the_same_line() {
        let script = "\
local function f()                     --L1
  return 1                             --L2
end                                    --L3
local function g(x)                    --L4
  local y = x                          --L5
  return y                             --L6
end                                    --L7
local function caller()                --L8
  local v = g(f())                     --L9
  return v                             --L10
end                                    --L11
local r = caller()                     --L12
";
        for resume in [LuaResume::StepOut, LuaResume::StepOver] {
            let (mut engine, dbg, seen) = session(&[resume], &[]);
            dbg.set_breakpoints(CHUNK, &[2]);
            engine.load_chunk(script, CHUNK).expect("load");
            assert_eq!(lines(&seen), [Some(2), Some(10)], "{resume:?}");
        }
    }

    /// A capped list says that it was cut, and one that just fits does not.
    #[test]
    fn a_cut_list_ends_in_a_marker() {
        use std::fmt::Write as _;
        for (entries, cut) in [(MAX_CHILDREN, false), (MAX_CHILDREN + 1, true)] {
            let (mut engine, dbg, seen) = session(&[], &[]);
            dbg.set_breakpoints(CHUNK, &[3]);
            let script =
                format!("local t = {{}}\nfor i = 1, {entries} do t[i] = i end\nlocal z = 1\n");
            engine.load_chunk(&script, CHUNK).expect("load");
            let kids = lock(&seen)[0].children.clone();
            assert_eq!(kids.len(), MAX_CHILDREN + usize::from(cut));
            assert_eq!(kids.last().is_some_and(|(n, _)| n == MORE), cut);
        }
        // Upvalues: 120 locals in each of two enclosing functions, all used by
        // the innermost (a function holds at most 200 locals, so locals never
        // reach the cap).
        let mut script = String::new();
        for i in 0..120 {
            let _ = write!(script, "local a{i} = {i} ");
        }
        script.push_str("local function mid() ");
        for i in 0..120 {
            let _ = write!(script, "local b{i} = {i} ");
        }
        script.push_str("return function()\nlocal s = 0\n");
        for i in 0..120 {
            let _ = write!(script, "s = s + a{i} + b{i} ");
        }
        script.push_str("return s end end mid()()\n");
        let (mut engine, dbg, seen) = session(&[], &[]);
        dbg.set_breakpoints(CHUNK, &[2]);
        engine.load_chunk(&script, CHUNK).expect("load");
        let up = lock(&seen)[0].upvalues.clone();
        assert_eq!(up.len(), MAX_VARS + 1);
        assert_eq!(up[MAX_VARS].0, MORE);
    }

    #[test]
    fn a_handler_holding_the_debugger_does_not_keep_it_alive() {
        // Held only to form the cycle the engine's teardown breaks.
        struct Holds {
            _held: LuaDebugger,
        }
        impl LuaStopHandler for Holds {
            fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                LuaResume::Continue
            }
        }
        let (engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        let weak = Arc::downgrade(&dbg.0);
        dbg.set_handler(Box::new(Holds { _held: dbg.clone() }));
        drop(engine);
        drop(dbg);
        assert!(
            weak.upgrade().is_none(),
            "the debugger state outlived its engine and every host handle"
        );
    }

    #[test]
    fn a_debugged_chunk_name_must_be_a_file_name() {
        let (mut engine, _dbg, _seen) = session(&[], &[]);
        let e = engine
            .load_chunk("local a = 1", "=budget-guards")
            .expect_err("refused");
        assert!(e.to_string().contains("'@'"), "{e}");
    }

    #[test]
    fn a_handler_is_required_to_arm() {
        let (_engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        dbg.set_breakpoints(CHUNK, &[1]);
        assert!(!dbg.armed(), "no handler: the plain budget hook");
    }

    #[test]
    fn abort_fails_the_running_call_and_every_later_line() {
        let (mut engine, dbg, seen) = session(&[LuaResume::Abort], &[]);
        dbg.set_breakpoints(CHUNK, &[3]);
        let e = engine.load_chunk(SCRIPT, CHUNK).expect_err("aborted");
        assert!(e.to_string().contains(ABORTED), "{e}");
        assert!(dbg.aborted());
        assert_eq!(lock(&seen).len(), 1);
        // A `pcall` in the script catches one line's abort, not the next
        // line's: the session's end still reaches the host.
        let e = engine
            .load_chunk(
                "local ok = pcall(function() local a = 1 end)\nlocal b = 2\n",
                CHUNK,
            )
            .expect_err("still aborted");
        assert!(e.to_string().contains(ABORTED), "{e}");
        assert_eq!(lock(&seen).len(), 1, "no further stop is served");
    }

    #[test]
    fn inspection_runs_no_metamethod() {
        // `p` is the first table local, so the recorder expands it: with
        // `__pairs`, `__index` and `__tostring` all counting their calls.
        let script = "\
local hits = 0                                                              --L1
local p = setmetatable({ x = 5 }, {                                         --L2
  __index = function() hits = hits + 1 return 1 end,                        --L3
  __pairs = function() hits = hits + 1 return next, { y = 9 }, nil end,     --L4
  __tostring = function() hits = hits + 1 return 'x' end })                 --L5
local probe = hits                                                          --L6
";
        let (mut engine, dbg, seen) = session(&[], &["p.x", "p.missing", "hits"]);
        dbg.set_breakpoints(CHUNK, &[6]);
        engine.load_chunk(script, CHUNK).expect("load");
        let seen = lock(&seen).clone();
        assert_eq!(seen.len(), 1);
        // A raw read: the present field, and `nil` (not `__index`'s 1) for the
        // missing one; `hits` is still 0.
        assert_eq!(
            seen[0].eval,
            [Ok("5".to_owned()), Ok("nil".to_owned()), Ok("0".to_owned())]
        );
        // Expanded raw: the real field, not `__pairs`' substitute `y`.
        assert_eq!(seen[0].children, [("x".to_owned(), "5".to_owned())]);
    }

    #[test]
    fn locals_are_read_inside_a_coroutine() {
        within(|| {
            let script = "\
local co = coroutine.wrap(function(n)  --L1
  local inner = n * 2                 --L2
  coroutine.yield(inner)              --L3
end)                                  --L4
local got = co(21)                    --L5
";
            let (mut engine, dbg, seen) = session(&[], &["inner", "n"]);
            dbg.set_breakpoints(CHUNK, &[3]);
            engine.load_chunk(script, CHUNK).expect("load");
            let seen = lock(&seen).clone();
            assert_eq!(seen.len(), 1);
            assert!(
                seen[0]
                    .locals
                    .contains(&("inner".to_owned(), "42".to_owned())),
                "{:?}",
                seen[0].locals
            );
            assert_eq!(seen[0].eval, [Ok("42".to_owned()), Ok("21".to_owned())]);
        });
    }

    #[test]
    fn step_in_passes_through_the_sandboxs_own_lua() {
        within(|| {
            // `pcall` is the sandbox's Lua wrapper (`=budget-guards`), not the
            // script's: stepping in on line 2 must land in `f` (line 1's body),
            // never inside the wrapper.
            let script = "\
local function f(x) return x + 1 end   --L1
local ok, v = pcall(f, 41)             --L2
local after = v                        --L3
";
            let (mut engine, dbg, seen) = session(&[LuaResume::StepIn, LuaResume::StepIn], &[]);
            dbg.set_breakpoints(CHUNK, &[2]);
            engine.load_chunk(script, CHUNK).expect("load");
            let seen = lock(&seen).clone();
            assert!(seen.len() >= 2, "{seen:?}");
            for s in &seen {
                assert_eq!(
                    s.frames[0].source, CHUNK,
                    "a stop outside the script: {s:?}"
                );
                assert!(s.frames[0].debugged);
            }
            // (Lua cannot name a function called from the host's `pcall`.)
            assert_eq!(seen[1].line, Some(1));
        });
    }

    #[test]
    fn env_is_not_listed_as_an_upvalue() {
        // `g` reads a global, so its only upvalue is `_ENV`; it is left out.
        let script = "\
total = 7                     --L1
local function g()            --L2
  return total                --L3
end                           --L4
local r = g()                 --L5
";
        let (mut engine, dbg, seen) = session(&[], &["total"]);
        dbg.set_breakpoints(CHUNK, &[3]);
        engine.load_chunk(script, CHUNK).expect("load");
        let seen = lock(&seen).clone();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].upvalues, Vec::<(String, String)>::new());
        // The global still evaluates.
        assert_eq!(seen[0].eval, [Ok("7".to_owned())]);
    }

    #[test]
    fn a_step_out_of_the_outermost_frame_finishes_in_the_next_entry() {
        // Stepping out of a callback's own frame returns to the host; the
        // step must end at the script's next line (the next entry), not stay
        // pending with the line hook armed for good.
        let (mut engine, dbg, seen) = session(&[LuaResume::StepOut], &[]);
        dbg.set_breakpoints(CHUNK, &[1]);
        engine
            .load_chunk("local a = 1\nlocal b = 2\n", CHUNK)
            .expect("load");
        dbg.set_breakpoints(CHUNK, &[]);
        assert_eq!(lines(&seen), [Some(1)]);
        assert!(dbg.armed(), "the step is pending");
        engine
            .load_chunk("local c = 3\n", CHUNK)
            .expect("second entry");
        let seen_now = lock(&seen).clone();
        assert_eq!(seen_now.len(), 2);
        assert_eq!(seen_now[1].reason, LuaStopReason::Step);
        assert!(!dbg.armed(), "the step completed and nothing is armed");
    }

    /// Load `script` with one breakpoint, run a frame, clear the breakpoint and
    /// run `frames` more. Returns the lines stopped at.
    fn step_through(script: &str, bp: u32, resume: LuaResume, frames: usize) -> Vec<Option<u32>> {
        let (mut engine, dbg, seen) = session(&[resume], &[]);
        dbg.set_breakpoints(CHUNK, &[bp]);
        engine.load_chunk(script, CHUNK).expect("load");
        let mut nes = synth_nes();
        engine.on_frame(&mut nes).expect("first frame");
        dbg.set_breakpoints(CHUNK, &[]);
        for _ in 0..frames {
            engine.on_frame(&mut nes).expect("frame");
        }
        assert!(!dbg.armed(), "the step completed");
        lines(&seen)
    }

    const DRIVER: &str = "\
emu.onFrame(function()        --L1
  local c = 1                 --L2
end)                          --L3
emu.run(function()            --L4
  while true do               --L5
    emu.frameadvance()        --L6
    local t = 1               --L7
  end                         --L8
end)                          --L9
";

    /// `next` on `emu.frameadvance()` finishes on the driver's next line, in
    /// the next frame, not in the callback that runs before it.
    #[test]
    fn a_step_waits_for_the_emu_run_driver_to_be_resumed() {
        within(|| {
            for resume in [LuaResume::StepOver, LuaResume::StepIn] {
                let got = step_through(DRIVER, 6, resume, 1);
                let want = if resume == LuaResume::StepOver { 7 } else { 2 };
                assert_eq!(got, [Some(6), Some(want)], "{resume:?}");
            }
        });
    }

    /// A driver the script replaced is never resumed again: the step ends at
    /// the next line that runs instead of staying armed for good.
    #[test]
    fn a_step_in_an_abandoned_driver_ends_elsewhere() {
        within(|| {
            let (mut engine, dbg, seen) = session(&[LuaResume::StepOver], &[]);
            dbg.set_breakpoints(CHUNK, &[6]);
            engine.load_chunk(DRIVER, CHUNK).expect("load");
            let mut nes = synth_nes();
            engine.on_frame(&mut nes).expect("frame");
            dbg.set_breakpoints(CHUNK, &[]);
            engine
                .load_chunk("emu.run(function() end)\n", "@other.lua")
                .expect("replaces the driver");
            engine.on_frame(&mut nes).expect("frame");
            assert_eq!(lines(&seen), [Some(6), Some(2)]);
            assert!(!dbg.armed());
        });
    }

    /// A driver that installs its own replacement and yields is abandoned too,
    /// although it could still be resumed: the step ends in the replacement.
    #[test]
    fn a_step_in_a_driver_that_replaced_itself_ends_in_the_new_one() {
        within(|| {
            let script = "\
emu.run(function()            --L1
  emu.run(function()          --L2
    local b = 1               --L3
  end)                        --L4
  emu.frameadvance()          --L5
  local never = 1             --L6
end)                          --L7
";
            let got = step_through(script, 5, LuaResume::StepOver, 1);
            assert_eq!(got, [Some(5), Some(3)]);
        });
    }

    /// So is one that a callback replaces while it waits for its next frame: a
    /// replacement that runs once must not finish before the step does.
    #[test]
    fn a_step_in_a_driver_that_a_callback_replaces_ends_in_the_new_one() {
        within(|| {
            let script = "\
emu.onFrame(function()        --L1
  if n == 1 then              --L2
    emu.run(function()        --L3
      local b = 1             --L4
    end)                      --L5
  end                         --L6
  n = (n or 0) + 1            --L7
end)                          --L8
emu.run(function()            --L9
  emu.frameadvance()          --L10
  local never = 1             --L11
end)                          --L12
";
            for step in [LuaResume::StepOver, LuaResume::StepOut] {
                assert_eq!(step_through(script, 10, step, 1), [Some(10), Some(4)]);
            }
        });
    }

    /// The host calls callbacks one after another at one depth: stepping out of
    /// the first stops in the second, and out of the last one in the driver.
    #[test]
    fn a_step_out_of_a_callback_stops_in_the_next_one() {
        within(|| {
            let script = "\
emu.onFrame(function()        --L1
  local a = 1                 --L2
  local b = 2                 --L3
end)                          --L4
emu.onFrame(function()        --L5
  local c = 3                 --L6
end)                          --L7
emu.run(function()            --L8
  while true do               --L9
    emu.frameadvance()        --L10
  end                         --L11
end)                          --L12
";
            let out = |bp| step_through(script, bp, LuaResume::StepOut, 0);
            assert_eq!(out(2), [Some(2), Some(6)]);
            assert_eq!(out(6), [Some(6), Some(10)]);
        });
    }

    /// `next` on `return f(x)` runs the callee, which takes the frame's place.
    #[test]
    fn step_over_a_tail_call_does_not_stop_in_the_callee() {
        let script = "\
local function leaf(x)                --L1
  return x + 1                        --L2
end                                   --L3
local function count(n)               --L4
  if n == 0 then return leaf(n) end   --L5
  return count(n - 1)                 --L6
end                                   --L7
local r = count(3)                    --L8
local done = r                        --L9
";
        for resume in [LuaResume::StepOver, LuaResume::StepOut] {
            let (mut engine, dbg, seen) = session(&[resume, LuaResume::Abort], &[]);
            dbg.set_breakpoints(CHUNK, &[6]);
            // The second stop ends the session, so the breakpoint on line 6
            // cannot be what stops inside the recursion.
            let _ = engine.load_chunk(script, CHUNK);
            assert_eq!(lock(&seen)[0].reason, LuaStopReason::Breakpoint);
            assert_eq!(lines(&seen)[1], Some(6), "the breakpoint, recursing");

            let (mut engine, dbg, seen) = session(&[LuaResume::StepIn, resume], &[]);
            dbg.set_breakpoints(CHUNK, &[8]);
            engine.load_chunk(script, CHUNK).expect("load");
            let seen = lock(&seen).clone();
            assert_eq!(seen[1].line, Some(5), "stepped into count");
            let third = seen[2].line;
            if resume == LuaResume::StepOver {
                assert_eq!(third, Some(6));
            } else {
                assert!(matches!(third, Some(8 | 9)), "{third:?}");
            }
        }
        // From line 6 itself, with nothing else armed.
        let (mut engine, dbg, seen) = session(
            &[LuaResume::StepIn, LuaResume::StepOver, LuaResume::StepOver],
            &[],
        );
        dbg.set_breakpoints(CHUNK, &[8]);
        engine.load_chunk(script, CHUNK).expect("load");
        let got = lines(&seen);
        assert_eq!(got[..3], [Some(8), Some(5), Some(6)]);
        assert!(matches!(got[3], Some(8 | 9)), "{got:?}");
    }

    const COROUTINE: &str = "\
local function wait(x)                --L1
  local y = coroutine.yield(x)        --L2
  return y                            --L3
end                                   --L4
local co = coroutine.wrap(function()  --L5
  local a = wait(1)                   --L6
  return a                            --L7
end)                                  --L8
local function pull()                 --L9
  local v = co()                      --L10
  return v                            --L11
end                                   --L12
local w = pull()                      --L13
local z = w                           --L14
";

    /// A coroutine has a stack of its own, shallower than its resumer's: its
    /// depth says nothing about the frame the step began in.
    #[test]
    fn steps_know_which_coroutine_they_began_in() {
        let after = |bp, resume| {
            let (mut engine, dbg, seen) = session(&[resume], &[]);
            dbg.set_breakpoints(CHUNK, &[bp]);
            engine.load_chunk(COROUTINE, CHUNK).expect("load");
            let got = lines(&seen);
            assert_eq!(got[0], Some(bp));
            got[1]
        };
        // Over a resume: not into the coroutine.
        assert_eq!(after(10, LuaResume::StepOver), Some(11));
        // Over or out of a yield: to the code that resumed it, deeper or not.
        assert_eq!(after(2, LuaResume::StepOver), Some(11));
        assert_eq!(after(2, LuaResume::StepOut), Some(11));
        // Into a resume: the coroutine's first line.
        assert_eq!(after(10, LuaResume::StepIn), Some(6));
    }

    #[test]
    fn a_breakpoint_in_the_emu_run_driver_stops() {
        within(|| {
            // The driver coroutine is created while nothing is armed; a
            // breakpoint set later must still stop inside it.
            let script = "\
emu.run(function()            --L1
  local tick = 0              --L2
  while true do               --L3
    tick = tick + 1           --L4
    emu.frameadvance()        --L5
  end                         --L6
end)                          --L7
";
            let (mut engine, dbg, seen) = session(&[], &["tick"]);
            engine.load_chunk(script, CHUNK).expect("load");
            let mut nes = synth_nes();
            engine.on_frame(&mut nes).expect("unarmed frame");
            assert!(lock(&seen).is_empty());
            dbg.set_breakpoints(CHUNK, &[5]);
            engine.on_frame(&mut nes).expect("armed frame");
            let seen = lock(&seen).clone();
            assert_eq!(seen.len(), 1, "{seen:?}");
            assert_eq!(seen[0].line, Some(5));
            // The first frame ran unarmed (tick 1); this is the second.
            assert_eq!(seen[0].eval, [Ok("2".to_owned())]);
        });
    }

    #[test]
    fn a_coroutine_created_while_armed_is_not_charged_for_lines_later() {
        within(|| {
            // Created while armed, the driver keeps a line mask unless the hook
            // is refreshed; a disarmed entry must not charge line events to the
            // budget (each would count as 10,000 instructions).
            let script = "\
emu.run(function()
  while true do
    local a = 1
    local b = 2
    local c = 3
    emu.frameadvance()
  end
end)
";
            let (mut engine, dbg, _seen) = session(&[], &[]);
            dbg.set_breakpoints(CHUNK, &[100]);
            engine.load_chunk(script, CHUNK).expect("load (armed)");
            dbg.set_breakpoints(CHUNK, &[]);
            engine.set_instruction_budget(25_000);
            let mut nes = synth_nes();
            for _ in 0..5 {
                engine.on_frame(&mut nes).expect("within budget");
            }
        });
    }

    #[test]
    fn a_kept_coroutine_created_while_armed_is_not_charged_for_lines() {
        within(|| {
            // Not the driver (whose mask is refreshed): a plain coroutine made
            // while armed keeps its line mask. Disarmed later, its line events
            // must not be charged to the budget (each would cost 10,000).
            let script = "\
co = coroutine.wrap(function()
  while true do
    local a = 1
    local b = 2
    local c = 3
    coroutine.yield()
  end
end)
emu.onFrame(function() co() end)
";
            let (mut engine, dbg, _seen) = session(&[], &[]);
            dbg.set_breakpoints(CHUNK, &[100]);
            engine.load_chunk(script, CHUNK).expect("load (armed)");
            dbg.set_breakpoints(CHUNK, &[]);
            engine.set_instruction_budget(25_000);
            let mut nes = synth_nes();
            for _ in 0..5 {
                engine.on_frame(&mut nes).expect("within budget");
            }
        });
    }

    #[test]
    fn a_coroutine_inside_the_driver_still_hits_the_budget() {
        within(|| {
            // The driver carries its own (refreshed) hook; a coroutine it creates
            // copies that hook, so a runaway loop there is still capped.
            let script = "\
emu.run(function()
  while true do
    coroutine.wrap(function() while true do end end)()
    emu.frameadvance()
  end
end)
";
            let (mut engine, _dbg, _seen) = session(&[], &[]);
            engine.load_chunk(script, CHUNK).expect("load");
            engine.set_instruction_budget(100_000);
            let mut nes = synth_nes();
            let e = engine.on_frame(&mut nes).expect_err("budget");
            assert!(
                e.to_string().contains(crate::mlua_backend::BUDGET_EXCEEDED),
                "{e}"
            );
        });
    }

    #[test]
    fn a_breakpoint_in_a_kept_coroutine_created_unarmed_stops() {
        within(|| {
            // A coroutine (not the driver) created while nothing was armed and
            // resumed every frame: a breakpoint set later must stop inside it.
            let script = "\
co = coroutine.wrap(function()       --L1
  local n = 0                        --L2
  while true do                      --L3
    n = n + 1                        --L4
    coroutine.yield(n)               --L5
  end                                --L6
end)                                 --L7
emu.onFrame(function() co() end)     --L8
";
            let (mut engine, dbg, seen) = session(&[], &["n"]);
            engine.load_chunk(script, CHUNK).expect("load (unarmed)");
            let mut nes = synth_nes();
            engine.on_frame(&mut nes).expect("unarmed frame");
            assert!(lock(&seen).is_empty());
            dbg.set_breakpoints(CHUNK, &[5]);
            engine.on_frame(&mut nes).expect("armed frame");
            let seen = lock(&seen).clone();
            assert_eq!(seen.len(), 1, "{seen:?}");
            assert_eq!(seen[0].line, Some(5));
            assert_eq!(seen[0].eval, [Ok("2".to_owned())]);
        });
    }

    #[test]
    fn coroutine_wrap_keeps_its_semantics_in_the_debuggable_engine() {
        within(|| {
            let (mut engine, _dbg, _seen) = session(&[], &[]);
            engine
            .load_chunk(
                "local g = coroutine.wrap(function(a) local b = coroutine.yield(a + 1) return b * 2 end)\n\
                 assert(g(1) == 2)\n\
                 assert(g(5) == 10)\n\
                 local ok, e = pcall(coroutine.wrap(function() error({code = 7}) end))\n\
                 assert(not ok and e.code == 7)\n",
                CHUNK,
            )
            .expect("wrap semantics");
        });
    }

    #[test]
    fn a_lookup_error_is_reported_not_taken_for_a_missing_local() {
        // With `getlocal` addressed past the stack it raises; the lookup must
        // report that, not fall through to the global of the same name.
        struct Broken(Arc<Mutex<Vec<Result<String, String>>>>);
        impl LuaStopHandler for Broken {
            fn on_stop(&mut self, stop: &mut LuaStop<'_>) -> LuaResume {
                stop.offset = Some(10_000);
                let r = stop.evaluate(0, "x").map(|v| v.value);
                lock(&self.0).push(r);
                LuaResume::Continue
            }
        }
        let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        let got = Arc::new(Mutex::new(Vec::new()));
        dbg.set_handler(Box::new(Broken(got.clone())));
        dbg.set_breakpoints(CHUNK, &[2]);
        engine
            .load_chunk("x = 'global'\nlocal y = 1\n", CHUNK)
            .expect("load");
        let got = lock(&got).clone();
        assert_eq!(got.len(), 1);
        assert!(got[0].is_err(), "fell through to the global: {:?}", got[0]);
    }

    #[test]
    fn a_global_resolves_in_the_frames_own_env() {
        let script = "\
local _ENV = { answer = 42 }   --L1
local probe = answer           --L2
";
        let (mut engine, dbg, seen) = session(&[], &["answer"]);
        dbg.set_breakpoints(CHUNK, &[2]);
        engine.load_chunk(script, CHUNK).expect("load");
        assert_eq!(lock(&seen)[0].eval, [Ok("42".to_owned())]);
    }

    #[test]
    fn line_zero_is_not_a_breakpoint() {
        let (_engine, dbg, _seen) = session(&[], &[]);
        dbg.set_breakpoints(CHUNK, &[0]);
        assert!(!dbg.armed(), "line 0 arms nothing");
    }

    #[test]
    fn a_stop_hands_over_what_the_script_printed() {
        struct Drain(Arc<Mutex<Vec<String>>>);
        impl LuaStopHandler for Drain {
            fn on_stop(&mut self, stop: &mut LuaStop<'_>) -> LuaResume {
                lock(&self.0).extend(stop.drain_log());
                LuaResume::Continue
            }
        }
        let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        let got = Arc::new(Mutex::new(Vec::new()));
        dbg.set_handler(Box::new(Drain(got.clone())));
        dbg.set_breakpoints(CHUNK, &[2]);
        engine
            .load_chunk("print('before')\nlocal x = 1\n", CHUNK)
            .expect("load");
        assert_eq!(*lock(&got), ["before".to_owned()]);
    }

    #[test]
    fn a_frame_out_of_range_and_a_cyclic_table() {
        struct Probe(Arc<Mutex<Vec<String>>>);
        impl LuaStopHandler for Probe {
            fn on_stop(&mut self, stop: &mut LuaStop<'_>) -> LuaResume {
                let out_of_range = format!("{:?}", stop.evaluate(99, "t").map(|v| v.value));
                let t = stop.evaluate(0, "t").expect("t");
                let h = t.children.expect("table");
                let kids = stop.children(h).expect("children");
                // `t.self` is `t`: the same handle comes back.
                let same = kids
                    .iter()
                    .find(|v| v.name == "self")
                    .and_then(|v| v.children)
                    == Some(h);
                lock(&self.0).extend([out_of_range, format!("{same:?}")]);
                LuaResume::Continue
            }
        }
        let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
        let got = Arc::new(Mutex::new(Vec::new()));
        dbg.set_handler(Box::new(Probe(got.clone())));
        dbg.set_breakpoints(CHUNK, &[3]);
        engine
            .load_chunk("local t = {}\nt.self = t\nlocal z = 1\n", CHUNK)
            .expect("load");
        let got = lock(&got).clone();
        assert_eq!(
            got,
            ["Err(\"no Lua frame 99\")".to_owned(), "true".to_owned()]
        );
    }

    #[test]
    fn the_sandbox_has_no_debug_library() {
        let (mut engine, _dbg) = ScriptEngine::new_debuggable().expect("engine");
        engine
            .load_chunk(
                "assert(debug == nil and require == nil and package == nil)",
                CHUNK,
            )
            .expect("no debug global");
    }

    #[test]
    fn a_stop_does_not_charge_the_budget() {
        within(|| {
            // A tiny budget that the script fits; a stop in the middle, served by
            // a handler that sleeps, must not trip it (waiting runs no VM code).
            struct Slow;
            impl LuaStopHandler for Slow {
                fn on_stop(&mut self, _stop: &mut LuaStop<'_>) -> LuaResume {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    LuaResume::Continue
                }
            }
            let (mut engine, dbg) = ScriptEngine::new_debuggable().expect("engine");
            engine.set_instruction_budget(20_000);
            dbg.set_handler(Box::new(Slow));
            dbg.set_breakpoints(CHUNK, &[2]);
            engine
                .load_chunk("local a = 1\nlocal b = a + 1\nlocal c = b\n", CHUNK)
                .expect("within budget");
        });
    }

    fn synth_nes() -> rustynes_core::Nes {
        let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
        bytes.resize(16, 0);
        let mut prg = vec![0u8; 16 * 1024];
        prg[0] = 0x4C; // JMP $C000
        prg[2] = 0xC0;
        let len = prg.len();
        prg[len - 3] = 0xC0; // reset vector $C000
        bytes.extend_from_slice(&prg);
        bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
        rustynes_core::Nes::from_rom(&bytes).expect("rom")
    }

    /// The per-frame cost of a busy `onFrame` callback on: an ordinary
    /// engine; a debuggable one with a handler and nothing armed (the
    /// default state of a DAP session with no Lua breakpoint); and one armed
    /// by a breakpoint on a line that never runs (every line pays the line
    /// hook). `cargo test -p rustynes-script --release --features lua-debug
    /// -- --ignored --nocapture measure_hook_cost`; the figures are recorded
    /// in `docs/dap-debugger.md`.
    #[test]
    #[ignore = "a timing measurement, run by hand"]
    fn measure_hook_cost() {
        const BUSY: &str = "\
emu.onFrame(function()
  local acc = 0
  for i = 1, 20000 do acc = acc + (i % 7) end
end)
";
        const FRAMES: u32 = 300;
        let time = |mut engine: ScriptEngine, dbg: Option<&LuaDebugger>| {
            let mut nes = synth_nes();
            engine.load_chunk(BUSY, CHUNK).expect("load");
            let start = std::time::Instant::now();
            for _ in 0..FRAMES {
                engine.on_frame(&mut nes).expect("frame");
            }
            let per = start.elapsed() / FRAMES;
            (per, dbg.map_or(0, LuaDebugger::line_events))
        };
        let mut rows = Vec::new();
        for round in 0..3 {
            let plain = time(ScriptEngine::new().expect("engine"), None);
            let (e, d, _) = session(&[], &[]);
            let unarmed = time(e, Some(&d));
            let (e, d, _) = session(&[], &[]);
            d.set_breakpoints(CHUNK, &[999]);
            let armed = time(e, Some(&d));
            rows.push((round, plain, unarmed, armed));
        }
        for (round, plain, unarmed, armed) in rows {
            println!(
                "round {round}: plain {:?}/frame; debuggable unarmed {:?}/frame ({} line events); armed {:?}/frame ({} line events)",
                plain.0, unarmed.0, unarmed.1, armed.0, armed.1
            );
            assert_eq!(unarmed.1, 0);
        }
    }
}
