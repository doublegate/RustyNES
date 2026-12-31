//! What a test-ROM run ended as, and the check that a ROM speaks blargg's
//! `$6000` protocol at all.
//!
//! Until v3.8.3 the `$6000` runners returned the raw status byte and looked for
//! the wrong signature (the ASCII letters `DEB` instead of the bytes
//! `$DE $B0 $61`). A run that recognised nothing therefore ended as "whatever
//! `$6000` holds", which is `0` for a ROM that never writes there, and `0` is
//! blargg's code for a pass. Forty-odd tests could not fail. An [`Outcome`] has
//! no such value: a run without a verdict is a different variant, so a caller
//! cannot read it as a pass by comparing a number.

/// How a run on the `$6000` protocol ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The ROM wrote its signature and then a final result code. `0` is a pass;
    /// see [`Outcome::PASS`].
    Finished(u8),
    /// The signature appeared, but no result that stood behind it: the ROM was
    /// still running (`$80`), still asking for a reset (`$81`), or had lost the
    /// signature again when the budget ran out.
    TimedOut,
    /// The CPU executed a JAM opcode before the ROM gave a result. A code that
    /// had not stood long enough to be a result is none: the 0 of a RAM clear is
    /// at `$6000` a moment before the signature goes, and a stop in that moment
    /// would keep it there for ever.
    Jammed,
    /// The budget ran out and the signature `$DE $B0 $61` never appeared.
    NeverStarted,
    /// The ROM's program shows no store to `$6000` ([`stores_to_6000`]), so it
    /// cannot report there. It was not run: it needs one of the runners that read the screen.
    NotThisProtocol,
}

impl Outcome {
    /// The one outcome that is a pass.
    pub const PASS: Self = Self::Finished(0);

    /// The ROM's own failure code, or `None` for a pass and for every run that
    /// ended without a verdict. A test that expects a ROM to FAIL must ask for
    /// this: "not a pass" is also true of a ROM that never ran.
    #[must_use]
    pub const fn failure_code(self) -> Option<u8> {
        match self {
            Self::Finished(code) if code != 0 => Some(code),
            _ => None,
        }
    }
}

/// The bytes blargg's shell writes to `$6001-$6003` once `$6000` holds a
/// meaningful status.
///
/// It writes `$80` to `$6000` first and these last. The status means something
/// only WHILE they are there: PRG-RAM that is switched off, banked out or cleared
/// reads as 0, and 0 is the code for a pass.
pub const SIGNATURE: [u8; 3] = [0xDE, 0xB0, 0x61];

/// What the runner has to do after [`Protocol::observe`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Go on running the machine.
    Run,
    /// Press Reset, then go on.
    PressReset,
    /// The run is over.
    Done(Outcome),
}

/// The `$6000` protocol, for a runner that shows it `$6000-$6003` again and again.
///
/// Both runners use this one, each with its own clock: the full machine counts
/// frames, the CPU-only bus counts CPU cycles.
#[derive(Debug)]
pub struct Protocol {
    /// Ticks between the look that found the ROM's request for a reset (`$81`) and
    /// the reset. The protocol asks for at least 100 ms.
    reset_delay: u64,
    /// Ticks for which a result must stand. A ROM ends in an endless loop, so its
    /// result stays; the 0 that a RAM clear leaves at `$6000` just before it
    /// reaches the signature does not.
    settle: u64,
    started: bool,
    resets: u32,
    asked_at: Option<u64>,
    /// The `$81` from before a reset is still there. Work RAM survives a reset,
    /// so it is not a second request until the ROM has written something else.
    stale_request: bool,
    result: Option<(u8, u64)>,
}

impl Protocol {
    /// Guard against an endless reset loop (the reset ROMs ask at most twice).
    const MAX_RESETS: u32 = 8;

    /// See the fields for `reset_delay` and `settle`.
    pub const fn new(reset_delay: u64, settle: u64) -> Self {
        Self {
            reset_delay,
            settle,
            started: false,
            resets: 0,
            asked_at: None,
            stale_request: false,
            result: None,
        }
    }

    /// Look at the machine at time `now`: at `$6000-$6003`, and at whether the CPU
    /// has jammed since the last look.
    ///
    /// A jam comes first. A reset ends it, so a runner that pressed Reset before it
    /// asked lost a jam that came just before the reset was due (until v3.8.4).
    pub fn look(&mut self, now: u64, status: [u8; 4], jammed: bool) -> Step {
        if jammed {
            return Step::Done(Outcome::Jammed);
        }
        self.observe(now, status)
    }

    fn observe(&mut self, now: u64, [status, signature @ ..]: [u8; 4]) -> Step {
        if signature != SIGNATURE {
            self.asked_at = None;
            self.result = None;
            return Step::Run;
        }
        self.started = true;
        if status != 0x81 {
            self.stale_request = false;
            self.asked_at = None;
        }
        match status {
            0x80 | 0x81 => self.result = None,
            code if self.result.is_some_and(|(c, _)| c == code) => {}
            code => self.result = Some((code, now)),
        }
        if let Some((code, since)) = self.result {
            return if now.saturating_sub(since) >= self.settle {
                Step::Done(Outcome::Finished(code))
            } else {
                Step::Run
            };
        }
        if status == 0x81
            && !self.stale_request
            && now.saturating_sub(*self.asked_at.get_or_insert(now)) >= self.reset_delay
        {
            if self.resets == Self::MAX_RESETS {
                return Step::Done(Outcome::TimedOut);
            }
            self.resets += 1;
            self.asked_at = None;
            self.stale_request = true;
            return Step::PressReset;
        }
        Step::Run
    }

    /// The outcome when the budget has run out.
    pub const fn out_of_time(&self) -> Outcome {
        if self.started {
            Outcome::TimedOut
        } else {
            Outcome::NeverStarted
        }
    }
}

/// Whether the ROM's program can be seen to store to `$6000`.
///
/// True for `STA`, `STX` or `STY` `$6000`, and for an indexed `STA` whose base
/// lies at most 255 below. PRG-ROM only: graphics would match by chance.
///
/// False for anything without the `NES` magic: its bytes have no program to look in.
///
/// It errs on the side of `true`: data that looks like a store passes, and the
/// signature then decides at run time. What it cannot see is a store through a
/// zero-page pointer (`STA ($nn),Y`). A ROM that reports in no other way would be
/// refused, in plain sight, as [`Outcome::NotThisProtocol`]; none of the committed
/// ROMs does, and blargg's shell stores absolutely.
#[must_use]
pub fn stores_to_6000(rom_bytes: &[u8]) -> bool {
    prg_rom(rom_bytes).is_some_and(|prg| {
        prg.windows(3).any(|w| {
            let addr = u16::from_le_bytes([w[1], w[2]]);
            match w[0] {
                0x8C..=0x8E => addr == 0x6000,
                0x99 | 0x9D => (0x5F01..=0x6000).contains(&addr),
                _ => false,
            }
        })
    })
}

/// The PRG-ROM of an iNES or NES 2.0 image; everything after the header where the
/// size is not a plain number of 16 KiB banks. `None` without the `NES` magic.
fn prg_rom(rom_bytes: &[u8]) -> Option<&[u8]> {
    let (header, rest) = rom_bytes.split_first_chunk::<16>()?;
    if !header.starts_with(b"NES\x1a") {
        return None;
    }
    let trainer = if header[6] & 0x04 == 0 { 0 } else { 512 };
    let rest = rest.get(trainer..).unwrap_or_default();
    let high = if header[7] & 0x0C == 0x08 {
        header[9] & 0x0F
    } else {
        0
    };
    if high == 0x0F {
        return Some(rest); // NES 2.0's exponent form
    }
    let len = (usize::from(high) << 8 | usize::from(header[4])) * 0x4000;
    Some(rest.get(..len).unwrap_or(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DE_B0_61: [u8; 3] = [0xDE, 0xB0, 0x61];
    const fn at(status: u8) -> [u8; 4] {
        [status, DE_B0_61[0], DE_B0_61[1], DE_B0_61[2]]
    }

    #[test]
    fn the_wait_for_a_reset_starts_again_when_the_request_goes_away() {
        let mut p = Protocol::new(6, 1);
        assert_eq!(p.observe(0, at(0x81)), Step::Run);
        assert_eq!(p.observe(5, at(0x80)), Step::Run);
        assert_eq!(p.observe(6, at(0x81)), Step::Run, "a new request");
        assert_eq!(p.observe(8, [0; 4]), Step::Run);
        assert_eq!(p.observe(12, at(0x81)), Step::Run, "and another");
        assert_eq!(p.observe(17, at(0x81)), Step::Run);
        assert_eq!(p.observe(18, at(0x81)), Step::PressReset);
    }

    #[test]
    fn an_old_request_is_not_a_new_one_even_if_ram_goes_away_in_between() {
        let mut p = Protocol::new(0, 1);
        assert_eq!(p.observe(0, at(0x81)), Step::PressReset);
        assert_eq!(p.observe(1, at(0x81)), Step::Run);
        assert_eq!(p.observe(2, [0; 4]), Step::Run);
        assert_eq!(p.observe(3, at(0x81)), Step::Run);
        assert_eq!(p.observe(4, at(0x80)), Step::Run);
        assert_eq!(p.observe(5, at(0x81)), Step::PressReset);
    }

    #[test]
    fn resets_are_counted() {
        let mut p = Protocol::new(0, 1);
        for i in 0..8 {
            assert_eq!(p.observe(i * 2, at(0x81)), Step::PressReset);
            assert_eq!(p.observe(i * 2 + 1, at(0x80)), Step::Run);
        }
        assert_eq!(p.observe(16, at(0x81)), Step::Done(Outcome::TimedOut));
    }

    #[test]
    fn a_result_must_stand() {
        let mut p = Protocol::new(6, 3);
        assert_eq!(p.observe(0, at(0)), Step::Run);
        assert_eq!(p.observe(2, [0; 4]), Step::Run, "it was a RAM clear");
        assert_eq!(p.observe(3, at(0)), Step::Run);
        assert_eq!(p.observe(5, at(2)), Step::Run, "it changed");
        assert_eq!(p.observe(8, at(2)), Step::Done(Outcome::Finished(2)));
    }

    #[test]
    fn a_clock_that_goes_back_is_no_time_at_all() {
        let mut p = Protocol::new(6, 3);
        assert_eq!(p.observe(5, at(0)), Step::Run);
        assert_eq!(p.observe(1, at(0)), Step::Run);
        assert_eq!(p.observe(5, at(0x81)), Step::Run);
        assert_eq!(p.observe(1, at(0x81)), Step::Run);
    }

    /// 16 KiB of PRG-ROM with `code` at its end, then 8 KiB of CHR-ROM with
    /// `chr` at its start.
    fn image(flags6: u8, code: &[u8], chr: &[u8]) -> Vec<u8> {
        let mut v = b"NES\x1a\x01\x01".to_vec();
        v.push(flags6);
        v.resize(16, 0);
        v.resize(v.len() + if flags6 & 4 == 0 { 0 } else { 512 }, 0);
        let end = v.len() + 0x4000;
        v.resize(end - code.len(), 0);
        v.extend(code);
        v.extend(chr);
        v.resize(end + 0x2000, 0);
        v
    }

    #[test]
    fn the_store_is_looked_for_in_the_program_only() {
        let store: &[u8] = &[0x8D, 0x00, 0x60];
        assert!(stores_to_6000(&image(0, store, &[])));
        assert!(stores_to_6000(&image(4, store, &[])), "behind a trainer");
        assert!(!stores_to_6000(&image(0, &[], store)), "CHR-ROM");
        assert!(!stores_to_6000(&image(4, &[], store)));
        let mut other = image(0, store, &[]);
        other[0] = b'X';
        assert!(!stores_to_6000(&other), "not a NES image");
        assert!(!stores_to_6000(store), "no header at all");
        // Half in PRG-ROM and half in CHR-ROM.
        assert!(!stores_to_6000(&image(0, &[0x8D], &[0x00, 0x60])));
    }

    #[test]
    fn indexed_stores_that_can_reach_6000_count() {
        for op in [0x99, 0x9D] {
            for (base, want) in [
                (0x5F00u16, false),
                (0x5F01, true),
                (0x6000, true),
                (0x6001, false),
            ] {
                let [lo, hi] = base.to_le_bytes();
                assert_eq!(
                    stores_to_6000(&image(0, &[op, lo, hi], &[])),
                    want,
                    "{base:04X}"
                );
            }
        }
        assert!(!stores_to_6000(&image(0, &[0x8D, 0x01, 0x60], &[])));
        assert!(
            !stores_to_6000(&image(0, &[0xAD, 0x00, 0x60], &[])),
            "a load"
        );
    }
}
