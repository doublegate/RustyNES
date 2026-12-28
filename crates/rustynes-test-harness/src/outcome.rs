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
    /// The signature appeared, but the ROM was still running (`$80`) or still
    /// asking for a reset (`$81`) when the budget ran out.
    TimedOut,
    /// The CPU executed a JAM opcode before the ROM gave a result.
    Jammed,
    /// The budget ran out and the signature `$DE $B0 $61` never appeared.
    NeverStarted,
    /// The ROM holds no store to `$6000`, so it cannot report there. It was not
    /// run: it needs one of the runners that read the screen.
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
/// meaningful status. It writes `$80` to `$6000` first and these last, so a
/// status read behind a complete signature is never power-on RAM.
pub const SIGNATURE: [u8; 3] = [0xDE, 0xB0, 0x61];

/// Whether the ROM image holds an absolute store (`STA`, `STX` or `STY`) to
/// `$6000`.
///
/// A plain byte search: it can be fooled into `true` by data that looks like a
/// store, which the signature check then catches at run time, but a ROM that
/// reports through blargg's shell always has the instruction, so `false` is
/// reliable for that shell.
#[must_use]
pub fn stores_to_6000(rom_bytes: &[u8]) -> bool {
    rom_bytes
        .windows(3)
        .any(|w| matches!(w, [0x8C..=0x8E, 0x00, 0x60]))
}
