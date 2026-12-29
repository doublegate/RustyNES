// SPDX-License-Identifier: GPL-3.0-or-later

//! v3.7.4 (IN-3) — the **Famicom Data Recorder** (HVC-008): a cassette deck
//! on the Family BASIC keyboard's two 3.5 mm jacks.
//!
//! Written from the `NESdev` "Family BASIC Data Recorder" and "Family BASIC
//! Keyboard" pages alone; no emulator source was read.
//!
//! # The interface
//!
//! ```text
//! $4016 write: xxxx xExS        $4016 read: xxxx xxAx
//!                    | |                           |
//!                    | +- 1-bit DAC to the tape     +-- 1-bit ADC from the tape
//!                    +--- 0: force the readback to 0
//! ```
//!
//! The wiki's advice for an emulator is "just play back the same bit stream
//! as it was emitted", so this models the tape as that bit stream and skips
//! the analog path (the 100 Hz highpass and attenuation on the way out, the
//! lowpassed derivative and 800 Hz highpass on the way back).
//!
//! The readback is on `$4016` D1: the Data Recorder page puts it there, and
//! the Keyboard page says "`$4016` reads from the data recorder". (One talk
//! page comment says `$4017.1`; the two article pages agree with each other,
//! and the Family BASIC round trip in `tests/data_recorder.rs` is the check.)
//!
//! # Time
//!
//! The tape is sampled at [`TAPE_SAMPLE_RATE`] Hz, so a recording is also a
//! WAV file. Nothing runs per cycle: the transport keeps an anchor (a sample
//! position and the CPU cycle it was true at) and derives the position at any
//! later cycle as `position + s(now) - s(anchor)`, where `s(c)` is the whole
//! number of samples elapsed by CPU cycle `c` (an exact rational of the
//! region's CPU clock, `u128` arithmetic). A `$4016` write while recording
//! fills the samples since the last write with the previous level. Re-anchoring
//! at any cycle leaves every later position unchanged, so the model is
//! deterministic and independent of when the host looks at it.
//!
//! # What it is not
//!
//! The recorder is not an [`crate::InputDevice`]: the keyboard occupies the
//! expansion port's `$4017` side and the recorder hangs off the keyboard, so
//! both are attached together. It is held by the bus beside the devices and
//! combined into `$4016` like the Famicom microphone. With no recorder attached
//! (the default) nothing reads or writes it, and `$4016` is byte-identical.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::save_state::{BinReader, BinWriter, SnapshotError};

/// The tape's sample rate, in Hz (also the rate of an exported WAV).
pub const TAPE_SAMPLE_RATE: u32 = 44_100;

/// The longest tape, in samples: one hour. A recording past it keeps running
/// but stores nothing more; a WAV longer than it is refused.
pub const TAPE_MAX_SAMPLES: u64 = 60 * 60 * TAPE_SAMPLE_RATE as u64;

/// The largest CPU-clock denominator a tape accepts.
///
/// The real clocks use 11,
/// 30 and 32; the bound keeps [`DataRecorder::position_at`]'s `u128`
/// product (a `u64` cycle times the rate times this) far from overflow for
/// any state, including a hostile one.
pub const TAPE_CLOCK_DEN_MAX: u64 = 1 << 16;

/// Whether `num / den` Hz is a plausible 2A03 CPU clock (0.5 to 10 MHz) with
/// a bounded denominator. A state with any other clock could make one
/// `$4016` write fill a whole hour of tape, so it is refused.
const fn clock_ok(num: u64, den: u64) -> bool {
    den != 0 && den <= TAPE_CLOCK_DEN_MAX && num / den >= 500_000 && num / den <= 10_000_000
}

/// The slowest WAV sample rate [`decode_wav`] accepts, so a tiny file cannot
/// claim an hour of tape (the tape rate is at most 11x the file's).
pub const WAV_MIN_RATE: u32 = 4_000;

/// Body version of the `TAPE` save-state section.
pub const TAPE_SECTION_VERSION: u8 = 1;

/// What the tape transport is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TapeMode {
    /// Not moving.
    #[default]
    Stopped,
    /// Playing: `$4016` D1 reads the tape.
    Playing,
    /// Recording: `$4016` bit 0 is written to the tape.
    Recording,
}

impl TapeMode {
    /// The on-disk byte (save states and movies).
    #[must_use]
    pub const fn to_byte(self) -> u8 {
        match self {
            Self::Stopped => 0,
            Self::Playing => 1,
            Self::Recording => 2,
        }
    }

    /// The inverse of [`Self::to_byte`]; `None` for any other byte.
    #[must_use]
    pub const fn from_byte(b: u8) -> Option<Self> {
        match b {
            0 => Some(Self::Stopped),
            1 => Some(Self::Playing),
            2 => Some(Self::Recording),
            _ => None,
        }
    }
}

/// Why a WAV could not be loaded onto the tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapeError {
    /// Not a RIFF/WAVE file, or a chunk runs past the end.
    NotWav,
    /// A WAVE file this loader does not read: only uncompressed PCM, 8 or 16
    /// bits, 1 or 2 channels.
    Unsupported,
    /// Longer than [`TAPE_MAX_SAMPLES`] at the tape's rate.
    TooLong,
}

impl fmt::Display for TapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotWav => "not a WAV file",
            Self::Unsupported => {
                "unsupported WAV: only 8- or 16-bit PCM, mono or stereo, at 4 kHz or more"
            }
            Self::TooLong => "the recording is longer than the one-hour tape",
        })
    }
}

/// The Data Recorder: the tape (a bit per sample) and its transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataRecorder {
    /// The tape, one bit per sample, LSB first within a byte.
    bits: Vec<u8>,
    /// Samples on the tape (the length of the longest recording so far).
    len: u64,
    mode: TapeMode,
    /// The tape position at `anchor`.
    position: u64,
    /// The CPU cycle `position` is true at.
    anchor: u64,
    /// The level last written to `$4016` bit 0 (what is being recorded).
    out_level: bool,
    /// `$4016` bit 2: when clear the readback is forced to 0.
    enabled: bool,
    /// CPU clock in Hz as `clock_num / clock_den`.
    clock_num: u64,
    clock_den: u64,
    /// How many times faster than that the bus counts: the tape runs in the time of the
    /// console, not of an overclocked CPU (v3.8.3). The host's setting, in no state.
    overclock: u8,
}

impl DataRecorder {
    /// An empty tape, stopped at the start, for a CPU clocked at
    /// `clock_num / clock_den` Hz.
    ///
    /// # Panics
    ///
    /// Panics if either part of the clock is zero.
    #[must_use]
    pub fn new(clock_num: u64, clock_den: u64) -> Self {
        assert!(
            clock_ok(clock_num, clock_den),
            "tape clock must be a plausible CPU clock with a bounded denominator"
        );
        Self {
            bits: Vec::new(),
            len: 0,
            mode: TapeMode::Stopped,
            position: 0,
            anchor: 0,
            out_level: false,
            enabled: false,
            clock_num,
            clock_den,
            overclock: 1,
        }
    }

    /// Whole samples elapsed by CPU cycle `cycle`.
    ///
    /// `clock_den` is bounded by [`TAPE_CLOCK_DEN_MAX`] (checked in `new` and
    /// `decode`), so the product is under 2^96; the checked multiply is a
    /// second guard, saturating rather than wrapping.
    fn samples_at(&self, cycle: u64) -> u64 {
        u128::from(cycle)
            .checked_mul(u128::from(TAPE_SAMPLE_RATE))
            .and_then(|v| v.checked_mul(u128::from(self.clock_den)))
            .map_or(u64::MAX, |v| {
                let hz = u128::from(self.clock_num) * u128::from(self.overclock);
                u64::try_from(v / hz).unwrap_or(u64::MAX)
            })
    }

    /// The tape position at `cycle` (it moves only while playing or
    /// recording). A cycle before the anchor reads the anchor's position.
    #[must_use]
    pub fn position_at(&self, cycle: u64) -> u64 {
        match self.mode {
            TapeMode::Stopped => self.position,
            TapeMode::Playing | TapeMode::Recording => self.position.saturating_add(
                self.samples_at(cycle)
                    .saturating_sub(self.samples_at(self.anchor)),
            ),
        }
    }

    /// The transport mode.
    #[must_use]
    pub const fn mode(&self) -> TapeMode {
        self.mode
    }

    /// Samples on the tape.
    #[must_use]
    pub const fn len(&self) -> u64 {
        self.len
    }

    /// Whether the tape is blank.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn bit(&self, i: u64) -> bool {
        usize::try_from(i / 8)
            .ok()
            .and_then(|byte| self.bits.get(byte))
            .is_some_and(|b| b >> (i % 8) & 1 != 0)
    }

    /// Write `level` over samples `from..to` (clipped to the tape's maximum).
    fn fill(&mut self, from: u64, to: u64, level: bool) {
        let to = to.min(TAPE_MAX_SAMPLES);
        if from >= to {
            return;
        }
        // Bounded by TAPE_MAX_SAMPLES / 8 (about 20 MB), so it fits a usize.
        let need = usize::try_from(to.div_ceil(8)).unwrap_or(usize::MAX);
        if self.bits.len() < need {
            self.bits.resize(need, 0);
        }
        // The bits below `from` in its byte and those from `to` on in its own stay; the
        // bytes between are written whole, so an hour of silence is a fill of 20 MB
        // and not 158 million steps (v3.8.3).
        #[allow(clippy::cast_possible_truncation)] // both < TAPE_MAX_SAMPLES / 8
        let (first, last) = ((from / 8) as usize, ((to - 1) / 8) as usize);
        let head = 0xFFu8 << (from % 8);
        let tail = 0xFFu8 >> (7 - (to - 1) % 8);
        let mut write = |byte: usize, mask: u8| {
            if level {
                self.bits[byte] |= mask;
            } else {
                self.bits[byte] &= !mask;
            }
        };
        if first == last {
            write(first, head & tail);
        } else {
            write(first, head);
            write(last, tail);
            self.bits[first + 1..last].fill(if level { 0xFF } else { 0 });
        }
        self.len = self.len.max(to);
    }

    /// From `cycle` on the bus counts `overclock` cycles for each of the console's.
    pub fn set_overclock(&mut self, overclock: u8, cycle: u64) {
        let overclock = overclock.max(1);
        if overclock != self.overclock {
            self.commit(cycle);
            self.overclock = overclock;
        }
    }

    /// Bring the transport up to `cycle`: store what was recorded since the
    /// anchor and move the anchor to `cycle`. Later positions are unchanged.
    fn commit(&mut self, cycle: u64) {
        let now = self.position_at(cycle);
        if self.mode == TapeMode::Recording {
            self.fill(self.position, now, self.out_level);
        }
        self.position = now;
        self.anchor = cycle;
    }

    /// A `$4016` write at `cycle`: bit 0 is the level to the tape, bit 2
    /// enables the readback.
    pub fn write_4016(&mut self, value: u8, cycle: u64) {
        if self.mode == TapeMode::Recording {
            self.commit(cycle);
        }
        self.out_level = value & 0x01 != 0;
        self.enabled = value & 0x04 != 0;
    }

    /// The `$4016` D1 bit at `cycle` (already in bit position 1): the tape's
    /// sample while playing with the readback enabled, otherwise 0.
    #[must_use]
    pub fn read_4016(&self, cycle: u64) -> u8 {
        if !self.enabled || self.mode != TapeMode::Playing {
            return 0;
        }
        let p = self.position_at(cycle);
        u8::from(p < self.len && self.bit(p)) << 1
    }

    /// Change the transport mode at `cycle`.
    pub fn set_mode(&mut self, mode: TapeMode, cycle: u64) {
        self.commit(cycle);
        self.mode = mode;
    }

    /// Stop and wind back to the start of the tape.
    pub fn rewind(&mut self, cycle: u64) {
        self.commit(cycle);
        self.mode = TapeMode::Stopped;
        self.position = 0;
    }

    /// Move the anchor across a jump of the bus's cycle counter (a power
    /// cycle zeroes it): the position at `old_cycle` becomes the position at
    /// `new_cycle`.
    pub fn rebase(&mut self, old_cycle: u64, new_cycle: u64) {
        self.commit(old_cycle);
        self.anchor = new_cycle;
    }

    /// A power cycle at `old_cycle`, after which the bus counter restarts at
    /// `new_cycle`: the tape keeps its place ([`Self::rebase`]), and the
    /// console's `$4016` output latch, which powers up at 0, drops both the
    /// recorded level and the readback enable.
    pub fn power_cycle(&mut self, old_cycle: u64, new_cycle: u64) {
        self.rebase(old_cycle, new_cycle);
        self.out_level = false;
        self.enabled = false;
    }

    /// Replace the tape with `samples` (one bool per sample at
    /// [`TAPE_SAMPLE_RATE`]), stopped at the start.
    ///
    /// # Errors
    ///
    /// [`TapeError::TooLong`] past [`TAPE_MAX_SAMPLES`].
    pub fn load_samples(&mut self, samples: &[bool], cycle: u64) -> Result<(), TapeError> {
        let n = u64::try_from(samples.len()).map_err(|_| TapeError::TooLong)?;
        if n > TAPE_MAX_SAMPLES {
            return Err(TapeError::TooLong);
        }
        let mut bits = vec![0u8; samples.len().div_ceil(8)];
        for (i, &s) in samples.iter().enumerate() {
            if s {
                bits[i / 8] |= 1 << (i % 8);
            }
        }
        self.bits = bits;
        self.len = n;
        self.mode = TapeMode::Stopped;
        self.position = 0;
        self.anchor = cycle;
        Ok(())
    }

    /// The tape's samples as of `cycle`, including a recording in progress
    /// (read without disturbing the transport).
    #[must_use]
    pub fn samples(&self, cycle: u64) -> Vec<bool> {
        let mut view = self.clone();
        view.commit(cycle);
        (0..view.len).map(|i| view.bit(i)).collect()
    }

    /// Load a WAV file onto the tape, stopped at the start.
    ///
    /// # Errors
    ///
    /// See [`decode_wav`] and [`Self::load_samples`].
    pub fn load_wav(&mut self, wav: &[u8], cycle: u64) -> Result<(), TapeError> {
        let samples = decode_wav(wav)?;
        self.load_samples(&samples, cycle)
    }

    /// The tape as of `cycle` as a WAV file ([`encode_wav`]).
    #[must_use]
    pub fn to_wav(&self, cycle: u64) -> Vec<u8> {
        encode_wav(&self.samples(cycle))
    }

    /// Encode the `TAPE` save-state section body.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let byte_len = usize::try_from(self.len.div_ceil(8)).unwrap_or(0);
        let mut w = BinWriter::with_capacity(48 + byte_len);
        w.u8(self.mode.to_byte());
        w.bool(self.enabled);
        w.bool(self.out_level);
        w.u64(self.position);
        w.u64(self.anchor);
        w.u64(self.clock_num);
        w.u64(self.clock_den);
        w.u64(self.len);
        // Only the stored samples; bytes past `len` hold nothing.
        let mut tail = self.bits.get(..byte_len).unwrap_or(&[]).to_vec();
        tail.resize(byte_len, 0);
        if let Some(last) = tail.last_mut()
            && !self.len.is_multiple_of(8)
        {
            #[allow(clippy::cast_possible_truncation)] // < 8
            let keep = (1u8 << (self.len % 8) as u8) - 1;
            *last &= keep;
        }
        w.bytes(&tail);
        w.into_vec()
    }

    /// [`Self::encode`] as of `cycle`. The multiplier is in no state, so an overclocked
    /// recorder's place is brought up to now, where no cycles are left to count by it.
    #[must_use]
    pub fn encode_at(&self, cycle: u64) -> Vec<u8> {
        if self.overclock == 1 {
            return self.encode();
        }
        let mut now = self.clone();
        now.commit(cycle);
        now.encode()
    }

    /// Decode a `TAPE` section body (inverse of [`Self::encode`]).
    ///
    /// # Errors
    ///
    /// [`SnapshotError`] for a truncated, oversized or inconsistent body.
    pub fn decode(body: &[u8]) -> Result<Box<Self>, SnapshotError> {
        let invalid = |reason: &str| SnapshotError::SectionInvalid {
            tag: "TAPE".into(),
            reason: reason.into(),
        };
        let mut r = BinReader::new(body);
        let mode = TapeMode::from_byte(r.u8()?).ok_or_else(|| invalid("unknown tape mode"))?;
        let enabled = r.bool()?;
        let out_level = r.bool()?;
        let position = r.u64()?;
        let anchor = r.u64()?;
        let clock_num = r.u64()?;
        let clock_den = r.u64()?;
        if !clock_ok(clock_num, clock_den) {
            return Err(invalid("tape clock out of range"));
        }
        let len = r.u64()?;
        if len > TAPE_MAX_SAMPLES {
            return Err(invalid("tape longer than the maximum"));
        }
        // Bounded by TAPE_MAX_SAMPLES above.
        #[allow(clippy::cast_possible_truncation)]
        let byte_len = len.div_ceil(8) as usize;
        let bits = r.take(byte_len)?.to_vec();
        // Bits past `len` in the last byte are padding `encode` writes as 0;
        // anything else is not a state this build wrote.
        if let Some(&last) = bits.last()
            && !len.is_multiple_of(8)
            && last >> (len % 8) != 0
        {
            return Err(invalid("nonzero padding after the last tape sample"));
        }
        if r.remaining() != 0 {
            return Err(invalid("trailing bytes after the tape"));
        }
        Ok(Box::new(Self {
            bits,
            len,
            mode,
            position,
            anchor,
            out_level,
            enabled,
            clock_num,
            clock_den,
            overclock: 1,
        }))
    }
}

/// Encode samples as a mono 8-bit PCM WAV at [`TAPE_SAMPLE_RATE`] (a set
/// sample is `0xE0`, a clear one `0x20`).
#[must_use]
pub fn encode_wav(samples: &[bool]) -> Vec<u8> {
    let data_len = u32::try_from(samples.len()).unwrap_or(u32::MAX);
    let mut w = BinWriter::with_capacity(44 + samples.len());
    w.bytes(b"RIFF");
    w.u32(data_len.saturating_add(36));
    w.bytes(b"WAVE");
    w.bytes(b"fmt ");
    w.u32(16);
    w.u16(1); // PCM
    w.u16(1); // mono
    w.u32(TAPE_SAMPLE_RATE);
    w.u32(TAPE_SAMPLE_RATE); // byte rate: 1 byte per sample
    w.u16(1); // block align
    w.u16(8); // bits per sample
    w.bytes(b"data");
    w.u32(data_len);
    for &s in samples {
        w.u8(if s { 0xE0 } else { 0x20 });
    }
    w.into_vec()
}

/// Decode a PCM WAV (8 or 16 bits, mono or stereo, any rate) to tape samples.
///
/// The result is at [`TAPE_SAMPLE_RATE`]: the first channel, thresholded at
/// zero (8-bit samples are unsigned around 128), resampled by nearest sample.
///
/// A capture of a real cassette (the lowpassed derivative of the original
/// square wave) may need filtering first; this reads what [`encode_wav`]
/// writes and what any digital square-wave source writes.
///
/// # Errors
///
/// [`TapeError::NotWav`], [`TapeError::Unsupported`] or [`TapeError::TooLong`].
pub fn decode_wav(wav: &[u8]) -> Result<Vec<bool>, TapeError> {
    if wav.len() < 12 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err(TapeError::NotWav);
    }
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    let mut off = 12usize;
    while off + 8 <= wav.len() {
        let id = &wav[off..off + 4];
        let size = u32::from_le_bytes([wav[off + 4], wav[off + 5], wav[off + 6], wav[off + 7]]);
        let start = off + 8;
        let end = usize::try_from(size)
            .ok()
            .and_then(|s| start.checked_add(s))
            .filter(|&e| e <= wav.len())
            .ok_or(TapeError::NotWav)?;
        let body = &wav[start..end];
        if id == b"fmt " {
            if body.len() < 16 {
                return Err(TapeError::NotWav);
            }
            let u16_at = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]);
            let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            fmt = Some((u16_at(0), u16_at(2), rate, u16_at(14)));
        } else if id == b"data" {
            data = Some(body);
        }
        // Chunks are word-aligned.
        off = end + (end & 1);
    }
    let (format, channels, rate, bits) = fmt.ok_or(TapeError::NotWav)?;
    let data = data.ok_or(TapeError::NotWav)?;
    if format != 1
        || !(1..=2).contains(&channels)
        || !(bits == 8 || bits == 16)
        || rate < WAV_MIN_RATE
    {
        return Err(TapeError::Unsupported);
    }
    let width = usize::from(bits / 8) * usize::from(channels);
    let frames = data.len() / width;
    let level = |frame: usize| -> bool {
        let i = frame * width;
        if bits == 8 {
            data[i] > 128
        } else {
            i16::from_le_bytes([data[i], data[i + 1]]) > 0
        }
    };
    let out_len = u128::try_from(frames).unwrap_or(u128::MAX) * u128::from(TAPE_SAMPLE_RATE)
        / u128::from(rate);
    if out_len > u128::from(TAPE_MAX_SAMPLES) {
        return Err(TapeError::TooLong);
    }
    // Bounded by TAPE_MAX_SAMPLES.
    #[allow(clippy::cast_possible_truncation)]
    let out_len = out_len as usize;
    Ok((0..out_len)
        .map(|i| {
            #[allow(clippy::cast_possible_truncation)] // < frames
            let src = (i as u128 * u128::from(rate) / u128::from(TAPE_SAMPLE_RATE)) as usize;
            level(src.min(frames.saturating_sub(1)))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The NTSC CPU clock as a rational: 236.25 MHz / 11 / 12.
    const NTSC: (u64, u64) = (19_687_500, 11);

    fn recorder() -> DataRecorder {
        DataRecorder::new(NTSC.0, NTSC.1)
    }

    /// CPU cycles per tape sample, rounded up (about 40.6 on NTSC).
    const CPS: u64 = 41;

    #[test]
    fn a_recording_plays_back_the_same_bits() {
        let mut r = recorder();
        r.set_mode(TapeMode::Recording, 0);
        // A square wave: 20 samples high, 20 low, five times.
        let mut c = 0;
        let mut level = true;
        for _ in 0..10 {
            r.write_4016(0x04 | u8::from(level), c);
            c += 20 * CPS;
            level = !level;
        }
        r.set_mode(TapeMode::Stopped, c);
        let recorded = r.samples(c);
        assert!(recorded.len() > 150);
        r.rewind(c);
        r.set_mode(TapeMode::Playing, c);
        r.write_4016(0x04, c); // readback enabled
        let start = c;
        let mut mismatches = 0;
        for (i, &want) in recorded.iter().enumerate() {
            // Sample the middle of each sample period.
            let at = start
                + (i as u64 * NTSC.0 / NTSC.1 + NTSC.0 / NTSC.1 / 2) / u64::from(TAPE_SAMPLE_RATE);
            let got = r.read_4016(at) >> 1 == 1;
            mismatches += usize::from(got != want);
        }
        assert_eq!(mismatches, 0);
        assert!(recorded.iter().any(|&b| b) && recorded.iter().any(|&b| !b));
    }

    #[test]
    fn readback_is_zero_unless_playing_and_enabled() {
        let mut r = recorder();
        r.load_samples(&[true; 1000], 0).unwrap();
        assert_eq!(r.read_4016(10), 0, "stopped");
        r.set_mode(TapeMode::Playing, 0);
        assert_eq!(r.read_4016(10), 0, "bit 2 clear forces 0");
        r.write_4016(0x04, 0);
        assert_eq!(r.read_4016(10), 0b10, "playing and enabled");
        r.write_4016(0x00, 20);
        assert_eq!(r.read_4016(30), 0, "disabled again");
    }

    /// v3.8.3: whole bytes at a time, and the same bits as one at a time.
    #[test]
    fn a_stretch_of_tape_is_the_same_filled_by_bytes() {
        for from in 0..20u64 {
            for to in from..44 {
                for level in [false, true] {
                    let old = |i: u64| i.is_multiple_of(3) || i == 40;
                    let mut r = recorder();
                    r.load_samples(&(0..42).map(old).collect::<Vec<_>>(), 0)
                        .unwrap();
                    r.fill(from, to, level);
                    let len = if from < to { to.max(42) } else { 42 };
                    assert_eq!(r.len(), len);
                    for i in 0..len {
                        let want = if (from..to).contains(&i) {
                            level
                        } else {
                            i < 42 && old(i)
                        };
                        assert_eq!(r.bit(i), want, "{from}..{to} {level}: {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn past_the_end_of_the_tape_reads_zero() {
        let mut r = recorder();
        r.load_samples(&[true; 10], 0).unwrap();
        r.set_mode(TapeMode::Playing, 0);
        r.write_4016(0x04, 0);
        assert_eq!(r.read_4016(5 * CPS), 0b10);
        assert_eq!(r.read_4016(20 * CPS), 0);
    }

    #[test]
    fn stopping_holds_the_position_and_rewind_returns_to_zero() {
        let mut r = recorder();
        r.set_mode(TapeMode::Playing, 0);
        r.set_mode(TapeMode::Stopped, 1000 * CPS);
        let p = r.position_at(1000 * CPS);
        assert!(p >= 999, "{p}");
        assert_eq!(r.position_at(5000 * CPS), p, "stopped tape does not move");
        r.rewind(5000 * CPS);
        assert_eq!(r.position_at(9000 * CPS), 0);
    }

    #[test]
    fn rebase_keeps_the_position_across_a_cycle_reset() {
        let mut r = recorder();
        r.set_mode(TapeMode::Playing, 0);
        let before = r.position_at(50_000);
        r.rebase(50_000, 0);
        assert_eq!(r.position_at(0), before);
        assert!(r.position_at(10_000) > before);
    }

    #[test]
    fn wav_round_trips() {
        let samples: Vec<bool> = (0..999).map(|i| (i / 7) % 2 == 0).collect();
        let wav = encode_wav(&samples);
        assert_eq!(decode_wav(&wav).unwrap(), samples);
    }

    #[test]
    fn a_16_bit_stereo_wav_at_another_rate_is_resampled() {
        // 22,050 Hz stereo: each source frame becomes two tape samples.
        let mut w = BinWriter::new();
        let frames: [i16; 4] = [1000, -1000, 1000, -1000];
        w.bytes(b"RIFF");
        w.u32(36 + 16);
        w.bytes(b"WAVE");
        w.bytes(b"fmt ");
        w.u32(16);
        w.u16(1);
        w.u16(2);
        w.u32(22_050);
        w.u32(22_050 * 4);
        w.u16(4);
        w.u16(16);
        w.bytes(b"data");
        w.u32(16);
        for f in frames {
            w.i16(f);
            w.i16(-f); // the second channel is ignored
        }
        let got = decode_wav(&w.into_vec()).unwrap();
        assert_eq!(
            got,
            [true, true, false, false, true, true, false, false].to_vec()
        );
    }

    #[test]
    fn malformed_wavs_are_refused() {
        assert_eq!(decode_wav(b"nope"), Err(TapeError::NotWav));
        let mut wav = encode_wav(&[true; 4]);
        wav[20] = 3; // IEEE float
        assert_eq!(decode_wav(&wav), Err(TapeError::Unsupported));
        let mut wav = encode_wav(&[true; 4]);
        wav[40] = 0xFF; // data chunk claims more than the file holds
        assert_eq!(decode_wav(&wav), Err(TapeError::NotWav));
    }

    #[test]
    fn the_section_round_trips_mid_recording() {
        let mut r = recorder();
        r.set_mode(TapeMode::Recording, 0);
        r.write_4016(0x05, 100);
        r.write_4016(0x04, 100 + 30 * CPS);
        let body = r.encode();
        let back = DataRecorder::decode(&body).unwrap();
        assert_eq!(*back, {
            // `encode` stores only `len` samples; compare against the same.
            let mut want = r.clone();
            want.bits
                .truncate(usize::try_from(r.len.div_ceil(8)).unwrap());
            want
        });
        assert_eq!(back.samples(5000), r.samples(5000));
    }

    #[test]
    fn a_hostile_clock_or_padding_is_refused_and_huge_values_do_not_overflow() {
        // Body layout: mode, enabled, out_level, position, anchor, num, den,
        // len, bits.
        let mut w = BinWriter::new();
        w.u8(1);
        w.bool(true);
        w.bool(false);
        w.u64(0);
        w.u64(u64::MAX);
        w.u64(1);
        w.u64(u64::MAX); // denominator far past the bound
        w.u64(0);
        assert!(DataRecorder::decode(&w.into_vec()).is_err());
        // A 1 Hz "CPU" would make one write fill the whole tape.
        let mut slow = recorder();
        slow.clock_num = 1;
        slow.clock_den = 1;
        assert!(DataRecorder::decode(&slow.encode()).is_err());
        // The largest accepted denominator with a maximal anchor and cycle
        // saturates instead of overflowing.
        let mut r = DataRecorder::new(10_000_000 * TAPE_CLOCK_DEN_MAX, TAPE_CLOCK_DEN_MAX);
        r.set_mode(TapeMode::Playing, u64::MAX);
        let _ = r.position_at(u64::MAX);
        let _ = r.read_4016(u64::MAX);
        // Nonzero padding past `len` is not a state `encode` writes.
        let mut one = recorder();
        one.load_samples(&[true], 0).unwrap();
        let mut body = one.encode();
        *body.last_mut().unwrap() |= 0b10;
        assert!(DataRecorder::decode(&body).is_err());
    }

    #[test]
    fn a_power_cycle_keeps_the_place_and_clears_the_4016_latch() {
        let mut r = recorder();
        r.load_samples(&[true; 10_000], 0).unwrap();
        r.set_mode(TapeMode::Playing, 0);
        r.write_4016(0x05, 0);
        let before = r.position_at(100 * CPS);
        r.power_cycle(100 * CPS, 0);
        assert_eq!(r.position_at(0), before);
        assert_eq!(
            r.read_4016(10),
            0,
            "readback disabled until $4016 is written"
        );
    }

    #[test]
    fn a_slow_wav_is_refused() {
        let mut wav = encode_wav(&[true; 4]);
        // fmt rate field at byte 24.
        wav[24..28].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(decode_wav(&wav), Err(TapeError::Unsupported));
    }

    #[test]
    fn a_corrupt_section_is_refused() {
        let body = recorder().encode();
        let mut bad = body.clone();
        bad[0] = 9;
        assert!(DataRecorder::decode(&bad).is_err());
        let mut long = body.clone();
        long.push(0);
        assert!(DataRecorder::decode(&long).is_err());
        assert!(DataRecorder::decode(&body[..body.len() - 1]).is_err());
    }
}
