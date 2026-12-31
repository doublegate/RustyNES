//! v3.6.0 (`T-AUDIO-STEMS`) — trace-assisted NSF ripping: find a game's music
//! driver from what the CPU does, propose its `init` and `play` addresses, and
//! write an NSF that drives it.
//!
//! An NSF file (nesdev "NSF") is a music engine lifted out of a game plus a
//! header that says how to drive it: load the program image at `load`, call
//! `init` once with the song number in A, then call `play` once per frame. A
//! ripper's job is to find those two routines. This one finds them by
//! watching the game run.
//!
//! # How the routines are found
//!
//! [`Tracer`] steps the console one instruction at a time and keeps a
//! **shadow call stack**: a `JSR` pushes its target; an interrupt (a step
//! that pushed three bytes and landed on the NMI or IRQ/BRK vector's target)
//! pushes the vector; and an entry is popped when the stack pointer climbs back to
//! where it was before the call, which is what `RTS` and `RTI` do (and also
//! what a routine that discards its own return address does). The CPU bus
//! access log (`Nes::set_access_logging`) names every write an instruction
//! made; each write to an APU register (`$4000-$4013`, `$4015`, `$4017`: not
//! `$4014`, which is OAM DMA, nor `$4016`, the controller strobe) is recorded
//! with the shadow stack it happened under.
//!
//! [`propose`] then reads the evidence:
//!
//! - **play** is the routine that encloses every APU write of a frame. For
//!   each frame, the common prefix of its writes' call chains is taken; a
//!   routine that is in that prefix in the most frames is the driver, and of
//!   several such (the NMI handler's body calling the driver, say) the
//!   innermost is chosen, because an outer one also does the game's other
//!   per-frame work. A driver called more than once a frame encloses the
//!   writes only between its calls, so where no single call encloses them all,
//!   a routine that every write's chain enters next counts for the frame
//!   (`repeated_routine`). The evidence reported is how many frames it enclosed
//!   every write in, how many times it was called per frame, and how many of
//!   the run's APU writes it enclosed.
//! - **init** is the routine that encloses every APU write made outside a
//!   `play` call, if there is one: that is the code that silences the
//!   channels and sets the engine up before the first frame plays. When the
//!   game makes no such writes from a subroutine (its reset code writes the
//!   APU inline, or not at all), no init is proposed and the NSF gets a no-op
//!   one, said so in the report: the NSF player zeroes RAM before init, which
//!   is often all the engine needed.
//!
//! These are heuristics over one run, and the report says which: the proposal
//! is what the evidence supports, with the counts to judge it by. The gate is
//! that the NSF plays the tune — `rustynes-core`'s tests and
//! `docs/audio-stems.md` describe it: the NSF's `play` calls make the same
//! APU writes, call for call, as the game's.
//!
//! # What can be ripped
//!
//! The program image is the cartridge's PRG-ROM, loaded at `$8000`. That is
//! only the code the console ran when the PRG is not bank-switched: mapper 0
//! (NROM) and mapper 3 (CNROM, whose banking is CHR only), up to 32 KiB, a
//! 16 KiB image mirrored to fill `$8000-$FFFF` as the board does. A
//! bank-switched board would need the NSF's own 4 KiB bank registers set to
//! the layout the driver runs under, which this does not infer;
//! [`build_nsf`] refuses it with that reason rather than write a file that
//! does not play. It refuses a driver that runs from RAM for the same
//! reason: the code is not in the image (the game copied it there), and the
//! NSF player clears RAM before `init`.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};

use crate::stack_follow::{StackFollower, StackStep};
use crate::{Nes, Region};

/// The CPU registers a write in this range is an APU register write for the
/// purposes of ripping: `$4000-$4013`, `$4015`, `$4017`.
#[must_use]
pub const fn is_apu_register(addr: u16) -> bool {
    matches!(addr, 0x4000..=0x4013 | 0x4015 | 0x4017)
}

/// How a routine on the shadow call stack was entered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    /// A `JSR` to the target.
    Jsr,
    /// The NMI, which entered its vector's target.
    Nmi,
    /// An IRQ or `BRK`, which entered its vector's target.
    Irq,
}

/// One entry of the shadow call stack, kept for the whole run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    /// How it was entered.
    pub kind: CallKind,
    /// The routine's address.
    pub target: u16,
    /// The frame it was entered in (`Nes::frame`).
    pub frame: u64,
}

/// One APU register write and the calls it happened under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApuWrite {
    /// The frame it happened in.
    pub frame: u64,
    /// The register.
    pub addr: u16,
    /// The byte.
    pub value: u8,
    /// The instruction that wrote it.
    pub pc: u16,
    /// The call chain, outermost first, as indices into [`Tracer::calls`].
    pub chain: Vec<u32>,
}

/// A running trace over one [`Nes`].
pub struct Tracer {
    /// The live shadow stack: (index into `calls`, stack pointer before entry,
    /// on [`StackFollower::sp`]'s scale).
    stack: Vec<(u32, i32)>,
    /// The stack pointer followed across its wrap: `S` is eight bits, so a
    /// program whose stack sits low in page 1 pushes from `$0100` to `$01FF`,
    /// where `S` grows although the stack got deeper. This goes on falling.
    sp: StackFollower,
    calls: Vec<Call>,
    writes: Vec<ApuWrite>,
    frames: u64,
}

/// The most instructions [`Tracer::run_frame`] steps before giving up on a
/// frame (a jammed or interrupt-less program): about five NTSC frames of
/// two-cycle instructions.
const MAX_STEPS_PER_FRAME: u32 = 80_000;

impl Tracer {
    /// Start tracing: turns the console's access log on.
    pub fn new(nes: &mut Nes) -> Self {
        nes.set_access_logging(true);
        nes.bus_mut().clear_accesses();
        Self {
            stack: Vec::new(),
            sp: StackFollower::new(nes.cpu().s),
            calls: Vec::new(),
            writes: Vec::new(),
            frames: 0,
        }
    }

    /// Every call entered so far.
    #[must_use]
    pub fn calls(&self) -> &[Call] {
        &self.calls
    }

    /// Every APU write so far.
    #[must_use]
    pub fn writes(&self) -> &[ApuWrite] {
        &self.writes
    }

    /// Frames traced so far.
    #[must_use]
    pub const fn frames(&self) -> u64 {
        self.frames
    }

    fn vector(nes: &mut Nes, at: u16) -> u16 {
        u16::from(nes.cpu_bus_peek(at)) | (u16::from(nes.cpu_bus_peek(at + 1)) << 8)
    }

    /// Step one instruction and record what it did.
    pub fn step(&mut self, nes: &mut Nes) {
        let pc = nes.cpu().pc;
        let (s_before, a_before, x) = (nes.cpu().s, nes.cpu().a, nes.cpu().x);
        let opcode = nes.cpu_bus_peek(pc);
        let jsr_target = (opcode == 0x20).then(|| {
            u16::from(nes.cpu_bus_peek(pc.wrapping_add(1)))
                | (u16::from(nes.cpu_bus_peek(pc.wrapping_add(2))) << 8)
        });
        let frame = nes.frame();
        nes.step_instruction();

        // The writes the instruction made belong to the context it ran in:
        // the stack as it was before this step's own call or return.
        for a in nes.accesses() {
            if a.write && is_apu_register(a.addr) {
                self.writes.push(ApuWrite {
                    frame,
                    addr: a.addr,
                    value: a.value,
                    pc,
                    chain: self.stack.iter().map(|&(i, _)| i).collect(),
                });
            }
        }
        nes.bus_mut().clear_accesses();

        let pc_after = nes.cpu().pc;
        let s_after = nes.cpu().s;
        // The CPU services an interrupt as a step of its own (the seven-cycle
        // sequence, no instruction), so on such a step the opcode at `pc` was
        // NOT executed: it is the instruction the interrupt returns to, and a
        // `JSR` there must not be taken for a call. An interrupt step pushed
        // exactly three bytes (P and the return address) and landed on a
        // vector's target, which tells it apart from the two lookalikes: a
        // jump onto a handler (it pushes nothing, or two bytes for `JSR`) and
        // code that falls through onto the address a vector names (nothing).
        // `BRK` makes the same push onto the IRQ vector and is recorded as
        // the IRQ entry it is.
        let pushed_three = s_before.wrapping_sub(s_after) == 3;
        let entered = if !pushed_three {
            None
        } else if pc_after == Self::vector(nes, 0xFFFA) {
            Some(CallKind::Nmi)
        } else if pc_after == Self::vector(nes, 0xFFFE) {
            Some(CallKind::Irq)
        } else {
            None
        };
        let called = if entered.is_none() { jsr_target } else { None };

        // Follow `S` across its wrap. On an interrupt step the opcode at `pc`
        // did not run.
        let sp_before = self.sp.sp();
        self.sp.step(
            StackStep {
                opcode,
                interrupt: entered.is_some(),
                s: (s_before, s_after),
                a: (a_before, nes.cpu().a),
                x,
            },
            // A call begins to run with its return address pushed, and an interrupt
            // handler with P as well.
            self.stack.last().map(|&(call, before)| {
                let jsr = self.calls[call as usize].kind == CallKind::Jsr;
                before - if jsr { 2 } else { 3 }
            }),
        );

        // Pop every call the stack pointer has climbed back past.
        if entered.is_none() {
            while let Some(&(_, sp_entry)) = self.stack.last() {
                if self.sp.sp() >= sp_entry {
                    self.stack.pop();
                } else {
                    break;
                }
            }
        }
        if let Some(target) = called {
            self.push(CallKind::Jsr, target, frame, sp_before);
        } else if let Some(kind) = entered {
            self.push(kind, pc_after, frame, sp_before);
        }
    }

    fn push(&mut self, kind: CallKind, target: u16, frame: u64, sp_entry: i32) {
        // A program that never returns from its calls (a reset routine that
        // JSRs into a main loop, a handler that resets the stack) would grow
        // the shadow stack forever; past the 6502's own 128 return addresses
        // the oldest entries are dropped, as the hardware stack would wrap.
        if self.stack.len() >= 128 {
            self.stack.remove(0);
        }
        let idx = u32::try_from(self.calls.len()).unwrap_or(u32::MAX);
        self.calls.push(Call {
            kind,
            target,
            frame,
        });
        self.stack.push((idx, sp_entry));
    }

    /// Step until the console's frame counter advances (one frame), or a cap
    /// of steps is reached. Returns `false` when the cap was hit or the CPU
    /// jammed.
    pub fn run_frame(&mut self, nes: &mut Nes) -> bool {
        let start = nes.frame();
        for _ in 0..MAX_STEPS_PER_FRAME {
            if nes.is_jammed() {
                return false;
            }
            self.step(nes);
            if nes.frame() != start {
                self.frames += 1;
                return true;
            }
        }
        false
    }

    /// The writes each call to `target` made (directly or in routines it
    /// called), in call order: one list per call, each `(register, byte)`.
    /// A call that wrote nothing is an empty list.
    #[must_use]
    pub fn writes_per_call(&self, target: u16) -> Vec<Vec<(u16, u8)>> {
        let mut out: Vec<Vec<(u16, u8)>> = Vec::new();
        let mut index: Vec<Option<usize>> = vec![None; self.calls.len()];
        for (i, c) in self.calls.iter().enumerate() {
            if c.target == target && c.kind == CallKind::Jsr {
                index[i] = Some(out.len());
                out.push(Vec::new());
            }
        }
        for w in &self.writes {
            // The innermost enclosing call to `target` owns the write.
            if let Some(slot) = w
                .chain
                .iter()
                .rev()
                .find_map(|&c| index.get(c as usize).copied().flatten())
            {
                out[slot].push((w.addr, w.value));
            }
        }
        out
    }
}

/// What the trace says about the `play` routine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayEvidence {
    /// The proposed address.
    pub addr: u16,
    /// Frames that made at least one APU write.
    pub frames_with_writes: u64,
    /// Of those, frames in which this routine enclosed every write.
    pub frames_enclosed: u64,
    /// Frames in which it was called.
    pub frames_called: u64,
    /// The most common number of calls per frame it was called in.
    pub calls_per_frame: u32,
    /// The run's APU writes it enclosed.
    pub writes_enclosed: u64,
    /// Every APU write of the run.
    pub writes_total: u64,
}

/// What the trace says about the `init` routine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitEvidence {
    /// A routine encloses every APU write made outside `play`.
    Routine {
        /// Its address.
        addr: u16,
        /// The writes it enclosed.
        writes: u64,
        /// How many times it was called in the run.
        calls: u64,
    },
    /// No routine does (the reset code writes the APU inline, or never
    /// outside play); the NSF gets a no-op init.
    None {
        /// APU writes made outside `play`.
        writes_outside_play: u64,
    },
}

/// The proposal [`propose`] makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    /// The `play` routine.
    pub play: PlayEvidence,
    /// The `init` routine, or why there is none.
    pub init: InitEvidence,
}

/// Why no proposal could be made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RipError {
    /// The run made no APU writes at all.
    #[error("the run made no APU register writes; nothing to rip")]
    NoWrites,
    /// The writes are not inside any subroutine (the driver runs inline in an
    /// interrupt handler or the main loop), so there is no `play` to call.
    #[error(
        "the APU writes are not inside a subroutine (the driver runs inline, \
         in an interrupt handler or the main loop), so there is no play routine to call"
    )]
    NoSubroutine,
    /// The cartridge's PRG is bank-switched, or too large, for a flat image.
    #[error("{0}")]
    Unsupported(String),
}

/// The common prefix of several call chains.
fn common_prefix<'a>(mut chains: impl Iterator<Item = &'a [u32]>) -> Vec<u32> {
    let Some(first) = chains.next() else {
        return Vec::new();
    };
    let mut prefix = first.to_vec();
    for c in chains {
        let n = prefix.iter().zip(c).take_while(|(a, b)| a == b).count();
        prefix.truncate(n);
    }
    prefix
}

/// The routine that encloses every one of `chains` between several of its calls
/// (a driver the game calls twice a frame for double tempo), when no single call
/// does: below `depth`, the part they share, every chain enters the same routine.
///
/// A helper that writes one channel has the same shape (an inline driver that
/// calls "load a channel" four times), and proposing it as `play` would make an
/// NSF that plays nothing. What tells them apart is what one call does: a driver
/// writes several channels, so some call must have written registers of at least
/// two. A one-channel driver is refused with the helpers, as before v3.7.6.
///
/// That question reads the whole trace, so `drivers` keeps the answer for each
/// routine from one frame to the next.
fn repeated_routine(
    t: &Tracer,
    chains: &[&[u32]],
    depth: usize,
    drivers: &mut BTreeMap<u16, bool>,
) -> Option<u16> {
    let target = |c: &[u32]| {
        c.get(depth)
            .map(|&i| t.calls[i as usize])
            .filter(|k| k.kind == CallKind::Jsr)
            .map(|k| k.target)
    };
    let routine = target(chains.first()?)?;
    if !chains.iter().all(|c| target(c) == Some(routine)) {
        return None;
    }
    (*drivers
        .entry(routine)
        .or_insert_with(|| writes_two_channels(t, routine)))
    .then_some(routine)
}

/// [`repeated_routine`] for the init: of the routines in ROM that every one of `chains`
/// enters below `depth`, the outermost that sets the engine up. That is two channels in
/// some call, as a driver's, or (v3.8.3) nothing but `$4015` and `$4017`: turning the
/// channels on is all that some do, and a helper that loads one channel does not. An
/// interrupt on the way is none, but what it calls may be.
fn repeated_init(t: &Tracer, chains: &[&[u32]], depth: usize) -> Option<u16> {
    let deepest = chains.iter().map(|c| c.len()).min()?;
    (depth..deepest)
        .map_while(|at| {
            let entered = |c: &[u32]| {
                let call = t.calls[c[at] as usize];
                (call.kind, call.target)
            };
            let first = entered(chains[0]);
            chains.iter().all(|c| entered(c) == first).then_some(first)
        })
        .filter(|&(kind, routine)| kind == CallKind::Jsr && routine >= 0x8000)
        .map(|(_, routine)| routine)
        .find(|&routine| {
            let mut its = t.writes.iter().filter(|w| {
                w.chain.iter().any(|&c| {
                    let call = t.calls[c as usize];
                    call.kind == CallKind::Jsr && call.target == routine
                })
            });
            its.all(|w| matches!(w.addr, 0x4015 | 0x4017)) || writes_two_channels(t, routine)
        })
}

/// Whether some one call of `routine` wrote registers of two channels or more.
fn writes_two_channels(t: &Tracer, routine: u16) -> bool {
    // The channels each call wrote, as bits: pulse 1, pulse 2, triangle, noise,
    // DMC. `$4015` and `$4017` belong to none.
    let mut channels: BTreeMap<u32, u8> = BTreeMap::new();
    for w in &t.writes {
        let bit = match w.addr {
            // Between the triangle's and the noise's registers: no register.
            0x4009 | 0x400D => continue,
            0x4000..=0x4013 => 1u8 << ((w.addr - 0x4000) / 4),
            _ => continue,
        };
        for &c in w.chain.iter().filter(|&&c| {
            let k = t.calls[c as usize];
            k.kind == CallKind::Jsr && k.target == routine
        }) {
            let bits = channels.entry(c).or_default();
            *bits |= bit;
            if bits.count_ones() >= 2 {
                return true;
            }
        }
    }
    false
}

/// The routine that encloses every APU write of a frame in the most frames,
/// and in how many. Of several (an NMI body that calls the driver encloses
/// the same writes as the driver does), the innermost: the deepest position
/// on the stack any of them was seen at.
///
/// The writes are recorded in order, so a frame's lie together (v3.8.3: the whole run was
/// gone through again for each frame).
fn pick_play(t: &Tracer) -> Result<(u16, u64), RipError> {
    let mut enclosed: Vec<(u16, u64)> = Vec::new(); // (target, frames)
    let mut depth: Vec<(u16, usize)> = Vec::new(); // deepest position seen
    let mut drivers = BTreeMap::new(); // see `repeated_routine`
    let mut recurring = BTreeMap::new(); // `recurs`, per routine
    for frame in t.writes.chunk_by(|a, b| a.frame == b.frame) {
        let chains: Vec<&[u32]> = frame.iter().map(|w| w.chain.as_slice()).collect();
        let mut prefix = common_prefix(chains.iter().copied());
        // Only where no single call encloses the frame: below one that does, a
        // repeated routine is one of its helpers.
        if !prefix
            .iter()
            .any(|&c| t.calls[c as usize].kind == CallKind::Jsr)
            && repeated_routine(t, &chains, prefix.len(), &mut drivers)
                .is_some_and(|r| *recurring.entry(r).or_insert_with(|| recurs(t, r)))
        {
            prefix.push(chains[0][prefix.len()]);
        }
        let mut seen: Vec<u16> = Vec::new();
        for (pos, &ci) in prefix.iter().enumerate() {
            let c = t.calls[ci as usize];
            if c.kind != CallKind::Jsr || seen.contains(&c.target) {
                continue;
            }
            seen.push(c.target);
            match enclosed.iter_mut().find(|(a, _)| *a == c.target) {
                Some((_, n)) => *n += 1,
                None => enclosed.push((c.target, 1)),
            }
            match depth.iter_mut().find(|(a, _)| *a == c.target) {
                Some((_, d)) => *d = (*d).max(pos),
                None => depth.push((c.target, pos)),
            }
        }
    }
    // A routine that is called in most frames and holds the writes of more than one is a
    // driver that seldom has something to write; setup that ran in more frames than that
    // does not outvote it (v3.8.4). One frame is not enough: any routine of the main loop
    // may have held one.
    if enclosed.iter().any(|&(a, n)| n >= 2 && recurs(t, a)) {
        enclosed.retain(|&(a, n)| n >= 2 && recurs(t, a));
    }
    let best = enclosed
        .iter()
        .map(|&(_, n)| n)
        .max()
        .ok_or(RipError::NoSubroutine)?;
    let play = enclosed
        .iter()
        .filter(|&&(_, n)| n == best)
        .map(|&(a, _)| a)
        .max_by_key(|a| depth.iter().find(|(d, _)| d == a).map_or(0, |&(_, p)| p))
        .ok_or(RipError::NoSubroutine)?;
    Ok((play, best))
}

/// Whether `routine` was called in at least half of the traced frames, as a
/// driver is. Setup that calls an init several times in a frame is not.
fn recurs(t: &Tracer, routine: u16) -> bool {
    cadence(t, routine).0 * 2 >= t.frames
}

/// How many frames `play` was called in, and the most common number of
/// calls in such a frame (the smaller on a tie).
fn cadence(t: &Tracer, play: u16) -> (u64, u32) {
    let mut per_frame: Vec<(u64, u32)> = Vec::new();
    for c in t
        .calls
        .iter()
        .filter(|c| c.kind == CallKind::Jsr && c.target == play)
    {
        // The calls are recorded in order too.
        match per_frame.last_mut() {
            Some((f, n)) if *f == c.frame => *n += 1,
            _ => per_frame.push((c.frame, 1)),
        }
    }
    let mut counts: Vec<(u32, u64)> = Vec::new();
    for &(_, n) in &per_frame {
        match counts.iter_mut().find(|(k, _)| *k == n) {
            Some((_, m)) => *m += 1,
            None => counts.push((n, 1)),
        }
    }
    let calls_per_frame = counts
        .iter()
        .max_by_key(|&&(k, m)| (m, core::cmp::Reverse(k)))
        .map_or(0, |&(k, _)| k);
    (per_frame.len() as u64, calls_per_frame)
}

/// The innermost subroutine enclosing every write in `outside` (the writes
/// made outside `play`), if one does; failing that, one that encloses them
/// between several calls (the engine set up again for a second song).
///
/// Only one in ROM: the NSF is made of the ROM, so one in RAM would end the rip, where
/// the ROM routine that calls it, or the no-op init, may still do. (v3.8.3: that held for
/// the routine called several times alone.)
fn pick_init(t: &Tracer, outside: &[&ApuWrite]) -> InitEvidence {
    let none = InitEvidence::None {
        writes_outside_play: outside.len() as u64,
    };
    if outside.is_empty() {
        return none;
    }
    let chains: Vec<&[u32]> = outside.iter().map(|w| w.chain.as_slice()).collect();
    let prefix = common_prefix(chains.iter().copied());
    prefix
        .iter()
        .rev()
        .map(|&c| t.calls[c as usize])
        .find(|c| c.kind == CallKind::Jsr && c.target >= 0x8000)
        .map(|c| c.target)
        .or_else(|| repeated_init(t, &chains, prefix.len()))
        .map_or(none, |addr| InitEvidence::Routine {
            addr,
            writes: outside.len() as u64,
            calls: t
                .calls
                .iter()
                .filter(|k| k.kind == CallKind::Jsr && k.target == addr)
                .count() as u64,
        })
}

/// Propose `init` and `play` from a finished trace.
///
/// # Errors
///
/// [`RipError::NoWrites`] or [`RipError::NoSubroutine`].
pub fn propose(t: &Tracer) -> Result<Proposal, RipError> {
    if t.writes.is_empty() {
        return Err(RipError::NoWrites);
    }
    // The frames with writes, in order (the writes are recorded in order).
    let mut frames: Vec<u64> = t.writes.iter().map(|w| w.frame).collect();
    frames.dedup();
    let (play, frames_enclosed) = pick_play(t)?;
    let (frames_called, calls_per_frame) = cadence(t, play);
    let inside_play = |w: &ApuWrite| {
        w.chain.iter().any(|&c| {
            t.calls[c as usize].kind == CallKind::Jsr && t.calls[c as usize].target == play
        })
    };
    let outside: Vec<&ApuWrite> = t.writes.iter().filter(|w| !inside_play(w)).collect();
    Ok(Proposal {
        play: PlayEvidence {
            addr: play,
            frames_with_writes: frames.len() as u64,
            frames_enclosed,
            frames_called,
            calls_per_frame,
            writes_enclosed: (t.writes.len() - outside.len()) as u64,
            writes_total: t.writes.len() as u64,
        },
        init: pick_init(t, &outside),
    })
}

/// NSF header length.
const HEADER: usize = 0x80;

/// The metadata strings an NSF carries (32 bytes each, NUL-padded; longer
/// text is cut at a character boundary).
#[derive(Clone, Debug, Default)]
pub struct NsfInfo {
    /// Song / game name.
    pub name: String,
    /// Artist.
    pub artist: String,
    /// Copyright.
    pub copyright: String,
}

fn put_str(out: &mut [u8], s: &str) {
    // 31 bytes of text, at least one NUL.
    let mut end = s.len().min(31);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    out[..end].copy_from_slice(&s.as_bytes()[..end]);
}

/// Write an NSF (version 1, one song) that drives `proposal` over the
/// cartridge `rom`'s PRG.
///
/// When the proposal has no init routine, the init address is a `$60` (RTS)
/// byte found in the image, so init returns at once; the returned
/// [`NoOpInit`] says where. `region` sets the file's timing byte and speed word.
///
/// # Errors
///
/// [`RipError::Unsupported`] for a board this cannot image (see the module
/// docs), or an image with no `RTS` byte to use as a no-op init.
pub fn build_nsf(
    rom: &[u8],
    proposal: &Proposal,
    region: Region,
    info: &NsfInfo,
) -> Result<(Vec<u8>, Option<NoOpInit>), RipError> {
    let header = rustynes_mappers::parse_header(rom)
        .map_err(|e| RipError::Unsupported(format!("the ROM header does not parse: {e}")))?;
    let mapper = header.mapper_id;
    if !matches!(mapper, 0 | 3) {
        return Err(RipError::Unsupported(format!(
            "mapper {mapper} bank-switches its PRG; ripping needs the NSF bank layout \
             the driver runs under, which is not inferred (mappers 0 and 3 only)"
        )));
    }
    let prg_len = header.prg_size;
    let start = 16 + if header.has_trainer { 512 } else { 0 };
    let prg = rom
        .get(start..start + prg_len)
        .ok_or_else(|| RipError::Unsupported("the PRG-ROM is truncated".into()))?;
    let image: Vec<u8> = match prg_len {
        0x4000 => prg.iter().chain(prg).copied().collect(),
        0x8000 => prg.to_vec(),
        n => {
            return Err(RipError::Unsupported(format!(
                "a {n}-byte PRG-ROM is neither 16 nor 32 KiB"
            )));
        }
    };

    // The image is the ROM at $8000. A driver the game copied into RAM
    // (some engines run from $0000-$07FF or cartridge RAM) is not in it, and
    // the NSF player clears RAM before init, so its play would call zeroes.
    let in_image = |a: u16| a >= 0x8000;
    if !in_image(proposal.play.addr) {
        return Err(RipError::Unsupported(format!(
            "play ${:04X} runs from RAM, which the NSF player clears before init; \
             the driver is not in the ROM image",
            proposal.play.addr
        )));
    }
    if let InitEvidence::Routine { addr, .. } = proposal.init
        && !in_image(addr)
    {
        return Err(RipError::Unsupported(format!(
            "init ${addr:04X} runs from RAM, which the NSF player clears before init"
        )));
    }
    let (init, noop) = match proposal.init {
        InitEvidence::Routine { addr, .. } => (addr, None),
        InitEvidence::None { .. } => {
            let at = image
                .iter()
                .position(|&b| b == 0x60)
                .ok_or_else(|| RipError::Unsupported("no RTS byte for a no-op init".into()))?;
            let addr = 0x8000 + u16::try_from(at).unwrap_or(0);
            (addr, Some(NoOpInit { addr }))
        }
    };

    let mut out = vec![0u8; HEADER];
    out[..5].copy_from_slice(b"NESM\x1A");
    out[0x05] = 1; // version
    out[0x06] = 1; // songs
    out[0x07] = 1; // starting song
    out[0x08..0x0A].copy_from_slice(&0x8000u16.to_le_bytes());
    out[0x0A..0x0C].copy_from_slice(&init.to_le_bytes());
    out[0x0C..0x0E].copy_from_slice(&proposal.play.addr.to_le_bytes());
    put_str(&mut out[0x0E..0x2E], &info.name);
    put_str(&mut out[0x2E..0x4E], &info.artist);
    put_str(&mut out[0x4E..0x6E], &info.copyright);
    // Play speed in microseconds per call: the hardware frame (nesdev's
    // 16639 NTSC, 19997 PAL), the rate a once-per-frame driver runs at. A
    // driver the trace saw called more than once a frame
    // (`PlayEvidence::calls_per_frame`) is still filed at the frame rate,
    // and the report says so: a faster divider would change the tempo of
    // a driver that counts its own ticks.
    out[0x6E..0x70].copy_from_slice(&16_639u16.to_le_bytes());
    // $70-$77 bank registers: all zero, no bank switching.
    out[0x78..0x7A].copy_from_slice(&19_997u16.to_le_bytes());
    out[0x7A] = u8::from(matches!(region, Region::Pal));
    out[0x7B] = 0; // no expansion chips on mappers 0 and 3
    out.extend_from_slice(&image);
    Ok((out, noop))
}

/// Where [`build_nsf`] pointed a no-op init.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoOpInit {
    /// The `RTS` byte's address.
    pub addr: u16,
}

/// The routines of [`example_music_rom`]'s program, for the tests and docs
/// that drive it.
pub mod example {
    /// `INIT` (reset calls it with A = 0).
    pub const INIT: u16 = 0xC045;
    /// `PLAY`, the driver.
    pub const PLAY: u16 = 0xC059;
    /// `BODY`, the NMI's per-frame work, which calls `PLAY`.
    pub const BODY: u16 = 0xC02E;
    /// The NMI handler.
    pub const NMI: u16 = 0xC020;
    /// The main loop the reset code falls into (`JSR IDLE; JMP LOOP`), which
    /// is also the IRQ vector's target.
    pub const LOOP: u16 = 0xC019;
}

/// A homebrew NROM with a tiny music driver, written for the ripper's tests
/// and docs.
///
/// No commercial code: the program is this function, assembled at `$C000`
/// of a 16 KiB image, so the board also shows it at `$8000`.
///
/// Reset calls `INIT` (A = song, ignored), which turns the channels on and
/// zeroes the driver's two RAM bytes, waits two vblanks (the PPU ignores
/// `$2000` until it has warmed up), enables the vblank NMI and spins. The NMI
/// handler saves the registers and calls `BODY`, the game's per-frame work,
/// which starts an OAM DMA (`$4014`), strobes the controller (`$4016`) and
/// calls `PLAY`; the main loop calls an empty `IDLE` routine forever, so the
/// NMI often arrives just as a `JSR` is next. Every eighth call `PLAY` steps an eight-note scale on pulse 1
/// and, through a nested `TRI` routine, on the triangle. So a trace of it has
/// a driver that is not the NMI handler, an enclosing routine that is not the
/// driver, a nested routine inside it, two non-APU writes in `$4000-$4017`,
/// and reset code that falls through onto the address the IRQ vector names.
/// The addresses are in [`example`].
pub fn example_music_rom() -> Vec<u8> {
    let code: &[u8] = &[
        // RESET: $C000
        0x78, // $C000 SEI
        0xD8, // $C001 CLD
        0xA2, 0xFF, // $C002 LDX #$FF
        0x9A, // $C004 TXS
        0xA9, 0x00, // $C005 LDA #$00
        0x20, 0x45, 0xC0, // $C007 JSR INIT
        // VW1: $C00A
        0x2C, 0x02, 0x20, // $C00A BIT $2002
        0x10, 0xFB, // $C00D BPL VW1
        // VW2: $C00F
        0x2C, 0x02, 0x20, // $C00F BIT $2002
        0x10, 0xFB, // $C012 BPL VW2
        0xA9, 0x80, // $C014 LDA #$80
        0x8D, 0x00, 0x20, // $C016 STA $2000
        // LOOP: $C019
        0x20, 0x1F, 0xC0, // $C019 JSR IDLE
        0x4C, 0x19, 0xC0, // $C01C JMP LOOP
        // IDLE: $C01F
        0x60, // $C01F RTS
        // NMI: $C020
        0x48, // $C020 PHA
        0x8A, // $C021 TXA
        0x48, // $C022 PHA
        0x98, // $C023 TYA
        0x48, // $C024 PHA
        0x20, 0x2E, 0xC0, // $C025 JSR BODY
        0x68, // $C028 PLA
        0xA8, // $C029 TAY
        0x68, // $C02A PLA
        0xAA, // $C02B TAX
        0x68, // $C02C PLA
        0x40, // $C02D RTI
        // BODY: $C02E
        0xA9, 0x02, // $C02E LDA #$02
        0x8D, 0x14, 0x40, // $C030 STA $4014
        0x20, 0x3A, 0xC0, // $C033 JSR JOY
        0x20, 0x59, 0xC0, // $C036 JSR PLAY
        0x60, // $C039 RTS
        // JOY: $C03A
        0xA9, 0x01, // $C03A LDA #$01
        0x8D, 0x16, 0x40, // $C03C STA $4016
        0xA9, 0x00, // $C03F LDA #$00
        0x8D, 0x16, 0x40, // $C041 STA $4016
        0x60, // $C044 RTS
        // INIT: $C045
        0xA9, 0x0F, // $C045 LDA #$0F
        0x8D, 0x15, 0x40, // $C047 STA $4015
        0xA9, 0x30, // $C04A LDA #$30
        0x8D, 0x04, 0x40, // $C04C STA $4004
        0x8D, 0x0C, 0x40, // $C04F STA $400C
        0xA9, 0x00, // $C052 LDA #$00
        0x85, 0x00, // $C054 STA $00
        0x85, 0x01, // $C056 STA $01
        0x60, // $C058 RTS
        // PLAY: $C059
        0xC6, 0x01, // $C059 DEC $01
        0x10, 0x20, // $C05B BPL DONE
        0xA9, 0x07, // $C05D LDA #$07
        0x85, 0x01, // $C05F STA $01
        0xA6, 0x00, // $C061 LDX $00
        0xA9, 0xBF, // $C063 LDA #$BF
        0x8D, 0x00, 0x40, // $C065 STA $4000
        0xBD, 0x8F, 0xC0, // $C068 LDA LO,X
        0x8D, 0x02, 0x40, // $C06B STA $4002
        0xBD, 0x97, 0xC0, // $C06E LDA HI,X
        0x8D, 0x03, 0x40, // $C071 STA $4003
        0x20, 0x7E, 0xC0, // $C074 JSR TRI
        0xE8, // $C077 INX
        0x8A, // $C078 TXA
        0x29, 0x07, // $C079 AND #$07
        0x85, 0x00, // $C07B STA $00
        // DONE: $C07D
        0x60, // $C07D RTS
        // TRI: $C07E
        0xA9, 0xC0, // $C07E LDA #$C0
        0x8D, 0x08, 0x40, // $C080 STA $4008
        0xBD, 0x8F, 0xC0, // $C083 LDA LO,X
        0x8D, 0x0A, 0x40, // $C086 STA $400A
        0xA9, 0x08, // $C089 LDA #$08
        0x8D, 0x0B, 0x40, // $C08B STA $400B
        0x60, // $C08E RTS
        // LO: $C08F
        0xFD, 0xE2, 0xC9, 0xBD, 0xA9, 0x96, 0x86, 0x7E, // $C08F .db
        // HI: $C097
        0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, 0x08, // $C097 .db
    ];
    let mut prg = vec![0u8; 0x4000];
    prg[..code.len()].copy_from_slice(code);
    // Vectors: NMI, RESET, IRQ. The IRQ is never enabled, and its vector
    // names the spin loop on purpose: the reset code falls through onto that
    // address, which the tracer must not take for an interrupt entry.
    prg[0x3FFA..0x3FFC].copy_from_slice(&example::NMI.to_le_bytes());
    prg[0x3FFC..0x3FFE].copy_from_slice(&0xC000u16.to_le_bytes());
    prg[0x3FFE..0x4000].copy_from_slice(&example::LOOP.to_le_bytes());
    let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    rom.extend_from_slice(&prg);
    rom.extend(core::iter::repeat_n(0u8, 0x2000));
    rom
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::example::{BODY, INIT, NMI, PLAY};

    fn music_rom() -> Vec<u8> {
        example_music_rom()
    }

    fn trace(nes: &mut Nes, frames: u32) -> Tracer {
        let mut t = Tracer::new(nes);
        for _ in 0..frames {
            assert!(t.run_frame(nes), "a frame completes");
        }
        t
    }

    #[test]
    fn the_driver_and_its_init_are_found() {
        let mut nes = Nes::from_rom(&music_rom()).expect("loads");
        let t = trace(&mut nes, 120);
        let p = propose(&t).expect("a proposal");
        assert_eq!(p.play.addr, PLAY, "play, not the enclosing {BODY:04X}");
        assert_eq!(p.play.calls_per_frame, 1);
        assert!(p.play.frames_with_writes >= 14, "{p:?}");
        assert_eq!(
            p.play.frames_enclosed,
            p.play.frames_with_writes - 1,
            "{p:?}"
        );
        assert_eq!(
            p.init,
            InitEvidence::Routine {
                addr: INIT,
                writes: 3,
                calls: 1
            }
        );
        // The shadow stack saw only what the program did: one NMI per frame
        // and never an IRQ (the reset code falls through onto the address
        // the IRQ vector names, which is not an interrupt).
        assert!(
            t.calls().iter().all(|c| c.kind != CallKind::Irq),
            "no IRQ was taken"
        );
        let nmis = t.calls().iter().filter(|c| c.kind == CallKind::Nmi).count();
        assert!((115..=119).contains(&nmis), "{nmis} NMIs in 120 frames");
        // The OAM DMA and controller strobe were not taken for APU writes.
        assert!(
            t.writes()
                .iter()
                .all(|w| w.addr != 0x4014 && w.addr != 0x4016)
        );
    }

    #[test]
    fn the_ripped_nsf_plays_the_same_tune() {
        let rom = music_rom();
        let mut nes = Nes::from_rom(&rom).expect("loads");
        let game = trace(&mut nes, 200);
        let proposal = propose(&game).expect("a proposal");
        let (nsf, noop) =
            build_nsf(&rom, &proposal, nes.region(), &NsfInfo::default()).expect("an NSF");
        assert_eq!(noop, None);
        assert_eq!(&nsf[..5], b"NESM\x1A");
        assert_eq!(nsf.len(), 0x80 + 0x8000, "a 16 KiB PRG fills $8000-$FFFF");

        // Play it in the NSF player and trace that run the same way.
        let mut player = Nes::from_nsf(&nsf).expect("the NSF parses");
        let played = trace(&mut player, 200);
        let replay = propose(&played).expect("the NSF's own run has a driver");
        assert_eq!(replay.play.addr, PLAY, "the player calls the proposed play");

        // Call for call, the NSF's play makes the game's APU writes.
        let ours = game.writes_per_call(PLAY);
        let theirs = played.writes_per_call(PLAY);
        let n = ours.len().min(theirs.len());
        assert!(n >= 150, "{n} play calls compared");
        assert_eq!(ours[..n], theirs[..n], "the same tune");
        let notes = ours[..n].iter().filter(|c| !c.is_empty()).count();
        assert!(notes >= 18, "{notes} calls played a note");

        // And the player is audible.
        let audio = player.drain_audio();
        let peak = audio.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        assert!(peak > 0.05, "peak {peak}");
    }

    #[test]
    fn a_driver_in_ram_is_refused() {
        // A play routine at $0300: code the game copied to RAM, which the
        // ROM image does not hold and the NSF player clears.
        let t = synthetic(
            &[(CallKind::Nmi, NMI), (CallKind::Jsr, 0x0300)],
            &[(1, &[0, 1])],
        );
        let p = propose(&t).expect("a proposal");
        assert_eq!(p.play.addr, 0x0300);
        let e = build_nsf(&music_rom(), &p, Region::Ntsc, &NsfInfo::default()).unwrap_err();
        assert!(
            matches!(e, RipError::Unsupported(ref m) if m.contains("runs from RAM")),
            "{e}"
        );
        let t = synthetic(
            &[
                (CallKind::Jsr, 0x6000),
                (CallKind::Nmi, NMI),
                (CallKind::Jsr, PLAY),
            ],
            &[(0, &[0]), (1, &[1, 2])],
        );
        let mut p = propose(&t).expect("a proposal");
        // Not proposed, and refused all the same.
        assert!(matches!(p.init, InitEvidence::None { .. }));
        p.init = InitEvidence::Routine {
            addr: 0x6000,
            writes: 1,
            calls: 1,
        };
        let e = build_nsf(&music_rom(), &p, Region::Ntsc, &NsfInfo::default()).unwrap_err();
        assert!(
            matches!(e, RipError::Unsupported(ref m) if m.contains("init $6000")),
            "{e}"
        );
    }

    #[test]
    fn a_bank_switched_board_is_refused() {
        let mut rom = music_rom();
        rom[6] = 0x20; // mapper 2 (UxROM)
        let mut nes = Nes::from_rom(&music_rom()).expect("loads");
        let p = propose(&trace(&mut nes, 30)).expect("a proposal");
        let e = build_nsf(&rom, &p, Region::Ntsc, &NsfInfo::default()).unwrap_err();
        assert!(
            matches!(e, RipError::Unsupported(ref m) if m.contains("mapper 2")),
            "{e}"
        );
    }

    fn synthetic(calls: &[(CallKind, u16)], writes: &[(u64, &[u32])]) -> Tracer {
        Tracer {
            stack: Vec::new(),
            sp: StackFollower::new(0xFD),
            calls: calls
                .iter()
                .map(|&(kind, target)| Call {
                    kind,
                    target,
                    frame: 0,
                })
                .collect(),
            writes: writes
                .iter()
                .map(|&(frame, chain)| ApuWrite {
                    frame,
                    addr: 0x4000,
                    value: 0,
                    pc: 0,
                    chain: chain.to_vec(),
                })
                .collect(),
            frames: 2,
        }
    }

    #[test]
    fn an_inline_driver_has_no_play_routine() {
        // Writes straight from the NMI handler: no subroutine encloses them.
        let t = synthetic(
            &[(CallKind::Nmi, NMI), (CallKind::Nmi, NMI)],
            &[(1, &[0]), (2, &[1])],
        );
        assert_eq!(propose(&t), Err(RipError::NoSubroutine));
        assert_eq!(propose(&synthetic(&[], &[])), Err(RipError::NoWrites));
    }

    /// [`synthetic`] with the register each write went to.
    fn synthetic_at(calls: &[(CallKind, u16)], writes: &[(u64, &[u32], u16)]) -> Tracer {
        let chains: Vec<_> = writes.iter().map(|&(f, c, _)| (f, c)).collect();
        let mut t = synthetic(calls, &chains);
        for (w, &(_, _, addr)) in t.writes.iter_mut().zip(writes) {
            w.addr = addr;
        }
        t
    }

    /// `T-DAP-REVIEW-631`: a driver the NMI handler calls twice a frame. Each
    /// call is an entry of its own, so no one call encloses the frame.
    #[test]
    fn a_driver_called_twice_a_frame_is_play() {
        use CallKind::{Jsr, Nmi};
        let t = synthetic_at(
            &[
                (Nmi, NMI),
                (Jsr, PLAY),
                (Jsr, PLAY),
                (Nmi, NMI),
                (Jsr, PLAY),
                (Jsr, PLAY),
            ],
            &[
                (1, &[0, 1], 0x4000),
                (1, &[0, 1], 0x4004),
                (1, &[0, 2], 0x4008),
                (2, &[3, 4], 0x4000),
                (2, &[3, 5], 0x400C),
            ],
        );
        let p = propose(&t).expect("a proposal");
        assert_eq!(p.play.addr, PLAY);
        assert_eq!((p.play.frames_enclosed, p.play.frames_with_writes), (2, 2));
        assert_eq!((p.play.writes_enclosed, p.play.writes_total), (5, 5));
    }

    /// The two lookalikes stay as they were: a driver that writes each channel
    /// through a helper is the driver, not the helper, and an inline driver
    /// with such a helper has no play routine.
    #[test]
    fn a_channel_helper_is_not_play() {
        use CallKind::{Jsr, Nmi};
        const HELPER: u16 = 0xC200;
        let t = synthetic_at(
            &[(Nmi, NMI), (Jsr, PLAY), (Jsr, HELPER), (Jsr, HELPER)],
            &[(1, &[0, 1, 2], 0x4000), (1, &[0, 1, 3], 0x4004)],
        );
        assert_eq!(propose(&t).expect("a proposal").play.addr, PLAY);
        // Even a helper that writes two channels a call: one call of the
        // driver encloses it all.
        let t = synthetic_at(
            &[(Nmi, NMI), (Jsr, PLAY), (Jsr, HELPER), (Jsr, HELPER)],
            &[
                (1, &[0, 1, 2], 0x4000),
                (1, &[0, 1, 2], 0x4004),
                (1, &[0, 1, 3], 0x4008),
            ],
        );
        assert_eq!(propose(&t).expect("a proposal").play.addr, PLAY);
        let t = synthetic_at(
            &[(Nmi, NMI), (Jsr, HELPER), (Jsr, HELPER)],
            &[(1, &[0, 1], 0x4000), (1, &[0, 2], 0x4004)],
        );
        assert_eq!(propose(&t), Err(RipError::NoSubroutine));
    }

    /// `$4009` and `$400D` sit between the channels' registers and do nothing,
    /// so a helper that writes one channel and one of them is still a helper.
    #[test]
    fn an_unused_address_is_not_a_second_channel() {
        use CallKind::{Jsr, Nmi};
        const HELPER: u16 = 0xC200;
        let play = |second| {
            propose(&synthetic_at(
                &[(Nmi, NMI), (Jsr, HELPER), (Jsr, HELPER)],
                &[
                    (1, &[0, 1], 0x4000),
                    (1, &[0, 1], second),
                    (1, &[0, 2], 0x4000),
                ],
            ))
            .map(|p| p.play.addr)
        };
        for unused in [0x4009, 0x400D] {
            assert_eq!(play(unused), Err(RipError::NoSubroutine), "${unused:04X}");
        }
        for used in [0x4008, 0x400A, 0x400C, 0x400E] {
            assert_eq!(play(used), Ok(HELPER), "${used:04X}");
        }
    }

    /// Setup that calls the init twice in a frame, in two frames, against a
    /// driver that runs every frame and writes in one: calls that stop after
    /// the setup do not make a driver.
    #[test]
    fn a_repeated_init_does_not_outvote_the_driver() {
        use CallKind::{Jsr, Nmi};
        let mut calls = vec![(Jsr, INIT); 4];
        calls.extend([(Nmi, NMI), (Jsr, PLAY)].repeat(8));
        let mut t = synthetic_at(
            &calls,
            &[
                (0, &[0], 0x4000),
                (0, &[0], 0x4004),
                (0, &[1], 0x4000),
                (1, &[2], 0x4000),
                (1, &[3], 0x4000),
                (9, &[18, 19], 0x4000),
            ],
        );
        for (i, c) in t.calls.iter_mut().enumerate() {
            c.frame = (i / 2) as u64;
        }
        t.frames = 10;
        assert_eq!(propose(&t).expect("a proposal").play.addr, PLAY);
    }

    /// The same with one call in each of the first three frames, and a driver that has
    /// something to write in two (v3.8.4).
    #[test]
    fn an_init_over_several_frames_does_not_outvote_the_driver() {
        use CallKind::{Jsr, Nmi};
        let mut calls = vec![(Jsr, INIT); 3];
        calls.extend([(Nmi, NMI), (Jsr, PLAY)].repeat(7));
        let mut t = synthetic_at(
            &calls,
            &[
                (0, &[0], 0x4000),
                (1, &[1], 0x4000),
                (2, &[2], 0x4000),
                (4, &[5, 6], 0x4000),
                (8, &[13, 14], 0x4000),
            ],
        );
        for (i, c) in t.calls.iter_mut().enumerate() {
            c.frame = if i < 3 { i } else { 3 + (i - 3) / 2 } as u64;
        }
        t.frames = 10;
        let p = propose(&t).expect("a proposal");
        assert_eq!(p.play.addr, PLAY);
        // A capture in which nothing recurs still has a proposal: what held most frames.
        for c in &mut t.calls {
            c.frame = 0;
        }
        assert_eq!(propose(&t).expect("a proposal").play.addr, INIT);
    }

    /// An init that runs twice (two songs in the run) is still the init.
    #[test]
    fn an_init_called_twice_is_init() {
        use CallKind::{Jsr, Nmi};
        let t = synthetic_at(
            &[(Jsr, INIT), (Jsr, INIT), (Nmi, NMI), (Jsr, PLAY)],
            &[
                (0, &[0], 0x4000),
                (0, &[0], 0x4004),
                (5, &[1], 0x4000),
                (6, &[2, 3], 0x4000),
                (7, &[2, 3], 0x4000),
                (8, &[2, 3], 0x4000),
            ],
        );
        let p = propose(&t).expect("a proposal");
        assert_eq!(p.play.addr, PLAY);
        assert_eq!(
            p.init,
            InitEvidence::Routine {
                addr: INIT,
                writes: 3,
                calls: 2
            }
        );
    }

    /// A repeated setup helper in RAM is not proposed: an NSF's init must be in
    /// the file, and the no-op init may work where an unusable one cannot.
    #[test]
    fn a_repeated_init_in_ram_leaves_the_no_op() {
        use CallKind::{Jsr, Nmi};
        const HELPER: u16 = 0x0300;
        let t = synthetic_at(
            &[(Jsr, HELPER), (Jsr, HELPER), (Nmi, NMI), (Jsr, PLAY)],
            &[
                (0, &[0], 0x4000),
                (0, &[0], 0x4004),
                (5, &[1], 0x4000),
                (6, &[2, 3], 0x4000),
                (7, &[2, 3], 0x4000),
                (8, &[2, 3], 0x4000),
            ],
        );
        let p = propose(&t).expect("a proposal");
        assert_eq!(p.play.addr, PLAY);
        assert_eq!(
            p.init,
            InitEvidence::None {
                writes_outside_play: 3
            }
        );
    }

    /// v3.8.3 (`T-DEBUG-REVIEW-774`) — the init is a routine in ROM: one that only turns
    /// the channels on, called for each song; the one that calls a helper in RAM, whose
    /// writes that encloses; and one that is reached through a helper in RAM. A helper
    /// that loads one channel at a time is still none.
    #[test]
    fn the_init_is_looked_for_in_rom() {
        use CallKind::{Jsr, Nmi};
        const HELPER: u16 = 0x0300;
        const OUTER: u16 = 0x9000;
        let init = |setup: &[(CallKind, u16)], writes: &[(&[u32], u16)]| {
            let mut calls = setup.to_vec();
            calls.extend([(Nmi, NMI), (Jsr, PLAY)]);
            let last = u32::try_from(calls.len()).unwrap() - 1;
            let play = [last - 1, last];
            let mut all: Vec<(u64, &[u32], u16)> =
                writes.iter().map(|&(c, addr)| (0, c, addr)).collect();
            all.extend((1..5).map(|f| (f, &play[..], 0x4000)));
            match propose(&synthetic_at(&calls, &all)).unwrap().init {
                InitEvidence::Routine { addr, .. } => Some(addr),
                InitEvidence::None { .. } => None,
            }
        };
        let twice = [(Jsr, INIT), (Jsr, INIT)];
        assert_eq!(init(&twice, &[(&[0], 0x4015), (&[1], 0x4015)]), Some(INIT));
        assert_eq!(init(&twice, &[(&[0], 0x4000), (&[1], 0x4004)]), None);
        assert_eq!(
            init(
                &[(Jsr, INIT), (Jsr, HELPER)],
                &[(&[0, 1], 0x4000), (&[0, 1], 0x4004)]
            ),
            Some(INIT)
        );
        assert_eq!(init(&[(Jsr, HELPER)], &[(&[0], 0x4000)]), None);
        // Within one that sets nothing up, and that the driver calls too.
        let calls = [
            (Jsr, OUTER),
            (Jsr, INIT),
            (Jsr, OUTER),
            (Jsr, INIT),
            (Jsr, PLAY),
            (Jsr, OUTER),
        ];
        let writes: [(&[u32], u16); 3] = [(&[0, 1], 0x4015), (&[2, 3], 0x4015), (&[4, 5], 0x4000)];
        assert_eq!(init(&calls, &writes), Some(INIT));
        assert_eq!(
            init(
                &[(Jsr, HELPER), (Jsr, INIT), (Jsr, HELPER), (Jsr, INIT)],
                &[(&[0, 1], 0x4015), (&[2, 3], 0x4015)]
            ),
            Some(INIT)
        );
        // Within an interrupt, which is no routine of its own but is on the way in each.
        let calls = [(Nmi, NMI), (Jsr, INIT), (Nmi, NMI), (Jsr, INIT)];
        assert_eq!(
            init(&calls, &[(&[0, 1], 0x4015), (&[2, 3], 0x4015)]),
            Some(INIT)
        );
        // Below two that are not the same there is nothing they share.
        let calls = [(Jsr, OUTER), (Jsr, INIT), (Jsr, 0x9100), (Jsr, INIT)];
        assert_eq!(init(&calls, &[(&[0, 1], 0x4015), (&[2, 3], 0x4015)]), None);
    }

    /// `T-DAP-REVIEW-631`: a program whose stack pointer starts low enough to
    /// wrap inside the driver. The helper's write keeps its whole call chain,
    /// and the chain empties once everything has returned.
    #[test]
    fn call_chains_survive_the_stack_wrap() {
        for s in [0xFFu8, 0x04, 0x02, 0x01, 0x00] {
            let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
            rom[..6].copy_from_slice(b"NES\x1a\x01\x01");
            #[rustfmt::skip]
            let code = [
                0xA2, s, 0x9A,          // C000 LDX #s / TXS
                0x20, 0x10, 0xC0,       // C003 JSR $C010
                0x8D, 0x01, 0x40,       // C006 STA $4001
                0x4C, 0x09, 0xC0,       // C009 JMP $C009
                0xEA, 0xEA, 0xEA, 0xEA,
                0x20, 0x20, 0xC0,       // C010 JSR $C020
                0x8D, 0x02, 0x40,       // C013 STA $4002
                0x60,                   // C016 RTS
                0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA,
                0x48, 0x8D, 0x00, 0x40, // C020 PHA / STA $4000
                0x68, 0x60,             // C024 PLA / RTS
            ];
            rom[16..16 + code.len()].copy_from_slice(&code);
            rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0xC0]);
            let mut nes = Nes::from_rom(&rom).expect("loads");
            let t = trace(&mut nes, 1);
            let chains: Vec<(u16, Vec<u16>)> = t
                .writes()
                .iter()
                .map(|w| {
                    let chain = w.chain.iter().map(|&c| t.calls()[c as usize].target);
                    (w.addr, chain.collect())
                })
                .collect();
            assert_eq!(
                chains,
                [
                    (0x4000, vec![0xC010, 0xC020]),
                    (0x4002, vec![0xC010]),
                    (0x4001, vec![]),
                ],
                "S = {s:02X}"
            );
        }
    }

    /// `TXS` after the wrap: loading the value the stack started from abandons
    /// every call, and loading one saved before the wrap goes back to it.
    #[test]
    fn txs_after_the_wrap_finds_its_way_back() {
        #[rustfmt::skip]
        let code = [
            0xA2, 0x04, 0x9A,       // C000 LDX #4 / TXS
            0x20, 0x10, 0xC0,       // C003 JSR $C010
            0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA,
            0xBA, 0x86, 0x10,       // C010 TSX / STX $10      (S = $02)
            0x20, 0x20, 0xC0,       // C013 JSR $C020
            0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA,
            0x48, 0x48, 0x48,       // C020 PHA x3             (S = $FD)
            0x8D, 0x00, 0x40,       // C023 STA $4000
            0xA6, 0x10, 0x9A,       // C026 LDX $10 / TXS      (S = $02)
            0x8D, 0x01, 0x40,       // C029 STA $4001
            0x20, 0x30, 0xC0,       // C02C JSR $C030
            0xEA,
            0x48, 0x48, 0x48,       // C030 PHA x3             (S = $FD)
            0xA2, 0x04, 0x9A,       // C033 LDX #4 / TXS
            0x8D, 0x02, 0x40,       // C036 STA $4002
            0x4C, 0x39, 0xC0,       // C039 JMP $C039
        ];
        let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
        rom[..6].copy_from_slice(b"NES\x1a\x01\x01");
        rom[16..16 + code.len()].copy_from_slice(&code);
        rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        let mut nes = Nes::from_rom(&rom).expect("loads");
        let t = trace(&mut nes, 1);
        let chains: Vec<(u16, Vec<u16>)> = t
            .writes()
            .iter()
            .map(|w| {
                let chain = w.chain.iter().map(|&c| t.calls()[c as usize].target);
                (w.addr, chain.collect())
            })
            .collect();
        assert_eq!(
            chains,
            [
                (0x4000, vec![0xC010, 0xC020]),
                (0x4001, vec![0xC010]),
                (0x4002, vec![]),
            ]
        );
    }

    /// `T-NSFRIP-TXS-RESERVE`: a routine that reserves stack space across `$00` with
    /// `TSX` / `DEX` / `TXS` is still running, though `S` reads `$FE`. The same `S`
    /// from a constant is a stack set up afresh, with every call abandoned.
    #[test]
    fn stack_space_reserved_across_the_wrap_keeps_the_call() {
        let reserve = [0xBAu8, 0xCA, 0xCA, 0xCA, 0xCA, 0x9A]; // TSX / DEX x4 / TXS
        let reset = [0xBAu8, 0xA2, 0xFE, 0x9A, 0xEA, 0xEA]; // TSX / LDX #$FE / TXS
        for (load, depth) in [(reserve, 1), (reset, 0)] {
            #[rustfmt::skip]
            let mut code = vec![
                0xA2, 0x04, 0x9A,       // C000 LDX #4 / TXS
                0x20, 0x10, 0xC0,       // C003 JSR $C010
                0x8D, 0x02, 0x40,       // C006 STA $4002
                0x4C, 0x09, 0xC0,       // C009 JMP $C009
                0xEA, 0xEA, 0xEA, 0xEA,
            ];
            code.extend(load); //          C010                    (S = $02 to $FE)
            #[rustfmt::skip]
            code.extend([
                0x8D, 0x00, 0x40,       // C016 STA $4000
                0xBA, 0xE8, 0xE8, 0xE8, 0xE8, 0x9A, // C019 the space given back
                0x60,                   // C01F RTS
            ]);
            let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
            rom[..6].copy_from_slice(b"NES\x1a\x01\x01");
            rom[16..16 + code.len()].copy_from_slice(&code);
            rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0xC0]);
            let mut nes = Nes::from_rom(&rom).expect("loads");
            let t = trace(&mut nes, 1);
            let depths: Vec<(u16, usize)> =
                t.writes().iter().map(|w| (w.addr, w.chain.len())).collect();
            assert_eq!(depths[..2], [(0x4000, depth), (0x4002, 0)]);
        }
    }

    /// A routine that takes 150 bytes with `SBC` and gives them back with `ADC` is
    /// still running in between and has returned afterwards, with and without the wrap.
    #[test]
    fn a_large_reservation_is_given_back() {
        for s in [0xF0u8, 0x20] {
            #[rustfmt::skip]
            let code = [
                0xA2, s, 0x9A,          // C000 LDX #s / TXS
                0x20, 0x10, 0xC0,       // C003 JSR $C010
                0x8D, 0x02, 0x40,       // C006 STA $4002
                0x4C, 0x09, 0xC0,       // C009 JMP $C009
                0xEA, 0xEA, 0xEA, 0xEA,
                0xBA, 0x8A, 0x38, 0xE9, 150, 0xAA, 0x9A, // C010 S - 150
                0x8D, 0x00, 0x40,       // C017 STA $4000
                0xBA, 0x8A, 0x18, 0x69, 150, 0xAA, 0x9A, // C01A S + 150
                0x8D, 0x01, 0x40,       // C021 STA $4001
                0x60,                   // C024 RTS
            ];
            let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
            rom[..6].copy_from_slice(b"NES\x1a\x01\x01");
            rom[16..16 + code.len()].copy_from_slice(&code);
            rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0xC0]);
            let mut nes = Nes::from_rom(&rom).expect("loads");
            let t = trace(&mut nes, 1);
            let depths: Vec<(u16, usize)> =
                t.writes().iter().map(|w| (w.addr, w.chain.len())).collect();
            assert_eq!(
                depths[..3],
                [(0x4000, 1), (0x4001, 1), (0x4002, 0)],
                "S = {s:02X}"
            );
        }
    }

    /// A routine that pushes four bytes and gives them back with `SBC #$FC` has
    /// returned after its `RTS`, and an interrupt handler that does has after its
    /// `RTI`: the writes that follow belong to nobody.
    #[test]
    fn a_return_closes_the_call_after_a_negative_sbc() {
        let give_back = [0xBAu8, 0x8A, 0x38, 0xE9, 0xFC, 0xAA, 0x9A];
        for by_irq in [false, true] {
            let mut code = vec![0xA2, 0xFD, 0x9A]; // C000 LDX #$FD / TXS
            if by_irq {
                code.extend([0x00, 0xEA, 0xEA]); // C003 BRK, back at C005
            } else {
                code.extend([0x20, 0x10, 0xC0]); // C003 JSR $C010
            }
            #[rustfmt::skip]
            code.extend([
                0x8D, 0x02, 0x40,       // C006 STA $4002
                0x4C, 0x09, 0xC0,       // C009 JMP $C009
                0xEA, 0xEA, 0xEA, 0xEA,
                0x48, 0x48, 0x48, 0x48, // C010 PHA x4
                0x8D, 0x00, 0x40,       // C014 STA $4000
            ]);
            code.extend(give_back); //     C017
            code.push(if by_irq { 0x40 } else { 0x60 });
            let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
            rom[..6].copy_from_slice(b"NES\x1a\x01\x01");
            rom[16..16 + code.len()].copy_from_slice(&code);
            rom[16 + 0x3FFC..16 + 0x4000].copy_from_slice(&[0x00, 0xC0, 0x10, 0xC0]);
            let mut nes = Nes::from_rom(&rom).expect("loads");
            let t = trace(&mut nes, 1);
            let depths: Vec<(u16, usize)> =
                t.writes().iter().map(|w| (w.addr, w.chain.len())).collect();
            assert_eq!(depths, [(0x4000, 1), (0x4002, 0)], "by interrupt: {by_irq}");
        }
    }

    /// Loading a saved `S` goes back to where it was saved, however much was
    /// pushed since. More than half a page makes another place nearer.
    #[test]
    fn txs_goes_back_to_where_tsx_saved() {
        for pushes in [5u8, 129] {
            #[rustfmt::skip]
            let code = [
                0xA2, 0x04, 0x9A,       // C000 LDX #4 / TXS
                0x20, 0x10, 0xC0,       // C003 JSR $C010
                0x8D, 0x02, 0x40,       // C006 STA $4002
                0x4C, 0x09, 0xC0,       // C009 JMP $C009
                0xEA, 0xEA, 0xEA, 0xEA,
                0xBA, 0x86, 0x10,       // C010 TSX / STX $10      (S = $02)
                0x20, 0x16, 0xC0,       // C013 JSR $C016
                0xA2, pushes,           // C016 LDX #pushes        (S = $00)
                0x48, 0xCA, 0xD0, 0xFC, // C018 PHA / DEX / BNE
                0x8D, 0x00, 0x40,       // C01C STA $4000
                0xA6, 0x10, 0x9A,       // C01F LDX $10 / TXS
                0x8D, 0x01, 0x40,       // C022 STA $4001
                0x60,                   // C025 RTS                to $C006
            ];
            let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
            rom[..6].copy_from_slice(b"NES\x1a\x01\x01");
            rom[16..16 + code.len()].copy_from_slice(&code);
            rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0xC0]);
            let mut nes = Nes::from_rom(&rom).expect("loads");
            let t = trace(&mut nes, 1);
            let depths: Vec<(u16, usize)> =
                t.writes().iter().map(|w| (w.addr, w.chain.len())).collect();
            assert_eq!(
                depths,
                [(0x4000, 2), (0x4001, 1), (0x4002, 0)],
                "{pushes} pushes"
            );
        }
    }

    /// A place that `TSX` read before the program set its stack up again is not
    /// on the new stack, though it has the same low byte.
    #[test]
    fn a_new_stack_forgets_where_tsx_read() {
        #[rustfmt::skip]
        let code = [
            0xA2, 0xFE, 0x9A, 0xBA,       // C000 LDX #$FE / TXS / TSX
            0xA2, 0x04, 0x9A,             // C004 LDX #4 / TXS
            0x20, 0x10, 0xC0,             // C007 JSR $C010
            0x4C, 0x0A, 0xC0,             // C00A JMP $C00A
            0xEA, 0xEA, 0xEA,
            0x20, 0x13, 0xC0,             // C010 JSR $C013          (S = $02)
            0x48, 0x48, 0x48, 0x48, 0x48, // C013 PHA, five times    (S = $00)
            0xA2, 0xFE, 0x9A,             // C018 LDX #$FE / TXS     (S = $FB)
            0x8D, 0x00, 0x40,             // C01B STA $4000
            0x4C, 0x1E, 0xC0,             // C01E JMP $C01E
        ];
        let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
        rom[..6].copy_from_slice(b"NES\x1a\x01\x01");
        rom[16..16 + code.len()].copy_from_slice(&code);
        rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        let mut nes = Nes::from_rom(&rom).expect("loads");
        let t = trace(&mut nes, 1);
        let depths: Vec<(u16, usize)> =
            t.writes().iter().map(|w| (w.addr, w.chain.len())).collect();
        assert_eq!(depths, [(0x4000, 2)]);
    }

    /// A stack that started at `$FF`, ran all the way round and is then reset:
    /// the place nearest to `$FF` is two bytes away, and is not the start.
    #[test]
    fn a_reset_after_a_full_turn_of_the_stack_abandons_every_call() {
        #[rustfmt::skip]
        let code = [
            0xA2, 0xFF, 0x9A,       // C000 LDX #$FF / TXS
            0x20, 0x06, 0xC0,       // C003 JSR $C006
            0xA2, 0x00,             // C006 LDX #0
            0x48, 0xCA, 0xD0, 0xFC, // C008 PHA / DEX / BNE (256 times)
            0x8D, 0x00, 0x40,       // C00C STA $4000
            0xA2, 0xFF, 0x9A,       // C00F LDX #$FF / TXS
            0x8D, 0x01, 0x40,       // C012 STA $4001
            0x4C, 0x15, 0xC0,       // C015 JMP $C015
        ];
        let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
        rom[..6].copy_from_slice(b"NES\x1a\x01\x01");
        rom[16..16 + code.len()].copy_from_slice(&code);
        rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        let mut nes = Nes::from_rom(&rom).expect("loads");
        let t = trace(&mut nes, 1);
        let depths: Vec<(u16, usize)> =
            t.writes().iter().map(|w| (w.addr, w.chain.len())).collect();
        assert_eq!(depths, [(0x4000, 1), (0x4001, 0)]);
    }

    #[test]
    fn reset_code_that_writes_inline_gets_a_no_op_init() {
        // One write with an empty chain (the reset code itself), then the
        // driver's writes under NMI -> JSR play.
        let t = synthetic(
            &[(CallKind::Nmi, NMI), (CallKind::Jsr, PLAY)],
            &[(0, &[]), (1, &[0, 1])],
        );
        let p = propose(&t).expect("a proposal");
        assert_eq!(p.play.addr, PLAY);
        assert_eq!(
            p.init,
            InitEvidence::None {
                writes_outside_play: 1
            }
        );
        let (nsf, noop) =
            build_nsf(&music_rom(), &p, Region::Ntsc, &NsfInfo::default()).expect("an NSF");
        let at = noop.expect("a no-op init").addr;
        assert_eq!(u16::from_le_bytes([nsf[0x0A], nsf[0x0B]]), at);
        assert_eq!(nsf[0x80 + usize::from(at - 0x8000)], 0x60, "init is an RTS");
    }

    #[test]
    fn init_is_the_innermost_routine_enclosing_the_setup_writes() {
        // Reset code calls a setup routine, which calls the engine's init:
        // both enclose the writes made outside play; the innermost is init.
        let t = synthetic(
            &[
                (CallKind::Jsr, 0xC100),
                (CallKind::Jsr, INIT),
                (CallKind::Nmi, NMI),
                (CallKind::Jsr, PLAY),
            ],
            &[(0, &[0, 1]), (0, &[0, 1]), (1, &[2, 3])],
        );
        let p = propose(&t).expect("a proposal");
        assert_eq!(p.play.addr, PLAY);
        assert_eq!(
            p.init,
            InitEvidence::Routine {
                addr: INIT,
                writes: 2,
                calls: 1
            }
        );
    }

    #[test]
    fn the_header_carries_the_metadata_cut_to_31_bytes() {
        let t = synthetic(&[(CallKind::Jsr, PLAY)], &[(1, &[0])]);
        let p = propose(&t).expect("a proposal");
        let info = NsfInfo {
            name: "x".repeat(40),
            artist: "Ä".repeat(20),
            copyright: String::from("2026 test"),
        };
        let (nsf, _) = build_nsf(&music_rom(), &p, Region::Pal, &info).expect("an NSF");
        assert_eq!(&nsf[0x0E..0x0E + 31], "x".repeat(31).as_bytes());
        assert_eq!(nsf[0x0E + 31], 0, "NUL-terminated");
        // 'Ä' is two bytes: 15 fit in 31, the 16th would split.
        assert_eq!(&nsf[0x2E..0x2E + 30], "Ä".repeat(15).as_bytes());
        assert_eq!(nsf[0x2E + 30], 0);
        assert_eq!(&nsf[0x4E..0x4E + 9], b"2026 test");
        assert_eq!(nsf[0x7A], 1, "PAL");
        assert_eq!(u16::from_le_bytes([nsf[0x6E], nsf[0x6F]]), 16_639);
        assert_eq!(u16::from_le_bytes([nsf[0x78], nsf[0x79]]), 19_997);
    }
}
