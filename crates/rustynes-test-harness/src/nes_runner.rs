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
use rustynes_core::rustynes_mappers::RomError;

use crate::outcome::{Outcome, SIGNATURE, stores_to_6000};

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
    let bus = nes.bus_mut();
    let mut i: u16 = 4;
    while i < 0x2000 {
        let b = bus.peek_cpu(0x6000 + i);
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
    run_nes_blargg_with(rom_bytes, max_frames, &|_| {})
}

/// [`run_nes_blargg`] with `configure` applied before the first frame.
///
/// v3.1.0: for running a ROM under an option, such as the sprite-limit option
/// against the sprite-overflow suite.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_blargg_with(
    rom_bytes: &[u8],
    max_frames: u64,
    configure: &dyn Fn(&mut Nes),
) -> Result<NesTestResult, RomError> {
    let mut nes = Nes::from_rom(rom_bytes)?;
    if !stores_to_6000(rom_bytes) {
        return Ok(NesTestResult {
            outcome: Outcome::NotThisProtocol,
            message: String::new(),
            cycles: 0,
            frames: 0,
        });
    }
    configure(&mut nes);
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
/// [`Nes::from_rom`] would default them to NTSC. This stamps the 16-byte
/// header of a *copy* to mark NES 2.0 (byte 7 bits 2-3 = `10`) and set the
/// region nibble (byte 12 bits 0-1 = `01` = PAL) so the core's existing
/// region-aware construction path selects PAL dividers. The ROM body is
/// untouched, and the original slice is never mutated.
///
/// Returns `None` when the buffer is too short to hold a 16-byte header, in
/// which case callers fall back to the ROM as-is.
fn pal_forced_copy(rom_bytes: &[u8]) -> Option<Vec<u8>> {
    if rom_bytes.len() < 16 {
        return None;
    }
    let mut v = rom_bytes.to_vec();
    // NES 2.0 marker: header byte 7 bits 2-3 = 0b10 (preserve other bits).
    v[7] = (v[7] & 0xF3) | 0x08;
    // Region nibble: header byte 12 bits 0-1 = 0b01 = PAL.
    v[12] = (v[12] & 0xFC) | 0x01;
    Some(v)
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
/// `Passed`, `Failed` (code 1) or `Error n` (`source/common/shell.inc` of
/// `dmc_dma_during_read4` and its siblings).
fn classify_screen(text: &str) -> Option<ScreenVerdict> {
    let number_after = |marker: &str| {
        let rest = text.split_once(marker)?.1;
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u32>().ok()
    };
    // Failures first: neither word ever appears beside a pass, but the order
    // makes the intent explicit.
    if let Some((_, rest)) = text.split_once("FAILED") {
        let code = rest.split('#').nth(1).map_or(0, |s| {
            let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        });
        return Some(ScreenVerdict::Failed(code));
    }
    if text.contains("Failed") {
        return Some(ScreenVerdict::Failed(1));
    }
    if let Some(code) = number_after("Error ") {
        return Some(ScreenVerdict::Failed(code));
    }
    (text.contains("PASSED") || text.contains("Passed")).then_some(ScreenVerdict::Passed)
}

/// Step `nes` a frame at a time, handing the screen text to `read` after each
/// frame, until it returns a verdict, the CPU jams, or `max_frames` elapse.
///
/// Returns the verdict or why there is none, the text at that point, and the
/// frames run.
fn follow_screen<T>(
    nes: &mut Nes,
    max_frames: u64,
    mut read: impl FnMut(&str) -> Option<T>,
) -> (Result<T, NoVerdict>, String, u64) {
    // One buffer reused across every frame (see `decode_screen_text_into`).
    let mut text = String::new();
    let mut started = false;
    for frame in 1..=max_frames {
        nes.run_frame();
        decode_screen_text_into(nes, &mut text);
        started |= !text.is_empty();
        if let Some(verdict) = read(&text) {
            return (Ok(verdict), text, frame);
        }
        if nes.cpu().is_jammed() {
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
/// `PASSED` / `FAILED: #<n>` verdict, optionally forcing PAL region.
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
/// The machine is stepped a frame at a time; as soon as the nametable text
/// resolves to a terminal verdict the run returns early (these ROMs write the
/// verdict line only once, at the very end, so the first appearance is
/// stable). If `max_frames` elapse with neither word on screen the verdict is
/// [`ScreenVerdict::Missing`] — never a silent pass.
///
/// When `force_pal` is set the ROM header is stamped for PAL region in a
/// throwaway copy; the original bytes are untouched.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_screen(
    rom_bytes: &[u8],
    max_frames: u64,
    force_pal: bool,
) -> Result<ScreenTestResult, RomError> {
    // `owned` holds the PAL-stamped copy (if any) for the borrow's lifetime;
    // when absent (NTSC, or a sub-16-byte buffer) we run the original bytes.
    let owned = force_pal.then(|| pal_forced_copy(rom_bytes)).flatten();
    run_nes_screen_with(owned.as_deref().unwrap_or(rom_bytes), max_frames, &|_| {})
}

/// [`run_nes_screen`] in the ROM's own region, with `configure` applied before
/// the first frame.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_screen_with(
    rom_bytes: &[u8],
    max_frames: u64,
    configure: &dyn Fn(&mut Nes),
) -> Result<ScreenTestResult, RomError> {
    let mut nes = Nes::from_rom(rom_bytes)?;
    configure(&mut nes);
    let (verdict, text, frames) = follow_screen(&mut nes, max_frames, classify_screen);
    Ok(ScreenTestResult {
        verdict: verdict.unwrap_or_else(ScreenVerdict::Missing),
        text,
        frames,
    })
}

/// Step `nes` a frame at a time until the `$6000` protocol gives a final result,
/// pressing Reset whenever the ROM asks for it (`$81`).
///
/// The `apu_reset` and `cpu_reset` ROMs report `$81` ("Press RESET"), expect
/// the host to soft-reset the machine at least 100 ms later, and then check the
/// state after the reset.
fn follow_protocol(nes: &mut Nes, max_frames: u64) -> (Outcome, u64) {
    /// Guard against a pathological reset loop (the reset ROMs request at most
    /// two resets).
    const MAX_RESETS: u32 = 8;

    let mut started = false;
    let mut resets = 0u32;
    let mut frames = 0u64;
    // Stale-status guard (v2.0.0 beta.3): the `$6000` status byte and the
    // `$6001-$6003` signature live in WRAM, which SURVIVES a soft reset, so for
    // the first frames after `nes.reset()` they still read the PRE-reset `$81`
    // until the ROM's post-reset path rewrites them. Re-detecting that stale
    // `$81` immediately re-resets the ROM mid-measurement every ~7 frames
    // (observed wedging `4017_timing` at MAX_RESETS once the A4 reset sequence
    // lengthened the second-pass measurement window). After a reset, ignore
    // `$81` until the status has read something else at least once: a genuine
    // new prompt always rewrites a fresh `$81` after a `$80` running phase.
    let mut stale_after_reset = false;
    while frames < max_frames {
        nes.run_frame();
        frames += 1;
        let [status, signature @ ..] =
            [0x6000, 0x6001, 0x6002, 0x6003].map(|a| nes.bus_mut().peek_cpu(a));
        started |= signature == SIGNATURE;
        if started {
            stale_after_reset &= status == 0x81;
            match status {
                0x80 => {}
                0x81 if stale_after_reset => {}
                0x81 => {
                    if resets == MAX_RESETS {
                        return (Outcome::TimedOut, frames);
                    }
                    // Hold off for the 100 ms the protocol asks for.
                    for _ in 0..6 {
                        nes.run_frame();
                        frames += 1;
                    }
                    nes.reset();
                    stale_after_reset = true;
                    resets += 1;
                }
                code => return (Outcome::Finished(code), frames),
            }
        }
        // After the status: a ROM that has given its result has finished,
        // whatever its CPU does next.
        if nes.cpu().is_jammed() {
            return (Outcome::Jammed, frames);
        }
    }
    let outcome = if started {
        Outcome::TimedOut
    } else {
        Outcome::NeverStarted
    };
    (outcome, frames)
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

/// Parse the **last** `$NN` hex code rendered on screen.
///
/// The last one rather than the first because blargg's text engine leaves the
/// test title above the code, and a title can legitimately contain a `$`.
fn parse_result_code(text: &str) -> Option<u8> {
    let mut found = None;
    let bytes = text.as_bytes();
    for (i, &c) in bytes.iter().enumerate() {
        if c != b'$' {
            continue;
        }
        let digits: String = text[i + 1..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .take(2)
            .collect();
        // No emptiness check: `u8::from_str_radix("", 16)` returns
        // `Err(ParseIntError { kind: Empty })`, so the `Ok` guard already
        // rejects a bare `$`. Verified rather than assumed.
        if let Ok(v) = u8::from_str_radix(&digits, 16) {
            found = Some(v);
        }
    }
    found
}

/// Run a blargg **numeric-result-code** test ROM and decode its on-screen code.
///
/// The code must be **stable across two consecutive frames** before it is
/// accepted. blargg's text engine renders a line over several writes, so a
/// single-frame read can catch a half-drawn value; requiring it twice costs one
/// frame and removes that class of false verdict.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_result_code(
    rom_bytes: &[u8],
    max_frames: u64,
    configure: &dyn Fn(&mut Nes),
) -> Result<CodeTestResult, RomError> {
    let mut nes = Nes::from_rom(rom_bytes)?;
    configure(&mut nes);
    let mut prev: Option<u8> = None;
    // The screen as it stands after the first rendered frame. A code is only
    // accepted once the screen has CHANGED from this.
    //
    // Without that guard the runner latches whatever `$NN` is on screen first,
    // and `parse_result_code` deliberately takes the LAST `$NN` because a title
    // may legitimately contain one — so a titled ROM would report its title's
    // hex value as the verdict at frame 2, before the test had run. The ROMs in
    // `blargg_apu_2005.07.30` carry no title and settle at frames 11-26, so this
    // never bit here; the guard is for the next corpus, and for the case the
    // comment on `parse_result_code` already described.
    let mut initial: Option<String> = None;
    let (verdict, text, frames) = follow_screen(&mut nes, max_frames, |text| {
        if initial.get_or_insert_with(|| text.to_owned()) == text {
            prev = None;
            return None;
        }
        let code = parse_result_code(text);
        let settled = code.filter(|_| code == prev);
        prev = code;
        settled
    });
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
/// The CRC is a line of exactly eight hexadecimal digits. ROMs do this when the
/// correct output depends on the console's power-on alignment, so that they
/// cannot judge it themselves.
///
/// The line must stand for two consecutive frames, for the reason
/// [`run_nes_result_code`] gives.
///
/// # Errors
///
/// Returns the underlying [`RomError`] if the bytes don't parse.
pub fn run_nes_screen_crc(rom_bytes: &[u8], max_frames: u64) -> Result<CrcTestResult, RomError> {
    let mut nes = Nes::from_rom(rom_bytes)?;
    let mut prev = None;
    let (crc, text, frames) = follow_screen(&mut nes, max_frames, |text| {
        let crc = parse_crc_line(text);
        let settled = crc.filter(|_| crc == prev);
        prev = crc;
        settled
    });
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

    /// Both `$6000` runners on one image.
    fn both(image: &[u8]) -> [Outcome; 2] {
        [
            run_nes_blargg(image, 60).unwrap().outcome,
            run_blargg_until_complete(image, 300_000).unwrap().outcome,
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
            let screen = run_nes_screen(image, 60, false).unwrap().verdict;
            assert_eq!(screen, ScreenVerdict::Missing(want));
            let code = run_nes_result_code(image, 60, &|_| {}).unwrap().verdict;
            assert_eq!(code, CodeVerdict::Missing(want));
            assert_eq!(run_nes_screen_crc(image, 60).unwrap().crc, Err(want));
        };
        missing(&rom(&[]), NoVerdict::NeverStarted);
        missing(&rom(&[&draw(b"TESTING")]), NoVerdict::TimedOut);
        missing(&rom(&[&draw(b"TESTING"), &[JAM]]), NoVerdict::Jammed);
    }

    #[test]
    fn the_screen_runners_read_what_is_shown() {
        let screen = |text: &[u8]| {
            run_nes_screen(&rom(&[&draw(text)]), 60, false)
                .unwrap()
                .verdict
        };
        assert_eq!(screen(b"PASSED"), ScreenVerdict::Passed);
        assert_eq!(screen(b"Passed"), ScreenVerdict::Passed);
        assert_eq!(screen(b"FAILED: #7"), ScreenVerdict::Failed(7));
        assert_eq!(screen(b"Failed"), ScreenVerdict::Failed(1));
        assert_eq!(screen(b"Error 12"), ScreenVerdict::Failed(12));

        let code = |text: &[u8]| {
            run_nes_result_code(&rom(&[&draw(text)]), 60, &|_| {})
                .unwrap()
                .verdict
        };
        assert_eq!(code(b"$01"), CodeVerdict::Passed);
        assert_eq!(code(b"$02"), CodeVerdict::Failed(2));

        let crc = |text: &[u8]| run_nes_screen_crc(&rom(&[&draw(text)]), 60).unwrap().crc;
        assert_eq!(crc(b"159A7A8F"), Ok(0x159A_7A8F));
        assert_eq!(crc(b"159A7A8"), Err(NoVerdict::TimedOut));
    }
}
