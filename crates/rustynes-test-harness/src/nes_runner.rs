//! `Nes`-based blargg/PPU ROM runner.
//!
//! Same `$6000` status protocol as the Phase-1 [`crate::run_blargg_until_complete`]
//! runner, but driven through the full lockstep [`Nes`] facade so the PPU is
//! actually online.
//!
//! A test ROM reports in one of four ways, and each has its own runner. Using
//! the wrong one gives no verdict, never a pass:
//!
//! | The ROM reports | Runner |
//! |---|---|
//! | a status byte at `$6000`, behind the signature `$DE $B0 $61` | [`run_nes_blargg`] |
//! | `PASSED` / `FAILED: #n`, or `Passed` / `Failed` / `Error n`, on screen | [`run_nes_screen`] |
//! | a result code such as `$01` on screen | [`run_nes_result_code`] |
//! | values and their CRC-32 on screen, for the reader to compare | [`run_nes_screen_crc`] |
//!
//! Per `docs/testing-strategy.md` §Layer 3.

use rustynes_core::Nes;
use rustynes_core::rustynes_mappers::{
    Region, RomError, parse_header, serialize_header_preserving,
};

use crate::outcome::{Outcome, Protocol, Step, stores_to_6000};

/// How a machine is set up before its first frame. Every runner takes one, in the
/// form that ends in `_with`; the form without it runs the ROM as its header says.
#[derive(Clone, Copy)]
pub struct Setup<'a> {
    /// Run the ROM on a PAL machine, whatever its header says ([`pal_forced_copy`]).
    pal: bool,
    configure: &'a dyn Fn(&mut Nes),
}

impl<'a> Setup<'a> {
    /// As the header says, with every option at its default.
    pub const PLAIN: Setup<'static> = Setup {
        pal: false,
        configure: &|_| {},
    };
    /// [`Setup::PLAIN`] on a PAL machine.
    pub const PAL: Setup<'static> = Setup::PLAIN.pal();

    /// `configure` is applied before the first frame: an option, a chip revision.
    #[must_use]
    pub const fn with(configure: &'a dyn Fn(&mut Nes)) -> Self {
        Self {
            pal: false,
            configure,
        }
    }

    /// The same on a PAL machine.
    #[must_use]
    pub const fn pal(mut self) -> Self {
        self.pal = true;
        self
    }

    fn boot(self, rom_bytes: &[u8]) -> Result<Nes, RomError> {
        let pal = self.pal.then(|| pal_forced_copy(rom_bytes)).transpose()?;
        let mut nes = Nes::from_rom(pal.as_deref().unwrap_or(rom_bytes))?;
        (self.configure)(&mut nes);
        Ok(nes)
    }
}

/// Outcome of running a Nes-based test ROM.
#[derive(Debug)]
pub struct NesTestResult {
    /// How the run ended; a pass is [`Outcome::PASS`].
    pub outcome: Outcome,
    /// Result string from `$6004..` (terminated by 0).
    pub message: String,
    /// CPU cycles spent.
    pub cycles: u64,
    /// Number of frames rendered.
    pub frames: u64,
}

fn read_message(nes: &mut Nes) -> String {
    let mut out = String::new();
    let mut i: u16 = 4;
    while i < 0x2000 {
        let b = nes.peek(0x6000 + i);
        if b == 0 {
            break;
        }
        if b.is_ascii() && (b == b'\n' || !b.is_ascii_control()) {
            out.push(b as char);
        } else {
            out.push('.');
        }
        i += 1;
    }
    out
}

/// Run a blargg-style ROM via the lockstep [`Nes`] until either the `$6000`
/// status byte transitions to a terminal code, the ROM JAMs, or `max_frames`
/// is reached.
///
/// The status protocol: `$6000` reports `0x80` (running), `0x81` (needs
/// reset, which the runner presses), or any other byte for a final code
/// (`0x00` is pass). None of it counts until the signature `$DE $B0 $61` is at
/// `$6001-$6003`. A ROM that holds no store to `$6000` is not run at all
/// ([`Outcome::NotThisProtocol`]).
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_blargg(rom_bytes: &[u8], max_frames: u64) -> Result<NesTestResult, RomError> {
    run_nes_blargg_with(rom_bytes, max_frames, Setup::PLAIN)
}

/// [`run_nes_blargg`] on a machine set up as `setup` says.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_blargg_with(
    rom_bytes: &[u8],
    max_frames: u64,
    setup: Setup<'_>,
) -> Result<NesTestResult, RomError> {
    if !stores_to_6000(rom_bytes) {
        // Still an error for what is no image at all; `setup` is not asked for a ROM that is
        // not run.
        Nes::from_rom(rom_bytes)?;
        return Ok(NesTestResult {
            outcome: Outcome::NotThisProtocol,
            message: String::new(),
            cycles: 0,
            frames: 0,
        });
    }
    let mut nes = setup.boot(rom_bytes)?;
    let (outcome, frames) = follow_protocol(&mut nes, max_frames);
    Ok(NesTestResult {
        outcome,
        message: read_message(&mut nes),
        cycles: nes.cycle(),
        frames,
    })
}

/// Rewrite a throwaway copy of `rom_bytes` to force **PAL region** selection.
///
/// Many PAL test ROMs (the `pal_apu_tests` corpus, the older blargg PAL
/// builds) ship as plain iNES 1.0 with no NES-2.0 region byte, so
/// [`Nes::from_rom`] would default them to NTSC. The header of the *copy* says
/// PAL in NES 2.0's region field, so the core's own region-aware construction
/// path selects the PAL dividers. The ROM body is untouched, and the original
/// slice is never mutated.
///
/// The header is read and written again, not patched: bytes 8 to 15 mean
/// something else in iNES 1.0 (byte 8 is a RAM size there and the upper mapper
/// bits and the submapper in NES 2.0), so setting the NES 2.0 mark alone could
/// make another cartridge of the image. A header that is NES 2.0 already keeps
/// every other bit.
///
/// # Errors
///
/// What [`parse_header`] says of a buffer without a header, and
/// [`RomError::InvalidConfig`] for an iNES 1.0 image of any board but NROM. That
/// format does not say which RAM a board has. The mapper crate decides it by
/// board, and NES 2.0 would have to state it, so a copy could have RAM where
/// the board has a latch (mapper 22). The same goes for an arcade image (byte 7,
/// bits 0 and 1): the crate reads the console from that byte in iNES 1.0, and
/// the copy would be a home console. Such a ROM needs a NES 2.0 header of its
/// own.
fn pal_forced_copy(rom_bytes: &[u8]) -> Result<Vec<u8>, RomError> {
    let mut header = parse_header(rom_bytes)?;
    if !header.is_nes2 && (header.mapper_id != 0 || rom_bytes[7] & 0x03 != 0) {
        return Err(RomError::InvalidConfig(format!(
            "a PAL copy of an iNES 1.0 image of mapper {}, byte 7 = {:#04X}: the format does not state \
             its RAM or console as NES 2.0 has to; give the ROM a NES 2.0 header",
            header.mapper_id, rom_bytes[7]
        )));
    }
    header.is_nes2 = true;
    header.region = Region::Pal;
    let mut copy = rom_bytes.to_vec();
    if let Some((original, _)) = rom_bytes.split_first_chunk::<16>() {
        copy[..16].copy_from_slice(&serialize_header_preserving(&header, original));
    }
    Ok(copy)
}

/// Pass/fail verdict decoded from a blargg **on-screen** (PPU-reported) test
/// ROM.
///
/// The 2005-era blargg APU corpora (`blargg_apu_2005.07.30`, and the
/// PAL-calibrated `pal_apu_tests` rebuild) predate the standardized `$6000`
/// WRAM status protocol used by the newer suites (`apu_test`, `instr_test_v5`,
/// …). They are plain NROM with **no PRG-RAM**, so `$6000` is unmapped and
/// reads back `0` forever — a `$6000`-based runner therefore reports a vacuous
/// "pass" for every one of them regardless of the real outcome. These ROMs
/// instead report their verdict by rendering text to the nametable: the test
/// title on one line and `PASSED` or `FAILED: #<n>` beneath it. This verdict
/// is decoded from that on-screen text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenVerdict {
    /// The screen shows `PASSED` or `Passed`.
    Passed,
    /// The screen shows `FAILED: #<n>` or `Error <n>`, the sub-test that
    /// failed, or a bare `Failed`, which blargg's shell prints for code 1.
    Failed(u32),
    /// No terminal word appeared. Never a pass.
    Missing(NoVerdict),
}

/// Why a ROM that reports on screen gave no verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoVerdict {
    /// The budget ran out and no text ever appeared.
    NeverStarted,
    /// Text appeared, but no verdict the runner knows within the budget: the
    /// ROM hung, or it reports in another way.
    TimedOut,
    /// The CPU executed a JAM opcode first.
    Jammed,
}

/// Outcome of running an on-screen (PPU-reported) blargg test ROM.
#[derive(Debug, Clone)]
pub struct ScreenTestResult {
    /// Decoded terminal verdict.
    pub verdict: ScreenVerdict,
    /// The trimmed, newline-joined nametable text at the settling frame — the
    /// human-readable title + verdict line, surfaced in assertion messages so
    /// a failure names itself.
    pub text: String,
    /// Frames run until the verdict resolved (or the budget was exhausted).
    pub frames: u64,
}

/// Decode the visible blargg text from the two on-screen nametables into a
/// caller-owned buffer, which is [`clear`](String::clear)ed first and reused.
///
/// blargg's text engine writes tiles whose index equals the glyph's ASCII
/// code directly (CHR-RAM is uploaded with an ASCII-positioned font), so the
/// nametable byte at a cell *is* the character. Both physical nametables
/// (`vram[0x000..0x3C0]` and `vram[0x400..0x7C0]`, each a 32x30 grid) are
/// decoded and joined, since the ROM's mirroring may place the text in either
/// — non-printable tiles collapse to spaces and blank lines are dropped.
///
/// Writing into a shared `&mut String` (rather than returning a fresh one)
/// lets [`run_nes_screen`] decode every frame into ONE buffer instead of
/// allocating a new `String` per frame plus a per-row intermediate — ~100k+
/// heap allocations per run for the multi-hundred-frame ceiling. Trailing
/// whitespace is trimmed and blank rows dropped *in place* by tracking each
/// row's start offset and its last non-space byte, then truncating the buffer
/// back to that boundary — no per-row scratch `String`. Every decoded glyph is
/// ASCII (`0x20..=0x7e`), so one byte per char and the `truncate` offsets are
/// always on a char boundary. The decoded text is byte-for-byte identical to
/// the prior per-row-`trim_end` implementation.
fn decode_screen_text_into(nes: &Nes, out: &mut String) {
    out.clear();
    let vram = nes.vram();
    for base in [0x000usize, 0x400usize] {
        // A nametable is 32 cols x 30 rows of tile indices (0x3C0 bytes),
        // followed by its attribute table (skipped).
        for row in 0..30usize {
            let row_start = out.len();
            // Byte offset just past the last non-space glyph in this row; stays
            // at `row_start` for an all-blank row so it is dropped entirely.
            let mut row_end = row_start;
            for col in 0..32usize {
                let idx = base + row * 32 + col;
                let tile = vram.get(idx).copied().unwrap_or(0);
                let ch = if (0x20..0x7f).contains(&tile) {
                    tile as char
                } else {
                    ' '
                };
                out.push(ch);
                if ch != ' ' {
                    row_end = out.len();
                }
            }
            // Trim trailing spaces (and drop the row if it was all spaces) by
            // truncating back to the last non-space boundary.
            out.truncate(row_end);
            if out.len() > row_start {
                out.push('\n');
            }
        }
    }
}

/// Classify decoded on-screen text into a terminal [`ScreenVerdict`], or
/// `None` while the ROM is still running (no terminal word yet).
///
/// The 2005 ROMs print `PASSED` or `FAILED: #n`; the later shell prints
/// `Passed`, `Failed` (code 1), `Failed #n` or `Error n`. A failure without a
/// number is code 1, which is what blargg's shell means by it. Failures come
/// first, and the ones with a number before the ones without.
fn classify_screen(text: &str) -> Option<ScreenVerdict> {
    let mut failed = false;
    for line in text.lines() {
        let word = after_word(line, "FAILED").or_else(|| after_word(line, "Failed"));
        // The first `#` that has a number, then `Error n` or `Error #n`.
        let code = word
            .and_then(|rest| rest.split('#').skip(1).find_map(leading_number))
            .or_else(|| {
                // Each "Error" of the line, for the first with a number behind it.
                let mut rest = line;
                loop {
                    rest = after_word(rest, "Error")?;
                    let number = rest.trim_start();
                    let number = leading_number(number.strip_prefix('#').unwrap_or(number));
                    if number.is_some() {
                        break number;
                    }
                }
            });
        if let Some(code) = code {
            return Some(ScreenVerdict::Failed(code));
        }
        failed |= word.is_some();
    }
    if failed {
        return Some(ScreenVerdict::Failed(1));
    }
    text.lines()
        .any(|line| {
            ["PASSED", "Passed"]
                .iter()
                .any(|w| after_word(line, w).is_some())
        })
        .then_some(ScreenVerdict::Passed)
}

/// What follows `word` in `line`, where it stands as a word of its own.
fn after_word<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    line.match_indices(word).find_map(|(at, _)| {
        let (before, rest) = (&line[..at], &line[at + word.len()..]);
        let letter = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        (!letter(before.chars().next_back()) && !letter(rest.chars().next())).then_some(rest)
    })
}

/// The decimal number `s` starts with. No test has the number 0, so that is none.
fn leading_number(s: &str) -> Option<u32> {
    let digits = s.bytes().take_while(u8::is_ascii_digit);
    let n = digits.fold(0u32, |n, d| {
        n.saturating_mul(10).saturating_add(u32::from(d - b'0'))
    });
    (n != 0).then_some(n)
}

/// Frames for which the screen must not change before its text is judged.
///
/// A text engine draws a line over several frames, so an earlier look can catch
/// `Error 1` of `Error 12`. The ROMs stop after their verdict, so theirs stays.
const SETTLED_FRAMES: u32 = 4;

/// Step `nes` a frame at a time, handing the screen text to `read` whenever it
/// has stood still for [`SETTLED_FRAMES`], until `read` returns a verdict, the
/// CPU jams, or `max_frames` elapse.
///
/// Returns the verdict or why there is none, the text at that point, and the
/// frames run.
fn follow_screen<T>(
    nes: &mut Nes,
    max_frames: u64,
    read: impl Fn(&str) -> Option<T>,
) -> (Result<T, NoVerdict>, String, u64) {
    // Two buffers reused across every frame (see `decode_screen_text_into`).
    let mut text = String::new();
    let mut before = String::new();
    let mut started = false;
    let mut still = 0;
    for frame in 1..=max_frames {
        nes.run_frame();
        core::mem::swap(&mut text, &mut before);
        decode_screen_text_into(nes, &mut text);
        started |= !text.is_empty();
        still = if text == before { still + 1 } else { 0 };
        // Behind a stopped CPU the text cannot change any more.
        let jammed = nes.cpu().is_jammed();
        if (still >= SETTLED_FRAMES || jammed)
            && let Some(verdict) = read(&text)
        {
            return (Ok(verdict), text, frame);
        }
        if jammed {
            return (Err(NoVerdict::Jammed), text, frame);
        }
    }
    let why = if started {
        NoVerdict::TimedOut
    } else {
        NoVerdict::NeverStarted
    };
    (Err(why), text, max_frames)
}

/// Run a blargg **on-screen-reporting** test ROM and decode its rendered
/// `PASSED` / `FAILED: #<n>` verdict.
///
/// This is the honest oracle for the `pal_apu_tests` corpus (see
/// [`ScreenVerdict`] for why the `$6000` runners cannot be trusted on it).
///
/// It is **not** the right reader for `blargg_apu_2005.07.30`, despite that
/// corpus being the same vintage and testing the same behaviour. Those ROMs
/// never print `PASSED` or `FAILED`: their own `tests.txt` says each "reports a
/// result code on screen", and "a result code of 1 always indicates that all
/// tests were passed". Run through here every one of them returns
/// [`NoVerdict::TimedOut`] while the screen plainly reads `$01`. Use
/// [`run_nes_result_code`] for that corpus.
/// The machine is stepped a frame at a time; as soon as the nametable text has
/// stood still for a few frames and holds a terminal verdict, the run returns
/// early. If `max_frames` elapse with neither word on screen the verdict is
/// [`ScreenVerdict::Missing`] — never a silent pass.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_screen(rom_bytes: &[u8], max_frames: u64) -> Result<ScreenTestResult, RomError> {
    run_nes_screen_with(rom_bytes, max_frames, Setup::PLAIN)
}

/// [`run_nes_screen`] on a machine set up as `setup` says.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_screen_with(
    rom_bytes: &[u8],
    max_frames: u64,
    setup: Setup<'_>,
) -> Result<ScreenTestResult, RomError> {
    let mut nes = setup.boot(rom_bytes)?;
    let (verdict, text, frames) = follow_screen(&mut nes, max_frames, classify_screen);
    Ok(ScreenTestResult {
        verdict: verdict.unwrap_or_else(ScreenVerdict::Missing),
        text,
        frames,
    })
}

/// Frames between a ROM's request for a reset and the reset: at least 100 ms of any
/// region. Six NTSC frames, as it was until v3.8.4, are 99.8 ms.
const RESET_DELAY_FRAMES: u64 = 7;

/// Step `nes` a frame at a time until the `$6000` protocol gives a final result,
/// pressing Reset whenever the ROM asks for it (`$81`).
///
/// The `apu_reset` and `cpu_reset` ROMs report `$81` ("Press RESET"), expect
/// the host to soft-reset the machine at least 100 ms later, and then check the
/// state after the reset.
fn follow_protocol(nes: &mut Nes, max_frames: u64) -> (Outcome, u64) {
    let mut protocol = Protocol::new(RESET_DELAY_FRAMES, 1);
    for frame in 1..=max_frames {
        nes.run_frame();
        // `peek`, not the bus's `peek_cpu`: that one is a read of the machine, which leaves
        // its byte on the data bus and its address behind for the next DMA to find.
        let status = [0x6000, 0x6001, 0x6002, 0x6003].map(|a| nes.peek(a));
        match protocol.look(frame, status, nes.cpu().is_jammed()) {
            Step::Run => {}
            Step::PressReset => nes.reset(),
            Step::Done(outcome) => return (outcome, frame),
        }
    }
    (protocol.out_of_time(), max_frames)
}

/// Verdict decoded from a blargg **numeric result-code** ROM.
///
/// The `blargg_apu_2005.07.30` corpus reports this way rather than with the
/// `PASSED` / `FAILED: #<n>` words [`ScreenVerdict`] decodes. Its `tests.txt`
/// states the convention: *"Each ROM runs several tests and reports a result
/// code on screen … A result code of 1 always indicates that all tests were
/// passed. Other result codes indicate a problem or behavior that isn't
/// implemented as stated"*, and each ROM's section lists what each code means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeVerdict {
    /// The screen settled on `$01` — blargg's "all tests passed" code.
    Passed,
    /// The screen settled on `$NN` with `NN != 1`. The corpus's `tests.txt`
    /// names the failure per ROM and per code.
    Failed(u8),
    /// No result code settled. Never a pass.
    Missing(NoVerdict),
}

/// Outcome of running a blargg numeric-result-code ROM.
#[derive(Debug, Clone)]
pub struct CodeTestResult {
    /// Decoded terminal verdict.
    pub verdict: CodeVerdict,
    /// The trimmed nametable text at the settling frame, surfaced in assertion
    /// messages so a failure names itself.
    pub text: String,
    /// Frames run until the code settled (or the budget was exhausted).
    pub frames: u64,
}

/// The code on the **last** line that is `$NN` and nothing else.
///
/// The ROMs print their code on a line of its own. A title that names a register
/// or a value (`SPRITE $20`) is not a code, however long it stands there alone.
fn parse_result_code(text: &str) -> Option<u8> {
    text.lines().rev().find_map(|line| {
        let digits = line.trim().strip_prefix('$')?;
        (digits.len() == 2 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| u8::from_str_radix(digits, 16).ok())?
    })
}

/// Run a blargg **numeric-result-code** test ROM and decode its on-screen code.
///
/// Only a line that holds the code and nothing else counts, and the last of them. The
/// screen must have stood still first (`SETTLED_FRAMES`), like for every runner that
/// reads it.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_result_code(rom_bytes: &[u8], max_frames: u64) -> Result<CodeTestResult, RomError> {
    run_nes_result_code_with(rom_bytes, max_frames, Setup::PLAIN)
}

/// [`run_nes_result_code`] on a machine set up as `setup` says.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_result_code_with(
    rom_bytes: &[u8],
    max_frames: u64,
    setup: Setup<'_>,
) -> Result<CodeTestResult, RomError> {
    let mut nes = setup.boot(rom_bytes)?;
    let (verdict, text, frames) = follow_screen(&mut nes, max_frames, parse_result_code);
    Ok(CodeTestResult {
        verdict: match verdict {
            Ok(1) => CodeVerdict::Passed,
            Ok(code) => CodeVerdict::Failed(code),
            Err(why) => CodeVerdict::Missing(why),
        },
        text,
        frames,
    })
}

/// Outcome of running a ROM that prints values and their CRC-32.
#[derive(Debug, Clone)]
pub struct CrcTestResult {
    /// The CRC-32 the ROM printed under its values, or why there is none. It is
    /// not a verdict: the caller compares it with the values the ROM's own
    /// source gives as correct.
    pub crc: Result<u32, NoVerdict>,
    /// The trimmed nametable text, with the values the CRC covers.
    pub text: String,
    /// Frames run until the CRC settled (or the budget was exhausted).
    pub frames: u64,
}

/// Run a ROM that ends by printing the CRC-32 of the values it printed.
///
/// The CRC is a line of exactly eight hexadecimal digits, the letters upper case. ROMs do this when the
/// correct output depends on the console's power-on alignment, so that they
/// cannot judge it themselves.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_screen_crc(rom_bytes: &[u8], max_frames: u64) -> Result<CrcTestResult, RomError> {
    run_nes_screen_crc_with(rom_bytes, max_frames, Setup::PLAIN)
}

/// [`run_nes_screen_crc`] on a machine set up as `setup` says.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_screen_crc_with(
    rom_bytes: &[u8],
    max_frames: u64,
    setup: Setup<'_>,
) -> Result<CrcTestResult, RomError> {
    let mut nes = setup.boot(rom_bytes)?;
    let (crc, text, frames) = follow_screen(&mut nes, max_frames, parse_crc_line);
    Ok(CrcTestResult { crc, text, frames })
}

/// The last line that is exactly eight upper-case hexadecimal digits.
fn parse_crc_line(text: &str) -> Option<u32> {
    let is_crc = |l: &&str| {
        l.len() == 8
            && l.bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
    };
    let line = text.lines().map(str::trim).rfind(is_crc)?;
    u32::from_str_radix(line, 16).ok()
}

#[cfg(test)]
mod tests {
    //! The negative controls: whatever a ROM does short of reporting a pass,
    //! no runner may return one. Each ROM here is a few hand-assembled bytes.
    use super::*;
    use crate::run_blargg_until_complete;

    const JAM: u8 = 0x02;
    const RUNNING: [u8; 5] = [0xA9, 0x80, 0x8D, 0x00, 0x60];
    const SIGN: [u8; 15] = [
        0xA9, 0xDE, 0x8D, 0x01, 0x60, 0xA9, 0xB0, 0x8D, 0x02, 0x60, 0xA9, 0x61, 0x8D, 0x03, 0x60,
    ];

    #[test]
    fn a_pal_copy_is_the_same_cartridge() {
        let mut ines1 = [0u8; 16];
        // PRG-RAM of 2 x 8 KiB in byte 8, which NES 2.0 reads as mapper bits 8 to 11, and a
        // dumper's text in the tail.
        ines1.copy_from_slice(b"NES\x1A\x02\x01\x03\x00\x02\x00\x00\x00Dude");
        let mut nes2 = [0u8; 16];
        nes2.copy_from_slice(b"NES\x1A\x02\x01\x13\x08\x30\x00\x07\x00\x00\x00\x00\x01");
        for original in [ines1, nes2] {
            let before = parse_header(&original).unwrap();
            let after = parse_header(&pal_forced_copy(&original).unwrap()).unwrap();
            let mut want = before;
            want.is_nes2 = true;
            want.region = Region::Pal;
            assert_eq!(after, want);
        }
        assert_eq!(pal_forced_copy(&nes2).unwrap()[..12], nes2[..12]);
        assert!(pal_forced_copy(b"no header at all").is_err());
        // An arcade image of iNES 1.0: the canonical header would make a home console of it.
        for arcade in [0x01, 0x02] {
            let mut image = [0u8; 16];
            image[..8].copy_from_slice(b"NES\x1A\x02\x01\x00\x00");
            assert!(pal_forced_copy(&image).is_ok());
            image[7] = arcade;
            assert!(matches!(
                pal_forced_copy(&image),
                Err(RomError::InvalidConfig(_))
            ));
        }
        // VRC2: a latch in an iNES 1.0 image, and RAM in one that states 8 KiB.
        let mut vrc2 = [0u8; 16];
        vrc2[..8].copy_from_slice(b"NES\x1A\x02\x01\x60\x10");
        assert!(matches!(
            pal_forced_copy(&vrc2),
            Err(RomError::InvalidConfig(_))
        ));
        vrc2[7] |= 0x08;
        assert!(pal_forced_copy(&vrc2).is_ok());
    }

    /// An NROM image that runs `parts` in order from `$8000` and then spins.
    fn rom(parts: &[&[u8]]) -> Vec<u8> {
        let mut prg = vec![0u8; 0x8000];
        let code = parts.concat();
        prg[..code.len()].copy_from_slice(&code);
        let [lo, hi] = u16::try_from(0x8000 + code.len()).unwrap().to_le_bytes();
        prg[code.len()..code.len() + 3].copy_from_slice(&[0x4C, lo, hi]);
        prg[0x7FFA..].copy_from_slice(&[0, 0x80, 0, 0x80, 0, 0x80]);
        let mut image = b"NES\x1a\x02\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        image.extend(prg);
        image.extend([0u8; 0x2000]);
        image
    }

    /// Looking must not change what is looked at: a run that was watched every frame and
    /// one that was not are the same machine at the end (v3.8.3).
    #[test]
    fn watching_a_rom_leaves_no_trace_in_it() {
        // Turns the screen on now and then, which nothing here does; runs from open bus.
        let image = rom(&[&RUNNING, &[0xAD, 0x00, 0x50, 0x4C, 0x05, 0x80]]);
        let start = || Nes::from_rom(&image).unwrap();
        let (mut watched, mut alone) = (start(), start());
        let (outcome, frames) = follow_protocol(&mut watched, 5);
        assert_eq!(frames, 5, "{outcome:?}");
        for _ in 0..frames {
            alone.run_frame();
        }
        assert!(watched.snapshot() == alone.snapshot());
    }

    /// `STA $6000` that the CPU jumps over, so that the image passes the byte
    /// check and the run has to notice that nothing was reported.
    const SKIPPED_STORE: [u8; 6] = [0x4C, 0x06, 0x80, 0x8D, 0x00, 0x60];

    /// Write `text` to the first nametable, two PPU warm-up vblanks after
    /// power-on, as a test ROM's console does.
    fn draw(text: &[u8]) -> Vec<u8> {
        let mut code = vec![0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB];
        for b in [0x20, 0x40] {
            code.extend([0xA9, b, 0x8D, 0x06, 0x20]);
        }
        for &b in text {
            code.extend([0xA9, b, 0x8D, 0x07, 0x20]);
        }
        code
    }

    /// Wait for X more vblanks, so that what follows is drawn X frames later.
    const NEXT_VBLANK: [u8; 8] = [0x2C, 0x02, 0x20, 0x10, 0xFB, 0xCA, 0xD0, 0xF8];

    /// Go on writing where `draw` stopped.
    fn more(text: &[u8]) -> Vec<u8> {
        text.iter()
            .flat_map(|&b| [0xA9, b, 0x8D, 0x07, 0x20])
            .collect()
    }

    /// Both `$6000` runners on one image.
    fn both(image: &[u8]) -> [Outcome; 2] {
        [
            run_nes_blargg(image, 60).unwrap().outcome,
            run_blargg_until_complete(image, 1_800_000).unwrap().outcome,
        ]
    }

    #[test]
    fn a_rom_that_never_starts_is_not_a_pass() {
        assert_eq!(both(&rom(&[&SKIPPED_STORE])), [Outcome::NeverStarted; 2]);
    }

    #[test]
    fn a_rom_without_a_store_to_6000_is_refused_unrun() {
        assert_eq!(both(&rom(&[&[0xEA]])), [Outcome::NotThisProtocol; 2]);
    }

    #[test]
    fn a_rom_that_starts_and_never_ends_is_not_a_pass() {
        assert_eq!(both(&rom(&[&RUNNING, &SIGN])), [Outcome::TimedOut; 2]);
    }

    #[test]
    fn a_rom_that_jams_is_not_a_pass() {
        // Before it starts, and after.
        assert_eq!(both(&rom(&[&SKIPPED_STORE, &[JAM]])), [Outcome::Jammed; 2]);
        assert_eq!(both(&rom(&[&RUNNING, &SIGN, &[JAM]])), [Outcome::Jammed; 2]);
        // And in the middle of a RAM clear, with the 0 at `$6000` and the
        // signature still behind it.
        let cleared = [0xA9, 0x00, 0x8D, 0x00, 0x60, JAM];
        assert_eq!(
            both(&rom(&[&RUNNING, &SIGN, &DELAY, &cleared])),
            [Outcome::Jammed; 2]
        );
    }

    #[test]
    fn a_pass_without_the_signature_is_not_a_pass() {
        let zero = [0xA9, 0x00, 0x8D, 0x00, 0x60];
        assert_eq!(both(&rom(&[&zero])), [Outcome::NeverStarted; 2]);
        // The letters `DEB`, which the runners looked for until v3.8.3.
        let deb = [
            0xA9, b'D', 0x8D, 0x01, 0x60, 0xA9, b'E', 0x8D, 0x02, 0x60, 0xA9, b'B', 0x8D, 0x03,
            0x60,
        ];
        assert_eq!(both(&rom(&[&zero, &deb])), [Outcome::NeverStarted; 2]);
    }

    #[test]
    fn a_result_is_read_when_it_is_there() {
        for (code, want) in [(0, Outcome::PASS), (3, Outcome::Finished(3))] {
            let result = [0xA9, code, 0x8D, 0x00, 0x60];
            assert_eq!(both(&rom(&[&RUNNING, &SIGN, &result])), [want; 2]);
        }
        assert_eq!(Outcome::PASS.failure_code(), None);
        assert_eq!(Outcome::Finished(3).failure_code(), Some(3));
        assert_eq!(Outcome::NeverStarted.failure_code(), None);
    }

    /// The same image on an MMC3 board, whose `$A001` switches PRG-RAM off.
    fn on_mmc3(mut image: Vec<u8>) -> Vec<u8> {
        image[6] = 0x40;
        image
    }
    const RAM_ON: [u8; 5] = [0xA9, 0x80, 0x8D, 0x01, 0xA0];
    const RAM_OFF: [u8; 5] = [0xA9, 0x00, 0x8D, 0x01, 0xA0];
    const ASK: [u8; 5] = [0xA9, 0x81, 0x8D, 0x00, 0x60];
    /// About eleven frames.
    const DELAY: [u8; 10] = [0xA0, 0x00, 0xA2, 0x00, 0xCA, 0xD0, 0xFD, 0x88, 0xD0, 0xFA];
    /// `STA $6000` to `STA $6003` with 0.
    const WIPE: [u8; 14] = [
        0xA9, 0x00, 0x8D, 0x00, 0x60, 0x8D, 0x01, 0x60, 0x8D, 0x02, 0x60, 0x8D, 0x03, 0x60,
    ];

    #[test]
    fn a_status_whose_signature_is_gone_is_not_a_result() {
        // PRG-RAM switched off after the signature: `$6000` reads 0.
        let off = on_mmc3(rom(&[&RAM_ON, &RUNNING, &SIGN, &DELAY, &RAM_OFF]));
        assert_eq!(run_nes_blargg(&off, 60).unwrap().outcome, Outcome::TimedOut);
        // Work RAM cleared from the bottom, status first.
        assert_eq!(
            both(&rom(&[&RUNNING, &SIGN, &DELAY, &WIPE])),
            [Outcome::TimedOut; 2]
        );
    }

    #[test]
    fn a_reset_that_loses_the_signature_is_not_a_result() {
        // First pass: ask for a reset. Second pass, told apart by `$10`: lose
        // the signature and hang.
        let two_passes = |second: &[u8]| {
            let first = [&RAM_ON[..], &RUNNING, &SIGN, &ASK, &[0xE6, 0x10]].concat();
            let spin = u16::try_from(0x8000 + 4 + first.len())
                .unwrap()
                .to_le_bytes();
            let mut code = vec![0xA5, 0x10, 0xD0, u8::try_from(first.len() + 3).unwrap()];
            code.extend(&first);
            code.extend([0x4C, spin[0], spin[1]]);
            code.extend(second);
            code
        };
        let off = on_mmc3(rom(&[&two_passes(&RAM_OFF)]));
        assert_eq!(run_nes_blargg(&off, 60).unwrap().outcome, Outcome::TimedOut);
        assert_eq!(both(&rom(&[&two_passes(&WIPE)])), [Outcome::TimedOut; 2]);
    }

    #[test]
    fn the_request_from_before_a_reset_is_not_a_second_one() {
        // The second pass takes eleven frames before it touches `$6000`. A runner that takes the old `$81` for a new
        // request resets it for ever.
        let first = [&RUNNING[..], &SIGN, &ASK, &[0xE6, 0x10]].concat();
        let spin = u16::try_from(0x8000 + 4 + first.len())
            .unwrap()
            .to_le_bytes();
        let mut code = vec![0xA5, 0x10, 0xD0, u8::try_from(first.len() + 3).unwrap()];
        code.extend(&first);
        code.extend([0x4C, spin[0], spin[1]]);
        code.extend(DELAY);
        code.extend(RUNNING);
        code.extend([0xA9, 0x00, 0x8D, 0x00, 0x60]);
        assert_eq!(both(&rom(&[&code])), [Outcome::PASS; 2]);
    }

    #[test]
    fn a_jam_while_waiting_to_press_reset_is_a_jam() {
        assert_eq!(
            both(&rom(&[&RUNNING, &SIGN, &ASK, &[JAM]])),
            [Outcome::Jammed; 2]
        );
        // And the wait stays inside the budget.
        let r = run_nes_blargg(&rom(&[&RUNNING, &SIGN, &ASK]), 4).unwrap();
        assert_eq!((r.outcome, r.frames), (Outcome::TimedOut, 4));
    }

    #[test]
    fn a_jam_just_before_the_reset_is_a_jam() {
        // First pass: ask for a reset, wait, count in `$11`, jam. Second pass: report
        // `$11`. So 1 says that a jam was seen and then reset away. The wait goes
        // over the frame in which the reset is due, about 0.4 frames at a time.
        let mut seen = std::collections::BTreeSet::new();
        for turns in (90..=225u8).step_by(9) {
            let wait = [0xA0, turns, 0xA2, 0x00, 0xCA, 0xD0, 0xFD, 0x88, 0xD0, 0xFA];
            let asks = [&RUNNING[..], &SIGN, &[0xE6, 0x10], &ASK, &wait].concat();
            let first = [&asks[..], &[0xE6, 0x11, JAM]].concat();
            let mut code = vec![0xA5, 0x10, 0xD0, u8::try_from(first.len()).unwrap()];
            code.extend(first);
            code.extend(RUNNING);
            code.extend([0xA5, 0x11, 0x8D, 0x00, 0x60]);
            seen.insert(format!(
                "{:?}",
                run_nes_blargg(&rom(&[&code]), 60).unwrap().outcome
            ));
        }
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            ["Finished(0)", "Jammed"]
        );
    }

    #[test]
    fn a_reset_comes_a_tenth_of_a_second_after_the_request() {
        // The shortest frame there is.
        let waited =
            rustynes_core::FRAME_DURATION_NTSC * u32::try_from(RESET_DELAY_FRAMES).unwrap();
        assert!(
            waited >= std::time::Duration::from_millis(100),
            "{waited:?}"
        );
    }

    #[test]
    fn a_requested_reset_is_pressed() {
        // First pass: ask for a reset. RAM `$10` survives it, so the second
        // pass branches to the pass. A ROM that never gets its reset stays at
        // `$81`, which must be a time-out.
        let ask = [0xA9, 0x81, 0x8D, 0x00, 0x60, 0xE6, 0x10, 0x4C, 0x3A, 0x80];
        let mut code = vec![0xA5, 0x10, 0xD0, 0x1E];
        code.extend(RUNNING);
        code.extend(SIGN);
        code.extend(ask); // ends at $8022 = 4 + 5 + 15 + 10
        code.extend(RUNNING);
        code.extend([0xA9, 0x00, 0x8D, 0x00, 0x60]);
        code.resize(0x3A, 0xEA);
        assert_eq!(both(&rom(&[&code])), [Outcome::PASS; 2]);
        assert_eq!(
            both(&rom(&[&RUNNING, &SIGN, &[0xA9, 0x81, 0x8D, 0x00, 0x60]])),
            [Outcome::TimedOut; 2]
        );
    }

    #[test]
    fn the_screen_runners_never_invent_a_verdict() {
        let missing = |image: &[u8], want| {
            let screen = run_nes_screen(image, 60).unwrap().verdict;
            assert_eq!(screen, ScreenVerdict::Missing(want));
            let code = run_nes_result_code(image, 60).unwrap().verdict;
            assert_eq!(code, CodeVerdict::Missing(want));
            assert_eq!(run_nes_screen_crc(image, 60).unwrap().crc, Err(want));
        };
        missing(&rom(&[]), NoVerdict::NeverStarted);
        missing(&rom(&[&draw(b"TESTING")]), NoVerdict::TimedOut);
        missing(&rom(&[&draw(b"TESTING"), &[JAM]]), NoVerdict::Jammed);
    }

    #[test]
    fn a_failure_is_read_from_its_own_line() {
        let read = |text| classify_screen(text);
        let failed = |n| Some(ScreenVerdict::Failed(n));
        assert_eq!(read("TITLE\nFAILED: #12\n"), failed(12));
        assert_eq!(read("some text\n6-MMC6\nFailed #3\n"), failed(3));
        // The number may stand elsewhere on the screen, but not every `#` is it.
        assert_eq!(read("Failed\nError 4\n"), failed(4));
        assert_eq!(read("Error 4\nFailed\n"), failed(4));
        assert_eq!(read("FAILED\nTRACK #9\n"), failed(1));
        assert_eq!(read("Failed\nPassed\n"), failed(1));
        assert_eq!(read("Errors: 61/1000\n"), None);
        assert_eq!(read("Error\n"), None);
        assert_eq!(read("Error #6\n"), failed(6));
        assert_eq!(read("Error: Error 4\n"), failed(4));
        assert_eq!(read("Error  #6\n"), failed(6));
        assert_eq!(read("FAILED (#note) Error 4\n"), failed(4));
        assert_eq!(read("Failed (#a) #5\n"), failed(5));
        assert_eq!(read("Error 0\n"), None);
    }

    #[test]
    fn a_verdict_is_a_word_of_its_own() {
        for text in [
            "BYPASSED\n",
            "NOT_PASSED\n",
            "Passedby\n",
            "3Passed\n",
            "UNFAILED\n",
            "Failedx\n",
        ] {
            assert_eq!(classify_screen(text), None, "{text}");
        }
        for text in [
            "TEST PASSED\n",
            "(Passed)\n",
            "xPassed Passed\n",
            "PASSED -\n",
        ] {
            assert_eq!(classify_screen(text), Some(ScreenVerdict::Passed), "{text}");
        }
    }

    #[test]
    fn every_runner_takes_the_same_setup() {
        // A PAL frame has 312 lines and takes about 3,400 CPU cycles more.
        let image = rom(&[&RUNNING, &SIGN]);
        let cycles = |setup| run_nes_blargg_with(&image, 4, setup).unwrap().cycles;
        assert!(cycles(Setup::PAL) > cycles(Setup::PLAIN) + 3 * 3_000);
        let calls = core::cell::Cell::new(0);
        let count = |_: &mut Nes| calls.set(calls.get() + 1);
        for setup in [Setup::with(&count), Setup::with(&count).pal()] {
            run_nes_blargg_with(&image, 1, setup).unwrap();
            run_nes_screen_with(&image, 1, setup).unwrap();
            run_nes_result_code_with(&image, 1, setup).unwrap();
            run_nes_screen_crc_with(&image, 1, setup).unwrap();
        }
        assert_eq!(calls.get(), 8);
    }

    #[test]
    fn the_screen_runners_read_what_is_shown() {
        let screen = |text: &[u8]| run_nes_screen(&rom(&[&draw(text)]), 60).unwrap().verdict;
        assert_eq!(screen(b"PASSED"), ScreenVerdict::Passed);
        assert_eq!(screen(b"Passed"), ScreenVerdict::Passed);
        assert_eq!(screen(b"FAILED: #7"), ScreenVerdict::Failed(7));
        assert_eq!(screen(b"Failed"), ScreenVerdict::Failed(1));
        assert_eq!(screen(b"Error 12"), ScreenVerdict::Failed(12));

        // A line drawn over several frames is read when it is complete.
        for (head, tail) in [(b"Error 1", b"2"), (b"FAILED:", b" "), (b"PASSED ", b"-")] {
            let slow = rom(&[&draw(head), &[0xA2, 0x03], &NEXT_VBLANK, &more(tail)]);
            let want = match head {
                b"Error 1" => ScreenVerdict::Failed(12),
                b"FAILED:" => ScreenVerdict::Failed(1),
                _ => ScreenVerdict::Passed,
            };
            let r = run_nes_screen(&slow, 60).unwrap();
            assert_eq!(r.verdict, want);
            assert!(r.text.len() > head.len() || tail == b" ", "{:?}", r.text);
        }

        let code = |text: &[u8]| {
            run_nes_result_code(&rom(&[&draw(text)]), 60)
                .unwrap()
                .verdict
        };
        assert_eq!(code(b"$01"), CodeVerdict::Passed);
        assert_eq!(code(b"$02"), CodeVerdict::Failed(2));
        // A title with a number in it is not a code, and hides none.
        let missing = CodeVerdict::Missing(NoVerdict::TimedOut);
        assert_eq!(code(b"SPRITE $01"), missing);
        assert_eq!(code(b"$2002"), missing);
        assert_eq!(parse_result_code("$20 TEST\n$01\n"), Some(1));
        assert_eq!(parse_result_code("$01\nTRACK $20\n"), Some(1));

        let crc = |text: &[u8]| run_nes_screen_crc(&rom(&[&draw(text)]), 60).unwrap().crc;
        assert_eq!(crc(b"159A7A8F"), Ok(0x159A_7A8F));
        assert_eq!(crc(b"159A7A8"), Err(NoVerdict::TimedOut));
    }
}
