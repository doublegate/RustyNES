// SPDX-License-Identifier: GPL-3.0-or-later
//! Following the 6502's stack pointer across its wrap, for the tools that keep a
//! shadow call stack: the NSF ripper's tracer and the debugger.
//!
//! `S` is eight bits. A program whose stack sits low in page 1 pushes from `$0100`
//! to `$01FF`, where `S` grows although the stack got deeper, so two values of `S`
//! do not say which of them is the deeper one. [`StackFollower`] sees every
//! instruction and keeps a depth that goes on falling, [`StackFollower::sp`].
//!
//! No instruction moves `S` by more than three bytes except those that load it:
//! `TXS`, and the unofficial `$9B` and `$BB`. For a load the question is which of
//! the places with that low byte is meant. In order:
//!
//! 1. X was worked out from an earlier `TSX` in registers (`INX`, `DEX`, `TXA`,
//!    `TAX`, `ADC`, `SBC`): the place it names, exactly. This is how a routine
//!    reserves stack space, and across the wrap `TSX` / `DEX` / `TXS` from `$02` to
//!    `$FE` looks just like `LDX #$FE` / `TXS` in the value alone
//!    (`T-NSFRIP-TXS-RESERVE`). The stack is one page, so a place a page or more
//!    from where it is now is none: a loop only counted with that X.
//! 2. The value the program started its stack from: the start again.
//! 3. No wrap so far: the value itself, however far the jump.
//! 4. A value `TSX` read earlier, kept in memory since: that place.
//! 5. Anything else was worked out from the stack: the nearest place.
//!
//! An amount computed with `ADC` or `SBC` can be read two ways, a page apart, and the
//! rule for it (`StackFollower::follow_registers`) can be wrong. The return puts that
//! right: the stack is one page, so an `RTS` or `RTI` executed where `S` is what it was
//! when the innermost call began reads that call's own return address. Whatever depth
//! was followed until then, it is that call that returns.
//!
//! The depth and the places wrap at the ends of `i32`. A loop that only steps X, or
//! only pushes, gets there after an hour or more, and the low byte stays right.
//!
//! What is not followed: a value computed through memory or the stack before it
//! comes back to X (2 to 5 decide), and an interrupt handler that saves and restores
//! A and X between the `TSX` and the `TXS` (the same).

/// One step of the CPU: an instruction, or the servicing of an interrupt.
#[derive(Clone, Copy, Debug)]
pub struct StackStep {
    /// The opcode at the program counter before the step.
    pub opcode: u8,
    /// The step serviced an interrupt, so `opcode` did not run.
    pub interrupt: bool,
    /// `S` before and after.
    pub s: (u8, u8),
    /// A before and after.
    pub a: (u8, u8),
    /// X before.
    pub x: u8,
}

/// See the module docs.
#[derive(Clone, Debug)]
pub struct StackFollower {
    sp: i32,
    /// The value the program last loaded `S` with while no call was open: where its
    /// stack starts. Loading it again is a reset.
    home: Option<u8>,
    /// Where on [`Self::sp`]'s scale the stack was when `TSX` last read each value
    /// of `S`.
    saved: [Option<i32>; 256],
    /// The place on that scale X names, while it is known to come from a `TSX`.
    x: Option<i32>,
    /// The same for A.
    a: Option<i32>,
}

impl StackFollower {
    /// Follow from a machine whose stack pointer is `s`.
    #[must_use]
    pub const fn new(s: u8) -> Self {
        Self {
            sp: s as i32,
            home: None,
            saved: [None; 256],
            x: None,
            a: None,
        }
    }

    /// How deep the stack is: `S` without its wrap. Lower is deeper.
    #[must_use]
    pub const fn sp(&self) -> i32 {
        self.sp
    }

    /// `S` is `s`, however it got there: if that is not what was followed, some steps
    /// were not seen, and the nearest place with that value is taken.
    pub const fn resync(&mut self, s: u8) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let have = self.sp as u8;
        if have != s {
            self.sp = self
                .sp
                .wrapping_add(s.wrapping_sub(have).cast_signed() as i32);
            self.x = None;
            self.a = None;
        }
    }

    /// Follow one step. `open` is the depth at which the innermost call on the
    /// caller's shadow stack began to run, its return address pushed; `None` when no
    /// call is open.
    pub fn step(&mut self, step: StackStep, open: Option<i32>) {
        let idle = open.is_none();
        let (before, after) = step.s;
        if step.interrupt {
            self.sp = self
                .sp
                .wrapping_add(i32::from(after.wrapping_sub(before).cast_signed()));
            return;
        }
        match step.opcode {
            // TSX, which leaves `S` alone (see the next but one).
            0xBA if before == after => {
                self.saved[usize::from(before)] = Some(self.sp);
                self.x = Some(self.sp);
            }
            0x9A if step.x == after => self.sp = self.loaded(after, idle, self.x),
            // Only if `S` moved: the opcode may have been read from another bank than
            // the one it ran in.
            0x9B | 0xBB if before != after => self.sp = self.loaded(after, idle, None),
            // `S` says that something else ran: a bank switch put these opcodes where
            // another one was. What that did to X and A is unknown. An RTS pulls two
            // bytes and an RTI three (v3.8.3).
            0xBA | 0x9A | 0x60 | 0x40
                if !matches!(
                    (step.opcode, after.wrapping_sub(before)),
                    (0x60, 2) | (0x40, 3)
                ) =>
            {
                self.sp = self
                    .sp
                    .wrapping_add(i32::from(after.wrapping_sub(before).cast_signed()));
                self.x = None;
                self.a = None;
                return;
            }
            opcode => {
                // RTS and RTI of the call that is open (the module docs), which pull
                // two bytes and three; anything else ran from another bank.
                if matches!((opcode, after.wrapping_sub(before)), (0x60, 2) | (0x40, 3))
                    && let Some(began) = open
                    && self.sp.wrapping_sub(began).rem_euclid(0x100) == 0
                {
                    self.sp = began;
                }
                self.sp = self
                    .sp
                    .wrapping_add(i32::from(after.wrapping_sub(before).cast_signed()));
            }
        }
        self.follow_registers(step, open);
    }

    /// Where a load of `S` with `s` goes (the module docs' list).
    fn loaded(&mut self, s: u8, idle: bool, x: Option<i32>) -> i32 {
        // Not a `home`, though no call may be open: this is a place on the stack there
        // is, some way from where it starts.
        if let Some(place) = x
            && place.rem_euclid(0x100) == i32::from(s)
            && place.wrapping_sub(self.sp).unsigned_abs() < 0x100
        {
            return place;
        }
        let there = i32::from(s);
        if idle {
            self.home = Some(s);
        }
        if self.home == Some(s) {
            // The places read so far were on the stack this one replaces.
            self.saved = [None; 0x100];
            return there;
        }
        if (0..0x100).contains(&self.sp) {
            return there;
        }
        self.saved[usize::from(s)].unwrap_or_else(|| {
            let pages = self.sp.wrapping_sub(there - 0x80).div_euclid(0x100);
            there.wrapping_add(pages * 0x100)
        })
    }

    /// Keep [`Self::x`] and [`Self::a`] while the instruction leaves them a place on
    /// the stack, and forget them where it does not.
    fn follow_registers(&mut self, step: StackStep, open: Option<i32>) {
        let (x, a) = (self.x, self.a);
        match step.opcode {
            0xE8 => self.x = x.map(|p| p.wrapping_add(1)), // INX
            0xCA => self.x = x.map(|p| p.wrapping_sub(1)), // DEX
            0xAA => self.x = a,                            // TAX
            // LDX, and the unofficial LAX, LXA, SBX and LAS.
            0xA2 | 0xA6 | 0xAE | 0xB6 | 0xBE | 0xA3 | 0xA7 | 0xAB | 0xAF | 0xB3 | 0xB7 | 0xBF
            | 0xCB | 0xBB => self.x = None,
            _ => {}
        }
        self.a = match step.opcode {
            0x8A => x, // TXA
            // SBC takes space, however much of it; where it gives some back by
            // subtracting a negative number, the return settles it. `$EB` is the
            // unofficial one.
            0xE1 | 0xE5 | 0xE9 | 0xEB | 0xED | 0xF1 | 0xF5 | 0xF9 | 0xFD => {
                a.map(|p| p.wrapping_sub(i32::from(step.a.0.wrapping_sub(step.a.1))))
            }
            // ADC gives it back, or takes it by adding a negative number, and the byte
            // does not say which: 200 more is 56 less. A routine can give back what it
            // took and no more, so it ends no higher than it began, just below its own
            // return address. A sum that fits under that is space given back; one that
            // does not is the nearer of the two, and is above it only where the
            // routine drops its return address.
            0x61 | 0x65 | 0x69 | 0x6D | 0x71 | 0x75 | 0x79 | 0x7D => {
                let more = i32::from(step.a.1.wrapping_sub(step.a.0));
                let top = open.or_else(|| self.home.map(i32::from)).unwrap_or(0xFF);
                a.map(|p| {
                    if more < 0x80 || p.wrapping_add(more) <= top {
                        p.wrapping_add(more)
                    } else {
                        p.wrapping_add(more - 0x100)
                    }
                })
            }
            // What leaves A alone: the flags, the stores, PHA and PHP, INX, DEX,
            // INY, DEY, TAX, TAY, TSX, TXS, NOP.
            0x18
            | 0x38
            | 0x58
            | 0x78
            | 0xB8
            | 0xD8
            | 0xF8
            | 0x81
            | 0x84..=0x86
            | 0x8C..=0x8E
            | 0x91
            | 0x94..=0x96
            | 0x99
            | 0x9D
            | 0x48
            | 0x08
            | 0xE8
            | 0xCA
            | 0xC8
            | 0x88
            | 0xAA
            | 0xA8
            | 0xBA
            | 0x9A
            | 0xEA => a,
            _ => None,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{StackFollower, StackStep};

    /// A register file that runs the few instructions the follower knows.
    struct Cpu {
        a: u8,
        x: u8,
        s: u8,
        /// Where the routine that runs here began.
        open: i32,
        f: StackFollower,
    }

    impl Cpu {
        fn at(s: u8) -> Self {
            let mut f = StackFollower::new(0xFF);
            f.sp = i32::from(s);
            Self {
                a: 0,
                x: 0,
                s,
                open: i32::from(s),
                f,
            }
        }

        fn run(&mut self, code: &[(u8, u8)]) -> i32 {
            for &(opcode, operand) in code {
                let (a, x, s) = (self.a, self.x, self.s);
                match opcode {
                    0xBA => self.x = s,
                    0x9A => self.s = x,
                    0xE8 => self.x = x.wrapping_add(1),
                    0xCA => self.x = x.wrapping_sub(1),
                    0x8A => self.a = x,
                    0xAA => self.x = a,
                    0xE9 => self.a = a.wrapping_sub(operand),
                    0x69 => self.a = a.wrapping_add(operand),
                    0xA2 => self.x = operand,
                    0xA9 => self.a = operand,
                    0x48 => self.s = s.wrapping_sub(1),
                    0x60 => self.s = s.wrapping_add(2),
                    0x40 => self.s = s.wrapping_add(3),
                    0x38 | 0x18 => {}
                    _ => unreachable!("{opcode:02X}"),
                }
                let step = StackStep {
                    opcode,
                    interrupt: false,
                    s: (s, self.s),
                    a: (a, self.a),
                    x,
                };
                self.f.step(step, Some(self.open));
                assert_eq!(self.f.sp().rem_euclid(256), i32::from(self.s));
            }
            self.f.sp()
        }
    }

    const TSX: (u8, u8) = (0xBA, 0);
    const TXS: (u8, u8) = (0x9A, 0);
    const TXA: (u8, u8) = (0x8A, 0);
    const TAX: (u8, u8) = (0xAA, 0);
    const DEX: (u8, u8) = (0xCA, 0);
    const INX: (u8, u8) = (0xE8, 0);

    /// `T-NSFRIP-TXS-RESERVE`: from `$02`, four bytes are reserved across `$00`.
    /// v3.8.3: an RTS or RTI that pulled something else was not one, and what ran in its
    /// place may have changed X and A.
    #[test]
    fn a_return_that_did_not_run_forgets_the_registers() {
        for (opcode, ran, other) in [(0x60, 2, 1), (0x40, 3, 2)] {
            for (pulled, known) in [(ran, true), (other, false), (0, false)] {
                let mut f = StackFollower::new(0x80);
                let step = |f: &mut StackFollower, opcode, s: (u8, u8), x| {
                    let a = (x, x);
                    let interrupt = false;
                    f.step(
                        StackStep {
                            opcode,
                            interrupt,
                            s,
                            a,
                            x,
                        },
                        None,
                    );
                };
                step(&mut f, 0xBA, (0x80, 0x80), 0x80);
                step(&mut f, 0x8A, (0x80, 0x80), 0x80);
                step(&mut f, opcode, (0x80, 0x80 + pulled), 0x80);
                assert_eq!(f.sp(), 0x80 + i32::from(pulled));
                assert_eq!(
                    (f.x.is_some(), f.a.is_some()),
                    (known, false),
                    "{opcode:x} {pulled}"
                );
            }
        }
    }

    /// v3.8.3: near is near at the ends of the scale too, where a plain difference does
    /// not fit.
    #[test]
    fn a_kept_place_is_near_across_the_end_of_the_scale() {
        let mut f = StackFollower::new(0);
        f.sp = i32::MIN + 0x10;
        f.saved[0xF0] = Some(0x5F0);
        assert_eq!(
            f.loaded(0xF0, false, Some(i32::MAX - 0x0F)),
            i32::MAX - 0x0F
        );
    }

    #[test]
    fn space_reserved_from_a_tsx_is_deeper() {
        let mut c = Cpu::at(2);
        assert_eq!(c.run(&[TSX, DEX, DEX, DEX, DEX, TXS]), -2);
        // And given back the same way.
        assert_eq!(c.run(&[TSX, INX, INX, INX, INX, TXS]), 2);
        // The same bytes through A, by subtracting and by adding a negative.
        for op in [(0xE9, 4), (0x69, 0xFC)] {
            assert_eq!(Cpu::at(2).run(&[TSX, TXA, (0x38, 0), op, TAX, TXS]), -2);
        }
        // More than half the page is still space.
        assert_eq!(
            Cpu::at(2).run(&[TSX, TXA, (0x38, 0), (0xE9, 200), TAX, TXS]),
            -198
        );
    }

    /// Every amount from every place, taken and given back by a routine: it ends where
    /// it began, and in between it is that much deeper. Where nothing wraps, that is
    /// `S` itself, as the ripper has always had it.
    #[test]
    fn every_reservation_is_given_back() {
        for s in 0..=255u8 {
            for n in 0..=255u8 {
                let deep = i32::from(s) - i32::from(n);
                let taken = [TSX, TXA, (0x38, 0), (0xE9, n), TAX, TXS];
                let given = [TSX, TXA, (0x18, 0), (0x69, n), TAX, TXS];
                let mut c = Cpu::at(s);
                assert_eq!(c.run(&taken), deep, "{s:02X} - {n}");
                if s >= n {
                    assert_eq!(c.f.sp(), i32::from(c.s), "no wrap, no correction");
                }
                assert_eq!(c.run(&given), i32::from(s), "{s:02X} - {n} + {n}");
                // Up to half a page may also be taken by adding a negative number.
                if (1..=128).contains(&n) {
                    let taken = [TSX, TXA, (0x18, 0), (0x69, n.wrapping_neg()), TAX, TXS];
                    assert_eq!(c.run(&taken), deep, "{s:02X} + -{n}");
                }
            }
        }
        // Two bytes above the entry: the routine drops its own return address.
        assert_eq!(
            Cpu::at(0x40).run(&[TSX, TXA, (0x18, 0), (0x69, 2), TAX, TXS]),
            0x42
        );
    }

    /// Space may be given back by subtracting a negative number too, and an amount
    /// taken for the other one leaves the depth a page out. The return puts it right:
    /// an `RTS` or `RTI` where `S` is what it was when the call began reads that
    /// call's own return address, since the stack has no more than one page.
    #[test]
    fn a_return_ends_the_call_whatever_the_depth_was_taken_for() {
        const PHA: (u8, u8) = (0x48, 0);
        for s in [0xFDu8, 0x02] {
            for (back, op, pulls) in [(0x60, "RTS", 2), (0x40, "RTI", 3)] {
                let mut c = Cpu::at(s);
                c.run(&[PHA, PHA, PHA, PHA]);
                c.run(&[TSX, TXA, (0x38, 0), (0xE9, 0xFC), TAX, TXS]);
                assert_eq!(c.s, s, "fixture: the four bytes are back");
                assert_eq!(c.run(&[(back, 0)]), c.open + pulls, "{op} from {s:02X}");
            }
        }
        // Not where `S` is another: that is a call nobody recorded.
        let mut c = Cpu::at(0x40);
        assert_eq!(c.run(&[PHA, PHA, PHA, (0x60, 0)]), 0x40 - 3 + 2);
    }

    /// `TSX` leaves `S` alone, so where `S` moved the byte came from another bank.
    #[test]
    fn a_tsx_that_moved_the_stack_was_none() {
        let mut f = StackFollower::new(0x40);
        let step = StackStep {
            opcode: 0xBA,
            interrupt: false,
            s: (0x40, 0x42),
            a: (0, 0),
            x: 0,
        };
        f.step(step, Some(0x40));
        assert_eq!(f.sp(), 0x42);
    }

    /// The same value of `S` from anywhere else is a stack set up afresh.
    #[test]
    fn a_loaded_constant_is_not_space() {
        assert_eq!(Cpu::at(2).run(&[TSX, (0xA2, 0xFE), TXS]), 0xFE);
        let through_a = [TSX, TXA, (0xA9, 0xFE), TAX, TXS];
        assert_eq!(Cpu::at(2).run(&through_a), 0xFE);
        // Without a TSX before it, DEX counts from a number.
        assert_eq!(Cpu::at(2).run(&[(0xA2, 0xFF), DEX, TXS]), 0xFE);
    }

    #[test]
    fn steps_that_were_not_seen_are_bridged_to_the_nearest_place() {
        let mut f = StackFollower::new(1);
        f.resync(1);
        assert_eq!(f.sp(), 1);
        f.resync(0xFE);
        assert_eq!(f.sp(), -2);
    }

    /// An opcode may be read from another bank than the one the instruction ran in, and
    /// `S` shows it: `TSX` leaves it alone, `TXS` sets it to X, `RTS` and `RTI` pull two
    /// bytes and three. A step that does not fit moves the depth by what `S` did and
    /// says nothing else: no place is kept for X or A, and no call returns.
    #[test]
    fn an_opcode_that_did_not_run_says_nothing() {
        let step = |opcode, s| StackStep {
            opcode,
            interrupt: false,
            s,
            a: (0, 0),
            x: 0x55,
        };
        for opcode in [0xBA, 0x9A] {
            let mut f = StackFollower::new(0x80);
            f.x = Some(0x80);
            f.a = Some(0x80);
            f.step(step(opcode, (0x80, 0x7F)), Some(0x80));
            assert_eq!((f.sp(), f.x, f.a), (0x7F, None, None), "{opcode:02X}");
        }
        // A call open a page away from what was followed: only its own return joins them.
        for (opcode, moved, returns) in [
            (0x60, 2, true),
            (0x60, 3, false),
            (0x60, 0, false),
            (0x40, 3, true),
            (0x40, 2, false),
            (0x40, 0xFF, false),
        ] {
            let mut f = StackFollower::new(0x80);
            let after = 0x80_u8.wrapping_add(moved);
            f.step(step(opcode, (0x80, after)), Some(0x80 - 0x100));
            let page = if returns { -0x100 } else { 0 };
            assert_eq!(
                f.sp(),
                i32::from(after) + page,
                "{opcode:02X} moved {moved}"
            );
        }
    }

    /// X kept from a `TSX` may be counted with for as long as a loop likes. Its place
    /// wraps, and far from the stack it is no place: `TXS` then takes the nearest.
    #[test]
    fn a_place_wraps_and_far_from_the_stack_is_none() {
        for (from, code) in [(i32::MAX, [INX; 3]), (i32::MIN, [DEX; 3])] {
            let mut c = Cpu::at(0x02);
            c.open = -0x200;
            c.f.sp = -0xFE; // a wrap down already, or the value itself would do
            (c.f.x, c.f.a) = (Some(from), Some(from));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let low = from as u8;
            (c.x, c.a) = (low, low);
            c.run(&code);
            assert_eq!(c.f.x.unwrap().rem_euclid(0x100), i32::from(c.x));
            // $02 below the wrap for the one, $FC deeper still for the other.
            let near = if from == i32::MAX { -0xFE } else { -0x103 };
            assert_eq!(c.run(&[TXS]), near);
        }
        // The same for A, in both directions.
        for (from, code) in [
            (i32::MAX, (0x69, 0x7F)),
            (i32::MAX, (0x69, 0xF0)),
            (i32::MIN, (0x69, 0xF0)),
            (i32::MIN, (0xE9, 0x7F)),
        ] {
            let mut c = Cpu::at(0x80);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let low = from as u8;
            (c.a, c.f.a) = (low, Some(from));
            c.run(&[code]);
            assert_eq!(c.f.a.unwrap().rem_euclid(0x100), i32::from(c.a));
        }
    }

    /// The depth itself: a program that pushes and never pulls, and one that pulls.
    #[test]
    fn the_depth_wraps_with_the_low_byte_right() {
        for (from, code) in [(i32::MIN, (0x48, 0)), (i32::MAX, (0x60, 0))] {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let mut c = Cpu::at(from as u8);
            c.f.sp = from;
            c.run(&[code, TSX, TXS]); // `run` compares the low byte after each
            c.f.x = None;
            c.run(&[(0xA2, 0x55), TXS]);
            c.f.resync(c.s.wrapping_add(0x7F));
            c.f.resync(c.s.wrapping_sub(0x7F));
        }
    }
}
