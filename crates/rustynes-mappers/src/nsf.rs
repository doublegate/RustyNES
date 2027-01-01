// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to Mesen2 (GPL-3.0-or-later), FCEUX (GPL-2.0-or-later) and rustico (MIT): the synthetic 6502 driver behind the reset and interrupt vectors, which the module doc calls "the Mesen2 / FCEUX / rustico approach", and the bank padding. The v1.1.0 plan gives Mesen2's `NsfLoader.h`, `NsfeLoader.h`, `NsfMapper.h` and `NsfPpu.h` as references; no file is recorded for the other two (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! NSF music-file player (v1.1.0 beta.2, Workstream D, T-110-D1; non-60-Hz +
//! `NSFE` support added in the v2.1.x "Fathom" line).
//!
//! Both containers are parsed: the classic `NESM\x1a` header and the extended
//! chunked `NSFE` (see [`parse_nsfe`]), dispatched by [`parse_nsf`] on the magic.
//! Expansion-chip audio (VRC6/7, FDS, MMC5, N163,
//! Sunsoft 5B) declared in the `$07B` bitfield IS synthesized — the NSF
//! mapper routes the expansion register windows into the existing cartridge
//! synth cores via [`crate::nsf_expansion`] (v1.7.0 "Forge" G2/G3).
//!
//! An `.nsf` file is a ripped NES music engine plus a small header describing
//! how to drive it: a `load`/`init`/`play` address triplet, a song count, and
//! optional 4 KiB bank-switching. There is no PPU program — the file is *only*
//! sound code.
//!
//! Rather than invent a bespoke "run init / run play" execution mode in the
//! core (which would need its own determinism story), this module follows the
//! Mesen2 / FCEUX / rustico approach: a synthetic 6502 **driver** ("BIOS") is
//! mapped into otherwise-unused address space, and the reset vector is pointed
//! at it. Since v3.8.0 the driver does what `nesdev_wiki/NSF.xhtml` asks of a
//! player, in its order: clear the RAM, clear the sound registers, set `$4015` to
//! `$0F` and `$4017` to `$40`, load the header's banks, then call `init` with the
//! song in A, the region in X and 0 in Y. Then it calls `play` at the header's
//! rate. [`NsfMapper`] counts that rate in CPU cycles and raises a flag; the driver
//! polls it and uses no interrupt, so a `play` longer than its period delays the
//! next call instead of being entered twice, and one that never returns runs on
//! undisturbed. It all goes through the unchanged `Nes::run_frame` lockstep loop, so
//! the APU produces audio exactly as it does for a cartridge and the determinism
//! contract is untouched.
//!
//! Up to v3.7.6 the driver called `play` from the vblank NMI, or from a timer IRQ
//! for a rate other than the NTSC frame's, and prepared nothing but `$4017`. Save
//! states from those releases hold a CPU inside that driver, so it is still here for
//! them ([`NsfMapper::build_legacy_driver`]).
//!
//! **Console.** A PAL tune runs on a PAL console ([`Nsf::pal`]): its pitch tables
//! are for that CPU clock.
//!
//! Scope: the base 2A03 APU, `$5FF8-$5FFF` 4 KiB bank-switching, the FDS's writable
//! `$6000-$DFFF` with its `$5FF6-$5FF7` banks, NTSC / PAL / custom play rates, and
//! expansion-chip audio (VRC6/7, MMC5, N163, Sunsoft 5B, FDS) routed into the
//! existing synth cores, and NSF2's IRQ, `init` that does not return, and metadata.

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use crate::nsf_expansion::{EXP_FDS, NsfExpansion};
use alloc::{boxed::Box, format, vec, vec::Vec};

/// Header length of a classic NSF file (`NESM` form).
const NSF_HEADER_LEN: usize = 0x80;

/// `NESM\x1A` magic.
const NSF_MAGIC: &[u8; 5] = b"NESM\x1A";

/// Page the synthetic driver ("BIOS") is mapped in: `$51`, in the
/// `$4020-$5FFF` expansion window that base NSFs never touch (the only thing
/// down here for a 2A03 tune is the `$5FF8-$5FFF` bank registers), and clear
/// of every expansion chip an NSF can declare: the FDS (`$4040-$4092`), the
/// Namco 163 (`$4800`), and the MMC5's audio (`$5000-$5015`), multiplier
/// (`$5205-$5206`) and `ExRAM` (`$5C00-$5FF5`).
///
/// It was `$5000` until v3.6.0, which put the NMI entry (`+$15`) on the
/// MMC5's status port `$5015`; [`NsfExpansion`] answers that port before the
/// driver image, so on an MMC5 NSF the NMI fetched the status byte as an
/// opcode and `play` never ran. Moving the whole page keeps every low byte of
/// the image, so the driver's timing is unchanged.
const DRIVER_BASE: u16 = 0x5100;

/// The driver page, as the high byte its own jumps encode.
#[allow(clippy::cast_possible_truncation)] // the shift leaves 8 bits
const DRIVER_HI: u8 = (DRIVER_BASE >> 8) as u8;

/// Bytes of the page the driver images take: the one from before v3.8.0 in the
/// first `$50`, the current one after it.
const DRIVER_LEN: usize = 0xA5;
/// The same with what an NSF2 tune's features need ([`NsfMapper::build_nsf2_driver`]).
const NSF2_DRIVER_LEN: usize = 0xD7;
/// Where that one waits out the PPU's warm-up, and its NMI wrapper around PLAY.
const NSF2_WAIT: usize = 0x00;
const NSF2_NMI: usize = 0xB0;

/// NSF2 feature flags (header `$07C`): the IRQ timer and vector, INIT as the main
/// program, no PLAY. Bit 7 says that the metadata may hold a chunk without which the tune
/// cannot be played ([`read_metadata`]).
const NSF2_IRQ: u8 = 0x10;
const NSF2_INIT_RUNS: u8 = 0x20;
const NSF2_NO_PLAY: u8 = 0x40;
const NSF2_FEATURES: u8 = NSF2_IRQ | NSF2_INIT_RUNS | NSF2_NO_PLAY;
const NSF2_MANDATORY: u8 = 0x80;

/// The current driver: a lone `RTI` for the NMI and IRQ vectors, which it never
/// enables, then the reset entry. Listing in [`NsfMapper::build_driver`].
const DRIVER_RTI: u16 = DRIVER_BASE + 0x50;
const DRIVER_RESET: u16 = DRIVER_BASE + 0x51;
/// Offset of its song-number operand. Re-patched on a track change.
const DRIVER_SONG_OPERAND: usize = 0x8C;

/// Player registers, in the driver's page and so clear of every chip (MMC5 tunes
/// use RAM up to `$5FF5`). Write: start counting play periods.
const REG_START: u16 = DRIVER_BASE + 0xF0;
/// Read: bit 7 is set when `play` is due. Write: the call is being made.
const REG_DUE: u16 = DRIVER_BASE + 0xF1;
/// Write: put the cartridge side as a tune expects to find it
/// ([`NsfMapper::prepare_tune`]).
const REG_PREPARE: u16 = DRIVER_BASE + 0xF2;

/// Vector targets of the driver from before v3.8.0.
const LEGACY_NMI: u16 = DRIVER_BASE + 0x15;
const LEGACY_IRQ: u16 = DRIVER_BASE + 0x23;

/// Parsed NSF header + program image.
#[derive(Debug, Clone)]
pub struct Nsf {
    /// Total number of songs in the file (1-based count).
    pub total_songs: u8,
    /// The 1-based song the file wants to start on.
    pub starting_song: u8,
    /// 16-bit load address of the program image.
    pub load_addr: u16,
    /// `init` routine address (called once per track with A = song index).
    pub init_addr: u16,
    /// `play` routine address (called once per frame).
    pub play_addr: u16,
    /// `true` when the file uses `$5FF8-$5FFF` 4 KiB bank switching.
    pub bankswitched: bool,
    /// Initial bank register values (`$070-$077` of the header).
    pub initial_banks: [u8; 8],
    /// Expansion-chip bitfield (`$07B`). Routed into the matching synth cores
    /// by the `nsf_expansion` module when any bit is set (v1.7.0 G2/G3).
    pub expansion: u8,
    /// `true` when the tune plays on a PAL console: `$07A` bit 0. A dual tune
    /// (bit 1) plays on either, and the page lets bit 0 be "a preference for PAL
    /// or NTSC" there; without it, it plays on the NTSC one.
    pub pal: bool,
    /// Either of the two region bits, which up to v3.7.6 meant PAL. Save states
    /// from then depend on it ([`Self::legacy_timer_period`]).
    legacy_pal: bool,
    /// The speed [`Self::legacy_timer_period`] goes by, where it is not the file's: an
    /// `NSFe`'s `RATE` chunk was not read up to v3.8.2, and the save states that function
    /// is for ran at the default rate.
    legacy_speed_us: Option<u16>,
    /// NSF2's features, of [`NSF2_FEATURES`]; 0 for an NSF of version 1 (v3.8.3).
    nsf2: u8,
    /// NTSC play-speed divider (header `$6E-$6F`), in microseconds per `play`
    /// call. `0` means "use the hardware default" (≈16639 µs ≈ 60.0988 Hz).
    /// An `NSFe` has it in its `RATE` chunk (v3.8.3).
    pub play_speed_ntsc: u16,
    /// PAL play-speed divider (header `$78-$79`), in microseconds per `play`
    /// call. `0` means the PAL hardware default (≈19997 µs ≈ 50.007 Hz).
    pub play_speed_pal: u16,
    /// The program image, padded + 4 KiB-aligned when bank-switched.
    pub prg: Vec<u8>,
    /// UTF-8-lossy song / artist / copyright strings (trimmed at the first NUL).
    pub song_name: Box<str>,
    /// Artist name.
    pub artist: Box<str>,
    // REUSE-IgnoreStart (an NSF header field, not a notice of this file)
    /// Copyright holder.
    // REUSE-IgnoreEnd
    pub copyright: Box<str>,
}

fn read_u16(bytes: &[u8], off: usize) -> u16 {
    u16::from(bytes[off]) | (u16::from(bytes[off + 1]) << 8)
}

fn read_string(bytes: &[u8], off: usize) -> Box<str> {
    let raw = &bytes[off..off + 32];
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    alloc::string::String::from_utf8_lossy(&raw[..end])
        .into_owned()
        .into_boxed_str()
}

/// `NSFE` magic (the extended chunked container).
const NSFE_MAGIC: &[u8; 4] = b"NSFE";

/// Detect the classic `NESM` magic at the start of `bytes`.
#[must_use]
pub fn is_nesm(bytes: &[u8]) -> bool {
    bytes.len() >= NSF_MAGIC.len() && &bytes[0..NSF_MAGIC.len()] == NSF_MAGIC
}

/// Detect the extended `NSFE` magic at the start of `bytes`.
#[must_use]
pub fn is_nsfe(bytes: &[u8]) -> bool {
    bytes.len() >= NSFE_MAGIC.len() && &bytes[0..NSFE_MAGIC.len()] == NSFE_MAGIC
}

/// Detect an NSF-family music file (classic `NESM` **or** extended `NSFE`).
#[must_use]
pub fn is_nsf(bytes: &[u8]) -> bool {
    is_nesm(bytes) || is_nsfe(bytes)
}

/// Parse an NSF-family music file — classic `NESM` **or** extended `NSFE`.
///
/// Dispatches on the container magic; both fill the same [`Nsf`]. An `NSFe` without a
/// `RATE` chunk leaves [`Nsf::play_speed_ntsc`]/[`Nsf::play_speed_pal`] at `0`, which
/// [`Nsf::effective_speed_us`] resolves to the region default.
///
/// # Errors
///
/// Returns a [`MapperError::Invalid`] when the magic is wrong, the file is
/// truncated/short, or the header/chunks are internally inconsistent.
pub fn parse_nsf(bytes: &[u8]) -> Result<Nsf, MapperError> {
    if is_nsfe(bytes) {
        return parse_nsfe(bytes);
    }
    if bytes.len() < NSF_HEADER_LEN {
        return Err(MapperError::Invalid(format!(
            "NSF file is shorter than the {NSF_HEADER_LEN}-byte header ({} bytes)",
            bytes.len()
        )));
    }
    if !is_nsf(bytes) {
        return Err(MapperError::Invalid(
            "NSF magic bytes do not match \"NESM\\x1A\"".into(),
        ));
    }

    let total_songs = bytes[0x06];
    let starting_song = bytes[0x07];
    let load_addr = read_u16(bytes, 0x08);
    let init_addr = read_u16(bytes, 0x0A);
    let play_addr = read_u16(bytes, 0x0C);
    let mut initial_banks = [0u8; 8];
    initial_banks.copy_from_slice(&bytes[0x70..0x78]);
    let bankswitched = initial_banks.iter().any(|&b| b != 0);
    let expansion = bytes[0x7B];
    // PAL/NTSC bits ($07A): bit 0 = PAL, bit 1 = dual (see `Nsf::pal`).
    let pal = bytes[0x7A] & 0b01 != 0;
    let legacy_pal = bytes[0x7A] & 0b11 != 0;
    // Play-speed dividers ($6E-$6F NTSC, $78-$79 PAL), microseconds per `play`.
    let play_speed_ntsc = read_u16(bytes, 0x6E);
    let play_speed_pal = read_u16(bytes, 0x78);

    if total_songs == 0 {
        return Err(MapperError::Invalid("NSF declares zero songs".into()));
    }
    if load_addr < 0x6000 {
        return Err(MapperError::Invalid(format!(
            "NSF load address ${load_addr:04X} is below $6000"
        )));
    }

    let mut prg: Vec<u8> = bytes[NSF_HEADER_LEN..].to_vec();
    // "If the file version is 1, any flags in byte $7C should be ignored" (NSF2 page). Not so
    // the length behind it, which the page of version 1 has as well: "24-bit length of
    // contained program data. If 0, all data until end of file is part of the program", for
    // metadata "in a backward compatible way".
    let nsf2 = if bytes[0x05] >= 2 {
        bytes[0x7C] & NSF2_FEATURES
    } else {
        0
    };
    let len = u32::from_le_bytes([bytes[0x7D], bytes[0x7E], bytes[0x7F], 0]) as usize;
    let mut names = [0x0E, 0x2E, 0x4E].map(|at| read_string(bytes, at));
    // In version 1 these three bytes were once reserved, so a length past the end may be
    // anything there. In version 2 the file is cut short (v3.8.4; it played what was left).
    if bytes[0x05] >= 2 && len > prg.len() {
        return Err(MapperError::Invalid(format!(
            "the file is cut short: {} of {len} bytes of its program are there",
            prg.len()
        )));
    }
    if len != 0 && len < prg.len() {
        let mandatory = bytes[0x05] >= 2 && bytes[0x7C] & NSF2_MANDATORY != 0;
        read_metadata(&prg[len..], mandatory, &mut names)?;
        prg.truncate(len);
    }
    let [song_name, artist, copyright] = names;

    if bankswitched {
        // Pad the front so that bank 0 begins at `load_addr & 0x0FFF`, then
        // round the whole image up to a 4 KiB bank boundary (rustico/Mesen2).
        let pad = (load_addr & 0x0FFF) as usize;
        let mut image = vec![0u8; pad];
        image.extend_from_slice(&prg);
        if !image.len().is_multiple_of(0x1000) {
            image.resize(image.len() + (0x1000 - image.len() % 0x1000), 0);
        }
        prg = image;
    }

    Ok(Nsf {
        total_songs,
        starting_song,
        load_addr,
        init_addr,
        play_addr,
        bankswitched,
        initial_banks,
        expansion,
        pal,
        legacy_pal,
        legacy_speed_us: None,
        nsf2,
        play_speed_ntsc,
        play_speed_pal,
        prg,
        song_name,
        artist,
        copyright,
    })
}

/// CPU clocks (Hz) of the two consoles, to turn a play speed in microseconds into
/// CPU cycles.
const NTSC_CPU_HZ: u32 = 1_789_773;
const PAL_CPU_HZ: u32 = 1_662_607;
/// CPU cycles in one NTSC PPU frame (89342 dots / 3).
const NTSC_FRAME_CYCLES: u32 = 29781;
/// Default NTSC speed when the header word is 0: the page's "actual NTSC NES frame
/// rate", 60.099 Hz.
const NTSC_STD_SPEED_US: u16 = 16639;
/// Default PAL speed when the header word is 0: its "suggested PAL NES frame
/// rate", 50.007 Hz.
const PAL_STD_SPEED_US: u16 = 19997;

impl Nsf {
    /// The play speed (µs per `play` call) this file wants, resolving a `0` header
    /// word to the console's default and picking NTSC or PAL as [`Self::pal`] says.
    #[must_use]
    pub const fn effective_speed_us(&self) -> u16 {
        self.speed_us(self.pal)
    }

    const fn speed_us(&self, pal: bool) -> u16 {
        let (word, default) = if pal {
            (self.play_speed_pal, PAL_STD_SPEED_US)
        } else {
            (self.play_speed_ntsc, NTSC_STD_SPEED_US)
        };
        if word == 0 { default } else { word }
    }

    /// CPU clock of the console the tune plays on.
    const fn cpu_hz(&self) -> u32 {
        if self.pal { PAL_CPU_HZ } else { NTSC_CPU_HZ }
    }

    /// The period the player used before v3.8.0, in CPU cycles of the NTSC console,
    /// or `None` where it took the file's speed for the plain 60 Hz one. Since
    /// v3.8.0 the player follows the header's speed exactly, on the tune's own
    /// console, and does not ask this.
    #[deprecated(
        since = "3.8.0",
        note = "the player follows the header's speed exactly; this is the rule from before"
    )]
    #[must_use]
    pub fn nonstandard_play_period_cycles(&self) -> Option<u32> {
        self.legacy_timer_period()
    }

    /// The play period of the driver from before v3.8.0 when it was the timer one,
    /// in CPU cycles of the NTSC console it ran on, else `None`. That driver took a
    /// speed within two cycles of an NTSC frame for the frame itself and called
    /// `play` from the vblank NMI; the test has to stay exactly that, because it
    /// says which of the two images an old save state's CPU is in.
    fn legacy_timer_period(&self) -> Option<u32> {
        let us = self.legacy_speed_us;
        let us = u64::from(us.unwrap_or_else(|| self.speed_us(self.legacy_pal)));
        // Max speed (65535 µs) → ~117k cycles, always fits u32.
        let cycles = u32::try_from(us * u64::from(NTSC_CPU_HZ) / 1_000_000).unwrap_or(u32::MAX);
        (cycles.abs_diff(NTSC_FRAME_CYCLES) > 2).then_some(cycles.max(1))
    }
}

/// Why a file with this chunk, none of those [`parse_nsfe`] reads, cannot be played, or
/// `None` if the chunk may be skipped.
fn nsfe_unreadable(tag: &[u8], body: &[u8]) -> Option<alloc::string::String> {
    match tag {
        // A 0 names the VRC7 itself. The rest are a YM2413 or patches of the tune's own,
        // neither of which the VRC7 here can be given.
        b"VRC7" if body.len() <= 1 && body.first().is_none_or(|&chip| chip == 0) => None,
        b"VRC7" => Some(
            "it asks for a YM2413 or for patches of its own in place of the VRC7's, which this \
             player does not have"
                .into(),
        ),
        [b'A'..=b'Z', ..] => Some(format!(
            "it needs its \"{}\" chunk to play, which this player cannot read",
            tag.escape_ascii()
        )),
        _ => None,
    }
}

/// Put the first three of an `auth` chunk's four NUL-terminated UTF-8 strings into `names`:
/// game, artist, copyright. (The fourth is the ripper.) A string that is not there leaves the
/// name it stands for as it is, so a chunk with the game alone does not take the artist of an
/// NSF's header away (v3.8.4).
fn read_auth(body: &[u8], names: &mut [Box<str>; 3]) {
    // Nothing follows the last NUL, and what is cut off before its own is a string still.
    let strings = body
        .split_inclusive(|&b| b == 0)
        .map(|s| s.strip_suffix(&[0]).unwrap_or(s));
    for (name, string) in names.iter_mut().zip(strings) {
        *name = alloc::string::String::from_utf8_lossy(string)
            .into_owned()
            .into_boxed_str();
    }
}

/// Read the `NSFe` chunks behind an NSF's program (`nesdev_wiki/NSF2.xhtml`, "Metadata";
/// v3.8.4, they were skipped). The `auth` names, which may be longer, replace the header's in
/// `names`.
///
/// `mandatory` is bit 7 of `$7C`: "parsing the metadata becomes mandatory". A chunk with a
/// capital letter that this player cannot read, or a list that ends inside a chunk, is then
/// the reason not to play the file. Without the bit whatever cannot be read is passed over.
/// `RATE` needs nothing: the header has the two speeds, and the chunk adds the Dendy's, on
/// which no tune plays here.
fn read_metadata(
    meta: &[u8],
    mandatory: bool,
    names: &mut [Box<str>; 3],
) -> Result<(), MapperError> {
    let cut =
        || MapperError::Invalid("the NSF's metadata, which it needs to play, is cut short".into());
    let mut rest = meta;
    while let Some((head, tail)) = rest.split_first_chunk::<8>() {
        let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some((body, next)) = tail.split_at_checked(size) else {
            if mandatory {
                return Err(cut());
            }
            break;
        };
        match &head[4..] {
            b"NEND" => return Ok(()),
            b"auth" => read_auth(body, names),
            // "Chunks that are already part of the NSF format must not be included": the
            // header is what counts.
            b"RATE" | b"INFO" | b"DATA" | b"BANK" | b"NSF2" => {}
            tag => {
                if let Some(why) = nsfe_unreadable(tag, body).filter(|_| mandatory) {
                    return Err(MapperError::Invalid(format!("NSF2: {why}")));
                }
            }
        }
        rest = next;
    }
    // Without its end mark the list ends with the file, and not inside a chunk's head.
    if mandatory && !rest.is_empty() {
        return Err(cut());
    }
    Ok(())
}

/// Parse an extended `NSFE` (chunked) music file into the shared [`Nsf`].
///
/// Layout: the 4-byte `NSFE` magic, then a sequence of chunks each prefixed by
/// a little-endian `u32` size + a 4-byte `FourCC` tag, terminated by the zero-length
/// `NEND` chunk (or EOF). We consume `INFO` (required, before `DATA`), `DATA` (the
/// program image, required), and the optional `BANK` (initial 4 KiB banks), `RATE`
/// (the play speeds), `NSF2` (its feature flags) and `auth` (game / artist /
/// copyright / ripper NUL-separated strings).
///
/// Since v3.8.3 the rest follows `NSFe.xhtml` where it had not: a chunk whose tag
/// opens with a capital letter "is mandatory, and if the `NSFe` player cannot read
/// this type of chunk it should not attempt to play the file" (up to then it was
/// skipped like the others); `INFO` "must appear before 'DATA' chunk" and "must be at
/// least 9 bytes long"; and a `BANK` chunk by being there means bank switching,
/// eight zeros too.
///
/// # Errors
///
/// Returns [`MapperError::Invalid`], with the reason for the player, on a truncated
/// file, a chunk that runs past EOF, a missing, short or late `INFO`, a missing
/// `DATA`, or a mandatory chunk this player cannot read.
#[allow(clippy::too_many_lines)] // one chunk after another, then the shared struct
fn parse_nsfe(bytes: &[u8]) -> Result<Nsf, MapperError> {
    let inval = |m: &str| MapperError::Invalid(alloc::format!("NSFE: {m}"));
    if !is_nsfe(bytes) {
        return Err(inval("magic bytes do not match \"NSFE\""));
    }
    let mut pos = NSFE_MAGIC.len();
    let mut info: Option<&[u8]> = None;
    let mut data: Option<&[u8]> = None;
    let mut banks = None;
    let mut rate = [0u16; 2];
    let mut nsf2 = 0;
    let mut names: [Box<str>; 3] = Default::default();

    while pos + 8 <= bytes.len() {
        let size = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let tag = &bytes[pos + 4..pos + 8];
        let body_start = pos + 8;
        let body_end = body_start
            .checked_add(size)
            .filter(|&e| e <= bytes.len())
            .ok_or_else(|| inval("chunk size runs past end of file"))?;
        let body = &bytes[body_start..body_end];
        match tag {
            b"NEND" => break,
            b"INFO" => info = Some(body),
            b"DATA" if info.is_none() => {
                return Err(inval("its DATA chunk comes before its INFO chunk"));
            }
            b"DATA" => data = Some(body),
            // "If this chunk is less than 8 bytes, presume 0 for the missing bytes. If
            // longer, ignore the extra bytes."
            b"BANK" => {
                let mut eight = [0u8; 8];
                let n = body.len().min(8);
                eight[..n].copy_from_slice(&body[..n]);
                banks = Some(eight);
            }
            // NTSC, then PAL and Dendy, both optional: "If the PAL speed is omitted, its
            // default rate should be used". No tune plays on a Dendy here.
            b"RATE" => {
                rate = [0; 2];
                for (speed, word) in rate.iter_mut().zip(body.as_chunks::<2>().0) {
                    *speed = u16::from_le_bytes(*word);
                }
            }
            // The byte an NSF2 header has at $07C.
            b"NSF2" => nsf2 = body.first().copied().unwrap_or(0) & NSF2_FEATURES,
            b"auth" => read_auth(body, &mut names),
            _ => {
                if let Some(why) = nsfe_unreadable(tag, body) {
                    return Err(inval(&why));
                }
            }
        }
        pos = body_end;
    }

    let info = info.ok_or_else(|| inval("missing required INFO chunk"))?;
    if info.len() < 9 {
        return Err(inval("its INFO chunk is shorter than 9 bytes"));
    }
    let prg = data
        .ok_or_else(|| inval("missing required DATA chunk"))?
        .to_vec();

    let load_addr = read_u16(info, 0);
    let init_addr = read_u16(info, 2);
    let play_addr = read_u16(info, 4);
    let pal = info[6] & 0b01 != 0;
    let legacy_pal = info[6] & 0b11 != 0;
    let expansion = info[7];
    let total_songs = info[8].max(1);
    // NSFe starting track is 0-based; the shared struct stores 1-based.
    let starting_song = info.get(9).copied().unwrap_or(0).saturating_add(1);

    if load_addr < 0x6000 {
        return Err(inval("INFO load address is below $6000"));
    }

    let bankswitched = banks.is_some();
    let mut prg = prg;
    if bankswitched {
        let pad = (load_addr & 0x0FFF) as usize;
        let mut image = vec![0u8; pad];
        image.extend_from_slice(&prg);
        if !image.len().is_multiple_of(0x1000) {
            image.resize(image.len() + (0x1000 - image.len() % 0x1000), 0);
        }
        prg = image;
    }

    let [song_name, artist, copyright] = names;
    Ok(Nsf {
        total_songs,
        starting_song,
        load_addr,
        init_addr,
        play_addr,
        bankswitched,
        initial_banks: banks.unwrap_or_default(),
        expansion,
        pal,
        legacy_pal,
        legacy_speed_us: Some(if legacy_pal {
            PAL_STD_SPEED_US
        } else {
            NTSC_STD_SPEED_US
        }),
        nsf2,
        play_speed_ntsc: rate[0],
        play_speed_pal: rate[1],
        prg,
        song_name,
        artist,
        copyright,
    })
}

/// A synthetic "mapper" that plays an [`Nsf`] through the standard lockstep
/// engine. See the module docs for the driver mechanism.
#[allow(clippy::struct_excessive_bools)] // independent state flags, not an FSM
pub struct NsfMapper {
    /// The program image. RAM on an FDS tune, up to `$DFFF`; with banks, eight 4 KiB
    /// pages follow the file's, one for each slot from `$6000` ([`Self::fds_page`]).
    prg: Box<[u8]>,
    /// The image as the file has it, on an FDS tune: what each song starts from.
    fds_image: Option<Box<[u8]>>,
    /// 8 KiB of work RAM at `$6000-$7FFF`, except on an FDS tune.
    wram: Box<[u8; 0x2000]>,
    /// 4 KiB bank registers for `$8000-$FFFF` (eight slots).
    banks: [u8; 8],
    /// The two FDS ones, for `$6000-$7FFF`. `None` until the tune sets it: the slot
    /// then has its own page, a copy of the bank in `$076` or `$077`.
    fds_banks: [Option<u8>; 2],
    /// Header `$070-$077`, loaded before every `init`.
    initial_banks: [u8; 8],
    bankswitched: bool,
    load_addr: u16,
    /// Length of the program as the file has it, with its bank padding.
    program_len: usize,
    init_addr: u16,
    play_addr: u16,
    pal: bool,
    /// Number of songs (1-based count).
    total_songs: u8,
    /// Currently-selected song (0-based; what `init` receives in A).
    current_song: u8,
    /// The synthetic 6502 driver images served at [`DRIVER_BASE`].
    driver: [u8; NSF2_DRIVER_LEN],
    /// The features the file asks for ([`Nsf::nsf2`]), and those in force: none in a state
    /// from before v3.8.3, until the next reset or track change.
    nsf2_file: u8,
    nsf2: u8,
    /// NSF2's IRQ device, `$401B-$401D`: what the counter is loaded with, the counter,
    /// whether it runs, and its flag, which is the line.
    timer_reload: u16,
    timer_counter: u16,
    timer_active: bool,
    timer_flag: bool,
    /// The vector at `$FFFE`, "provided as RAM" to a tune that may use IRQs.
    irq_vector: [u8; 2],
    /// Cycles of a play period times a million: the speed in µs times the CPU clock.
    /// Every CPU cycle adds a million to [`Self::play_phase`], so no rounding
    /// gathers from call to call.
    play_period: u64,
    play_phase: u64,
    /// [`Self::play_period`] in v3.8.2, which did not read an `NSFe`'s RATE. Its states are
    /// checked against it.
    play_period_v3: u64,
    /// `init` has returned ([`REG_START`]); no `play` is due before.
    play_started: bool,
    /// A `play` is due ([`REG_DUE`]).
    play_due: bool,
    /// Another one is, where PLAY is called from the vertical blank's NMI: two periods can
    /// end between two blanks when they end near one, and neither is to be lost.
    play_again: bool,
    /// The state running is from before v3.8.0, and so is its driver. Ends with the
    /// next reset or track change.
    legacy: bool,
    /// [`Nsf::legacy_timer_period`], the cycles counted towards it, and that
    /// driver's timer IRQ line. Only used while [`Self::legacy`] is set.
    legacy_period: Option<u32>,
    /// What that driver gave INIT in X ([`Nsf::legacy_pal`]).
    legacy_region: u8,
    legacy_counter: u32,
    irq_pending: bool,
    /// Raw `$07B` expansion bitfield (kept for save-state reconstruction).
    expansion: u8,
    /// Expansion-audio synth cores, present only when the bitfield requests
    /// at least one chip (G2/G3). `None` for a base-2A03 NSF, so the common
    /// path carries no extra state and is byte-identical to before.
    exp_audio: Option<NsfExpansion>,
}

impl NsfMapper {
    /// Build the player from a parsed [`Nsf`], starting on its declared song.
    #[must_use]
    pub fn new(nsf: &Nsf) -> Self {
        // `starting_song` is 1-based; clamp to the valid 0-based range in case a
        // malformed header declares a start past `total_songs` (which is already
        // guaranteed non-zero by `parse_nsf`).
        let start = nsf
            .starting_song
            .saturating_sub(1)
            .min(nsf.total_songs.saturating_sub(1));
        let fds = nsf.expansion & EXP_FDS != 0;
        let prg = if fds && !nsf.bankswitched {
            // `$6000-$FFFF` in one piece, the program where it loads.
            let mut image = vec![0u8; 0xA000];
            let at = usize::from(nsf.load_addr.saturating_sub(0x6000));
            let len = nsf.prg.len().min(image.len() - at);
            image[at..at + len].copy_from_slice(&nsf.prg[..len]);
            image.into_boxed_slice()
        } else {
            nsf.prg.clone().into_boxed_slice()
        };
        let mut m = Self {
            fds_image: fds.then(|| prg.clone()),
            prg,
            wram: Box::new([0u8; 0x2000]),
            banks: nsf.initial_banks,
            fds_banks: [None; 2],
            initial_banks: nsf.initial_banks,
            bankswitched: nsf.bankswitched,
            load_addr: nsf.load_addr,
            program_len: nsf.prg.len(),
            init_addr: nsf.init_addr,
            play_addr: nsf.play_addr,
            pal: nsf.pal,
            legacy_region: u8::from(nsf.legacy_pal),
            total_songs: nsf.total_songs,
            current_song: start,
            driver: [0u8; NSF2_DRIVER_LEN],
            nsf2_file: nsf.nsf2,
            nsf2: nsf.nsf2,
            timer_reload: 0,
            timer_counter: 0,
            timer_active: false,
            timer_flag: false,
            irq_vector: [0; 2],
            play_period: u64::from(nsf.effective_speed_us()) * u64::from(nsf.cpu_hz()),
            play_phase: 0,
            play_period_v3: u64::from(match nsf.legacy_speed_us {
                Some(_) if nsf.pal => PAL_STD_SPEED_US,
                Some(_) => NTSC_STD_SPEED_US,
                None => nsf.effective_speed_us(),
            }) * u64::from(nsf.cpu_hz()),
            play_started: false,
            play_due: false,
            play_again: false,
            legacy: false,
            legacy_period: nsf.legacy_timer_period(),
            legacy_counter: 0,
            irq_pending: false,
            expansion: nsf.expansion,
            exp_audio: NsfExpansion::from_bits(nsf.expansion),
        };
        m.load_ram();
        m.build_driver();
        m
    }

    /// Number of selectable songs.
    #[must_use]
    pub const fn song_count(&self) -> u8 {
        self.total_songs
    }

    /// The currently-selected 0-based song.
    #[must_use]
    pub const fn current_song(&self) -> u8 {
        self.current_song
    }

    /// Select a 0-based song. Clamped to the valid range; re-patches the driver
    /// so the next reset runs `init` for the new track.
    pub fn set_song(&mut self, song: u8) {
        self.current_song = song.min(self.total_songs.saturating_sub(1));
        self.driver[DRIVER_SONG_OPERAND] = self.current_song;
    }

    /// Assemble the driver. Its steps are the ones `nesdev_wiki/NSF.xhtml` lists
    /// under "Initializing a tune"; [`REG_PREPARE`] does those that are not the
    /// CPU's to do.
    ///
    /// ```text
    /// 5150 RTI                       ; NMI and IRQ vectors
    /// 5151 SEI; CLD; LDX #$FF; TXS
    ///      STA $51F2                 ; banks, $6000-$7FFF, expansion chips
    ///      LDA #0; TAX
    ///      STA $00,X ... STA $0700,X ; INX ; BNE
    ///      LDX #$13 ; STA $4000,X ; DEX ; BPL
    ///      STA $4015 ; LDA #$0F ; STA $4015
    ///      LDA #$40 ; STA $4017      ; 4-step, no frame IRQ
    ///      LDA #song ; LDX #region ; LDY #0 ; JSR init
    ///      STA $51F0                 ; count from here
    /// 5197 BIT $51F1 ; BPL $5197
    ///      STA $51F1 ; JSR play ; JMP $5197
    /// ```
    fn build_driver(&mut self) {
        let [il, ih] = self.init_addr.to_le_bytes();
        let [pl, ph] = self.play_addr.to_le_bytes();
        let region = u8::from(self.pal);
        #[rustfmt::skip]
        let code: [u8; DRIVER_LEN - 0x50] = [
            0x40,                                                 // 5150 RTI
            0x78, 0xD8, 0xA2, 0xFF, 0x9A,                         // 5151
            0x8D, 0xF2, DRIVER_HI,                                // 5156 prepare
            0xA9, 0x00, 0xAA,                                     // 5159
            0x95, 0x00, 0x9D, 0x00, 0x01, 0x9D, 0x00, 0x02,       // 515C
            0x9D, 0x00, 0x03, 0x9D, 0x00, 0x04, 0x9D, 0x00, 0x05,
            0x9D, 0x00, 0x06, 0x9D, 0x00, 0x07,
            0xE8, 0xD0, 0xE6,                                     // 5173
            0xA2, 0x13, 0x9D, 0x00, 0x40, 0xCA, 0x10, 0xFA,       // 5176
            0x8D, 0x15, 0x40, 0xA9, 0x0F, 0x8D, 0x15, 0x40,       // 517E
            0xA9, 0x40, 0x8D, 0x17, 0x40,                         // 5186
            0xA9, self.current_song, 0xA2, region, 0xA0, 0x00,    // 518B
            0x20, il, ih,                                         // 5191 JSR init
            0x8D, 0xF0, DRIVER_HI,                                // 5194 start
            0x2C, 0xF1, DRIVER_HI, 0x10, 0xFB,                    // 5197 wait
            0x8D, 0xF1, DRIVER_HI,                                // 519C
            0x20, pl, ph, 0x4C, 0x97, DRIVER_HI,                  // 519F JSR play
        ];
        self.driver = [0; NSF2_DRIVER_LEN];
        self.driver[0x50..DRIVER_LEN].copy_from_slice(&code);
        if self.legacy {
            self.build_legacy_driver();
        } else if self.nsf2 & NSF2_INIT_RUNS != 0 {
            self.build_nsf2_driver();
        }
    }

    /// The driver of a tune whose INIT goes on (`nesdev_wiki/NSF2.xhtml`,
    /// "Non-Returning INIT"): called once with `$80` in Y, which returns, and again with
    /// `$81`, which need not. PLAY interrupts it from an NMI wrapper that saves A, X and Y
    /// and keeps the NMI off meanwhile.
    ///
    /// The NMI is the PPU's, at the start of each vertical blank, and PLAY is called there
    /// if it is due: "for non-returning INIT use a standard PLAY rate [...]. Hardware
    /// players may not be able to adjust their NMI timing". The page of the PPU's power-up
    /// state has a program wait for two blanks before it turns one on, so the wait comes
    /// before INIT.
    ///
    /// ```text
    /// 5100 LDA #$40 ; STA $4017
    ///      BIT $2002 ; BPL ; BIT $2002 ; BPL ; RTS
    /// 5186 JSR $5100 ; NOP ; NOP
    /// 518B LDA #song ; LDX #region ; LDY #$80 ; JSR init ; STA $51F0
    /// 5197 LDA #$80 ; STA $2000        ; not without a PLAY
    ///      LDA $518C ; LDX #region ; LDY #$81 ; JSR init
    /// 51A6 JMP $51A6
    /// 51B0 PHA ; TXA ; PHA ; TYA ; PHA ; LDA #0 ; STA $2000
    ///      BIT $51F1 ; BPL +6 ; STA $51F1 ; JSR play
    ///      BIT $2002 ; LDA #$80 ; STA $2000
    ///      PLA ; TAY ; PLA ; TAX ; PLA ; RTI
    /// ```
    fn build_nsf2_driver(&mut self) {
        let [il, ih] = self.init_addr.to_le_bytes();
        let [pl, ph] = self.play_addr.to_le_bytes();
        let region = u8::from(self.pal);
        let mut put = |at: usize, code: &[u8]| {
            self.driver[at..at + code.len()].copy_from_slice(code);
        };
        #[rustfmt::skip]
        put(NSF2_WAIT, &[
            0xA9, 0x40, 0x8D, 0x17, 0x40,
            0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB, 0x60,
        ]);
        put(0x86, &[0x20, 0x00, DRIVER_HI, 0xEA, 0xEA]);
        put(0x90, &[0x80]);
        #[rustfmt::skip]
        put(0x97, &[
            0xA9, 0x80, 0x8D, 0x00, 0x20,
            0xAD, 0x8C, DRIVER_HI, 0xA2, region, 0xA0, 0x81, 0x20, il, ih,
            0x4C, 0xA6, DRIVER_HI,
        ]);
        if self.nsf2 & NSF2_NO_PLAY != 0 {
            self.driver[0x97..0x9C].fill(0xEA);
        }
        #[rustfmt::skip]
        let nmi = [
            0x48, 0x8A, 0x48, 0x98, 0x48, 0xA9, 0x00, 0x8D, 0x00, 0x20,
            0x2C, 0xF1, DRIVER_HI, 0x10, 0x06, 0x8D, 0xF1, DRIVER_HI, 0x20, pl, ph,
            0x2C, 0x02, 0x20, 0xA9, 0x80, 0x8D, 0x00, 0x20,
            0x68, 0xA8, 0x68, 0xAA, 0x68, 0x40,
        ];
        self.driver[NSF2_NMI..][..nmi.len()].copy_from_slice(&nmi);
    }

    /// Whether the driver's image covers `addr`.
    fn driver_image(&self, addr: u16) -> bool {
        let len = if self.nsf2 & NSF2_INIT_RUNS == 0 {
            DRIVER_LEN
        } else {
            NSF2_DRIVER_LEN
        };
        addr.checked_sub(DRIVER_BASE)
            .is_some_and(|off| usize::from(off) < len)
    }

    /// [`REG_PREPARE`]: the part of the page's list that is the cartridge's, plus
    /// what a song before this one left behind: "Write $00 to all RAM at [...]
    /// $6000-$7FFF", "load the bank values from $070-$077", the expansion chips as
    /// after power-on, and an FDS tune's RAM as the file has it.
    fn prepare_tune(&mut self) {
        self.banks = self.initial_banks;
        self.fds_banks = [None; 2];
        self.load_ram();
        self.exp_audio = NsfExpansion::from_bits(self.expansion);
        self.play_started = false;
        self.play_due = false;
        self.play_again = false;
        self.play_phase = 0;
        if self.legacy || self.nsf2 != self.nsf2_file {
            self.legacy = false;
            self.nsf2 = self.nsf2_file;
            // The CPU is in the part all drivers have in common.
            self.build_driver();
        }
        self.legacy_counter = 0;
        self.irq_pending = false;
        // "The IRQ timer device will be set to inactive."
        self.timer_reload = 0;
        self.timer_counter = 0;
        self.timer_active = false;
        self.timer_flag = false;
    }

    /// The RAM a song finds: an FDS tune's as the file has it; another's 8 KiB zeroed,
    /// with the program where it reaches down there, which is RAM like the rest of it
    /// (v3.8.3; the program could not be written to). And `$FFFE`, "the starting
    /// contents".
    fn load_ram(&mut self) {
        self.wram.fill(0);
        self.load_fds_ram();
        self.program_into_wram();
        self.irq_vector = [0xFFFE, 0xFFFF].map(|at| self.prg_offset(at).map_or(0, |o| self.prg[o]));
    }

    /// The program of a tune that loads below `$8000`, into the RAM there.
    fn program_into_wram(&mut self) {
        // Below it only if a caller set it so: no parser lets that through.
        let at = usize::from(self.load_addr.saturating_sub(0x6000));
        if self.fds_image.is_none() && !self.bankswitched && at < self.wram.len() {
            let len = self.prg.len().min(self.wram.len() - at);
            self.wram[at..at + len].copy_from_slice(&self.prg[..len]);
        }
    }

    /// The driver from before v3.8.0, for a save state of that time, whose CPU is
    /// in it or returns to it. Layout (addresses relative to [`DRIVER_BASE`] =
    /// `$5100`):
    ///
    /// ```text
    /// INIT ($5100):  SEI; CLD; LDX #$FF; TXS
    ///                LDA #song                                ; operand @ +6
    ///                LDX #$40; STX $4017                      ; frame IRQ off
    ///                LDX #region; JSR init_addr
    ///                JMP $5124
    /// NMI  ($5115):  PHA; TXA; PHA; TYA; PHA; JSR play_addr
    ///                PLA; TAY; PLA; TAX; PLA; RTI
    /// IRQ  ($5123):  RTI                                      ; base-NSF stub
    /// WAIT ($5124):  BIT $2002; BPL -5; BIT $2002; BPL -5     ; two vblanks
    ///                LDA #$80; STA $2000                      ; enable vblank NMI
    ///                CLI; loop: JMP loop                      ; spin; NMI drives play
    /// ```
    ///
    /// **v3.6.0** added the `$4017` write and the vblank wait. From v2.9.8,
    /// which modelled the PPU's post-reset warm-up (writes to `$2000` are
    /// dropped for the first 29,658 CPU cycles), the driver's immediate
    /// `STA $2000` was dropped with it, so no NMI ever came and `play` never
    /// ran; and its `CLI` with the APU frame IRQ still enabled (the power-on
    /// `$4017` is `$00`) left the CPU servicing that IRQ through the `RTI`
    /// stub forever. Both follow nesdev's "NSF" page: a player sets the frame
    /// counter to 4-step mode with `$40` to `$4017` before `init`, and a
    /// program waits out the warm-up with two `$2002` vblank polls (nesdev
    /// "PPU power up state") before enabling the NMI. `init` itself is
    /// unchanged and still runs first, so a tune that writes `$4017` keeps
    /// its own choice. Pinned by `nsf_standard_rate_calls_play_every_frame`
    /// in `rustynes-core`.
    fn build_legacy_driver(&mut self) {
        let il = (self.init_addr & 0xFF) as u8;
        let ih = (self.init_addr >> 8) as u8;
        let pl = (self.play_addr & 0xFF) as u8;
        let ph = (self.play_addr >> 8) as u8;
        let region = self.legacy_region;
        let spin = DRIVER_BASE + 0x34;
        let code: [u8; 0x37] = [
            0x78, // 5100 SEI
            0xD8, // 5101 CLD
            0xA2,
            0xFF, // 5102 LDX #$FF
            0x9A, // 5104 TXS
            0xA9,
            self.current_song, // 5105 LDA #song   (operand @ 0x06)
            0xA2,
            0x40, // 5107 LDX #$40
            0x8E,
            0x17,
            0x40, // 5109 STX $4017   (4-step, frame IRQ inhibited)
            0xA2,
            region, // 510C LDX #region
            0x20,
            il,
            ih, // 510E JSR init_addr
            0x4C,
            0x24,
            DRIVER_HI, // 5111 JMP $5124
            0x00,      // 5114 (unused)
            0x48,      // 5115 PHA
            0x8A,      // 5116 TXA
            0x48,      // 5117 PHA
            0x98,      // 5118 TYA
            0x48,      // 5119 PHA
            0x20,
            pl,
            ph,   // 511A JSR play_addr
            0x68, // 511D PLA
            0xA8, // 511E TAY
            0x68, // 511F PLA
            0xAA, // 5120 TAX
            0x68, // 5121 PLA
            0x40, // 5122 RTI
            0x40, // 5123 RTI  (IRQ stub)
            0x2C,
            0x02,
            0x20, // 5124 BIT $2002
            0x10,
            0xFB, // 5127 BPL $5124
            0x2C,
            0x02,
            0x20, // 5129 BIT $2002
            0x10,
            0xFB, // 512C BPL $5129
            0xA9,
            0x80, // 512E LDA #$80
            0x8D,
            0x00,
            0x20, // 5130 STA $2000
            0x58, // 5133 CLI
            0x4C,
            (spin & 0xFF) as u8,
            (spin >> 8) as u8, // 5134 JMP spin
        ];
        self.driver[..code.len()].copy_from_slice(&code);
        // Non-60-Hz files replace the standard vblank-NMI image with the
        // cycle-timer IRQ driver (below).
        if self.legacy_period.is_some() {
            self.build_legacy_timer_driver(il, ih, pl, ph, region);
        }
    }

    /// Its **non-60-Hz** form: instead of enabling vblank NMI, `INIT`
    /// arms the mapper play-timer (`STA $5FF0`) after `JSR init`, and the `IRQ`
    /// handler acknowledges the timer (`STA $5FF1`) then calls `play`. The NMI
    /// entry becomes an `RTI` stub. Vector layout ([`LEGACY_NMI`] /
    /// [`LEGACY_IRQ`]) is unchanged.
    fn build_legacy_timer_driver(&mut self, il: u8, ih: u8, pl: u8, ph: u8, region: u8) {
        self.driver[..0x50].fill(0);
        // INIT @ $5100: run the tune's `init`, then jump PAST the fixed NMI
        // ($5115) / IRQ ($5123) entries to the continuation @ $5134 — which
        // MUST disable the APU frame-counter IRQ before arming, or that IRQ
        // shares this handler and drives `play` continuously.
        let init_block: [u8; 0x0F] = [
            0x78, // SEI
            0xD8, // CLD
            0xA2,
            0xFF, // LDX #$FF
            0x9A, // TXS
            0xA9,
            self.current_song, // LDA #song   (operand @ 0x06)
            0xA2,
            region, // LDX #region
            0x20,
            il,
            ih, // JSR init
            0x4C,
            0x34,
            DRIVER_HI, // JMP $5134 (continuation)
        ];
        self.driver[..init_block.len()].copy_from_slice(&init_block);
        // NMI stub @ $5115 (never enabled in timer mode; the vector still points
        // here, so keep a safe RTI).
        self.driver[0x15] = 0x40; // RTI
        // IRQ play handler @ $5123: ack the timer ($5FF1), then `play`.
        let irq_block: [u8; 0x11] = [
            0x48, // PHA
            0x8A, // TXA
            0x48, // PHA
            0x98, // TYA
            0x48, // PHA
            0x8D, 0xF1, 0x5F, // STA $5FF1  (ack timer IRQ)
            0x20, pl, ph,   // JSR play
            0x68, // PLA
            0xA8, // TAY
            0x68, // PLA
            0xAA, // TAX
            0x68, // PLA
            0x40, // RTI
        ];
        self.driver[0x23..0x23 + irq_block.len()].copy_from_slice(&irq_block);
        // Continuation @ $5134: disable the APU frame-counter IRQ ($4017 = $40,
        // bit6 inhibit) ONCE (not per-`play`, so the APU frame sequencer isn't
        // disturbed), arm the play-timer ($5FF0), enable IRQ, spin.
        let cont_block: [u8; 0x0E] = [
            0xA9, 0x40, // LDA #$40
            0x8D, 0x17, 0x40, // STA $4017  (frame IRQ inhibit, 4-step)
            0xA9, 0x01, // LDA #$01
            0x8D, 0xF0, 0x5F, // STA $5FF0  (arm play-timer)
            0x58, // CLI
            0x4C, 0x3F, DRIVER_HI, // JMP $513F (spin: self)
        ];
        self.driver[0x34..0x34 + cont_block.len()].copy_from_slice(&cont_block);
    }

    /// Resolve a CPU address (`$8000-$FFFF`, or from `$6000` where the program
    /// reaches there) to a PRG offset.
    fn prg_offset(&self, addr: u16) -> Option<usize> {
        let off = if self.bankswitched {
            let within = usize::from(addr & 0x0FFF);
            match &self.fds_image {
                Some(image) => self.fds_page(image.len() / 0x1000, addr)? * 0x1000 + within,
                None => {
                    usize::from(self.banks[usize::from((addr - 0x8000) >> 12)]) * 0x1000 + within
                }
            }
        } else {
            // One piece: from `$6000` on an FDS tune, else from the load address.
            let base = if self.fds_image.is_some() {
                0x6000
            } else {
                self.load_addr
            };
            usize::from(addr.checked_sub(base)?)
        };
        (off < self.prg.len()).then_some(off)
    }

    /// The page of [`Self::prg`] an FDS tune with banks has at `addr`, of which the
    /// first `file` are the file's banks.
    ///
    /// `nesdev_wiki/NSF.xhtml` lets a player do this in more than one way ("Some [...] will
    /// treat this like bankswitched RAM, and some [...] as a copy into RAM") and
    /// warns tunes not to rely on either. This one is bankswitched RAM, as "hardware
    /// players are more likely to use", without what can destroy a tune:
    ///
    /// - `$6000-$7FFF` starts on the same banks as `$E000-$FFFF`, and where the
    ///   header leaves them 0, as bank 0 at `$8000`. A write there would change the
    ///   code. So each slot has a page of its own until the tune sets its register.
    /// - A bank past the file's end is the slot's own page, blank.
    fn fds_page(&self, file: usize, addr: u16) -> Option<usize> {
        let slot = usize::from((addr - 0x6000) >> 12);
        let bank = match slot {
            0 | 1 => self.fds_banks[slot],
            _ => Some(self.banks[slot - 2]),
        };
        bank.map(usize::from)
            .filter(|&bank| bank < file)
            .or_else(|| (slot < FDS_SLOTS).then_some(file + slot))
    }

    /// A bank register of an FDS tune changes: a slot that goes past the file's end
    /// gets a blank page. Setting the same bank again keeps what was written.
    fn blank_fds_page(&mut self, slot: usize, old: Option<u8>, new: u8) {
        if let Some(image) = &self.fds_image
            && slot < FDS_SLOTS
            && old != Some(new)
            && usize::from(new) * 0x1000 >= image.len()
        {
            self.prg[image.len() + slot * 0x1000..][..0x1000].fill(0);
        }
    }

    /// An FDS tune's RAM as a song finds it.
    fn load_fds_ram(&mut self) {
        let Some(image) = &self.fds_image else {
            return;
        };
        let mut prg = image.to_vec();
        if self.bankswitched {
            prg.resize(image.len() + FDS_SLOTS * 0x1000, 0);
            for slot in 0..2 {
                let from = usize::from(self.initial_banks[6 + slot]) * 0x1000;
                if from < image.len() {
                    prg.copy_within(from..from + 0x1000, image.len() + slot * 0x1000);
                }
            }
        }
        self.prg = prg.into_boxed_slice();
    }

    /// An FDS tune's RAM, `$6000-$DFFF`: "this area is writable when the FDS
    /// expansion is enabled".
    fn write_fds_ram(&mut self, addr: u16, value: u8) {
        if self.fds_image.is_some()
            && let Some(off) = self.prg_offset(addr)
        {
            self.prg[off] = value;
        }
    }
}

impl Mapper for NsfMapper {
    fn caps(&self) -> MapperCaps {
        // The CPU-cycle clock counts the play period and drives the expansion
        // chips (the MMC5's envelope and length divider too, so no chip takes the
        // 2A03's frame events). Only the driver from before v3.8.0 used an IRQ.
        MapperCaps {
            cpu_cycle_hook: true,
            audio: self.exp_audio.is_some(),
            frame_event_hook: false,
            irq_source: self.legacy_period.is_some() || self.nsf2_file & NSF2_IRQ != 0,
        }
    }

    /// The bus keeps the player across a power cycle, there being no ROM to build another
    /// from: as after the file was opened, on the song it is at (v3.8.3).
    fn power_cycle(&mut self) {
        self.prepare_tune();
        self.build_driver();
    }

    fn drives_apu_window_reads(&self) -> bool {
        self.nsf2_file & NSF2_IRQ != 0
    }

    fn apu_window_read(&mut self, addr: u16) -> Option<u8> {
        let byte = self.apu_window_peek(addr);
        if addr == 0x401D && byte.is_some() {
            self.timer_flag = false;
        }
        byte
    }

    /// "`$401B` R/W, low 8 bits of counter reload"; "`$401C` R/W, high 8 bits"; "`$401D` R:
    /// bit 7 returns IRQ flag before clearing it. Bit 0 returns active status".
    fn apu_window_peek(&self, addr: u16) -> Option<u8> {
        if self.nsf2 & NSF2_IRQ == 0 {
            return None;
        }
        let [low, high] = self.timer_reload.to_le_bytes();
        match addr {
            0x401B => Some(low),
            0x401C => Some(high),
            0x401D => Some(u8::from(self.timer_flag) << 7 | u8::from(self.timer_active)),
            _ => None,
        }
    }

    /// The Namco 163's data port is the one read that changes something (v3.8.3).
    fn cpu_peek(&mut self, addr: u16) -> u8 {
        if let Some(exp) = self.exp_audio.as_mut()
            && let Some(byte) = exp.cpu_peek(addr)
        {
            return byte;
        }
        self.cpu_read(addr)
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        // Expansion-audio read ports (N163 data port `$4800-$4FFF`, MMC5
        // status `$5015`) take precedence over the default mapper read.
        if let Some(exp) = self.exp_audio.as_mut()
            && let Some(byte) = exp.cpu_read(addr)
        {
            return byte;
        }
        match addr {
            // Synthetic driver image.
            a if self.driver_image(a) => self.driver[usize::from(a - DRIVER_BASE)],
            REG_DUE => u8::from(self.play_due) << 7,
            0x6000..=0x7FFF => {
                if self.fds_image.is_some() {
                    return self.prg_offset(addr).map_or(0, |off| self.prg[off]);
                }
                self.wram[(addr - 0x6000) as usize]
            }
            // Interrupt vectors point at the driver, overriding any PRG bytes.
            0xFFFE | 0xFFFF if self.nsf2 & NSF2_IRQ != 0 => self.irq_vector[usize::from(addr & 1)],
            0xFFFA..=0xFFFF => {
                let vector = match (addr, self.legacy) {
                    (0xFFFC | 0xFFFD, _) => DRIVER_RESET,
                    (0xFFFA | 0xFFFB, false) if self.nsf2 & NSF2_INIT_RUNS != 0 => {
                        DRIVER_BASE + 0xB0
                    }
                    (_, false) => DRIVER_RTI,
                    (0xFFFA | 0xFFFB, true) => LEGACY_NMI,
                    (_, true) => LEGACY_IRQ,
                };
                vector.to_le_bytes()[usize::from(addr & 1)]
            }
            0x8000..=0xFFFF => self.prg_offset(addr).map_or(0, |o| match &self.fds_image {
                // Not RAM, so never what was written to the same bank elsewhere.
                Some(image) if addr >= 0xE000 => image[o],
                _ => self.prg[o],
            }),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            // NSF2's IRQ timer, and its vector, which no chip gets to see.
            0x401B..=0x401D | 0xFFFE | 0xFFFF if self.nsf2 & NSF2_IRQ != 0 => {
                let [low, high] = self.timer_reload.to_le_bytes();
                match addr {
                    0x401B => self.timer_reload = u16::from_le_bytes([value, high]),
                    0x401C => self.timer_reload = u16::from_le_bytes([low, value]),
                    0x401D => self.timer_active = value & 1 != 0,
                    _ => self.irq_vector[usize::from(addr & 1)] = value,
                }
            }
            0x401B..=0x401D => {}
            // 4 KiB bank registers for $8000-$FFFF (take priority over any
            // expansion-audio window — base NSFs bank only through here).
            0x5FF8..=0x5FFF if self.bankswitched => {
                let slot = usize::from(addr - 0x5FF8);
                self.blank_fds_page(slot + 2, Some(self.banks[slot]), value);
                self.banks[slot] = value;
            }
            // "Two additional registers at $5FF6 and $5FF7 control the banks
            // $6000-6FFF and $7000-7FFF respectively", on an FDS tune.
            0x5FF6..=0x5FF7 if self.bankswitched && self.fds_image.is_some() => {
                let slot = usize::from(addr - 0x5FF6);
                self.blank_fds_page(slot, self.fds_banks[slot], value);
                self.fds_banks[slot] = Some(value);
            }
            // Not for a tune under the old driver: the address meant nothing then.
            REG_START if !self.legacy => {
                self.play_started = true;
                self.play_phase = 0;
            }
            REG_DUE => self.play_due = core::mem::take(&mut self.play_again),
            REG_PREPARE => self.prepare_tune(),
            // The timer of the driver from before v3.8.0: `$5FF0` arms it, `$5FF1`
            // acknowledges its IRQ.
            0x5FF0 if self.legacy => {
                self.legacy_counter = 0;
                self.irq_pending = false;
            }
            0x5FF1 if self.legacy => self.irq_pending = false,
            0x6000..=0x7FFF if self.fds_image.is_some() => self.write_fds_ram(addr, value),
            0x6000..=0x7FFF => self.wram[(addr - 0x6000) as usize] = value,
            _ => {
                // Everything else is the expansion chips', where there are any. An
                // FDS tune's RAM takes what no chip did: the page lets a player
                // keep another chip's register writes out of it.
                let taken = self
                    .exp_audio
                    .as_mut()
                    .is_some_and(|exp| exp.cpu_write(addr, value));
                if !taken && (0x8000..=0xDFFF).contains(&addr) {
                    self.write_fds_ram(addr, value);
                }
            }
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        // `$6000-$7FFF` is the runtime's 8 KiB WRAM and always mapped, although
        // `sram()` is empty (nothing here is battery-backed). So this board does
        // NOT take v2.7.2's "no save RAM -> the window floats" default; it did in
        // the first cut, and a tune's RAM read the bus latch (PR #550).
        {
            // The driver image IS mapped in $4020-$5FFF, so the bus must use our
            // real bytes there (not open bus). Everything else in that window is
            // unmapped (open bus) -- including the bank registers $5FF8-$5FFF,
            // which are write-only: the NSF spec's readable-address list omits
            // them (v2.9.3; before, they read back as a mapped 0).
            if !(0x4020..=0x5FFF).contains(&addr) {
                return false;
            }
            if self.driver_image(addr) || addr == REG_DUE {
                return false;
            }
            // The expansion chips' read ports are mapped when the chip is there.
            if self
                .exp_audio
                .as_ref()
                .is_some_and(|exp| exp.drives_read(addr))
            {
                return false;
            }
            true
        }
    }

    fn notify_cpu_cycle(&mut self) {
        if let Some(exp) = self.exp_audio.as_mut() {
            exp.clock();
        }
        if self.play_started {
            self.play_phase += 1_000_000;
            if self.play_phase >= self.play_period {
                self.play_phase -= self.play_period;
                self.play_again = self.play_due && self.nsf2 & NSF2_INIT_RUNS != 0;
                self.play_due = self.nsf2 & NSF2_NO_PLAY == 0;
            }
        }
        // "When the counter goes below 0 it will enable its IRQ flag, and be reloaded"; "if
        // inactive it will instead reload the counter on every cycle".
        if self.nsf2 & NSF2_IRQ != 0 {
            if self.timer_active && self.timer_counter != 0 {
                self.timer_counter -= 1;
            } else {
                self.timer_flag |= self.timer_active;
                self.timer_counter = self.timer_reload;
            }
        }
        if self.legacy
            && let Some(period) = self.legacy_period
        {
            self.legacy_counter += 1;
            if self.legacy_counter >= period {
                self.legacy_counter = 0;
                self.irq_pending = true;
            }
        }
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending || self.timer_flag
    }

    fn mix_audio(&mut self) -> i32 {
        self.exp_audio.as_mut().map_or(0, NsfExpansion::mix)
    }

    fn ppu_read(&mut self, _addr: u16) -> u8 {
        // No CHR: NSF files carry no graphics. Reads return open-bus-ish 0.
        0
    }

    fn ppu_peek(&self, _addr: u16) -> u8 {
        // No CHR: NSF files carry no graphics. Reads return open-bus-ish 0.
        0
    }

    fn ppu_write(&mut self, _addr: u16, _value: u8) {}

    fn current_mirroring(&self) -> Mirroring {
        Mirroring::Horizontal
    }

    fn nsf_song_count(&self) -> u8 {
        self.total_songs
    }

    fn nsf_current_song(&self) -> u8 {
        self.current_song
    }

    fn nsf_set_song(&mut self, song: u8) -> bool {
        self.set_song(song);
        true
    }

    fn save_state(&self) -> Vec<u8> {
        // v1: version(1) + song(1) + bank registers(8) + work RAM(8 KiB).
        // v2 (a file with expansion audio): the same + chips present(1).
        // v3 (v3.8.0, every file): the v1 layout, then
        //   $5FF6-$5FF7 banks(2) + flags(1) + play phase(8) + old driver's
        //   counter(4) + chips present(1) + the chips' own state
        //   ([`NsfExpansion::save_state`]) + on an FDS tune its RAM, to the end.
        // v4 (v3.8.3): v3 with flag bit 6, NSF2's features in force, and then before the
        //   FDS RAM the IRQ device: reload(2) + counter(2) + active, flag and
        //   second PLAY due(1) + vector(2). The work RAM has the program in it, where it is there.
        let mut out = Vec::with_capacity(STATE_V3_FIXED + self.wram.len());
        out.push(4);
        out.push(self.current_song);
        out.extend_from_slice(&self.banks);
        out.extend_from_slice(self.wram.as_ref());
        out.extend(self.fds_banks.map(|bank| bank.unwrap_or(0)));
        out.push(
            u8::from(self.play_started)
                | u8::from(self.play_due) << 1
                | u8::from(self.legacy) << 2
                | u8::from(self.irq_pending) << 3
                | u8::from(self.fds_banks[0].is_some()) << 4
                | u8::from(self.fds_banks[1].is_some()) << 5
                | u8::from(self.nsf2 != 0) << 6,
        );
        out.extend_from_slice(&self.play_phase.to_le_bytes());
        out.extend_from_slice(&self.legacy_counter.to_le_bytes());
        if let Some(exp) = self.exp_audio.as_ref() {
            exp.save_state(&mut out);
        } else {
            out.push(0);
        }
        if self.nsf2 != 0 {
            out.extend_from_slice(&self.timer_reload.to_le_bytes());
            out.extend_from_slice(&self.timer_counter.to_le_bytes());
            out.push(
                u8::from(self.timer_active)
                    | u8::from(self.timer_flag) << 1
                    | u8::from(self.play_again) << 2,
            );
            out.extend_from_slice(&self.irq_vector);
        }
        if self.fds_image.is_some() {
            out.extend_from_slice(&self.prg);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        // v1 is a base-2A03 file's and v2 an expansion file's, up to v3.7.6; only
        // the one that matches this file loads (ADR 0042).
        let version = data.first().copied().unwrap_or(0);
        let old = if self.exp_audio.is_some() { 2 } else { 1 };
        if version == 3 || version == 4 {
            self.load_v3(data)?;
        } else if version == old {
            self.load_legacy(data)?;
        } else {
            return Err(MapperError::UnsupportedVersion(version));
        }
        if version != 4 {
            // What such a state shows there is the program, whatever was written.
            self.program_into_wram();
        }
        // A corrupt state must not name a song the file does not have.
        self.current_song = data[1].min(self.total_songs.saturating_sub(1));
        self.banks.copy_from_slice(&data[2..10]);
        self.build_driver();
        Ok(())
    }
}

/// The 4 KiB slots of an FDS tune's RAM, `$6000-$DFFF`.
const FDS_SLOTS: usize = 8;

/// Length of a v1 state, and of what v3 has besides the work RAM, the chips and an
/// FDS tune's RAM.
const STATE_V1_LEN: usize = 2 + 8 + 0x2000;
const STATE_V3_FIXED: usize = 2 + 8 + 2 + 1 + 8 + 4 + 1;
/// NSF2's IRQ device in a v4 state.
const STATE_NSF2_LEN: usize = 2 + 2 + 1 + 2;

impl NsfMapper {
    /// A v3 or v4 state but for the song and the banks. Changes nothing if it refuses.
    fn load_v3(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let short = |expected| MapperError::WrongLength {
            expected,
            got: data.len(),
        };
        let chips_at = STATE_V1_LEN + 2 + 1 + 8 + 4;
        let Some(chips) = data.get(chips_at..).filter(|c| !c.is_empty()) else {
            return Err(short(chips_at + 1));
        };
        let (exp, used) = match NsfExpansion::from_bits(self.expansion) {
            Some(exp) => exp.load_state(chips).map(|(exp, used)| (Some(exp), used))?,
            None if chips[0] == 0 => (None, 1),
            None => return Err(wrong_chips(chips[0], 0)),
        };
        let play_phase = u64::from_le_bytes(
            data[STATE_V1_LEN + 3..STATE_V1_LEN + 11]
                .try_into()
                .expect("eight bytes"),
        );
        let legacy_counter = u32::from_le_bytes(
            data[STATE_V1_LEN + 11..chips_at]
                .try_into()
                .expect("four bytes"),
        );
        let flags = data[STATE_V1_LEN + 2];
        let [started, due, legacy, irq] = [0x01, 0x02, 0x04, 0x08].map(|bit| flags & bit != 0);
        // Only what the player can be in. Each clock's count is 0 unless it runs, and
        // below its period. The old driver never ran on the PAL console
        // ([`Self::load_legacy`]), nor with the new clock.
        let old_period = self.legacy_period.filter(|_| legacy);
        let fds_banks = [0, 1].map(|slot| {
            let bank = data[STATE_V1_LEN + slot];
            (flags & 0x10 << slot != 0).then_some(bank).ok_or(bank)
        });
        let fds_banked = self.bankswitched && self.fds_image.is_some();
        // Of v3.8.2 or before: the tune was played as one of version 1 is, and goes on so.
        let nsf2 = if flags & 0x40 != 0 { self.nsf2_file } else { 0 };
        let period = if data[0] == 3 {
            self.play_period_v3
        } else {
            self.play_period
        };
        let possible = flags & 0x80 == 0
            && (flags & 0x40 == 0 || (data[0] == 4 && self.nsf2_file != 0))
            && !(due && nsf2 & NSF2_NO_PLAY != 0)
            && !(legacy && nsf2 != 0)
            && fds_banks
                .iter()
                .all(|bank| bank.map_or_else(|b| b == 0, |_| fds_banked))
            && !(legacy && (self.pal || started))
            && (started || !due)
            && !(irq && old_period.is_none())
            && play_phase < if started { period } else { 1 }
            && legacy_counter < old_period.unwrap_or(1);
        if !possible {
            return Err(MapperError::Invalid(format!(
                "NSF player state: flags {flags:#04x}, counts {play_phase} and {legacy_counter}"
            )));
        }
        let (device, ram) = if nsf2 == 0 {
            (None, &chips[used..])
        } else {
            let Some((device, ram)) = chips[used..].split_first_chunk::<STATE_NSF2_LEN>() else {
                return Err(short(chips_at + used + STATE_NSF2_LEN));
            };
            let timer =
                nsf2 & NSF2_IRQ != 0 || (device[..4] == [0; 4] && device[4].trailing_zeros() >= 2);
            let again = device[4] & 0x04 == 0 || (due && nsf2 & NSF2_INIT_RUNS != 0);
            if device[4] & !0x07 != 0 || !timer || !again {
                return Err(MapperError::Invalid("NSF2 timer state".into()));
            }
            (Some(*device), ram)
        };
        let ram_len = self.fds_image.as_ref().map_or(0, |_| self.prg.len());
        if ram.len() != ram_len {
            return Err(short(data.len() - ram.len() + ram_len));
        }
        self.wram.copy_from_slice(&data[10..STATE_V1_LEN]);
        self.fds_banks = fds_banks.map(Result::ok);
        self.play_started = started;
        self.play_due = due;
        self.nsf2 = nsf2;
        let [r0, r1, c0, c1, bits, v0, v1] = device.unwrap_or_default();
        self.timer_reload = u16::from_le_bytes([r0, r1]);
        self.timer_counter = u16::from_le_bytes([c0, c1]);
        self.timer_active = bits & 1 != 0;
        self.timer_flag = bits & 2 != 0;
        self.play_again = bits & 4 != 0;
        self.irq_vector = [v0, v1];
        self.legacy = legacy;
        self.irq_pending = irq;
        // Of an old state it may be past the file's own period.
        self.play_phase = play_phase % self.play_period;
        self.legacy_counter = legacy_counter;
        self.exp_audio = exp;
        if self.fds_image.is_some() {
            self.prg = ram.into();
        }
        Ok(())
    }

    /// A v1 or v2 state but for the song and the banks: the CPU is in the driver of
    /// that time, which then runs on until the next reset or track change. The
    /// expansion chips were not in it, so they start silent, and the play timer's
    /// phase was not either, so it starts over, as they did then.
    ///
    /// Not for a PAL tune. It ran on the NTSC console then, and the rest of the state
    /// is that console's: it would leave a PAL CPU with an NTSC picture unit.
    fn load_legacy(&mut self, data: &[u8]) -> Result<(), MapperError> {
        if self.pal {
            return Err(MapperError::Invalid(
                "this state is of a PAL tune on the NTSC console (v3.7.6 or earlier)".into(),
            ));
        }
        let expected = STATE_V1_LEN + usize::from(data[0] == 2);
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        let exp = NsfExpansion::from_bits(self.expansion);
        if let Some(exp) = exp.as_ref()
            && exp.presence_bits() != data[STATE_V1_LEN]
        {
            return Err(wrong_chips(data[STATE_V1_LEN], exp.presence_bits()));
        }
        let wram = &data[10..STATE_V1_LEN];
        if let Some(image) = &self.fds_image {
            // `$6000-$7FFF` was work RAM apart from the program: the two slots' own
            // pages, or, in one piece, what the program leaves free.
            let mut prg = image.to_vec();
            if self.bankswitched {
                prg.extend_from_slice(wram);
                prg.resize(image.len() + FDS_SLOTS * 0x1000, 0);
                self.fds_banks = [None; 2];
            } else {
                // Before the program, and after it.
                let start = usize::from(self.load_addr.saturating_sub(0x6000)).min(wram.len());
                let end = start.saturating_add(self.program_len).min(wram.len());
                prg[..start].copy_from_slice(&wram[..start]);
                prg[end..wram.len()].copy_from_slice(&wram[end..]);
            }
            self.prg = prg.into_boxed_slice();
        }
        self.wram.copy_from_slice(wram);
        self.exp_audio = exp;
        self.play_started = false;
        self.play_due = false;
        self.play_phase = 0;
        self.legacy = true;
        self.legacy_counter = 0;
        self.irq_pending = false;
        self.nsf2 = 0;
        self.play_again = false;
        self.timer_active = false;
        self.timer_flag = false;
        Ok(())
    }
}

pub(crate) fn wrong_chips(found: u8, expected: u8) -> MapperError {
    MapperError::Invalid(format!(
        "NSF state with expansion chips {found:#04x} for a file with {expected:#04x}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal valid NSF: 1 song, load=$8000, init=$8000, play=$8003,
    /// non-bankswitched, a few bytes of "program".
    fn synth_nsf() -> Vec<u8> {
        let mut f = vec![0u8; NSF_HEADER_LEN];
        f[0..5].copy_from_slice(NSF_MAGIC);
        f[0x05] = 1; // version
        f[0x06] = 3; // total songs
        f[0x07] = 1; // starting song (1-based)
        f[0x08] = 0x00;
        f[0x09] = 0x80; // load $8000
        f[0x0A] = 0x00;
        f[0x0B] = 0x80; // init $8000
        f[0x0C] = 0x03;
        f[0x0D] = 0x80; // play $8003
        // program: RTS at init, RTS at play
        f.extend_from_slice(&[0x60, 0xEA, 0xEA, 0x60]);
        f
    }

    /// v3.8.3: of several chips each has its own ports and no mirrors, and an FDS tune's
    /// RAM all the rest; a chip alone still answers its mirrors.
    #[test]
    fn several_chips_keep_out_of_each_others_ports() {
        const VRC6: u8 = 0x01;
        const VRC7: u8 = 0x02;
        const N163: u8 = 0x10;
        const S5B: u8 = 0x20;
        let player = |chips: u8| {
            let mut f = synth_nsf();
            f[0x7B] = chips;
            NsfMapper::new(&parse_nsf(&f).expect("valid nsf"))
        };
        // What the chips hold after a write is what they held before it.
        let ignored = |chips: u8, addr: u16| {
            let mut m = player(chips);
            let before = m.save_state();
            m.cpu_write(addr, 0x3F);
            m.save_state() == before
        };
        for (chips, addr) in [
            (VRC6 | VRC7, 0x9004),
            (VRC6 | S5B, 0xB003),
            (VRC6 | S5B, 0xD000),
            (N163 | S5B, 0xF000),
        ] {
            assert!(ignored(chips, addr), "{chips:#x} at {addr:#x}");
        }
        assert!(
            !ignored(VRC6, 0x9004) && !ignored(S5B, 0xD000),
            "mirrors, alone"
        );
        // $9010 is the VRC7's, and $F800 the Namco 163's: the other chip sees nothing.
        let vrc6_alone = |m: &NsfMapper| {
            let mut out = Vec::new();
            m.exp_audio.as_ref().unwrap().save_state(&mut out);
            out
        };
        let mut both = player(VRC6 | VRC7);
        let mut one = player(VRC6 | VRC7);
        one.exp_audio.as_mut().unwrap().cpu_write(0x9010, 0);
        both.exp_audio.as_mut().unwrap().cpu_write(0x9010, 0x3F);
        let differ = vrc6_alone(&both)
            .iter()
            .zip(vrc6_alone(&one))
            .filter(|(a, b)| **a != *b)
            .count();
        assert_eq!(differ, 1, "the VRC7's address, and nothing of the VRC6");
        let mut m = player(N163 | S5B);
        m.cpu_write(0xC000, 0x00);
        let before = vrc6_alone(&m);
        m.cpu_write(0xF800, 0x55);
        let after = vrc6_alone(&m);
        assert_eq!(before.iter().zip(&after).filter(|(a, b)| a != b).count(), 1);
        for (chips, addr) in [(EXP_FDS | VRC6, 0x9020), (EXP_FDS | S5B, 0xC001)] {
            let mut m = player(chips);
            m.cpu_write(addr, 0x42);
            assert_eq!(m.cpu_read(addr), 0x42, "{addr:#x} is RAM");
        }
    }

    /// v3.8.3: a program that loads below `$8000` is in RAM there, like all of it.
    #[test]
    fn a_low_program_can_be_written_to() {
        let mut f = synth_nsf();
        f[0x09] = 0x7F; // load $7F00
        f.resize(NSF_HEADER_LEN + 0x300, 0xEA);
        let nsf = parse_nsf(&f).expect("valid nsf");
        let mut m = NsfMapper::new(&nsf);
        assert_eq!((m.cpu_read(0x7EFF), m.cpu_read(0x7F10)), (0, 0xEA));
        // A state of v3.8.2 has only zeros there, and showed the program.
        let mut old = m.save_state();
        old[0] = 3;
        old[10..STATE_V1_LEN].fill(0);
        m.cpu_write(0x7F10, 0x12);
        m.cpu_write(0x8010, 0x12);
        assert_eq!((m.cpu_read(0x7F10), m.cpu_read(0x8010)), (0x12, 0xEA));
        let state = m.save_state();
        let mut other = NsfMapper::new(&nsf);
        other.load_state(&state).expect("its own state");
        assert_eq!(other.cpu_read(0x7F10), 0x12);
        other.load_state(&old).expect("an older state");
        assert_eq!(other.cpu_read(0x7F10), 0xEA);
        m.cpu_write(REG_PREPARE, 0);
        assert_eq!(m.cpu_read(0x7F10), 0xEA, "each song finds it whole");
    }

    /// v3.8.4: the chunks behind the program are read, and one that the tune needs and this
    /// player does not have is a refusal, as in an `NSFe`.
    #[test]
    fn an_nsf_s_metadata_is_read() {
        let file = |version: u8, flags: u8, meta: &[u8]| {
            let mut f = synth_nsf();
            let len = u32::try_from(f.len() - NSF_HEADER_LEN)
                .unwrap()
                .to_le_bytes();
            f[0x05] = version;
            f[0x7C] = flags;
            f[0x7D..0x80].copy_from_slice(&len[..3]);
            f.extend_from_slice(meta);
            f
        };
        let chunk = |tag: &[u8; 4], body: &[u8]| {
            let mut c = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
            c.extend_from_slice(tag);
            c.extend_from_slice(body);
            c
        };
        let names = |nsf: &Nsf| [&nsf.song_name, &nsf.artist, &nsf.copyright].map(Clone::clone);
        let own = names(&parse_nsf(&synth_nsf()).unwrap());

        let auth = chunk(b"auth", b"A game\0Somebody\0A year\0me\0");
        let good = [auth.clone(), chunk(b"time", &[0; 4]), chunk(b"NEND", b"")].concat();
        for (version, flags) in [(1, 0), (2, 0), (2, NSF2_MANDATORY)] {
            let nsf = parse_nsf(&file(version, flags, &good)).unwrap();
            assert_eq!(names(&nsf), ["A game", "Somebody", "A year"].map(Box::from));
            assert_eq!(nsf.prg.len(), parse_nsf(&synth_nsf()).unwrap().prg.len());
        }
        // Strings that are not there leave the header's; an empty one is there.
        for (body, given) in [
            (&b"A game\0"[..], 1),
            (b"A game", 1),
            (b"A game\0Somebody\0", 2),
            (b"A game\0Somebody", 2),
            (b"", 0),
        ] {
            let mut f = file(2, 0, &chunk(b"auth", body));
            for (at, name) in [(0x0E, b"Title"), (0x2E, b"Maker"), (0x4E, b"Owner")] {
                f[at..at + 5].copy_from_slice(name);
            }
            let mut want = ["Title", "Maker", "Owner"];
            want[..given].copy_from_slice(&["A game", "Somebody"][..given]);
            assert_eq!(
                names(&parse_nsf(&f).unwrap()),
                want.map(Box::from),
                "{body:?}"
            );
        }
        let mut f = file(2, 0, &chunk(b"auth", b"\0Somebody\0\0"));
        for at in [0x0E, 0x2E, 0x4E] {
            f[at..at + 5].copy_from_slice(b"Named");
        }
        let nsf = parse_nsf(&f).unwrap();
        assert_eq!(names(&nsf), ["", "Somebody", ""].map(Box::from));
        // Unknown and mandatory, a VRC7 that is another chip, and a list cut short.
        let unknown = [auth, chunk(b"XTRA", &[1]), chunk(b"NEND", b"")].concat();
        let opll = chunk(b"VRC7", &[1]);
        let cut = &good[..good.len() - 9];
        for meta in [&unknown[..], &opll, cut] {
            assert!(parse_nsf(&file(2, NSF2_MANDATORY, meta)).is_err());
            // Not needed, or a version whose flags are ignored: it plays.
            assert!(parse_nsf(&file(2, 0, meta)).is_ok());
            assert!(parse_nsf(&file(1, NSF2_MANDATORY, meta)).is_ok());
        }
        // A list ends with its mark, whatever is behind that, or with the file: not inside a
        // chunk's head, however little of one is left.
        let time = chunk(b"time", &[0; 4]);
        assert!(parse_nsf(&file(2, NSF2_MANDATORY, &time)).is_ok());
        for left in 1..8 {
            let meta = [&time[..], &time[..left]].concat();
            assert!(
                parse_nsf(&file(2, NSF2_MANDATORY, &meta)).is_err(),
                "{left}"
            );
            assert!(parse_nsf(&file(2, 0, &meta)).is_ok(), "{left}");
            let ended = [&good[..], &time[..left]].concat();
            assert!(
                parse_nsf(&file(2, NSF2_MANDATORY, &ended)).is_ok(),
                "{left}"
            );
        }
        assert_eq!(
            names(&parse_nsf(&file(2, NSF2_MANDATORY, b"")).unwrap()),
            own
        );
        // A program longer than the file: cut short in version 2, once anything in version 1.
        let mut long = file(2, 0, b"");
        long[0x7F] = 1;
        assert!(parse_nsf(&long).is_err());
        long[0x05] = 1;
        assert!(parse_nsf(&long).is_ok());
    }

    /// v3.8.3: the program ends where the header says it does, and the flags count from
    /// version 2 on.
    #[test]
    fn an_nsf2_header() {
        let mut f = synth_nsf();
        // Bit 7 is `an_nsf_s_metadata_is_read`'s.
        f[0x7C] = 0x7F;
        f.extend_from_slice(b"metadata");
        assert_eq!(parse_nsf(&f).unwrap().nsf2, 0, "version 1");
        f[0x05] = 2;
        assert_eq!(parse_nsf(&f).unwrap().nsf2, NSF2_FEATURES);
        // The length counts in both versions, unlike the flags.
        for version in [1, 2] {
            f[0x05] = version;
            for (length, kept) in [(0, 12), (4, 4), (12, 12)] {
                f[0x7D] = length;
                let nsf = parse_nsf(&f).unwrap();
                assert_eq!(nsf.prg.len(), kept, "version {version}, {length}");
            }
        }
    }

    /// A state of the wrong length is told the right one, NSF2's timer included.
    #[test]
    fn a_state_of_an_nsf2_tune_has_one_length() {
        let mut f = synth_nsf();
        (f[0x05], f[0x7C]) = (2, NSF2_FEATURES);
        let mut m = NsfMapper::new(&parse_nsf(&f).expect("valid nsf"));
        let mut state = m.save_state();
        m.load_state(&state).expect("its own");
        let right = state.len();
        state.push(0);
        assert!(matches!(
            m.load_state(&state),
            Err(MapperError::WrongLength { expected, got }) if expected == right && got == right + 1
        ));
    }

    /// v3.8.3: a state of v3.8.2 goes on as the tune was played then, and the next song
    /// has the features.
    #[test]
    fn an_older_state_of_an_nsf2_tune() {
        let mut f = synth_nsf();
        (f[0x05], f[0x7C]) = (2, NSF2_FEATURES);
        let nsf = parse_nsf(&f).expect("valid nsf");
        let mut m = NsfMapper::new(&nsf);
        assert_eq!(vectors(&mut m)[0], DRIVER_BASE + 0xB0);
        m.cpu_write(0x401B, 0x34);
        m.cpu_write(0x401C, 0x12);
        m.cpu_write(0x401D, 1);
        m.cpu_write(0xFFFE, 0x77);
        for _ in 0..0x1300 {
            m.notify_cpu_cycle();
        }
        let state = m.save_state();
        let mut other = NsfMapper::new(&nsf);
        other.load_state(&state).expect("its own state");
        assert!(other.save_state() == state);
        assert_eq!(other.apu_window_read(0x401D), Some(0x81));
        assert_eq!(other.apu_window_read(0x401D), Some(0x01), "acknowledged");
        assert_eq!((other.cpu_read(0xFFFE), other.irq_pending()), (0x77, false));

        let mut old = state.clone();
        old[0] = 3;
        old[STATE_V1_LEN + 2] &= !0x40;
        old.truncate(old.len() - STATE_NSF2_LEN);
        other.load_state(&old).expect("an older state");
        assert_eq!(other.apu_window_peek(0x401B), None);
        assert_eq!(vectors(&mut other)[0], DRIVER_RTI);
        other.cpu_write(REG_PREPARE, 0);
        assert_eq!(vectors(&mut other)[0], DRIVER_BASE + 0xB0);

        for (at, value) in [
            (STATE_V1_LEN + 2, 0xC0),
            (state.len() - 3, 0x08),
            (state.len() - 3, 0x04),
        ] {
            let mut bad = state.clone();
            bad[at] = value;
            assert!(other.load_state(&bad).is_err(), "{at}");
        }
        assert!(
            NsfMapper::new(&parse_nsf(&synth_nsf()).unwrap())
                .load_state(&state)
                .is_err()
        );
    }

    /// v3.8.3: a debugger that looks at the Namco 163's port leaves its address alone.
    #[test]
    fn a_peek_leaves_the_namco_163_where_it_was() {
        let mut f = synth_nsf();
        f[0x7B] = 0x10;
        let mut m = NsfMapper::new(&parse_nsf(&f).unwrap());
        m.cpu_write(0xF800, 0x80); // address 0, stepping on
        for v in [0x11, 0x22, 0x33] {
            m.cpu_write(0x4800, v);
        }
        m.cpu_write(0xF800, 0x80);
        for want in [0x11, 0x22, 0x33] {
            assert_eq!(m.cpu_peek(0x4800), want);
            assert_eq!(m.cpu_peek(0x4800), want);
            assert_eq!(m.cpu_read(0x4800), want);
        }
    }

    #[test]
    fn parses_header_fields() {
        let nsf = parse_nsf(&synth_nsf()).expect("valid nsf");
        assert_eq!(nsf.total_songs, 3);
        assert_eq!(nsf.starting_song, 1);
        assert_eq!(nsf.load_addr, 0x8000);
        assert_eq!(nsf.init_addr, 0x8000);
        assert_eq!(nsf.play_addr, 0x8003);
        assert!(!nsf.bankswitched);
    }

    /// The NSF runtime gives every tune 8 KiB of WRAM at `$6000-$7FFF`, and
    /// `sram()` stays empty because nothing there is battery-backed. v2.7.2's
    /// first cut floated the window whenever `sram()` was empty, so a tune's
    /// RAM reads returned the bus latch (PR #550, Copilot). The iNES sweep in
    /// `tests/prg_ram_window_open_bus.rs` never builds an NSF, which is why it
    /// did not see this.
    #[test]
    fn wram_window_is_mapped_and_holds_data() {
        let nsf = parse_nsf(&synth_nsf()).expect("valid nsf");
        let mut m = NsfMapper::new(&nsf);
        assert!(m.sram().is_empty(), "NSF WRAM is not save RAM");
        // Both address bytes fold into the pattern, so a stuck page reads wrong.
        let pattern = |a: u16| {
            let [lo, hi] = a.to_le_bytes();
            lo ^ hi ^ 0x5A
        };
        for a in 0x6000u16..=0x7FFF {
            m.cpu_write(a, pattern(a));
        }
        for a in 0x6000u16..=0x7FFF {
            assert!(!m.cpu_read_unmapped(a), "${a:04X} must stay mapped");
            assert_eq!(m.cpu_read(a), pattern(a), "${a:04X}");
        }
    }

    /// `$5FF8-$5FFF` are write-only bank registers: the NSF spec's list of
    /// readable addresses (`nesdev_wiki/output/NSF.md`, "Summary of Addresses")
    /// omits them, and only lists them as writable "if bankswitching is
    /// enabled". A read there must float (open bus), bankswitched or not.
    /// Until v2.9.3 the board reported them mapped and returned 0, so the bus
    /// latched 0 (review thread on #44).
    #[test]
    fn bank_register_window_reads_as_open_bus() {
        let plain = parse_nsf(&synth_nsf()).expect("valid nsf");
        let mut f = synth_nsf();
        f[0x70..0x78].copy_from_slice(&[0, 1, 2, 3, 4, 5, 6, 7]);
        let banked = parse_nsf(&f).expect("valid bankswitched nsf");
        assert!(banked.bankswitched);
        for nsf in [&plain, &banked] {
            let m = NsfMapper::new(nsf);
            for a in 0x5FF8u16..=0x5FFF {
                assert!(
                    m.cpu_read_unmapped(a),
                    "${a:04X} (banked={})",
                    nsf.bankswitched
                );
            }
        }
    }

    #[test]
    fn rejects_bad_magic() {
        let mut f = synth_nsf();
        f[1] = b'X';
        assert!(parse_nsf(&f).is_err());
    }

    fn vectors(m: &mut NsfMapper) -> [u16; 3] {
        [0xFFFAu16, 0xFFFC, 0xFFFE].map(|a| u16::from_le_bytes([m.cpu_read(a), m.cpu_read(a + 1)]))
    }

    #[test]
    fn driver_vectors_point_into_driver() {
        let nsf = parse_nsf(&synth_nsf()).expect("valid nsf");
        let mut m = NsfMapper::new(&nsf);
        assert_eq!(vectors(&mut m), [DRIVER_RTI, DRIVER_RESET, DRIVER_RTI]);
        assert_eq!(m.cpu_read(DRIVER_RTI), 0x40);
        // The jumps and calls land where the listing says: JSR init and play,
        // JMP to the wait.
        for (at, target) in [(0x5191, 0x8000), (0x519F, 0x8003), (0x51A2, 0x5197)] {
            let op = [0u16, 1, 2].map(|i| m.cpu_read(at + i));
            assert!(matches!(op[0], 0x20 | 0x4C), "${at:04X}");
            assert_eq!(u16::from_le_bytes([op[1], op[2]]), target, "${at:04X}");
        }
    }

    #[test]
    fn track_select_patches_driver_and_clamps() {
        let nsf = parse_nsf(&synth_nsf()).expect("valid nsf");
        let mut m = NsfMapper::new(&nsf);
        let operand = DRIVER_BASE + 0x8C;
        assert_eq!(m.cpu_read(operand - 1), 0xA9, "LDA #song");
        m.set_song(2);
        assert_eq!(m.current_song(), 2);
        assert_eq!(m.cpu_read(operand), 2);
        // Clamp: only 3 songs (0..=2), so 9 -> 2.
        m.set_song(9);
        assert_eq!(m.current_song(), 2);
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn a_restore_leaves_no_fds_sound_behind() {
        // A load puts every chip register back, so no volume of the running tune
        // (nor the gain its output had latched) may survive one of a state from
        // before it, and the next register write sounds as it would on a file just
        // opened.
        let mut file = synth_nsf();
        file[0x7B] = 0x04; // FDS
        let play = |m: &mut NsfMapper| {
            for (addr, value) in [
                (0x4089u16, 0x80u8),
                (0x4040, 0x3F),
                (0x4089, 0x00),
                (0x4083, 0x80), // halted at position 0, which holds $4040
                (0x4080, 0xA0), // gain 32
            ] {
                m.cpu_write(addr, value);
            }
            for _ in 0..32 {
                m.notify_cpu_cycle();
            }
            m.mix_audio()
        };
        let mut nsf = NsfMapper::new(&parse_nsf(&file).expect("the NSF opens"));
        let blob = nsf.save_state();
        assert_eq!(nsf.mix_audio(), 0);
        let loud = play(&mut nsf);
        assert_ne!(loud, 0);
        nsf.load_state(&blob).expect("its own state loads");
        assert_eq!(nsf.mix_audio(), 0, "nothing left over");
        assert_eq!(nsf.save_state(), blob);
        assert_eq!(play(&mut nsf), loud, "and the chip plays again");
    }

    #[test]
    fn save_state_round_trips() {
        let nsf = parse_nsf(&synth_nsf()).expect("valid nsf");
        let mut m = NsfMapper::new(&nsf);
        m.set_song(1);
        m.cpu_write(0x6000, 0xAB);
        let blob = m.save_state();
        let mut m2 = NsfMapper::new(&nsf);
        m2.load_state(&blob).expect("round trip");
        assert_eq!(m2.current_song(), 1);
        assert_eq!(m2.cpu_read(0x6000), 0xAB);
    }

    /// Every chip, and the player's own counters, come back from a state.
    #[test]
    fn save_state_keeps_every_chip_and_the_play_phase() {
        for chip in [0x01u8, 0x02, 0x04, 0x08, 0x10, 0x20, 0x3F] {
            let mut f = synth_nsf();
            f[0x7B] = chip;
            f.resize(0x80 + 0x2000, 0);
            let nsf = parse_nsf(&f).expect("valid nsf");
            let mut m = NsfMapper::new(&nsf);
            m.cpu_write(REG_PREPARE, 0);
            m.cpu_write(REG_START, 0);
            for (addr, value) in [
                (0x9000u16, 0x7Fu8),
                (0x9001, 0x35),
                (0x9002, 0x81),
                (0x9010, 0x30),
                (0x9030, 0x21),
                (0x4089, 0x80),
                (0x4041, 0x2A),
                (0x4089, 0x00),
                (0x4080, 0x95),
                (0x4082, 0x40),
                (0x4083, 0x04),
                (0x5015, 0x01),
                (0x5003, 0x12),
                (0x5205, 7),
                (0x5C01, 0x5A),
                (0xF800, 0x85),
                (0x4800, 0x42),
                (0xC000, 0x08),
                (0xE000, 0x0F),
                (0x6123, 0xAB),
            ] {
                m.cpu_write(addr, value);
            }
            for _ in 0..40_001 {
                m.notify_cpu_cycle();
            }
            assert!(m.play_due);
            // In the middle of an FDS wave, so the output still has the gain before;
            // and the VRC7's silence bit, where no 5B takes the write.
            m.cpu_write(0x4080, 0x85);
            m.cpu_write(0xE000, 0x40);
            let blob = m.save_state();
            assert_eq!(blob[0], 4);
            let mut m2 = NsfMapper::new(&nsf);
            assert_ne!(m2.save_state(), blob);
            m2.load_state(&blob).expect("its own state loads");
            assert_eq!(m2.save_state(), blob, "chips {chip:#04x}");
            for _ in 0..3000 {
                m.notify_cpu_cycle();
                m2.notify_cpu_cycle();
                assert_eq!(m.mix_audio(), m2.mix_audio(), "chips {chip:#04x}");
            }
            // A damaged one is refused and changes nothing.
            let running = m2.save_state();
            let mut bad = vec![blob[..blob.len() - 1].to_vec(), [&blob[..], &[0]].concat()];
            for at in [STATE_V1_LEN + 2 + 1 + 8 + 4, STATE_V1_LEN + 10] {
                bad.push(blob.clone());
                bad.last_mut().expect("pushed")[at] ^= 0x80;
            }
            if chip & 0x01 != 0 {
                // The saw's step, 0 to 13: presence, `$9003`, two pulses, six of its own.
                let step = STATE_V1_LEN + 2 + 1 + 8 + 4 + 1 + 1 + 7 + 7 + 6;
                for value in [14, 0xFF] {
                    bad.push(blob.clone());
                    bad.last_mut().expect("pushed")[step] = value;
                }
            }
            for (case, bad) in bad.iter().enumerate() {
                assert!(
                    m2.load_state(bad).is_err(),
                    "chips {chip:#04x}, case {case}"
                );
                assert_eq!(m2.save_state(), running);
            }
        }
    }

    /// A state from v3.7.6 or earlier: its CPU is in the driver of that time, so that
    /// image and its vectors come back with it, until the next song.
    #[test]
    fn a_state_from_before_v3_8_0_brings_its_driver() {
        /// Header bytes, version, the NMI or IRQ entry's JSR play.
        type Case = (&'static [(usize, u8)], u8, u16);
        let cases: [Case; 5] = [
            (&[], 1, LEGACY_NMI + 5),
            (&[(0x6E, 0x20), (0x6F, 0x4E)], 1, LEGACY_IRQ + 8),
            (&[(0x7A, 2)], 1, LEGACY_IRQ + 8),
            // A dual tune whose PAL speed is 16,639 us, which was the picture's.
            (&[(0x78, 0xFF), (0x79, 0x40), (0x7A, 2)], 1, LEGACY_NMI + 5),
            (&[(0x7B, 4), (0x70, 1)], 2, LEGACY_NMI + 5),
        ];
        for (header, version, call) in cases {
            let mut f = synth_nsf();
            for &(at, value) in header {
                f[at] = value;
            }
            let nsf = parse_nsf(&f).expect("valid nsf");
            let mut old = vec![version, 1];
            old.extend_from_slice(&nsf.initial_banks);
            old.resize(STATE_V1_LEN, 0);
            old[10 + 0x1234] = 0xAB;
            if version == 2 {
                old.push(0x04);
            }
            let mut m = NsfMapper::new(&nsf);
            m.cpu_write(REG_START, 0);
            m.load_state(&old).expect("an old state loads");
            assert_eq!(m.current_song(), 1);
            assert_eq!(vectors(&mut m), [LEGACY_NMI, DRIVER_RESET, LEGACY_IRQ]);
            assert_eq!(m.cpu_read(0x7234), 0xAB);
            let play = [0u16, 1, 2].map(|i| m.cpu_read(call + i));
            assert_eq!(play, [0x20, 0x03, 0x80], "{header:?}");
            // LDX #region, which an INIT yet to run finds in X: 1 for a dual tune then,
            // though it plays as NTSC now.
            let ldx = DRIVER_BASE + if call < LEGACY_IRQ { 0x0C } else { 0x07 };
            let region = u8::from(header.contains(&(0x7A, 2)));
            assert_eq!(
                [0, 1].map(|i| m.cpu_read(ldx + i)),
                [0xA2, region],
                "{header:?}"
            );
            // Its timer, for a tune that had one: 20,000 us, or the 19,997 us a dual
            // tune was given, in NTSC cycles.
            let period = match header.first() {
                Some((0x6E, _)) => Some(35_795),
                Some((0x7A, _)) => Some(35_790),
                _ => None,
            };
            assert_eq!(m.legacy_period, period);
            let cycles = (1..=40_000).find(|_| {
                m.notify_cpu_cycle();
                m.irq_pending()
            });
            assert_eq!(cycles, period);
            assert!(!m.play_due, "only one of the two clocks runs");
            m.cpu_write(0x5FF1, 0);
            assert!(!m.irq_pending());
            // It survives a state of today's, and ends with the next song.
            let again = m.save_state();
            let mut m2 = NsfMapper::new(&nsf);
            m2.load_state(&again).expect("loads");
            assert_eq!(vectors(&mut m2)[0], LEGACY_NMI);
            assert_eq!(m2.cpu_read(0x7234), 0xAB);
            assert_eq!(m2.save_state(), again);
            m2.cpu_write(REG_PREPARE, 0);
            assert_eq!(vectors(&mut m2)[0], DRIVER_RTI);
            assert_eq!(m2.cpu_read(0x7234), 0);
        }
        // A PAL tune's is of another console.
        let mut pal = synth_nsf();
        pal[0x7A] = 1;
        let mut m = NsfMapper::new(&parse_nsf(&pal).expect("valid nsf"));
        let mut old = vec![0u8; STATE_V1_LEN];
        old[0] = 1;
        assert!(matches!(m.load_state(&old), Err(MapperError::Invalid(_))));
        // The version has to be the file's.
        let mut m = NsfMapper::new(&parse_nsf(&synth_nsf()).expect("valid nsf"));
        for version in [0, 2, 5] {
            let mut blob = vec![0u8; STATE_V1_LEN];
            blob[0] = version;
            assert!(matches!(
                m.load_state(&blob),
                Err(MapperError::UnsupportedVersion(_))
            ));
        }
    }

    /// A state is untrusted. Every combination of the flags byte, against a tune with
    /// the old timer, one without, and a PAL one: what loads is exactly what the
    /// player can be in, and a refusal leaves it as it was.
    #[test]
    fn a_state_with_impossible_flags_is_refused() {
        for (header, timer, pal) in [
            (&[][..], false, false),
            (&[(0x6E, 0x20), (0x6F, 0x4E)][..], true, false),
            (&[(0x7A, 1)][..], true, true),
            (&[(0x7B, EXP_FDS), (0x70, 1)][..], false, false),
        ] {
            let banked = header[..].first() == Some(&(0x7B, EXP_FDS));
            let mut f = synth_nsf();
            for &(at, value) in header {
                f[at] = value;
            }
            let nsf = parse_nsf(&f).expect("valid nsf");
            let load = |flags: u8, phase: u64, counter: u32| {
                let mut blob = NsfMapper::new(&nsf).save_state();
                blob[1] = 2;
                blob[10] = 0xAB;
                blob[STATE_V1_LEN + 2] = flags;
                blob[STATE_V1_LEN + 3..][..8].copy_from_slice(&phase.to_le_bytes());
                blob[STATE_V1_LEN + 11..][..4].copy_from_slice(&counter.to_le_bytes());
                let mut m = NsfMapper::new(&nsf);
                m.cpu_write(0x6001, 0x77);
                let before = m.save_state();
                let loaded = m.load_state(&blob);
                let expected = if loaded.is_ok() { blob } else { before };
                assert_eq!(m.save_state(), expected, "{flags:#04x}");
                loaded.is_ok()
            };
            for flags in 0..=0xFFu8 {
                // Bits 4 and 5: the tune has set $5FF6, $5FF7.
                let possible = (banked || flags & 0x30 == 0)
                    && match flags & !0x30 {
                        // Before INIT returns; after it; with a PLAY due.
                        0b0000 | 0b0001 | 0b0011 => true,
                        // The old driver, and its timer's IRQ.
                        0b0100 => !pal,
                        0b1100 => timer && !pal,
                        _ => false,
                    };
                assert_eq!(load(flags, 0, 0), possible, "{header:?} {flags:#04x}");
            }
            // The two counts: each only while its clock runs, and below its period.
            assert!(load(1, 12_345, 0));
            assert!(!load(0, 12_345, 0));
            assert!(!load(1, u64::MAX, 0));
            assert!(!load(1, 0, 1));
            assert_eq!(load(4, 0, 35_794), timer && !pal);
            assert!(!load(4, 0, 35_795));
        }
    }

    /// "Writes may be mirrored if the same bank is used in multiple places [...] It is
    /// a side effect, not a supported feature": not here, as far as the tune did not
    /// map the bank twice itself. And a bank past the file's end is blank RAM.
    #[test]
    fn an_fds_tunes_ram_is_apart_from_its_code() {
        // Five banks, each filled with $B0 and its number; the header maps bank 0 at
        // $6000, $7000, $8000, $E000 and $F000, as one that leaves $076/$077 out does.
        let mut f = synth_nsf();
        f[0x7B] = EXP_FDS;
        f[0x71..0x74].copy_from_slice(&[1, 2, 3]);
        f.truncate(0x80);
        for bank in 0xB0..0xB5 {
            f.resize(f.len() + 0x1000, bank);
        }
        let nsf = parse_nsf(&f).expect("valid nsf");
        let mut m = NsfMapper::new(&nsf);
        let see = |m: &mut NsfMapper| [0x6000, 0x7000, 0x8000, 0xE000].map(|a| m.cpu_read(a));
        assert_eq!(see(&mut m), [0xB0; 4]);
        m.cpu_write(0x6000, 1);
        m.cpu_write(0x7000, 2);
        assert_eq!(see(&mut m), [1, 2, 0xB0, 0xB0]);
        // A bank the tune maps is the bank: the write stays in it. Never at $E000.
        m.cpu_write(0x5FF6, 4);
        m.cpu_write(0x6000, 3);
        m.cpu_write(0x5FFB, 4);
        m.cpu_write(0x5FFE, 4);
        assert_eq!([0x6000, 0xB000].map(|a| m.cpu_read(a)), [3, 3]);
        assert_eq!(m.cpu_read(0xE000), 0xB4);
        // Past the end: blank, writable, and not cleared by selecting it again.
        for (reg, at) in [(0x5FF7, 0x7000), (0x5FFC, 0xC000)] {
            m.cpu_write(reg, 9);
            assert_eq!(m.cpu_read(at), 0);
            m.cpu_write(at, 0x55);
            m.cpu_write(reg, 9);
            assert_eq!(m.cpu_read(at), 0x55);
        }
        // All of it is in the state, whose size does not depend on it.
        let state = m.save_state();
        let mut again = NsfMapper::new(&nsf);
        assert_eq!(again.save_state().len(), state.len());
        again.load_state(&state).expect("loads");
        assert_eq!(again.save_state(), state);
        let found = [0x6000, 0x7000, 0x8000, 0xB000, 0xC000, 0xE000].map(|a| again.cpu_read(a));
        assert_eq!(found, [3, 0x55, 0xB0, 3, 0x55, 0xB4]);
        // The next song starts from the file.
        again.cpu_write(REG_PREPARE, 0);
        assert_eq!(see(&mut again), [0xB0; 4]);
        assert_eq!(again.cpu_read(0xC000), 0xB0);
    }

    /// An old tune's write to what is now the player's own register does nothing, as
    /// then: the two clocks never run together.
    #[test]
    fn the_old_driver_cannot_start_the_new_clock() {
        let nsf = parse_nsf(&synth_nsf()).expect("valid nsf");
        let mut old = vec![0u8; STATE_V1_LEN];
        old[0] = 1;
        let mut m = NsfMapper::new(&nsf);
        m.load_state(&old).expect("an old state loads");
        m.cpu_write(REG_START, 0);
        assert!(!m.play_started);
        // And nothing of it is left after the next song has started.
        m.cpu_write(REG_PREPARE, 0);
        m.cpu_write(REG_START, 0);
        assert!(m.play_started);
        assert_eq!(m.cpu_read(DRIVER_BASE), 0);
    }

    /// On an FDS tune in one piece the work RAM was wherever the program is not,
    /// before and after it.
    #[test]
    fn an_old_fds_state_keeps_the_ram_around_the_program() {
        let mut f = synth_nsf();
        f[0x7B] = EXP_FDS;
        f[0x08..0x0E].copy_from_slice(&[0x00, 0x68, 0x00, 0x68, 0x03, 0x68]);
        let nsf = parse_nsf(&f).expect("valid nsf");
        let mut old = vec![0xAB; STATE_V1_LEN + 1];
        (old[0], old[1]) = (2, 0);
        old[STATE_V1_LEN] = EXP_FDS;
        let mut m = NsfMapper::new(&nsf);
        m.load_state(&old).expect("an old state loads");
        for addr in 0x6000..=0x7FFF {
            let expected = match addr {
                0x6800..=0x6803 => f[0x80 + usize::from(addr - 0x6800)],
                _ => 0xAB,
            };
            assert_eq!(m.cpu_read(addr), expected, "${addr:04X}");
        }
    }

    // ---- non-60-Hz playback (speed-word / cycle-timer IRQ) ----

    fn synth_nsf_speed(ntsc_us: u16) -> Vec<u8> {
        let mut f = synth_nsf();
        f[0x6E] = (ntsc_us & 0xFF) as u8;
        f[0x6F] = (ntsc_us >> 8) as u8;
        f
    }

    /// `load_addr` is a public field, so a caller can give it a value no parser lets
    /// through.
    #[test]
    fn a_load_address_changed_after_parsing_is_no_panic() {
        let files = [(EXP_FDS, 0), (EXP_FDS, 1), (0, 0), (0, 1)];
        for (load_addr, (chips, bank)) in [0, 0x5FFF, 0x6000, 0x7FFF, 0xFFFF]
            .into_iter()
            .flat_map(|at| files.map(|file| (at, file)))
        {
            let mut f = synth_nsf();
            (f[0x7B], f[0x70]) = (chips, bank);
            let mut nsf = parse_nsf(&f).expect("valid nsf");
            nsf.load_addr = load_addr;
            let mut m = NsfMapper::new(&nsf);
            m.cpu_write(REG_PREPARE, 0);
            for addr in (0x6000..=0xFFFF).step_by(0xFFF) {
                m.cpu_write(addr, 1);
                let _ = m.cpu_read(addr);
            }
            let mut old = vec![0u8; STATE_V1_LEN];
            old[0] = if chips == 0 { 1 } else { 2 };
            old.extend((chips != 0).then_some(chips));
            m.load_state(&old).expect("an old state loads");
            // And today's, of that player and of a fresh one.
            for from in [m.save_state(), NsfMapper::new(&nsf).save_state()] {
                m.load_state(&from).expect("its own state loads");
                assert_eq!(m.save_state(), from, "${load_addr:04X}");
            }
        }
    }

    #[test]
    fn parses_and_resolves_speed_words() {
        // Explicit NTSC divider is parsed and used.
        let nsf = parse_nsf(&synth_nsf_speed(20000)).expect("valid");
        assert_eq!(nsf.play_speed_ntsc, 20000);
        assert_eq!(nsf.effective_speed_us(), 20000);
        // A 0 divider resolves to the NTSC hardware default (60 Hz standard).
        let nsf0 = parse_nsf(&synth_nsf_speed(0)).expect("valid");
        assert_eq!(nsf0.effective_speed_us(), NTSC_STD_SPEED_US);
    }

    /// `play` is due once a period from the end of `init`, and stays due until the
    /// driver takes it.
    #[test]
    fn play_is_due_once_a_period() {
        let nsf = parse_nsf(&synth_nsf_speed(20_000)).expect("valid");
        let mut m = NsfMapper::new(&nsf);
        let run = |m: &mut NsfMapper, cycles: u32| {
            for _ in 0..cycles {
                m.notify_cpu_cycle();
            }
            m.cpu_read(REG_DUE) == 0x80
        };
        assert!(!run(&mut m, 100_000), "not while init runs");
        m.cpu_write(REG_START, 0);
        // 20,000 us at 1,789,773 Hz is 35,795.46 cycles.
        assert!(!run(&mut m, 35_795));
        assert!(run(&mut m, 1));
        m.cpu_write(REG_DUE, 0);
        assert!(!run(&mut m, 35_794), "the half cycle carries over");
        assert!(run(&mut m, 1));
        assert!(run(&mut m, 100), "until it is taken");
        assert!(!m.irq_pending());
    }

    // ---- NSFe (extended chunked container) ----

    /// Build a minimal `NSFe`: INFO (load/init/play $8000/$8000/$8003, 2 songs,
    /// optional PAL flag) + a short DATA + an `auth` metadata chunk + NEND.
    fn synth_nsfe(pal: bool) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(b"NSFE");
        let chunk = |tag: &[u8; 4], body: &[u8], out: &mut Vec<u8>| {
            out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
            out.extend_from_slice(tag);
            out.extend_from_slice(body);
        };
        // INFO: load, init, play, region, expansion, tracks, start(0-based)
        let region = u8::from(pal);
        chunk(
            b"INFO",
            &[0x00, 0x80, 0x00, 0x80, 0x03, 0x80, region, 0x00, 2, 1],
            &mut f,
        );
        chunk(b"DATA", &[0x60, 0xEA, 0xEA, 0x60], &mut f);
        chunk(b"auth", b"Game Title\0Artist\0(c) 2026\0Ripper", &mut f);
        chunk(b"NEND", &[], &mut f);
        f
    }

    #[test]
    fn parses_nsfe_info_data_and_auth() {
        assert!(is_nsfe(&synth_nsfe(false)));
        assert!(is_nsf(&synth_nsfe(false))); // combined detector accepts NSFE
        let nsf = parse_nsf(&synth_nsfe(false)).expect("valid nsfe");
        assert_eq!(nsf.load_addr, 0x8000);
        assert_eq!(nsf.init_addr, 0x8000);
        assert_eq!(nsf.play_addr, 0x8003);
        assert_eq!(nsf.total_songs, 2);
        assert_eq!(nsf.starting_song, 2); // 0-based start 1 -> 1-based 2
        assert_eq!(&*nsf.song_name, "Game Title");
        assert_eq!(&*nsf.artist, "Artist");
        assert_eq!(&*nsf.copyright, "(c) 2026");
        assert!(!nsf.pal);
    }

    #[test]
    fn nsfe_pal_region_selects_the_pal_rate() {
        let nsf = parse_nsf(&synth_nsfe(true)).expect("valid pal nsfe");
        assert!(nsf.pal);
        assert_eq!(nsf.effective_speed_us(), PAL_STD_SPEED_US);
    }

    /// An `NSFe` of these chunks and an `NEND`.
    fn nsfe_of(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut f = b"NSFE".to_vec();
        for (tag, body) in chunks.iter().chain(&[(b"NEND", &[][..])]) {
            f.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
            f.extend_from_slice(*tag);
            f.extend_from_slice(body);
        }
        f
    }

    /// Load, init and play at `$8000`, `$8000` and `$8003`; `region`; one song.
    const fn nsfe_info(region: u8) -> [u8; 9] {
        [0x00, 0x80, 0x00, 0x80, 0x03, 0x80, region, 0, 1]
    }

    /// `NSFe.xhtml`, "RATE": NTSC, PAL and Dendy speeds, the last two optional.
    #[test]
    fn nsfe_rate_sets_the_play_speed() {
        let speed = |region: u8, rate: &[u8]| {
            let file = nsfe_of(&[
                (b"INFO", &nsfe_info(region)),
                (b"DATA", &[0x60; 8]),
                (b"RATE", rate),
            ]);
            let nsf = parse_nsf(&file).expect("plays");
            // A state from before v3.8.0 is of a player that did not read the chunk.
            assert_eq!(nsf.legacy_timer_period().is_some(), region == 1);
            nsf.effective_speed_us()
        };
        let (fast, slow) = (5003u16.to_le_bytes(), 40_000u16.to_le_bytes());
        let both = [fast, slow].concat();
        assert_eq!(speed(0, &fast), 5003);
        assert_eq!(speed(0, &both), 5003);
        assert_eq!(speed(1, &both), 40_000);
        assert_eq!(speed(1, &[both, vec![1, 0]].concat()), 40_000);
        assert_eq!(speed(1, &fast), PAL_STD_SPEED_US, "PAL left out");
        assert_eq!(speed(0, &[]), NTSC_STD_SPEED_US);
        assert_eq!(speed(0, &[0x8B]), NTSC_STD_SPEED_US, "half a word");
    }

    /// The last chunk counts, whole: what a shorter one leaves out is not the first one's.
    #[test]
    fn a_second_nsfe_rate_takes_the_place_of_the_first() {
        let words = |words: [u16; 2]| words.map(u16::to_le_bytes).concat();
        let file = nsfe_of(&[
            (b"INFO", &nsfe_info(1)),
            (b"DATA", &[0x60; 8]),
            (b"RATE", &words([5003, 40_000])),
            (b"RATE", &words([6000, 0])[..2]),
        ]);
        let nsf = parse_nsf(&file).expect("plays");
        assert_eq!((nsf.play_speed_ntsc, nsf.play_speed_pal), (6000, 0));
    }

    /// And the player calls PLAY by it: the period is the chunk's.
    #[test]
    fn nsfe_rate_is_what_the_player_counts() {
        let file = nsfe_of(&[
            (b"INFO", &nsfe_info(0)),
            (b"DATA", &[0x60; 8]),
            (b"RATE", &5003u16.to_le_bytes()),
        ]);
        let m = NsfMapper::new(&parse_nsf(&file).unwrap());
        assert_eq!(m.play_period, 5003 * u64::from(NTSC_CPU_HZ));
    }

    /// v3.8.2 did not read RATE and counted to the console's own period. Its states load at
    /// whatever cycle they were taken, and the tune goes on at its own speed (review on
    /// #863). A count that no version could have is refused.
    #[test]
    fn a_v3_8_2_state_of_an_nsfe_with_a_rate_loads() {
        let hz = u64::from(NTSC_CPU_HZ);
        let old = u64::from(NTSC_STD_SPEED_US) * hz;
        for rate in [5003u16, 40_000] {
            let file = nsfe_of(&[
                (b"INFO", &nsfe_info(0)),
                (b"DATA", &[0x60; 8]),
                (b"RATE", &rate.to_le_bytes()),
            ]);
            let period = u64::from(rate) * hz;
            let at = STATE_V1_LEN + 2;
            // `None`: refused; else the count the player goes on from.
            let load = |version: u8, count: u64| {
                let mut m = NsfMapper::new(&parse_nsf(&file).unwrap());
                let mut state = m.save_state();
                state[0] = version;
                state[at] |= 1;
                state[at + 1..at + 9].copy_from_slice(&count.to_le_bytes());
                m.load_state(&state).ok().map(|()| m.play_phase)
            };
            for count in [0, 1_000_000, 10_000_000_000, old - 1] {
                assert_eq!(load(3, count), Some(count % period), "{rate}, {count}");
            }
            assert_eq!(load(3, old), None, "{rate}");
            assert_eq!(load(4, period - 1), Some(period - 1), "{rate}");
            assert_eq!(load(4, period), None, "{rate}");
        }
    }

    /// "If the bank chunk is present, this `NSFe` should use bankswitching", whatever is
    /// in it; "If this chunk is less than 8 bytes, presume 0 for the missing bytes".
    #[test]
    fn an_nsfe_bank_chunk_means_banks() {
        let parse = |bank: Option<&[u8]>| {
            let mut data = vec![0x60u8; 0x1000];
            data.resize(0x2000, 0x61);
            let info = nsfe_info(0);
            let mut chunks: Vec<(&[u8; 4], &[u8])> = vec![(b"INFO", &info), (b"DATA", &data)];
            chunks.extend(bank.map(|bank| (b"BANK", bank)));
            parse_nsf(&nsfe_of(&chunks)).expect("plays")
        };
        assert!(!parse(None).bankswitched);
        for bank in [&[0u8; 8][..], &[], &[0; 3], &[0, 0, 0, 0, 0, 0, 0, 0, 9]] {
            let nsf = parse(Some(bank));
            assert!(nsf.bankswitched, "{bank:?}");
            assert_eq!(nsf.initial_banks, [0; 8], "{bank:?}");
            let mut m = NsfMapper::new(&nsf);
            m.cpu_write(REG_PREPARE, 0);
            // Bank 0 is everywhere, and the registers answer.
            assert_eq!((m.cpu_read(0x8000), m.cpu_read(0x9000)), (0x60, 0x60));
            m.cpu_write(0x5FF9, 1);
            assert_eq!(m.cpu_read(0x9000), 0x61);
        }
        assert_eq!(parse(Some(&[0, 1])).initial_banks, [0, 1, 0, 0, 0, 0, 0, 0]);
    }

    /// The page's musts, each with a reason the player gets to read.
    #[test]
    fn an_nsfe_this_player_cannot_play_says_why() {
        let (info, data) = (nsfe_info(0), [0x60u8; 8]);
        let refused = |chunks: &[(&[u8; 4], &[u8])], why: &str| match parse_nsf(&nsfe_of(chunks)) {
            Err(MapperError::Invalid(said)) => {
                assert!(said.starts_with("NSFE: ") && said.contains(why), "{said}");
            }
            other => panic!("{why}: {:?}", other.map(|n| n.prg.len())),
        };
        let with = |tag: &'static [u8; 4], body: &'static [u8]| {
            [(b"INFO", &info[..]), (b"DATA", &data[..]), (tag, body)]
        };
        refused(&with(b"ABCD", &[]), "\"ABCD\" chunk");
        refused(&with(b"Zz\0\xFF", &[1]), "\"Zz\\x00\\xff\" chunk");
        refused(&with(b"VRC7", &[1]), "YM2413");
        refused(&with(b"VRC7", &[0; 129]), "YM2413");
        refused(&[(b"DATA", &data), (b"INFO", &info)], "before its INFO");
        refused(&[(b"INFO", &info[..8]), (b"DATA", &data)], "shorter than 9");
        refused(&[(b"INFO", &info)], "DATA");
        // Optional ones, the plain VRC7, and whatever follows NEND are no obstacle.
        for (tag, body) in [
            (b"aBCD", &[1u8][..]),
            (b"[BCD", &[1]),
            (b"VRC7", &[0]),
            (b"NEND", &[]),
        ] {
            let chunks = [(b"INFO", &info[..]), (b"DATA", &data[..]), (tag, body)];
            let mut file = nsfe_of(&chunks);
            file.extend_from_slice(&[0, 0, 0, 0, b'X', b'X', b'X', b'X']);
            assert!(parse_nsf(&file).is_ok(), "{tag:?}");
        }
    }

    #[test]
    fn nsfe_rejects_missing_info_or_data() {
        // NSFE magic + immediate NEND: no INFO, no DATA.
        let mut f = Vec::from(*b"NSFE");
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(b"NEND");
        assert!(matches!(parse_nsf(&f), Err(MapperError::Invalid(_))));
    }
}
