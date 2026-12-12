// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.7.4 DB-3 — a guest 6502 profiler: inclusive and exclusive CPU cycles per
//! `JSR` target and per interrupt handler.
//!
//! Compiled only with the `guest-profiler` feature (off by default, implies
//! `debug-hooks`). A build without it contains none of this module, and the
//! module adds nothing to the run loop even when it is compiled: it is a
//! consumer of the `debug-hooks` instruction trace ring
//! ([`crate::Nes::set_trace_enabled`]), which already records each
//! instruction's `(pc, s, cycle)` before it executes. The profiler reads that
//! ring after the fact; it never steps, writes or peeks with side effects, so
//! the determinism contract is untouched.
//!
//! # How cycles are attributed
//!
//! The ring gives each instruction's start cycle, so an instruction's cost is
//! the gap to the next one's start (the last one's ends at the current cycle,
//! because the profiler only runs between `run_frame` / `step_instruction`
//! calls, when every recorded instruction has completed). That gap includes
//! any DMA cycles that stole the bus inside it, so the attributed total of a
//! period is exactly its CPU cycles: the per-frame invariant
//! [`PeriodTotals::attributed`] `==` [`PeriodTotals::cycles`].
//!
//! Each gap is charged to the innermost open frame as exclusive time, and to
//! every distinct entry on the stack as inclusive time (counted once per entry,
//! so recursion does not double-count). The outermost frame is a root entry
//! (`main`) that is never popped, so every cycle has an owner.
//!
//! # How calls and returns are recognised
//!
//! The call model is the frontend call-stack tracker's (`debugger/callstack.rs`,
//! sharing [`crate::callflow`]), strengthened with the stack pointer the ring
//! also records, which the tracker's exec log does not carry:
//!
//! - **`JSR`** (`$20`) whose successor's `S` is two lower: a call. The `JSR`'s
//!   six cycles are the caller's; the callee's frame opens at the target.
//! - **An interrupt entry**: the successor's `S` is three lower and the
//!   successor is not the fall-through. Only an interrupt sequence (or `BRK`)
//!   pushes three bytes, so this also catches an IRQ or NMI that lands just
//!   before a `JSR`, branch or `RTS`, which a PC-only heuristic reads as that
//!   instruction. The entry's cycles (the 7-cycle sequence, or `BRK`'s 7) are
//!   the handler's. It is labelled NMI when the successor is the handler at the
//!   `$FFFA` vector (so a `BRK` hijacked by an NMI reads as NMI), `BRK` when
//!   the opcode was `BRK`, and IRQ otherwise.
//! - **Returns** are not decoded from `RTS` / `RTI` at all: a frame closes when
//!   `S` rises above the value it had just after the frame was entered, which
//!   is what `RTS` and `RTI` do. That also closes frames a program abandons by
//!   resetting the stack (`LDX #$FF / TXS` in a reset or an NMI handler) and
//!   leaves an `RTS`-as-jump-table (push an address, `RTS`) alone, neither of
//!   which an opcode-matching tracker gets right.
//!
//! # Limits, stated rather than hidden
//!
//! - The opcode at a recorded PC is read when the profiler runs, not when the
//!   instruction ran, so self-modifying code rewritten within the same period
//!   can be misread (the frontend tracker has the same limit). Likewise on a
//!   bank-switched cartridge: the opcode and the `$FFFA` vector are read
//!   through the banks mapped when the profiler runs, so code in a bank that
//!   was switched out during the period can be misdecoded, and routines in
//!   different banks at the same CPU address share one entry (the key is the
//!   CPU address, not the bank).
//! - The ring holds [`crate::Nes::TRACE_CAP`] instructions. If more run
//!   between two profiler calls, or cycles run with no record (for example
//!   `Nes::step_instruction`, which does not record), those cycles are charged
//!   to the innermost frame and counted in [`PeriodTotals::untraced`], so the
//!   totals stay exact and the loss is visible.
//! - Call [`GuestProfiler::absorb`] after every `run_frame`, and before any
//!   untraced stepping (`Nes::step_instruction`) that follows traced
//!   execution in the same period. Untraced cycles *before* a period's first
//!   record are detected and reported as untraced; cycles stepped *after* its
//!   last record cannot be told apart from that record's own instruction, so
//!   they are charged to it (and its call / return classification reads the
//!   post-step `S`). The frontend pump, the MCP session and the DAP engine
//!   all absorb after every `run_frame`, so they never leave such a tail.
//! - An interrupt is labelled NMI when its handler is the `$FFFA` vector's
//!   target. A cartridge whose `$FFFA` and `$FFFE` vectors share one handler
//!   therefore has its IRQ and `BRK` entries labelled NMI; an IRQ taken just
//!   before a `BRK` opcode is labelled `BRK`.
//! - A rolled-back speculative run (run-ahead's hidden frame, netplay's
//!   resimulation) is undone by a quiet restore that does not change the
//!   timeline generation. `Nes::restore_quiet` drops the abandoned future's
//!   records from the ring itself, so the ring stays in cycle order by
//!   construction; `absorb` also restarts when the cycle counter has gone
//!   below its cursor, and discards (never attributes) any record at or
//!   after the current cycle or out of order, clearing the ring if it finds
//!   one.
//! - A reset, power cycle or state load ([`crate::Nes::timeline_generation`]
//!   changes) restarts the profile from zero at the next [`GuestProfiler::absorb`],
//!   and [`GuestProfiler::start`] clears the shared trace ring so records from
//!   an abandoned timeline are never attributed.
//! - A routine that pulls its own return address (`PLA / PLA`, as an
//!   inline-argument routine does before pushing an adjusted one) raises `S`
//!   past its entry value, so its frame closes at the first `PLA` and the
//!   rest of its body is charged to the caller.
//! - `S` is compared as an unsigned byte; a program that wraps the stack
//!   through `$00` confuses the return detection.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::Nes;
use crate::callflow::{OP_BRK, OP_JSR, fallthrough};

/// The deepest stack the profiler keeps (the frontend tracker's bound). A
/// program that never returns from nested calls drops its oldest frames.
pub const MAX_DEPTH: usize = 511;

/// What opened a profile entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntryKind {
    /// The outermost frame: everything not inside a recognised call.
    Root,
    /// A `JSR` target.
    Subroutine,
    /// An NMI handler.
    Nmi,
    /// An IRQ handler (APU frame counter, DMC, mapper or cartridge IRQ).
    Irq,
    /// A `BRK` handler (the IRQ vector, entered by the `BRK` instruction).
    Brk,
}

impl EntryKind {
    /// A short label for reports.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Root => "main",
            Self::Subroutine => "JSR",
            Self::Nmi => "NMI",
            Self::Irq => "IRQ",
            Self::Brk => "BRK",
        }
    }
}

/// One profiled routine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileEntry {
    /// What opened it.
    pub kind: EntryKind,
    /// Its entry address (the `JSR` target or the handler address); `0` for
    /// the root.
    pub target: u16,
    /// Times it was entered.
    pub calls: u64,
    /// CPU cycles spent in it and everything it called.
    pub inclusive: u64,
    /// CPU cycles spent in it alone.
    pub exclusive: u64,
}

/// One profiler period (one [`GuestProfiler::absorb`] call, which callers make
/// once per emulated frame).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PeriodTotals {
    /// The emulated frame counter when the period ended.
    pub frame: u64,
    /// CPU cycles the period covered (`now - start`).
    pub cycles: u64,
    /// CPU cycles charged to entries. Equal to `cycles` by construction; a
    /// test asserts it so a regression in the attribution shows.
    pub attributed: u64,
    /// Instructions the period attributed from the trace ring.
    pub instructions: u64,
    /// Cycles the period covered with no trace record (charged to the
    /// innermost frame).
    pub untraced: u64,
}

/// An open frame.
#[derive(Clone, Copy, Debug)]
struct Open {
    /// Index into `entries`.
    entry: usize,
    /// `S` just after the frame was entered; the frame closes when `S` rises
    /// above it.
    s_after: u8,
}

/// The profiler. See the module docs.
#[derive(Clone, Debug)]
pub struct GuestProfiler {
    entries: Vec<ProfileEntry>,
    /// `(kind, target)` to its index in `entries`.
    index: BTreeMap<(EntryKind, u16), usize>,
    /// Open frames, outermost first; `stack[0]` is the root and never closes.
    stack: Vec<Open>,
    /// Per-entry "already charged inclusive time for this gap" stamp, so a
    /// recursive entry is charged once per gap.
    charged: Vec<u64>,
    gap: u64,
    /// Everything before this CPU cycle is attributed.
    cursor: u64,
    last: PeriodTotals,
    total: PeriodTotals,
    /// The frame counter at `cursor`, so periods that end inside the same
    /// emulated frame (a debugger stopping `run_frame` at a breakpoint) add
    /// up to one frame's totals.
    frame_at_cursor: u64,
    frame_acc: PeriodTotals,
    last_frame: PeriodTotals,
    /// [`Nes::timeline_generation`] at the start. A reset, power cycle or
    /// state load replaces the timeline (and can move the cycle counter
    /// backwards); the next [`Self::absorb`] sees the change and restarts.
    generation: u64,
}

/// Keep the records that are one run of this timeline: strictly ascending
/// start cycles, all before `now`. Returns them and whether anything was
/// discarded (a record at or after `now`, or the records up to the last place
/// the cycles go backwards).
fn this_timeline(mut recs: Vec<crate::TraceRec>, now: u64) -> (Vec<crate::TraceRec>, bool) {
    let cut = recs.iter().position(|r| r.cycle >= now);
    if let Some(cut) = cut {
        recs.truncate(cut);
    }
    let back = recs.windows(2).rposition(|w| w[1].cycle <= w[0].cycle);
    if let Some(back) = back {
        recs.drain(..=back);
    }
    (recs, cut.is_some() || back.is_some())
}

impl GuestProfiler {
    /// A profiler that starts attributing at `nes`'s current cycle, with the
    /// instruction trace ring switched on (it stays on until the caller turns
    /// it off; the trace panel shares it).
    pub fn start(nes: &mut Nes) -> Self {
        nes.set_trace_enabled(true);
        // The ring may hold records from an abandoned timeline (a power cycle
        // or an earlier state moves the cycle counter backwards), which would
        // break `trace_since`'s cycle ordering. Start it empty; the Trace
        // panel, which shares it, starts its history again too.
        nes.clear_trace();
        let mut p = Self {
            entries: Vec::new(),
            index: BTreeMap::new(),
            stack: Vec::new(),
            charged: Vec::new(),
            gap: 0,
            cursor: nes.cpu().cycles,
            last: PeriodTotals::default(),
            total: PeriodTotals::default(),
            frame_at_cursor: nes.frame(),
            frame_acc: PeriodTotals::default(),
            last_frame: PeriodTotals::default(),
            generation: nes.timeline_generation(),
        };
        let root = p.entry(EntryKind::Root, 0);
        p.entries[root].calls = 1;
        p.stack.push(Open {
            entry: root,
            s_after: 0xFF,
        });
        p
    }

    /// Attribute every cycle from the previous call (or [`Self::start`]) up to
    /// `nes`'s current cycle, and return the period's totals. Call it after
    /// each `run_frame` for per-frame totals. Reads `nes` only (the opcode
    /// peeks are the side-effect-free debugger peek).
    pub fn absorb(&mut self, nes: &mut Nes) -> PeriodTotals {
        if nes.timeline_generation() != self.generation {
            // The timeline was replaced under us: the cursor, the open frames
            // and the ring's older records belong to the old one. Restart from
            // here and report an empty period.
            self.reset(nes);
            return PeriodTotals {
                frame: nes.frame(),
                ..PeriodTotals::default()
            };
        }
        let now = nes.cpu().cycles;
        let start = self.cursor;
        if now < start {
            // The cycle counter went backwards with no generation change (a
            // quiet restore to before the cursor): the open frames and the
            // cursor belong to a future that no longer exists. Restart here.
            self.reset(nes);
            return PeriodTotals {
                frame: nes.frame(),
                ..PeriodTotals::default()
            };
        }
        // Everything recorded since the cursor, kept only while it is a run
        // of this timeline: strictly ascending start cycles, all before the
        // current cycle. Restores drop a rolled-back future from the ring
        // themselves (`Nes::restore_quiet`); this is the second line. A record
        // at or after `now`, or one that goes backwards, marks a discontinuity
        // the profiler cannot attribute, so the records before the last
        // discontinuity are discarded (their cycles then count as untraced)
        // and the ring is cleared to restore its order.
        let (recs, discontinuity) = this_timeline(nes.trace_since(start), now);
        if discontinuity {
            nes.clear_trace();
        }
        if now == start {
            // Nothing ran since the last call (a report straight after a
            // frame): leave the last period and the frame totals alone.
            return PeriodTotals {
                frame: nes.frame(),
                ..PeriodTotals::default()
            };
        }
        let nmi_handler =
            u16::from(nes.cpu_bus_peek(0xFFFA)) | (u16::from(nes.cpu_bus_peek(0xFFFB)) << 8);
        let mut period = PeriodTotals {
            frame: nes.frame(),
            ..PeriodTotals::default()
        };

        // Cycles before the first record (none were traced) belong to
        // whatever was running.
        let first = recs.first().map_or(now, |r| r.cycle.min(now));
        if first > start {
            let d = first - start;
            self.charge(d);
            period.untraced += d;
            period.attributed += d;
            // A routine may have returned during the untraced stretch (an
            // instruction step over its `RTS`): close what the first
            // record's `S` says has gone, before charging that record.
            if let Some(r) = recs.first() {
                self.close_above(r.s);
            }
        }

        let (cpu_pc, cpu_s) = (nes.cpu().pc, nes.cpu().s);
        for (i, r) in recs.iter().enumerate() {
            let (next_pc, next_s, next_cycle) = recs
                .get(i + 1)
                .map_or((cpu_pc, cpu_s, now), |n| (n.pc, n.s, n.cycle));
            // Ascending by construction (filtered above), so never negative.
            let d = next_cycle - r.cycle;
            let op = nes.cpu_bus_peek(r.pc);
            let sequential = next_pc == fallthrough(r.pc, op);
            if next_s == r.s.wrapping_sub(3) && (op == OP_BRK || !sequential) {
                // An interrupt sequence (or `BRK`): the handler owns its entry.
                let kind = if next_pc == nmi_handler {
                    EntryKind::Nmi
                } else if op == OP_BRK {
                    EntryKind::Brk
                } else {
                    EntryKind::Irq
                };
                self.open(kind, next_pc, next_s);
                self.charge(d);
            } else if op == OP_JSR && next_s == r.s.wrapping_sub(2) {
                // The caller pays for its `JSR`.
                self.charge(d);
                self.open(EntryKind::Subroutine, next_pc, next_s);
            } else {
                self.charge(d);
            }
            self.close_above(next_s);
            period.instructions += 1;
            period.attributed += d;
        }
        self.close_above(cpu_s);
        period.cycles = now.saturating_sub(start);
        self.cursor = now.max(start);
        self.last = period;
        self.total.frame = period.frame;
        self.total.cycles += period.cycles;
        self.total.attributed += period.attributed;
        self.total.instructions += period.instructions;
        self.total.untraced += period.untraced;
        self.frame_acc.cycles += period.cycles;
        self.frame_acc.attributed += period.attributed;
        self.frame_acc.instructions += period.instructions;
        self.frame_acc.untraced += period.untraced;
        if period.frame != self.frame_at_cursor {
            // The frame counter advanced inside this period: `run_frame`
            // returns exactly at a frame's end, so the accumulated periods
            // are that whole frame.
            self.last_frame = PeriodTotals {
                frame: period.frame,
                ..self.frame_acc
            };
            self.frame_acc = PeriodTotals::default();
            self.frame_at_cursor = period.frame;
        }
        period
    }

    /// The most recently completed emulated frame's totals: every period
    /// since the frame before it ended, summed. With `absorb` called after
    /// each `run_frame` (including the partial ones a breakpoint returns),
    /// `cycles` is exactly that frame's CPU cycles. A caller that runs several
    /// frames between two calls gets their sum here, with `frame` the last.
    #[must_use]
    pub const fn last_frame(&self) -> PeriodTotals {
        self.last_frame
    }

    /// The most recent period's totals.
    #[must_use]
    pub const fn last_period(&self) -> PeriodTotals {
        self.last
    }

    /// Totals since [`Self::start`] (or the last [`Self::reset`]).
    #[must_use]
    pub const fn totals(&self) -> PeriodTotals {
        self.total
    }

    /// Every entry, sorted by exclusive cycles, highest first (ties by kind,
    /// then address, so the order is deterministic).
    #[must_use]
    pub fn report(&self) -> Vec<ProfileEntry> {
        let mut v = self.entries.clone();
        v.sort_by(|a, b| {
            b.exclusive
                .cmp(&a.exclusive)
                .then(a.kind.cmp(&b.kind))
                .then(a.target.cmp(&b.target))
        });
        v
    }

    /// The entry for `(kind, target)`, if it was ever entered.
    #[must_use]
    pub fn entry_for(&self, kind: EntryKind, target: u16) -> Option<ProfileEntry> {
        self.index.get(&(kind, target)).map(|&i| self.entries[i])
    }

    /// The open frames, outermost first, as `(kind, target)`.
    #[must_use]
    pub fn open_frames(&self) -> Vec<(EntryKind, u16)> {
        self.stack
            .iter()
            .map(|o| (self.entries[o.entry].kind, self.entries[o.entry].target))
            .collect()
    }

    /// Zero every count and close every frame, continuing from `nes`'s
    /// current cycle.
    pub fn reset(&mut self, nes: &mut Nes) {
        *self = Self::start(nes);
    }

    fn entry(&mut self, kind: EntryKind, target: u16) -> usize {
        if let Some(&i) = self.index.get(&(kind, target)) {
            return i;
        }
        let i = self.entries.len();
        self.entries.push(ProfileEntry {
            kind,
            target,
            calls: 0,
            inclusive: 0,
            exclusive: 0,
        });
        self.charged.push(0);
        self.index.insert((kind, target), i);
        i
    }

    fn open(&mut self, kind: EntryKind, target: u16, s_after: u8) {
        let entry = self.entry(kind, target);
        self.entries[entry].calls += 1;
        if self.stack.len() >= MAX_DEPTH {
            // Keep the root; drop the oldest frame above it.
            self.stack.remove(1);
        }
        self.stack.push(Open { entry, s_after });
    }

    /// Close every frame (never the root) entered at a lower `S` than `s`.
    fn close_above(&mut self, s: u8) {
        while self.stack.len() > 1 && self.stack.last().is_some_and(|o| s > o.s_after) {
            self.stack.pop();
        }
    }

    fn charge(&mut self, d: u64) {
        if d == 0 {
            return;
        }
        self.gap += 1;
        let gap = self.gap;
        if let Some(top) = self.stack.last() {
            self.entries[top.entry].exclusive += d;
        }
        for o in &self.stack {
            if self.charged[o.entry] != gap {
                self.charged[o.entry] = gap;
                self.entries[o.entry].inclusive += d;
            }
        }
    }
}
