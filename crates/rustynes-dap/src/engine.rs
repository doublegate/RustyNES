// SPDX-License-Identifier: GPL-3.0-or-later
//! The debugger engine: one [`Nes`], its debug information, breakpoints,
//! source-line stepping and a shadow call stack.
//!
//! Both front ends (the DAP server in [`crate::dap`] and the GDB stub in
//! [`crate::gdb`]) drive this and nothing else, so a behaviour pinned in one
//! front end's tests is the same behaviour in the other.
//!
//! # Breakpoints are the core's
//!
//! Execution breakpoints are the core's own (`Nes::add_breakpoint`, the
//! `debug-hooks` feature) — the same mechanism the frontend debugger, Lua and
//! `rustynes-mcp` use; nothing here re-implements a PC check. The engine keeps
//! *why* each address is armed and re-arms the core's list as the union:
//!
//! - **user** breakpoints (a source line's statement starts, a function's
//!   entry, a raw address from an instruction breakpoint or GDB `Z0`) stop
//!   and are reported;
//! - **frame hooks** (every function's entry, and the address where its frame
//!   base becomes valid) are recorded and execution continues without a stop;
//! - one **temporary** breakpoint carries a step over a `JSR` or a step out.
//!
//! The core stops `run_frame` *before* executing a breakpoint PC and skips
//! that PC once on the next call, so a hook costs one return from `run_frame`
//! and execution resumes exactly where it was: the emulated machine never
//! sees the debugger (no cycle is added, no register changed). That is what
//! keeps a debugging session on the determinism contract: the same ROM and
//! the same requests give the same stops.
//!
//! # The shadow call stack
//!
//! The 6502 has no frame pointer, and neither cc65 nor llvm-mos emits call
//! frame information an unwinder could use, so the engine records frames as
//! they are made: at a function's entry hook it pushes `(function, S)`, with
//! `S` the hardware stack pointer just after the `JSR`; at the function's
//! frame hook it samples the frame base into that entry. A frame whose entry
//! `S` is below the current `S` has returned (its `RTS` raised `S` past it)
//! and is pruned. The return address of a frame is the word its `JSR`
//! pushed, at `$0100 + S + 1`, so caller positions come from the real stack,
//! not from a model of it. Recursion and interrupts nest naturally; code
//! entered without a hooked entry (a hand-written assembler routine, a
//! library function) shows as a frame with no variables.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rustynes_core::Nes;
use rustynes_core::stack_follow::{StackFollower, StackStep};

use crate::debuginfo::{DebugInfo, Encoding, FrameBase, Function, Loc, VarLoc, Variable};

/// The most distinct addresses user breakpoints may arm (each source line
/// can have several statement starts).
pub const MAX_BREAKPOINT_ADDRS: usize = 256;
/// The most instructions one line step may execute before it gives up and
/// reports a stop where it is (a line that waits for an event that never
/// comes must not hang the session).
pub const MAX_STEP_INSTRUCTIONS: u64 = 5_000_000;
/// The most bytes one memory read returns.
pub const MAX_READ_BYTES: usize = 0x1_0000;
/// The deepest shadow stack kept (deeper is a runaway recursion or an
/// unbalanced stack; the oldest frames are dropped).
pub const MAX_FRAMES: usize = 128;

/// Why execution stopped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    /// A user breakpoint at the current PC.
    Breakpoint,
    /// A step completed.
    Step,
    /// The client asked to pause, or a step ended without reaching its target
    /// ([`Engine::supersede_flag`], or a frame hook that loaded a state).
    Pause,
    /// Launched and not yet run.
    Entry,
    /// The CPU executed a JAM (KIL) opcode; the program cannot continue.
    Jam,
    /// A line step ran [`MAX_STEP_INSTRUCTIONS`] without reaching a new line.
    StepLimit,
}

/// How a line step treats calls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepKind {
    /// Step over calls (DAP `next`).
    Over,
    /// Step into calls that have source (DAP `stepIn`).
    In,
    /// Run until the current function returns (DAP `stepOut`).
    Out,
}

/// One recorded call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Shadow {
    func: usize,
    entry_s: u8,
    /// The same without its wrap, for telling which of two frames is the deeper
    /// one ([`StackFollower::sp`]).
    depth: i32,
    base: Option<u16>,
}

/// One frame of a stack trace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrameView {
    /// The PC this frame is at: the current PC for the innermost frame, the
    /// address of the `JSR` for a caller.
    pub pc: u16,
    /// The function, as an index into [`DebugInfo::functions`].
    pub func: Option<usize>,
    /// Its frame base, when sampled.
    pub base: Option<u16>,
    /// The source line at `pc`.
    pub loc: Option<Loc>,
    /// The name to show.
    pub name: String,
}

/// A variable's value, rendered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Value {
    /// Text for the editor.
    pub text: String,
    /// The address read, when there is one (an editor's memory view).
    pub addr: Option<u16>,
}

/// A host callback run after every completed emulated frame.
///
/// v3.7.4 `DB-4`: the debugged Lua script's per-frame entry. It gets the
/// machine, as the frontend's script runner does between frames. `Send`,
/// because the DAP session runs on its own thread.
pub type FrameHook = Box<dyn FnMut(&mut Nes) + Send>;

/// The engine.
pub struct Engine {
    nes: Nes,
    info: Option<DebugInfo>,
    source_bps: HashMap<usize, BTreeSet<u16>>,
    function_bps: BTreeSet<u16>,
    addr_bps: BTreeSet<u16>,
    user: BTreeSet<u16>,
    entries: HashMap<u16, Vec<usize>>,
    hooks: HashMap<u16, Vec<usize>>,
    /// The temporary breakpoint: an address and, when a call has to have
    /// returned, the least stack depth it counts at.
    temp: Option<(u16, Option<i32>)>,
    /// How deep the stack is, across the wrap of `S`
    /// (`T-DAP-STACK-DEPTH`). Two values of `S` do not say it: from `$FD` down to
    /// `$03` is a function with 250 bytes on the stack, or six bytes pushed by one
    /// that began at `$03`. The machine runs whole frames between stops, and the
    /// core's trace ring has kept `S` for every instruction of them
    /// ([`Self::follow`]).
    depth: StackFollower,
    frames: Vec<Shadow>,
    seen: Option<(u16, u64)>,
    /// The per-frame host callback, if any, and the frame it last ran after.
    frame_hook: Option<FrameHook>,
    hooked_frame: u64,
    /// Set by a frame hook that served a stop of its own from which the client
    /// resumed: a step of the 6502 in progress is over then (see
    /// [`Self::supersede_flag`]).
    superseded: Arc<AtomicBool>,
    /// The frame hook put the machine on another timeline since the step in
    /// progress began. What the step goes by (a depth, a line, a target) was taken
    /// on the one it left, so the step is over ([`Self::ended_stop`]). Its own
    /// flag, because the shared one is the hook's owner's to lower and says that
    /// the client resumed. Every step lowers it as it begins, since a run that is
    /// no step may raise it and goes on.
    moved: bool,
    /// v3.7.4 DB-3: the guest profiler, while a client has it running. Fed
    /// after every `run_frame`, including the partial ones a hook or a
    /// breakpoint returns, so its per-frame totals cover whole frames.
    #[cfg(feature = "guest-profiler")]
    profiler: Option<rustynes_core::profiler::GuestProfiler>,
}

impl Engine {
    /// Wrap a machine and (optionally) its debug information. Frame hooks are
    /// armed at once, so frames are recorded from the first instruction.
    #[must_use]
    pub fn new(nes: Nes, info: Option<DebugInfo>) -> Self {
        let depth = StackFollower::new(nes.cpu().s);
        let mut e = Self {
            nes,
            depth,
            info,
            source_bps: HashMap::new(),
            function_bps: BTreeSet::new(),
            addr_bps: BTreeSet::new(),
            user: BTreeSet::new(),
            entries: HashMap::new(),
            hooks: HashMap::new(),
            temp: None,
            frames: Vec::new(),
            seen: None,
            frame_hook: None,
            hooked_frame: 0,
            superseded: Arc::new(AtomicBool::new(false)),
            moved: false,
            #[cfg(feature = "guest-profiler")]
            profiler: None,
        };
        e.nes.set_trace_enabled(true);
        e.nes.clear_trace();
        e.place_hooks();
        e.sync();
        e
    }

    /// The machine (read-only).
    #[must_use]
    pub const fn nes(&self) -> &Nes {
        &self.nes
    }

    /// Install (or remove) the per-frame host callback. It runs once each
    /// time the machine completes a frame from now on, whichever run or step
    /// completed it; a session without one runs exactly as before.
    pub fn set_frame_hook(&mut self, hook: Option<FrameHook>) {
        self.hooked_frame = self.nes.frame();
        self.frame_hook = hook;
    }

    /// Run the per-frame callback if a frame completed since it last ran.
    fn after_run(&mut self) {
        if let Some(hook) = self.frame_hook.as_mut() {
            let f = self.nes.frame();
            if f != self.hooked_frame {
                let generation = self.nes.timeline_generation();
                let at = (self.nes.cpu().pc, self.nes.cpu().s);
                hook(&mut self.nes);
                // Sampled after the callback: a script that loaded a save
                // state moved the frame counter, and the next completed frame
                // is counted from where the machine now is.
                self.hooked_frame = self.nes.frame();
                // A callback that loaded a save state put the machine on
                // another timeline: the shadow call stack and the arrival
                // cache describe calls made on the one it left, so neither
                // may build the next stack trace. Frames are recorded again
                // from the next arrival. So did one that moved PC or S
                // (`emu:setState`): the code it jumped to was not called by
                // the recorded frames. A callback that only read the machine
                // leaves both as they were.
                if self.nes.timeline_generation() != generation
                    || (self.nes.cpu().pc, self.nes.cpu().s) != at
                {
                    self.frames.clear();
                    self.seen = None;
                    self.nes.clear_trace();
                    self.depth = StackFollower::new(self.nes.cpu().s);
                    self.moved = true;
                }
            }
        }
    }

    /// The flag a frame hook raises when the client resumed from a stop the
    /// hook served. A step in progress then returns [`Stop::Pause`] as soon as
    /// the hook has returned, instead of going on towards its own stop: the
    /// resume was for every thread. The owner of the hook lowers it.
    #[must_use]
    pub fn supersede_flag(&self) -> Arc<AtomicBool> {
        self.superseded.clone()
    }

    /// Where a step stops once it has been superseded, or its timeline was left
    /// ([`Self::moved`]), or `None` if neither: at once, and on a user breakpoint if there is one here. The step's
    /// own target no longer counts.
    fn ended_stop(&self) -> Option<Stop> {
        (self.moved || self.superseded.load(Ordering::Relaxed)).then(|| {
            if self.user.contains(&self.pc()) {
                Stop::Breakpoint
            } else {
                Stop::Pause
            }
        })
    }

    /// v3.7.4 DB-3: start (or restart from zero) the guest profiler at the
    /// current cycle.
    #[cfg(feature = "guest-profiler")]
    pub fn profiler_start(&mut self) {
        self.profiler = Some(rustynes_core::profiler::GuestProfiler::start(&mut self.nes));
    }

    /// v3.7.4 DB-3: stop the guest profiler and drop its counts. The trace
    /// ring it read stays on: [`Self::follow`] reads it too.
    #[cfg(feature = "guest-profiler")]
    pub fn profiler_stop(&mut self) {
        self.profiler = None;
    }

    /// v3.7.4 DB-3: the running profile, brought up to the current cycle
    /// first (an instruction step since the last frame is attributed, as
    /// untraced). `None` when no profile is running.
    #[cfg(feature = "guest-profiler")]
    pub fn profiler_report(&mut self) -> Option<&rustynes_core::profiler::GuestProfiler> {
        let p = self.profiler.as_mut()?;
        p.absorb(&mut self.nes);
        self.profiler.as_ref()
    }

    /// The machine, mutably: for the Lua script host only (`lua`
    /// feature), which arms the event logs a script's callbacks replay. No
    /// client request reaches it.
    #[cfg(feature = "lua")]
    pub const fn nes_mut(&mut self) -> &mut Nes {
        &mut self.nes
    }

    /// The debug information, if any.
    #[must_use]
    pub const fn info(&self) -> Option<&DebugInfo> {
        self.info.as_ref()
    }

    /// A side-effect-free CPU-bus read (no register side effect: reading
    /// `$2002` here does not clear `VBlank`).
    pub fn peek(&mut self, addr: u16) -> u8 {
        self.nes.peek(addr)
    }

    /// `len` bytes from `addr` (wrapping at `$FFFF`), at most
    /// [`MAX_READ_BYTES`].
    pub fn read(&mut self, addr: u16, len: usize) -> Vec<u8> {
        (0..len.min(MAX_READ_BYTES))
            .map(|i| {
                // `i < 0x1_0000`, so the wrap is exactly the bus's.
                #[allow(clippy::cast_possible_truncation)]
                let a = addr.wrapping_add(i as u16);
                self.peek(a)
            })
            .collect()
    }

    fn peek16(&mut self, addr: u16) -> u16 {
        u16::from_le_bytes([self.peek(addr), self.peek(addr.wrapping_add(1))])
    }

    /// Place every function's entry and frame hook. A cc65 function whose
    /// first instruction is `JSR` to a runtime push routine (`pusha`,
    /// `pushax`, ...) has its frame hook moved past that `JSR`: cc65's
    /// `offs` values are relative to the soft-stack pointer after the
    /// register-passed parameter is pushed (module docs of
    /// [`crate::debuginfo`]).
    fn place_hooks(&mut self) {
        let Some(info) = self.info.as_mut() else {
            return;
        };
        for i in 0..info.functions.len() {
            let f = &info.functions[i];
            let low = f.low;
            if f.frame_base != FrameBase::None
                && f.frame_hook == low
                && !info.push_routines.is_empty()
            {
                let op = self.nes.peek(low);
                let target = u16::from_le_bytes([
                    self.nes.peek(low.wrapping_add(1)),
                    self.nes.peek(low.wrapping_add(2)),
                ]);
                if op == 0x20 && info.push_routines.contains(&target) {
                    info.functions[i].frame_hook = low.wrapping_add(3);
                }
            }
            let f = &info.functions[i];
            self.entries.entry(f.low).or_default().push(i);
            if f.frame_base != FrameBase::None {
                self.hooks.entry(f.frame_hook).or_default().push(i);
            }
        }
    }

    /// Re-arm the core's breakpoint list as the union of every reason.
    fn sync(&mut self) {
        self.user = self
            .source_bps
            .values()
            .flatten()
            .chain(&self.function_bps)
            .chain(&self.addr_bps)
            .copied()
            .collect();
        self.nes.clear_breakpoints();
        let mut all: BTreeSet<u16> = self.user.clone();
        all.extend(self.entries.keys());
        all.extend(self.hooks.keys());
        if let Some((a, _)) = self.temp {
            all.insert(a);
        }
        for a in all {
            self.nes.add_breakpoint(a);
        }
    }

    fn user_count(&self) -> usize {
        let mut set: BTreeSet<u16> = self.source_bps.values().flatten().copied().collect();
        set.extend(&self.function_bps);
        set.extend(&self.addr_bps);
        set.len()
    }

    /// Replace the breakpoints of one source file. Returns, per requested
    /// line, the line actually used and whether it was armed (`None`: the
    /// file has no code at or after that line).
    ///
    /// # Errors
    ///
    /// The request would arm more than [`MAX_BREAKPOINT_ADDRS`] addresses;
    /// nothing changes.
    pub fn set_source_breakpoints(
        &mut self,
        file: usize,
        lines: &[u32],
    ) -> Result<Vec<Option<u32>>, String> {
        let mut addrs = BTreeSet::new();
        let mut out = Vec::with_capacity(lines.len());
        for &line in lines {
            match self.info.as_ref().and_then(|i| i.resolve_line(file, line)) {
                Some((actual, a)) => {
                    addrs.extend(a);
                    out.push(Some(actual));
                }
                None => out.push(None),
            }
        }
        let mut total: BTreeSet<u16> = addrs.clone();
        for (f, a) in &self.source_bps {
            if *f != file {
                total.extend(a);
            }
        }
        total.extend(&self.function_bps);
        total.extend(&self.addr_bps);
        if total.len() > MAX_BREAKPOINT_ADDRS {
            return Err(format!(
                "at most {MAX_BREAKPOINT_ADDRS} breakpoint addresses"
            ));
        }
        self.source_bps.insert(file, addrs);
        self.sync();
        Ok(out)
    }

    /// Replace the function breakpoints. Returns each name's entry address.
    ///
    /// # Errors
    ///
    /// Too many addresses; nothing changes.
    pub fn set_function_breakpoints(&mut self, names: &[&str]) -> Result<Vec<Option<u16>>, String> {
        let found: Vec<Option<u16>> = names
            .iter()
            .map(|n| {
                self.info
                    .as_ref()
                    .and_then(|i| i.function_named(n))
                    .map(|f| f.low)
            })
            .collect();
        let set: BTreeSet<u16> = found.iter().flatten().copied().collect();
        self.replace_set(set, |e| &mut e.function_bps)?;
        Ok(found)
    }

    /// Replace the raw-address breakpoints (DAP instruction breakpoints).
    ///
    /// # Errors
    ///
    /// Too many addresses; nothing changes.
    pub fn set_address_breakpoints(&mut self, addrs: &[u16]) -> Result<(), String> {
        self.replace_set(addrs.iter().copied().collect(), |e| &mut e.addr_bps)
    }

    /// Add one raw-address breakpoint (GDB `Z0`).
    ///
    /// # Errors
    ///
    /// Too many addresses.
    pub fn add_address_breakpoint(&mut self, addr: u16) -> Result<(), String> {
        let mut set = self.addr_bps.clone();
        set.insert(addr);
        self.replace_set(set, |e| &mut e.addr_bps)
    }

    /// Remove one raw-address breakpoint (GDB `z0`).
    pub fn remove_address_breakpoint(&mut self, addr: u16) {
        self.addr_bps.remove(&addr);
        self.sync();
    }

    fn replace_set(
        &mut self,
        set: BTreeSet<u16>,
        field: fn(&mut Self) -> &mut BTreeSet<u16>,
    ) -> Result<(), String> {
        let old = std::mem::replace(field(self), set);
        if self.user_count() > MAX_BREAKPOINT_ADDRS {
            *field(self) = old;
            return Err(format!(
                "at most {MAX_BREAKPOINT_ADDRS} breakpoint addresses"
            ));
        }
        self.sync();
        Ok(())
    }

    /// The distinct addresses user breakpoints arm.
    #[must_use]
    pub const fn user_breakpoints(&self) -> &BTreeSet<u16> {
        &self.user
    }

    /// Whether a user breakpoint is armed at the current PC.
    #[cfg(feature = "lua")]
    pub(crate) fn on_breakpoint(&self) -> bool {
        self.user.contains(&self.pc())
    }

    const fn pc(&self) -> u16 {
        self.nes.cpu().pc
    }

    const fn s(&self) -> u8 {
        self.nes.cpu().s
    }

    /// Record the frame hooks at the current PC, once per arrival (the
    /// same PC at the same CPU cycle count is the same arrival).
    fn arrive(&mut self) {
        let pc = self.pc();
        let key = (pc, self.nes.cpu().cycles);
        if self.seen == Some(key) {
            return;
        }
        self.seen = Some(key);
        if let Some(funcs) = self.entries.get(&pc).cloned() {
            let s = self.s();
            let depth = self.depth.sp();
            self.prune();
            // A frame entered at this same depth or deeper has returned: a
            // caller still running sits HIGHER on the 6502's descending
            // stack than any callee's entry. `prune` alone keeps a frame
            // whose entry `S` equals the current one, so continuing through
            // repeated calls at one depth stacked up old frames as fictitious
            // callers (Codex on #631). Returns are not hooked, so this is
            // where they are noticed.
            while self.frames.last().is_some_and(|f| depth >= f.depth) {
                self.frames.pop();
            }
            for func in funcs {
                if self.frames.len() >= MAX_FRAMES {
                    self.frames.remove(0);
                }
                self.frames.push(Shadow {
                    func,
                    entry_s: s,
                    depth,
                    base: None,
                });
            }
        }
        if let Some(funcs) = self.hooks.get(&pc).cloned() {
            for func in funcs {
                let base = self.frame_base_now(func);
                if let Some(top) = self.frames.last_mut()
                    && top.func == func
                    && top.base.is_none()
                {
                    top.base = base;
                }
            }
        }
    }

    fn frame_base_now(&mut self, func: usize) -> Option<u16> {
        let fb = self.info.as_ref()?.functions.get(func)?.frame_base;
        match fb {
            FrameBase::None => None,
            FrameBase::ZpPointer(zp) => {
                let zp = u16::from(zp);
                Some(u16::from_le_bytes([
                    self.peek(zp),
                    self.peek((zp + 1) & 0xFF),
                ]))
            }
        }
    }

    /// Drop frames that have returned: the stack has climbed past their entry
    /// `S`.
    fn prune(&mut self) {
        let depth = self.depth.sp();
        while self.frames.last().is_some_and(|f| depth > f.depth) {
            self.frames.pop();
        }
    }

    /// Bring [`Self::depth`] up to the machine, from what the trace ring recorded
    /// of the run that has just ended. Before anything else may move the machine or
    /// empty the ring, which the caller does next.
    ///
    /// The ring does not keep opcodes, so they are read from the bus now. Where the
    /// run changed the bank after executing one, that can be another byte: a `TXS`
    /// may then be missed, or seen where there was none, and only one that crosses
    /// the wrap makes a difference.
    fn follow(&mut self) {
        let records = self.nes.trace_records();
        for (i, r) in records.iter().enumerate() {
            let next = records.get(i + 1).map_or_else(
                || {
                    let c = self.nes.cpu();
                    (c.pc, c.s, c.a)
                },
                |n| (n.pc, n.s, n.a),
            );
            let opcode = self.peek(r.pc);
            self.follow_step(opcode, (r.s, r.a, r.x), next);
        }
        self.depth.resync(self.s());
    }

    /// Follow one step of the CPU: `S`, A and X before it, and the program counter,
    /// `S` and A after.
    fn follow_step(&mut self, opcode: u8, before: (u8, u8, u8), after: (u16, u8, u8)) {
        let (s, a, x) = before;
        let (pc, s_after, a_after) = after;
        self.depth.resync(s);
        // Servicing an interrupt is a step of its own: three bytes pushed, and on to
        // a vector's target (`nsf_rip`'s tracer tells it the same way).
        let interrupt = s.wrapping_sub(s_after) == 3
            && (pc == self.peek16(0xFFFA) || pc == self.peek16(0xFFFE));
        self.depth.step(
            StackStep {
                opcode,
                interrupt,
                s: (s, s_after),
                a: (a, a_after),
                x,
            },
            self.frames.last().map(|f| f.depth),
        );
        // A call that returned within a run is over before the next instruction: the
        // stack may be deeper again by the time the run stops.
        self.prune();
    }

    fn exec_one(&mut self) {
        self.arrive();
        #[cfg(feature = "guest-profiler")]
        let frame = self.nes.frame();
        let opcode = self.peek(self.pc());
        let c = self.nes.cpu();
        let before = (c.s, c.a, c.x);
        self.nes.step_instruction();
        let c = self.nes.cpu();
        self.follow_step(opcode, before, (c.pc, c.s, c.a));
        // v3.7.4 DB-3: close the profiler's frame at the instruction that
        // completes it, so its totals never include part of the next one.
        #[cfg(feature = "guest-profiler")]
        if self.nes.frame() != frame
            && let Some(p) = self.profiler.as_mut()
        {
            p.absorb(&mut self.nes);
        }
        self.after_run();
        self.arrive();
    }

    /// Execute exactly one instruction.
    pub fn step_instruction(&mut self) -> Stop {
        if self.nes.cpu().is_jammed() {
            return Stop::Jam;
        }
        self.exec_one();
        if self.nes.cpu().is_jammed() {
            Stop::Jam
        } else {
            Stop::Step
        }
    }

    /// Run until a user breakpoint, the temporary breakpoint, a JAM, or
    /// `poll` returns `true` (it is called whenever the core returns from a
    /// frame or a hook, which is at least once per emulated frame). The
    /// instruction at the current PC is executed first, so continuing from
    /// a breakpoint does not stop on it again: this is the call for leaving
    /// a STOP. To keep running from a point that was not a stop (the start
    /// of a session, or after a request handled while running), use
    /// [`Self::proceed`].
    pub fn resume(&mut self, poll: &mut dyn FnMut() -> bool) -> Stop {
        if self.nes.cpu().is_jammed() {
            return Stop::Jam;
        }
        self.exec_one();
        self.proceed(poll)
    }

    /// [`Self::resume`] without stepping off the current instruction first:
    /// a breakpoint at the current PC stops at once.
    ///
    /// The server used to call `resume` for every run, so a breakpoint on the
    /// reset vector was stepped past when a session started without
    /// `stopOnEntry`, and one set at the current PC by a `setBreakpoints`
    /// handled mid-run was stepped past when the run continued (Antigravity
    /// on #631).
    pub fn proceed(&mut self, poll: &mut dyn FnMut() -> bool) -> Stop {
        if self.nes.cpu().is_jammed() {
            return Stop::Jam;
        }
        loop {
            self.arrive();
            if self.nes.cpu().is_jammed() {
                return Stop::Jam;
            }
            let pc = self.pc();
            if self.temp.is_some()
                && let Some(stop) = self.ended_stop()
            {
                return stop;
            }
            if let Some((t, least)) = self.temp
                && t == pc
                && least.is_none_or(|m| self.depth.sp() >= m)
            {
                return Stop::Step;
            }
            if self.user.contains(&pc) {
                return Stop::Breakpoint;
            }
            self.nes.run_frame();
            // Both read the ring, and it is emptied once both have: the profiler may
            // empty it itself, when it finds that the timeline has changed.
            self.follow();
            #[cfg(feature = "guest-profiler")]
            if let Some(p) = self.profiler.as_mut() {
                p.absorb(&mut self.nes);
            }
            self.nes.clear_trace();
            let hit = self.nes.take_break_hit().is_some();
            self.after_run();
            if !hit && poll() {
                return Stop::Pause;
            }
            if hit && poll() {
                // A pause request arriving while hooks keep firing is still
                // honoured promptly.
                self.arrive();
                if !self.user.contains(&self.pc()) {
                    return Stop::Pause;
                }
            }
        }
    }

    fn run_to(&mut self, addr: u16, least: Option<i32>, poll: &mut dyn FnMut() -> bool) -> Stop {
        self.moved = false;
        self.temp = Some((addr, least));
        self.sync();
        let stop = self.resume(poll);
        self.temp = None;
        self.sync();
        stop
    }

    fn has_source(&self, addr: u16) -> bool {
        self.info
            .as_ref()
            .is_some_and(|i| i.stmt_at(addr).is_some() || i.line_at(addr).is_some())
    }

    /// Step by source line.
    pub fn step_line(&mut self, kind: StepKind, poll: &mut dyn FnMut() -> bool) -> Stop {
        if kind == StepKind::Out {
            return self.step_out(poll);
        }
        let Some(info) = self.info.as_ref() else {
            return self.step_instruction();
        };
        let start_pc = self.pc();
        let start = info.line_at(start_pc);
        let start_depth = self.depth.sp();
        self.moved = false;
        let mut executed: u64 = 0;
        loop {
            if self.nes.cpu().is_jammed() {
                return Stop::Jam;
            }
            let pc = self.pc();
            let depth_before = self.depth.sp();
            if self.peek(pc) == 0x20 {
                let target = self.peek16(pc.wrapping_add(1));
                if kind == StepKind::Over || !self.has_source(target) {
                    match self.run_to(pc.wrapping_add(3), Some(depth_before), poll) {
                        Stop::Step => {}
                        other => return other,
                    }
                } else {
                    self.exec_one();
                    if let Some(stop) = self.ended_stop() {
                        return stop;
                    }
                    // Into a function with source: finish its prologue, so
                    // the stop is on its first body line with the frame base
                    // sampled (what a C programmer means by "step into").
                    // Only if the JSR actually arrived there: an interrupt
                    // taken on this step vectors elsewhere, and running on to
                    // the callee's hook would skip the handler's lines
                    // (Antigravity on #631). Otherwise the ordinary line rule
                    // below applies where the CPU is.
                    let hook = self
                        .function_at(target)
                        .filter(|f| f.low == target && f.frame_hook != target)
                        .map(|f| f.frame_hook);
                    if self.pc() == target
                        && let Some(hook) = hook
                        && self
                            .info
                            .as_ref()
                            .is_some_and(|i| i.stmt_at(hook).is_some())
                    {
                        return self.run_to(hook, None, poll);
                    }
                }
            } else {
                self.exec_one();
            }
            executed += 1;
            if self.nes.cpu().is_jammed() {
                return Stop::Jam;
            }
            let pc = self.pc();
            if self.user.contains(&pc) {
                return Stop::Breakpoint;
            }
            if let Some(stop) = self.ended_stop() {
                return stop;
            }
            let info = self.info.as_ref().unwrap_or_else(|| unreachable!());
            if let Some(loc) = info.stmt_at(pc)
                && (Some(loc) != start || pc == start_pc || self.depth.sp() > start_depth)
            {
                return Stop::Step;
            }
            if executed >= MAX_STEP_INSTRUCTIONS {
                return Stop::StepLimit;
            }
            if executed.is_multiple_of(30_000) && poll() {
                return Stop::Pause;
            }
        }
    }

    fn step_out(&mut self, poll: &mut dyn FnMut() -> bool) -> Stop {
        self.prune();
        let pc = self.pc();
        let inner = self
            .info
            .as_ref()
            .and_then(|i| i.function_at(pc))
            .map(|(i, _)| i);
        let Some(top) = self
            .frames
            .last()
            .copied()
            .filter(|t| Some(t.func) == inner)
        else {
            // No recorded frame for this code: fall back to one instruction,
            // which is honest about what is known.
            return self.step_instruction();
        };
        let ret = self.pushed_return(top.entry_s).wrapping_add(1);
        self.run_to(ret, Some(top.depth + 1), poll)
    }

    /// The word a `JSR` pushed for a frame whose entry stack pointer is
    /// `entry_s`: the `JSR`'s address plus 2, low byte at `$0100 + S + 1`
    /// (the page wraps, as the 6502's does).
    fn pushed_return(&mut self, entry_s: u8) -> u16 {
        let lo = self.peek(0x0100 | u16::from(entry_s.wrapping_add(1)));
        let hi = self.peek(0x0100 | u16::from(entry_s.wrapping_add(2)));
        u16::from_le_bytes([lo, hi])
    }

    /// The call stack, innermost first.
    pub fn stack(&mut self) -> Vec<FrameView> {
        self.prune();
        let pc = self.pc();
        let inner = self
            .info
            .as_ref()
            .and_then(|i| i.function_at(pc))
            .map(|(i, _)| i);
        let frames = self.frames.clone();
        let mut out = Vec::new();
        let mut rest = frames.len();
        let mut callee: Option<Shadow> = None;
        if let Some(top) = frames.last()
            && Some(top.func) == inner
        {
            out.push(self.view(pc, Some(top.func), top.base));
            callee = Some(*top);
            rest -= 1;
        } else {
            out.push(self.view(pc, inner, None));
        }
        for sh in frames[..rest].iter().rev() {
            let call_pc = match callee {
                Some(c) => self.pushed_return(c.entry_s).wrapping_sub(2),
                None => self.info.as_ref().map_or(0, |i| i.functions[sh.func].low),
            };
            out.push(self.view(call_pc, Some(sh.func), sh.base));
            callee = Some(*sh);
        }
        out
    }

    fn view(&self, pc: u16, func: Option<usize>, base: Option<u16>) -> FrameView {
        let info = self.info.as_ref();
        let name = func
            .and_then(|f| info.map(|i| i.functions[f].name.clone()))
            .unwrap_or_else(|| format!("${pc:04X}"));
        FrameView {
            pc,
            func,
            base,
            loc: info.and_then(|i| i.line_at(pc)),
            name,
        }
    }

    /// The variables of a frame.
    #[must_use]
    pub fn frame_vars(&self, frame: &FrameView) -> Vec<Variable> {
        frame
            .func
            .and_then(|f| self.info.as_ref().map(|i| i.functions[f].vars.clone()))
            .unwrap_or_default()
    }

    /// Render a variable's value in a frame (frame base `base`).
    pub fn value(&mut self, var: &Variable, base: Option<u16>) -> Value {
        let addr = match &var.loc {
            VarLoc::Absolute(a) => *a,
            VarLoc::Frame(off) => match base {
                // Two's-complement add, wrapping like the 16-bit pointer.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                Some(b) => b.wrapping_add(*off as u16),
                None => {
                    return Value {
                        text: "<frame base not yet set: stop after the prologue>".into(),
                        addr: None,
                    };
                }
            },
            VarLoc::Unavailable(why) => {
                return Value {
                    text: format!("<{why}>"),
                    addr: None,
                };
            }
        };
        let bytes = self.read(addr, usize::from(var.ty.size.min(64)));
        Value {
            text: render(&bytes, var.ty.encoding),
            addr: Some(addr),
        }
    }

    /// The function at `pc`, if any.
    #[must_use]
    pub fn function_at(&self, pc: u16) -> Option<&Function> {
        self.info.as_ref()?.function_at(pc).map(|(_, f)| f)
    }
}

/// Render little-endian bytes per their encoding.
fn render(bytes: &[u8], enc: Encoding) -> String {
    let unsigned = || {
        bytes
            .iter()
            .rev()
            .fold(0u64, |acc, &b| (acc << 8) | u64::from(b))
    };
    match enc {
        _ if bytes.is_empty() => "<empty>".into(),
        Encoding::Unsigned | Encoding::Unknown if bytes.len() <= 8 => {
            let v = unsigned();
            format!("{v} (0x{v:0w$X})", w = bytes.len() * 2)
        }
        Encoding::Signed if bytes.len() <= 8 => {
            let bits = bytes.len() * 8;
            let v = unsigned();
            // Sign-extend from `bits`.
            #[allow(clippy::cast_possible_wrap)]
            let s = if bits < 64 {
                ((v << (64 - bits)) as i64) >> (64 - bits)
            } else {
                v as i64
            };
            format!("{s}")
        }
        Encoding::Bool => (if bytes.iter().any(|&b| b != 0) {
            "true"
        } else {
            "false"
        })
        .into(),
        Encoding::Pointer if bytes.len() == 2 => format!("${:04X}", unsigned()),
        _ => bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::{Engine, Shadow, Stop, render};
    use crate::debuginfo::Encoding;
    use rustynes_core::Nes;
    #[cfg(feature = "guest-profiler")]
    use std::sync::atomic::AtomicBool;
    use std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    };

    /// An NROM image that loops on `JMP $C000`.
    fn rom() -> Vec<u8> {
        let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
        bytes.resize(16, 0);
        let mut prg = vec![0xEAu8; 16 * 1024];
        prg[..3].copy_from_slice(&[0x4C, 0x00, 0xC0]);
        let len = prg.len();
        prg[len - 4] = 0x00;
        prg[len - 3] = 0xC0;
        bytes.extend_from_slice(&prg);
        bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
        bytes
    }

    /// An engine stopped at `$C003` with its stack pointer at `s`. The `JSR`
    /// there calls a routine that first calls itself again through the same
    /// `JSR`, so `$C006`, its return address, is reached twice: once inside the
    /// inner call's caller, two bytes deeper, and once for good.
    fn recursing(s: u8) -> Engine {
        let mut bytes = rom();
        #[rustfmt::skip]
        let code = [
            0xEA, 0xEA, 0xEA,
            0x20, 0x10, 0xC0,       // C003 JSR $C010
            0xA5, 0x10,             // C006 LDA $10
            0xF0, 0x03,             //      BEQ $C00D
            0xC6, 0x10,             //      DEC $10
            0x60,                   //      RTS
            0x4C, 0x0D, 0xC0,       // C00D JMP $C00D
            0xA5, 0x10,             // C010 LDA $10
            0xD0, 0x05,             //      BNE $C019
            0xE6, 0x10,             //      INC $10
            0x4C, 0x03, 0xC0,       //      JMP $C003
            0x60,                   // C019 RTS
            0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA,
            0xA9, 0x00,             // C020 LDA #0
            0x85, 0x10,             //      STA $10
            0xA2, s,                //      LDX #s
            0x9A,                   //      TXS
            0x4C, 0x03, 0xC0,       //      JMP $C003
        ];
        bytes[16..16 + code.len()].copy_from_slice(&code);
        bytes[16 + 0x3FFC] = 0x20;
        let mut e = Engine::new(Nes::from_rom(&bytes).expect("rom"), None);
        while e.pc() != 0xC003 {
            e.step_instruction();
        }
        assert_eq!(e.s(), s);
        e
    }

    /// A poll that gives up after ten frames, so that a temporary breakpoint
    /// that never counts fails the test instead of running for ever.
    fn ten_frames() -> impl FnMut() -> bool {
        let mut n = 0;
        move || {
            n += 1;
            n > 10
        }
    }

    /// An engine about to run `LDX #s` / `TXS` / `JSR $C010`, where `$C010` pushes `n`
    /// bytes, stops at `$C016`, pulls them again and returns to a loop at `$C006`.
    fn pushing(s: u8, n: u8) -> Engine {
        let mut bytes = rom();
        #[rustfmt::skip]
        let code = [
            0xA2, s, 0x9A,          // C000 LDX #s / TXS
            0x20, 0x10, 0xC0,       // C003 JSR $C010
            0x4C, 0x06, 0xC0,       // C006 JMP $C006
            0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA,
            0xA0, n,                // C010 LDY #n
            0x48, 0x88, 0xD0, 0xFC, // C012 PHA / DEY / BNE $C012
            0xA0, n,                // C016 LDY #n
            0x68, 0x88, 0xD0, 0xFC, // C018 PLA / DEY / BNE $C018
            0x60,                   // C01C RTS
        ];
        bytes[16..16 + code.len()].copy_from_slice(&code);
        let mut e = Engine::new(Nes::from_rom(&bytes).expect("rom"), None);
        e.entries.insert(0xC010, vec![0]);
        e.set_address_breakpoints(&[0xC016]).expect("armed");
        e
    }

    /// `T-DAP-STACK-DEPTH`: a function that pushes `n` bytes and pulls them again
    /// keeps its caller's frame while it is that deep, and returns to it. 250 bytes
    /// from `$FD` do not wrap, and used to be taken for a wrap; 100 bytes from `$20`
    /// wrap, and used to be taken for a return.
    #[test]
    fn a_deep_function_keeps_its_caller() {
        for (s, n) in [(0xFDu8, 250u8), (0x20, 100), (0x20, 5), (0xFD, 5)] {
            let mut e = pushing(s, n);
            let what = format!("{n} bytes from {s:02X}");
            assert_eq!(e.proceed(&mut ten_frames()), Stop::Breakpoint, "{what}");
            e.prune();
            assert_eq!(e.frames.len(), 1, "{what}: the function is still running");
            let entry = e.frames[0];
            assert_eq!(entry.entry_s, s.wrapping_sub(2), "{what}");
            // The bottom of it is no return to the caller.
            e.set_address_breakpoints(&[]).expect("none");
            let stop = e.run_to(0xC006, Some(entry.depth + 1), &mut ten_frames());
            assert_eq!((stop, e.s()), (Stop::Step, s), "{what}");
            e.prune();
            assert!(e.frames.is_empty(), "{what}: returned");
        }
    }

    /// The profiler and the stack follower read the same trace ring, which is emptied
    /// after both. Neither takes records from the other. 100 bytes pushed across the wrap in a
    /// whole-frame run need every one of them.
    #[cfg(feature = "guest-profiler")]
    #[test]
    fn the_profiler_and_the_follower_share_the_ring() {
        let run = |profile: bool| {
            let mut e = pushing(0x20, 100);
            if profile {
                e.profiler_start();
            }
            assert_eq!(e.proceed(&mut ten_frames()), Stop::Breakpoint);
            let totals = e
                .profiler_report()
                .map(rustynes_core::profiler::GuestProfiler::totals);
            (e.depth.sp(), e.frames.len(), totals)
        };
        let (depth, frames, none) = run(false);
        assert_eq!((depth, frames), (0x20 - 2 - 100, 1));
        assert!(none.is_none());
        let (with, frames, totals) = run(true);
        assert_eq!((with, frames), (depth, 1));
        let totals = totals.expect("profiled");
        assert!(totals.attributed > 0, "fixture: something ran");
        assert_eq!(totals.untraced, 0, "the profiler saw every instruction");
    }

    /// The same over whole frames, each absorbed and cleared: nothing is lost between
    /// one and the next, and nothing is counted twice.
    #[cfg(feature = "guest-profiler")]
    #[test]
    fn the_profiler_and_the_follower_share_many_frames() {
        let mut e = pushing(0x20, 100);
        e.set_address_breakpoints(&[]).expect("none");
        e.profiler_start();
        let start = e.nes.cpu().cycles;
        assert_eq!(e.proceed(&mut ten_frames()), Stop::Pause);
        assert!(e.nes.frame() > 8, "fixture: several frames");
        let ran = e.nes.cpu().cycles - start;
        let totals = e.profiler_report().expect("profiled").totals();
        assert_eq!((totals.attributed, totals.untraced), (ran, 0));
        assert_eq!((e.depth.sp(), e.frames.len()), (0x20, 0));
    }

    /// A frame hook that loads a state puts the profiler back to nothing at its next
    /// look at the ring, which it clears. The follower has read the run by then: 150
    /// bytes pushed in it are still 150.
    #[cfg(feature = "guest-profiler")]
    #[test]
    fn the_follower_reads_a_run_the_profiler_gives_up() {
        for profile in [false, true] {
            let mut e = pushing(0xFD, 150);
            e.entries.clear();
            // Not the power-on state: the first run from that returns at once.
            e.set_address_breakpoints(&[0xC010]).expect("armed");
            assert_eq!(e.proceed(&mut ten_frames()), Stop::Breakpoint);
            let mut start = Some(e.nes.snapshot());
            e.set_address_breakpoints(&[]).expect("none");
            let loaded = Arc::new(AtomicBool::new(false));
            let seen = loaded.clone();
            e.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
                if nes.cpu().pc == 0xC006
                    && let Some(s) = start.take()
                {
                    nes.restore(&s).expect("restore");
                    seen.store(true, Ordering::Relaxed);
                }
            })));
            if profile {
                e.profiler_start();
            }
            // Up to the state, then the one run from there to the bottom.
            while !loaded.load(Ordering::Relaxed) {
                e.proceed(&mut || true);
            }
            e.set_address_breakpoints(&[0xC016]).expect("armed");
            assert_eq!(e.proceed(&mut ten_frames()), Stop::Breakpoint);
            assert_eq!(e.depth.sp(), 0xFD - 2 - 150, "profiler: {profile}");
        }
    }

    /// Single steps are followed once. `Nes::step_instruction` records nothing in the
    /// ring, so the run after them has nothing old to replay: 150 bytes pushed step by
    /// step from `$FD` stay 150 bytes.
    #[test]
    fn a_run_after_single_steps_follows_only_itself() {
        let mut e = pushing(0xFD, 150);
        while e.pc() != 0xC016 {
            e.step_instruction();
        }
        let depth = 0xFD - 2 - 150;
        assert_eq!((e.depth.sp(), e.nes.trace_len()), (depth, 0));
        e.set_address_breakpoints(&[0xC01C]).expect("armed");
        assert_eq!(e.resume(&mut ten_frames()), Stop::Breakpoint);
        assert_eq!(e.depth.sp(), 0xFD - 2, "150 bytes pulled again");
        e.prune();
        assert_eq!(e.frames.len(), 1);
    }

    /// A function that returned within a run is off the call stack before the next
    /// one is deeper than it was.
    #[test]
    fn a_return_inside_a_run_is_seen() {
        let mut e = pushing(0x80, 5);
        e.set_address_breakpoints(&[]).expect("none");
        // Past the call's return, then on to the loop after it, in one run.
        assert_eq!(e.run_to(0xC01C, None, &mut ten_frames()), Stop::Step);
        assert_eq!(e.frames.len(), 1);
        e.run_to(0xC006, None, &mut ten_frames());
        assert_eq!(e.frames.len(), 0, "without a prune");
    }

    /// A frame is never longer than the ring: the follower may rely on having all of
    /// it. The shortest instruction takes two cycles.
    #[test]
    fn the_ring_holds_a_whole_frame() {
        let mut bytes = rom();
        bytes[16 + 3..16 + 0x3FF0].fill(0xEA);
        bytes[16..16 + 3].fill(0xEA);
        bytes[16 + 0x3FF0..16 + 0x3FF3].copy_from_slice(&[0x4C, 0x00, 0xC0]);
        let mut nes = Nes::from_rom(&bytes).expect("rom");
        nes.set_trace_enabled(true);
        for _ in 0..3 {
            nes.clear_trace();
            nes.run_frame();
            assert!(nes.trace_len() * 3 < Nes::TRACE_CAP, "{}", nes.trace_len());
        }
        assert!(nes.trace_len() > 14_000, "fixture: a full frame");
    }

    /// Stepping over a call compares `S` with the caller's. With the stack at
    /// `$01` the callee's is `$FF`, which is deeper and not a return.
    #[test]
    fn step_over_waits_for_the_outer_return_across_the_wrap() {
        for s in [0x80, 0x03, 0x01, 0x00] {
            let mut e = recursing(s);
            let depth = e.depth.sp();
            let stop = e.run_to(0xC006, Some(depth), &mut ten_frames());
            assert_eq!(stop, Stop::Step, "S = {s:02X}");
            assert_eq!((e.pc(), e.s()), (0xC006, s));
        }
    }

    /// Stepping out waits for `S` to pass the frame's entry value. Entered at
    /// `$FE` from `$00`, the return lands on `$00`, which is past it.
    #[test]
    fn step_out_stops_across_the_wrap() {
        for s in [0x80, 0x01, 0x00] {
            let mut e = recursing(s);
            e.step_instruction();
            let entry = e.s();
            assert_eq!((e.pc(), entry), (0xC010, s.wrapping_sub(2)));
            // The address the `JSR` pushed, read back across the wrap too.
            let ret = e.pushed_return(entry).wrapping_add(1);
            assert_eq!(ret, 0xC006, "S = {s:02X}");
            let depth = e.depth.sp() + 1;
            let stop = e.run_to(ret, Some(depth), &mut ten_frames());
            assert_eq!(stop, Stop::Step, "S = {s:02X}");
            assert_eq!((e.pc(), e.s()), (0xC006, s));
        }
    }

    /// The recorded frames across the wrap: the outer call stays while the
    /// inner one runs, and both go once they have returned.
    #[test]
    fn recorded_frames_survive_the_wrap() {
        for s in [0x80u8, 0x03, 0x01] {
            let mut e = recursing(s);
            e.entries.insert(0xC010, vec![0]);
            let mut calls = 0;
            while calls < 2 {
                e.step_instruction();
                calls += usize::from(e.pc() == 0xC010);
            }
            let entered: Vec<u8> = e.frames.iter().map(|f| f.entry_s).collect();
            assert_eq!(
                entered,
                [s.wrapping_sub(2), s.wrapping_sub(4)],
                "S = {s:02X}"
            );
            while e.pc() != 0xC00D {
                e.step_instruction();
            }
            e.prune();
            assert!(e.frames.is_empty(), "S = {s:02X}: {:?}", e.frames);
        }
    }

    /// An engine one frame in, holding a shadow frame (entered at `S = $FF`,
    /// so `prune` never drops it) and an arrival, with a frame hook that
    /// loads a save state when `load` is set.
    fn engine_with_history(load: bool) -> Engine {
        let mut e = Engine::new(Nes::from_rom(&rom()).expect("rom"), None);
        e.nes.run_frame();
        let snap = e.nes.snapshot();
        e.frames.push(Shadow {
            func: 0,
            entry_s: 0xFF,
            depth: 0xFF,
            base: None,
        });
        e.seen = Some((0xC000, 1));
        let mut snap = Some(snap);
        e.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
            if load && let Some(s) = snap.take() {
                nes.restore(&s).expect("restore");
            }
        })));
        e.nes.run_frame();
        e.after_run();
        e
    }

    #[test]
    fn a_save_state_loaded_by_the_frame_hook_drops_the_shadow_stack() {
        let e = engine_with_history(true);
        assert!(e.frames.is_empty(), "no frame from the abandoned timeline");
        assert_eq!(e.seen, None, "no arrival from the abandoned timeline");
    }

    #[test]
    fn a_frame_hook_that_loads_nothing_keeps_the_shadow_stack() {
        let e = engine_with_history(false);
        assert_eq!(e.frames.len(), 1);
        assert_eq!(e.seen, Some((0xC000, 1)));
    }

    /// A frame hook that moves PC or S (`emu:setState`) leaves the recorded
    /// calls behind, like a loaded state; one that sets other registers does
    /// not.
    #[test]
    fn a_frame_hook_that_moves_the_machine_drops_the_shadow_stack() {
        for (pc_by, s_by, kept) in [(0u16, 0u8, 1), (1, 0, 0), (0, 2, 0)] {
            let mut e = engine_with_history(false);
            e.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
                let c = nes.cpu();
                let (pc, s, p) = (c.pc, c.s, c.p.bits());
                nes.debug_set_cpu_state(7, 8, 9, s.wrapping_add(s_by), p, pc + pc_by);
            })));
            e.nes.run_frame();
            e.after_run();
            assert_eq!(e.frames.len(), kept, "PC + {pc_by}, S + {s_by}");
            assert_eq!(e.seen.is_some(), kept == 1);
        }
    }

    /// A machine in the idle loop at `$C006`, and a state of the same one inside the
    /// function that called: `$C01C`, its `RTS`, is ahead of that state only.
    fn idle_with_a_state_of_a_call() -> (Engine, Vec<u8>) {
        let mut e = pushing(0x80, 5);
        e.set_address_breakpoints(&[]).expect("none");
        while e.pc() != 0xC012 {
            e.step_instruction();
        }
        let state = e.nes.snapshot();
        while e.pc() != 0xC006 {
            e.step_instruction();
        }
        (e, state)
    }

    /// Load `state` from the frame hook once two frames have run, and count the
    /// frames.
    fn load_from_the_hook(e: &mut Engine, state: Vec<u8>) -> Arc<AtomicU32> {
        let frames = Arc::new(AtomicU32::new(0));
        let counted = frames.clone();
        e.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
            if counted.fetch_add(1, Ordering::Relaxed) == 1 {
                nes.restore(&state).expect("restore");
            }
        })));
        frames
    }

    /// The depth a step waits for was measured on the timeline it began on. When the
    /// frame hook loads a state, the step ends there and does not go on to its
    /// target, whatever depth that is reached at.
    #[test]
    fn a_state_loaded_by_the_frame_hook_ends_a_run_to_a_target() {
        for least in [None, Some(-0x100)] {
            for (stop_here, expect) in [(None, Stop::Pause), (Some(0xC012), Stop::Breakpoint)] {
                let (mut e, state) = idle_with_a_state_of_a_call();
                e.set_address_breakpoints(stop_here.as_slice()).expect("ok");
                let frames = load_from_the_hook(&mut e, state);
                let stop = e.run_to(0xC01C, least, &mut ten_frames());
                assert_eq!((stop, e.pc()), (expect, 0xC012), "{least:?}");
                assert_eq!(frames.load(Ordering::Relaxed), 2);
                // The flag belongs to the owner of the hook, who lowers it.
                assert!(!e.superseded.load(Ordering::Relaxed));
            }
        }
    }

    /// A run that is no step goes on in the loaded state, and leaves nothing behind
    /// that would end a later step.
    #[test]
    fn a_state_loaded_by_the_frame_hook_ends_no_plain_run_and_no_later_step() {
        let (mut e, state) = idle_with_a_state_of_a_call();
        let frames = load_from_the_hook(&mut e, state);
        assert_eq!(e.resume(&mut ten_frames()), Stop::Pause);
        assert!(frames.load(Ordering::Relaxed) > 8, "the poll ended it");
        assert_eq!(e.run_to(0xC006, None, &mut ten_frames()), Stop::Step);
        assert_eq!(e.pc(), 0xC006);
    }

    #[test]
    fn renders_each_encoding() {
        assert_eq!(render(&[5], Encoding::Unknown), "5 (0x05)");
        assert_eq!(render(&[0x34, 0x12], Encoding::Unsigned), "4660 (0x1234)");
        assert_eq!(render(&[0xFF], Encoding::Signed), "-1");
        assert_eq!(render(&[0xFE, 0xFF], Encoding::Signed), "-2");
        assert_eq!(render(&[0x7F], Encoding::Signed), "127");
        assert_eq!(render(&[0], Encoding::Bool), "false");
        assert_eq!(render(&[2], Encoding::Bool), "true");
        assert_eq!(render(&[0x00, 0x60], Encoding::Pointer), "$6000");
        assert_eq!(render(&[1, 2, 3], Encoding::Bytes), "01 02 03");
        assert_eq!(render(&[], Encoding::Unsigned), "<empty>");
    }
}
