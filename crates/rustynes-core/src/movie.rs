// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to Mesen2 (GPL-3.0-or-later): the start-point design, which the doc of `StartPoint` calls a "clean-room analogue of Mesen2's `RecordMovieFrom`"; ADR 0008 lists `MovieTypes.h`, `MesenMovie.h` and `MovieRecorder.h` / `.cpp` as references read. The container format is RustyNES's own (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! TAS movie (`.rnm`) recording and playback.
//!
//! A movie is a *reproducible start point* plus the *per-frame input stream*
//! applied on top of it. Because the core honours the hard determinism
//! contract (same seed + ROM + input sequence ⇒ bit-identical framebuffer
//! and audio — see `CLAUDE.md`), replaying the recorded inputs from the
//! recorded start point re-derives every pixel and sample bit-for-bit. No
//! state deltas or frame hashes are stored.
//!
//! See `docs/adr/0008-tas-movie-format.md` for the format spec, the
//! structural references (Mesen2 `.mmo`, FCEUX `.fm2`, `TetaNES` `.replay`),
//! and the forward-compatibility story (layered on ADR 0003).
//!
//! # On-wire layout
//!
//! ```text
//! HEADER:
//!     magic           : "RNESMOV1"   (8 bytes)
//!     format version  : u16 LE        (currently 10 = MOVIE_FORMAT_VERSION)
//!     emulation epoch : u32 LE        (format 5+; `EMULATION_EPOCH`, ADR 0045)
//!     region          : u8            (0 = NTSC, 1 = PAL, 2 = Dendy)
//!     flags           : u8            (bit0 = embedded save-state start point,
//!                                      bit1 = board description recorded)
//!     rom sha-256     : [u8; 32]      (`Nes::rom_sha256`: the image after its
//!                                      16-byte header — the ROM identity)
//!     frame count     : u32 LE
//!     bytes per frame : u8            (currently 5: P1, P2, P3, P4,
//!                                      expansion-reserved; 3 before format 3)
//! OPTIONS (format 3+): u32 LE length + that many bytes:
//!     the `HardwareOptions` encoding, then (flags bit1) the
//!     `BoardDescription` encoding — see `crate::hardware_options`
//! START POINT (only when flags bit0 set):
//!     length-prefixed `.rns` save-state blob (u32 LE length + bytes)
//! INPUT STREAM:
//!     frame_count * bytes_per_frame raw bytes; each frame =
//!     [p1, p2, p3, p4, expansion]
//! INPUT EVENTS (format 7+): u32 LE length + that many bytes:
//!     u32 LE event count, then per event: u32 LE frame index, u8 kind,
//!     kind-specific payload -- the non-controller inputs (expansion
//!     devices, microphone, Vs. coin / service, FDS disk, barcode) as the
//!     changes between frames; see `crate::movie_extra`
//! RE-RECORD COUNT: u32 LE (optional tail)
//! ATTESTATION: "RNAT" ... (optional tail)
//! ```
//!
//! This module is `no_std`-clean: it uses only `core` + `alloc` and the
//! `BinWriter` / `BinReader` primitives from [`crate::save_state`].

use alloc::vec::Vec;

use alloc::string::String;

use crate::Region;
use crate::controller::Buttons;
use crate::hardware_options::{BoardDescription, HardwareOptions, OptionsDecodeError};
use crate::movie_extra::{self, ExtraInput};
use crate::nes::Nes;
use crate::save_state::{BinReader, BinWriter, SnapshotError};
use thiserror::Error;

/// Magic header bytes — first 8 bytes of every `.rnm` movie file.
pub const MOVIE_MAGIC: &[u8; 8] = b"RNESMOV1";

/// Current movie container-format version.
///
/// - v1 (v1.1.0 ..): the format documented above.
/// - **v2 (v2.0.0 "Timebase" rc.1, ADR 0028)**: on-wire layout unchanged —
///   this is purely an epoch marker. A `.rnm` with `format_version < 2` was
///   necessarily recorded on a pre-promote (pre-beta.4) build; per the
///   determinism contract, its INPUT STREAM still replays fine (nothing
///   about frame timing or button semantics changed), but the
///   frame-for-frame bit-identical reproduction guarantee the movie format
///   depends on is only proven within a single engine timebase — the
///   one-clock promote changed how master-clock/PPU/CPU phase advances
///   internally, so a v1-recorded movie's *exact* framebuffer/audio replay
///   on the v2.0.0-line engine is unverified, not guaranteed. Do NOT
///   attempt timeline transcoding (re-deriving a v2-native recording from
///   a v1 one) — that is out of scope; the honest move is surfacing the
///   epoch, not silently promising equivalence. See
///   [`recorded_before_v2_timebase`] for the check callers (TAS tooling,
///   frontend movie-load UI) should use before relying on verify-replay.
/// - **v3 (v2.9.8, ADR 0028's epoch rule)**: an OPTIONS block follows the
///   fixed header, carrying every emulation-affecting host option the movie
///   was recorded with ([`HardwareOptions`]) and, for a recorded movie, the
///   cartridge board the header described ([`BoardDescription`]). Playback
///   applies the options before frame 0 and refuses a board or region that
///   differs, so a replay runs the recorded machine whatever the player's own
///   settings are. A v1 or v2 movie does not say which machine it ran on, so
///   it is refused ([`MIN_MOVIE_FORMAT_VERSION`]) rather than replayed on a
///   guess; the maintainer accepted breaking them (2026-10-01).
/// - **v4 (v2.9.9, core re-audit NC-10)**: the [`BoardDescription`] gains the
///   PRG-ROM and CHR-ROM sizes and the raw header nametable bits. v3 could
///   not tell two headers that split one body differently, or that differ
///   only in the bits mappers 30 and 218 wire from, so a movie replayed
///   silently on a different machine. v3 is refused, as v1 and v2 are, under
///   the same "enduring over compatible" rule.
/// - **v5 (v3.0.0, ADR 0045)**: the fixed header carries the
///   [`EMULATION_EPOCH`](crate::EMULATION_EPOCH) the movie was recorded under,
///   straight after the format version so a tool can read it without parsing
///   the rest. v2.9.9 and v3.0.0 emulate MMC3 games with the background at
///   `$1000` differently (T-MMC3-BG-A12), and a format-4 movie does not say
///   which behaviour it assumes, so v4 is refused. A v5 movie from another
///   epoch is refused with [`MovieError::EpochMismatch`].
/// - **v6 (v3.1.0)**: the [`crate::HardwareOptions`] record gains the
///   CPU-multiplier overclock and the sprite-limit option (`T-CPU-OVERCLOCK`,
///   `T-SPRITE-LIMIT`). A v5 options record is one field shorter and would
///   decode as garbage, so v5 is refused. No replayable movie is lost: every
///   v5 movie was recorded under epoch 1 or 2, which v3.1.0 (epoch 3) refuses
///   anyway.
/// - **v7 (v3.5.0, `T-MOVIE-INPUT-STREAM`)**: an INPUT EVENTS block follows
///   the input stream, carrying every non-controller input [`Nes`] accepts
///   ([`crate::ExtraInput`]: the expansion devices on both ports, the Famicom
///   microphone, the Vs. coin acceptors and service button, the inserted FDS
///   disk side and Datach barcode scans). A v6 movie recorded none of them,
///   so a Zapper, Vs. or FDS run replayed with the trigger never pulled, no
///   coin and no disk swap; it is refused rather than replayed on a guess.
///   The emulation is unchanged ([`EMULATION_EPOCH`](crate::EMULATION_EPOCH)
///   stays as it was), so a v6 movie of a controller-only game would still
///   replay -- but its file cannot say it was one, so it is refused as too
///   old, with the reason, like every earlier format.
/// - **v8 (v3.6.2, `T-RADRACER-COHERENT-COPY`)**: the
///   [`crate::HardwareOptions`] record gains the per-game coherent mid-line
///   copy correction, one byte after the sprite-limit option. A v7 options
///   record is one byte shorter and would decode as garbage, so v7 is
///   refused. No replayable movie is lost: every v7 movie was recorded under
///   epoch 9 or earlier, which v3.6.2 (epoch 10) refuses anyway.
/// - **v9 (v3.7.4, MD-3)**: the [`crate::HardwareOptions`] record gains the
///   PPU open-bus decay (`open_bus_decay_cycles`, a `u32` after the Game
///   Genie codes), now a hardware option whose default moved from 558.7 ms
///   to 21.46 ms. A v8 options record is four bytes shorter and would
///   decode as truncated, so v8 is refused. No replayable movie is lost:
///   every v8 movie was recorded under epoch 10 or earlier, which v3.7.4
///   (epoch 11) refuses anyway.
/// - **v10 (v3.8.0, ACC-10 and AO-12)**: the [`crate::HardwareOptions`] record
///   ends with the unexpected-reload-DMA flag and the MMC5 revision. A v9
///   options record lacks both, so v9 is refused. No replayable movie is lost:
///   every v9 movie was recorded under epoch 11, 12 or 13, which v3.8.0 (epoch
///   14) refuses anyway.
pub const MOVIE_FORMAT_VERSION: u16 = 10;

/// The oldest container version this build replays: v10.
///
/// v10 is the first that records the unexpected reload DMA and the MMC5
/// revision, v9 the open-bus decay, v8 the coherent mid-line
/// copy correction (v7
/// first recorded the non-controller inputs, v6 first
/// recorded the CPU overclock and the sprite-limit option, v5 the emulation
/// epoch, v4 the board, v3 the options). Older movies fail with
/// [`MovieError::FormatTooOld`].
pub const MIN_MOVIE_FORMAT_VERSION: u16 = 10;

/// The oldest container version a ghost may have (ADR 0053): v9.
///
/// Read by [`Movie::deserialize_any_epoch`] alone. Format 9 says everything v10
/// does about the console of a version that had neither of v10's two options.
/// An older one leaves something out that its version did vary or did otherwise
/// (v8 the open-bus decay, v7 the coherent mid-line copy), so it stays refused.
pub const MIN_GHOST_FORMAT_VERSION: u16 = 9;

/// Peek a `.rnm` blob's header to learn its recording epoch.
///
/// Checks whether it was recorded on a pre-v2.0.0-timebase build
/// (`format_version < 2`), WITHOUT fully parsing the movie. Intended for
/// tooling/UI that wants to warn before relying on the determinism
/// (verify-replay) guarantee across the v2.0.0 engine-timebase boundary —
/// see [`MOVIE_FORMAT_VERSION`]'s v2 doc.
///
/// Since v2.9.8 [`Movie::deserialize`] refuses every movie older than
/// [`MIN_MOVIE_FORMAT_VERSION`], so a movie that parses is never pre-v2; the
/// function survives for tooling that inspects raw files, and still answers
/// for any header it is shown.
///
/// # Errors
///
/// Returns [`MovieError::HeaderTruncated`] or [`MovieError::BadMagic`] if
/// the blob doesn't even have a valid movie header.
pub fn recorded_before_v2_timebase(bytes: &[u8]) -> Result<bool, MovieError> {
    const MIN_LEN: usize = 8 + 2;
    if bytes.len() < MIN_LEN {
        return Err(MovieError::HeaderTruncated {
            expected: MIN_LEN,
            got: bytes.len(),
        });
    }
    let mut magic = [0u8; 8];
    magic.copy_from_slice(&bytes[..8]);
    if &magic != MOVIE_MAGIC {
        return Err(MovieError::BadMagic { got: magic });
    }
    let format_version = u16::from_le_bytes([bytes[8], bytes[9]]);
    Ok(format_version < 2)
}

/// Bytes stored per recorded frame: players 1-4, then a reserved
/// expansion-port byte (always `0` today).
///
/// Format 3 (v2.9.8) widened the record from 3 bytes (P1, P2, expansion) to 5
/// so Four Score players 3 and 4 are recorded; the order puts the players
/// first, so a narrower record (width 2 = two pads, width 4 = four pads) reads
/// as "the later fields absent". Stored explicitly in the header so a future
/// device byte can grow the record without a container-version bump.
pub const BYTES_PER_FRAME: u8 = 5;

/// Header flag: an embedded `.rns` save-state start point follows the header.
const FLAG_HAS_SAVE_STATE: u8 = 0x01;

/// Header flag (format 3+): the OPTIONS block carries a [`BoardDescription`]
/// after the [`HardwareOptions`]. Clear for a foreign import, whose source
/// format records no header.
const FLAG_HAS_BOARD: u8 = 0x02;

/// The header flags this build understands. Any other bit set is refused, so a
/// later format cannot be half-read.
const KNOWN_FLAGS: u8 = FLAG_HAS_SAVE_STATE | FLAG_HAS_BOARD;

/// Per-frame input: four controller ports, a reserved expansion byte, and
/// (v3.5.0) every non-controller input in [`Self::extra`].
///
/// Each port is a `Buttons` value. Bit layout matches FCEUX `.fm2`
/// (`bit0=A .. bit7=Right`), which is exactly [`Buttons::bits`].
///
/// # The non-controller inputs (v3.5.0)
///
/// [`Self::extra`] holds the expansion devices, the Famicom microphone, the
/// Vs. coin and service inputs, the FDS disk side and Datach barcode scans
/// ([`ExtraInput`]). [`Self::held_on`] always fills it; a frame built with
/// [`Self::new`], [`Self::four_players`] or [`Default`] leaves it `None`,
/// which [`Self::apply_to`] reads as "drive the controllers only", exactly
/// what a frame meant before v3.5.0. So a foreign import, a TAS editor's
/// blank frame or an input macro does not eject a disk or unplug a Zapper.
///
/// # Players 3 and 4 (v2.9.8)
///
/// `p3` / `p4` are the Four Score's players, polled through `$4016` / `$4017`
/// only while the adapter is plugged in (which the movie's
/// [`HardwareOptions::four_score`] records). Until v2.9.8 the struct held two
/// ports, so a four-player recording captured half of what drove it and the
/// `.fm2` importer dropped pads 3 and 4.
///
/// # Why `#[non_exhaustive]`
///
/// Adding `p3` / `p4` broke every caller that built the struct by literal,
/// which is why the change waited for a breaking release. The next field is
/// foreseeable -- an expansion-port device byte, a soft-reset command -- and
/// `.rnm` already stores its per-frame width so the FORMAT side of such a
/// field is additive; `#[non_exhaustive]` makes the API side additive too.
/// Outside this crate a frame is built with [`Self::new`],
/// [`Self::four_players`] or [`Default`] and then edited through its public
/// fields, all of which keep compiling when a field is added.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct FrameInput {
    /// Player 1 (`$4016`) button state.
    pub p1: Buttons,
    /// Player 2 (`$4017`) button state.
    pub p2: Buttons,
    /// Player 3 (Four Score, multiplexed on `$4016`) button state.
    pub p3: Buttons,
    /// Player 4 (Four Score, multiplexed on `$4017`) button state.
    pub p4: Buttons,
    /// Reserved expansion-port byte (currently always `0`). The expansion
    /// devices themselves are in [`Self::extra`] since v3.5.0.
    pub expansion: u8,
    /// v3.5.0 (`T-MOVIE-INPUT-STREAM`) — the non-controller inputs held for
    /// this frame, or `None` when the frame does not drive them (see the
    /// type docs). Recorded in `.rnm` format 7's INPUT EVENTS block.
    pub extra: Option<ExtraInput>,
}

/// v3.8.0 (`T-TAS-BRANCH-TREE`) — the runs of frames in which two input logs
/// differ, as inclusive `(first, last)` pairs in ascending order.
///
/// Whole frames are compared: all four controllers, the expansion byte and
/// the non-controller input ([`FrameInput::extra`]). A frame only the longer
/// log has is a difference even when it holds no buttons, because the two
/// movies have different lengths there. `window` limits the comparison to the
/// frames it names (inclusive); an inverted window compares nothing.
///
/// Here rather than in a front end so that the `TAStudio` editor and the Lua
/// `tastudio:diffbranches` query give one answer.
#[must_use]
pub fn diff_input_ranges(
    a: &[FrameInput],
    b: &[FrameInput],
    window: Option<(usize, usize)>,
) -> Vec<(usize, usize)> {
    diff_input_ranges_up_to(a, b, window, usize::MAX).0
}

/// v3.8.0 — [`diff_input_ranges`], stopping after `limit` runs.
///
/// Also returns the frame the next run starts at, if there is one: another
/// compare from that frame gives the rest. For a caller that must bound what it
/// keeps, because two long logs can differ in every other frame.
#[must_use]
pub fn diff_input_ranges_up_to(
    a: &[FrameInput],
    b: &[FrameInput],
    window: Option<(usize, usize)>,
    limit: usize,
) -> (Vec<(usize, usize)>, Option<usize>) {
    let longest = a.len().max(b.len());
    let (first, last) = window.unwrap_or((0, usize::MAX));
    let end = last.saturating_add(1).min(longest);
    let mut out: Vec<(usize, usize)> = Vec::new();
    for f in first..end {
        if a.get(f) == b.get(f) {
            continue;
        }
        let held = out.len();
        match out.last_mut() {
            Some(run) if run.1 + 1 == f => run.1 = f,
            _ if held == limit => return (out, Some(f)),
            _ => out.push((f, f)),
        }
    }
    (out, None)
}

impl FrameInput {
    /// Build a two-controller frame (players 3/4 released, no expansion byte).
    #[must_use]
    pub const fn new(p1: Buttons, p2: Buttons) -> Self {
        Self::four_players(p1, p2, Buttons::empty(), Buttons::empty())
    }

    /// v2.9.8 — build a four-controller frame (no expansion byte).
    #[must_use]
    pub const fn four_players(p1: Buttons, p2: Buttons, p3: Buttons, p4: Buttons) -> Self {
        Self {
            p1,
            p2,
            p3,
            p4,
            expansion: 0,
            extra: None,
        }
    }

    /// v2.9.8 — the buttons on controller `port` (0-3 = players 1-4).
    ///
    /// # Panics
    ///
    /// Panics if `port` is not in `0..=3`, matching [`Nes::set_buttons`].
    #[must_use]
    pub const fn port(&self, port: usize) -> Buttons {
        match port {
            0 => self.p1,
            1 => self.p2,
            2 => self.p3,
            3 => self.p4,
            _ => panic!("controller port out of range"),
        }
    }

    /// v2.9.8 — mutable access to controller `port` (0-3 = players 1-4).
    ///
    /// # Panics
    ///
    /// Panics if `port` is not in `0..=3`.
    pub const fn port_mut(&mut self, port: usize) -> &mut Buttons {
        match port {
            0 => &mut self.p1,
            1 => &mut self.p2,
            2 => &mut self.p3,
            3 => &mut self.p4,
            _ => panic!("controller port out of range"),
        }
    }

    /// v2.9.8 — drive all four controller ports of `nes` from this frame,
    /// and (v3.5.0) its non-controller inputs when [`Self::extra`] holds
    /// them ([`ExtraInput::apply`]).
    ///
    /// Ports 2 and 3 are only polled while the Four Score is plugged in, so
    /// setting them on a two-pad machine changes nothing it reads.
    ///
    /// No longer a `const fn` (v3.5.0): attaching an expansion device and
    /// inserting a disk side are not.
    pub fn apply_to(&self, nes: &mut Nes) {
        nes.set_buttons(0, self.p1);
        nes.set_buttons(1, self.p2);
        nes.set_buttons(2, self.p3);
        nes.set_buttons(3, self.p4);
        if let Some(extra) = &self.extra {
            extra.apply(nes);
        }
    }

    /// v2.9.8 — the input currently held on all four ports of `nes`, and
    /// (v3.5.0) every non-controller input it holds ([`ExtraInput::capture`]),
    /// so [`Self::extra`] is always `Some`.
    ///
    /// No longer a `const fn` (v3.5.0).
    #[must_use]
    pub fn held_on(nes: &Nes) -> Self {
        let mut frame = Self::four_players(
            nes.buttons(0),
            nes.buttons(1),
            nes.buttons(2),
            nes.buttons(3),
        );
        frame.extra = Some(ExtraInput::capture(nes));
        frame
    }

    /// v3.5.0 — encode a frame list as `.rnm` format 7 encodes its input:
    /// a `u32` LE frame count, the 5-byte records, then the length-prefixed
    /// INPUT EVENTS block. For a host that stores an input log outside a
    /// movie (the desktop `TAStudio` project, `.rnmproj` version 2) and must
    /// not lose what a movie keeps: players 3 and 4 and every
    /// [`Self::extra`].
    ///
    /// # Panics
    ///
    /// Panics if `frames` holds more than `u32::MAX` frames.
    #[must_use]
    pub fn encode_log(frames: &[Self]) -> Vec<u8> {
        let mut w = BinWriter::with_capacity(8 + frames.len() * usize::from(BYTES_PER_FRAME));
        w.u32(u32::try_from(frames.len()).expect("frame count exceeds u32"));
        write_frames(&mut w, frames);
        w.into_vec()
    }

    /// v3.6.1 (`T-TAS-PROJECT-DECODE-BOUND`) — an upper bound on the memory
    /// [`Self::decode_log`] needs for `bytes` at its peak, from the log's
    /// declared counts alone, before anything is decoded or reserved: the
    /// frame vector and the event list, and a per-frame `Option<ExtraInput>`
    /// vector that the decoder held until v3.8.3 and that stays in the sum, so
    /// that a host's limit means the same number of frames as before. A host that stores logs outside a movie (the
    /// desktop `TAStudio` project) charges this against its own budget before
    /// it decodes, and before it saves, so it never writes a log it would
    /// refuse to read back. A truncated log costs what its counts say;
    /// [`Self::decode_log`] then refuses it.
    #[must_use]
    pub fn decode_log_cost(bytes: &[u8]) -> u64 {
        let Some(c) = bytes.get(..4) else {
            return 0;
        };
        let frames = u64::from(u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        // The INPUT EVENTS block follows the records, length-prefixed.
        let records = usize::try_from(frames)
            .ok()
            .and_then(|f| f.checked_mul(usize::from(BYTES_PER_FRAME)))
            .and_then(|n| n.checked_add(4));
        let block = if let Some(block_at) = records
            && let Some(len) = bytes.get(block_at..block_at + 4)
        {
            let len = u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize;
            let start = block_at + 4;
            // A truncated block is charged on what is there; `decode_log`
            // refuses it. `start` is in range: the length was read below it.
            let end = start.saturating_add(len).min(bytes.len());
            &bytes[start..end]
        } else {
            &[]
        };
        Self::decoded_log_bytes(frames, block)
    }

    /// v3.8.0 — what [`Self::decode_log_cost`] answers for the log these
    /// frames encode to, without encoding the records. A host that lets a log
    /// grow asks this before it does, so the log it holds is one it can read
    /// back. The frames come as an iterator, so the cost of an edit can be
    /// asked before the edited log exists.
    ///
    /// # Panics
    ///
    /// Panics if `frames` yields more than `u32::MAX` frames.
    #[must_use]
    pub fn log_cost<'a>(frames: impl Iterator<Item = &'a Self>) -> u64 {
        let mut count = 0u64;
        let events = movie_extra::encode_events(
            frames
                .inspect(|_| count += 1)
                .map(|frame| frame.extra.as_ref()),
        );
        Self::decoded_log_bytes(count, &events)
    }

    /// The memory `frames` decoded frames and the events of `block` take: the
    /// one sum behind [`Self::decode_log_cost`] and [`Self::log_cost`].
    fn decoded_log_bytes(frames: u64, block: &[u8]) -> u64 {
        let per_frame =
            (core::mem::size_of::<Self>() + core::mem::size_of::<Option<ExtraInput>>()) as u64;
        frames
            .saturating_mul(per_frame)
            .saturating_add(movie_extra::decoded_events_bytes(block))
    }

    /// v3.5.0 — decode what [`Self::encode_log`] wrote, exactly (trailing
    /// bytes are refused).
    ///
    /// # Errors
    ///
    /// [`MovieError::Eof`] for a truncated log, [`MovieError::BadInputEvents`]
    /// for a malformed INPUT EVENTS block, and [`MovieError::BadOptions`] for
    /// bytes after the log. Never panics, and never reserves more than the
    /// input could hold.
    pub fn decode_log(bytes: &[u8]) -> Result<Vec<Self>, MovieError> {
        let mut r = BinReader::new(bytes);
        let count = r.u32().map_err(map_eof)? as usize;
        let frames = read_frames(&mut r, count, usize::from(BYTES_PER_FRAME), u64::MAX)?;
        if r.remaining() != 0 {
            return Err(MovieError::BadOptions(
                "unexpected bytes after the input log",
            ));
        }
        Ok(frames)
    }
}

/// Write the input stream (one 5-byte record per frame) and, since format 7,
/// the INPUT EVENTS block carrying each frame's [`FrameInput::extra`] as the
/// changes between frames, length-prefixed so the decoder can bound it and
/// confirm it consumed exactly what was written.
fn write_frames(w: &mut BinWriter, frames: &[FrameInput]) {
    for f in frames {
        w.u8(f.p1.bits());
        w.u8(f.p2.bits());
        w.u8(f.p3.bits());
        w.u8(f.p4.bits());
        w.u8(f.expansion);
    }
    w.lp_bytes(&movie_extra::encode_events(
        frames.iter().map(|f| f.extra.as_ref()),
    ));
}

/// Read `frame_count` records of `width` bytes (`width >= 1`), then the
/// INPUT EVENTS block, which a format-7 stream always carries (an empty one
/// holds a zero count).
///
/// SECURITY: `frame_count` is an untrusted 4-byte field (up to ~4.3
/// billion). Pre-sizing `Vec::with_capacity(frame_count)` from it lets a
/// 53-byte header claim a multi-gigabyte allocation -- an OOM `DoS` (found by
/// the `movie` fuzz target). A real stream carries exactly
/// `frame_count * width` more bytes, so a count that asks for more than remain is
/// refused before anything is reserved.
fn read_frames(
    r: &mut BinReader<'_>,
    frame_count: usize,
    width: usize,
    max_decoded: u64,
) -> Result<Vec<FrameInput>, MovieError> {
    // A count the input does not hold is a cut file.
    let Some(records) = frame_count
        .checked_mul(width)
        .filter(|&n| n <= r.remaining())
    else {
        return Err(MovieError::Eof(r.pos() + r.remaining() / width * width));
    };
    // v3.8.3: what the frames and their events take decoded is bounded too, before
    // anything is reserved for either.
    let mut ahead = r.clone();
    ahead.take(records).map_err(map_eof)?;
    let block = ahead.lp_bytes().map_err(map_eof)?;
    let bytes = (frame_count as u64)
        .saturating_mul(core::mem::size_of::<FrameInput>() as u64)
        .saturating_add(movie_extra::decoded_events_bytes(block));
    if bytes > max_decoded {
        return Err(MovieError::TooLarge {
            bytes,
            max: max_decoded,
        });
    }
    let mut frames = Vec::with_capacity(frame_count);
    for _ in 0..frame_count {
        let rec = r.take(width).map_err(map_eof)?;
        // Format 3: rec = [p1, p2, p3, p4, expansion]. A narrower record
        // defaults the fields it does not reach (released pads, no expansion
        // byte).
        let pad = |i: usize| Buttons::from_bits_truncate(rec.get(i).copied().unwrap_or(0));
        let mut frame = FrameInput::four_players(pad(0), pad(1), pad(2), pad(3));
        frame.expansion = rec.get(4).copied().unwrap_or(0);
        frames.push(frame);
    }
    let block = r.lp_bytes().map_err(map_eof)?;
    // Straight into the frames: until v3.8.3 a second list as long as the first.
    movie_extra::decode_events(block, frames.len(), |i, extra| frames[i].extra = extra)
        .map_err(MovieError::BadInputEvents)?;
    Ok(frames)
}

/// Marker for the optional attestation tail: `"RNAT"` little-endian.
///
/// Read as a `u32` after the re-record count. A movie with no attestation simply
/// ends there, so the marker is what distinguishes "no attestation recorded" from
/// "attestation present" — absence is a fact, not a parse failure.
pub const ATTESTATION_MAGIC: u32 = u32::from_le_bytes(*b"RNAT");

/// Attestation tail schema version.
///
/// 2 (v2.9.8): each frame folds in all four players' bytes, not two, so a
/// version-1 tail describes a different hash and is not compared.
///
/// 3 (v3.5.0): each frame also folds in its non-controller inputs
/// ([`FrameInput::extra`]), so an edited Zapper aim or a removed disk swap
/// fails verification the way an edited button does. A version-2 tail is not
/// compared (and every movie that carried one is format 6, refused anyway).
pub const ATTESTATION_VERSION: u16 = 3;

/// Frames between recorded checkpoint hashes.
///
/// The final hash alone would answer "did this run reproduce?"; the checkpoints
/// answer "and if not, roughly where did it stop reproducing?", which is the
/// difference between a verdict and a diagnosis. At 8 bytes per checkpoint a
/// ten-minute run costs about 4.5 KiB.
pub const ATTESTATION_CHECKPOINT_INTERVAL: u32 = 64;

/// A rolling hash of a run's video output, and the checkpoints along the way.
///
/// # What is attested
///
/// Per frame, **the input applied and the framebuffer it produced**, folded into
/// one rolling hash. Both halves are load-bearing:
///
/// - The framebuffer is the user-visible output the determinism contract
///   promises is bit-identical for the same ROM, seed, and input sequence.
/// - The input is folded in because output alone does not pin the input stream.
///   A ROM that ignores the controller — a test ROM, an attract-mode demo, a
///   cutscene — produces identical video no matter what buttons the movie
///   claims were pressed, so an output-only hash would confirm a tampered input
///   log as genuine. Found by exactly that: an end-to-end tamper test flipped a
///   button bit in a movie for an input-ignoring ROM and the run still verified.
///
/// Together they attest the real claim: *these inputs, applied to this ROM,
/// produced this output.*
///
/// Hashing the core snapshot instead would be strictly stronger at detecting
/// divergence, and was rejected for one reason: the snapshot schema is versioned
/// and bumps between releases (`PPU_SNAPSHOT_VERSION` has reached 8), so every
/// schema bump would silently invalidate every previously-recorded attestation.
/// A 256x240 RGBA framebuffer is stable for as long as the NES is the NES. An
/// attestation is only worth recording if it can still be checked years later.
///
/// Audio is **not** covered: samples are drained by the host as they are
/// produced, so the core cannot see a whole run's audio without the frontend
/// cooperating. Saying so is better than implying coverage that is not there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attestation {
    /// Number of frames the attestation covers. Cross-checked against the input
    /// stream on load, so a tail that describes a different run is rejected
    /// rather than compared against the wrong frame count.
    pub frame_count: u32,
    /// Rolling hash after the final frame.
    pub final_hash: u64,
    /// Rolling hash after frames `INTERVAL-1`, `2*INTERVAL-1`, ... in order.
    pub checkpoints: Vec<u64>,
}

/// FNV-1a-style rolling hash over 64-bit words.
///
/// # This is a tamper-EVIDENT digest, not a cryptographic one
///
/// 64-bit FNV-1a is not collision resistant, and its round function is
/// invertible (`PRIME` is odd, so multiplication is a bijection mod 2^64). It
/// reliably detects accidental divergence — a different build, a real
/// nondeterminism bug, a truncated file — and casual edits, which is what
/// [`Movie::verify`] is for. It does **not** resist a motivated forger: anyone
/// who edits the movie can recompute the digest, and nothing here binds the
/// record to an author.
///
/// Say "reproduces the recorded run", not "proves the run is genuine". Making a
/// forgery-resistant claim would need a signature over the whole record with a
/// key the verifier trusts, which is a different feature. Flagged in review on
/// PR #356, where the surrounding prose had drifted into the stronger claim.
///
/// Written here rather than reused: the two existing `fnv1a64` helpers in this
/// workspace are behind `rustynes-ppu`'s `ppu-state-trace` feature and in the
/// test harness respectively, and neither is reachable from `no_std` core code
/// on the default build. It is six lines; taking a feature dependency to avoid
/// them would cost more than it saves.
///
/// Words rather than bytes because a framebuffer is 245,760 bytes and this runs
/// once per frame during both recording and verification.
#[derive(Clone, Copy, Debug)]
struct RollingHash(u64);

impl RollingHash {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    const fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    /// Fold a byte slice in, 8 bytes at a time. A trailing partial word is
    /// zero-padded, which is unambiguous here because every input is a
    /// fixed-size framebuffer.
    fn write(&mut self, bytes: &[u8]) {
        let (words, rem) = bytes.as_chunks::<8>();
        for w in words {
            self.0 = (self.0 ^ u64::from_le_bytes(*w)).wrapping_mul(Self::PRIME);
        }
        if !rem.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            self.0 = (self.0 ^ u64::from_le_bytes(buf)).wrapping_mul(Self::PRIME);
        }
    }
}

/// Accumulates an [`Attestation`] one frame at a time.
///
/// Feed it the framebuffer after each `run_frame`; it maintains the rolling hash
/// and emits a checkpoint every [`ATTESTATION_CHECKPOINT_INTERVAL`] frames.
#[derive(Clone, Debug)]
pub struct AttestationBuilder {
    hash: RollingHash,
    frame_count: u32,
    checkpoints: Vec<u64>,
}

impl AttestationBuilder {
    /// Start a fresh attestation.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            hash: RollingHash::new(),
            frame_count: 0,
            checkpoints: Vec::new(),
        }
    }

    /// Fold in one frame: the input applied, then the video it produced.
    pub fn push_frame(&mut self, input: FrameInput, framebuffer: &[u8]) {
        self.hash.write(&[
            input.p1.bits(),
            input.p2.bits(),
            input.p3.bits(),
            input.p4.bits(),
            input.expansion,
        ]);
        // v3.5.0 (attestation version 3) — the non-controller inputs, as a
        // fixed-size canonical record (`None` folds in as all zeros).
        self.hash
            .write(&movie_extra::attestation_bytes(input.extra.as_ref()));
        // v3.7.4 — the Data Recorder, folded in only on a frame that has one
        // (`attestation_tape_bytes`), so earlier movies attest unchanged.
        if let Some(tape) = movie_extra::attestation_tape_bytes(input.extra.as_ref()) {
            self.hash.write(&tape);
        }
        self.hash.write(framebuffer);
        self.frame_count = self.frame_count.saturating_add(1);
        if self
            .frame_count
            .is_multiple_of(ATTESTATION_CHECKPOINT_INTERVAL)
        {
            self.checkpoints.push(self.hash.0);
        }
    }

    /// Frames folded in so far.
    #[must_use]
    pub const fn frame_count(&self) -> u32 {
        self.frame_count
    }

    /// The rolling hash as it stands.
    #[must_use]
    pub const fn current_hash(&self) -> u64 {
        self.hash.0
    }

    /// Finish and produce the attestation.
    #[must_use]
    pub fn finish(self) -> Attestation {
        Attestation {
            frame_count: self.frame_count,
            final_hash: self.hash.0,
            checkpoints: self.checkpoints,
        }
    }
}

impl Default for AttestationBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// The result of replaying an attested movie and comparing it to its record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VerifyOutcome {
    /// The replay reproduced the recorded run exactly.
    Match {
        /// Frames replayed.
        frames: u32,
        /// The hash both the record and the replay produced.
        hash: u64,
    },
    /// The replay diverged.
    Mismatch {
        /// Frames replayed.
        frames: u32,
        /// The hash the movie claims.
        expected: u64,
        /// The hash this replay produced.
        got: u64,
        /// Index of the first checkpoint that disagreed, if any did. The
        /// divergence began somewhere in the
        /// [`ATTESTATION_CHECKPOINT_INTERVAL`] frames ending at
        /// `(index + 1) * INTERVAL - 1`. `None` means every recorded checkpoint
        /// matched and only the final hash differs — i.e. the divergence is in
        /// the tail after the last checkpoint.
        first_bad_checkpoint: Option<u32>,
    },
    /// The movie carries no attestation, so there is nothing to verify against.
    /// Not an error: most movies are recorded without one.
    NotAttested,
}

/// Read the optional attestation tail, if one is present and coherent.
///
/// Returns `None` — never an error — for every way the tail can be absent or
/// unusable: no bytes left, a different marker, a schema version this build does
/// not know, a truncated body, or a frame count that disagrees with the input
/// stream. A movie without a usable attestation is a perfectly good movie; the
/// only wrong answer would be to report an attestation that does not describe
/// this run, so a `frame_count` mismatch drops it rather than comparing against
/// the wrong length.
///
/// The checkpoint count is bounded by what the remaining input could actually
/// hold before reserving, for the same reason `frame_count` is: a hostile
/// four-byte field must not be able to request a multi-gigabyte allocation.
fn read_attestation(r: &mut BinReader<'_>, frames: usize) -> Option<Attestation> {
    if r.u32().ok()? != ATTESTATION_MAGIC {
        return None;
    }
    if r.u16().ok()? != ATTESTATION_VERSION {
        return None;
    }
    let frame_count = r.u32().ok()?;
    if frame_count as usize != frames {
        return None;
    }
    let final_hash = r.u64().ok()?;
    let declared = r.u32().ok()? as usize;
    let max_plausible = r.remaining() / core::mem::size_of::<u64>();
    let mut checkpoints = Vec::with_capacity(declared.min(max_plausible));
    for _ in 0..declared {
        checkpoints.push(r.u64().ok()?);
    }
    Some(Attestation {
        frame_count,
        final_hash,
        checkpoints,
    })
}

/// Where a movie begins. Clean-room analogue of Mesen2's `RecordMovieFrom`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StartPoint {
    /// Power-on the ROM fresh, then apply inputs from frame 0. The most
    /// durable start point across version transitions (depends only on the
    /// ROM and the deterministic power-on).
    PowerOn,
    /// Restore this embedded `.rns` snapshot, then apply inputs from there.
    /// Enables save-state branching (a movie that begins mid-game).
    SaveState(Vec<u8>),
}

/// v3.8.3 — the most memory the input of a movie may take once decoded: 1 GiB.
///
/// The file is untrusted, and one byte of it can stand for a whole [`FrameInput`]. The
/// limit is more than three days of play at 60 frames a second;
/// [`Movie::deserialize_within`] reads under another.
pub const MAX_DECODED_MOVIE_BYTES: u64 = 1 << 30;

/// v3.8.4 — the longest movie an importer of another emulator's format takes: over 19 hours
/// at NTSC's 60 frames a second, over 23 at the 50 of PAL and Dendy.
///
/// Those files are untrusted too, and some are denser than ours: four bytes of an `.fcm` can
/// stand for 16 million frames, which is most of a gibibyte once decoded. No published movie
/// comes near this length. A longer one is refused; it is not cut.
pub const MAX_IMPORTED_FRAMES: usize = 1 << 22;

/// What the importers say then.
pub const TOO_LONG: &str =
    "longer than 4,194,304 frames (19 hours on an NTSC console, 23 hours on a PAL one or a Dendy)";

/// Whether the input log in `text`, a line that opens with `|` for each frame, is longer than
/// [`MAX_IMPORTED_FRAMES`]. Asked before a frame is built, so that a refused file costs no more
/// than itself.
pub fn log_too_long(text: &str) -> bool {
    text.lines()
        .filter(|line| line.starts_with('|'))
        .nth(MAX_IMPORTED_FRAMES)
        .is_some()
}

/// Errors produced by movie encode / decode / playback.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum MovieError {
    /// The blob is shorter than the fixed header.
    #[error("movie truncated: header needs {expected} bytes, got {got}")]
    HeaderTruncated {
        /// Expected byte count.
        expected: usize,
        /// Actual byte count.
        got: usize,
    },

    /// The magic prefix is wrong.
    #[error("movie magic mismatch: expected {:?}, got {got:?}", MOVIE_MAGIC)]
    BadMagic {
        /// Bytes observed at the magic offset.
        got: [u8; 8],
    },

    /// The container format version is outside the range we understand.
    #[error("movie container format version {got} not supported (max {max})")]
    UnsupportedFormat {
        /// Version we read.
        got: u16,
        /// Highest version we accept.
        max: u16,
    },

    /// v2.9.8 — the movie was written by an older release whose format does
    /// not record everything a faithful replay needs: before format 3 the
    /// emulation options, before 4 the full board, before 5 (v3.0.0) the
    /// emulation epoch. (Until v3.0.0 the message named only the options,
    /// which stopped being the whole story at format 4.)
    #[error(
        "movie format version {got} was written by an older release of RustyNES \
         (this version replays format {min} and later), and it does not record \
         everything a faithful replay needs; re-record it with this version"
    )]
    FormatTooOld {
        /// Version we read.
        got: u16,
        /// Oldest version this build replays.
        min: u16,
    },

    /// v2.9.8 — the header flags carry a bit this build does not know.
    #[error("movie header flags {0:#04x} carry bits this build does not understand")]
    UnknownFlags(u8),

    /// v2.9.8 — the OPTIONS block is malformed (an unknown enum byte, a bad
    /// Game Genie code, a truncated field).
    #[error("movie emulation options are malformed: {0}")]
    BadOptions(OptionsDecodeError),

    /// v2.9.8 — the movie was recorded on another region (from a header that
    /// said PAL, say, where this one says NTSC). A region is built into the
    /// machine at load, so it cannot be applied; the movie is refused.
    #[error(
        "movie was recorded on {movie:?} timing but this ROM runs as {host:?}; \
         load a dump whose header declares {movie:?}"
    )]
    RegionMismatch {
        /// The movie's region.
        movie: Region,
        /// The running machine's region.
        host: Region,
    },

    /// v2.9.8 — same ROM, different header: the cartridge the movie ran on
    /// had another mapper, submapper, mirroring, RAM size, battery or
    /// trainer. Since v2.9.8 the ROM identity excludes the header, so this is
    /// what tells a re-headered dump (or a changed database correction)
    /// apart.
    #[error(
        "movie was recorded on the same ROM with a different header: the {field} \
         differs; load the dump (or game-database correction) it was made with"
    )]
    BoardMismatch {
        /// The first board field that differs.
        field: &'static str,
    },

    /// v2.9.8 — an option could not be applied to this machine (a Game Genie
    /// code that does not decode, in a hand-built movie).
    #[error("movie emulation option could not be applied: Game Genie code {0:?}")]
    OptionNotApplicable(String),

    /// v2.9.8 — the movie's embedded start-point save state predates the
    /// `.rns` container epoch 3 (ADR 0042), which v2.9.8 refuses. Kept apart
    /// from [`MovieError::BadSaveState`] so the message says what to do, in
    /// the same words as [`MovieError::FormatTooOld`].
    #[error(
        "movie starts from a save state written by an older release (container \
         version {got}, this build reads {min} and later); re-record it with this \
         version"
    )]
    StartStateTooOld {
        /// The embedded state's container version.
        got: u16,
        /// Oldest container version this build reads.
        min: u16,
    },

    /// The header declared more bytes-per-frame than this build understands.
    #[error("movie declares {got} bytes/frame; this build understands {max}")]
    UnsupportedFrameWidth {
        /// Declared width.
        got: u8,
        /// Width this build can parse.
        max: u8,
    },

    /// The region byte is not a value this build understands.
    #[error("movie region byte {0} is not a known region")]
    BadRegion(u8),

    /// v3.8.3 — the input, decoded, would take more memory than the caller allows
    /// ([`Movie::deserialize_within`]). Found from the file's counts, before anything
    /// is allocated.
    #[error("movie input needs {bytes} bytes of memory; the limit is {max}")]
    TooLarge {
        /// What the decoded input would take.
        bytes: u64,
        /// The limit it was read under.
        max: u64,
    },

    /// v3.5.0 — the INPUT EVENTS block (format 7) is malformed: an unknown
    /// event kind or device, events out of order or past the last frame, a
    /// value no input can hold, or an event that changes nothing.
    #[error("movie non-controller input events are malformed: {0}")]
    BadInputEvents(&'static str),

    /// The body (start point and/or input stream) ran past EOF.
    #[error("movie truncated mid-body at offset {0}")]
    Eof(usize),

    /// The embedded start-point save state failed to apply.
    #[error("movie start-point save state invalid: {0}")]
    BadSaveState(#[from] SnapshotError),

    /// The running ROM's hash does not match the movie's recorded hash.
    #[error("movie ROM hash mismatch (this movie was recorded against a different ROM)")]
    RomMismatch,

    /// v3.0.0 (ADR 0045) — the movie was recorded by a version of `RustyNES`
    /// that emulates differently: its [`EMULATION_EPOCH`](crate::EMULATION_EPOCH)
    /// is not this build's. Replaying it would run the recorded inputs on
    /// different timing, so it is refused rather than allowed to diverge.
    #[error(
        "movie was recorded by a version of RustyNES that emulates differently \
         (emulation epoch {movie}; this version is epoch {core}); replay it with \
         that version, or re-record it with this one"
    )]
    EpochMismatch {
        /// The epoch the movie records.
        movie: u32,
        /// This build's [`EMULATION_EPOCH`](crate::EMULATION_EPOCH).
        core: u32,
    },
}

/// A complete TAS movie: a versioned header, a start point, and the
/// per-frame input stream.
///
/// `#[non_exhaustive]` since v3.0.0 (T-API-EXTENSIBLE): build one with
/// [`Movie::new`] (or a [`MovieRecorder`] / an importer), then set the public
/// fields that differ from its defaults. A later field is then not a break.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Movie {
    /// Cartridge region the movie was recorded under. Checked, not applied:
    /// [`Movie::seek_to_start`] refuses a machine of another region.
    pub region: Region,
    /// [`Nes::rom_sha256`] of the ROM the movie was recorded against.
    pub rom_sha256: [u8; 32],
    /// v3.0.0 (ADR 0045) — the [`EMULATION_EPOCH`](crate::EMULATION_EPOCH)
    /// the movie was recorded under. [`Movie::new`] and every recorder and
    /// importer stamp the current one; [`Movie::deserialize`] refuses
    /// another.
    pub epoch: u32,
    /// v2.9.8 — every emulation-affecting host option the movie was recorded
    /// with. [`Movie::seek_to_start`] applies them before frame 0, so the
    /// replay does not depend on the player's settings. A foreign import
    /// records [`HardwareOptions::default`], the stock NES.
    pub options: HardwareOptions,
    /// v2.9.8 — the cartridge board the recording machine was built from.
    /// `None` for a foreign import (its format records no header), in which
    /// case only the ROM identity and the region are checked.
    pub board: Option<BoardDescription>,
    /// Where playback begins.
    pub start: StartPoint,
    /// Per-frame controller inputs, in playback order.
    pub frames: Vec<FrameInput>,
    /// TAS re-record count — how many times the author re-recorded a frame
    /// (the TAS piano-roll editor's edit tally; 0 for a straight linear
    /// recording). Round-trips through `.rnm` (appended after the input stream,
    /// so older readers ignore it) and the `.fm2` / `.bk2` `rerecordCount` header.
    pub rerecord_count: u32,
    /// Optional replay attestation (v2.3.2 "Lucid"): a rolling hash of the run's
    /// video output plus periodic checkpoints, letting a third party replay the
    /// movie and prove it reproduces the recorded run.
    ///
    /// `None` for every movie recorded without one, which is most of them.
    /// Appended after [`Self::rerecord_count`] behind [`ATTESTATION_MAGIC`], so
    /// an older reader stops at the re-record count and never sees it — the same
    /// additive-tail trick that field itself used, and the reason no container
    /// version bump was needed.
    pub attestation: Option<Attestation>,
}

impl Movie {
    /// v3.0.0 — a movie at the current [`EMULATION_EPOCH`](crate::EMULATION_EPOCH)
    /// with no re-records and no attestation. Set
    /// [`Self::rerecord_count`] or [`Self::attestation`] afterwards when they
    /// apply; the struct is `#[non_exhaustive]`, so this is how code outside
    /// `rustynes-core` builds one.
    #[must_use]
    pub const fn new(
        region: Region,
        rom_sha256: [u8; 32],
        options: HardwareOptions,
        board: Option<BoardDescription>,
        start: StartPoint,
        frames: Vec<FrameInput>,
    ) -> Self {
        Self {
            region,
            rom_sha256,
            epoch: crate::EMULATION_EPOCH,
            options,
            board,
            start,
            frames,
            rerecord_count: 0,
            attestation: None,
        }
    }

    /// Number of input frames in the movie.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.frames.len()
    }

    /// `true` if the movie has no input frames.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Serialize the movie to its `.rnm` byte representation.
    ///
    /// Deterministic: the same `Movie` always produces identical bytes.
    #[must_use]
    pub fn serialize(&self) -> Vec<u8> {
        let frame_count = u32::try_from(self.frames.len()).expect("frame count exceeds u32");
        let body_hint = self.frames.len() * usize::from(BYTES_PER_FRAME);
        let mut w = BinWriter::with_capacity(48 + body_hint);
        w.bytes(MOVIE_MAGIC);
        w.u16(MOVIE_FORMAT_VERSION);
        // v3.0.0 (format 5, ADR 0045): the emulation epoch, beside the
        // version so a tool can read both without parsing further.
        w.u32(self.epoch);
        w.u8(region_to_byte(self.region));
        let mut flags = match &self.start {
            StartPoint::PowerOn => 0,
            StartPoint::SaveState(_) => FLAG_HAS_SAVE_STATE,
        };
        if self.board.is_some() {
            flags |= FLAG_HAS_BOARD;
        }
        w.u8(flags);
        w.bytes(&self.rom_sha256);
        w.u32(frame_count);
        w.u8(BYTES_PER_FRAME);
        // v2.9.8 (format 3) — the OPTIONS block, length-prefixed so the
        // decoder can bound it and confirm it consumed exactly what was
        // written.
        let mut opts = BinWriter::with_capacity(48);
        self.options.write_to(&mut opts);
        if let Some(board) = &self.board {
            board.write_to(&mut opts);
        }
        w.lp_bytes(&opts.into_vec());
        if let StartPoint::SaveState(blob) = &self.start {
            w.lp_bytes(blob);
        }
        write_frames(&mut w, &self.frames);
        // Trailing re-record count (v1.8.9). Appended AFTER the fixed-count input
        // stream so a reader that stops at `frame_count` records — including older
        // builds — simply ignores it; deserialize below reads it when present and
        // defaults to 0 otherwise. No format-version bump needed.
        w.u32(self.rerecord_count);
        // Optional attestation tail (v2.3.2 "Lucid"). Written only when present,
        // so a movie without one is byte-for-byte what previous versions wrote.
        if let Some(att) = &self.attestation {
            w.u32(ATTESTATION_MAGIC);
            w.u16(ATTESTATION_VERSION);
            w.u32(att.frame_count);
            w.u64(att.final_hash);
            w.u32(u32::try_from(att.checkpoints.len()).unwrap_or(u32::MAX));
            for &c in &att.checkpoints {
                w.u64(c);
            }
        }
        w.into_vec()
    }

    /// Parse a `.rnm` movie from its byte representation.
    ///
    /// # Errors
    ///
    /// Returns [`MovieError`] for a bad magic, an unsupported container
    /// version, an unknown region byte, a frame width this build can't
    /// parse, or a truncated body. Never panics on malformed input.
    pub fn deserialize(bytes: &[u8]) -> Result<Self, MovieError> {
        Self::deserialize_within(bytes, MAX_DECODED_MOVIE_BYTES)
    }

    /// v3.8.3 — [`Self::deserialize`] with a limit of the caller's on the memory the
    /// decoded input may take, in place of `MAX_DECODED_MOVIE_BYTES`.
    ///
    /// # Errors
    ///
    /// As [`Self::deserialize`].
    pub fn deserialize_within(bytes: &[u8], max_decoded: u64) -> Result<Self, MovieError> {
        Self::parse(bytes, false, max_decoded)
    }

    /// v3.8.0 (`T-GHOST-RACE`, ADR 0053) -- [`Self::deserialize`] without the
    /// emulation-epoch check, **for a ghost only**: a recording replayed on a
    /// second console beside the player's, where it can mislead nobody but
    /// itself and its caller checks it as it plays. Everything else about the
    /// file is refused exactly as before, and so is a container format before
    /// [`MIN_GHOST_FORMAT_VERSION`]. Format 9 is read with the two options it
    /// does not know at what its versions ran: no unexpected reload DMA, and the
    /// letterless MMC5.
    ///
    /// Movie playback, the TAS editor and netplay must use
    /// [`Self::deserialize`] (ADR 0045).
    ///
    /// # Errors
    ///
    /// As [`Self::deserialize`], except [`MovieError::EpochMismatch`] and, for
    /// format 9, [`MovieError::FormatTooOld`].
    pub fn deserialize_any_epoch(bytes: &[u8]) -> Result<Self, MovieError> {
        Self::parse(bytes, true, MAX_DECODED_MOVIE_BYTES)
    }

    /// v3.8.0 — keep the first `frames` frames and drop the rest, as if the
    /// recording had been stopped there. Every input goes with its frame, the
    /// non-controller ones included, because [`FrameInput`] holds them all; the
    /// attestation is of the whole run, so it is dropped when anything is.
    ///
    /// The one way to shorten a movie: what a later format adds per frame, or
    /// about the whole run, is dealt with here.
    pub fn cut_at(&mut self, frames: usize) {
        if frames < self.frames.len() {
            self.frames.truncate(frames);
            self.attestation = None;
        }
    }

    /// `ghost` accepts another emulation epoch, and formats back to
    /// [`MIN_GHOST_FORMAT_VERSION`].
    fn parse(bytes: &[u8], ghost: bool, max_decoded: u64) -> Result<Self, MovieError> {
        // Fixed header: magic(8) + version(2) + epoch(4, format 5+) +
        // region(1) + flags(1) + sha256(32) + frame_count(4) +
        // bytes_per_frame(1) = 53 bytes.
        const HEADER_LEN: usize = 8 + 2 + 4 + 1 + 1 + 32 + 4 + 1;
        if bytes.len() < HEADER_LEN {
            return Err(MovieError::HeaderTruncated {
                expected: HEADER_LEN,
                got: bytes.len(),
            });
        }
        let mut r = BinReader::new(bytes);
        // Magic.
        let mut magic = [0u8; 8];
        r.read_into(&mut magic).map_err(map_eof)?;
        if &magic != MOVIE_MAGIC {
            return Err(MovieError::BadMagic { got: magic });
        }
        // Version.
        let format_version = r.u16().map_err(map_eof)?;
        if format_version > MOVIE_FORMAT_VERSION {
            return Err(MovieError::UnsupportedFormat {
                got: format_version,
                max: MOVIE_FORMAT_VERSION,
            });
        }
        let min = if ghost {
            MIN_GHOST_FORMAT_VERSION
        } else {
            MIN_MOVIE_FORMAT_VERSION
        };
        if format_version < min {
            return Err(MovieError::FormatTooOld {
                got: format_version,
                min,
            });
        }
        // v3.0.0 (format 5, ADR 0045): the emulation epoch. Checked before
        // anything else is parsed: a movie from a core that emulates
        // differently is refused whatever the rest of it holds.
        let epoch = r.u32().map_err(map_eof)?;
        if epoch != crate::EMULATION_EPOCH && !ghost {
            return Err(MovieError::EpochMismatch {
                movie: epoch,
                core: crate::EMULATION_EPOCH,
            });
        }
        // Region + flags.
        let region = region_from_byte(r.u8().map_err(map_eof)?)?;
        let flags = r.u8().map_err(map_eof)?;
        if flags & !KNOWN_FLAGS != 0 {
            return Err(MovieError::UnknownFlags(flags));
        }
        // ROM hash.
        let mut rom_sha256 = [0u8; 32];
        r.read_into(&mut rom_sha256).map_err(map_eof)?;
        // Frame count + width.
        let frame_count = r.u32().map_err(map_eof)? as usize;
        let bytes_per_frame = r.u8().map_err(map_eof)?;
        if bytes_per_frame == 0 || bytes_per_frame > BYTES_PER_FRAME {
            // A newer movie packs more device bytes than we understand; we
            // fail cleanly rather than mis-parse (the reserved byte exists
            // precisely so this stays a graceful error, not a corruption).
            //
            // SECURITY: a `bytes_per_frame` of 0 is likewise rejected. With a
            // zero-width record each frame read (`r.take(0)`) consumes no input,
            // so the `for _ in 0..frame_count` loop below would push
            // `frame_count` (an untrusted u32, up to ~4.3 billion) empty frames
            // out of a finite file — an OOM DoS (found by the `movie` fuzz
            // target). A real movie always writes the fixed `BYTES_PER_FRAME`
            // (>= 1), so rejecting 0 costs no legitimate file.
            return Err(MovieError::UnsupportedFrameWidth {
                got: bytes_per_frame,
                max: BYTES_PER_FRAME,
            });
        }
        // v2.9.8 — the OPTIONS block. Decoded from its own bounded slice, and
        // required to be consumed exactly: trailing bytes would mean a later
        // format added a field this build would otherwise silently ignore.
        let block = r.lp_bytes().map_err(map_eof)?;
        let mut br = BinReader::new(block);
        let options = if format_version == 9 {
            HardwareOptions::read_from_format_9(&mut br)
        } else {
            HardwareOptions::read_from(&mut br)
        }
        .map_err(MovieError::BadOptions)?;
        let board = if flags & FLAG_HAS_BOARD != 0 {
            Some(BoardDescription::read_from(&mut br).map_err(MovieError::BadOptions)?)
        } else {
            None
        };
        if br.remaining() != 0 {
            return Err(MovieError::BadOptions("unexpected bytes after the options"));
        }
        // Start point.
        let start = if flags & FLAG_HAS_SAVE_STATE != 0 {
            let blob = r.lp_bytes().map_err(map_eof)?;
            StartPoint::SaveState(blob.to_vec())
        } else {
            StartPoint::PowerOn
        };
        // Input stream: `frame_count` records of `bytes_per_frame` bytes
        // (`width >= 1`, enforced above).
        let width = usize::from(bytes_per_frame);
        // SECURITY: `frame_count` is untrusted; `read_frames` bounds the
        // reservation by what the input holds (see it for the full note).
        let frames = read_frames(&mut r, frame_count, width, max_decoded)?;
        // Optional trailing re-record count (v1.8.9). Absent in pre-v1.8.9 `.rnm`
        // files, which stop exactly at the input stream — default to 0.
        let rerecord_count = r.u32().unwrap_or(0);
        // Optional attestation tail (v2.3.2 "Lucid"). Absent in every movie
        // recorded before it existed, and in any recorded without it — so a
        // missing or unrecognized marker yields `None` rather than an error.
        let attestation = read_attestation(&mut r, frames.len());
        Ok(Self {
            region,
            rom_sha256,
            epoch,
            options,
            board,
            start,
            frames,
            rerecord_count,
            attestation,
        })
    }

    /// Rewind a running emulator to this movie's start point, ready to replay
    /// from frame 0.
    ///
    /// Checks first, then changes the machine: the ROM identity, the region
    /// and (for a recorded movie) the [`BoardDescription`] must match, or the
    /// call fails with `nes` untouched. Then it applies the movie's
    /// [`HardwareOptions`] -- v2.9.8: the recorded console model, die
    /// revisions, power-on fills, overclock, Four Score, Vs. settings,
    /// mirroring override and Game Genie codes replace the player's -- and
    /// moves to the start point: for [`StartPoint::PowerOn`] a power cycle
    /// with cleared cartridge RAM ([`power_on_for_movie`]), for
    /// [`StartPoint::SaveState`] the embedded snapshot.
    ///
    /// A start refused after the checks -- an old or malformed start state,
    /// an undecodable code -- also leaves `nes` as it was: the call takes a
    /// rollback point first and restores it on any error.
    ///
    /// After a successful start the player's options are not restored here;
    /// a host that wants them back captures them first ([`HardwareOptions::capture`]) and calls
    /// [`HardwareOptions::restore_after_playback`] when playback ends.
    ///
    /// # Errors
    ///
    /// [`MovieError::EpochMismatch`] for a movie recorded under another
    /// emulation epoch (ADR 0045); [`MovieError::RomMismatch`],
    /// [`MovieError::RegionMismatch`] or [`MovieError::BoardMismatch`] for a
    /// different machine;
    /// [`MovieError::OptionNotApplicable`] for a Game Genie code that does
    /// not decode; [`MovieError::BadSaveState`] if the embedded snapshot is
    /// malformed.
    pub fn seek_to_start(&self, nes: &mut Nes) -> Result<(), MovieError> {
        self.check_epoch()?;
        self.seek_to_start_any_epoch(nes)
    }

    /// v3.8.0 (`T-GHOST-RACE`, ADR 0053) -- [`Self::seek_to_start`] without the
    /// emulation-epoch check, **for a ghost only**; see
    /// [`Self::deserialize_any_epoch`]. The ROM, region, board and start state
    /// are checked as ever.
    ///
    /// # Errors
    ///
    /// As [`Self::seek_to_start`], except [`MovieError::EpochMismatch`].
    pub fn seek_to_start_any_epoch(&self, nes: &mut Nes) -> Result<(), MovieError> {
        if nes.rom_sha256() != &self.rom_sha256 {
            return Err(MovieError::RomMismatch);
        }
        if nes.region() != self.region {
            return Err(MovieError::RegionMismatch {
                movie: self.region,
                host: nes.region(),
            });
        }
        if let Some(board) = &self.board
            && let Some(field) = board.first_difference(&BoardDescription::capture(nes))
        {
            return Err(MovieError::BoardMismatch { field });
        }
        // A refused start must leave the player's game as it was. The options
        // are applied before the start point is reached, and `apply` rewrites
        // work RAM and palette RAM, so take a rollback point first. A
        // snapshot per movie start costs one serialisation; seeking is not a
        // per-frame call.
        let prior_options = HardwareOptions::capture(nes);
        let prior_state = nes.snapshot();
        // v3.8.3: nor may it lose what waits for the host and is in no snapshot.
        let unsaved = nes.take_unsaved();
        let result = self.enter_start(nes);
        if result.is_err() {
            // This order: the player's `apply` rewrites the fills, then the
            // restore puts the running game's RAM and palette back over them.
            // Neither can fail: the codes decoded when they were captured,
            // and the blob is this machine's own snapshot.
            let options_back = prior_options.apply(nes);
            let state_back = nes.restore_quiet(&prior_state);
            debug_assert!(options_back.is_ok() && state_back.is_ok());
            nes.put_unsaved(unsaved);
        } else {
            nes.drop_unsaved(unsaved);
        }
        result
    }

    /// v3.0.0 (ADR 0045): refuse a movie recorded under another emulation
    /// epoch. [`Self::deserialize`] checks the field it parses; this checks
    /// the field as it stands, because `epoch` is public and a [`Movie`] can
    /// be built or edited in memory, and playback must not trust that it came
    /// through `deserialize` (a review finding on #588).
    const fn check_epoch(&self) -> Result<(), MovieError> {
        if self.epoch != crate::EMULATION_EPOCH {
            return Err(MovieError::EpochMismatch {
                movie: self.epoch,
                core: crate::EMULATION_EPOCH,
            });
        }
        Ok(())
    }

    /// The mutating half of [`Self::seek_to_start`], after the identity
    /// checks; its caller rolls the machine back if this fails.
    fn enter_start(&self, nes: &mut Nes) -> Result<(), MovieError> {
        // Applied BEFORE the start point is reached. For a power-on start the
        // power cycle must see the movie's stored power-on knobs (fills,
        // console model, die revision); for a save-state start the restore
        // then replaces whatever RAM / palette the fills wrote.
        self.options
            .apply(nes)
            .map_err(MovieError::OptionNotApplicable)?;
        match &self.start {
            StartPoint::PowerOn => power_on_for_movie(nes),
            StartPoint::SaveState(blob) => {
                nes.restore(blob).map_err(|e| match e {
                    SnapshotError::FormatTooOld { got, min } => {
                        MovieError::StartStateTooOld { got, min }
                    }
                    other => MovieError::BadSaveState(other),
                })?;
                // The options are configuration, not save-state, so a restore
                // leaves them alone; re-asserting the live ones is cheap and
                // keeps that a checked fact rather than an assumption.
                self.options
                    .apply_live(nes)
                    .map_err(MovieError::OptionNotApplicable)?;
            }
        }
        Ok(())
    }

    /// v2.3.2 "Lucid" — replay this movie and check it reproduces its
    /// attestation.
    ///
    /// Seeks `nes` to the movie's start point, replays the whole input stream,
    /// and compares the resulting rolling hash (and every checkpoint along the
    /// way) against what the movie recorded. Anyone with the ROM and the `.rnm`
    /// can run it and get the same answer, so an accidental divergence — a
    /// different build, a nondeterminism bug, a corrupted file — or a casual
    /// edit to the input stream, the start point, or the claimed hash shows up
    /// as a [`VerifyOutcome::Mismatch`].
    ///
    /// **Reproducibility, not provenance.** The digest is a 64-bit FNV-1a
    /// variant: tamper-evident, not forgery-resistant. A `Match` means "these inputs,
    /// applied to this ROM, on a verifier configured like the recorder, produce
    /// this video". It does not establish who produced the movie, and a
    /// motivated forger can edit the movie and recompute the digest.
    ///
    /// Consumes real emulation time — it runs every frame of the movie.
    ///
    /// # Errors
    ///
    /// [`MovieError::EpochMismatch`] for a movie from another emulation epoch
    /// (checked first, attested or not), [`MovieError::RomMismatch`] if `nes`
    /// is running a different ROM, or [`MovieError::BadSaveState`] if an
    /// embedded start point is malformed.
    /// A movie with no attestation is **not** an error; it returns
    /// [`VerifyOutcome::NotAttested`], because "this movie makes no claim" and
    /// "this movie makes a false claim" are different answers.
    pub fn verify(&self, nes: &mut Nes) -> Result<VerifyOutcome, MovieError> {
        // Before the attestation question: a movie from another epoch cannot
        // be replayed here at all, which is a stronger answer than "makes no
        // claim".
        self.check_epoch()?;
        let Some(att) = self.attestation.as_ref() else {
            return Ok(VerifyOutcome::NotAttested);
        };
        self.seek_to_start(nes)?;
        let mut builder = AttestationBuilder::new();
        let mut first_bad_checkpoint = None;
        let mut player = MoviePlayer::new(self);
        let mut idx = 0usize;
        while player.apply_next(nes) {
            let input = self.frames.get(idx).copied().unwrap_or_default();
            idx += 1;
            let fb = nes.run_frame();
            builder.push_frame(input, fb);
            // Compare each checkpoint as it is produced rather than collecting
            // and diffing afterwards: the first disagreement is the useful one,
            // and it localizes the divergence to a 64-frame window.
            if builder
                .frame_count()
                .is_multiple_of(ATTESTATION_CHECKPOINT_INTERVAL)
                && first_bad_checkpoint.is_none()
            {
                let idx = builder.frame_count() / ATTESTATION_CHECKPOINT_INTERVAL - 1;
                // Compare ONLY against a checkpoint the movie actually recorded.
                // `get()` returning `None` means "no recorded value here", not
                // "mismatch": treating absence as disagreement made a short
                // checkpoint list report a divergence even when every hash the
                // movie does carry — including the final one — matched. The
                // final hash is the gate; the checkpoints only localize.
                if let Some(&want) = att.checkpoints.get(idx as usize)
                    && want != builder.current_hash()
                {
                    first_bad_checkpoint = Some(idx);
                }
            }
        }
        let got = builder.current_hash();
        let frames = builder.frame_count();
        if got == att.final_hash && first_bad_checkpoint.is_none() {
            Ok(VerifyOutcome::Match { frames, hash: got })
        } else {
            Ok(VerifyOutcome::Mismatch {
                frames,
                expected: att.final_hash,
                got,
                first_bad_checkpoint,
            })
        }
    }
}

/// Records the per-frame input stream applied to an emulator.
///
/// Usage (caller-driven, mirrors the frontend's per-frame loop):
///
/// ```ignore
/// let mut rec = MovieRecorder::power_on(&nes);
/// loop {
///     nes.set_buttons(0, p1);
///     nes.set_buttons(1, p2);
///     rec.capture(&nes); // BEFORE run_frame — captures the inputs it consumes
///     nes.run_frame();
/// }
/// let movie = rec.finish();
/// ```
#[derive(Clone, Debug)]
pub struct MovieRecorder {
    region: Region,
    rom_sha256: [u8; 32],
    options: HardwareOptions,
    board: BoardDescription,
    start: StartPoint,
    frames: Vec<FrameInput>,
    /// v2.3.2 "Lucid" — optional attestation accumulator. `None` (the default)
    /// records a plain movie, byte-for-byte what previous versions produced.
    attestation: Option<AttestationBuilder>,
}

/// v2.9.0 — the state every [`StartPoint::PowerOn`] movie starts from.
///
/// A power cycle, then cartridge RAM zeroed: what a fresh load with no save
/// file holds (every board allocates it zeroed).
///
/// # Why this is not just `power_cycle`
///
/// From v2.9.0 [`Nes::power_cycle`] KEEPS battery-backed RAM, as a console
/// does. Before, it rebuilt the mapper with all cartridge RAM cleared, which
/// made a Power Cycle erase the player's `.sav` once the desktop began
/// persisting saves (v2.7.3). A power-on movie still has to start from clean
/// save RAM -- the maintainer's decision of 2026-09-26, `TASVideos`'
/// convention -- or it would replay differently with and without a save. So
/// hosts call this before [`MovieRecorder::power_on`], and
/// [`Movie::seek_to_start`] calls it on playback.
///
/// Only the emulator's copy is cleared. The `.sav` file on disk is untouched,
/// but a host that persists save RAM will write the cleared contents back if
/// the movie session runs long enough to reach the game's own save routine --
/// the same as that routine running during the movie. FDS disk sides are not
/// cartridge RAM and are not reset by this.
///
/// # The options survive the power cycle (v2.9.8)
///
/// Before v2.9.8 [`Nes::power_cycle`] rebuilt the PPU and dropped the
/// PPU-held knobs (OAM decay, the overclock, the fast dot path) to their
/// defaults, so a recording started with OAM decay off whatever the player
/// had set, and nothing recorded that. The options are captured first and the
/// live ones re-applied after the cycle, so the machine a movie starts on is
/// the one its [`HardwareOptions`] describe, on the recording side and the
/// playback side alike. Since v2.9.8 the cycle keeps every setting itself
/// (the PPU and APU ones as well as the bus-held console model, die
/// revisions, power-on fills, Four Score, Game Genie ...), so the
/// re-application is a guarantee rather than a repair: it holds whatever a
/// future cycle might drop. The power-on fills are not re-applied: the cycle
/// itself already filled RAM and palette RAM from the stored selection.
pub fn power_on_for_movie(nes: &mut Nes) {
    let options = HardwareOptions::capture(nes);
    nes.power_cycle();
    // Not `sram_mut().fill(0)`: on a flash board (v2.9.6) the save is the PRG
    // image, and a never-saved flash is the ROM as loaded, not zeros.
    nes.clear_save_data();
    // v3.7.4 (review on #739): the Data Recorder's tape starts rewound and
    // stopped. A movie carries the transport but not the tape's place, so a
    // tape left mid-way would replay from a different sample.
    nes.rewind_tape_for_movie();
    // Codes captured from this same machine always decode again.
    let reapplied = options.apply_live(nes);
    debug_assert!(reapplied.is_ok(), "captured options re-apply");
    // The fast dot path is not an option (it selects a code path, not a
    // behaviour) and the cycle keeps it since v2.9.8, so starting a movie does
    // not change which PPU path the player runs. Until v2.9.8 it was captured
    // and re-set here by hand.
}

impl MovieRecorder {
    /// Begin recording a movie that starts from a fresh power-on of the ROM
    /// `nes` is running. The caller is responsible for calling
    /// [`power_on_for_movie`] on `nes` before the first captured frame so the
    /// recording starts from the same state a replay will reconstruct.
    ///
    /// v2.9.8: the machine's [`HardwareOptions`] and [`BoardDescription`] are
    /// captured here and written into the movie, so a host must set its
    /// options before this call, not after.
    #[must_use]
    pub fn power_on(nes: &Nes) -> Self {
        Self {
            region: nes.region(),
            rom_sha256: *nes.rom_sha256(),
            options: HardwareOptions::capture(nes),
            board: BoardDescription::capture(nes),
            start: StartPoint::PowerOn,
            frames: Vec::new(),
            attestation: None,
        }
    }

    /// Begin recording a movie that starts from `nes`'s *current* state (a
    /// branch point). Captures a snapshot now and embeds it as the start
    /// point; the input stream is recorded from here forward.
    #[must_use]
    pub fn from_current_state(nes: &Nes) -> Self {
        Self {
            region: nes.region(),
            rom_sha256: *nes.rom_sha256(),
            options: HardwareOptions::capture(nes),
            board: BoardDescription::capture(nes),
            start: StartPoint::SaveState(nes.snapshot()),
            frames: Vec::new(),
            attestation: None,
        }
    }

    /// Record the controller inputs currently held on `nes`. Call this each
    /// frame *before* [`Nes::run_frame`], after the frontend has applied its
    /// `set_buttons` calls — this captures exactly the inputs the upcoming
    /// frame consumes.
    ///
    /// # All four ports (v2.9.8)
    ///
    /// Reads `nes.buttons(0..=3)`. Until v2.9.8 [`FrameInput`] modelled ports
    /// 0 and 1 only, so a four-player session recorded half of what drove it
    /// and diverged on playback; the `.rnm` format 3 epoch widened the record
    /// and the struct together. Since v3.5.0 (format 7) the inputs that are
    /// not controller buttons -- expansion devices, the Famicom microphone,
    /// Vs. coins / service, FDS disk swaps, Datach scans -- are recorded too
    /// ([`FrameInput::held_on`] fills [`FrameInput::extra`]); see
    /// `docs/frontend.md` § "The non-controller inputs".
    pub fn capture(&mut self, nes: &Nes) {
        self.frames.push(FrameInput::held_on(nes));
    }

    /// Record an explicit frame of input (for callers that drive input
    /// programmatically rather than through `set_buttons`).
    pub fn capture_input(&mut self, input: FrameInput) {
        self.frames.push(input);
    }

    /// Number of frames captured so far.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.frames.len()
    }

    /// `true` if no frames have been captured.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// v2.9.8 — the options this recording was started with, which the movie
    /// will carry. A host holds them in place for the length of the recording
    /// ([`HardwareOptions::apply_live`] each frame), because the movie records
    /// them once, at the start.
    #[must_use]
    pub const fn options(&self) -> &HardwareOptions {
        &self.options
    }

    /// v2.3.2 "Lucid" — start accumulating a replay attestation.
    ///
    /// Call before the first frame. The caller must then call
    /// [`Self::attest_frame`] after every `run_frame`, in lockstep with
    /// [`Self::capture`], or the recorded hash will describe a different run
    /// than the input stream does — which [`Movie::verify`] would then report as
    /// a mismatch, correctly but unhelpfully.
    pub fn enable_attestation(&mut self) {
        self.attestation = Some(AttestationBuilder::new());
    }

    /// Abandon an in-progress attestation, keeping the recording itself.
    ///
    /// For a host that rewinds or otherwise moves the emulator off the timeline
    /// the accumulated hash describes. Once dropped it is not resumed: the
    /// prefix already folded in cannot be un-folded, and a partial hash that
    /// silently covers only part of the run would be worse than none.
    pub fn disable_attestation(&mut self) {
        self.attestation = None;
    }

    /// Fold this frame's video output into the attestation.
    ///
    /// A no-op unless [`Self::enable_attestation`] was called. Pass the slice
    /// `Nes::run_frame` returned (or `Nes::framebuffer()`), AFTER the frame ran.
    ///
    /// Uses the input recorded by the matching [`Self::capture`], so the two
    /// must stay in lockstep — one `capture` then one `attest_frame` per frame.
    /// If they drift the recorded frame counts disagree and `Movie::deserialize`
    /// drops the tail, which is the safe direction.
    pub fn attest_frame(&mut self, framebuffer: &[u8]) {
        // The input for THIS frame is the one `capture` just pushed.
        let input = self.frames.last().copied().unwrap_or_default();
        if let Some(a) = self.attestation.as_mut() {
            a.push_frame(input, framebuffer);
        }
    }

    /// Finish recording and produce the [`Movie`].
    #[must_use]
    pub fn finish(self) -> Movie {
        Movie {
            region: self.region,
            rom_sha256: self.rom_sha256,
            epoch: crate::EMULATION_EPOCH,
            options: self.options,
            board: Some(self.board),
            start: self.start,
            frames: self.frames,
            // A linear recording has no re-records by construction; TAStudio
            // sets a real count when it exports an edited movie.
            rerecord_count: 0,
            attestation: self.attestation.map(AttestationBuilder::finish),
        }
    }
}

/// Plays a movie back, feeding its recorded inputs into an emulator one frame
/// at a time.
///
/// Usage (caller-driven; the player applies `set_buttons`, the caller runs
/// the frame):
///
/// ```ignore
/// movie.seek_to_start(&mut nes)?;
/// let mut player = MoviePlayer::new(&movie);
/// while player.apply_next(&mut nes) {
///     nes.run_frame();
/// }
/// ```
#[derive(Clone, Debug)]
pub struct MoviePlayer<'a> {
    movie: &'a Movie,
    cursor: usize,
}

impl<'a> MoviePlayer<'a> {
    /// Create a player positioned at frame 0 of `movie`.
    #[must_use]
    pub const fn new(movie: &'a Movie) -> Self {
        Self { movie, cursor: 0 }
    }

    /// Total frames in the movie.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.movie.frames.len()
    }

    /// `true` if the movie has no frames.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.movie.frames.is_empty()
    }

    /// Index of the frame that [`Self::apply_next`] will apply next.
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// `true` if every frame has been played.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.cursor >= self.movie.frames.len()
    }

    /// Peek the next frame's input without advancing.
    #[must_use]
    pub fn peek(&self) -> Option<FrameInput> {
        self.movie.frames.get(self.cursor).copied()
    }

    /// Apply the next frame's recorded input to `nes` via `set_buttons` and
    /// advance the cursor. Returns `false` (without applying anything) once
    /// the movie is exhausted — the caller stops its replay loop on `false`.
    ///
    /// Call this *before* [`Nes::run_frame`], mirroring the record-side
    /// `capture` ordering, so the same inputs are applied to the same frame.
    pub fn apply_next(&mut self, nes: &mut Nes) -> bool {
        let Some(input) = self.movie.frames.get(self.cursor).copied() else {
            return false;
        };
        input.apply_to(nes);
        self.cursor += 1;
        true
    }

    /// Reset the cursor back to frame 0 (the caller is responsible for
    /// re-seeking `nes` via [`Movie::seek_to_start`]).
    pub const fn rewind(&mut self) {
        self.cursor = 0;
    }
}

const fn region_to_byte(region: Region) -> u8 {
    match region {
        Region::Ntsc => 0,
        Region::Pal => 1,
        Region::Dendy => 2,
    }
}

const fn region_from_byte(b: u8) -> Result<Region, MovieError> {
    match b {
        0 => Ok(Region::Ntsc),
        1 => Ok(Region::Pal),
        2 => Ok(Region::Dendy),
        other => Err(MovieError::BadRegion(other)),
    }
}

/// Map a `SnapshotError::Eof`-style truncation reading the movie body into a
/// movie-level [`MovieError::Eof`]. Other snapshot errors cannot arise from
/// the `BinReader` calls in this module (they only read fixed primitives).
fn map_eof(e: SnapshotError) -> MovieError {
    match e {
        SnapshotError::Eof(off) => MovieError::Eof(off),
        other => MovieError::BadSaveState(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nes::PowerOnRam;
    use alloc::vec;

    /// A log of these frames, where `x` holds A and anything else nothing.
    fn marked(frames: &str) -> Vec<FrameInput> {
        let pad = |c| {
            if c == 'x' {
                Buttons::A
            } else {
                Buttons::empty()
            }
        };
        let frame = |c| FrameInput::new(pad(c), Buttons::empty());
        frames.chars().map(frame).collect()
    }

    /// A bounded compare stops where the next run starts, and not inside the
    /// last one it gives; going on from there gives the rest.
    #[test]
    fn a_bounded_compare_stops_between_runs() {
        let (a, b) = (marked("xx.xxx..x."), marked(".........."));
        let runs = [(0, 1), (3, 5), (8, 8)];
        let up_to = |limit| diff_input_ranges_up_to(&a, &b, None, limit);
        assert_eq!(diff_input_ranges(&a, &b, None), runs);
        assert_eq!(up_to(0), (vec![], Some(0)));
        assert_eq!(up_to(1), (runs[..1].to_vec(), Some(3)));
        assert_eq!(up_to(2), (runs[..2].to_vec(), Some(8)));
        assert_eq!(up_to(3), (runs.to_vec(), None), "exactly as many");
        assert_eq!(up_to(4), (runs.to_vec(), None));
        assert_eq!(diff_input_ranges_up_to(&a, &a, None, 0), (vec![], None));

        let mut given = Vec::new();
        let mut from = Some(0);
        while let Some(first) = from {
            let window = Some((first, usize::MAX));
            let (mut runs, next) = diff_input_ranges_up_to(&a, &b, window, 1);
            given.append(&mut runs);
            from = next;
        }
        assert_eq!(given, runs);
    }

    /// A run past the window's last frame is neither given nor announced, and
    /// one across it is cut there.
    #[test]
    fn a_bounded_compare_ends_with_its_window() {
        let (a, b) = (marked("xx.xxx..x."), marked(".........."));
        let within = |last| diff_input_ranges_up_to(&a, &b, Some((1, last)), 1);
        assert_eq!(within(2), (vec![(1, 1)], None));
        assert_eq!(within(3), (vec![(1, 1)], Some(3)));
        let cut = diff_input_ranges_up_to(&a, &b, Some((1, 4)), 2);
        assert_eq!(cut, (vec![(1, 1), (3, 4)], None));
    }

    // ----------------------------------------------------------------- v2.3.2
    // Replay attestation ("Lucid" phase 4)
    // -------------------------------------------------------------------------

    /// Record a short attested run and prove it replays to the same hash.
    ///
    /// This is the whole feature in one test: the claim is not "the hash is
    /// stable" but "an independent replay re-derives it", which is what makes
    /// the record evidence rather than decoration.
    #[test]
    fn attested_movie_verifies_against_an_independent_replay() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        for _ in 0..8 {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let movie = rec.finish();
        let att = movie.attestation.as_ref().expect("attestation recorded");
        assert_eq!(att.frame_count, 8);

        // A SEPARATE emulator instance, as a third party would use.
        let mut fresh = Nes::from_rom(&rom).expect("parse");
        match movie.verify(&mut fresh).expect("verify runs") {
            VerifyOutcome::Match { frames, hash } => {
                assert_eq!(frames, 8);
                assert_eq!(hash, att.final_hash);
            }
            other => panic!("expected a match, got {other:?}"),
        }
    }

    /// The attestation survives the `.rnm` round-trip, and a movie WITHOUT one
    /// still serializes to exactly the bytes it did before this feature existed.
    #[test]
    fn attestation_round_trips_and_is_absent_when_not_recorded() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");

        // Plain recording: no attestation, and the tail is not written.
        let mut plain = MovieRecorder::power_on(&nes);
        plain.capture(&nes);
        let _ = nes.run_frame();
        let plain = plain.finish();
        assert!(plain.attestation.is_none());
        let plain_bytes = plain.serialize();
        let reparsed = Movie::deserialize(&plain_bytes).expect("round-trip");
        assert_eq!(reparsed, plain);
        assert!(reparsed.attestation.is_none());

        // Attested recording: the tail round-trips intact.
        let mut nes2 = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes2);
        rec.enable_attestation();
        // Enough frames to cross a checkpoint boundary.
        for _ in 0..(ATTESTATION_CHECKPOINT_INTERVAL + 3) {
            rec.capture(&nes2);
            let fb = nes2.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let attested = rec.finish();
        assert_eq!(attested.attestation.as_ref().unwrap().checkpoints.len(), 1);
        let bytes = attested.serialize();
        assert_eq!(Movie::deserialize(&bytes).expect("round-trip"), attested);

        // The attested file is strictly longer, and the plain one is unchanged
        // by this feature existing.
        assert!(bytes.len() > plain_bytes.len());
    }

    /// A reader that stops at the re-record count — i.e. every build before this
    /// feature — must still parse an attested movie as a plain one. Simulated by
    /// truncating the tail, which is exactly what such a reader sees.
    #[test]
    fn attested_movie_stays_readable_as_a_plain_movie() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        for _ in 0..4 {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let attested = rec.finish();
        let full = attested.serialize();

        // Everything an older reader consumes: header + inputs + rerecord count.
        // The attestation tail is 4 + 2 + 4 + 8 + 4 = 22 bytes plus checkpoints
        // (none here, 4 frames < the interval).
        let tail_len = 4 + 2 + 4 + 8 + 4;
        let older_view = &full[..full.len() - tail_len];
        let parsed = Movie::deserialize(older_view).expect("older readers still parse it");
        assert_eq!(parsed.frames, attested.frames);
        assert_eq!(parsed.rerecord_count, attested.rerecord_count);
        assert!(parsed.attestation.is_none());
    }

    /// Tampering with the input stream must be detected. This is the property
    /// that makes an attestation worth anything.
    #[test]
    fn tampering_with_the_input_stream_fails_verification() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        for _ in 0..6 {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let mut movie = rec.finish();

        // Forge the claimed hash. A replay must refuse to confirm it.
        let real = movie.attestation.as_ref().unwrap().final_hash;
        movie.attestation.as_mut().unwrap().final_hash = real ^ 1;
        let mut fresh = Nes::from_rom(&rom).expect("parse");
        match movie.verify(&mut fresh).expect("verify runs") {
            VerifyOutcome::Mismatch { expected, got, .. } => {
                assert_eq!(expected, real ^ 1);
                assert_eq!(got, real, "the replay re-derives the TRUE hash");
            }
            other => panic!("a forged hash must not verify, got {other:?}"),
        }
    }

    /// A flipped INPUT bit must fail verification even when the ROM ignores
    /// input entirely and the video output is therefore unchanged.
    ///
    /// This is the case an output-only hash gets wrong, and it is not
    /// hypothetical: an end-to-end `rustynes verify` run against a test ROM that
    /// never reads the controller happily confirmed a movie whose input log had
    /// been edited. The fix was to fold the per-frame input into the hash; this
    /// test is what keeps it folded in.
    #[test]
    fn flipped_input_fails_even_when_the_rom_ignores_input() {
        // `synth_nrom` is an infinite `JMP` — it never reads $4016, so its video
        // output is identical for every possible input stream.
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        for _ in 0..6 {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let mut movie = rec.finish();

        // Sanity: the honest movie verifies.
        let mut fresh = Nes::from_rom(&rom).expect("parse");
        assert!(matches!(
            movie.verify(&mut fresh).expect("verify runs"),
            VerifyOutcome::Match { .. }
        ));

        // Now edit the input log. The video output will be bit-identical,
        // because this ROM never looks at the controller.
        movie.frames[3].p1 = Buttons::A;
        let mut fresh = Nes::from_rom(&rom).expect("parse");
        match movie.verify(&mut fresh).expect("verify runs") {
            VerifyOutcome::Mismatch { .. } => {}
            other => panic!("an edited input log must not verify, got {other:?}"),
        }
    }

    /// v3.5.0 (attestation version 3): an edited NON-controller input fails
    /// verification too, on a ROM that reads nothing at all -- the Zapper aim
    /// and the microphone are folded into the hash beside the buttons.
    #[test]
    fn an_edited_extra_input_fails_verification() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        for i in 0..6u16 {
            nes.set_zapper(1, i, 100, false);
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let honest = rec.finish();
        let mut fresh = Nes::from_rom(&rom).expect("parse");
        assert!(matches!(
            honest.verify(&mut fresh).expect("verify runs"),
            VerifyOutcome::Match { .. }
        ));
        let edits: [fn(&mut crate::ExtraInput); 2] = [
            |e| e.microphone = true,
            |e| {
                e.devices[1] = crate::DeviceInput::Zapper {
                    x: 200,
                    y: 100,
                    trigger: false,
                };
            },
        ];
        for edit in edits {
            let mut movie = honest.clone();
            edit(movie.frames[3].extra.as_mut().expect("recorded"));
            let mut fresh = Nes::from_rom(&rom).expect("parse");
            assert!(
                matches!(
                    movie.verify(&mut fresh).expect("verify runs"),
                    VerifyOutcome::Mismatch { .. }
                ),
                "an edited extra input must not verify"
            );
        }
    }

    /// An attestation whose frame count disagrees with the input stream
    /// describes a different run, so it is dropped rather than compared against
    /// the wrong length.
    #[test]
    fn attestation_with_a_mismatched_frame_count_is_rejected_on_load() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        for _ in 0..3 {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let mut movie = rec.finish();
        movie.attestation.as_mut().unwrap().frame_count = 999;
        let bytes = movie.serialize();
        let parsed = Movie::deserialize(&bytes).expect("the movie itself is fine");
        assert_eq!(parsed.frames.len(), 3);
        assert!(
            parsed.attestation.is_none(),
            "a tail describing a different run must be dropped, not trusted"
        );
    }

    /// Drive `first_bad_checkpoint` to `Some(_)` — the path bug #12 lived on,
    /// which no test previously exercised.
    #[test]
    fn a_corrupted_checkpoint_is_localized() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        // Three checkpoint windows.
        for _ in 0..(ATTESTATION_CHECKPOINT_INTERVAL * 3) {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let mut movie = rec.finish();
        assert_eq!(movie.attestation.as_ref().unwrap().checkpoints.len(), 3);

        // Corrupt the SECOND checkpoint only. The final hash still matches, so
        // the checkpoint comparison is the only thing that can catch this.
        movie.attestation.as_mut().unwrap().checkpoints[1] ^= 0xFF;
        let mut fresh = Nes::from_rom(&rom).expect("parse");
        match movie.verify(&mut fresh).expect("verify runs") {
            VerifyOutcome::Mismatch {
                first_bad_checkpoint,
                expected,
                got,
                ..
            } => {
                assert_eq!(
                    first_bad_checkpoint,
                    Some(1),
                    "the SECOND checkpoint is the first bad one"
                );
                assert_eq!(expected, got, "the final hash still agrees");
            }
            other => panic!("a corrupted checkpoint must not verify, got {other:?}"),
        }
    }

    /// A short checkpoint list must NOT manufacture a mismatch.
    ///
    /// Regression for bug #12: `checkpoints.get(idx)` returning `None` was
    /// compared against `Some(&hash)` and read as disagreement, so an
    /// attestation carrying fewer checkpoints than the replay produces failed
    /// even when every hash it did record — and the final hash — matched.
    #[test]
    fn a_short_checkpoint_list_still_verifies() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        for _ in 0..(ATTESTATION_CHECKPOINT_INTERVAL * 2) {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let mut movie = rec.finish();
        assert_eq!(movie.attestation.as_ref().unwrap().checkpoints.len(), 2);

        // Drop the trailing checkpoint, leaving the final hash intact.
        movie.attestation.as_mut().unwrap().checkpoints.pop();
        let mut fresh = Nes::from_rom(&rom).expect("parse");
        match movie.verify(&mut fresh).expect("verify runs") {
            VerifyOutcome::Match { frames, .. } => {
                assert_eq!(frames, ATTESTATION_CHECKPOINT_INTERVAL * 2);
            }
            other => panic!(
                "a missing checkpoint is 'nothing recorded here', not a \
                 disagreement; got {other:?}"
            ),
        }
    }

    /// A rewind mid-recording must drop the attestation rather than ship one
    /// that describes a timeline the input log no longer encodes.
    #[test]
    fn disabling_attestation_mid_recording_yields_an_unattested_movie() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.enable_attestation();
        for _ in 0..4 {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        // What the frontend does on a successful `rewind_step_back`.
        rec.disable_attestation();
        for _ in 0..4 {
            rec.capture(&nes);
            let fb = nes.run_frame().to_vec();
            rec.attest_frame(&fb);
        }
        let movie = rec.finish();
        assert!(
            movie.attestation.is_none(),
            "a partial hash covering only part of the run is worse than none"
        );
        assert_eq!(movie.frames.len(), 8, "the recording itself is unaffected");
    }

    /// A movie with no attestation reports that, rather than passing or failing.
    #[test]
    fn unattested_movie_reports_not_attested() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).expect("parse");
        let mut rec = MovieRecorder::power_on(&nes);
        rec.capture(&nes);
        let _ = nes.run_frame();
        let movie = rec.finish();
        let mut fresh = Nes::from_rom(&rom).expect("parse");
        assert_eq!(
            movie.verify(&mut fresh).expect("verify runs"),
            VerifyOutcome::NotAttested
        );
    }

    /// Minimal NROM ROM that runs an infinite loop (same shape as the
    /// `nes.rs` test fixture). Deterministic boot, no input dependence in
    /// the program itself — the movie machinery is what we exercise.
    fn synth_nrom() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"NES\x1A");
        bytes.push(1); // 16 KiB PRG
        bytes.push(1); // 8 KiB CHR
        bytes.push(0);
        bytes.push(0);
        bytes.extend_from_slice(&[0u8; 8]);
        let mut prg = vec![0u8; 16 * 1024];
        prg[0] = 0x4C; // JMP $C000
        prg[1] = 0x00;
        prg[2] = 0xC0;
        let len = prg.len();
        prg[len - 4] = 0x00;
        prg[len - 3] = 0xC0;
        prg[len - 6] = 0x00;
        prg[len - 5] = 0xC0;
        prg[len - 2] = 0x00;
        prg[len - 1] = 0xC0;
        bytes.extend_from_slice(&prg);
        bytes.extend_from_slice(&vec![0u8; 8 * 1024]);
        bytes
    }

    fn fnv(bytes: &[u8]) -> u64 {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01B3);
        }
        h
    }

    fn audio_fnv(samples: &[f32]) -> u64 {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        for s in samples {
            for &b in &s.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01B3);
            }
        }
        h
    }

    /// A fixed, varied synthetic input sequence (deterministic, no RNG).
    fn synthetic_inputs(n: usize) -> Vec<FrameInput> {
        (0..n)
            .map(|i| {
                let i = u8::try_from(i % 256).unwrap();
                let p1 = Buttons::from_bits_truncate(i.wrapping_mul(37));
                let p2 = Buttons::from_bits_truncate(i.wrapping_mul(101).rotate_left(3));
                FrameInput::new(p1, p2)
            })
            .collect()
    }

    /// v2.9.0 (maintainer decision 2026-09-26) — a power-on movie starts from
    /// cleared cartridge RAM. `power_cycle` keeps cartridge RAM, as a console
    /// keeps a battery save; since v2.7.3 the desktop also loads a `.sav` into
    /// it at ROM load, so a power-on movie recorded without a save diverged on
    /// a machine that had one. Seeking to a `PowerOn` start must therefore
    /// leave cartridge RAM exactly as a fresh load with no save does: zeroed.
    /// `synth_nrom` with the header's battery bit set. The battery matters:
    /// `power_cycle` keeps battery-backed RAM (v2.9.0) and clears volatile
    /// RAM, so only a battery cart can show whether the MOVIE clears it.
    fn synth_nrom_battery() -> Vec<u8> {
        let mut rom = synth_nrom();
        rom[6] |= 0x02;
        rom
    }

    #[test]
    fn seeking_a_power_on_movie_clears_cartridge_ram() {
        let mut nes = Nes::from_rom(&synth_nrom_battery()).unwrap();
        assert!(nes.has_battery());
        assert!(!nes.sram().is_empty(), "NROM exposes its PRG-RAM");
        nes.sram_mut().fill(0xA5); // a loaded .sav, or a previous session
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: nes.region(),
            rom_sha256: *nes.rom_sha256(),
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: synthetic_inputs(1),
            rerecord_count: 0,
            attestation: None,
        };
        movie.seek_to_start(&mut nes).unwrap();
        assert!(nes.sram().iter().all(|&b| b == 0), "cartridge RAM cleared");
    }

    /// The limit's text is right for the consoles of all regions.
    #[test]
    fn the_length_limit_is_told_for_every_region() {
        for region in [Region::Ntsc, Region::Pal, Region::Dendy] {
            // The PPU's clock over the dots of a picture; NTSC leaves half a dot out.
            let (hz, dots) = match region {
                Region::Ntsc => (5_369_318.0, 89_341.5),
                Region::Pal | Region::Dendy => (5_320_342.5, 106_392.0),
            };
            let hours = f64::from(u32::try_from(MAX_IMPORTED_FRAMES).unwrap()) * dots / hz / 3600.0;
            let said = alloc::format!("{hours:.0} hours");
            assert!(TOO_LONG.contains(&said), "{region:?}: {said}");
        }
        assert!(TOO_LONG.contains("4,194,304 frames"));
    }

    /// The same rule on the RECORDING side: `power_on_for_movie` is what a
    /// host calls before `MovieRecorder::power_on`, so what is recorded and
    /// what `seek_to_start` reconstructs are the same state.
    #[test]
    fn power_on_for_movie_matches_a_fresh_load() {
        let fresh = Nes::from_rom(&synth_nrom_battery()).unwrap();
        let mut nes = Nes::from_rom(&synth_nrom_battery()).unwrap();
        nes.sram_mut().fill(0x5A);
        nes.power_cycle();
        assert_eq!(nes.sram()[0], 0x5A, "a plain power cycle keeps battery RAM");
        power_on_for_movie(&mut nes);
        assert_eq!(nes.sram(), fresh.sram());
    }

    /// v3.7.4 (review on #739) — a power-on movie starts with the tape
    /// rewound and stopped, and without a staged rewind event.
    #[test]
    fn power_on_for_movie_rewinds_and_stops_the_tape() {
        let mut nes = Nes::from_rom(&synth_nrom_battery()).unwrap();
        let wav = crate::data_recorder::encode_wav(&alloc::vec![true; 50_000]);
        nes.tape_load_wav(&wav).unwrap();
        nes.set_tape_mode(crate::data_recorder::TapeMode::Playing);
        for _ in 0..3 {
            nes.run_frame();
        }
        let cycle = nes.bus().cycle();
        assert!(nes.data_recorder().unwrap().position_at(cycle) > 0);
        power_on_for_movie(&mut nes);
        let r = nes.data_recorder().unwrap();
        assert_eq!(r.mode(), crate::data_recorder::TapeMode::Stopped);
        assert_eq!(r.position_at(nes.bus().cycle()), 0);
        assert_eq!(r.len(), 50_000, "the tape itself is kept");
        assert!(!nes.tape_rewound_this_frame(), "no rewind event staged");
    }

    #[test]
    fn format_round_trip_power_on() {
        let inputs = synthetic_inputs(120);
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0xAB; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: inputs,
            rerecord_count: 0,
            attestation: None,
        };
        let bytes = movie.serialize();
        let back = Movie::deserialize(&bytes).expect("round-trip");
        assert_eq!(movie, back);
    }

    #[test]
    fn rerecord_count_round_trips_and_defaults_for_legacy_rnm() {
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0x5A; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: synthetic_inputs(10),
            rerecord_count: 4242,
            attestation: None,
        };
        let bytes = movie.serialize();
        // A full round-trip preserves the count.
        assert_eq!(Movie::deserialize(&bytes).unwrap().rerecord_count, 4242);
        // A pre-v1.8.9 `.rnm` ends exactly at the input stream (no trailing
        // count). Dropping the appended u32 must still parse, defaulting the
        // count to 0 rather than erroring — the back-compat contract.
        let legacy = &bytes[..bytes.len() - 4];
        let back = Movie::deserialize(legacy).expect("legacy .rnm still parses");
        assert_eq!(back.rerecord_count, 0);
        assert_eq!(back.frames.len(), 10);
    }

    #[test]
    fn format_round_trip_with_save_state_start() {
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Pal,
            rom_sha256: [0x11; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::SaveState(vec![1, 2, 3, 4, 5, 6, 7, 8]),
            frames: synthetic_inputs(8),
            rerecord_count: 0,
            attestation: None,
        };
        let bytes = movie.serialize();
        let back = Movie::deserialize(&bytes).expect("round-trip");
        assert_eq!(movie, back);
    }

    #[test]
    fn deserialize_rejects_bad_magic_cleanly() {
        let mut bytes = vec![0u8; 53];
        bytes[..8].copy_from_slice(b"NOTAMOVI");
        assert!(matches!(
            Movie::deserialize(&bytes),
            Err(MovieError::BadMagic { .. })
        ));
    }

    #[test]
    fn deserialize_rejects_too_new_format_cleanly() {
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: Vec::new(),
            rerecord_count: 0,
            attestation: None,
        };
        let mut bytes = movie.serialize();
        // Bump the format-version field (offset 8) past what we support.
        bytes[8] = 0xFF;
        bytes[9] = 0xFF;
        assert!(matches!(
            Movie::deserialize(&bytes),
            Err(MovieError::UnsupportedFormat { .. })
        ));
    }

    #[test]
    fn deserialize_rejects_truncated_header() {
        assert!(matches!(
            Movie::deserialize(&[0u8; 10]),
            Err(MovieError::HeaderTruncated { .. })
        ));
    }

    #[test]
    fn deserialize_hostile_frame_count_does_not_oom() {
        // frame_count is the 4-byte LE field right after the 32-byte rom hash
        // (offset 8 + 2 + 1 + 1 + 32 = 44).
        // magic + version + epoch (format 5) + region + flags + sha256.
        const FRAME_COUNT_OFF: usize = 8 + 2 + 4 + 1 + 1 + 32;
        // A tiny (header-only) movie whose `frame_count` field claims ~4.3
        // billion frames. The old `Vec::with_capacity(frame_count)` would try to
        // reserve multiple gigabytes before the input-stream read failed (an OOM
        // DoS found by the `movie` fuzz target). It must now reject cleanly with
        // an EOF: the capacity is capped at the remaining bytes / width.
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: Vec::new(),
            rerecord_count: 0,
            attestation: None,
        };
        let mut bytes = movie.serialize();
        bytes[FRAME_COUNT_OFF..FRAME_COUNT_OFF + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        // Deserialize must return promptly with an error, not exhaust memory.
        assert!(matches!(
            Movie::deserialize(&bytes),
            Err(MovieError::Eof(_))
        ));
    }

    #[test]
    fn deserialize_rejects_truncated_input_stream() {
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: synthetic_inputs(10),
            rerecord_count: 0,
            attestation: None,
        };
        let bytes = movie.serialize();
        // Lop off the last few input bytes — must error, not panic.
        let truncated = &bytes[..bytes.len() - 5];
        assert!(matches!(
            Movie::deserialize(truncated),
            Err(MovieError::Eof(_))
        ));
    }

    /// Drive a ROM with a fixed input sequence, recording as we go; then
    /// replay from the movie's start point and assert framebuffer + audio +
    /// cycle count are byte-identical.
    #[test]
    fn determinism_round_trip_power_on() {
        let rom = synth_nrom();
        let inputs = synthetic_inputs(30);

        // ----- Original run (recording). -----
        let mut nes = Nes::from_rom(&rom).expect("boot");
        nes.power_cycle(); // start point a replay will reconstruct
        let mut rec = MovieRecorder::power_on(&nes);
        let mut orig_fb = 0u64;
        let mut orig_audio = Vec::new();
        for f in &inputs {
            nes.set_buttons(0, f.p1);
            nes.set_buttons(1, f.p2);
            rec.capture(&nes);
            orig_fb = fnv(nes.run_frame());
            orig_audio.extend(nes.drain_audio());
        }
        let orig_cycle = nes.cycle();
        let orig_audio_hash = audio_fnv(&orig_audio);
        let movie = rec.finish();
        assert_eq!(movie.len(), inputs.len());

        // ----- Replay from the movie's start point. -----
        let mut replay = Nes::from_rom(&rom).expect("boot");
        movie.seek_to_start(&mut replay).expect("seek");
        let mut player = MoviePlayer::new(&movie);
        let mut replay_fb = 0u64;
        let mut replay_audio = Vec::new();
        while player.apply_next(&mut replay) {
            replay_fb = fnv(replay.run_frame());
            replay_audio.extend(replay.drain_audio());
        }

        assert_eq!(orig_fb, replay_fb, "framebuffer must replay bit-identical");
        assert_eq!(
            orig_audio_hash,
            audio_fnv(&replay_audio),
            "audio must replay bit-identical"
        );
        assert_eq!(
            orig_cycle,
            replay.cycle(),
            "cumulative cycle count must replay bit-identical"
        );
    }

    /// Replaying the same movie twice must yield identical output (the movie
    /// itself is internally deterministic).
    #[test]
    fn replay_is_internally_deterministic() {
        let rom = synth_nrom();
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: *Nes::from_rom(&rom).unwrap().rom_sha256(),
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: synthetic_inputs(20),
            rerecord_count: 0,
            attestation: None,
        };

        let run = |movie: &Movie| -> (u64, u64, u64) {
            let mut nes = Nes::from_rom(&rom).unwrap();
            movie.seek_to_start(&mut nes).unwrap();
            let mut player = MoviePlayer::new(movie);
            let mut fb = 0u64;
            let mut audio = Vec::new();
            while player.apply_next(&mut nes) {
                fb = fnv(nes.run_frame());
                audio.extend(nes.drain_audio());
            }
            (fb, audio_fnv(&audio), nes.cycle())
        };

        assert_eq!(run(&movie), run(&movie));
    }

    /// Save-state branch: run a base movie partway, snapshot, start a new
    /// branch recorder from that snapshot, and assert the branch replay is
    /// internally deterministic and reconstructs the branch start point.
    #[test]
    fn save_state_branch_round_trip() {
        let rom = synth_nrom();

        // Base run: advance some frames with a fixed input, then branch.
        let base_inputs = synthetic_inputs(10);
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        for f in &base_inputs {
            nes.set_buttons(0, f.p1);
            nes.set_buttons(1, f.p2);
            nes.run_frame();
        }
        let branch_cycle = nes.cycle();
        let branch_fb = fnv(nes.framebuffer());

        // Start a branch recorder from the current state, record more frames.
        let mut branch_rec = MovieRecorder::from_current_state(&nes);
        let branch_inputs = synthetic_inputs(15);
        for f in &branch_inputs {
            nes.set_buttons(0, f.p1);
            nes.set_buttons(1, f.p2);
            branch_rec.capture(&nes);
            nes.run_frame();
        }
        let branch_end_cycle = nes.cycle();
        let branch_end_fb = fnv(nes.framebuffer());
        let branch_movie = branch_rec.finish();
        assert!(matches!(branch_movie.start, StartPoint::SaveState(_)));

        // Replay the branch from its embedded snapshot.
        let run_branch = || -> (u64, u64) {
            let mut replay = Nes::from_rom(&rom).unwrap();
            branch_movie.seek_to_start(&mut replay).unwrap();
            // After seeking, we are back at the branch start point.
            assert_eq!(replay.cycle(), branch_cycle, "branch start cycle");
            assert_eq!(fnv(replay.framebuffer()), branch_fb, "branch start fb");
            let mut player = MoviePlayer::new(&branch_movie);
            let mut fb = 0u64;
            while player.apply_next(&mut replay) {
                fb = fnv(replay.run_frame());
            }
            (fb, replay.cycle())
        };

        let first = run_branch();
        let second = run_branch();
        assert_eq!(first, second, "branch replay internally deterministic");
        // And it reconstructs the live branch end state bit-identically.
        assert_eq!(first.0, branch_end_fb, "branch end fb matches live run");
        assert_eq!(
            first.1, branch_end_cycle,
            "branch end cycle matches live run"
        );

        // Format round-trip survives the embedded save state.
        let bytes = branch_movie.serialize();
        let back = Movie::deserialize(&bytes).unwrap();
        assert_eq!(branch_movie, back);
    }

    #[test]
    fn seek_rejects_rom_mismatch() {
        let rom = synth_nrom();
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0xFF; 32], // deliberately wrong
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: Vec::new(),
            rerecord_count: 0,
            attestation: None,
        };
        let mut nes = Nes::from_rom(&rom).unwrap();
        assert!(matches!(
            movie.seek_to_start(&mut nes),
            Err(MovieError::RomMismatch)
        ));
    }

    #[test]
    fn frame_input_bit_layout_matches_buttons() {
        // The on-wire byte for a frame is exactly Buttons::bits() (FCEUX
        // .fm2 layout). Verify the serialize path preserves it.
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: vec![FrameInput::four_players(
                Buttons::A | Buttons::RIGHT,
                Buttons::B | Buttons::START,
                Buttons::UP,
                Buttons::SELECT,
            )],
            rerecord_count: 0,
            attestation: None,
        };
        let bytes = movie.serialize();
        // Input stream begins after the 53-byte fixed header and the
        // length-prefixed OPTIONS block (no board, no save state).
        let at = 53 + 4 + crate::HardwareOptions::default().to_bytes().len();
        assert_eq!(bytes[at], (Buttons::A | Buttons::RIGHT).bits());
        assert_eq!(bytes[at + 1], (Buttons::B | Buttons::START).bits());
        assert_eq!(bytes[at + 2], Buttons::UP.bits(), "player 3");
        assert_eq!(bytes[at + 3], Buttons::SELECT.bits(), "player 4");
        assert_eq!(bytes[at + 4], 0, "expansion byte reserved/zero");
        assert_eq!(bytes[52], BYTES_PER_FRAME, "the header states the width");
    }

    /// A narrower record still reads: the fields it does not reach default.
    /// (Format 3 writes 5 bytes; the width field is what lets a later build
    /// grow the record additively.)
    #[test]
    fn a_two_byte_record_defaults_players_three_and_four() {
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: vec![FrameInput::four_players(
                Buttons::A,
                Buttons::B,
                Buttons::UP,
                Buttons::DOWN,
            )],
            rerecord_count: 0,
            attestation: None,
        };
        let mut bytes = movie.serialize();
        let at = 53 + 4 + crate::HardwareOptions::default().to_bytes().len();
        bytes[52] = 2; // bytes_per_frame, the fixed header's last byte
        bytes.drain(at + 2..at + 5);
        let back = Movie::deserialize(&bytes).expect("narrow record");
        assert_eq!(back.frames, [FrameInput::new(Buttons::A, Buttons::B)]);
    }

    /// v3.8.3: a frame is one byte in the file at the least and many in memory, so a
    /// small file could ask for gigabytes. The memory is worked out before any is taken.
    #[test]
    fn a_movie_larger_in_memory_than_the_limit_is_refused() {
        let frame = core::mem::size_of::<FrameInput>() as u64;
        let movie = Movie::new(
            Region::Ntsc,
            [0; 32],
            crate::HardwareOptions::default(),
            None,
            StartPoint::PowerOn,
            vec![FrameInput::new(Buttons::A, Buttons::B); 100],
        );
        let bytes = movie.serialize();
        assert_eq!(
            Movie::deserialize_within(&bytes, 100 * frame).expect("fits"),
            movie
        );
        assert!(matches!(
            Movie::deserialize_within(&bytes, 100 * frame - 1),
            Err(MovieError::TooLarge { bytes, max }) if bytes == 100 * frame && max == bytes - 1
        ));
        // A count the file does not hold is a cut file, whatever it would cost.
        let mut lying = bytes;
        lying[48..52].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            Movie::deserialize(&lying),
            Err(MovieError::Eof { .. })
        ));
        // The events are beside the frames while they are read, so they count too
        // (review on #859).
        let spoken: Vec<_> = (0..100)
            .map(|i| {
                let mut frame = FrameInput::new(Buttons::A, Buttons::B);
                frame.extra = Some(ExtraInput {
                    microphone: i % 2 == 0,
                    ..ExtraInput::default()
                });
                frame
            })
            .collect();
        let events = movie_extra::encode_events(spoken.iter().map(|f| f.extra.as_ref()));
        let need = 100 * frame + movie_extra::decoded_events_bytes(&events);
        assert!(need > 100 * frame, "fixture");
        let bytes = Movie::new(
            Region::Ntsc,
            [7; 32],
            crate::HardwareOptions::default(),
            None,
            StartPoint::PowerOn,
            spoken,
        )
        .serialize();
        assert!(Movie::deserialize_within(&bytes, need).is_ok());
        assert!(matches!(
            Movie::deserialize_within(&bytes, need - 1),
            Err(MovieError::TooLarge { bytes, .. }) if bytes == need
        ));
        // A day of play is far inside what every caller gets.
        assert!(24 * 60 * 60 * 61 * frame < MAX_DECODED_MOVIE_BYTES);
    }

    /// v3.0.0 (ADR 0045): a movie records the emulation epoch beside its
    /// format version, and a movie from another epoch is refused before
    /// anything else is parsed, naming both epochs. Without the check, a
    /// movie recorded by a core that emulates differently (v2.9.9's MMC3
    /// timing, say) would replay its inputs on the new timing and diverge
    /// with no explanation.
    #[test]
    fn a_movie_from_another_emulation_epoch_is_refused() {
        let movie = Movie::new(
            Region::Ntsc,
            [7; 32],
            crate::HardwareOptions::default(),
            None,
            StartPoint::PowerOn,
            vec![FrameInput::new(Buttons::A, Buttons::B)],
        );
        assert_eq!(movie.epoch, crate::EMULATION_EPOCH);
        let bytes = movie.serialize();
        // The epoch sits straight after the format version (bytes 10..14).
        assert_eq!(&bytes[8..10], &MOVIE_FORMAT_VERSION.to_le_bytes());
        assert_eq!(&bytes[10..14], &crate::EMULATION_EPOCH.to_le_bytes());
        assert_eq!(
            Movie::deserialize(&bytes).expect("same epoch").epoch,
            crate::EMULATION_EPOCH
        );

        let mut other = bytes;
        other[10..14].copy_from_slice(&(crate::EMULATION_EPOCH + 1).to_le_bytes());
        assert!(matches!(
            Movie::deserialize(&other),
            Err(MovieError::EpochMismatch { movie, core })
                if movie == crate::EMULATION_EPOCH + 1 && core == crate::EMULATION_EPOCH
        ));
    }

    /// A movie the released v3.8.2 wrote (one frame from power-on, epoch 15) is
    /// refused, and the message names both epochs and the way out. Its format is
    /// still this one, so only the epoch refuses it (ADR 0045).
    #[test]
    fn a_movie_recorded_under_epoch_15_is_refused_with_a_reason() {
        #[rustfmt::skip]
        const V3_8_2: [u8; 106] = [
            0x52, 0x4e, 0x45, 0x53, 0x4d, 0x4f, 0x56, 0x31, 10, 0, 15, 0, 0, 0, 0, 0,
            7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7,
            7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7,
            1, 0, 0, 0, 5, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0,
            0xff, 0, 0, 0, 0x96, 0, 0, 0, 0, 1, 2, 0, 0, 0, 4, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(&V3_8_2[8..10], &MOVIE_FORMAT_VERSION.to_le_bytes());
        let err = Movie::deserialize(&V3_8_2).expect_err("another epoch");
        assert!(matches!(
            err,
            MovieError::EpochMismatch {
                movie: 15,
                core: crate::EMULATION_EPOCH
            }
        ));
        let why = alloc::format!("{err}");
        let this = alloc::format!("this version is epoch {}", crate::EMULATION_EPOCH);
        for part in ["emulation epoch 15", this.as_str(), "re-record it"] {
            assert!(why.contains(part), "{why}");
        }
        // Nothing else is wrong with it: ghosts read it.
        let movie = Movie::deserialize_any_epoch(&V3_8_2).expect("reads");
        assert_eq!(movie.len(), 1);
    }

    /// v3.0.0: the epoch is enforced on PLAYBACK too, not only when parsing.
    /// `Movie::epoch` is a public field and a `Movie` can be built in memory,
    /// so a deserialize-only check left `seek_to_start` and `verify` open to
    /// a movie from another epoch (a review finding on #588). Both refuse it, with
    /// the machine untouched, and `verify` refuses it before reporting that
    /// the movie is unattested.
    #[test]
    fn playback_refuses_a_movie_from_another_epoch() {
        let mut nes = Nes::from_rom(&synth_nrom_battery()).unwrap();
        let mut movie = Movie::new(
            nes.region(),
            *nes.rom_sha256(),
            crate::HardwareOptions::default(),
            None,
            StartPoint::PowerOn,
            synthetic_inputs(1),
        );
        movie.epoch = crate::EMULATION_EPOCH + 1;
        nes.sram_mut().fill(0xA5);
        let refused = |r: &Result<(), MovieError>| {
            matches!(r, Err(MovieError::EpochMismatch { movie, core })
                if *movie == crate::EMULATION_EPOCH + 1 && *core == crate::EMULATION_EPOCH)
        };
        assert!(
            refused(&movie.seek_to_start(&mut nes)),
            "seek_to_start refuses"
        );
        assert!(
            nes.sram().iter().all(|&b| b == 0xA5),
            "the machine is untouched"
        );
        assert!(
            refused(&movie.verify(&mut nes).map(|_| ())),
            "verify refuses before NotAttested"
        );
    }

    /// v3.0.0: a format-4 movie (v2.9.9) does not record the epoch, so it is
    /// refused as too old rather than replayed under a timing it may not
    /// have been recorded on.
    #[test]
    fn a_format_4_movie_is_refused_as_too_old() {
        let mut bytes = Movie::new(
            Region::Ntsc,
            [0; 32],
            crate::HardwareOptions::default(),
            None,
            StartPoint::PowerOn,
            vec![],
        )
        .serialize();
        bytes[8..10].copy_from_slice(&4u16.to_le_bytes());
        assert!(matches!(
            Movie::deserialize(&bytes),
            Err(MovieError::FormatTooOld {
                got: 4,
                min: MIN_MOVIE_FORMAT_VERSION
            })
        ));
    }

    /// v3.1.0: a format-5 movie (v3.0.x) carries the options record without
    /// the CPU overclock and the sprite-limit option, so it is refused as too
    /// old rather than decoded one field short.
    #[test]
    fn a_format_5_movie_is_refused_as_too_old() {
        let mut bytes = Movie::new(
            Region::Ntsc,
            [0; 32],
            crate::HardwareOptions::default(),
            None,
            StartPoint::PowerOn,
            vec![],
        )
        .serialize();
        bytes[8..10].copy_from_slice(&5u16.to_le_bytes());
        assert!(matches!(
            Movie::deserialize(&bytes),
            Err(MovieError::FormatTooOld {
                got: 5,
                min: MIN_MOVIE_FORMAT_VERSION
            })
        ));
    }

    /// v3.5.0 (`T-MOVIE-INPUT-STREAM`): a format-6 movie (v3.1.0 to v3.4.x)
    /// records the controllers only, so a Zapper, Vs. or FDS run in one
    /// would replay without its trigger, coins or disk swaps; and v3.6.2
    /// (`T-RADRACER-COHERENT-COPY`): a format-7 movie (v3.5.0 to v3.6.1) has
    /// no coherent mid-line copy byte in its options record; and v3.7.4
    /// (MD-3): a format-8 movie (v3.6.2 to v3.7.3) has no open-bus decay in
    /// it; and v3.8.0 (ACC-10, AO-12): a format-9 movie (v3.7.4 to v3.7.6) has
    /// no unexpected-reload-DMA flag and no MMC5 revision. All four are refused
    /// as too old, with the reason the message gives, rather than replayed. The
    /// format is checked before the epoch, so a v3.7.6 movie (epoch 13) is told
    /// about its format.
    /// Everything a movie holds, taken apart with no `..` and no `_`, so that a
    /// field added later does not compile until somebody has decided here how a
    /// replay gets it. A replay is [`Movie::seek_to_start`], then
    /// [`FrameInput::apply_to`] before each frame: playback, `TAStudio`, the
    /// ghost, a challenge's lead-in and the check of a result all do just that.
    #[test]
    fn every_field_of_a_movie_reaches_a_replay() {
        use crate::movie_extra::DeviceInput;
        let extra = ExtraInput {
            devices: [
                DeviceInput::Zapper {
                    x: 12,
                    y: 34,
                    trigger: true,
                },
                DeviceInput::PowerPad(0x0A5),
            ],
            microphone: true,
            tape: Some(crate::data_recorder::TapeMode::Recording),
            ..ExtraInput::default()
        };
        let frame = FrameInput {
            p1: Buttons::A,
            p2: Buttons::B,
            p3: Buttons::START,
            p4: Buttons::SELECT,
            expansion: 0,
            extra: Some(extra),
        };
        let mut movie = Movie::new(
            Region::Ntsc,
            [7; 32],
            HardwareOptions::default(),
            None,
            StartPoint::PowerOn,
            vec![frame; 4],
        );
        movie.frames[3].p1 = Buttons::UP;
        movie.attestation = None;
        let Movie {
            // Compared with the console by `seek_to_start`, which refuses.
            region: _,
            rom_sha256: _,
            epoch: _,
            board: _,
            // Applied to it by `seek_to_start`.
            options: _,
            start: _,
            // Below.
            frames,
            // About the recording, not the run.
            rerecord_count: _,
            // Says whether a replay was the same; changes nothing in one.
            attestation: _,
        } = movie.clone();
        let FrameInput {
            p1,
            p2,
            p3,
            p4,
            // Always zero; the devices are in `extra`.
            expansion: _,
            extra: Some(held),
        } = frames[0]
        else {
            panic!("recorded with its extra inputs");
        };
        let ExtraInput {
            devices,
            microphone,
            // Only a Vs. cabinet, an FDS disk or a Datach takes these; the
            // harness's `movie_input_stream` drives each on its own machine.
            vs_coin: _,
            vs_service: _,
            disk_side: _,
            barcode: _,
            tape,
            tape_rewind: _,
        } = held;

        // `apply_to` gives a console each of them...
        let mut nes = Nes::from_rom(&synth_nrom()).expect("synthetic NROM");
        nes.set_data_recorder_attached(true);
        frame.apply_to(&mut nes);
        assert_eq!([nes.buttons(0), nes.buttons(1)], [p1, p2]);
        assert_eq!([nes.buttons(2), nes.buttons(3)], [p3, p4]);
        let now = ExtraInput::capture(&nes);
        assert_eq!(now.devices, devices);
        assert_eq!((now.microphone, now.tape), (microphone, tape));
        assert_eq!(
            FrameInput::held_on(&nes),
            frame,
            "and is all there is to read"
        );

        // ...a file keeps them, and a cut takes them with their frames.
        assert_eq!(
            Movie::deserialize(&movie.serialize()).expect("reads"),
            movie
        );
        let mut short = movie.clone();
        short.cut_at(2);
        assert_eq!(short.frames[..], movie.frames[..2]);
        assert_eq!(
            Movie::deserialize(&short.serialize()).expect("reads"),
            short
        );
        short.cut_at(9);
        assert_eq!(short.len(), 2, "no longer than it is");
    }

    #[test]
    fn a_ghost_may_be_a_format_9_movie() {
        let mut movie = Movie::new(
            Region::Ntsc,
            [7; 32],
            HardwareOptions {
                four_score: true,
                ..HardwareOptions::default()
            },
            None,
            StartPoint::PowerOn,
            vec![FrameInput::default(); 3],
        );
        movie.epoch = 13;
        let v10 = movie.serialize();
        // Format 9 is format 10 without the last two bytes of the options.
        let len = movie.options.to_bytes().len();
        let block = 53 + 4;
        let mut v9 = v10.clone();
        v9.drain(block + len - 2..block + len);
        v9[8..10].copy_from_slice(&9u16.to_le_bytes());
        v9[53..57].copy_from_slice(&u32::try_from(len - 2).unwrap().to_le_bytes());
        assert_eq!(Movie::deserialize_any_epoch(&v9).expect("reads"), movie);
        assert!(matches!(
            Movie::deserialize(&v9),
            Err(MovieError::FormatTooOld { got: 9, min: 10 })
        ));
        // The options are read for the format the file says, never guessed.
        let mut lying = v10;
        lying[8..10].copy_from_slice(&9u16.to_le_bytes());
        assert!(Movie::deserialize_any_epoch(&lying).is_err());
        let mut lying = v9.clone();
        lying[8..10].copy_from_slice(&10u16.to_le_bytes());
        assert!(Movie::deserialize_any_epoch(&lying).is_err());
        // Nothing older: format 8 does not say how fast the open bus decays.
        v9[8..10].copy_from_slice(&8u16.to_le_bytes());
        assert!(matches!(
            Movie::deserialize_any_epoch(&v9),
            Err(MovieError::FormatTooOld { got: 8, min: 9 })
        ));
    }

    #[test]
    fn a_format_6_to_9_movie_is_refused_as_too_old_with_its_reason() {
        assert_eq!(MIN_MOVIE_FORMAT_VERSION, 10);
        for old in [6u16, 7, 8, 9] {
            let mut bytes = Movie::new(
                Region::Ntsc,
                [0; 32],
                crate::HardwareOptions::default(),
                None,
                StartPoint::PowerOn,
                vec![FrameInput::default(); 3],
            )
            .serialize();
            bytes[8..10].copy_from_slice(&old.to_le_bytes());
            bytes[10..14].copy_from_slice(&13u32.to_le_bytes());
            let err = Movie::deserialize(&bytes).expect_err("an old format is refused");
            assert!(
                matches!(err, MovieError::FormatTooOld { got, min: 10 } if got == old),
                "{err:?}"
            );
            let text = alloc::string::ToString::to_string(&err);
            assert!(
                text.contains(&alloc::format!("format version {old}"))
                    && text.contains("does not record everything a faithful replay needs")
                    && text.contains("re-record it"),
                "the refusal says why and what to do: {text}"
            );
        }
    }

    #[test]
    fn recorded_before_v2_timebase_flags_pre_promote_movies() {
        // ADR 0028: a freshly-serialized movie carries the current
        // MOVIE_FORMAT_VERSION (>= 2) and must NOT be flagged.
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: vec![],
            rerecord_count: 0,
            attestation: None,
        };
        let bytes = movie.serialize();
        assert!(matches!(recorded_before_v2_timebase(&bytes), Ok(false)));

        // A v1-tagged blob (format_version = 1, the only value that existed
        // pre-v2.0.0) must be flagged. Since v2.9.8 it no longer parses: it
        // predates the options record (MIN_MOVIE_FORMAT_VERSION).
        let mut v1_bytes = bytes;
        v1_bytes[8..10].copy_from_slice(&1u16.to_le_bytes());
        assert!(matches!(recorded_before_v2_timebase(&v1_bytes), Ok(true)));
        assert!(matches!(
            Movie::deserialize(&v1_bytes),
            Err(MovieError::FormatTooOld {
                got: 1,
                min: MIN_MOVIE_FORMAT_VERSION
            })
        ));

        // Malformed input still surfaces the normal header errors.
        assert!(matches!(
            recorded_before_v2_timebase(&[0u8; 4]),
            Err(MovieError::HeaderTruncated { .. })
        ));
        assert!(matches!(
            recorded_before_v2_timebase(&[0xFFu8; 10]),
            Err(MovieError::BadMagic { .. })
        ));
    }

    // ----------------------------------------------------------------- v2.9.8
    // Emulation options travel with the movie (maintainer decision 2026-10-01)
    // -------------------------------------------------------------------------

    /// Record `frames` frames on `nes` (already configured by the caller) from
    /// a power-on start, returning the movie and the machine's full snapshot at
    /// the end. The snapshot is the strongest available "replays identically"
    /// oracle: it covers work RAM, the PPU's warm-up counter and every other
    /// piece of serialized state, so a difference a test ROM never draws on
    /// screen still shows up.
    ///
    /// Returned as an FNV hash so a failing comparison prints two numbers
    /// rather than two multi-kilobyte byte arrays.
    fn record_power_on(nes: &mut Nes, frames: usize) -> (Movie, u64) {
        power_on_for_movie(nes);
        let mut rec = MovieRecorder::power_on(nes);
        for f in synthetic_inputs(frames) {
            nes.set_buttons(0, f.p1);
            nes.set_buttons(1, f.p2);
            rec.capture(nes);
            nes.run_frame();
        }
        (rec.finish(), fnv(&nes.snapshot()))
    }

    /// Replay `movie` on `nes` from its start point and return the snapshot's
    /// hash.
    fn replay(movie: &Movie, nes: &mut Nes) -> u64 {
        movie.seek_to_start(nes).expect("seek");
        let mut player = MoviePlayer::new(movie);
        while player.apply_next(nes) {
            nes.run_frame();
        }
        fnv(&nes.snapshot())
    }

    /// `synth_nrom` whose reset handler writes `$1E` to PPUMASK before it
    /// loops. On the NES model that write lands inside the PPU's warm-up and
    /// is ignored; on the Famicom model the warm-up is already over and it
    /// takes effect -- so the two console models leave different PPU state.
    fn synth_nrom_ppumask() -> Vec<u8> {
        let mut rom = synth_nrom();
        // LDA #$1E ; STA $2001 ; JMP $C005
        let prog = [0xA9, 0x1E, 0x8D, 0x01, 0x20, 0x4C, 0x05, 0xC0];
        rom[16..16 + prog.len()].copy_from_slice(&prog);
        rom
    }

    /// A movie recorded on the Famicom console model replays identically on a
    /// player whose own setting is the NES model, through a `.rnm` round trip.
    #[test]
    fn a_famicom_movie_replays_identically_on_an_nes_configured_player() {
        let rom = synth_nrom_ppumask();
        let mut rec_nes = Nes::from_rom(&rom).unwrap();
        rec_nes.set_console_model(crate::ConsoleModel::Famicom);
        let (movie, recorded) = record_power_on(&mut rec_nes, 12);
        let movie = Movie::deserialize(&movie.serialize()).expect("round trip");

        let mut player = Nes::from_rom(&rom).unwrap();
        assert_eq!(player.console_model(), crate::ConsoleModel::Nes);
        assert_eq!(replay(&movie, &mut player), recorded);
    }

    /// A movie recorded with a seeded power-on RAM fill replays identically on
    /// a player configured with a different fill, through a `.rnm` round trip.
    #[test]
    fn a_seeded_power_on_ram_movie_replays_identically_on_a_differently_configured_player() {
        let rom = synth_nrom();
        let mut rec_nes = Nes::from_rom(&rom).unwrap();
        rec_nes.set_power_on_ram(crate::PowerOnRam::Seeded(0x5EED_1234));
        let (movie, recorded) = record_power_on(&mut rec_nes, 12);
        let movie = Movie::deserialize(&movie.serialize()).expect("round trip");

        let mut player = Nes::from_rom(&rom).unwrap();
        player.set_power_on_ram(crate::PowerOnRam::Filled(0xFF));
        assert_eq!(replay(&movie, &mut player), recorded);
    }

    /// Every other option travels too: OAM decay, both die revisions, the
    /// power-up palette, the overclock, the Four Score, the Zapper light model
    /// and a Game Genie code, recorded on one machine and replayed on a player
    /// whose settings are all at their defaults.
    #[test]
    fn every_recorded_option_replays_on_a_default_player() {
        let rom = synth_nrom();
        let mut rec_nes = Nes::from_rom(&rom).unwrap();
        rec_nes.set_oam_decay(true);
        rec_nes.set_ppu_revision(crate::PpuRevision::Rp2c02G);
        rec_nes.set_cpu_2a03_revision(crate::Cpu2A03Revision::Rp2A03H);
        rec_nes.set_power_up_palette(crate::PaletteInit::Blargg);
        rec_nes.set_extra_scanlines(20);
        rec_nes.set_four_score(true);
        rec_nes.set_zapper_temporal_light(false);
        rec_nes.add_genie_code("SXIOPO").unwrap();
        let (movie, recorded) = record_power_on(&mut rec_nes, 12);
        let movie = Movie::deserialize(&movie.serialize()).expect("round trip");

        let mut player = Nes::from_rom(&rom).unwrap();
        assert_eq!(replay(&movie, &mut player), recorded);
        assert!(player.oam_decay_enabled());
        assert_eq!(player.extra_scanlines(), 20);
        assert_eq!(player.genie_codes().count(), 1);
    }

    /// A movie written before the options were recorded is refused with a
    /// clear error rather than replayed under whatever the player has set.
    #[test]
    fn a_movie_older_than_the_options_epoch_is_rejected() {
        let movie = Movie {
            epoch: crate::EMULATION_EPOCH,
            region: Region::Ntsc,
            rom_sha256: [0; 32],
            options: crate::HardwareOptions::default(),
            board: None,
            start: StartPoint::PowerOn,
            frames: synthetic_inputs(2),
            rerecord_count: 0,
            attestation: None,
        };
        let mut bytes = movie.serialize();
        bytes[8..10].copy_from_slice(&2u16.to_le_bytes());
        let err = Movie::deserialize(&bytes).expect_err("a v2 movie must be refused");
        let text = alloc::format!("{err}");
        assert!(
            text.contains("re-record"),
            "the error says what to do: {text}"
        );
    }

    /// v2.9.8 — a movie whose embedded start state predates the `.rns`
    /// epoch 3 is refused with the same "re-record" advice as an old movie.
    #[test]
    fn a_movie_with_an_old_start_state_says_to_re_record() {
        let rom = synth_nrom();
        let nes = Nes::from_rom(&rom).unwrap();
        let mut movie = MovieRecorder::from_current_state(&nes).finish();
        if let StartPoint::SaveState(blob) = &mut movie.start {
            // The container version follows the 8-byte "RUSTYNES" magic.
            blob[8..10].copy_from_slice(&2u16.to_le_bytes());
        }
        let movie = Movie::deserialize(&movie.serialize()).expect("the movie itself parses");
        let mut player = Nes::from_rom(&rom).unwrap();
        let err = movie
            .seek_to_start(&mut player)
            .expect_err("old start state");
        assert!(
            matches!(err, MovieError::StartStateTooOld { got: 2, .. }),
            "got {err:?}"
        );
        assert!(alloc::format!("{err}").contains("re-record"));
    }

    /// v2.9.8 (`CodeRabbit` on the review slice #580) — a refused start leaves
    /// the player's machine as it was. `seek_to_start` applies the movie's
    /// options before it reaches the start point, and `apply` refills work RAM
    /// and palette RAM; without a rollback, a movie refused for an old start
    /// state or an undecodable Game Genie code still left the running game
    /// with the movie's RAM fill and configuration.
    #[test]
    fn a_refused_start_leaves_the_player_untouched() {
        let rom = synth_nrom();
        let nes = Nes::from_rom(&rom).unwrap();
        let recorded = MovieRecorder::from_current_state(&nes).finish();

        let mut old_start = recorded.clone();
        if let StartPoint::SaveState(blob) = &mut old_start.start {
            blob[8..10].copy_from_slice(&2u16.to_le_bytes());
        }
        let mut bad_code = recorded;
        bad_code.options.genie_codes.push("QQQQQQ".into());

        for (what, movie) in [("old start state", old_start), ("bad code", bad_code)] {
            // A player configured differently from the movie, mid-game.
            let mut player = Nes::from_rom(&rom).unwrap();
            player.set_four_score(true);
            player.set_power_on_ram(PowerOnRam::Filled(0xA5));
            player.run_frame();
            let before_state = player.snapshot();
            let before_options = HardwareOptions::capture(&player);

            movie.seek_to_start(&mut player).expect_err(what);
            assert_eq!(
                HardwareOptions::capture(&player),
                before_options,
                "{what}: the player's options changed"
            );
            assert!(
                player.snapshot() == before_state,
                "{what}: the player's machine state changed"
            );
        }
    }
}
