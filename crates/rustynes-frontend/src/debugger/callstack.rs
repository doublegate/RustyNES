// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to Mesen2 (GPL-3.0-or-later): the call-stack tracker, "a Mesen2-`CallstackManager`-class" one (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! v1.7.0 "Forge" Workstream C (C1) — call-stack tracking + stepping verbs.
//!
//! A Mesen2-`CallstackManager`-class live 6502 call stack plus the execution-
//! control "step" verbs (step-over / step-out / run-to-NMI / run-to-IRQ /
//! step-scanline / step-frame), all built on the **current** PPU-dot scheduler
//! (NOT the future v2.0 timebase rewrite).
//!
//! ## How it works (output-only telemetry)
//!
//! Everything here rides the existing `debug-hooks` per-frame log-replay model
//! (the same machinery the Lua `onExec` / `onNmi` callbacks and the Watch panel
//! use):
//!
//! - The frame's executed program counters arrive as
//!   [`rustynes_core::Nes::exec_log`] (a `&[u16]`, in execution order).
//! - The frame's committed interrupt-service entries arrive as
//!   [`rustynes_core::Nes::interrupt_log`] (NMI vs IRQ/BRK + the vector).
//!
//! [`CallstackTracker::replay_frame`] walks the exec log once, peeking each
//! instruction's opcode through the read-only [`rustynes_core::Nes::cpu_bus_peek`]
//! bus peek, and maintains a deque of [`StackFrame`]s:
//!
//! - `JSR` (`$20`) pushes a frame (return address = `pc + 3`, target = the next
//!   executed PC).
//! - `RTS` (`$60`) / `RTI` (`$40`) pops the innermost matching frame.
//! - A *non-sequential* PC transition that the previous opcode does **not**
//!   explain (i.e. not a branch / jump / `JSR` / `RTS` / `RTI`) is treated as a
//!   hardware-interrupt entry; it is correlated against the per-frame
//!   interrupt-service log to label it NMI vs IRQ/BRK and pushes an interrupt
//!   frame (popped by the matching `RTI`).
//!
//! The tracker only ever *reads* the core (peeks + the per-frame logs), so it is
//! purely observational: the determinism contract and `AccuracyCoin` are
//! unaffected, and with the core's `debug-hooks` feature OFF (the headless
//! test/bench builds) the hot path is byte-identical.

use std::collections::VecDeque;

use rustynes_core::Nes;
// v3.7.4 DB-3: the opcode table and control-flow facts moved to the core so
// the guest profiler shares them; this tracker's behaviour is unchanged.
use rustynes_core::callflow::{OP_JSR, OP_RTI, OP_RTS, fallthrough, is_control_flow};

use crate::symbols::SymbolMap;

/// The maximum call-stack depth the tracker retains (matches Mesen2's bound).
/// The 6502 stack is one page, so a sane program never nests this deep; the cap
/// just guards against a runaway recursion / corrupt stack from growing the
/// deque without bound.
const MAX_DEPTH: usize = 511;

/// Why a [`StackFrame`] was pushed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameKind {
    /// A `JSR` subroutine call.
    Subroutine,
    /// An NMI service entry (`$FFFA`).
    Nmi,
    /// An IRQ / `BRK` service entry (`$FFFE`).
    Irq,
}

impl FrameKind {
    /// A short tag for the call-stack list.
    const fn tag(self) -> &'static str {
        match self {
            Self::Subroutine => "JSR",
            Self::Nmi => "NMI",
            Self::Irq => "IRQ",
        }
    }
}

/// One entry in the live call stack.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StackFrame {
    /// Why this frame was entered.
    pub kind: FrameKind,
    /// The address the call jumped *to* (the subroutine / handler entry point).
    pub target: u16,
    /// The address control returns to when this frame pops (the instruction
    /// after the `JSR`, or the interrupted instruction for an interrupt frame).
    pub return_addr: u16,
}

/// The execution-control "step" verbs. A request rides the per-frame exec-log
/// replay: the frontend arms it, runs frames until the tracker reports the
/// target reached, then pauses. None of these alter emulation — they only
/// observe the exec log to decide *when* to stop.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepRequest {
    /// Step over a `JSR` (run until control returns to the same stack depth or
    /// shallower — i.e. the call returns), otherwise a single instruction.
    Over,
    /// Step out of the current subroutine (run until the stack pops below the
    /// depth captured when the request was made).
    Out,
    /// Run until the next NMI service entry.
    RunToNmi,
    /// Run until the next IRQ / `BRK` service entry.
    RunToIrq,
    /// Run to the end of the current scanline (advance one PPU scanline).
    Scanline,
    /// Run to the end of the current frame (advance one PPU frame).
    Frame,
}

impl StepRequest {
    /// A human label for the status bar.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Over => "step over",
            Self::Out => "step out",
            Self::RunToNmi => "run to NMI",
            Self::RunToIrq => "run to IRQ",
            Self::Scanline => "step scanline",
            Self::Frame => "step frame",
        }
    }

    /// `true` if this verb is satisfied by observing the per-frame *exec* log
    /// (so the exec log must be armed while it is pending).
    const fn needs_exec_log(self) -> bool {
        matches!(self, Self::Over | Self::Out)
    }

    /// `true` if this verb is satisfied by observing the per-frame *interrupt*
    /// log.
    const fn needs_interrupt_log(self) -> bool {
        matches!(self, Self::RunToNmi | Self::RunToIrq)
    }
}

/// The live call-stack tracker + pending step request.
///
/// Lives in the debugger overlay (frontend), driven once per frame from the
/// existing `pump_watchpoints` observational hook.
#[derive(Default)]
pub struct CallstackTracker {
    /// v3.7.4 DB-3: the guest profiler, while the user has it running. It
    /// shares this tracker's opcode model (`rustynes_core::callflow`) and its
    /// per-frame pump; see [`rustynes_core::profiler`].
    #[cfg(feature = "guest-profiler")]
    profiler: Option<rustynes_core::profiler::GuestProfiler>,
    /// A profiler button the panel pressed (it holds only `&self`), applied by
    /// the next pump, which has the machine.
    #[cfg(feature = "guest-profiler")]
    profiler_request: std::cell::Cell<Option<ProfilerAction>>,
    /// The timeline jumped (reset, state load, rewind); a running profile
    /// restarts at the next pump.
    #[cfg(feature = "guest-profiler")]
    profiler_stale: bool,
    /// Whether the trace ring was on before the profiler turned it on, so
    /// Stop can put it back.
    #[cfg(feature = "guest-profiler")]
    trace_was_on: bool,
    /// Current call stack, innermost frame last.
    stack: VecDeque<StackFrame>,
    /// A pending step request, plus the stack depth captured when it was made
    /// (used by step-over / step-out to know when control has returned).
    pending: Option<(StepRequest, usize)>,
    /// Set true for one pump after a step request is satisfied, so the app can
    /// pause emulation and surface a status line.
    satisfied: bool,
}

impl CallstackTracker {
    /// The current call stack, outermost first. (No `#[must_use]`: an
    /// iterator already carries it.)
    pub fn frames(&self) -> impl ExactSizeIterator<Item = &StackFrame> + DoubleEndedIterator {
        self.stack.iter()
    }

    /// Whether the call stack is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    /// Drop the whole stack (on reset / power-cycle / save-state load, where the
    /// reconstructed stack would otherwise be stale).
    pub fn clear(&mut self) {
        self.stack.clear();
        self.pending = None;
        self.satisfied = false;
        #[cfg(feature = "guest-profiler")]
        {
            self.profiler_stale = true;
        }
    }

    /// v3.7.4 DB-3: whether the guest profiler is running (the app keeps the
    /// per-frame pump alive while it is).
    #[cfg(feature = "guest-profiler")]
    #[must_use]
    pub const fn profiling(&self) -> bool {
        self.profiler.is_some()
    }

    /// v3.7.4 DB-3: a profiler button waits for the next pump.
    #[cfg(feature = "guest-profiler")]
    #[must_use]
    pub fn profiler_button_pending(&self) -> bool {
        self.profiler_request.get().is_some()
    }

    /// v3.7.4 DB-3: apply a pressed profiler button now. Called right after
    /// the CPU panel draws (so a button works while paused, with no frame to
    /// pump) and again from the per-frame pump. Start records whether the
    /// trace ring was already on (the Trace panel shares it) and Stop puts it
    /// back that way, so stopping a profile never leaves the ring recording
    /// for nobody, nor turns off a ring the Trace panel is using.
    #[cfg(feature = "guest-profiler")]
    pub fn apply_profiler_request(&mut self, nes: &mut Nes) {
        use rustynes_core::profiler::GuestProfiler;
        match self.profiler_request.take() {
            Some(ProfilerAction::Start) => {
                if self.profiler.is_none() {
                    self.trace_was_on = nes.trace_enabled();
                }
                self.profiler = Some(GuestProfiler::start(nes));
                self.profiler_stale = false;
            }
            Some(ProfilerAction::Stop) if self.profiler.take().is_some() => {
                nes.set_trace_enabled(self.trace_was_on);
            }
            Some(ProfilerAction::Stop) | None => {}
        }
    }

    /// Stop the profile, as its Stop button does, and forget a pressed Start: the
    /// CPU window has been closed (v3.8.2). Without the profiler there is none.
    #[cfg_attr(
        not(feature = "guest-profiler"),
        allow(
            clippy::unused_self,
            clippy::missing_const_for_fn,
            clippy::needless_pass_by_ref_mut
        )
    )]
    pub fn stop_profile(&mut self, nes: &mut Nes) {
        #[cfg(feature = "guest-profiler")]
        {
            self.profiler_request.set(Some(ProfilerAction::Stop));
            self.apply_profiler_request(nes);
        }
        #[cfg(not(feature = "guest-profiler"))]
        let _ = nes;
    }

    /// Start a profile, as its button does.
    #[cfg(all(test, feature = "guest-profiler"))]
    pub(super) fn start_profile(&mut self, nes: &mut Nes) {
        self.profiler_request.set(Some(ProfilerAction::Start));
        self.apply_profiler_request(nes);
    }

    /// The Trace Logger's window has been closed (v3.8.2): switch the ring off,
    /// now, or when the profile that is reading it stops.
    #[cfg_attr(
        not(feature = "guest-profiler"),
        allow(
            clippy::unused_self,
            clippy::missing_const_for_fn,
            clippy::needless_pass_by_ref_mut
        )
    )]
    pub fn trace_window_closed(&mut self, nes: &mut Nes) {
        #[cfg(feature = "guest-profiler")]
        if self.profiler.is_some() {
            self.trace_was_on = false;
            return;
        }
        nes.set_trace_enabled(false);
    }

    /// The Trace Logger's window has been opened (v3.8.2). While a profile runs the ring
    /// is on and the window says so ("Record" is ticked); it stays on when the profile
    /// stops.
    #[cfg_attr(
        not(feature = "guest-profiler"),
        allow(
            clippy::unused_self,
            clippy::missing_const_for_fn,
            clippy::needless_pass_by_ref_mut
        )
    )]
    pub fn trace_window_opened(&mut self) {
        #[cfg(feature = "guest-profiler")]
        if self.profiler.is_some() {
            self.trace_was_on = true;
        }
    }

    /// v3.7.4 DB-3: the running profile, if any.
    #[cfg(feature = "guest-profiler")]
    #[must_use]
    pub const fn profiler(&self) -> Option<&rustynes_core::profiler::GuestProfiler> {
        self.profiler.as_ref()
    }

    /// v3.7.4 DB-3: once per emulated frame, from the debugger pump. Applies
    /// a pending button, restarts a profile the timeline outran, and
    /// attributes the frame. Reads `nes` only, apart from keeping the trace
    /// ring on while profiling (the ring is debug state, not emulation).
    #[cfg(feature = "guest-profiler")]
    pub fn profile_frame(&mut self, nes: &mut Nes) {
        if self.profiler_request.get().is_some() {
            self.apply_profiler_request(nes);
            return;
        }
        let stale = std::mem::take(&mut self.profiler_stale);
        if let Some(p) = self.profiler.as_mut() {
            if stale {
                p.reset(nes);
            } else {
                if !nes.trace_enabled() {
                    nes.set_trace_enabled(true);
                }
                p.absorb(nes);
            }
        }
    }

    /// Queue a step request. The app keeps running frames until [`Self::take_satisfied`]
    /// reports the verb is done, then pauses.
    pub fn request_step(&mut self, req: StepRequest) {
        self.pending = Some((req, self.stack.len()));
        self.satisfied = false;
    }

    /// Whether a step request is in flight (the app keeps the emulator running
    /// while one is).
    #[must_use]
    pub const fn step_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Take the "step satisfied this pump" edge (resets it). The app pauses when
    /// this returns `true`.
    pub fn take_satisfied(&mut self) -> bool {
        std::mem::take(&mut self.satisfied)
    }

    /// Whether the tracker wants the core's per-frame exec log armed (it does
    /// while a panel is open *or* an exec-driven step is pending, so the next
    /// frame is captured).
    #[must_use]
    pub fn wants_exec_log(&self, panel_open: bool) -> bool {
        panel_open || self.pending.is_some_and(|(req, _)| req.needs_exec_log())
    }

    /// Whether the tracker wants the core's per-frame interrupt log armed.
    #[must_use]
    pub fn wants_interrupt_log(&self, panel_open: bool) -> bool {
        panel_open
            || self
                .pending
                .is_some_and(|(req, _)| req.needs_interrupt_log())
    }

    /// Replay the just-finished frame's exec + interrupt logs to rebuild the
    /// live call stack and evaluate any pending step request. Observational —
    /// `nes` is only read (peeks + the per-frame logs).
    pub fn replay_frame(&mut self, nes: &mut Nes) {
        // Snapshot the logs into owned buffers so we can hold `&mut nes` for the
        // opcode peeks below without overlapping borrows.
        let exec: Vec<u16> = nes.exec_log().to_vec();
        let interrupts: Vec<(bool, u16)> = nes
            .interrupt_log()
            .iter()
            .map(|rec| (rec.is_nmi, rec.vector))
            .collect();
        if exec.is_empty() {
            return;
        }

        // The interrupt-service log is consumed in order: each detected hardware
        // interrupt entry pulls the next record to label NMI vs IRQ.
        let mut next_irq = 0usize;

        for win in exec.windows(2) {
            let pc = win[0];
            let next = win[1];
            let opcode = nes.cpu_bus_peek(pc);

            match opcode {
                OP_JSR => {
                    // `JSR $nnnn` is 3 bytes; control returns to pc+3. The call
                    // target is simply the next executed PC.
                    self.push(StackFrame {
                        kind: FrameKind::Subroutine,
                        target: next,
                        return_addr: pc.wrapping_add(3),
                    });
                }
                OP_RTS | OP_RTI => {
                    self.stack.pop_back();
                }
                _ => {
                    // A non-sequential transition the opcode does not itself
                    // explain is a hardware-interrupt entry. (`JMP`, branches,
                    // and the call/return opcodes above are handled / excluded.)
                    if next != fallthrough(pc, opcode) && !is_control_flow(opcode) {
                        let (kind, ret) = match interrupts.get(next_irq) {
                            Some(&(true, _)) => (FrameKind::Nmi, pc),
                            Some(&(false, _)) => (FrameKind::Irq, pc),
                            // No matching service record (the heuristic fired on
                            // a jump the decoder missed): skip — don't invent a
                            // frame.
                            None => continue,
                        };
                        next_irq += 1;
                        self.push(StackFrame {
                            kind,
                            target: next,
                            return_addr: ret,
                        });
                    }
                }
            }

            self.evaluate_pending(opcode);
        }

        // Scanline / Frame steps are satisfied by simply having advanced (the
        // app advances exactly one scanline / frame for them), so they resolve
        // the moment they are pumped after the advance.
        if let Some((StepRequest::Scanline | StepRequest::Frame, _)) = self.pending {
            self.pending = None;
            self.satisfied = true;
        }
    }

    /// Push a frame, enforcing the depth cap (drop the oldest on overflow so a
    /// runaway can't grow the deque unbounded).
    fn push(&mut self, frame: StackFrame) {
        if self.stack.len() >= MAX_DEPTH {
            self.stack.pop_front();
        }
        self.stack.push_back(frame);
    }

    /// Resolve a pending exec/interrupt-driven step against the latest opcode +
    /// the current stack depth.
    fn evaluate_pending(&mut self, opcode: u8) {
        let Some((req, depth)) = self.pending else {
            return;
        };
        let done = match req {
            // Step-over completes when control returns to the request depth or
            // shallower; step-out when it drops strictly below it.
            StepRequest::Over => self.stack.len() <= depth,
            StepRequest::Out => self.stack.len() < depth,
            // Run-to-NMI / run-to-IRQ complete when the matching interrupt frame
            // is pushed (it becomes the innermost frame).
            StepRequest::RunToNmi => {
                matches!(self.stack.back(), Some(f) if f.kind == FrameKind::Nmi)
            }
            StepRequest::RunToIrq => {
                matches!(self.stack.back(), Some(f) if f.kind == FrameKind::Irq)
            }
            StepRequest::Scanline | StepRequest::Frame => false,
        };
        // Step-over of a non-`JSR` instruction is a plain single-instruction
        // step: any instruction observed at request depth satisfies it.
        let single = req == StepRequest::Over && opcode != OP_JSR;
        if done || single {
            self.pending = None;
            self.satisfied = true;
        }
    }
}

/// v3.7.4 DB-3: a profiler button.
#[cfg(feature = "guest-profiler")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfilerAction {
    /// Start, or restart from zero.
    Start,
    /// Stop and drop the counts.
    Stop,
}

/// v3.7.4 DB-3: the profiler table's rows, highest exclusive cycles first.
/// Pure, for the tests.
#[cfg(feature = "guest-profiler")]
fn profiler_rows(
    p: &rustynes_core::profiler::GuestProfiler,
    symbols: &SymbolMap,
    top: usize,
) -> Vec<String> {
    let f = p.last_frame();
    let mut rows = vec![format!(
        "last frame: {} cycles, {} attributed, {} instructions{}",
        f.cycles,
        f.attributed,
        f.instructions,
        if f.untraced > 0 {
            format!(", {} untraced", f.untraced)
        } else {
            String::new()
        }
    )];
    rows.push(format!(
        "since Start: {} cycles (the rows below are cumulative)",
        p.totals().cycles
    ));
    for e in p.report().into_iter().take(top) {
        // The root has no address of its own (target 0); a zero-page label
        // at `$0000` must not name it.
        let name = if e.kind == rustynes_core::profiler::EntryKind::Root {
            String::new()
        } else {
            symbols
                .label(e.target)
                .map_or_else(String::new, |l| format!(" {l}"))
        };
        let addr = if e.kind == rustynes_core::profiler::EntryKind::Root {
            "-----".to_owned()
        } else {
            format!("${:04X}", e.target)
        };
        rows.push(format!(
            "{:<4} {addr}{name:<12} calls {:>6}  excl {:>9}  incl {:>9}",
            e.kind.label(),
            e.calls,
            e.exclusive,
            e.inclusive
        ));
    }
    rows
}

/// Render the Call Stack collapsing section inside the CPU panel. Self-contained
/// so it merges cleanly with the parallel panel work; reads the tracker + the
/// loaded labels and emits the queued step requests back to the caller.
///
/// Returns a step request the user clicked (the app queues it + keeps the
/// emulator running until satisfied).
pub fn show_callstack_section(
    ui: &mut egui::Ui,
    tracker: &CallstackTracker,
    symbols: &SymbolMap,
) -> Option<StepRequest> {
    let mut requested = None;
    egui::CollapsingHeader::new("Call stack")
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for req in [
                    StepRequest::Over,
                    StepRequest::Out,
                    StepRequest::RunToNmi,
                    StepRequest::RunToIrq,
                    StepRequest::Scanline,
                    StepRequest::Frame,
                ] {
                    if ui.button(req.label()).clicked() {
                        requested = Some(req);
                    }
                }
            });
            ui.weak(
                "Step verbs ride the debug-hooks exec log; output-only \
                 (emulation is unaffected).",
            );
            ui.separator();
            if tracker.is_empty() {
                ui.weak("(call stack empty)");
            } else {
                // Innermost frame first (top of the listing), like a debugger.
                for (i, frame) in tracker.frames().rev().enumerate() {
                    ui.horizontal(|ui| {
                        ui.monospace(format!("#{i} {} ${:04X}", frame.kind.tag(), frame.target));
                        if let Some(label) = symbols.label(frame.target) {
                            ui.colored_label(egui::Color32::from_rgb(0x90, 0xC0, 0xF0), label);
                        }
                        ui.weak(format!("ret ${:04X}", frame.return_addr));
                    });
                }
            }
        });
    #[cfg(feature = "guest-profiler")]
    egui::CollapsingHeader::new("Profiler")
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let running = tracker.profiling();
                if ui
                    .button(if running { "Restart" } else { "Start" })
                    .clicked()
                {
                    tracker.profiler_request.set(Some(ProfilerAction::Start));
                }
                if running && ui.button("Stop").clicked() {
                    tracker.profiler_request.set(Some(ProfilerAction::Stop));
                }
            });
            ui.weak(
                "Cycles per JSR target and interrupt handler, read from the \
                 trace ring after each frame; output-only.",
            );
            if let Some(p) = tracker.profiler() {
                for row in profiler_rows(p, symbols, 16) {
                    ui.monospace(row);
                }
            }
        });
    requested
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustynes_core::callflow::{OP_JMP_ABS, opcode_len};

    #[test]
    fn opcode_lengths_match_known_encodings() {
        assert_eq!(opcode_len(OP_JSR), 3, "JSR is absolute (3 bytes)");
        assert_eq!(opcode_len(OP_RTS), 1, "RTS is implied (1 byte)");
        assert_eq!(opcode_len(OP_RTI), 1, "RTI is implied (1 byte)");
        assert_eq!(opcode_len(0xA9), 2, "LDA #imm is 2 bytes");
        assert_eq!(opcode_len(0xAD), 3, "LDA abs is 3 bytes");
        assert_eq!(opcode_len(0xEA), 1, "NOP is 1 byte");
    }

    #[test]
    fn control_flow_classification() {
        assert!(is_control_flow(OP_JSR));
        assert!(is_control_flow(OP_RTS));
        assert!(is_control_flow(OP_JMP_ABS));
        assert!(is_control_flow(0xD0), "BNE is a branch");
        assert!(!is_control_flow(0xA9), "LDA #imm is not control flow");
        assert!(!is_control_flow(0xEA), "NOP is not control flow");
    }

    #[test]
    fn step_request_log_needs() {
        assert!(StepRequest::Over.needs_exec_log());
        assert!(StepRequest::Out.needs_exec_log());
        assert!(!StepRequest::Over.needs_interrupt_log());
        assert!(StepRequest::RunToNmi.needs_interrupt_log());
        assert!(StepRequest::RunToIrq.needs_interrupt_log());
        assert!(!StepRequest::RunToNmi.needs_exec_log());
    }

    #[test]
    fn fresh_tracker_is_empty_and_idle() {
        let t = CallstackTracker::default();
        assert_eq!(t.frames().len(), 0);
        assert!(!t.step_pending());
        assert!(!t.wants_exec_log(false));
        assert!(t.wants_exec_log(true), "an open panel wants the exec log");
    }

    #[test]
    fn pending_step_drives_log_arming() {
        let mut t = CallstackTracker::default();
        t.request_step(StepRequest::Over);
        assert!(t.step_pending());
        assert!(t.wants_exec_log(false), "step-over needs the exec log");
        assert!(!t.wants_interrupt_log(false));

        let mut t2 = CallstackTracker::default();
        t2.request_step(StepRequest::RunToNmi);
        assert!(t2.wants_interrupt_log(false));
        assert!(!t2.wants_exec_log(false));
    }

    #[test]
    fn clear_resets_everything() {
        let mut t = CallstackTracker::default();
        t.push(StackFrame {
            kind: FrameKind::Subroutine,
            target: 0x8000,
            return_addr: 0xC003,
        });
        t.request_step(StepRequest::Out);
        t.clear();
        assert_eq!(t.frames().len(), 0);
        assert!(!t.step_pending());
    }

    #[test]
    fn depth_cap_drops_oldest() {
        let mut t = CallstackTracker::default();
        for i in 0..(MAX_DEPTH + 10) {
            t.push(StackFrame {
                kind: FrameKind::Subroutine,
                target: i as u16,
                return_addr: 0,
            });
        }
        assert_eq!(t.frames().len(), MAX_DEPTH);
        // The oldest (0) was dropped; the most-recent is preserved.
        assert_eq!(t.frames().last().unwrap().target, (MAX_DEPTH + 9) as u16);
    }

    #[test]
    fn evaluate_step_over_returns_at_depth() {
        let mut t = CallstackTracker::default();
        // Simulate being one level deep, then request step-over at that depth.
        t.push(StackFrame {
            kind: FrameKind::Subroutine,
            target: 0x9000,
            return_addr: 0x8003,
        });
        t.request_step(StepRequest::Over);
        // A non-JSR instruction at the request depth is a single step → done.
        t.evaluate_pending(0xEA);
        assert!(!t.step_pending());
        assert!(t.satisfied);
    }

    #[test]
    fn evaluate_step_out_waits_for_pop() {
        let mut t = CallstackTracker::default();
        t.push(StackFrame {
            kind: FrameKind::Subroutine,
            target: 0x9000,
            return_addr: 0x8003,
        });
        t.request_step(StepRequest::Out);
        // Still at the request depth → not done.
        t.evaluate_pending(0xEA);
        assert!(t.step_pending(), "step-out waits until the frame pops");
        // Pop below the request depth → done.
        t.stack.pop_back();
        t.evaluate_pending(0x60);
        assert!(!t.step_pending());
        assert!(t.satisfied);
    }

    /// v3.7.4 DB-3: the panel's profiler rows against a real run. The nested
    /// program is `loop: JSR sub / JMP loop`, `sub: NOP / RTS` (8 cycles a
    /// call, by the 6502's documented timings), so the subroutine row's
    /// exclusive count is 8 cycles a call, short by at most one call.
    #[cfg(feature = "guest-profiler")]
    #[test]
    fn profiler_rows_from_a_running_profile() {
        let mut prg = vec![0u8; 16 * 1024];
        let program = [
            0x78, 0xD8, 0xA2, 0xFF, 0x9A, // sei; cld; ldx #$FF; txs
            0x20, 0x20, 0xC0, 0x4C, 0x05, 0xC0, // C005: jsr $C020; jmp $C005
        ];
        prg[..program.len()].copy_from_slice(&program);
        prg[0x20..0x22].copy_from_slice(&[0xEA, 0x60]); // C020: nop; rts
        prg[0x3FF0] = 0x40;
        prg[0x3FFA..0x3FFC].copy_from_slice(&[0xF0, 0xFF]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        prg[0x3FFE..0x4000].copy_from_slice(&[0xF0, 0xFF]);
        let mut rom = b"NES\x1A".to_vec();
        rom.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        rom.extend_from_slice(&prg);
        let mut nes = Nes::from_rom(&rom).expect("rom");
        nes.run_frame();

        let mut t = CallstackTracker::default();
        t.profiler_request.set(Some(ProfilerAction::Start));
        assert!(t.profiler_button_pending());
        t.profile_frame(&mut nes);
        assert!(t.profiling());
        for _ in 0..3 {
            nes.run_frame();
            t.profile_frame(&mut nes);
        }
        let p = t.profiler().expect("running");
        let rows = profiler_rows(p, &SymbolMap::default(), 16);
        let f = p.last_frame();
        assert_eq!(f.attributed, f.cycles);
        assert_eq!(
            rows[0],
            format!(
                "last frame: {} cycles, {} attributed, {} instructions",
                f.cycles, f.attributed, f.instructions
            )
        );
        let sub = p
            .entry_for(rustynes_core::profiler::EntryKind::Subroutine, 0xC020)
            .expect("sub");
        assert!(sub.exclusive <= 8 * sub.calls && sub.exclusive + 8 >= 8 * sub.calls);
        assert!(
            rows.iter()
                .any(|r| r.starts_with("JSR  $C020")
                    && r.contains(&format!("calls {:>6}", sub.calls))),
            "{rows:?}"
        );

        // Stop puts the trace ring back as it was before Start (off here),
        // and works with no frame run (the panel applies it at once).
        assert!(nes.trace_enabled(), "the profile turned the ring on");
        t.profiler_request.set(Some(ProfilerAction::Stop));
        t.apply_profiler_request(&mut nes);
        assert!(!t.profiling());
        assert!(!nes.trace_enabled(), "Stop restored the ring's state");
        // With the ring already on (the Trace panel using it), Stop leaves
        // it on.
        nes.set_trace_enabled(true);
        t.profiler_request.set(Some(ProfilerAction::Start));
        t.apply_profiler_request(&mut nes);
        t.profiler_request.set(Some(ProfilerAction::Stop));
        t.apply_profiler_request(&mut nes);
        assert!(nes.trace_enabled(), "the Trace panel's ring stayed on");
        t.profiler_request.set(Some(ProfilerAction::Start));
        t.apply_profiler_request(&mut nes);

        // A timeline jump restarts the profile from zero at the next pump.
        t.clear();
        t.profile_frame(&mut nes);
        assert_eq!(t.profiler().expect("running").totals().cycles, 0);
        t.profiler_request.set(Some(ProfilerAction::Stop));
        t.profile_frame(&mut nes);
        assert!(!t.profiling());
    }
}
