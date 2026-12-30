// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: the per-CRC FDS drive-timing table is derived from puNES (GPL-2.0-or-later), `src/core/fds.c`. See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! Famicom Disk System (FDS) — Stage 1 foundation (v2.2.0).
//!
//! The v2.6.0 release notes call the synthesized wire image and its gap-skip "the standard
//! Mesen/FCEUX model". Whether either source was read for it is not recorded (2026-12-19). The
//! framing and the CRC are on the `NESdev` disk-format pages.
//!
//! This module implements the `.fds` container parser and the FDS RAM-adapter
//! device (modelled as a [`Mapper`]). Stage 1 covers:
//!
//! - **Container parsing** ([`parse_fds`]): the fwNES 16-byte header form
//!   (`"FDS\x1A"` + side count) and the headerless raw form (first side opens
//!   with `\x01*NINTENDO-HVC*`). Each side is a 65500-byte block.
//! - **Memory map**: 32 KiB PRG-RAM at `$6000-$DFFF` (read/write), an 8 KiB
//!   user-supplied BIOS at `$E000-$FFFF` (read-only), and 8 KiB CHR-RAM.
//! - **Registers** `$4020-$4026` (write) / `$4030-$4033` (read).
//! - **Timer IRQ**: a 16-bit down-counter clocked every CPU cycle.
//! - **Disk read**: a head-position state machine delivering disk bytes at a
//!   ~149-CPU-cycle cadence with the byte-transfer flag (and optional IRQ).
//!
//! Stage 2b (v2.2.0) extends Stage 1 with:
//!
//! - **Disk write path**: with `$4025` in write mode (bit 2 clear), each
//!   ~149-CPU-cycle byte-transfer tick stores the byte last written to `$4024`
//!   on the medium at the head position, advances the head, raises the
//!   byte-transfer flag/IRQ, and marks the disk image **dirty**.
//! - **Multi-side eject/insert**: the inserted side is now an
//!   `Option<usize>` (`None` = ejected). [`Fds::set_disk_side`] swaps sides; an
//!   eject sets `$4032` bit 0 (disk not inserted) and bit 1 (not ready); an
//!   insert resets the head and opens a short not-ready window.
//! - **Persistence hooks**: [`Fds::disk_image_bytes`] re-serializes the
//!   (possibly-modified) sides to the headerless `.fds` byte layout, and
//!   [`Fds::disk_is_dirty`] / [`Fds::clear_disk_dirty`] let a host save it back.
//! - **Per-disk write-protect**: [`Fds::set_write_protected`] toggles the
//!   `$4032` bit-2 write-protect flag (default writable).
//!
//! FDS-proper (v1.6.0 Workstream F) extends the drive model, after `puNES`
//! `fds.c`, while staying cycle-count-based (NOT the v2.0 master-clock axis):
//!
//! - **Timed disk-head position**: a motor restart after the cold spin-up
//!   rewinds the belt-driven disk to the disk-start gap and the head must
//!   re-seek to track 0, so a short [`HEAD_RESEEK_CYCLES`] not-ready window
//!   opens (rather than the head teleporting to track 0 instantly). This is
//!   what the BIOS re-read loop observes as the not-ready -> ready transition,
//!   and it closes the **Kid Icarus side-B post-registration** replay.
//! - **`$4032` drive status / auto-insert**: `$4032.1` (not-ready) is driven by
//!   the spin-up / re-seek windows above, the motor state, and end-of-head, so
//!   the disk re-presents itself to the loader on each re-read without manual
//!   re-insertion (the "auto-insert" behaviour).
//! - **Per-game CRC quirk table** ([`quirk_for_crc`] / [`FdsQuirk`]): a curated,
//!   growable list keyed off the disk-image CRC-32 for titles whose replay
//!   timing the nominal model does not satisfy (extra re-seek slack today). It
//!   ships **empty** — entries are added only from real, maintainer-measured
//!   dumps; the Kid Icarus side-B fix above is title-independent (the timed
//!   head model) and needs no entry.
//!
//! v2.2.0 "Capstone" completes the **medium model**:
//!
//! - **Byte-stream disk medium with per-block CRC-16 on write**: reads present a
//!   synthesized wire image (gap / `$80` start mark / block / CRC-16-KERMIT),
//!   and writes go to that image wherever the head is. Since v3.7.6 the
//!   controller's CRC register is modelled: it sends a block's CRC when the
//!   program asks for it (`$4025.D4`), zeros fill a gap being written, and the
//!   raw `.fds` side is read back from the medium when the drive stops.
//! - **Continuous analog head-seek / velocity model** ([`Fds::set_analog_head_seek`]):
//!   an opt-in, default-OFF replacement for the fixed [`HEAD_RESEEK_CYCLES`]
//!   not-ready window. The belt-driven head's rewind time becomes proportional
//!   to the distance it had travelled from the disk-start gap (a constant belt
//!   velocity, [`HEAD_SEEK_BYTES_PER_CYCLE`]), rather than a flat constant. With
//!   the model disabled a non-writing `.fds` run is byte-identical to prior
//!   releases; the new state round-trips the v4 save-state tail.
//! - **Synthetic write-verify oracle** ([`Fds::medium_write_verify`]): a
//!   BIOS-free walk of the wire image asserting every block's CRC-16 + gap /
//!   mark framing round-trips — the CI-verifiable half of the medium model. The
//!   real-BIOS write-CRC path depends on a copyright FDS BIOS and is validated
//!   only from a local, gitignored dump (see `docs/accuracy-ledger.md`).
//!
//! The frontend wiring (BIOS prompt, side-swap keybind, `.fds.sav` file I/O)
//! is provided by `rustynes-frontend`; this module owns the core API + state.
//!
//! References (nesdev wiki, committed under `nesdev_wiki/`):
//! - `Family_Computer_Disk_System.xhtml` — register map + IRQ + banks.
//! - `FDS_disk_format.xhtml` / `FDS_file_format.xhtml` — the `.fds` container.
//! - `FDS_BIOS.xhtml` — the 8 KiB `disksys.rom` BIOS.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    // The FDS sound channel's mod counter is a signed 7-bit value whose
    // hardware semantics are exactly two's-complement wrap; the audio register
    // packing genuinely round-trips signed<->unsigned bytes.
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::missing_const_for_fn,
    clippy::doc_markdown,
    // The FDS register set is genuinely a bag of independent hardware bits;
    // packing them into enums would obscure the 1:1 mapping to the documented
    // $4025/$4030 bit layout.
    clippy::struct_excessive_bools
)]

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

use crate::cartridge::{Mirroring, RomError};
use crate::mapper::{DiskRefusal, Mapper, MapperCaps, MapperDebugInfo, MapperError};

/// Bytes per disk side in the common `.fds` / fwNES file format (no CRCs, no
/// gaps). The on-disk physical capacity and the QD (65536) variant are larger;
/// see `FDS_disk_format.xhtml` §True disk capacity.
pub const FDS_SIDE_LEN: usize = 65500;

/// How the disk-info block of a side opens: its block code and the signature.
const SIDE_SIGNATURE: &[u8] = b"\x01*NINTENDO-HVC*";

/// QD-file side length (65536), with a CRC after each block ([`qd_side`]) or
/// else cut to the 65500-byte read window.
const QD_SIDE_LEN: usize = 65536;

/// fwNES optional header length.
const FWNES_HEADER_LEN: usize = 16;

/// PRG-RAM size: 32 KiB mapped at `$6000-$DFFF`.
const PRG_RAM_LEN: usize = 0x8000;

/// BIOS ROM size: 8 KiB mapped at `$E000-$FFFF`.
const BIOS_LEN: usize = 0x2000;

/// CHR-RAM size: 8 KiB at PPU `$0000-$1FFF`.
const CHR_RAM_LEN: usize = 0x2000;

/// The level of the FDS sound in the mix, `65 / 6` of a step of (table value - 32)
/// x volume gain, so that a square at full volume is 7.00 dB over the APU's
/// (`nesdev_wiki/NSFe.xhtml`, "mixe": "FDS - Default: 700" millibels, RMS).
/// `level_fds` in the test harness makes the comparison. That is 2.24 times the
/// APU square's swing, beside "roughly 2.4x" on the `FDS_audio` page. Up to v3.7.6
/// the factor was 7, 3.8 dB less.
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
pub(crate) const FDS_MIX_SCALE_NUM: i32 = 65;
/// Denominator of [`FDS_MIX_SCALE_NUM`].
#[cfg_attr(not(feature = "mapper-audio"), allow(dead_code))]
pub(crate) const FDS_MIX_SCALE_DEN: i32 = 6;

/// Nominal CPU cycles between disk byte transfers.
///
/// Real hardware streams bits at roughly 96.4 kHz; with 8 bits + framing this
/// works out to ~149 CPU cycles (≈1.789773 MHz / 96.4 kHz / 8 ≈ 149) per
/// transferred byte. Emulators converge on this value (Mesen2, FCEUX). Stage 1
/// uses the fixed nominal cadence; the BIOS only requires bytes to arrive in
/// order at a rate it can service.
pub const DISK_BYTE_CYCLES: u32 = 149;

/// DRAM-refresh watchdog: the 12-bit CPU-cycle timer's value while
/// `$4023.D0 = 0` holds the watchdog in reset ("all 1s = 4095").
///
/// Source: the `NESdev` Wiki, *Family Computer Disk System* § DRAM Refresh
/// Watchdog and *User:TakuikaNinja/FDS Registers* (the same text); refreshed
/// mirror of 2026-12-10. v3.7.4 wave 3C (AO-5 / ACC-05).
const WATCHDOG_TIMER_RESET: u16 = 0x0FFF;

/// DRAM-refresh watchdog: the value the 12-bit timer reloads with each time
/// the 7-bit refresh counter overflows (127 -> 0).
///
/// A refresh-counter overflow needs 128 refresh cycles (CPU cycles spent
/// outside PRG-RAM), so code that leaves PRG-RAM often keeps reloading the
/// timer and never lets it reach zero; code that stays in PRG-RAM (a `JMP *`
/// idle loop at `$6000-$DFFF`, the "everything in NMI" pattern) stops the
/// refresh counter and the timer underflows 3,246 cycles after its last
/// reload. Same wiki source as [`WATCHDOG_TIMER_RESET`].
const WATCHDOG_TIMER_RELOAD: u16 = 3245;

/// The refresh counter is 7 bits wide; this masks an increment back into it.
const WATCHDOG_REFRESH_MASK: u8 = 0x7F;

/// `$4025` while `$4023.D0 = 0`: motor stopped, read mode, horizontal
/// arrangement (*Family Computer Disk System*, "Disk I/O reset", from SCSR's
/// analysis of the die).
const CONTROL_RESET: u8 = 0x06;

/// `$4026` while `$4023.D0 = 0` (the same section): every output released.
const EXT_OUTPUT_RESET: u8 = 0x7F;

/// Deterministic "not ready" window (CPU cycles) opened after a side is
/// inserted. Real hardware spins the disk up + seeks the head, which is not
/// modelled cycle-exactly here; this short fixed window keeps `$4032` bit 1
/// set briefly after insert (closer to hardware than an instantly-ready drive)
/// without introducing any non-deterministic timing. Roughly one byte-transfer
/// period — enough that BIOS polling sees the not-ready transition.
pub const INSERT_NOT_READY_CYCLES: u32 = DISK_BYTE_CYCLES;

/// Drive spin-up time (CPU cycles) after the motor turns on: the disk spins up
/// and the head seeks to the disk start, during which `$4032.1` reports
/// not-ready. The BIOS reset disk-check waits for the not-ready -> ready
/// transition, so this must be long enough to be observed across its poll loop
/// (a few NMI frames). ~50000 cycles ≈ 28 ms, comfortably within one frame of
/// BIOS polling while still being far shorter than the real ~1 s spin-up so the
/// boot stays snappy and deterministic.
pub const MOTOR_SPIN_UP_CYCLES: u32 = 50_000;

/// Head re-seek time (CPU cycles) modelled on a motor restart.
///
/// When the motor restarts, the belt-driven drive physically rewinds the disk
/// back to the disk-start gap (the FDS-proper "timed disk-head position" —
/// `puNES` `fds.c` rewinds the `disk_position` and waits out a seek before the
/// first byte streams again, rather than the head teleporting to track 0
/// instantly).
///
/// This window opens on every motor off->on edge after the cold spin-up, while
/// `$4032.1` reports not-ready, so the BIOS observes the not-ready -> ready
/// transition before each re-read (the same handshake it waits for at boot).
/// This is what closes the **Kid Icarus side-B post-registration** replay: the
/// game stops the motor, writes the save, then re-reads later files — and the
/// BIOS re-read loop expects the drive to report not-ready while the head
/// returns. With an instant rewind the loader never sees the transition and the
/// post-registration screen never streams its blocks.
///
/// ~8000 cycles ≈ 4.5 ms — far shorter than the cold spin-up (the disk is
/// already turning), long enough to be observed across the BIOS poll loop, and
/// deterministic (no analog seek-time model). Per-game quirks ([`FdsQuirk`])
/// may extend it for titles whose timing the nominal value does not satisfy.
pub const HEAD_RESEEK_CYCLES: u32 = 8_000;

/// Belt-driven head-seek velocity for the **continuous analog head-seek model**
/// (v2.2.0 "Capstone", opt-in — see [`Fds::set_analog_head_seek`]).
///
/// The stock model above opens a single *fixed* [`HEAD_RESEEK_CYCLES`] not-ready
/// window on every motor-restart rewind, regardless of how far into the disk the
/// head had travelled. Real hardware is a belt-driven linear actuator: the time
/// to rewind the head back to the disk-start gap is **proportional to the
/// distance** the head sits from that gap (a constant belt velocity), not a flat
/// constant. This value expresses that velocity as *wire bytes of head travel
/// undone per CPU cycle*: the re-seek window becomes
/// `HEAD_SEEK_SETTLE_CYCLES + pre_rewind_head / HEAD_SEEK_BYTES_PER_CYCLE`,
/// clamped to [`MOTOR_SPIN_UP_CYCLES`] (a rewind can never take longer than a
/// cold spin-up). The divisor is calibrated so a full-side rewind (head parked
/// near the inner track, ≈65500 wire bytes) lands close to the historical fixed
/// [`HEAD_RESEEK_CYCLES`] window, while a shallow rewind (a few blocks in)
/// completes proportionally sooner — a genuine continuous position→time map.
///
/// The model is **deterministic** (integer distance ÷ integer velocity, no
/// wall-clock / analog jitter) and **opt-in / default-off**, so a non-writing
/// `.fds` run with the model disabled is byte-identical to the fixed-window path.
pub const HEAD_SEEK_BYTES_PER_CYCLE: u32 = 8;

/// Fixed settle time (CPU cycles) added to every continuous head-seek window,
/// modelling the head-carriage settle + track-0 detent that is independent of
/// the seek distance. Even a zero-distance re-seek reports not-ready for this
/// long so the BIOS re-read loop always observes the not-ready -> ready edge.
pub const HEAD_SEEK_SETTLE_CYCLES: u32 = 512;

/// Per-game FDS timing quirk: a per-CRC drive-timing table derived from puNES's
/// `src/core/fds.c` per-CRC drive table (GPL-2.0-or-later).
/// See NOTICE and docs/originality-and-provenance.md (Section 1).
///
/// A small, additive set of knobs keyed off the disk-image CRC-32 (see
/// [`quirk_for_crc`]). Most titles run on the nominal timing and have no entry;
/// the table exists so a game whose BIOS replay loop needs a different
/// not-ready cadence (typically extra head-seek slack) can be tuned without
/// touching the general transfer engine. All fields are deterministic
/// cycle-count adjustments — never an analog/seek-time model — so the
/// determinism contract holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FdsQuirk {
    /// Extra CPU cycles added to the head re-seek not-ready window
    /// ([`HEAD_RESEEK_CYCLES`]) on each motor-restart rewind. Tunes titles whose
    /// BIOS replay loop needs the drive to report not-ready a little longer
    /// before a re-read.
    pub extra_reseek_cycles: u32,
}

impl FdsQuirk {
    /// The no-adjustment default applied to every title without a table entry.
    pub const NONE: Self = Self {
        extra_reseek_cycles: 0,
    };
}

/// Look up the per-game [`FdsQuirk`] for a disk image by its CRC-32.
///
/// Returns [`FdsQuirk::NONE`] for any disk not in the table — the overwhelming
/// majority. The table is the FDS analogue of the per-game mirroring / mapper
/// overrides: a curated, growable list of titles whose drive timing the nominal
/// model does not satisfy. CRC-32s are over the **headerless** side bytes (what
/// [`FdsDisk::to_bytes`] produces and [`Fds::new`] hashes), so a fwNES-headered
/// and a headerless dump of the same disk resolve to the same quirk.
#[must_use]
pub fn quirk_for_crc(crc: u32) -> FdsQuirk {
    // Per-game entries. Each is `(crc32, FdsQuirk { .. })`, the CRC-32 taken
    // over the headerless side bytes ([`FdsDisk::to_bytes`]).
    //
    // NOTE on the canonical Kid Icarus case: the general timed disk-head
    // position model (the [`HEAD_RESEEK_CYCLES`] re-seek window opened on every
    // motor-restart rewind) is what actually closes the Kid Icarus side-B
    // post-registration replay — that fix is title-independent and needs no
    // table entry. This table is a per-CRC *framework* (of the kind puNES uses) for the
    // residual minority of titles whose replay loop wants extra not-ready slack
    // beyond the nominal window.
    //
    // The table is intentionally EMPTY. Every concrete CRC-32 entry must be
    // measured from a real (never-committed) dump and verified against that
    // title's actual replay loop before it ships — a fabricated/placeholder CRC
    // key is unacceptable because a real disk that happens to hash to it would
    // silently receive unverified timing slack. Maintainers add measured
    // entries here as `(crc32, FdsQuirk { .. })`, the CRC-32 taken over the
    // headerless side bytes ([`FdsDisk::to_bytes`]). The lookup mechanism +
    // slack application + save-state independence are exercised by the unit
    // tests independently of any specific entry, so the framework cannot rot.
    const TABLE: &[(u32, FdsQuirk)] = &[];
    let mut i = 0;
    while i < TABLE.len() {
        if TABLE[i].0 == crc {
            return TABLE[i].1;
        }
        i += 1;
    }
    FdsQuirk::NONE
}

/// CRC-32/ISO-HDLC (the standard zlib/PNG "CRC-32") over `data`.
///
/// `no_std`-friendly (no lookup-table allocation — the polynomial is applied
/// bitwise); used only at construction time to key the per-game quirk table, so
/// the per-byte cost is irrelevant to the hot paths. Deterministic by
/// construction.
#[must_use]
pub fn fds_crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Lead-in gap length (in `$00` bytes) synthesized before the first block of a
/// side: 4,902 bytes, the 408 ms gap a program leaves before it writes the first
/// block (Brad Taylor's *FDS technical reference*, "writing first block on
/// disk": wait for ready, 398 ms of gap, then the 10 ms every block starts
/// with). The same text puts the first start mark about 40,000 bits after
/// "ready" on typical disks. A block rewritten that way therefore lands on the
/// one it replaces.
///
/// A read that starts in a gap passes it at once, so the length shows only to a
/// program that keeps its transfer running through the gap.
const WIRE_LEAD_IN_GAP: usize = 4_902;

/// Inter-block gap length (in `$00` bytes) synthesized between consecutive
/// blocks. *FDS disk format*: "Gap between blocks: At least 480 bits, 976 bits
/// typical", ended by a single `1` bit. 976 bits are 122 bytes, the last of
/// which is the `$80` start mark. It is also what the BIOS writes: 10 ms of
/// zeros (120 bytes) and one zero byte before the mark, so a block it rewrites
/// lands on the old one.
const WIRE_BLOCK_GAP: usize = 121;

/// The shortest gap (in `$00` bytes) the format allows between blocks: "at least
/// 480 bits", the last byte of which is the start mark.
const WIRE_MIN_GAP: usize = 59;

/// Length (in `$00` bytes) of the gap kept after the last block, so a head past
/// it reads `$00`.
const WIRE_TRAILING_GAP: usize = 100;

/// How many bytes pass the head in one scan of a side, and so how far a write
/// can extend its wire image. "On every scan, the entire disk is read (which
/// takes about 6 seconds)", at 96.4 kHz (Brad Taylor, *FDS technical
/// reference*): 6 * 96,400 / 8 bytes. `BestEffort`, because the sources differ:
/// the wiki's *Family Computer Disk System* gives "about 7 seconds" for "a
/// complete cycle", which may count the head's return, and *FDS disk format*
/// says only "more than 64KB of data". The longest of 40 retail sides needs
/// 61,380 with the gaps below. A side whose image is longer keeps its length.
const WIRE_CAPACITY: usize = 72_300;

/// The gaps of the wire image before v3.7.6 (lead-in, then between blocks),
/// needed to place the head of a v4 or v5 save state.
const LEGACY_WIRE_GAPS: (usize, usize) = (200, 100);

/// The FDS block start mark. On the medium each gap is terminated by a single
/// `1` bit; in byte terms (little-endian) that is `$80`. The BIOS scans the bit
/// stream for this mark to find the start of every block.
const WIRE_START_MARK: u8 = 0x80;

/// One byte of the FDS block CRC: CRC-16/KERMIT (a.k.a. CRC-16/CCITT,
/// reflected, poly 0x8408), initial value 0 (*FDS disk format*, "CRCs"). This
/// is the RP2C33's CRC register; a `0` byte leaves a zero register alone, so
/// the gap before a start mark does not count.
const fn fds_crc_step(mut crc: u16, byte: u8) -> u16 {
    crc ^= byte as u16;
    let mut bit = 0;
    while bit < 8 {
        crc = if crc & 1 != 0 {
            (crc >> 1) ^ 0x8408
        } else {
            crc >> 1
        };
        bit += 1;
    }
    crc
}

/// The CRC of a block: over its start mark, which the calculation includes,
/// and its bytes.
fn fds_block_crc(start_mark: u8, block: &[u8]) -> u16 {
    block
        .iter()
        .fold(fds_crc_step(0, start_mark), |crc, &b| fds_crc_step(crc, b))
}

/// The length of the block that starts at `bytes[0]`, its code byte included,
/// or `None` if that is not a block code. `pending_file_size` carries a file
/// header's size to the data block that follows it.
fn fds_block_len(bytes: &[u8], pending_file_size: &mut Option<usize>) -> Option<usize> {
    match bytes.first()? {
        0x01 => Some(56),
        0x02 => Some(2),
        0x03 => {
            // File size lives at header offset 13-14 (LE u16); remember it
            // for the file-data block that must follow.
            let size = bytes
                .get(13..15)
                .map_or(0, |s| usize::from(s[0]) | (usize::from(s[1]) << 8));
            *pending_file_size = Some(size);
            Some(16)
        }
        0x04 => Some(1 + pending_file_size.take().unwrap_or(0)),
        // Any other leading byte (most commonly $00 trailing padding) ends
        // the structured region of the side.
        _ => None,
    }
}

/// Walk a raw `.fds` side and return its block descriptors in stream order.
///
/// The `.fds` form stores only the block payloads concatenated (no gaps, no
/// start marks, no CRCs). Blocks are self-describing via their leading
/// block-code byte and a known/derivable length:
/// - `$01` disk-info: 56 bytes.
/// - `$02` file-amount: 2 bytes (byte 1 = file count).
/// - `$03` file-header: 16 bytes (file size = LE u16 at offset 13).
/// - `$04` file-data: `1 + size` bytes (size from the preceding header).
///
/// Parsing stops at the first byte that is not a valid next block code (the
/// trailing `$00` padding terminates the walk).
fn parse_side_blocks(side: &[u8]) -> Vec<(usize, usize)> {
    let mut blocks = Vec::new();
    let mut pos = 0usize;
    let mut pending_file_size = None;
    while let Some(len) = fds_block_len(&side[pos..], &mut pending_file_size) {
        if pos + len > side.len() {
            // A declared block runs past the end of the side: clamp and stop.
            blocks.push((pos, side.len() - pos));
            break;
        }
        blocks.push((pos, len));
        pos += len;
    }
    blocks
}

/// Walk a wire image the way a loader does and return its blocks as
/// `(payload start, length)`: pass the gap, take the start mark, take the block
/// its code and header describe, pass the two CRC bytes. The inverse of
/// [`build_side_wire`], for a medium that has been written to.
///
/// The walk ends at the first gap that no block follows. A block that runs past
/// the wire, or past what a `.fds` side can hold, is cut there and ends it.
fn parse_wire_blocks(wire: &[u8]) -> Vec<(usize, usize)> {
    let mut blocks = Vec::new();
    let mut pos = 0usize;
    let mut raw_len = 0usize;
    let mut pending_file_size = None;
    loop {
        while wire.get(pos) == Some(&0x00) {
            pos += 1;
        }
        if wire.get(pos) != Some(&WIRE_START_MARK) {
            break;
        }
        let start = pos + 1;
        let Some(len) = fds_block_len(&wire[start..], &mut pending_file_size) else {
            break;
        };
        let kept = len.min(wire.len() - start).min(FDS_SIDE_LEN - raw_len);
        if kept == 0 {
            break;
        }
        blocks.push((start, kept));
        raw_len += kept;
        pos = start + len + 2;
        if kept < len {
            break;
        }
    }
    blocks
}

/// Synthesize the on-disk **wire image** for one raw `.fds` side: the gap /
/// start-mark / block / CRC structure the BIOS read routine scans for.
///
/// The layout is, for each parsed block:
/// `[gap $00 × G] [$80 start mark] [block bytes] [crc_lo] [crc_hi]`
/// with a long lead-in gap before block 1 and shorter inter-block gaps, then a
/// run of trailing `$00` so the wire image always ends in a gap (so the head
/// sitting at the inner track reads `$00`).
///
/// [`parse_wire_blocks`] reads the blocks back out of it.
fn build_side_wire(side: &[u8]) -> Vec<u8> {
    let raw_blocks = parse_side_blocks(side);
    let gaps = WireGaps::of(&raw_blocks);
    let mut wire = Vec::with_capacity(side_wire_len(&raw_blocks));
    for (i, &(raw_start, len)) in raw_blocks.iter().enumerate() {
        let gap = if i == 0 { gaps.lead_in } else { gaps.between };
        wire.resize(wire.len() + gap, 0x00);
        wire.push(WIRE_START_MARK);
        let block = &side[raw_start..raw_start + len];
        wire.extend_from_slice(block);
        let crc = fds_block_crc(WIRE_START_MARK, block);
        wire.extend_from_slice(&crc.to_le_bytes());
    }
    // Trailing gap so the head reads `$00` past the last block instead of
    // running straight off the end (a small, fixed tail is enough).
    wire.resize(wire.len() + gaps.trailing, 0x00);
    wire
}

/// The gap lengths of a side's wire image: the usual ones, or, for a side that
/// would not fit the disk with them, all shortened in proportion. A program may
/// write closer together than the BIOS does, so a side that fitted the disk must
/// fit it again after a save and a fresh insert.
#[derive(Clone, Copy)]
struct WireGaps {
    lead_in: usize,
    between: usize,
    trailing: usize,
}

impl WireGaps {
    fn of(blocks: &[(usize, usize)]) -> Self {
        let usual = Self {
            lead_in: WIRE_LEAD_IN_GAP,
            between: WIRE_BLOCK_GAP,
            trailing: WIRE_TRAILING_GAP,
        };
        let count = blocks.len().saturating_sub(1);
        let want = usual.lead_in + count * usual.between + usual.trailing;
        let free = WIRE_CAPACITY.saturating_sub(wire_framed_len(blocks));
        if want <= free {
            return usual;
        }
        Self {
            lead_in: usual.lead_in * free / want,
            between: usual.between * free / want,
            trailing: usual.trailing * free / want,
        }
    }
}

/// The bytes `blocks` take on the wire without their gaps: each with its start
/// mark and its CRC.
fn wire_framed_len(blocks: &[(usize, usize)]) -> usize {
    blocks.iter().map(|b| 1 + b.1 + 2).sum()
}

/// The length of the wire image [`build_side_wire`] makes of `blocks`: at most
/// [`WIRE_CAPACITY`], or the framed blocks alone if those are longer.
fn side_wire_len(blocks: &[(usize, usize)]) -> usize {
    let gaps = WireGaps::of(blocks);
    let lead_in = if blocks.is_empty() { 0 } else { gaps.lead_in };
    let between = blocks.len().saturating_sub(1) * gaps.between;
    lead_in + between + wire_framed_len(blocks) + gaps.trailing
}

/// Every whole block on the wire, as `(payload start, length)`: complete, and
/// followed by the right CRC. Unlike [`parse_wire_blocks`] it goes on past
/// damage. A shorter file written over a longer one leaves the old one's end
/// behind, and the files after it are still good.
///
/// A mark counts after a whole block at any distance, and elsewhere only after
/// the shortest gap the format allows. A data block takes its length from the
/// header right before it, never from one on the other side of damage.
///
/// One without a header there, an orphan, is its code byte alone. It stays on the track
/// when what was before it is overwritten, so it counts (v3.8.3), but for one case: if the
/// last whole block before it is a header, that one's data is lost, and in a file without
/// gaps the orphan would be taken for them.
fn whole_wire_blocks(wire: &[u8]) -> Vec<(usize, usize)> {
    let mut blocks = Vec::new();
    let (mut pos, mut raw_len, mut zeros, mut gap_needed) = (0usize, 0usize, 0usize, 0usize);
    let mut pending_file_size = None;
    while let Some(&byte) = wire.get(pos) {
        if byte == 0x00 {
            zeros += 1;
            pos += 1;
            continue;
        }
        let start = pos + 1;
        let mut size = pending_file_size;
        let mispaired = size.is_none()
            && wire.get(start) == Some(&0x04)
            && blocks.last().is_some_and(|&(at, _)| wire[at] == 0x03);
        let declared = if byte == WIRE_START_MARK && zeros >= gap_needed && !mispaired {
            fds_block_len(&wire[start..], &mut size)
        } else {
            None
        };
        // Its length, or what `parse_side_blocks` left of the last block of a side
        // that ends inside it.
        let whole = |len: &usize| {
            wire.get(start..start + len + 2)
                .is_some_and(|b| b[*len..] == fds_block_crc(byte, &b[..*len]).to_le_bytes())
        };
        let room = FDS_SIDE_LEN.saturating_sub(raw_len);
        let kept = declared.and_then(|len| [len, len.min(room)].into_iter().find(whole));
        zeros = 0;
        if let Some(kept) = kept.filter(|&len| len > 0) {
            blocks.push((start, kept));
            raw_len += kept;
            pos = start + kept + 2;
            gap_needed = 0;
            pending_file_size = size;
        } else {
            pos = start;
            gap_needed = WIRE_MIN_GAP;
            pending_file_size = None;
        }
    }
    blocks
}

/// Whether the whole blocks on the wire are more than a `.fds` side can hold. Gaps,
/// marks and CRCs are not in the file, so they do not count.
fn overfills_a_side(wire: &[u8]) -> bool {
    wire.len() > FDS_SIDE_LEN
        && whole_wire_blocks(wire).iter().map(|b| b.1).sum::<usize>() > FDS_SIDE_LEN
}

/// Whether block codes come in the order *FDS disk format* gives: "1, 2, 3, 4,
/// 3, 4, ...., 3, 4".
fn in_disk_order(codes: &[u8]) -> bool {
    codes.strip_prefix(&[0x01, 0x02]).is_some_and(are_files)
}

/// Whether block codes are those of whole files: pairs of a header and its data. Data
/// without a header may lie among them, left by a file that is gone.
fn are_files(codes: &[u8]) -> bool {
    let mut rest = codes;
    while let Some(next) = rest
        .strip_prefix(&[0x03, 0x04])
        .or_else(|| rest.strip_prefix(&[0x04]))
    {
        rest = next;
    }
    rest.is_empty()
}

/// How many whole files block codes have.
fn whole_files(codes: &[u8]) -> usize {
    codes.windows(2).filter(|w| *w == [0x03, 0x04]).count()
}

/// Move a wire position saved by v4 or v5 (shorter gaps, [`LEGACY_WIRE_GAPS`])
/// to the same place in today's image of `side`: the same byte of a block, its
/// mark or its CRC, or the same distance into a gap.
fn translate_legacy_head(side: &[u8], head: usize) -> usize {
    let (mut old, mut new) = (0usize, 0usize);
    let blocks = parse_side_blocks(side);
    let gaps = WireGaps::of(&blocks);
    for (i, (_, len)) in blocks.into_iter().enumerate() {
        let (old_gap, new_gap) = if i == 0 {
            (LEGACY_WIRE_GAPS.0, gaps.lead_in)
        } else {
            (LEGACY_WIRE_GAPS.1, gaps.between)
        };
        // The block with its mark and CRC, after its gap.
        let (old_end, new_end) = (old + old_gap + len + 3, new + new_gap + len + 3);
        if head < old + old_gap {
            // Today's gap can be the shorter one, on a side with no room for the
            // usual gaps. The head stays before the mark.
            return new + (head - old).min(new_gap);
        }
        if head < old_end {
            return new_end - (old_end - head);
        }
        (old, new) = (old_end, new_end);
    }
    // `head` comes from a save state, so it can be anything up to `u32::MAX`,
    // which is `usize::MAX` on the 32-bit targets.
    new.saturating_add(head - old)
}

/// A structural fault found by [`Fds::medium_write_verify`] while walking a
/// synthesized wire image. Used by the **synthetic FDS write-verify oracle**
/// (v2.2.0 "Capstone"): after driving the register-level write path, the test
/// re-walks the medium and asserts every block's synthesized CRC-16 and
/// surrounding gap/mark framing round-trips. This is the CI-verifiable half of
/// the medium model — it needs **no copyright FDS BIOS** (the real-BIOS write
/// path is exercised only from a gitignored local dump; see
/// `docs/accuracy-ledger.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FdsMediumError {
    /// A block's leading `$80` start mark was missing at the expected offset.
    MissingStartMark {
        /// Zero-based block index in stream order.
        block: usize,
        /// Wire offset the mark was expected at.
        wire_pos: usize,
    },
    /// A block's synthesized CRC-16 does not match a recomputation over its
    /// payload — i.e. a write did not re-emit a consistent per-block CRC.
    CrcMismatch {
        /// Zero-based block index in stream order.
        block: usize,
        /// The CRC-16 stored on the wire (little-endian lo/hi).
        stored: u16,
        /// The CRC-16 recomputed from the block payload.
        expected: u16,
    },
    /// The block payload ran past the end of the wire image (a truncated wire).
    Truncated {
        /// Zero-based block index in stream order.
        block: usize,
    },
    /// The inter-block gap before a block was not all-`$00` (framing corrupted).
    GapNotZero {
        /// Zero-based block index in stream order.
        block: usize,
        /// Wire offset of the first non-zero gap byte.
        wire_pos: usize,
    },
}

/// A parsed FDS disk image: an ordered list of disk sides.
#[derive(Debug, Clone)]
pub struct FdsDisk {
    /// One entry per disk side; each is exactly [`FDS_SIDE_LEN`] bytes (longer
    /// raw sides are truncated, shorter ones zero-padded, so the read window is
    /// always well-defined). Heap-allocated to keep the 64 KiB-per-side payload
    /// off the stack.
    sides: Vec<Box<[u8]>>,
    /// Side count declared by the fwNES header, when present (else derived from
    /// the file length).
    declared_side_count: u8,
}

impl FdsDisk {
    /// Number of disk sides in this image.
    #[must_use]
    pub fn side_count(&self) -> usize {
        self.sides.len()
    }

    /// Side count declared by the container header (0 when headerless).
    #[must_use]
    pub fn declared_side_count(&self) -> u8 {
        self.declared_side_count
    }

    /// Borrow the raw bytes of side `idx` (panics if out of range — callers use
    /// [`Self::side_count`] to bound).
    #[must_use]
    pub fn side(&self, idx: usize) -> &[u8] {
        &self.sides[idx]
    }

    /// Mutably borrow the raw bytes of side `idx` (panics if out of range).
    /// Used by the disk-write path to store bytes at the head position.
    pub fn side_mut(&mut self, idx: usize) -> &mut [u8] {
        &mut self.sides[idx]
    }

    /// Re-serialize every side back to the headerless `.fds` byte layout
    /// (`side_count` × [`FDS_SIDE_LEN`] bytes, concatenated). This is the form a
    /// host writes to a side-car `.fds.sav` so the modified disk persists. The
    /// fwNES 16-byte header is intentionally omitted — the headerless form
    /// round-trips through [`parse_fds`] (its first side opens with the
    /// `\x01*NINTENDO-HVC*` disk-info signature).
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.sides.len() * FDS_SIDE_LEN);
        for side in &self.sides {
            out.extend_from_slice(side);
        }
        out
    }
}

/// Parse a `.fds` / fwNES disk image into an [`FdsDisk`].
///
/// Accepts:
/// - The fwNES container: a 16-byte header (`"FDS\x1A"` + byte4 = side count),
///   followed by `side_count` × [`FDS_SIDE_LEN`]-byte sides.
/// - The headerless raw form: 1+ concatenated sides, the first of which opens
///   with `\x01*NINTENDO-HVC*` (the disk-info block).
///
/// A QD-style side of 65536 bytes "contains CRCs, but no gaps" (`FDS_disk_format`), two
/// bytes after each block, which are taken out (`qd_side`).
///
/// # Errors
///
/// - [`RomError::BadMagic`] if the bytes are neither a fwNES container nor a
///   recognizable raw disk side.
/// - [`RomError::Truncated`] if the declared side count would run past the end
///   of the file, or the file is too short to hold a single side.
pub fn parse_fds(bytes: &[u8]) -> Result<FdsDisk, RomError> {
    // fwNES container form.
    if bytes.len() >= 4 && &bytes[0..4] == b"FDS\x1A" {
        let declared = bytes.get(4).copied().unwrap_or(0);
        let body = &bytes[FWNES_HEADER_LEN.min(bytes.len())..];
        return parse_sides(body, declared, true);
    }

    // Headerless raw form: must open with the disk-info block signature.
    if bytes.starts_with(SIDE_SIGNATURE) {
        return parse_sides(bytes, 0, false);
    }

    Err(RomError::BadMagic)
}

/// The blocks of a QD side without the CRC after each, as a `.fds` side has them. `None`
/// if the first block's is not one: 65536 bytes a side, but laid out as a `.fds` side, whose
/// first 65500 are taken.
///
/// Until v3.8.3 they were always taken, and a reader found one block and then no more.
fn qd_side(qd: &[u8]) -> Option<Box<[u8]>> {
    let mut side = Vec::with_capacity(FDS_SIDE_LEN);
    let mut pos = 0;
    let mut pending_file_size = None;
    while let Some(len) = fds_block_len(&qd[pos..], &mut pending_file_size) {
        let Some(block) = qd.get(pos..pos + len) else {
            break;
        };
        let crc = qd.get(pos + len..pos + len + 2);
        if pos == 0 && crc != Some(&fds_block_crc(WIRE_START_MARK, block).to_le_bytes()[..]) {
            return None;
        }
        side.extend_from_slice(block);
        // The image may end before a last CRC, or in it.
        pos = (pos + len + 2).min(qd.len());
    }
    side.resize(FDS_SIDE_LEN, 0);
    Some(side.into_boxed_slice())
}

/// Split the side region into fixed-size sides.
///
/// `declared` is the fwNES header's side count (0 when headerless / unknown).
/// When `has_header` is set and `declared` is non-zero, it is authoritative and
/// the body must be long enough to hold that many sides. Otherwise the side
/// count is derived from the body length, accepting both the 65500 and QD 65536
/// stride (whichever divides evenly; 65500 takes precedence).
fn parse_sides(body: &[u8], declared: u8, has_header: bool) -> Result<FdsDisk, RomError> {
    if body.len() < FDS_SIDE_LEN {
        return Err(RomError::Truncated {
            needed: FDS_SIDE_LEN,
            got: body.len(),
        });
    }

    // Pick the side stride. Prefer 65500 (FDS format); fall back to 65536 (QD)
    // only when the body length is a clean multiple of it but not of 65500.
    let stride = if body.len().is_multiple_of(FDS_SIDE_LEN) {
        FDS_SIDE_LEN
    } else if body.len().is_multiple_of(QD_SIDE_LEN) {
        QD_SIDE_LEN
    } else {
        // Irregular trailing bytes (some dumps pad). Use the FDS stride and
        // accept a partial final side via the truncation below.
        FDS_SIDE_LEN
    };

    let available_sides = body.len() / stride;
    let side_count = if has_header && declared != 0 {
        let n = declared as usize;
        if body.len() < n * stride {
            return Err(RomError::Truncated {
                needed: n * stride,
                got: body.len(),
            });
        }
        n
    } else {
        available_sides.max(1)
    };

    let mut sides = Vec::with_capacity(side_count);
    for i in 0..side_count {
        let start = i * stride;
        if stride == QD_SIDE_LEN
            && let Some(side) = qd_side(&body[start..start + QD_SIDE_LEN])
        {
            sides.push(side);
            continue;
        }
        let mut side = vec![0u8; FDS_SIDE_LEN].into_boxed_slice();
        let end = (start + FDS_SIDE_LEN).min(body.len());
        let copy_len = end.saturating_sub(start);
        side[..copy_len].copy_from_slice(&body[start..start + copy_len]);
        sides.push(side);
    }

    Ok(FdsDisk {
        sides,
        declared_side_count: declared,
    })
}

/// FDS sound channel (2C33 audio), modelled per `nesdev_wiki/FDS_audio.xhtml`.
///
/// The chip is a wavetable oscillator with a separate frequency-modulation
/// unit. Both the wave output unit and the modulation unit are clocked every
/// 16 CPU cycles; the volume and modulation envelopes tick on a programmable
/// divider derived from `$408A` and the per-envelope speed.
///
/// The audio state is **always present** (so the register decoders and the
/// save-state tail are identical between `mapper-audio` on/off builds); the
/// synthesis (`clock` / `output`) is only driven when the feature is on.
#[derive(Clone)]
pub(crate) struct FdsAudio {
    /// `$4023` bit 1. Clear, the channel is held in its reset state
    /// ([`Self::set_enabled`]). True by default: an NSF player has no `$4023`.
    /// Not part of the audio save-state tail; the owner restores it.
    enabled: bool,
    // --- Wavetable ($4040-$407F) ---
    /// 64-entry, 6-bit wavetable RAM (0..=63 per step).
    wavetable: [u8; 64],
    /// Wave write-enable / hold ($4089 bit 7). While set the channel output is
    /// held and the wavetable RAM is CPU-writable.
    wave_write_enable: bool,
    /// 24-bit wave phase accumulator. Bits 18..=23 (`>> 18 & 0x3F`) index the
    /// wavetable; the low 18 bits are the fraction.
    wave_acc: u32,
    /// Last wavetable value latched at the output (held while write-enabled).
    /// Mirrors the `$4096`-readable "current wavetable position" sample.
    wave_out_latch: u8,

    // --- Frequency ($4082/$4083) ---
    /// 12-bit wave (carrier) pitch.
    wave_pitch: u16,
    /// $4083 bit 7: holds the wave accumulator at 0 (the output is the
    /// `$4040` value), stops the mod accumulator, and runs both envelopes four
    /// times as fast ([`Self::clock_envelopes`]).
    wave_halt: bool,
    /// $4083 bit 6 — disable volume + mod envelopes (envelopes do not tick).
    env_halt: bool,

    // --- Volume envelope ($4080, read $4090) ---
    /// Volume envelope mode: false = envelope on, true = direct gain (disabled).
    vol_env_disabled: bool,
    /// Volume envelope direction: true = increase, false = decrease.
    vol_env_increase: bool,
    /// Volume envelope speed (0..=63).
    vol_env_speed: u8,
    /// Current volume gain (0..=63; clamped to 32 at the output multiply).
    vol_gain: u8,
    /// The gain the output uses: `vol_gain` as it was when the wave position
    /// was last 0.
    vol_out: u8,
    /// Volume-envelope clock timer (counts down CPU cycles).
    vol_timer: u32,

    // --- Mod envelope ($4084, read $4092) ---
    /// Mod envelope mode: false = envelope on, true = direct gain (disabled).
    mod_env_disabled: bool,
    /// Mod envelope direction: true = increase, false = decrease.
    mod_env_increase: bool,
    /// Mod envelope speed (0..=63).
    mod_env_speed: u8,
    /// Current mod gain (0..=63).
    mod_gain: u8,
    /// Mod-envelope clock timer (counts down CPU cycles).
    mod_timer: u32,

    // --- Modulation unit ($4085/$4086/$4087/$4088) ---
    /// Signed 7-bit mod counter (-64..=63).
    mod_counter: i8,
    /// 12-bit mod pitch ($4086/$4087).
    mod_pitch: u16,
    /// $4087 bit 7 — mod unit disabled (accumulator held + reset on set,
    /// table writable via $4088).
    mod_halt: bool,
    /// $4087 bit 6 — force a carry out of the accumulator's bit 11.
    mod_force: bool,
    /// 18-bit mod phase accumulator. Bits 13..=17 are the 5-bit table address;
    /// bit 12 is the "ghost" bit (each entry steps twice); bits 0..=11 fraction.
    mod_acc: u32,
    /// 32-entry, 3-bit modulation table (ring buffer).
    mod_table: [u8; 32],
    /// Mod-table write position (advances on each `$4088` write; the low bit is
    /// ignored when indexing, so the position is a 64-step value here stored as
    /// the 5-bit entry index used for `$4088` writes).
    mod_write_pos: u8,

    // --- Master volume / envelope speed ($4089/$408A) ---
    /// Master volume select (0..=3 -> divisors 2,3,4,5 over the gain).
    master_volume: u8,
    /// Master envelope speed multiplier ($408A). 0 disables both envelopes.
    env_speed_mult: u8,

    /// 16-CPU-cycle prescaler driving the wave + modulation units. Counts up
    /// from 0; the units tick when it reaches 16 (then resets).
    cycle_prescaler: u8,
}

impl Default for FdsAudio {
    fn default() -> Self {
        Self {
            enabled: true,
            wavetable: [0; 64],
            wave_write_enable: false,
            wave_acc: 0,
            wave_out_latch: 0,
            wave_pitch: 0,
            wave_halt: false,
            env_halt: false,
            vol_env_disabled: false,
            vol_env_increase: false,
            vol_env_speed: 0,
            vol_gain: 0,
            vol_out: 0,
            vol_timer: 0,
            mod_env_disabled: false,
            mod_env_increase: false,
            mod_env_speed: 0,
            mod_gain: 0,
            mod_timer: 0,
            mod_counter: 0,
            mod_pitch: 0,
            mod_halt: false,
            mod_force: false,
            mod_acc: 0,
            mod_table: [0; 32],
            mod_write_pos: 0,
            master_volume: 0,
            env_speed_mult: 0xE8, // BIOS power-on value.
            cycle_prescaler: 0,
        }
    }
}

impl FdsAudio {
    /// Write a sound register in the `$4040-$408A` window.
    ///
    /// Returns nothing; side effects update the channel state. Wavetable RAM
    /// (`$4040-$407F`) is only mutable while wave-write-enable (`$4089` bit 7)
    /// is set.
    pub(crate) fn write_reg(&mut self, addr: u16, value: u8) {
        if !self.enabled && matches!(addr, 0x4080 | 0x4085 | 0x4088) {
            return;
        }
        match addr {
            0x4040..=0x407F => {
                if self.wave_write_enable {
                    self.wavetable[(addr - 0x4040) as usize] = value & 0x3F;
                }
            }
            0x4080 => {
                // MDVV VVVV: M=mode(1=disabled/direct), D=direction, V=speed.
                self.vol_env_disabled = value & 0x80 != 0;
                self.vol_env_increase = value & 0x40 != 0;
                self.vol_env_speed = value & 0x3F;
                if self.vol_env_disabled {
                    // Direct gain: the speed bits double as the gain value.
                    self.vol_gain = value & 0x3F;
                    if self.vol_gain == 0 {
                        // "muting the volume by directly writing volume gain
                        // to 0 takes effect immediately"
                        self.vol_out = 0;
                    }
                }
                // Writing resets the envelope clock timer (next tick c cycles on).
                self.vol_timer = self.vol_env_period();
            }
            0x4082 => {
                self.wave_pitch = (self.wave_pitch & 0x0F00) | u16::from(value);
            }
            0x4083 => {
                // MExx FFFF: M=halt/4x, E=disable envelopes, F=freq hi.
                self.wave_pitch = (self.wave_pitch & 0x00FF) | (u16::from(value & 0x0F) << 8);
                let new_halt = value & 0x80 != 0;
                self.env_halt = value & 0x40 != 0;
                if new_halt && !self.wave_halt {
                    // Entering halt resets the wave accumulator (wave position
                    // returns to 0 -> outputs the $4040 value).
                    self.wave_acc = 0;
                }
                self.wave_halt = new_halt;
                if self.env_halt {
                    // Bit 6 also resets the envelope timers.
                    self.vol_timer = self.vol_env_period();
                    self.mod_timer = self.mod_env_period();
                }
            }
            0x4084 => {
                self.mod_env_disabled = value & 0x80 != 0;
                self.mod_env_increase = value & 0x40 != 0;
                self.mod_env_speed = value & 0x3F;
                if self.mod_env_disabled {
                    self.mod_gain = value & 0x3F;
                }
                self.mod_timer = self.mod_env_period();
            }
            0x4085 => {
                // Directly set the 7-bit signed mod counter (sign-extend bit 6).
                let raw = value & 0x7F;
                self.mod_counter = if raw & 0x40 != 0 {
                    (raw | 0x80) as i8
                } else {
                    raw as i8
                };
            }
            0x4086 => {
                self.mod_pitch = (self.mod_pitch & 0x0F00) | u16::from(value);
            }
            0x4087 => {
                // HFxx FFFF: H=reset/disable mod, F=force carry.
                self.mod_pitch = (self.mod_pitch & 0x00FF) | (u16::from(value & 0x0F) << 8);
                let new_halt = value & 0x80 != 0;
                if new_halt {
                    // Reset the mod accumulator's low 13 bits (fraction + ghost),
                    // keeping the 5-bit table address (bits 13-17) intact.
                    self.mod_acc &= 0x0003_E000;
                }
                self.mod_halt = new_halt;
                self.mod_force = value & 0x40 != 0;
            }
            0x4088 => {
                // Mod table write — only effective while the mod unit is halted.
                if self.mod_halt {
                    let entry = value & 0x07;
                    let pos = (self.mod_write_pos & 0x1F) as usize;
                    self.mod_table[pos] = entry;
                    self.mod_write_pos = (self.mod_write_pos + 1) & 0x1F;
                }
            }
            0x4089 => {
                // Wxxx xxVV: W=wave write enable/hold, V=master volume.
                self.wave_write_enable = value & 0x80 != 0;
                self.master_volume = value & 0x03;
            }
            0x408A => {
                self.env_speed_mult = value;
            }
            _ => {}
        }
    }

    /// `$4023` bit 1. While it is clear "the wavetable sound output is
    /// paused/halted": the volume gain, the wave accumulator and the mod counter
    /// are forced to 0 (*FDS audio*, "Audio reset", from TakuikaNinja's
    /// FDS-4023-Test and FDS-Audio-Registers on a Twin Famicom).
    ///
    /// `$4080` and `$4085` therefore have no effect; `$4088` is ignored as well,
    /// because writes to it "don't work properly" then. **`BestEffort`**: on
    /// hardware a pause shorter than about 1/20 s lets the note go on at its old
    /// volume, and how short varies as the console runs; here the volume is
    /// always lost.
    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.vol_env_disabled = true;
            self.vol_gain = 0;
            self.vol_out = 0;
            self.wave_acc = 0;
            self.mod_counter = 0;
        }
    }

    /// A CPU read of the sound hardware: the wave RAM at `$4040-$407F` and the
    /// registers of [`Self::read_reg`].
    ///
    /// Bits 7-6 of a wave byte are not driven and read 01, the open bus (a Twin
    /// Famicom dump shows $42 throughout the table, forum thread 26313).
    pub(crate) fn read_port(&self, addr: u16) -> Option<u8> {
        if !(0x4040..=0x407F).contains(&addr) {
            return self.read_reg(addr);
        }
        let sample = if self.wave_write_enable {
            self.wavetable[(addr - 0x4040) as usize]
        } else {
            self.wave_out_latch
        };
        Some(0x40 | (sample & 0x3F))
    }

    /// Read a sound register in the `$4090-$4097` window. Returns `None` for
    /// addresses the audio unit does not drive (so the caller falls through to
    /// the device / open-bus behaviour).
    fn read_reg(&self, addr: u16) -> Option<u8> {
        match addr {
            // "Bits 12-19 of the wavetable address accumulator".
            0x4091 => Some((self.wave_acc >> 12) as u8),
            // "Bits 5-11 of the modtable address accumulator"; bit 7 reads 0.
            0x4093 => Some((self.mod_acc >> 5) as u8 & 0x7F),
            // "Bits 4-11 of mod counter*gain". The hardware multiplies one bit
            // at a time and shows the steps. `BestEffort`: only the finished
            // product is modelled.
            0x4094 => Some(((i32::from(self.mod_counter) * i32::from(self.mod_gain)) >> 4) as u8),
            // "What will be added to the counter ... on the next address tick",
            // in four bits: -4, -2 and -1 as C, E and F, and C for a reset too.
            // `BestEffort`: the upper four bits are an "unknown counter" and read
            // 0 here.
            0x4095 => {
                const INCREMENT: [u8; 8] = [0x0, 0x1, 0x2, 0x4, 0xC, 0xC, 0xE, 0xF];
                let next = (self.mod_acc.wrapping_add(0x1000) >> 13) & 0x1F;
                Some(INCREMENT[usize::from(self.mod_table[next as usize] & 0x07)])
            }
            // Current volume gain (bits 5-0); bits 7-6 read as 01 (open bus).
            0x4090 => Some(0x40 | (self.vol_gain & 0x3F)),
            // Current mod gain (bits 5-0); bits 7-6 read as 01 (open bus).
            0x4092 => Some(0x40 | (self.mod_gain & 0x3F)),
            // Current wavetable value (held output sample); bits 7-6 read as 01.
            0x4096 => Some(0x40 | (self.wave_out_latch & 0x3F)),
            // Current mod counter (7-bit) in bits 6-0; bit 7 reads 0.
            0x4097 => Some((self.mod_counter as u8) & 0x7F),
            _ => None,
        }
    }

    /// CPU clocks between volume-envelope ticks: `c = 8 * (e + 1) * (m + 1)`
    /// where `e` is the volume envelope speed and `m` the master multiplier
    /// (`$408A`). A quarter of it while `$4083` bit 7 is set, which
    /// [`Self::clock_envelopes`] sees to.
    fn vol_env_period(&self) -> u32 {
        8 * (u32::from(self.vol_env_speed) + 1) * (u32::from(self.env_speed_mult) + 1)
    }

    /// CPU clocks between mod-envelope ticks (same shape as the volume one).
    fn mod_env_period(&self) -> u32 {
        8 * (u32::from(self.mod_env_speed) + 1) * (u32::from(self.env_speed_mult) + 1)
    }

    /// The modulated 20-bit wave pitch, per the nesdev `FDS_audio` "Modulation
    /// unit" pseudo-code:
    ///
    /// ```text
    /// temp = counter * gain;
    /// if ((temp & 0x0f) && !(temp & 0x800)) temp += 0x20;  // round up if +ve
    /// temp += 0x400;
    /// temp = (temp >> 4) & 0xff;       // drop 4 bits, center at 0x40
    /// wave_pitch = (pitch * temp) & 0xFFFFF;
    /// ```
    #[cfg(feature = "mapper-audio")]
    fn modulated_pitch(&self) -> u32 {
        let counter = i32::from(self.mod_counter);
        let gain = i32::from(self.mod_gain);
        let mut temp = counter * gain;
        if (temp & 0x0F) != 0 && (temp & 0x800) == 0 {
            temp += 0x20;
        }
        temp += 0x400;
        temp = (temp >> 4) & 0xFF;
        ((u32::from(self.wave_pitch)).wrapping_mul(temp as u32)) & 0x000F_FFFF
    }

    /// Apply one mod-table step to the signed mod counter, per the 3-bit entry
    /// table `0,1,2,4,reset,-4,-2,-1` (see the nesdev "Modulation unit" list).
    #[cfg(feature = "mapper-audio")]
    fn step_mod_counter(&mut self, entry: u8) {
        match entry & 0x07 {
            0 => {}
            1 => self.mod_counter = self.mod_counter.wrapping_add(1),
            2 => self.mod_counter = self.mod_counter.wrapping_add(2),
            3 => self.mod_counter = self.mod_counter.wrapping_add(4),
            4 => self.mod_counter = 0, // reset
            5 => self.mod_counter = self.mod_counter.wrapping_sub(4),
            6 => self.mod_counter = self.mod_counter.wrapping_sub(2),
            7 => self.mod_counter = self.mod_counter.wrapping_sub(1),
            _ => unreachable!(),
        }
        // The mod counter is a signed 7-bit value: wrap into -64..=63.
        let mut v = i16::from(self.mod_counter);
        if v > 63 {
            v -= 128;
        } else if v < -64 {
            v += 128;
        }
        self.mod_counter = v as i8;
    }

    /// Advance the modulation unit by one CPU cycle. On the unit's `tick`,
    /// every 16 cycles, the mod pitch goes into the accumulator. A carry out of
    /// bit 11 steps the table and applies the next entry, and `$4087.6` forces
    /// that carry, and `$4083.7` stops the accumulator (loopy, as below):
    /// "Force a carry out from bit 11 of mod accumulator. Step every
    /// clock." Loopy, whose measurements the page follows, calls the 16-cycle
    /// tick "every 16 M2 clocks" in the same post, so a clock is one CPU cycle.
    #[cfg(feature = "mapper-audio")]
    fn clock_mod(&mut self, tick: bool) {
        if self.mod_halt || self.wave_halt {
            return;
        }
        let pitch = if tick { u32::from(self.mod_pitch) } else { 0 };
        let low = (self.mod_acc & 0x0FFF) + pitch;
        self.mod_acc = (self.mod_acc & 0x0003_F000) | (low & 0x0FFF);
        if self.mod_force || low > 0x0FFF {
            self.mod_acc = (self.mod_acc + 0x1000) & 0x0003_FFFF;
            // The 5-bit table address is bits 13-17; bit 12 is the "ghost" bit
            // that makes each entry step twice. Index the 32-entry table.
            let table_index = ((self.mod_acc >> 13) & 0x1F) as usize;
            let entry = self.mod_table[table_index];
            self.step_mod_counter(entry);
        }
    }

    /// Advance the wave output unit one tick (called every 16 CPU cycles): add
    /// the modulated pitch to the 24-bit accumulator and take the sample at the
    /// new position. Halted ($4083 bit 7), the position stays 0, the `$4040`
    /// value. While the table is writable ($4089 bit 7) the output level is
    /// held, but "the wave unit will continue to run": when the bit is cleared
    /// the output jumps to where it would have been (*FDS audio*; heard on
    /// hardware by rainwarrior, NESdev forum thread 10233).
    #[cfg(feature = "mapper-audio")]
    fn clock_wave(&mut self) {
        if self.enabled && !self.wave_halt {
            let pitch = self.modulated_pitch();
            self.wave_acc = self.wave_acc.wrapping_add(pitch) & 0x00FF_FFFF;
        }
        if !self.wave_write_enable {
            let index = ((self.wave_acc >> 18) & 0x3F) as usize;
            self.wave_out_latch = self.wavetable[index] & 0x3F;
        }
    }

    /// Advance a single envelope (volume or mod) by `steps` CPU cycles of its
    /// period. The envelope ticks when its timer reaches 0, then reloads. Disabled envelopes (mode bit set) or a zero master speed
    /// hold the gain.
    #[cfg(feature = "mapper-audio")]
    fn clock_one_env(
        timer: &mut u32,
        gain: &mut u8,
        disabled: bool,
        increase: bool,
        period: u32,
        steps: u32,
    ) {
        if disabled || period == 0 {
            return;
        }
        if *timer == 0 {
            *timer = period;
        }
        *timer = timer.saturating_sub(steps);
        if *timer == 0 {
            *timer = period;
            if increase {
                if *gain < 32 {
                    *gain += 1;
                }
            } else if *gain > 0 {
                *gain -= 1;
            }
        }
    }

    /// Tick the volume + mod envelopes for one CPU cycle.
    ///
    /// "When 4083.7=1, envelopes run 4x faster (envelopes are NOT disabled)" (loopy,
    /// NESdev forum thread 10233, 22 January 2019, measured with the test registers and
    /// an oscilloscope). **`BestEffort`**: the *FDS audio* page has both this and the
    /// older "not ticked while the waveform is halted" (rainwarrior, 2013, by ear), and
    /// no recording of ours decides (`docs/accuracy-ledger.md`). How a period under way
    /// changes its speed is not said; here its remaining part runs four times as fast.
    #[cfg(feature = "mapper-audio")]
    fn clock_envelopes(&mut self) {
        // Halted via $4083 bit 6, and disabled when the master envelope speed
        // ($408A) is 0.
        if self.env_halt || self.env_speed_mult == 0 {
            return;
        }
        let steps = if self.wave_halt { 4 } else { 1 };
        let vol_period = self.vol_env_period();
        Self::clock_one_env(
            &mut self.vol_timer,
            &mut self.vol_gain,
            self.vol_env_disabled,
            self.vol_env_increase,
            vol_period,
            steps,
        );
        let mod_period = self.mod_env_period();
        Self::clock_one_env(
            &mut self.mod_timer,
            &mut self.mod_gain,
            self.mod_env_disabled,
            self.mod_env_increase,
            mod_period,
            steps,
        );
    }

    /// Advance the whole sound channel by one CPU cycle: tick the envelopes
    /// every cycle and the wave + modulation units every 16 CPU cycles.
    #[cfg(feature = "mapper-audio")]
    pub(crate) fn clock(&mut self) {
        self.cycle_prescaler += 1;
        let tick = self.cycle_prescaler >= 16;
        if self.enabled {
            self.clock_envelopes();
            self.clock_mod(tick);
        }
        if tick {
            self.cycle_prescaler = 0;
            self.clock_wave();
        }
        // "Changes to the volume envelope only take effect while the wavetable
        // pointer (top 6 bits of wave accumulator) is 0": the volume is a PWM
        // whose comparator latches there (*FDS audio*, from loopy's hardware
        // measurements).
        //
        // Only while it IS 0. A pitch above 2^18 (a full-range mod bias can give
        // almost 2^20) steps over positions, and one that steps over 0 latches
        // nothing.
        if self.wave_acc >> 18 == 0 {
            self.vol_out = self.vol_gain;
        }
    }

    /// Current channel output sample as `i16`, scaled for the bus's external
    /// mix (`f32::from(sample) / 65536.0`).
    ///
    /// Output = `wave_sample (0..=63) * latched volume gain (clamped to 32) *
    /// master`: the gain takes effect at the start of a wave (`vol_out`).
    /// The level is [`FDS_MIX_SCALE_NUM`] / [`FDS_MIX_SCALE_DEN`].
    #[cfg(feature = "mapper-audio")]
    pub(crate) fn output(&self) -> i16 {
        // Master volumes 2/2, 2/3, 2/4 and 2/5, in thirtieths.
        const MASTER: [i32; 4] = [30, 20, 15, 12];
        // Volume gain clamps to 32 at the output multiply (PWM duty 32/32).
        let gain = i32::from(self.vol_out.min(32));
        let sample = i32::from(self.wave_out_latch & 0x3F);
        // Master volume in thirtieths, so 2/2, 2/3, 2/4 and 2/5 are all exact.
        // It is analog: $4089 grounds resistors in the DAC, which gives 5 V,
        // 3.33 V, 2.5 V and 2 V (Yuri213212's decap, NESdev forum thread 25226),
        // so nothing is rounded before the level is scaled.
        let master = MASTER[usize::from(self.master_volume & 0x03)];
        // Bipolar around the middle of the DAC (32). The peak, -32 * 32, lands at
        // -11,093, well inside i16.
        let scaled = (sample - 32) * gain * master * FDS_MIX_SCALE_NUM;
        (scaled / (FDS_MIX_SCALE_DEN * 30)) as i16
    }

    /// Feature-off shim: with `mapper-audio` disabled the synthesizer does
    /// not advance, so a clock is a no-op (mirrors the gated path so the
    /// shared NSF expansion router can call `clock()` unconditionally).
    #[cfg(not(feature = "mapper-audio"))]
    #[allow(clippy::needless_pass_by_ref_mut, clippy::unused_self)]
    pub(crate) fn clock(&mut self) {}

    /// Feature-off shim: silence when `mapper-audio` is disabled.
    #[cfg(not(feature = "mapper-audio"))]
    #[allow(clippy::unused_self)]
    pub(crate) fn output(&self) -> i16 {
        0
    }

    /// Save-state tail (kept lock-step with [`Self::read_tail`]).
    pub(crate) fn write_tail(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.wavetable);
        out.extend_from_slice(&self.mod_table);
        out.extend_from_slice(&self.wave_acc.to_le_bytes());
        out.extend_from_slice(&self.mod_acc.to_le_bytes());
        out.extend_from_slice(&self.wave_pitch.to_le_bytes());
        out.extend_from_slice(&self.mod_pitch.to_le_bytes());
        out.extend_from_slice(&self.vol_timer.to_le_bytes());
        out.extend_from_slice(&self.mod_timer.to_le_bytes());
        out.push(self.vol_gain);
        out.push(self.mod_gain);
        out.push(self.vol_env_speed);
        out.push(self.mod_env_speed);
        out.push(self.mod_counter as u8);
        out.push(self.mod_write_pos);
        out.push(self.master_volume);
        out.push(self.env_speed_mult);
        out.push(self.wave_out_latch);
        out.push(self.cycle_prescaler);
        // Packed booleans.
        let mut flags = 0u16;
        flags |= u16::from(self.wave_write_enable);
        flags |= u16::from(self.wave_halt) << 1;
        flags |= u16::from(self.env_halt) << 2;
        flags |= u16::from(self.vol_env_disabled) << 3;
        flags |= u16::from(self.vol_env_increase) << 4;
        flags |= u16::from(self.mod_env_disabled) << 5;
        flags |= u16::from(self.mod_env_increase) << 6;
        flags |= u16::from(self.mod_halt) << 7;
        // Clear in every blob from before v3.7.6, where it did nothing.
        flags |= u16::from(self.mod_force) << 8;
        out.extend_from_slice(&flags.to_le_bytes());
    }

    /// The volume gain the output has latched, which is not in the tail: a disk
    /// state and an NSF's keep it beside it.
    pub(crate) const fn latched_gain(&self) -> u8 {
        self.vol_out
    }

    pub(crate) const fn set_latched_gain(&mut self, gain: u8) {
        self.vol_out = gain & 0x3F;
    }

    /// Tail size in bytes — see [`Self::write_tail`].
    /// 64 (wavetable) + 32 (mod table) + 4 + 4 (accumulators) + 2 + 2 (pitches)
    /// + 4 + 4 (timers) + 10 (single bytes incl. prescaler) + 2 (flags) = 134.
    pub(crate) const TAIL_LEN: usize = 64 + 32 + 4 + 4 + 2 + 2 + 4 + 4 + 10 + 2;

    /// Everything [`Self::read_tail`] refuses. [`Mapper::load_state`] asks first, so
    /// a refused blob changes nothing.
    fn validate_tail(src: &[u8]) -> Result<(), MapperError> {
        if src.len() < Self::TAIL_LEN {
            return Err(MapperError::WrongLength {
                expected: Self::TAIL_LEN,
                got: src.len(),
            });
        }
        // v2.9.0 (re-audit NC-07): the prescaler counts 0..=15 between wave /
        // modulation clocks (`clock` increments it, then resets at 16). A raw
        // restored value past that overflowed the increment (`0xFF`, a panic
        // under overflow checks) or delayed a clock by up to 240 cycles in
        // release. The byte sits
        // before the two flag bytes that end the tail.
        let prescaler = src[Self::TAIL_LEN - 3];
        if prescaler >= 16 {
            return Err(MapperError::Invalid(format!(
                "FDS audio prescaler {prescaler} is outside 0-15"
            )));
        }
        Ok(())
    }

    /// Registers are cut to their width: a wider value cannot have come from this
    /// core, and arithmetic on it could overflow.
    pub(crate) fn read_tail(&mut self, src: &[u8]) -> Result<(), MapperError> {
        Self::validate_tail(src)?;
        let mut off = 0;
        self.wavetable = core::array::from_fn(|i| src[off + i] & 0x3F);
        off += 64;
        self.mod_table = core::array::from_fn(|i| src[off + i] & 0x07);
        off += 32;
        self.wave_acc = u32::from_le_bytes(src[off..off + 4].try_into().unwrap()) & 0x00FF_FFFF;
        off += 4;
        self.mod_acc = u32::from_le_bytes(src[off..off + 4].try_into().unwrap()) & 0x0003_FFFF;
        off += 4;
        self.wave_pitch = u16::from_le_bytes(src[off..off + 2].try_into().unwrap()) & 0x0FFF;
        off += 2;
        self.mod_pitch = u16::from_le_bytes(src[off..off + 2].try_into().unwrap()) & 0x0FFF;
        off += 2;
        self.vol_timer = u32::from_le_bytes(src[off..off + 4].try_into().unwrap());
        off += 4;
        self.mod_timer = u32::from_le_bytes(src[off..off + 4].try_into().unwrap());
        off += 4;
        self.vol_gain = src[off] & 0x3F;
        // The gain the output has latched is not in this tail. A v6 disk tail
        // carries it; without one, the gain took effect at once.
        self.vol_out = self.vol_gain;
        off += 1;
        self.mod_gain = src[off] & 0x3F;
        off += 1;
        self.vol_env_speed = src[off] & 0x3F;
        off += 1;
        self.mod_env_speed = src[off] & 0x3F;
        off += 1;
        self.mod_counter = ((src[off] << 1) as i8) >> 1; // signed, 7 bits
        off += 1;
        self.mod_write_pos = src[off] & 0x1F;
        off += 1;
        self.master_volume = src[off] & 0x03;
        off += 1;
        self.env_speed_mult = src[off];
        off += 1;
        self.wave_out_latch = src[off] & 0x3F;
        off += 1;
        self.cycle_prescaler = src[off];
        off += 1;
        let flags = u16::from_le_bytes(src[off..off + 2].try_into().unwrap());
        self.wave_write_enable = flags & (1 << 0) != 0;
        self.wave_halt = flags & (1 << 1) != 0;
        self.env_halt = flags & (1 << 2) != 0;
        self.vol_env_disabled = flags & (1 << 3) != 0;
        self.vol_env_increase = flags & (1 << 4) != 0;
        self.mod_env_disabled = flags & (1 << 5) != 0;
        self.mod_env_increase = flags & (1 << 6) != 0;
        self.mod_halt = flags & (1 << 7) != 0;
        self.mod_force = flags & (1 << 8) != 0;
        Ok(())
    }
}

/// Internal disk-transfer state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferState {
    /// No transfer in progress (motor off, transfer reset, or ejected).
    Idle,
    /// Streaming bytes from the current side.
    Reading,
    /// Storing bytes to the current side (`$4025` write mode).
    Writing,
    /// Write mode with the CRC unit off: the head moves and zeros go to the
    /// disk, with no transfer flag. This is how a program writes a gap.
    WritingGap,
}

/// How far the block being written has got on the medium.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockWrite {
    /// No block is unfinished.
    Closed = 0,
    /// A start mark or data went out, and no CRC yet.
    Open = 1,
    /// The first of the two CRC bytes went out.
    HalfCrc = 2,
    /// The program left a block without its CRC. Only a whole block written
    /// later ends this.
    Broken = 3,
}

/// One record in the optional FDS read-stream trace.
///
/// A diagnostic for the disk-read / side-swap path — e.g. the Kid Icarus side-B
/// ERR.07 stall. Recorded only after [`Fds::enable_trace`]; default builds never
/// allocate or record, so the determinism contract is untouched. `kind`: 0 =
/// `$4031` read (the disk byte the BIOS consumed), 1 = `$4025` control write, 2 =
/// side change. `value` is the byte (or the new side index / `0xFF` for eject).
/// `head` is the wire head; `side` is the inserted side (or `-1` ejected);
/// `status` is the live `$4030` bits.
#[derive(Clone, Copy, Debug)]
pub struct FdsTraceRec {
    /// Event kind: 0 = `$4031` read, 1 = `$4025` control write, 2 = side change.
    pub kind: u8,
    /// The byte read/written, or (for a side change) the new side index / `0xFF`.
    pub value: u8,
    /// Wire head position at the time of the event.
    pub head: u32,
    /// Inserted side index, or `-1` when ejected.
    pub side: i8,
    /// Live `$4030` status bits at the time of the event.
    pub status: u8,
}

/// FDS RAM-adapter device, modelled as a [`Mapper`].
///
/// Owns the PRG-RAM, CHR-RAM, BIOS, the inserted disk image, all register
/// state, the timer-IRQ counter, and the disk-read head. Routed by the bus for
/// every CPU access in `$4020-$FFFF`; `$4020-$409F` registers are surfaced via
/// [`Mapper::cpu_read_unmapped`] returning `false` for that window.
pub struct Fds {
    // --- Memory ---
    prg_ram: Box<[u8]>, // 32 KiB at $6000-$DFFF
    chr_ram: Box<[u8]>, // 8 KiB CHR-RAM
    bios: Box<[u8]>,    // 8 KiB at $E000-$FFFF

    // --- Disk ---
    disk: FdsDisk,
    /// Index of the currently inserted side (0-based), or `None` when ejected.
    /// Drives `$4032` bit 0 (disk-not-inserted) when `None`. Default = side 0.
    inserted_side: Option<usize>,
    /// Read/write head position. This is an offset into the **wire image** of
    /// the currently inserted side ([`Fds::wire`]) — the synthesized gap /
    /// start-mark / block / CRC stream the BIOS scans — not a raw `.fds` side
    /// offset.
    head: usize,
    /// Synthesized wire image of the currently inserted side (gap / `$80` /
    /// block / CRC). Empty when ejected. Built from the raw side on every
    /// insert/side-swap, and from then on the medium itself: writes land here,
    /// and the raw side is read back from it.
    wire: Vec<u8>,
    /// Whether [`Fds::wire`] holds bytes written since it was last built. A
    /// write can land where the raw side has no place for it (a CRC, a gap), so
    /// from then on the wire cannot be rebuilt from the raw side and the save
    /// state carries it (`T-FDS-STATE-WIRE-EDITS`).
    wire_edited: bool,
    /// Bytes the save state reserves for the wire image, fixed at construction:
    /// [`WIRE_CAPACITY`], or the longest wire any side of this disk builds if
    /// that is longer. It is written even while
    /// the wire is unedited, so a state's length does not change in play
    /// (libretro asks for the length once, at load).
    wire_state_len: usize,
    /// Whether the wire holds writes the raw `.fds` side does not have yet. A
    /// write can land anywhere, so the raw side is read back from the wire when
    /// a block is done, the drive stops or the side is taken out
    /// ([`Fds::take_side`]).
    wire_uncommitted: bool,
    /// The block being written. One left unfinished has damaged the medium.
    block_write: BlockWrite,
    /// Why the last written side was not taken, until a host asks
    /// ([`Mapper::take_disk_save_refusal`]). For the host's log only.
    refusal: Option<&'static str>,
    /// Whether the refusal of the writes now pending has been recorded, so a
    /// drive that keeps stopping records it once.
    refusal_recorded: bool,
    /// The RP2C33's CRC register: over every byte read or written since the
    /// start mark, reset while `$4025.D6` is clear, and shifted out on a write
    /// while `$4025.D4` is set. `$4030.D4` reports whether it is non-zero.
    crc: u16,
    /// Whether the drive has completed its spin-up since the last insert. The
    /// long spin-up not-ready window opens only on the FIRST motor-on after an
    /// insert (the cold spin-up the BIOS reset disk-check waits for). The BIOS
    /// briefly toggles the motor off between blocks during a multi-block read;
    /// those restarts must NOT re-open the spin-up window (the physical disk
    /// keeps spinning), or the `$4032.1` ready check mid-read would spuriously
    /// trip the BIOS's disk-error path.
    spun_up: bool,
    /// Read-path gap-skip state. The RP2C33 controller does not surface the
    /// inter-block gap (`$00` run) or the gap-terminating `$80` start mark to the
    /// CPU as byte-transfer events — it bit-shifts past them in hardware and only
    /// begins raising the transfer flag with the first real block byte. While
    /// this flag is set the read engine silently advances the head over gap +
    /// mark bytes before delivering data. It is armed whenever a read transfer
    /// (re)starts, so the BIOS, which resets the transfer between blocks, always
    /// re-syncs to the next block's start mark.
    read_skipping_gap: bool,
    /// Set on any disk write so a host can persist the modified image. Cleared
    /// via [`Fds::clear_disk_dirty`].
    disk_dirty: bool,
    /// Per-disk write-protect (the `$4032` bit-2 source). Default writable
    /// (`false`); [`Fds::set_write_protected`] sets it.
    write_protected: bool,
    /// Deterministic "not ready" countdown (CPU cycles) after an insert. While
    /// non-zero, `$4032` bit 1 stays set and no transfer runs — a minimal stand
    /// in for the drive's spin-up/seek, with no analog seek-time model. Also
    /// re-opened (for [`HEAD_RESEEK_CYCLES`] + the per-game quirk slack) on each
    /// motor-restart rewind so the BIOS re-read loop observes the not-ready ->
    /// ready transition (the FDS-proper timed disk-head position).
    insert_not_ready: u32,
    /// Per-game timing quirk resolved from the disk-image CRC-32 at construction
    /// ([`quirk_for_crc`]). [`FdsQuirk::NONE`] for the vast majority of titles.
    /// Derived once from immutable inputs, so it is not part of the save-state.
    quirk: FdsQuirk,
    /// Opt-in **continuous analog head-seek model** (v2.2.0 "Capstone"). When
    /// `false` (the default), a motor-restart rewind opens the flat
    /// [`HEAD_RESEEK_CYCLES`] not-ready window (byte-identical to prior
    /// releases). When `true`, the window is instead the belt-driven
    /// distance-proportional seek time computed from [`Self::pre_rewind_head`]
    /// via [`HEAD_SEEK_BYTES_PER_CYCLE`] + [`HEAD_SEEK_SETTLE_CYCLES`]. Persisted
    /// in the v4 save-state tail; toggled via [`Fds::set_analog_head_seek`].
    analog_head_seek: bool,
    /// Wire head position captured at the *instant the motor stops* — i.e. how
    /// far the belt-driven head had travelled from the disk-start gap before the
    /// motor-off rewind snapped [`Self::head`] back to 0. The next motor-on uses
    /// this distance to size the continuous re-seek window (a far-out head takes
    /// proportionally longer to rewind). Only consulted while
    /// [`Self::analog_head_seek`] is set; persisted in the v4 tail.
    pre_rewind_head: usize,

    // --- Registers ---
    /// $4020/$4021 — 16-bit timer IRQ reload value.
    timer_reload: u16,
    /// Live 16-bit timer counter.
    timer_counter: u16,
    /// $4022 bit 1 — timer IRQ enabled.
    timer_irq_enabled: bool,
    /// $4022 bit 0 — timer IRQ repeat (reload on expire).
    timer_irq_repeat: bool,
    /// $4023 bit 0 — master disk I/O register + timer enable.
    disk_io_enabled: bool,
    /// $4023 bit 1 — sound enable; clear, it holds the channel in reset.
    sound_io_enabled: bool,
    /// $4024 — last written disk write byte (write path is Stage 2).
    write_data: u8,
    /// $4025 control register (raw last write, for debug + bit decode).
    control: u8,
    /// $4026 external connector output latch.
    ext_output: u8,

    // --- Control-register decoded bits ($4025) ---
    transfer_reset: bool,  // bit 0 (1: reset transfer timing to initial state)
    motor_on: bool,        // bit 1 == 0 -> motor running (0: start, 1: stop)
    read_mode: bool,       // bit 2 (1: read, 0: write)
    mirroring: Mirroring,  // bit 3 (0: Vertical mirroring, 1: Horizontal mirroring)
    crc_control: bool,     // bit 5 (must be set for the byte-transfer flag)
    crc_enabled: bool,     // bit 6 (CRC enable; gates the byte-transfer flag)
    irq_on_transfer: bool, // bit 7

    // --- Status flags ($4030) ---
    timer_irq_flag: bool,     // bit 0
    byte_transfer_flag: bool, // bit 1
    end_of_head: bool,        // bit 6

    // --- Transfer engine ---
    transfer: TransferState,
    transfer_timer: u32,
    /// Byte most recently latched into the read shift register ($4031).
    read_data: u8,

    // --- DRAM-refresh watchdog (v3.7.4 wave 3C, AO-5 / ACC-05) ---
    /// 7-bit refresh counter: the DRAM row the 2C33 refreshes next. Held at 0
    /// while `$4023.D0 = 0`; otherwise it advances on every CPU cycle spent
    /// outside PRG-RAM and pauses on cycles that access PRG-RAM.
    wd_refresh: u8,
    /// 12-bit CPU-cycle timer. Held at [`WATCHDOG_TIMER_RESET`] while
    /// `$4023.D0 = 0`; reloads with [`WATCHDOG_TIMER_RELOAD`] when
    /// `wd_refresh` overflows, otherwise decrements every CPU cycle and wraps
    /// from 0 to `$FFF` (the underflow that raises the IRQ).
    wd_timer: u16,
    /// `$4023.D7`: watchdog IRQs enabled.
    wd_irq_enabled: bool,
    /// `$4030.D1`: a watchdog IRQ occurred and is not yet acknowledged.
    wd_irq_flag: bool,
    /// Whether a CPU access since the last watchdog step decoded to PRG-RAM
    /// (`$6000-$DFFF`). Set by [`Mapper::cpu_read`] / [`Mapper::cpu_write`]
    /// and consumed by the next [`Mapper::notify_cpu_cycle`]. Every access the
    /// 2C33 does not decode as PRG-RAM (internal RAM, PPU and APU registers,
    /// the FDS registers, the BIOS) leaves it clear, which is the refresh
    /// cycle the wiki describes. See [`Fds::step_watchdog`] for why the step
    /// sees the previous cycle's access.
    wd_prg_ram_access: bool,

    // --- IRQ line ---
    irq_pending: bool,

    // --- Sound channel ($4040-$4097) ---
    /// FDS 2C33 sound channel. Always present (register decode + save-state are
    /// build-independent); its synthesis is driven only under `mapper-audio`.
    audio: FdsAudio,

    // --- Diagnostic read-stream trace (runtime opt-in; off by default) ---
    /// When set (via [`Fds::enable_trace`]), disk-read / control / side-change
    /// events are appended to `trace`. Pure observation — never affects emulation,
    /// is not serialized, and defaults off, so the determinism contract holds.
    trace_on: bool,
    /// Accumulated trace records, drained by [`Fds::take_trace`].
    trace: Vec<FdsTraceRec>,
}

impl Fds {
    /// Construct an FDS device from a parsed disk image and an 8 KiB BIOS.
    ///
    /// # Errors
    ///
    /// Returns [`RomError::InvalidConfig`] if the BIOS is not exactly 8 KiB.
    pub fn new(disk: FdsDisk, bios: &[u8]) -> Result<Self, RomError> {
        if bios.len() != BIOS_LEN {
            return Err(RomError::InvalidConfig(format!(
                "FDS BIOS must be exactly {BIOS_LEN} bytes, got {}",
                bios.len()
            )));
        }
        // Synthesize the wire image for the power-on inserted side (side 0).
        let wire = if disk.side_count() > 0 {
            build_side_wire(disk.side(0))
        } else {
            Vec::new()
        };
        // Resolve the per-game timing quirk from the disk-image CRC-32 (over the
        // headerless side bytes, matching `disk_image_bytes`).
        let quirk = quirk_for_crc(fds_crc32(&disk.to_bytes()));
        let wire_state_len = (0..disk.side_count())
            .map(|i| side_wire_len(&parse_side_blocks(disk.side(i))))
            .fold(WIRE_CAPACITY, usize::max);
        Ok(Self {
            prg_ram: vec![0u8; PRG_RAM_LEN].into_boxed_slice(),
            chr_ram: vec![0u8; CHR_RAM_LEN].into_boxed_slice(),
            bios: bios.to_vec().into_boxed_slice(),
            disk,
            inserted_side: Some(0),
            head: 0,
            wire,
            wire_edited: false,
            wire_state_len,
            wire_uncommitted: false,
            block_write: BlockWrite::Closed,
            refusal: None,
            refusal_recorded: false,
            crc: 0,
            disk_dirty: false,
            write_protected: false,
            timer_reload: 0,
            timer_counter: 0,
            timer_irq_enabled: false,
            timer_irq_repeat: false,
            disk_io_enabled: false,
            sound_io_enabled: false,
            write_data: 0,
            // `$4023` powers up as if $00 had been written, which holds $4025
            // at its reset value.
            control: CONTROL_RESET,
            ext_output: EXT_OUTPUT_RESET,
            motor_on: false,
            transfer_reset: false,
            read_mode: true,
            crc_control: false,
            crc_enabled: false,
            mirroring: Mirroring::Vertical,
            irq_on_transfer: false,
            timer_irq_flag: false,
            byte_transfer_flag: false,
            end_of_head: false,
            transfer: TransferState::Idle,
            transfer_timer: 0,
            read_data: 0,
            // Power-on: `$4023` reads as written $00, so the watchdog starts
            // held in reset (refresh 0, timer 4095) with its IRQ disabled.
            wd_refresh: 0,
            wd_timer: WATCHDOG_TIMER_RESET,
            wd_irq_enabled: false,
            wd_irq_flag: false,
            wd_prg_ram_access: false,
            irq_pending: false,
            read_skipping_gap: true,
            spun_up: false,
            // The drive starts spun-down; the spin-up not-ready window opens when
            // the BIOS first turns the motor on (the motor off->on edge in
            // write_control), so the reset disk-check observes the not-ready ->
            // ready transition it waits for.
            insert_not_ready: 0,
            quirk,
            // The continuous head-seek model is opt-in (default off) so a
            // non-writing `.fds` run stays byte-identical to the fixed-window
            // path. `pre_rewind_head` starts at 0 (head parked at disk start).
            analog_head_seek: false,
            pre_rewind_head: 0,
            // `$4023` powers up clear.
            audio: {
                let mut audio = FdsAudio::default();
                audio.set_enabled(false);
                audio
            },
            trace_on: false,
            trace: Vec::new(),
        })
    }

    /// Re-evaluate whether a disk transfer (read or write) should be running,
    /// from the current control bits + inserted state. Called after any `$4025`
    /// write and after an insert/eject.
    ///
    /// The byte-transfer flag is gated (per the Takuika die-scan reference) on
    /// **CRC enabled (`$4025.D6`) + `$4025.D5` set**, plus — in read mode —
    /// motor on. It is NOT gated on transfer-reset (`$4025.D0`): the BIOS holds
    /// reset asserted while it arms CRC/IRQ and then re-syncs between blocks, yet
    /// still expects byte-transfer IRQs to flow. Transfer-reset only rewinds the
    /// head (handled on its rising edge in `write_control`).
    fn update_transfer_state(&mut self) {
        let inserted = self.inserted_side.is_some();
        let ready = inserted && self.insert_not_ready == 0;
        // CRC enable + bit5 are required for the byte-transfer machinery to run
        // at all (both read and write modes).
        let crc_armed = self.crc_enabled && self.crc_control;
        let desired = if !ready || !crc_armed {
            TransferState::Idle
        } else if self.read_mode {
            // Read also requires the motor running.
            if self.motor_on {
                TransferState::Reading
            } else {
                TransferState::Idle
            }
        } else {
            // Write mode: motor state is irrelevant.
            TransferState::Writing
        };
        // Write mode with the CRC unit off: "While this bit is 0, data in $4024
        // is ignored, and a stream of 0's is written to the disk instead"
        // (Brad Taylor, $4025 bit 6). The BIOS creates every gap this way
        // (WriteBlkType). It needs a turning disk: the motor on and $4025.D0 at
        // "scan", as the BIOS keeps it.
        let desired = if ready
            && !self.read_mode
            && !self.crc_enabled
            && self.motor_on
            && self.transfer_reset
        {
            TransferState::WritingGap
        } else {
            desired
        };
        if self.transfer != desired {
            let writes = |t| matches!(t, TransferState::Writing | TransferState::WritingGap);
            if writes(self.transfer) && desired != TransferState::Writing {
                // A block has ended. Not whole yet is no refusal.
                let _ = self.take_side();
            }
            self.transfer = desired;
            if desired != TransferState::Idle {
                // Begin transferring from the current head position. The timer
                // is seeded so the first byte lands one cadence later.
                self.transfer_timer = DISK_BYTE_CYCLES;
                // A (re)started read re-arms the controller's gap-skip so the
                // first delivered byte is the next block's first byte (the
                // controller hides the gap + $80 start mark from the CPU).
                if desired == TransferState::Reading {
                    self.read_skipping_gap = true;
                }
            }
        }
    }

    /// Advance the disk-read engine by one byte: latch the next disk byte into
    /// the read register, raise the byte-transfer flag (and IRQ if enabled), and
    /// move the head forward.
    fn deliver_byte(&mut self) {
        if self.inserted_side.is_some() {
            // When re-syncing to a block, the controller bit-shifts past the
            // gap ($00 run) and its terminating $80 start mark in hardware
            // without raising a byte-transfer event; the first event delivers
            // the byte that follows the mark (the block's first byte).
            if self.read_skipping_gap {
                while self.head < self.wire.len() && self.wire[self.head] == 0x00 {
                    self.head += 1;
                }
                if self.head < self.wire.len() && self.wire[self.head] == WIRE_START_MARK {
                    self.head += 1;
                    self.crc = fds_crc_step(self.crc, WIRE_START_MARK);
                    self.read_skipping_gap = false;
                } else if self.head >= self.wire.len() {
                    // No further start mark before the inner track: the head has
                    // reached the end of the side. Flag end-of-head and deliver
                    // $00; the BIOS uses $4030.D6 to detect "no more blocks".
                    self.read_data = 0;
                    self.end_of_head = true;
                    self.byte_transfer_flag = true;
                    if self.irq_on_transfer {
                        self.irq_pending = true;
                    }
                    return;
                } else {
                    // A non-zero, non-mark byte while skipping (should not occur
                    // for a well-formed wire image): treat it as data and stop
                    // skipping so we never stall.
                    self.read_skipping_gap = false;
                }
            }
            if self.head < self.wire.len() {
                self.read_data = self.wire[self.head];
                self.crc = fds_crc_step(self.crc, self.read_data);
                self.head += 1;
            } else {
                // The head reached the inner track (end of head): flag it and
                // deliver $00. The BIOS detects "no more data" via $4030.D6.
                self.read_data = 0;
                self.end_of_head = true;
            }
        } else {
            self.read_data = 0;
            self.end_of_head = true;
        }
        self.byte_transfer_flag = true;
        if self.irq_on_transfer {
            self.irq_pending = true;
        }
    }

    /// Build the wire image of the currently inserted side from the raw `.fds`
    /// side contents, on an insert, a side-swap or a state load.
    fn rebuild_wire(&mut self) {
        self.wire_edited = false;
        self.wire_uncommitted = false;
        self.block_write = BlockWrite::Closed;
        self.refusal_recorded = false;
        match self.inserted_side {
            Some(idx) if idx < self.disk.side_count() => {
                self.wire = build_side_wire(self.disk.side(idx));
                // Only a side from another disk's state can be longer, and then
                // only by far more blocks than a disk holds.
                self.wire.truncate(self.wire_state_len);
            }
            _ => self.wire.clear(),
        }
    }

    /// The raw `.fds` side the wire image now holds, or why the medium is not
    /// whole, in which case the caller keeps the image it has. A side saved
    /// from a damaged medium would lose every file after the damage, and a
    /// player's `.fds.sav` with it.
    ///
    /// Whole means:
    /// - no write stopped in the middle of a block;
    /// - side A opens with a disk-info block that has the signature
    ///   [`parse_fds`] looks for, or the saved file would not load;
    /// - its blocks come in the documented order (the disk-info block first, the
    ///   file-amount block, then pairs of 3 and 4). A disk with an order of its
    ///   own may keep it, and add files after it. Data without a header, which a
    ///   grown file leaves of the one it ran into, may lie among the files;
    /// - every block is complete and passes its CRC ([`whole_wire_blocks`]);
    /// - the files the file-amount block promises are there, unless the old
    ///   image lacked them too.
    ///
    /// Room is not a reason in practice: a block that would overfill the image is
    /// never finished ([`Self::store_byte`]), which the program sees.
    ///
    /// Bytes of the old image after its last block are not on the wire. They are
    /// kept where they are, unless the blocks now reach them and the rest would
    /// read as another block.
    fn side_from_wire(&self) -> Result<Vec<u8>, &'static str> {
        let idx = self.inserted_side.ok_or("no disk is inserted")?;
        let old = self.disk.side(idx);
        let finished = match self.block_write {
            BlockWrite::Closed => true,
            // The program sent the CRC itself, as data.
            BlockWrite::Open => self.crc == 0,
            BlockWrite::HalfCrc | BlockWrite::Broken => false,
        };
        if !finished {
            return Err("the game stopped in the middle of a block");
        }
        let blocks = whole_wire_blocks(&self.wire);
        let codes: Vec<u8> = blocks.iter().map(|&(at, _)| self.wire[at]).collect();
        let old_blocks = parse_side_blocks(old);
        let old_codes: Vec<u8> = old_blocks.iter().map(|&(at, _)| old[at]).collect();
        let own_order =
            !old_codes.is_empty() && codes.strip_prefix(&old_codes[..]).is_some_and(are_files);
        if codes.is_empty() || !(own_order || in_disk_order(&codes)) {
            return Err("a block is damaged or missing");
        }
        if idx == 0 && !self.wire[blocks[0].0..].starts_with(SIDE_SIGNATURE) {
            return Err("the disk-info block has lost its signature");
        }
        if blocks.iter().map(|b| b.1).sum::<usize>() > FDS_SIDE_LEN {
            return Err("the files need more room than a disk image has");
        }
        let promised = match blocks.get(1) {
            Some(&(at, _)) if codes[1] == 0x02 => usize::from(self.wire[at + 1]),
            _ => 0,
        };
        // Data without a header is no file, but a disk of its own order may count it.
        let data =
            |codes: &[u8]| -> usize { codes.iter().map(|&code| usize::from(code == 0x04)).sum() };
        if whole_files(&codes) < promised.min(whole_files(&old_codes))
            || data(&codes) < promised.min(data(&old_codes))
        {
            return Err("a file the disk promises is damaged or missing");
        }
        let mut side = old.to_vec();
        let mut end = 0;
        for &(start, len) in &blocks {
            side[end..end + len].copy_from_slice(&self.wire[start..start + len]);
            end += len;
        }
        let old_end = old_blocks.last().map_or(0, |&(at, len)| at + len);
        if end < old_end {
            side[end..old_end].fill(0);
        }
        // The file has no marks: a reader finds each block from the ones before it.
        // Unless it finds exactly the blocks that went in, the image is not taken.
        let same = |side: &[u8]| {
            let read = parse_side_blocks(side).into_iter();
            read.map(|(at, len)| (side[at], len))
                .eq(codes.iter().copied().zip(blocks.iter().map(|b| b.1)))
        };
        if !same(&side) {
            side[end..].fill(0);
            if !same(&side) {
                return Err("the blocks do not fit together");
            }
        }
        Ok(side)
    }

    /// Read the raw `.fds` side back from the wire if it has been written to. A
    /// medium that is not whole stays uncommitted, so a later write that repairs
    /// it counts, and the side keeps the last whole one.
    ///
    /// Called after every written block, so that a later one cut short does not
    /// take the finished ones with it. A failure says nothing there: between two
    /// blocks of a save the disk is often not whole.
    fn take_side(&mut self) -> Result<(), &'static str> {
        if let (true, Some(idx)) = (self.wire_uncommitted, self.inserted_side) {
            let side = self.side_from_wire()?;
            self.disk.side_mut(idx).copy_from_slice(&side);
            self.wire_uncommitted = false;
            self.refusal_recorded = false;
            self.disk_dirty = true;
        }
        Ok(())
    }

    /// [`Self::take_side`] for good, when the drive stops or the side is taken
    /// out: a failure is recorded for the host.
    fn commit_wire(&mut self) {
        if let Err(why) = self.take_side()
            && !self.refusal_recorded
        {
            self.refusal = Some(why);
            self.refusal_recorded = true;
        }
    }

    /// Write one byte to the medium at the head and move the head on, and say
    /// whether it was written. The wire grows as needed, up to the disk's end
    /// ([`WIRE_CAPACITY`]); there the head is at the inner track. A
    /// write-protected disk is not touched: the head only moves, as far as the
    /// wire goes.
    ///
    /// A disk put in while the motor runs has to be started first, or a write that
    /// was under way would go on over it. The program sees the end of the disk.
    fn put_wire_byte(&mut self, byte: u8) -> bool {
        let end = if self.write_protected {
            self.wire.len()
        } else {
            self.wire.len().max(WIRE_CAPACITY)
        };
        if self.inserted_side.is_none() || !self.spun_up || self.head >= end {
            self.end_the_disk();
            return false;
        }
        if !self.write_protected {
            let len = (self.head + 1 + WIRE_TRAILING_GAP).min(end);
            if self.wire.len() < len {
                self.wire.resize(len, 0x00);
            }
            self.wire[self.head] = byte;
            self.wire_edited = true;
            self.wire_uncommitted = true;
            self.disk_dirty = true;
        }
        self.head += 1;
        !self.write_protected
    }

    /// The write has no more disk. "End of head" ($4030.6, and not-ready in
    /// $4032.1) tells the program, which the BIOS reports as error 29 or 30, "disk
    /// is full"; the block being written stays unfinished.
    fn end_the_disk(&mut self) {
        self.end_of_head = true;
        if matches!(self.block_write, BlockWrite::Open | BlockWrite::HalfCrc) {
            self.block_write = BlockWrite::Broken;
        }
    }

    /// Follow the block being written by one byte that reached the medium.
    fn note_block_byte(&mut self, byte: u8, is_crc: bool) {
        self.block_write = match (is_crc, self.block_write) {
            (true, BlockWrite::Open) => BlockWrite::HalfCrc,
            (true, BlockWrite::HalfCrc) => {
                // The program may go on in write mode, and be cut off in the next one.
                self.block_write = BlockWrite::Closed;
                let _ = self.take_side();
                return;
            }
            // Zeros before a start mark are gap, and inside a block change nothing.
            (false, now) if byte == 0x00 => now,
            (false, _) => BlockWrite::Open,
            (true, now) => now,
        };
    }

    /// The program ends a write. A block that is not finished is broken, unless
    /// its CRC went out as data, which leaves 0 in the register.
    fn end_block_write(&mut self) {
        let open = self.block_write == BlockWrite::Open && !self.write_protected;
        if open && overfills_a_side(&self.wire) {
            self.run_to_the_end();
            self.end_the_disk();
        }
        self.block_write = match self.block_write {
            BlockWrite::Open if self.crc == 0 => BlockWrite::Closed,
            BlockWrite::Open | BlockWrite::HalfCrc => BlockWrite::Broken,
            now => now,
        };
    }

    /// A start mark is about to be written, with `register` the CRC before it. If a program
    /// sends its CRCs as data and never leaves write mode, only this ends its last block:
    /// the register is 0 there, and through the zeros of the gap. It can be 0 inside a block
    /// as well, whose bytes then are no whole block, and nothing is taken.
    fn close_before_a_mark(&mut self, register: u16) {
        if self.block_write == BlockWrite::Open && register == 0 {
            self.block_write = BlockWrite::Closed;
            let _ = self.take_side();
        }
    }

    /// Advance the disk-write engine by one byte: send a byte to the medium and
    /// raise the byte-transfer flag (and IRQ if enabled).
    ///
    /// The byte is the one last written to `$4024`, or, while `$4025.D4` ("CRC
    /// Transfer Control (1: transfer CRC value)") is set, the next byte of the
    /// CRC register: "this instructs the 2C33 to pipe the current contents of
    /// the CRC register to the disk (data in $4024 is effectively ignored during
    /// this time)" (Brad Taylor, *FDS technical reference*). The low byte goes
    /// first; an empty register sends zeros.
    ///
    /// `$4024` is ignored even if it was written before D4 rose. The BIOS proves
    /// it: EndOfBlkWrite waits for the last data byte to load, which writes
    /// `$4024` once more, and only then sets D4. Were that extra write sent, every
    /// block a BIOS saves would fail its CRC. v3.7.4 and v3.7.5 sent it; saves
    /// failed before them too, because no gap was written.
    ///
    /// The disk is longer than a `.fds` side, so a block can fit the one and not
    /// the other. A block that would leave more on the disk than the file can hold
    /// gets no CRC: a save that could not be kept must fail in the program's
    /// sight, and not after it was told it worked. Only here is it known what the
    /// disk holds: the block's length, and which blocks after it are still whole.
    fn store_byte(&mut self) {
        let is_crc = self.control & 0x10 != 0;
        let register = self.crc;
        let finishing = is_crc && self.motor_on && self.block_write == BlockWrite::Open;
        if finishing && !self.write_protected && !self.has_room() {
            self.run_to_the_end();
        }
        let byte = if is_crc {
            let [low, high] = self.crc.to_le_bytes();
            self.crc = u16::from(high);
            low
        } else {
            self.crc = fds_crc_step(self.crc, self.write_data);
            self.write_data
        };
        // With the motor off the flag and its IRQ still run ("motor state is
        // irrelevant"; some programs time frames with them), but the disk does
        // not turn, so nothing reaches it.
        if self.motor_on && !is_crc && byte == WIRE_START_MARK {
            self.close_before_a_mark(register);
        }
        if self.motor_on && self.put_wire_byte(byte) {
            self.note_block_byte(byte, is_crc);
        }
        self.byte_transfer_flag = true;
        if self.irq_on_transfer {
            self.irq_pending = true;
        }
    }

    /// Take the head to the inner track: the rest of this write finds no disk.
    fn run_to_the_end(&mut self) {
        let end = self.wire.len().max(WIRE_CAPACITY);
        self.wire.resize(end, 0x00);
        self.head = end;
    }

    /// Whether a `.fds` side has room for what the disk holds once the block being
    /// written has its CRC.
    fn has_room(&self) -> bool {
        let mut wire = self.wire.clone();
        wire.resize(wire.len().max(self.head + 2), 0x00);
        wire[self.head..self.head + 2].copy_from_slice(&self.crc.to_le_bytes());
        !overfills_a_side(&wire)
    }

    /// Compute the motor-restart re-seek not-ready window (CPU cycles).
    ///
    /// With the continuous head-seek model disabled (the default) this is the
    /// flat [`HEAD_RESEEK_CYCLES`] plus any per-game quirk slack — byte-identical
    /// to prior releases. With the model enabled it is the belt-driven,
    /// distance-proportional seek time: a fixed [`HEAD_SEEK_SETTLE_CYCLES`]
    /// settle plus the head-travel distance ([`Self::pre_rewind_head`] wire
    /// bytes) divided by the belt velocity [`HEAD_SEEK_BYTES_PER_CYCLE`],
    /// clamped so a rewind never exceeds a cold [`MOTOR_SPIN_UP_CYCLES`]
    /// spin-up. Both paths add the per-game quirk slack and are fully
    /// deterministic (integer arithmetic, no analog jitter).
    fn reseek_window_cycles(&self) -> u32 {
        let base = if self.analog_head_seek {
            let travel = (self.pre_rewind_head as u32) / HEAD_SEEK_BYTES_PER_CYCLE;
            HEAD_SEEK_SETTLE_CYCLES
                .saturating_add(travel)
                .min(MOTOR_SPIN_UP_CYCLES)
        } else {
            HEAD_RESEEK_CYCLES
        };
        base.saturating_add(self.quirk.extra_reseek_cycles)
    }

    /// Walk the synthesized wire image of the currently inserted side and verify
    /// every block's gap / start-mark framing and per-block CRC-16 round-trips —
    /// the **synthetic FDS write-verify oracle** (v2.2.0 "Capstone").
    ///
    /// This is deliberately BIOS-free: it validates the emulator's own medium
    /// synthesis (gap runs, `$80` start marks, CRC-16/KERMIT block CRCs) so the
    /// write path can be exercised and checked entirely in CI without any
    /// copyright FDS BIOS. The real-BIOS write path is validated only from a
    /// local, gitignored dump — see `docs/accuracy-ledger.md` for the
    /// CI-verifiable vs local-only split.
    ///
    /// It does not judge a gap's length, only its contents, and a start mark that
    /// no known block code follows is reported as a missing one.
    ///
    /// # Errors
    ///
    /// Returns the first `FdsMediumError` encountered (missing start mark,
    /// CRC mismatch, truncated block, or a corrupted inter-block gap). Returns
    /// `Ok(())` when no side is inserted (nothing to verify).
    pub fn medium_write_verify(&self) -> Result<(), FdsMediumError> {
        let blocks = parse_wire_blocks(&self.wire);
        let mut pos = 0;
        for (block, &(start, len)) in blocks.iter().enumerate() {
            let payload_end = start + len;
            // Payload + its two CRC bytes must fit inside the wire.
            let Some(&[low, high]) = self.wire.get(payload_end..payload_end + 2) else {
                return Err(FdsMediumError::Truncated { block });
            };
            let expected = fds_block_crc(WIRE_START_MARK, &self.wire[start..payload_end]);
            let stored = u16::from_le_bytes([low, high]);
            if stored != expected {
                return Err(FdsMediumError::CrcMismatch {
                    block,
                    stored,
                    expected,
                });
            }
            pos = payload_end + 2;
        }
        // After the last block nothing but gap may follow. A byte right after
        // a CRC is in a gap; one after some gap is where a mark should be.
        let block = blocks.len();
        match self.wire[pos..].iter().position(|&b| b != 0x00) {
            None => Ok(()),
            Some(0) => Err(FdsMediumError::GapNotZero {
                block,
                wire_pos: pos,
            }),
            Some(gap) => Err(FdsMediumError::MissingStartMark {
                block,
                wire_pos: pos + gap,
            }),
        }
    }

    /// Enable or disable the continuous analog head-seek model (default off).
    ///
    /// Opt-in accuracy feature: when disabled (the default) motor-restart
    /// rewinds use the flat [`HEAD_RESEEK_CYCLES`] window, so a non-writing
    /// `.fds` run is byte-identical to prior releases. When enabled, the re-seek
    /// window scales with head-travel distance (belt velocity). See
    /// `Self::reseek_window_cycles`.
    pub const fn set_analog_head_seek(&mut self, enabled: bool) {
        self.analog_head_seek = enabled;
    }

    /// Whether the continuous analog head-seek model is currently enabled.
    #[must_use]
    pub const fn analog_head_seek(&self) -> bool {
        self.analog_head_seek
    }

    /// Acknowledge a pending timer IRQ (clears the timer-IRQ status bit and the
    /// shared IRQ line if no disk IRQ remains). Mirrors the three documented ack
    /// paths: read `$4030`, write `$4022`, write `$4023`.
    fn ack_timer_irq(&mut self) {
        self.timer_irq_flag = false;
        self.recompute_irq_line();
    }

    /// Acknowledge a pending disk (byte-transfer) IRQ.
    fn ack_disk_irq(&mut self) {
        self.byte_transfer_flag = false;
        self.recompute_irq_line();
    }

    /// Recompute the shared IRQ line from the latched flags (timer, watchdog,
    /// and the byte-transfer flag when its IRQ is armed).
    fn recompute_irq_line(&mut self) {
        // The IRQ line is the OR of the timer IRQ, the watchdog IRQ and (when
        // armed) the disk byte-transfer IRQ. Disk IRQs are only asserted while
        // `irq_on_transfer`; once the flag is cleared the line drops.
        self.irq_pending = self.timer_irq_flag
            || self.wd_irq_flag
            || (self.irq_on_transfer && self.byte_transfer_flag);
    }

    /// One CPU cycle of the 2C33's DRAM-refresh watchdog (v3.7.4 wave 3C,
    /// AO-5 / ACC-05), called from [`Mapper::notify_cpu_cycle`] while
    /// `$4023.D0 = 1` (while it is 0 the `$4023` write has already set the
    /// reset values and the watchdog holds them).
    ///
    /// The `NESdev` Wiki's model, implemented from its text only:
    ///
    /// - the **7-bit refresh counter** increments on every cycle spent
    ///   accessing memory outside PRG-RAM (a `/RAS`-only refresh of the row it
    ///   names) and pauses on cycles that access PRG-RAM (`$6000-$DFFF`);
    /// - the **12-bit timer** reloads with [`WATCHDOG_TIMER_RELOAD`] when the
    ///   refresh counter overflows, and otherwise decrements every cycle;
    /// - an **underflow** (0 -> `$FFF`) with `$4023.D7 = 1` raises the IRQ and
    ///   sets `$4030.D1`. Both counters keep running while it is asserted.
    ///
    /// The analog DRAM decay the wiki describes for a program that ignores the
    /// watchdog is **not** modelled: it varies between RAM adapters and DRAM
    /// parts, so PRG-RAM keeps its contents.
    ///
    /// **Which cycle is classified.** The bus calls `notify_cpu_cycle` at the
    /// *start* of a CPU cycle, before that cycle's access, so the
    /// classification consumed here is the previous cycle's: the 2C33 sees its
    /// own address decode ([`Mapper::cpu_read`] / [`Mapper::cpu_write`] set
    /// `wd_prg_ram_access` for `$6000-$DFFF`), and an access that never reaches
    /// the cartridge (internal RAM, PPU and APU registers) leaves the flag
    /// clear, which is a refresh cycle. The whole watchdog therefore runs one
    /// CPU cycle behind the access stream, uniformly; no documented test
    /// resolves the IRQ edge to a single cycle, and the `4030d1-addr` probe
    /// reports the interrupted instruction's address, which a one-cycle shift
    /// moves only when the edge falls on an instruction boundary.
    fn step_watchdog(&mut self) {
        let prg_ram_cycle = core::mem::take(&mut self.wd_prg_ram_access);
        let overflow = if prg_ram_cycle {
            false
        } else {
            self.wd_refresh = (self.wd_refresh + 1) & WATCHDOG_REFRESH_MASK;
            self.wd_refresh == 0
        };
        if overflow {
            self.wd_timer = WATCHDOG_TIMER_RELOAD;
        } else if self.wd_timer == 0 {
            // Underflow: the 12-bit timer wraps to all 1s.
            self.wd_timer = WATCHDOG_TIMER_RESET;
            if self.wd_irq_enabled {
                self.wd_irq_flag = true;
                self.irq_pending = true;
            }
        } else {
            self.wd_timer -= 1;
        }
    }

    /// Where a blob's v4 tail ends: the fixed prefix, the audio tail, the disk
    /// tail (whose side count is the `u32` right after the audio tail,
    /// untrusted) and the v4 head-seek tail. The v5 watchdog tail and the v6
    /// wire tail follow. Checked arithmetic, per core audit v2.9.2 AUD-01 (see
    /// [`Self::load_disk_tail`]). The caller has already checked that the
    /// blob reaches the side count.
    fn v4_blob_len(data: &[u8], base: usize) -> Result<usize, MapperError> {
        let at = base + FdsAudio::TAIL_LEN;
        let saved_sides = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        saved_sides
            .checked_mul(FDS_SIDE_LEN)
            .and_then(|sides_len| {
                sides_len.checked_add(base + FdsAudio::TAIL_LEN + 4 + 4 + 4 + 1 + FDS_V4_TAIL_LEN)
            })
            .ok_or_else(|| {
                MapperError::Invalid(format!(
                    "FDS save-state side count {saved_sides} overflows the address space"
                ))
            })
    }

    /// Check a blob's exact length and the ranges of its v5 and v6 tails,
    /// before [`Mapper::load_state`] mutates anything, so a refused blob
    /// leaves the device untouched.
    /// `wire_max` is the longest wire this device reserves room for: a longer one
    /// is another disk's, and would make this one's states outgrow the buffer
    /// libretro sized at load.
    fn validate_blob(
        data: &[u8],
        base: usize,
        version: u8,
        wire_max: usize,
    ) -> Result<(), MapperError> {
        FdsAudio::validate_tail(&data[base..])?;
        let v4_end = Self::v4_blob_len(data, base)?;
        let overflow = || MapperError::Invalid(String::from("FDS save-state length overflows"));
        let fixed = match version {
            FDS_SAVE_VERSION_V4 => 0,
            FDS_SAVE_VERSION_V5 => FDS_V5_TAIL_LEN,
            _ => FDS_V5_TAIL_LEN + FDS_V6_FIXED_LEN,
        };
        let fixed_end = v4_end.checked_add(fixed).ok_or_else(overflow)?;
        // A v6 blob ends with the wire region, whose length is its last fixed
        // field. A blob too short to reach it fails the length check below.
        let region = if version == FDS_SAVE_VERSION && data.len() >= fixed_end {
            u32::from_le_bytes(data[fixed_end - 4..fixed_end].try_into().unwrap()) as usize
        } else {
            0
        };
        let expected = fixed_end.checked_add(region).ok_or_else(overflow)?;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if version >= FDS_SAVE_VERSION_V5 {
            Self::validate_watchdog_tail(&data[v4_end..v4_end + FDS_V5_TAIL_LEN])?;
        }
        if version == FDS_SAVE_VERSION {
            // The inserted side sits just before the not-ready count, the disk
            // flags and the v4 tail. An edited wire belongs to a side.
            let at = v4_end - FDS_V4_TAIL_LEN - 1 - 4 - 4;
            let inserted = u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
            let sides_at = base + FdsAudio::TAIL_LEN;
            let sides = u32::from_le_bytes(data[sides_at..sides_at + 4].try_into().unwrap());
            let ejected = inserted == u32::MAX;
            if !ejected && inserted >= sides {
                return Err(MapperError::Invalid(format!(
                    "FDS save-state side {inserted} is not one of its {sides}"
                )));
            }
            let len_at = fixed_end - 8;
            let vol_out = data[len_at - 1];
            if vol_out > 0x3F {
                return Err(MapperError::Invalid(format!(
                    "FDS volume gain {vol_out:#04X} is wider than 6 bits"
                )));
            }
            let wire_len =
                u32::from_le_bytes(data[len_at..len_at + 4].try_into().unwrap()) as usize;
            if wire_len > region.min(wire_max) || (ejected && wire_len != 0) {
                return Err(MapperError::Invalid(format!(
                    "FDS save-state wire length {wire_len} does not fit \
                     (region {region}, ejected {ejected})"
                )));
            }
        }
        Ok(())
    }

    /// Range-check a v5 or v6 blob's watchdog tail, passed as a slice of
    /// exactly [`FDS_V5_TAIL_LEN`] bytes. Only the field widths are checked
    /// (7-bit refresh, 12-bit timer, three flag bits): a wider value cannot
    /// have come from this core and is refused rather than masked. Cross-field
    /// combinations are not checked.
    fn validate_watchdog_tail(tail: &[u8]) -> Result<(), MapperError> {
        let (refresh, timer, wd_flags) = (tail[0], u16::from_le_bytes([tail[1], tail[2]]), tail[3]);
        // The width checks; `{:#05X}` matches the debug-info formatting.
        if refresh > WATCHDOG_REFRESH_MASK || timer > WATCHDOG_TIMER_RESET || wd_flags > 0x07 {
            return Err(MapperError::Invalid(format!(
                "FDS watchdog state out of range: refresh {refresh:#04X}, \
                 timer {timer:#05X}, flags {wd_flags:#04X}"
            )));
        }
        Ok(())
    }

    /// A CPU write of `$4025`. Disabled while `$4023.D0` is clear ("reset &
    /// disable writes").
    fn write_control(&mut self, value: u8) {
        if self.disk_io_enabled {
            self.trace_event(1, value);
            self.set_control(value);
        }
    }

    /// Decode a `$4025` value into the individual control bits.
    fn set_control(&mut self, value: u8) {
        // Writing goes on only with the CRC unit on, in write mode, motor on.
        if value & 0x46 != 0x40 {
            self.end_block_write();
        }
        self.control = value;
        // $4025 bit layout (per nesdev / Takuika die-scan):
        //   bit0 = transfer reset (1: reset transfer timing to the initial state)
        //   bit1 = drive motor (0: start, 1: stop)
        //   bit2 = transfer mode (1: read, 0: write)
        //   bit3 = nametable arrangement
        //   bit5 = CRC transfer control (must be set for byte-transfer)
        //   bit6 = CRC enable (gates the byte-transfer flag)
        //   bit7 = byte-transfer IRQ enable
        let was_motor_on = self.motor_on;
        let was_transfer_reset = self.transfer_reset;
        self.transfer_reset = (value & 0x01) != 0; // bit 0
        self.motor_on = (value & 0x02) == 0; // bit 1 (0: start, 1: stop)
        self.read_mode = (value & 0x04) != 0;
        self.crc_control = (value & 0x20) != 0;
        self.crc_enabled = (value & 0x40) != 0;
        if !self.crc_enabled {
            // "Disabling the CRC resets its state."
            self.crc = 0;
        }
        if self.motor_on && !was_motor_on {
            if self.spun_up {
                // A motor RESTART after the cold spin-up. The belt-driven drive
                // has physically rewound the disk to the disk-start gap (handled
                // on the preceding motor-off below), and the head must re-seek
                // to track 0 before the first block streams again — the
                // FDS-proper timed disk-head position. Open a short not-ready
                // window (plus any per-game quirk slack) so the BIOS re-read
                // loop observes the not-ready -> ready transition it waits for
                // on every re-read (e.g. Kid Icarus side-B post-registration).
                //
                // A restart with the head NOT at the disk start (mid-read motor
                // toggles the BIOS does between blocks) keeps streaming where it
                // left off and needs no re-seek — the disk never stopped turning
                // in that case. We only re-seek when the head sits at the start
                // (i.e. a true rewind happened), which is what the post-load
                // re-read sequence produces.
                if self.head == 0 {
                    self.insert_not_ready = self.insert_not_ready.max(self.reseek_window_cycles());
                }
            } else {
                // First motor-on since the disk was inserted: the drive spins up
                // and the head seeks to the disk start, reporting not-ready
                // ($4032.1) for a spin-up period the BIOS reset disk-check waits
                // for.
                self.insert_not_ready = MOTOR_SPIN_UP_CYCLES;
                self.spun_up = true;
            }
        }
        if !self.motor_on && was_motor_on {
            // Motor stop: the FDS drive is belt-driven and physically rewinds the
            // disk back to the start when the motor is turned off. The next
            // motor-on therefore reads from the first block again. This is how the
            // BIOS re-reads a side for a subsequent load (e.g. the game proper
            // after the licence screen, or a second LoadFiles pass): it stops the
            // motor, re-arms, and restarts — expecting block 1 to come back first.
            // Without the rewind the head stays parked at the inner track from the
            // prior read, so the next read delivers only trailing gap (no block) and
            // the load stalls forever. The cold spin-up window is NOT re-opened
            // (`spun_up` stays set) — only the disk position rewinds, matching the
            // mid-session rewind hardware does without a full spin-up delay.
            //
            // Capture how far the head had travelled from the disk-start gap
            // BEFORE snapping it back, so the continuous head-seek model can size
            // the next motor-on's re-seek window by that distance (belt
            // velocity). The fixed-window model ignores this field.
            self.pre_rewind_head = self.head;
            self.commit_wire();
            self.head = 0;
            self.end_of_head = false;
            self.read_skipping_gap = true;
        }
        // Asserting transfer reset (its rising edge) resets the byte-transfer
        // timing and re-arms the read gap-skip so the next delivered byte
        // re-syncs to a block start mark. It does NOT rewind the head — the head
        // tracks the physical disk rotation, which only returns to the start
        // when it reaches the inner track (end of head). The BIOS toggles reset
        // between blocks to re-align to each block's start mark; the head must
        // keep advancing across the inter-block gap so successive blocks are
        // read in order. The flag also does NOT stop byte transfers (they are
        // gated by CRC + bit5 + motor, not reset).
        if self.transfer_reset && !was_transfer_reset {
            self.read_skipping_gap = true;
            self.transfer_timer = DISK_BYTE_CYCLES;
        }
        // $4025 bit 3 = nametable arrangement (FDS naming, nesdev wiki):
        //   0: "Horizontal arrangement" == VERTICAL mirroring == $2000 aliases
        //      $2800 (this codebase's `Mirroring::Vertical`, tables 0/2 -> bank 0).
        //   1: "Vertical arrangement" == HORIZONTAL mirroring == $2000 and $2800
        //      are distinct physical nametables (this codebase's
        //      `Mirroring::Horizontal`, tables 0/1 -> bank 0, 2/3 -> bank 1).
        // The FDS BIOS boot/licence flow loads the KYODAKU approval tilemap to
        // $2800 then clears+rebuilds the message nametable at $2000 (with bit 3
        // set), relying on $2000 and $2800 being separate banks. The previous
        // mapping had these swapped, so clearing $2000 wiped the $2800 licence
        // before the BIOS's self-verify read it back, yielding "DISK TROUBLE
        // ERR.20" on every real-BIOS boot.
        self.mirroring = if (value & 0x08) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        self.irq_on_transfer = (value & 0x80) != 0;
        // Writing $4025 acknowledges disk IRQs.
        self.ack_disk_irq();
        self.update_transfer_state();
    }

    /// Read of the disk status register `$4030` (acknowledges timer + disk IRQs).
    fn read_status_4030(&mut self) -> u8 {
        let v = self.read_status_4030_peek();
        // Reading $4030 acknowledges the timer IRQ but, contrary to older docs,
        // does NOT clear the byte-transfer flag nor acknowledge its IRQ — only a
        // $4024/$4031 service does (Takuika die-scan reference). Leaving the
        // byte-transfer flag latched here is what lets the BIOS poll $4030.D7.
        // The watchdog IRQ ($4030.D1) is one of the "all IRQs" a read
        // acknowledges.
        self.timer_irq_flag = false;
        self.wd_irq_flag = false;
        self.recompute_irq_line();
        v
    }

    /// Read of the read data register `$4031` (consumes the latched disk byte,
    /// clears the byte-transfer flag, acknowledges disk IRQs).
    fn read_data_4031(&mut self) -> u8 {
        let v = self.read_data;
        self.trace_event(0, v);
        self.byte_transfer_flag = false;
        self.recompute_irq_line();
        v
    }

    /// Append one [`FdsTraceRec`] when tracing is enabled (a no-op otherwise, so
    /// default builds carry zero overhead beyond a single bool check on the cold
    /// register paths). See [`Fds::enable_trace`].
    fn trace_event(&mut self, kind: u8, value: u8) {
        // Cap the diagnostic buffer so a long session (or tracing accidentally
        // left on) can't grow it without bound; the early records are the ones
        // that matter for the boot/swap investigations this facility serves.
        const MAX_TRACE_RECORDS: usize = 100_000;
        if self.trace_on && self.trace.len() < MAX_TRACE_RECORDS {
            let status = self.read_status_4030_peek();
            self.trace.push(FdsTraceRec {
                kind,
                value,
                head: self.head as u32,
                side: self.inserted_side.map_or(-1, |s| s as i8),
                status,
            });
        }
    }

    /// The `$4030` status bits, without the acknowledgement a CPU read makes
    /// ([`Self::read_status_4030`]).
    fn read_status_4030_peek(&self) -> u8 {
        // Bit 3 is the "Nametable Arrangement (from $4025.D3)".
        let mut v = self.control & 0x08;
        if self.timer_irq_flag {
            v |= 0x01; // bit 0: timer IRQ
        }
        if self.wd_irq_flag {
            v |= 0x02; // bit 1: DRAM-refresh watchdog IRQ
        }
        if self.byte_transfer_flag {
            v |= 0x80; // bit 7: byte-transfer flag (NOT bit 1)
        }
        // Bit 4: "clear if the CRC register contains 0 (indicating that the
        // transfer passed the CRC)" (Brad Taylor). A block followed by its own
        // CRC leaves 0; in the middle of a block the bit is usually set, and the
        // BIOS looks only after the second CRC byte.
        if self.crc != 0 {
            v |= 0x10;
        }
        if self.end_of_head {
            v |= 0x40; // bit 6: end of head
        }
        v
    }

    /// The per-game timing quirk resolved from the disk CRC-32 at construction
    /// ([`quirk_for_crc`]). [`FdsQuirk::NONE`] for titles without a table entry.
    #[must_use]
    pub fn quirk(&self) -> FdsQuirk {
        self.quirk
    }

    /// Start recording the diagnostic FDS read-stream trace (see [`FdsTraceRec`]).
    /// Off by default; recording is pure observation and never affects emulation.
    pub fn enable_trace(&mut self) {
        self.trace_on = true;
    }

    /// Drain the accumulated FDS trace records.
    pub fn take_trace(&mut self) -> Vec<FdsTraceRec> {
        core::mem::take(&mut self.trace)
    }

    /// Read of the drive status register `$4032`.
    ///
    /// Models the drive's auto-insert / re-seek presentation to the loader: the
    /// not-ready bit (1) is driven by the spin-up / re-seek windows
    /// ([`MOTOR_SPIN_UP_CYCLES`] / [`HEAD_RESEEK_CYCLES`] + per-game quirk),
    /// the motor state, and end-of-head, so the disk re-presents itself on each
    /// re-read with the not-ready -> ready transition the BIOS waits for.
    fn read_drive_status_4032(&self) -> u8 {
        let inserted = self.inserted_side.is_some();
        // Bits 7-3 are not driven: "xxxx xPRD" on the wiki, $42 in the Twin
        // Famicom dump, and $46 and $47 as a disk comes out (forum thread 26313).
        // They hold the open bus, the $40 of the register's own address.
        let mut v = 0x40u8;
        // bit 0: disk flag (0: inserted, 1: not inserted).
        if !inserted {
            v |= 0x01;
        }
        // bit 1: ready flag (0: ready, 1: not ready). Set while no disk is
        // inserted, during the post-insert not-ready / re-seek window, when the
        // motor is stopped, or when the head has reached the inner track (end of
        // side).
        if !inserted || self.insert_not_ready > 0 || self.end_of_head || !self.motor_on {
            v |= 0x02;
        }
        // bit 2: write-protect (per-disk flag; also forced when ejected, per
        // the wiki: "Write protected or disk ejected").
        if self.write_protected || !inserted {
            v |= 0x04;
        }
        v
    }

    /// Read of the external connector input `$4033` (bit 7 = battery good).
    fn read_ext_4033(&self) -> u8 {
        // Battery good when a disk is present. The low 7 bits read back the
        // open-collector $4026 output (Stage 1: pass the latched output through,
        // masked to the input bits).
        let battery = if self.inserted_side.is_some() {
            0x80
        } else {
            0x00
        };
        battery | (self.ext_output & 0x7F)
    }

    /// Insert side `i` (`Some`) or eject (`None`). An insert resets the head to
    /// the start of the side and opens a short deterministic not-ready window;
    /// an eject stops any transfer. Out-of-range indices are ignored (the
    /// caller bounds via [`Mapper::disk_side_count`]). Shared helper behind the
    /// [`Mapper::set_disk_side`] trait override.
    fn do_set_disk_side(&mut self, side: Option<usize>) {
        self.trace_event(2, side.map_or(0xFF, |s| s as u8));
        match side {
            Some(i) if i < self.disk.side_count() => {
                self.commit_wire();
                self.inserted_side = Some(i);
                self.head = 0;
                self.end_of_head = false;
                self.insert_not_ready = INSERT_NOT_READY_CYCLES;
                // A freshly inserted disk must spin up on the next motor-on.
                self.spun_up = false;
                self.rebuild_wire();
            }
            Some(_) => { /* out of range: ignore */ }
            None => {
                self.commit_wire();
                self.inserted_side = None;
                self.insert_not_ready = 0;
                self.end_of_head = false;
                self.spun_up = false;
                self.rebuild_wire();
            }
        }
        // Recompute whether a transfer can run given the new inserted state.
        self.update_transfer_state();
    }

    /// Parse the v3 disk tail starting at byte `off` (after the audio tail).
    /// The caller has validated the whole blob ([`Self::validate_blob`]), so
    /// nothing here can fail; every later tail starts where the previous ends.
    fn load_disk_tail(&mut self, data: &[u8], mut off: usize, version: u8) {
        let saved_sides = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        off += 4;
        // Why the length was validated with checked arithmetic (core audit
        // v2.9.2 AUD-01, [`Self::v4_blob_len`]). The count is untrusted
        // and `usize` is 32 bits on the wasm32 / armv7 / i686 targets RustyNES
        // ships, where `saved_sides * FDS_SIDE_LEN` wraps: a count of 2^30 wraps
        // the side region to zero bytes, so a blob with no side data passed the
        // exact-length check and the restore loop then sliced past its
        // end (a panic in every profile; in `dev` the overflow check panicked
        // first). No separate cap is needed: the blob is already in memory, so
        // any count whose length does not fit in `usize` cannot describe it, and
        // any count that does fit must match `data.len()` exactly. The bound on
        // `saved_sides` is therefore the blob's own length, on every target.
        // Restore the side contents into the matching local sides. A foreign
        // blob with a different side count restores only the overlap so we never
        // index out of range either way.
        let restore = saved_sides.min(self.disk.side_count());
        for s in 0..restore {
            self.disk
                .side_mut(s)
                .copy_from_slice(&data[off..off + FDS_SIDE_LEN]);
            off += FDS_SIDE_LEN;
        }
        // Skip any extra saved sides we have no local slot for. Cannot overflow:
        // the checked length above proved `saved_sides * FDS_SIDE_LEN` fits
        // inside `data.len()`.
        off += (saved_sides - restore) * FDS_SIDE_LEN;
        let inserted = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
        off += 4;
        self.inserted_side = if inserted == u32::MAX {
            None
        } else {
            Some((inserted as usize).min(self.disk.side_count().saturating_sub(1)))
        };
        self.insert_not_ready = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
        off += 4;
        let disk_flags = data[off];
        off += 1;
        self.disk_dirty = (disk_flags & 0x01) != 0;
        self.write_protected = (disk_flags & 0x02) != 0;
        self.spun_up = (disk_flags & 0x04) != 0;
        // Bit 3 was v3.7.4's pending `$4024` byte; v6 leaves it clear.
        // v4 continuous head-seek tail.
        self.analog_head_seek = data[off] != 0;
        off += 1;
        self.pre_rewind_head = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        // Advance past the u32 we just consumed so `off` keeps reflecting the
        // total bytes read — preserving the "offset == consumed" invariant so
        // any future tail extension starts from the correct position.
        off += 4;
        if version >= FDS_SAVE_VERSION_V5 {
            // v5 DRAM-refresh watchdog tail.
            // Already range-checked by `validate_blob` before
            // `load_state` mutated anything.
            let refresh = data[off];
            off += 1;
            let timer = u16::from_le_bytes([data[off], data[off + 1]]);
            off += 2;
            let wd_flags = data[off];
            off += 1;
            self.wd_refresh = refresh;
            self.wd_timer = timer;
            self.wd_irq_enabled = (wd_flags & 0x01) != 0;
            self.wd_irq_flag = (wd_flags & 0x02) != 0;
            self.wd_prg_ram_access = (wd_flags & 0x04) != 0;
        } else {
            // A v4 blob predates the watchdog: initialise it to its reset
            // values with `$4023.D7` clear (see `FDS_SAVE_VERSION`). With
            // `$4023.D0` set the counters start running on the next cycle;
            // only the IRQ stays off until the next `$4023` write.
            self.wd_refresh = 0;
            self.wd_timer = WATCHDOG_TIMER_RESET;
            self.wd_irq_enabled = false;
            self.wd_irq_flag = false;
            self.wd_prg_ram_access = false;
        }
        // The wire image of the inserted side. v6 carries it when it holds
        // written bytes; otherwise it is what the raw side builds.
        self.rebuild_wire();
        if version == FDS_SAVE_VERSION {
            self.crc = u16::from_le_bytes([data[off], data[off + 1]]);
            // Range-checked by `validate_blob`.
            self.audio.vol_out = data[off + 2];
            if !self.sound_io_enabled {
                self.audio.vol_out = 0; // held in reset
            }
            off += 3;
            let wire_len = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
            let region = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap()) as usize;
            off += 8;
            // The wire belongs to the side it was saved with. A state from a disk
            // with more sides can name one this disk lacks; the side is clamped
            // above, and the wire must not follow it onto another.
            let same_side = self.inserted_side == Some(inserted as usize);
            if wire_len != 0 && same_side {
                self.wire = data[off..off + wire_len].to_vec();
                self.wire_edited = true;
                self.wire_uncommitted = disk_flags & 0x10 != 0;
                self.block_write = match (disk_flags >> 5) & 0x03 {
                    0 => BlockWrite::Closed,
                    1 => BlockWrite::Open,
                    2 => BlockWrite::HalfCrc,
                    _ => BlockWrite::Broken,
                };
            }
            off += region;
            // Positions are untrusted: keep the head on the wire.
            self.head = self.head.min(self.wire.len());
        } else {
            // The older layouts saved positions in a wire with shorter gaps, and
            // no CRC register.
            self.crc = 0;
            let reading = self.transfer == TransferState::Reading && !self.read_skipping_gap;
            if let Some(idx) = self.inserted_side {
                let side = self.disk.side(idx);
                self.head = translate_legacy_head(side, self.head).min(self.wire.len());
                self.pre_rewind_head = translate_legacy_head(side, self.pre_rewind_head);
                // A read in progress has its block's bytes so far in the register,
                // or the block would end in a CRC error (BIOS error 27).
                let block = parse_wire_blocks(&self.wire)
                    .into_iter()
                    .find(|&(start, len)| (start..start + len + 2).contains(&self.head));
                if let (true, Some((start, _))) = (reading, block) {
                    self.crc = fds_block_crc(WIRE_START_MARK, &self.wire[start..self.head]);
                }
            } else {
                self.head = 0; // no disk, so no wire
            }
        }
        // Where the head last turned back, on whichever side that was.
        self.pre_rewind_head = self.pre_rewind_head.min(self.wire_state_len);
        // The decode must have consumed exactly the blob the length check at the
        // top validated (`expected == data.len()`); assert the invariant and, in
        // doing so, read `off` on every path (no `unused_assignments`).
        debug_assert_eq!(
            off,
            data.len(),
            "FDS disk tail consumed byte count must match the validated blob length"
        );
    }
}

/// Save-state format version for the FDS device.
///
/// Only v4 to v6 load (v1-v3 not since v2.9.8, ADR 0042); the notes below on how v1-v3 blobs
/// loaded describe the behaviour before then.
///
/// - v1: Stage 1 (memory + disk position + timer/transfer + IRQ). No audio tail.
/// - v2: appends the [`FdsAudio`] sound-channel tail ([`FdsAudio::TAIL_LEN`]).
///   Strictly additive — v1 blobs load with the audio unit left at default.
/// - v3 (Stage 2b): appends a **disk tail** after the audio tail capturing the
///   mutable disk contents (so mid-write rewind/save-state round-trips), the
///   `inserted_side` (`Option`, encoded as `0xFFFF_FFFF` for ejected),
///   `disk_dirty`, `write_protected`, the `insert_not_ready` countdown, and the
///   write-vs-read transfer phase. The `inserted_side` field in the v1 section
///   is retained (clamped) for back-compat; v3 overwrites it from the tail.
///   Loading a v1/v2 blob leaves the disk at its construction contents
///   (un-modified), side 0 inserted, not dirty, writable.
/// - v4 (Capstone): appends the **continuous head-seek** tail
///   ([`FDS_V4_TAIL_LEN`]) after the v3 disk tail — the `analog_head_seek`
///   opt-in flag + the `pre_rewind_head` distance. Strictly additive: a v1/v2/v3
///   blob restores with the model disabled and `pre_rewind_head` = 0 (the
///   byte-identical default).
/// - v5 (v3.7.4 wave 3C): appends the **DRAM-refresh watchdog** tail
///   ([`FDS_V5_TAIL_LEN`]) after the v4 tail: the 7-bit refresh counter, the
///   12-bit timer, and a flags byte (`$4023.D7`, the `$4030.D1` flag, and the
///   pending PRG-RAM-access classification). A **v4 blob still loads**: it
///   was made by a core with no watchdog, so it restores with the watchdog
///   counters initialised to their reset values (refresh 0, timer 4095; they
///   run from the next cycle if `$4023.D0` was set) and `$4023.D7` clear, i.e.
///   no watchdog IRQ until the program next writes `$4023` with D7 set (the
///   BIOS writes `$83` on every reset). v3 and older stay refused.
/// - v6 (v3.7.6, `T-FDS-STATE-WIRE-EDITS`): appends the **wire** tail
///   ([`FDS_V6_FIXED_LEN`] plus a region): the CRC register, the volume gain the
///   output has latched, the wire image's length, or 0 when
///   it is exactly what the raw side builds, then the region's length, then
///   the region, which holds the image and zero padding. Before it, a byte
///   written to a CRC or a gap was lost across a save and restore, because the
///   wire was always rebuilt from the raw side. **v4 and v5 blobs still
///   load**: the wire is rebuilt, as it was then, and the head moved to the
///   same place in today's longer gaps.
const FDS_SAVE_VERSION: u8 = 6;

/// The layout before the wire tail, which [`Mapper::load_state`] still accepts.
const FDS_SAVE_VERSION_V5: u8 = 5;

/// The layout before the watchdog tail, which [`Mapper::load_state`] still
/// accepts.
const FDS_SAVE_VERSION_V4: u8 = 4;

/// Extra bytes the v4 disk tail appends after the v3 tail: the
/// `analog_head_seek` flag (1 byte) + `pre_rewind_head` (u32, 4 bytes).
const FDS_V4_TAIL_LEN: usize = 1 + 4;

/// Extra bytes the v5 tail appends after the v4 tail: `wd_refresh` (1 byte),
/// `wd_timer` (u16, 2 bytes) and the watchdog flags byte (1 byte).
const FDS_V5_TAIL_LEN: usize = 1 + 2 + 1;

/// The fixed part of the v6 tail, after the v5 tail: the CRC register
/// (u16), the latched volume gain (1 byte), then the wire image's length and the region's length (u32 each). The
/// region follows.
const FDS_V6_FIXED_LEN: usize = 2 + 1 + 4 + 4;

impl Mapper for Fds {
    /// The drive and the RAM adapter as at power-on; the disk stays in the drive as it is,
    /// what is written on it and not saved yet too, and the host's settings (v3.8.3; the
    /// bus keeps the device, and all of it went on as before).
    fn power_cycle(&mut self) {
        self.commit_wire();
        let none = FdsDisk {
            sides: Vec::new(),
            declared_side_count: 0,
        };
        let Ok(fresh) = Self::new(core::mem::replace(&mut self.disk, none), &self.bios) else {
            return; // the BIOS was the right size before
        };
        let was = core::mem::replace(self, fresh);
        self.inserted_side = was.inserted_side;
        self.wire = was.wire;
        self.wire_edited = was.wire_edited;
        self.wire_state_len = was.wire_state_len;
        self.wire_uncommitted = was.wire_uncommitted;
        self.disk_dirty = was.disk_dirty;
        self.refusal = was.refusal;
        self.refusal_recorded = was.refusal_recorded;
        self.write_protected = was.write_protected;
        self.quirk = was.quirk;
        self.analog_head_seek = was.analog_head_seek;
        self.trace_on = was.trace_on;
        self.trace = was.trace;
    }

    fn sram(&self) -> &[u8] {
        &self.prg_ram
    }
    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram
    }
    // v2.8.0 Phase 4 — CPU-cycle hook + IRQ source + expansion audio
    // (the audio hook only exists under the `mapper-audio` feature).
    fn caps(&self) -> MapperCaps {
        MapperCaps {
            cpu_cycle_hook: true,
            audio: cfg!(feature = "mapper-audio"),
            frame_event_hook: false,
            irq_source: true,
        }
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            // Disk registers are read-only at $4030-$4033 and gated on disk I/O
            // enable (apart from open-bus behaviour the bus handles elsewhere).
            0x4030 => self.read_status_4030(),
            0x4031 => self.read_data_4031(),
            0x4032 => self.read_drive_status_4032(),
            0x4033 => self.read_ext_4033(),
            // Sound channel reads: volume/mod gain + internal accumulators.
            // When write-protect is active ($4089 bit 7 clear), reading any
            // wavetable byte ($4040-$407F) returns the value at the current
            // wave position; while write-enabled it reads back the RAM.
            0x4040..=0x407F | 0x4090..=0x4097 => self.audio.read_port(addr).unwrap_or(0),
            // PRG-RAM at $6000-$DFFF. The access pauses the watchdog's
            // refresh counter for this cycle (see `step_watchdog`).
            0x6000..=0xDFFF => {
                self.wd_prg_ram_access = true;
                self.prg_ram[(addr - 0x6000) as usize]
            }
            // BIOS at $E000-$FFFF.
            0xE000..=0xFFFF => self.bios[(addr - 0xE000) as usize],
            // Everything else in the device window reads as open bus; the bus's
            // floating-latch handling owns the exact value, so return 0 here.
            _ => 0,
        }
    }

    /// A debugger read is not a bus cycle (the inspection contract on
    /// [`Mapper::cpu_peek`]): it must not mark the next watchdog step as a
    /// PRG-RAM cycle, and `$4030` / `$4031` must not acknowledge anything.
    /// Before v3.7.4 a `$4030` peek acknowledged the timer IRQ.
    fn cpu_peek(&mut self, addr: u16) -> u8 {
        match addr {
            0x4030 => self.read_status_4030_peek(),
            0x4031 => self.read_data,
            // Every other `cpu_read` arm reads through `&self` helpers or
            // plain memory; the only state it writes is the PRG-RAM mark,
            // restored here. (`$4030` / `$4031` are not gated on `$4023.D0`
            // in `cpu_read` either, so the peeks above match it.)
            _ => {
                let classified = self.wd_prg_ram_access;
                let v = self.cpu_read(addr);
                self.wd_prg_ram_access = classified;
                v
            }
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            // $4020/$4021 reload value — NOT gated on disk I/O enable.
            0x4020 => {
                self.timer_reload = (self.timer_reload & 0xFF00) | u16::from(value);
            }
            0x4021 => {
                self.timer_reload = (self.timer_reload & 0x00FF) | (u16::from(value) << 8);
            }
            // $4022 timer IRQ control — gated on disk I/O enable.
            0x4022 => {
                if self.disk_io_enabled {
                    self.timer_irq_repeat = (value & 0x01) != 0;
                    let enable = (value & 0x02) != 0;
                    if enable {
                        // Enabling copies the reload value into the counter.
                        self.timer_counter = self.timer_reload;
                        self.timer_irq_enabled = true;
                    } else {
                        // Disabling stops the counter and acks pending timer IRQ.
                        self.timer_irq_enabled = false;
                        self.ack_timer_irq();
                    }
                }
            }
            // $4023 master I/O enable.
            0x4023 => {
                self.disk_io_enabled = (value & 0x01) != 0;
                self.sound_io_enabled = (value & 0x02) != 0;
                self.audio.set_enabled(self.sound_io_enabled);
                // D7: DRAM-refresh watchdog IRQ enable. Clearing it
                // acknowledges a pending watchdog IRQ and disables further
                // ones, but leaves the watchdog's counters alone.
                self.wd_irq_enabled = (value & 0x80) != 0;
                if !self.wd_irq_enabled {
                    self.wd_irq_flag = false;
                }
                if !self.disk_io_enabled {
                    // Clearing disk registers immediately stops the timer and
                    // acks pending timer IRQs (also disables disk IRQs).
                    self.timer_irq_enabled = false;
                    self.timer_irq_flag = false;
                    // It also disables (and so acknowledges) the watchdog IRQ
                    // and holds the watchdog in reset until D0 is set again.
                    self.wd_irq_flag = false;
                    self.wd_refresh = 0;
                    self.wd_timer = WATCHDOG_TIMER_RESET;
                    // "$4025 is set to $06 (%00000110)": the motor stops and
                    // the arrangement bit clears, and it stays that way when
                    // D0 is set again.
                    self.set_control(CONTROL_RESET);
                    // "$4026 is set to $7F" and stays so until it is written.
                    self.ext_output = EXT_OUTPUT_RESET;
                }
                // A `$4023` write can only clear IRQ sources, so it may lower
                // the line but never raise it: with the line already dropped
                // by `irq_acknowledge` and another flag (timer, byte transfer)
                // still latched, recomputing would re-assert an IRQ the CPU
                // already took. Recompute only while the line is up, and only
                // when this write cleared a source.
                if self.irq_pending && (!self.disk_io_enabled || !self.wd_irq_enabled) {
                    self.recompute_irq_line();
                }
            }
            // $4024 write data register: the byte to load into the shift
            // register on the next byte-transfer tick (stored to the medium in
            // write mode by `store_byte`). Writing $4024 acknowledges disk IRQs.
            //
            // $4024-$4026 take no write while $4023.D0 is clear ("0: reset &
            // disable writes").
            0x4024 | 0x4026 if !self.disk_io_enabled => {}
            0x4024 => {
                self.write_data = value;
                self.ack_disk_irq();
            }
            // $4025 FDS control.
            0x4025 => self.write_control(value),
            // $4026 external connector output.
            0x4026 => self.ext_output = value,
            // Sound channel registers ($4040-$408A). They take writes whatever
            // $4023 bit 1 is ("always mapped/accessible"); what a disabled
            // channel ignores is `FdsAudio`'s to say.
            0x4040..=0x408A => self.audio.write_reg(addr, value),
            // PRG-RAM at $6000-$DFFF (writable); a PRG-RAM cycle for the
            // watchdog, as a read is.
            0x6000..=0xDFFF => {
                self.wd_prg_ram_access = true;
                self.prg_ram[(addr - 0x6000) as usize] = value;
            }
            // BIOS / unmapped: ignore.
            _ => {}
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        // v2.7.2's "no save RAM -> `$6000-$7FFF` floats" default does not apply:
        // `sram()` is the 32 KiB PRG-RAM, never empty, so the window stays mapped.
        //
        // The 2C33 answers a read only at $4030-$4033, $4040-$407F and
        // $4090-$4097. "$402x registers are write-only" (*Family Computer Disk
        // System*), and so are $4080-$408A; on a console, a dump of $4020-$409F
        // shows $40, the open bus, at every other address (TakuikaNinja's
        // FDS-4023-Test on a Twin Famicom, NESdev forum thread 26313). PRG-RAM
        // and the BIOS ($6000-$FFFF) are always mapped.
        (0x4020..=0x5FFF).contains(&addr)
            && !matches!(addr, 0x4030..=0x4033 | 0x4040..=0x407F | 0x4090..=0x4097)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x1FFF => self.chr_ram[(addr & 0x1FFF) as usize],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        if addr <= 0x1FFF {
            self.chr_ram[(addr & 0x1FFF) as usize] = value;
        }
    }

    fn notify_cpu_cycle(&mut self) {
        // Sound channel runs every CPU cycle (independent of disk I/O).
        #[cfg(feature = "mapper-audio")]
        self.audio.clock();

        // DRAM-refresh watchdog: runs every cycle while disk I/O is enabled
        // ($4023.D0 = 0 holds it in reset). The PRG-RAM classification is
        // consumed either way so a held watchdog does not carry a stale one.
        if self.disk_io_enabled {
            self.step_watchdog();
        } else {
            self.wd_prg_ram_access = false;
        }

        // Timer IRQ: decrement each CPU cycle while enabled.
        if self.timer_irq_enabled {
            if self.timer_counter == 0 {
                // Already at zero: fire and reload/disable.
                self.timer_irq_flag = true;
                self.irq_pending = true;
                if self.timer_irq_repeat {
                    self.timer_counter = self.timer_reload;
                } else {
                    self.timer_irq_enabled = false;
                }
            } else {
                self.timer_counter -= 1;
                if self.timer_counter == 0 {
                    self.timer_irq_flag = true;
                    self.irq_pending = true;
                    if self.timer_irq_repeat {
                        self.timer_counter = self.timer_reload;
                    } else {
                        self.timer_irq_enabled = false;
                    }
                }
            }
        }

        // Post-insert not-ready window: count down, then re-evaluate whether a
        // transfer can begin (so a motor-on read/write started during the
        // window kicks off once the drive reports ready).
        if self.insert_not_ready > 0 {
            self.insert_not_ready -= 1;
            if self.insert_not_ready == 0 {
                self.update_transfer_state();
            }
        }

        // Disk transfer: deliver (read) or store (write) a byte every
        // DISK_BYTE_CYCLES cycles.
        if self.disk_io_enabled {
            match self.transfer {
                TransferState::Reading => {
                    if self.transfer_timer > 0 {
                        self.transfer_timer -= 1;
                    }
                    if self.transfer_timer == 0 {
                        self.deliver_byte();
                        self.transfer_timer = DISK_BYTE_CYCLES;
                    }
                }
                TransferState::Writing => {
                    if self.transfer_timer > 0 {
                        self.transfer_timer -= 1;
                    }
                    if self.transfer_timer == 0 {
                        self.store_byte();
                        self.transfer_timer = DISK_BYTE_CYCLES;
                    }
                }
                TransferState::WritingGap => {
                    if self.transfer_timer > 0 {
                        self.transfer_timer -= 1;
                    }
                    if self.transfer_timer == 0 {
                        self.put_wire_byte(0x00);
                        self.transfer_timer = DISK_BYTE_CYCLES;
                    }
                }
                TransferState::Idle => {}
            }
        }
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
    }

    fn irq_acknowledge(&mut self) {
        // The CPU acks the IRQ line; the underlying status flags are cleared by
        // the BIOS reading $4030 / writing $4022/$4023/$4024. Dropping the line
        // here keeps it from re-asserting spuriously between those services.
        self.irq_pending = false;
    }

    #[cfg(feature = "mapper-audio")]
    fn mix_audio(&mut self) -> i32 {
        i32::from(self.audio.output())
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    // --- Stage 2b disk interface (trait overrides) ---

    fn disk_side_count(&self) -> usize {
        self.disk.side_count()
    }

    fn inserted_disk_side(&self) -> Option<usize> {
        self.inserted_side
    }

    fn set_disk_side(&mut self, side: Option<usize>) {
        self.do_set_disk_side(side);
    }

    fn enable_fds_trace(&mut self) {
        self.enable_trace();
    }

    fn take_fds_trace(&mut self) -> Vec<FdsTraceRec> {
        self.take_trace()
    }

    /// The disk as a host saves it: each side as it was when it was last whole,
    /// which every finished block brings up to date (`Fds::take_side`). While a
    /// block is being written that is the side from before it, and the disk is
    /// marked dirty again when the block is done.
    fn disk_image_bytes(&self) -> Vec<u8> {
        self.disk.to_bytes()
    }

    fn disk_is_dirty(&self) -> bool {
        self.disk_dirty
    }

    fn clear_disk_dirty(&mut self) {
        self.disk_dirty = false;
    }

    fn take_disk_save_refusal(&mut self) -> Option<&'static str> {
        self.refusal.take()
    }

    // Not `commit_wire`: that may take the side, and what is saved must not
    // depend on whether a host asks why something was not.
    fn note_disk_going(&mut self) {
        if self.wire_uncommitted
            && !self.refusal_recorded
            && let Err(why) = self.side_from_wire()
        {
            self.refusal = Some(why);
            self.refusal_recorded = true;
        }
    }

    fn disk_refusal(&self) -> DiskRefusal {
        DiskRefusal {
            untold: self.refusal,
            recorded: self.refusal_recorded,
        }
    }

    fn set_disk_refusal(&mut self, refusal: DiskRefusal) {
        self.refusal = refusal.untold;
        self.refusal_recorded = refusal.recorded;
    }

    fn set_disk_write_protected(&mut self, protected: bool) {
        self.write_protected = protected;
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + self.prg_ram.len() + self.chr_ram.len());
        out.push(FDS_SAVE_VERSION);
        // Memory.
        out.extend_from_slice(&self.prg_ram);
        out.extend_from_slice(&self.chr_ram);
        // Disk position. The v1-shaped `inserted_side` u32 holds the side index
        // (0 when ejected) for back-compat; the authoritative Option is in the
        // v3 disk tail below.
        let legacy_side = self.inserted_side.unwrap_or(0) as u32;
        out.extend_from_slice(&legacy_side.to_le_bytes());
        out.extend_from_slice(&(self.head as u32).to_le_bytes());
        // Registers / timer.
        out.extend_from_slice(&self.timer_reload.to_le_bytes());
        out.extend_from_slice(&self.timer_counter.to_le_bytes());
        out.extend_from_slice(&self.transfer_timer.to_le_bytes());
        out.push(self.write_data);
        out.push(self.control);
        out.push(self.ext_output);
        out.push(self.read_data);
        // Packed booleans.
        let mut flags = 0u16;
        flags |= u16::from(self.timer_irq_enabled);
        flags |= u16::from(self.timer_irq_repeat) << 1;
        flags |= u16::from(self.disk_io_enabled) << 2;
        flags |= u16::from(self.sound_io_enabled) << 3;
        flags |= u16::from(self.motor_on) << 4;
        flags |= u16::from(self.transfer_reset) << 5;
        flags |= u16::from(self.read_mode) << 6;
        flags |= u16::from(self.irq_on_transfer) << 7;
        flags |= u16::from(self.timer_irq_flag) << 8;
        flags |= u16::from(self.byte_transfer_flag) << 9;
        // Bit 10 was a CRC error flag nothing set; the register itself is in v6.
        flags |= u16::from(self.end_of_head) << 11;
        // Bits 12 and 14 are the transfer state: read, write, or both for a
        // gap being written (v6).
        let gap = self.transfer == TransferState::WritingGap;
        flags |= u16::from(gap || self.transfer == TransferState::Reading) << 12;
        flags |= u16::from(self.irq_pending) << 13;
        // Bit 14 distinguishes a write transfer (bit 12 covers read). v1/v2
        // never set bit 14, so they restore as a non-write (Idle/Reading).
        flags |= u16::from(gap || self.transfer == TransferState::Writing) << 14;
        // Bit 15: read-path gap-skip state. v1/v2 leave it clear, which restores
        // as "not skipping" — a mid-block read position, the safe default for a
        // legacy blob (a transfer-reset re-arms it anyway).
        flags |= u16::from(self.read_skipping_gap) << 15;
        out.extend_from_slice(&flags.to_le_bytes());
        // v2 audio tail (strictly additive after the v1 section).
        self.audio.write_tail(&mut out);
        // v3 disk tail: mutable disk contents + insert/write-path state.
        out.extend_from_slice(&(self.disk.side_count() as u32).to_le_bytes());
        for s in 0..self.disk.side_count() {
            out.extend_from_slice(self.disk.side(s));
        }
        // inserted_side Option: 0xFFFF_FFFF sentinel for ejected.
        let inserted = self.inserted_side.map_or(u32::MAX, |i| i as u32);
        out.extend_from_slice(&inserted.to_le_bytes());
        out.extend_from_slice(&self.insert_not_ready.to_le_bytes());
        let mut disk_flags = 0u8;
        disk_flags |= u8::from(self.disk_dirty);
        disk_flags |= u8::from(self.write_protected) << 1;
        disk_flags |= u8::from(self.spun_up) << 2;
        disk_flags |= u8::from(self.wire_uncommitted) << 4;
        disk_flags |= (self.block_write as u8) << 5;
        out.push(disk_flags);
        // v4 tail (Capstone): continuous head-seek model state, after the v3
        // disk tail. Only v4, v5 and v6 blobs load (v1-v3 are refused since
        // v2.9.8, ADR 0042), so every accepted blob carries the disk-flags
        // byte above.
        out.push(u8::from(self.analog_head_seek));
        out.extend_from_slice(&(self.pre_rewind_head as u32).to_le_bytes());
        // --- v5 watchdog tail ---
        out.push(self.wd_refresh);
        out.extend_from_slice(&self.wd_timer.to_le_bytes());
        let mut wd_flags = 0u8;
        wd_flags |= u8::from(self.wd_irq_enabled);
        wd_flags |= u8::from(self.wd_irq_flag) << 1;
        wd_flags |= u8::from(self.wd_prg_ram_access) << 2;
        out.push(wd_flags);
        // --- v6 wire tail ---
        out.extend_from_slice(&self.crc.to_le_bytes());
        out.push(self.audio.vol_out);
        let wire_len = if self.wire_edited { self.wire.len() } else { 0 };
        let region = self.wire_state_len.max(wire_len);
        out.extend_from_slice(&(wire_len as u32).to_le_bytes());
        out.extend_from_slice(&(region as u32).to_le_bytes());
        let end = out.len() + region;
        out.extend_from_slice(&self.wire[..wire_len]);
        out.resize(end, 0);
        out
    }

    #[allow(clippy::too_many_lines)]
    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        // Device state, then the FdsAudio tail, the disk tail and the
        // head-seek tail, then (v5) the watchdog tail and (v6) the wire tail.
        // v4 and v5 still load; what they lack takes its documented default
        // (see FDS_SAVE_VERSION). v1-v3 are refused since v2.9.8 (ADR 0042).
        let base = 1 + self.prg_ram.len() + self.chr_ram.len() + 4 + 4 + 2 + 2 + 4 + 4 + 2;
        let version = data.first().copied().unwrap_or(0);
        if !(FDS_SAVE_VERSION_V4..=FDS_SAVE_VERSION).contains(&version) {
            return Err(MapperError::UnsupportedVersion(version));
        }
        // The disk tail is variable-length (it embeds its own side count as the
        // first u32), so validate the fixed prefix + audio tail + that count
        // here and the full length once the count is known.
        let min = base + FdsAudio::TAIL_LEN + 4;
        if data.len() < min {
            return Err(MapperError::WrongLength {
                expected: min,
                got: data.len(),
            });
        }
        // The full length depends on the side count the disk tail carries;
        // check it and the later tails' ranges here, before anything is
        // written, so a refused blob leaves the device untouched.
        Self::validate_blob(data, base, version, self.wire_state_len)?;
        let mut off = 1;
        let pl = self.prg_ram.len();
        self.prg_ram.copy_from_slice(&data[off..off + pl]);
        off += pl;
        let cl = self.chr_ram.len();
        self.chr_ram.copy_from_slice(&data[off..off + cl]);
        off += cl;

        let legacy_inserted = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        off += 4;
        let head = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        off += 4;
        // Clamp restored positions to valid ranges (a corrupt/foreign blob must
        // not be able to drive an out-of-range index into `side()`). The disk
        // tail below overwrites it with the authoritative inserted side.
        self.inserted_side = Some(legacy_inserted.min(self.disk.side_count().saturating_sub(1)));
        // `head` is a wire-image offset; `load_disk_tail` clamps it once the wire
        // is there (the disk tail may change the inserted side).
        self.head = head;

        self.timer_reload = u16::from_le_bytes(data[off..off + 2].try_into().unwrap());
        off += 2;
        self.timer_counter = u16::from_le_bytes(data[off..off + 2].try_into().unwrap());
        off += 2;
        self.transfer_timer = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
        off += 4;
        self.write_data = data[off];
        off += 1;
        self.control = data[off];
        off += 1;
        self.ext_output = data[off];
        off += 1;
        self.read_data = data[off];
        off += 1;
        let flags = u16::from_le_bytes(data[off..off + 2].try_into().unwrap());
        self.timer_irq_enabled = (flags & (1 << 0)) != 0;
        self.timer_irq_repeat = (flags & (1 << 1)) != 0;
        self.disk_io_enabled = (flags & (1 << 2)) != 0;
        self.sound_io_enabled = (flags & (1 << 3)) != 0;
        self.motor_on = (flags & (1 << 4)) != 0;
        self.transfer_reset = (flags & (1 << 5)) != 0;
        self.read_mode = (flags & (1 << 6)) != 0;
        self.irq_on_transfer = (flags & (1 << 7)) != 0;
        // Not among the flags: decode them from the control byte again, or a
        // transfer armed before the drive was ready never starts.
        self.crc_control = (self.control & 0x20) != 0;
        self.crc_enabled = (self.control & 0x40) != 0;
        self.timer_irq_flag = (flags & (1 << 8)) != 0;
        self.byte_transfer_flag = (flags & (1 << 9)) != 0;
        self.end_of_head = (flags & (1 << 11)) != 0;
        self.transfer = match (flags & (1 << 14) != 0, flags & (1 << 12) != 0) {
            (true, true) => TransferState::WritingGap,
            (true, false) => TransferState::Writing,
            (false, true) => TransferState::Reading,
            (false, false) => TransferState::Idle,
        };
        self.irq_pending = (flags & (1 << 13)) != 0;
        self.read_skipping_gap = (flags & (1 << 15)) != 0;
        off += 2;
        // Re-derive mirroring from the saved control byte for consistency.
        // Must match `write_control`'s corrected $4025.D3 mapping: bit 3 = 1 ->
        // Horizontal mirroring ($2000 != $2800), bit 3 = 0 -> Vertical.
        self.mirroring = if (self.control & 0x08) != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        // v2 audio tail.
        self.audio.read_tail(&data[off..off + FdsAudio::TAIL_LEN])?;
        self.audio.set_enabled(self.sound_io_enabled);
        off += FdsAudio::TAIL_LEN;
        // v3 disk tail (mutable disk contents + insert / write-path state) and
        // the v4 head-seek tail, then the v5 watchdog and v6 wire tails when
        // present. It leaves the wire image restored or rebuilt, and the head on
        // it.
        self.load_disk_tail(data, off, version);
        // A refusal belongs to the run this state replaces.
        self.refusal = None;
        // The transfer follows from the rest, so this changes nothing in a state
        // of this version that the core made itself. Before v6 a gap being written
        // was not a transfer: start it.
        self.update_transfer_state();
        Ok(())
    }

    fn debug_info(&self) -> MapperDebugInfo {
        MapperDebugInfo {
            mapper_id: 20,
            name: String::from("FDS (RAM adapter)"),
            mirroring: crate::mapper::mirroring_name(self.mirroring),
            prg_banks: vec![(String::from("PRG-RAM"), String::from("$6000-$DFFF (32K)"))],
            chr_banks: vec![(String::from("CHR-RAM"), String::from("8K"))],
            irq_state: vec![
                (
                    String::from("reload"),
                    format!("{:#06X}", self.timer_reload),
                ),
                (
                    String::from("counter"),
                    format!("{:#06X}", self.timer_counter),
                ),
                (
                    String::from("enabled"),
                    format!("{}", self.timer_irq_enabled),
                ),
                (String::from("repeat"), format!("{}", self.timer_irq_repeat)),
                (String::from("pending"), format!("{}", self.irq_pending)),
                (
                    String::from("watchdog"),
                    format!(
                        "refresh {:#04X} timer {:#05X} D7 {} D1 {}",
                        self.wd_refresh, self.wd_timer, self.wd_irq_enabled, self.wd_irq_flag
                    ),
                ),
            ],
            extra: vec![
                (
                    String::from("side"),
                    self.inserted_side
                        .map_or_else(|| String::from("ejected"), |i| format!("{i}")),
                ),
                (String::from("sides"), format!("{}", self.disk.side_count())),
                (String::from("head"), format!("{}", self.head)),
                (String::from("disk_io"), format!("{}", self.disk_io_enabled)),
                (String::from("motor"), format!("{}", self.motor_on)),
                (String::from("read_mode"), format!("{}", self.read_mode)),
                (String::from("dirty"), format!("{}", self.disk_dirty)),
                (
                    String::from("write_protect"),
                    format!("{}", self.write_protected),
                ),
                (
                    String::from("reseek_slack"),
                    format!("{}", self.quirk.extra_reseek_cycles),
                ),
            ],
            // Cartridge-level metadata is filled by the bus (v1.5.0 I8).
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a synthetic fwNES image with `sides` sides, side `s` filled with a
    /// recognizable pattern keyed on the side index.
    fn synth_fwnes(sides: u8) -> Vec<u8> {
        let mut out = vec![0u8; FWNES_HEADER_LEN + sides as usize * FDS_SIDE_LEN];
        out[0..4].copy_from_slice(b"FDS\x1A");
        out[4] = sides;
        for s in 0..sides as usize {
            let base = FWNES_HEADER_LEN + s * FDS_SIDE_LEN;
            out[base] = 0x01;
            out[base + 1..base + 15].copy_from_slice(b"*NINTENDO-HVC*");
            // Distinctive bytes at the start of the data region.
            out[base + 16] = s as u8;
            out[base + 17] = 0xAA;
            out[base + 18] = 0xBB;
        }
        out
    }

    fn synth_raw_side() -> Vec<u8> {
        let mut out = vec![0u8; FDS_SIDE_LEN];
        out[0] = 0x01;
        out[1..15].copy_from_slice(b"*NINTENDO-HVC*");
        out[15] = 0x42;
        out
    }

    fn dummy_bios() -> Vec<u8> {
        // Distinctive ramp so reads can be checked positionally.
        (0..BIOS_LEN).map(|i| (i & 0xFF) as u8).collect()
    }

    /// `fds`'s state in the v4 or v5 layout: the v6 blob cut after that
    /// version's tail, with the version byte set.
    fn legacy_blob(fds: &Fds, version: u8) -> Vec<u8> {
        let mut blob = fds.save_state();
        let base = 1 + PRG_RAM_LEN + CHR_RAM_LEN + 4 + 4 + 2 + 2 + 4 + 4 + 2;
        let v4_end = Fds::v4_blob_len(&blob, base).expect("a genuine blob");
        blob.truncate(v4_end + if version == 5 { FDS_V5_TAIL_LEN } else { 0 });
        blob[0] = version;
        blob
    }

    fn make_device(sides: u8) -> Fds {
        let disk = parse_fds(&synth_fwnes(sides)).unwrap();
        Fds::new(disk, &dummy_bios()).unwrap()
    }

    // --- Parser ---

    #[test]
    fn parse_fwnes_single_side() {
        let disk = parse_fds(&synth_fwnes(1)).unwrap();
        assert_eq!(disk.side_count(), 1);
        assert_eq!(disk.declared_side_count(), 1);
        assert_eq!(disk.side(0)[0], 0x01);
        assert_eq!(&disk.side(0)[1..15], b"*NINTENDO-HVC*");
    }

    #[test]
    fn parse_fwnes_multi_side() {
        let disk = parse_fds(&synth_fwnes(3)).unwrap();
        assert_eq!(disk.side_count(), 3);
        assert_eq!(disk.side(0)[16], 0);
        assert_eq!(disk.side(1)[16], 1);
        assert_eq!(disk.side(2)[16], 2);
    }

    #[test]
    fn parse_headerless_raw_side() {
        let disk = parse_fds(&synth_raw_side()).unwrap();
        assert_eq!(disk.side_count(), 1);
        assert_eq!(disk.declared_side_count(), 0);
        assert_eq!(disk.side(0)[15], 0x42);
    }

    #[test]
    fn parse_rejects_garbage() {
        let bytes = vec![0xFFu8; 64];
        assert!(matches!(parse_fds(&bytes), Err(RomError::BadMagic)));
    }

    #[test]
    fn parse_rejects_truncated() {
        // fwNES header claiming 2 sides but only ~1.5 sides of body.
        let mut bytes = vec![0u8; FWNES_HEADER_LEN + FDS_SIDE_LEN + FDS_SIDE_LEN / 2];
        bytes[0..4].copy_from_slice(b"FDS\x1A");
        bytes[4] = 2;
        assert!(matches!(parse_fds(&bytes), Err(RomError::Truncated { .. })));
    }

    #[test]
    fn parse_qd_side_truncated_to_read_window() {
        // QD form: 65536-byte sides, no header. Must degrade to a 65500 read
        // window. Build a raw QD-length side (still opens with the disk-info
        // block so the headerless path accepts it).
        let mut bytes = vec![0u8; QD_SIDE_LEN];
        bytes[0] = 0x01;
        bytes[1..15].copy_from_slice(b"*NINTENDO-HVC*");
        let disk = parse_fds(&bytes).unwrap();
        assert_eq!(disk.side_count(), 1);
        assert_eq!(disk.side(0).len(), FDS_SIDE_LEN);
    }

    /// A QD side's last block may end anywhere in the image's last bytes, with room for its
    /// CRC, for half of it or for none, or run past the end (review on #863: the first two
    /// after the last byte were a panic).
    #[test]
    fn a_qd_side_may_end_inside_a_block_or_its_crc() {
        let mut start = Vec::new();
        for block in [
            [SIDE_SIGNATURE, &[0x5A; 41]].concat(),
            vec![0x02, 1],
            [&[0x03][..], &[0; 15]].concat(),
        ] {
            assert_eq!(fds_block_len(&block, &mut None), Some(block.len()));
            start.extend_from_slice(&block);
            start.extend(fds_block_crc(WIRE_START_MARK, &block).to_le_bytes());
        }
        // Behind the header of the one file: how many bytes its data has at most.
        let header = start.len() - 18;
        let room = QD_SIDE_LEN - start.len() - 1;
        for size in room - 40..=room + 2 {
            let mut qd = start.clone();
            qd[header + 13..header + 15]
                .copy_from_slice(&u16::try_from(size).unwrap().to_le_bytes());
            qd.push(0x04);
            qd.resize(QD_SIDE_LEN, 0xC3);
            let disk = parse_fds(&qd).unwrap();
            let side = disk.side(0);
            // The blocks without their CRCs, up to what a side holds.
            assert_eq!(side.len(), FDS_SIDE_LEN, "{size}");
            assert_eq!((side[56], side[58]), (0x02, 0x03), "{size}");
            let whole = size <= room;
            assert_eq!(
                side[74] == 0x04,
                whole,
                "{size}: the block is whole or not there"
            );
            let last = (75 + size).min(FDS_SIDE_LEN) - 1;
            assert_eq!(side[last] == 0xC3, whole, "{size}");
        }
    }

    #[test]
    fn bios_must_be_8k() {
        let disk = parse_fds(&synth_fwnes(1)).unwrap();
        assert!(matches!(
            Fds::new(disk.clone(), &[0u8; 100]),
            Err(RomError::InvalidConfig(_))
        ));
        assert!(Fds::new(disk, &dummy_bios()).is_ok());
    }

    // --- Memory map ---

    #[test]
    fn prg_ram_read_write() {
        let mut fds = make_device(1);
        fds.cpu_write(0x6000, 0x11);
        fds.cpu_write(0xDFFF, 0x22);
        assert_eq!(fds.cpu_read(0x6000), 0x11);
        assert_eq!(fds.cpu_read(0xDFFF), 0x22);
    }

    #[test]
    fn bios_is_read_only() {
        let mut fds = make_device(1);
        assert_eq!(fds.cpu_read(0xE000), 0x00);
        assert_eq!(fds.cpu_read(0xE001), 0x01);
        assert_eq!(fds.cpu_read(0xFFFF), (0x1FFF & 0xFF) as u8);
        // Writes to BIOS are ignored.
        fds.cpu_write(0xE000, 0xFF);
        assert_eq!(fds.cpu_read(0xE000), 0x00);
    }

    #[test]
    fn chr_ram_read_write() {
        let mut fds = make_device(1);
        fds.ppu_write(0x0000, 0x55);
        fds.ppu_write(0x1FFF, 0x66);
        assert_eq!(fds.ppu_read(0x0000), 0x55);
        assert_eq!(fds.ppu_read(0x1FFF), 0x66);
    }

    #[test]
    fn registers_routed_not_open_bus() {
        let fds = make_device(1);
        // What a Twin Famicom drives in $4020-$409F (forum thread 26313): the
        // status, data and sound registers, and nothing else.
        for addr in 0x4020..=0x409F {
            let driven = matches!(addr, 0x4030..=0x4033 | 0x4040..=0x407F | 0x4090..=0x4097);
            assert_eq!(!fds.cpu_read_unmapped(addr), driven, "${addr:04X}");
        }
        // $40A0-$5FFF is unmapped (open bus).
        assert!(fds.cpu_read_unmapped(0x40A0));
        assert!(fds.cpu_read_unmapped(0x5000));
        // $6000+ is always mapped.
        assert!(!fds.cpu_read_unmapped(0x6000));
        assert!(!fds.cpu_read_unmapped(0xE000));
    }

    // --- Timer IRQ ---

    fn enable_disk_io(fds: &mut Fds) {
        fds.cpu_write(0x4023, 0x01);
        // Close the power-on spin-up not-ready window so the transfer-level
        // tests (which assume an instantly-ready drive) need not each tick it
        // out. The window itself is covered by the insert/ready tests.
        fds.insert_not_ready = 0;
    }

    #[test]
    fn timer_fires_at_zero() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        // Reload = 10, enable, no repeat.
        fds.cpu_write(0x4020, 10);
        fds.cpu_write(0x4021, 0);
        fds.cpu_write(0x4022, 0x02); // enable, repeat off
        assert!(!fds.irq_pending());
        // Counter starts at 10; needs 10 cycles to reach 0.
        for _ in 0..9 {
            fds.notify_cpu_cycle();
            assert!(!fds.irq_pending(), "should not fire before reaching 0");
        }
        fds.notify_cpu_cycle();
        assert!(fds.irq_pending(), "timer IRQ must fire when counter hits 0");
    }

    #[test]
    fn timer_disabled_when_disk_io_off() {
        let mut fds = make_device(1);
        // Disk I/O NOT enabled: writing $4022 has no effect.
        fds.cpu_write(0x4020, 2);
        fds.cpu_write(0x4022, 0x02);
        for _ in 0..10 {
            fds.notify_cpu_cycle();
        }
        assert!(
            !fds.irq_pending(),
            "timer must not run with disk I/O disabled"
        );
    }

    #[test]
    fn timer_repeat_reloads() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4020, 3);
        fds.cpu_write(0x4021, 0);
        fds.cpu_write(0x4022, 0x03); // enable + repeat
        for _ in 0..3 {
            fds.notify_cpu_cycle();
        }
        assert!(fds.irq_pending());
        // Ack via $4030 read.
        let _ = fds.cpu_read(0x4030);
        assert!(!fds.irq_pending());
        // Repeat reloaded the counter: fires again after 3 more cycles.
        for _ in 0..3 {
            fds.notify_cpu_cycle();
        }
        assert!(fds.irq_pending(), "repeat flag must reload and re-fire");
    }

    #[test]
    fn timer_no_repeat_stops() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4020, 2);
        fds.cpu_write(0x4022, 0x02); // enable, no repeat
        for _ in 0..2 {
            fds.notify_cpu_cycle();
        }
        assert!(fds.irq_pending());
        let _ = fds.cpu_read(0x4030); // ack
        // No repeat: counter is disabled, no further IRQs.
        for _ in 0..20 {
            fds.notify_cpu_cycle();
        }
        assert!(!fds.irq_pending());
    }

    #[test]
    fn reload_zero_fires_immediately() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4020, 0);
        fds.cpu_write(0x4021, 0);
        fds.cpu_write(0x4022, 0x02); // enable, reload 0
        fds.notify_cpu_cycle();
        assert!(fds.irq_pending(), "reload 0 fires on the next cycle");
    }

    #[test]
    fn read_4030_acks_timer_irq() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4020, 1);
        fds.cpu_write(0x4022, 0x02);
        fds.notify_cpu_cycle();
        assert!(fds.irq_pending());
        let status = fds.cpu_read(0x4030);
        assert_eq!(status & 0x01, 0x01, "timer IRQ bit set in status");
        assert!(!fds.irq_pending(), "$4030 read acks timer IRQ");
        // Reading again shows the flag already cleared.
        assert_eq!(fds.cpu_read(0x4030) & 0x01, 0x00);
    }

    #[test]
    fn write_4022_disable_acks_timer_irq() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4020, 1);
        fds.cpu_write(0x4022, 0x02);
        fds.notify_cpu_cycle();
        assert!(fds.irq_pending());
        fds.cpu_write(0x4022, 0x00); // disable
        assert!(!fds.irq_pending(), "$4022 disable acks timer IRQ");
    }

    #[test]
    fn clear_4023_stops_and_acks() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4020, 1);
        fds.cpu_write(0x4022, 0x02);
        fds.notify_cpu_cycle();
        assert!(fds.irq_pending());
        fds.cpu_write(0x4023, 0x00); // clear disk I/O
        assert!(!fds.irq_pending(), "$4023 clear acks timer IRQ");
        // Timer is stopped: further cycles do nothing.
        fds.notify_cpu_cycle();
        assert!(!fds.irq_pending());
    }

    // --- v3.7.4 wave 3C: DRAM-refresh watchdog (AO-5 / ACC-05) ---
    //
    // Each rule below is pinned from the NESdev Wiki text (Family Computer
    // Disk System § DRAM Refresh Watchdog; User:TakuikaNinja/FDS Registers),
    // and each test was run against a mutant that reverts its rule (listed in
    // the PR body) and caught it.

    /// One CPU cycle as the bus drives it: an access (`$6000` = PRG-RAM,
    /// `$0200` = internal RAM, which never reaches the cartridge), then the
    /// watchdog step at the next cycle boundary.
    fn wd_cycle(fds: &mut Fds, prg_ram: bool) {
        if prg_ram {
            let _ = fds.cpu_read(0x6000);
        }
        fds.notify_cpu_cycle();
    }

    /// Run `n` cycles that all access PRG-RAM (the refresh counter frozen).
    fn wd_prg_cycles(fds: &mut Fds, n: u32) {
        for _ in 0..n {
            wd_cycle(fds, true);
        }
    }

    #[test]
    fn watchdog_reset_values_while_d0_clear() {
        let mut fds = make_device(1);
        // Power-on: $4023 = $00 holds the watchdog in reset.
        assert_eq!((fds.wd_refresh, fds.wd_timer), (0, 4095));
        for _ in 0..10 {
            wd_cycle(&mut fds, false);
        }
        assert_eq!(
            (fds.wd_refresh, fds.wd_timer),
            (0, 4095),
            "D0 = 0 holds both counters at their reset values"
        );
        // Run it, then clear D0 again: back to 0 / 4095 at once.
        fds.cpu_write(0x4023, 0x83);
        for _ in 0..10 {
            wd_cycle(&mut fds, false);
        }
        assert_eq!((fds.wd_refresh, fds.wd_timer), (10, 4085));
        fds.cpu_write(0x4023, 0x82);
        assert_eq!((fds.wd_refresh, fds.wd_timer), (0, 4095));
        wd_cycle(&mut fds, false);
        assert_eq!((fds.wd_refresh, fds.wd_timer), (0, 4095));
    }

    #[test]
    fn watchdog_reloads_3245_on_refresh_overflow() {
        let mut fds = make_device(1);
        fds.cpu_write(0x4023, 0x01);
        // 127 refresh cycles: the 7-bit counter reaches 127, no overflow yet.
        for _ in 0..127 {
            wd_cycle(&mut fds, false);
        }
        assert_eq!((fds.wd_refresh, fds.wd_timer), (127, 4095 - 127));
        // The 128th wraps it to 0 and reloads the timer instead of decrementing.
        wd_cycle(&mut fds, false);
        assert_eq!((fds.wd_refresh, fds.wd_timer), (0, 3245));
        wd_cycle(&mut fds, false);
        assert_eq!((fds.wd_refresh, fds.wd_timer), (1, 3244));
        // A program that keeps leaving PRG-RAM never lets the timer run out.
        fds.cpu_write(0x4023, 0x81);
        for _ in 0..100_000 {
            wd_cycle(&mut fds, false);
        }
        assert!(!fds.wd_irq_flag && !fds.irq_pending());
        assert!(fds.wd_timer >= 3245 - 127);
    }

    #[test]
    fn watchdog_refresh_pauses_on_prg_ram_cycles() {
        let mut fds = make_device(1);
        fds.cpu_write(0x4023, 0x01);
        wd_cycle(&mut fds, false);
        assert_eq!((fds.wd_refresh, fds.wd_timer), (1, 4094));
        // Reads and writes anywhere in $6000-$DFFF pause the refresh counter;
        // the timer still decrements every cycle.
        for addr in [0x6000u16, 0x7FFF, 0x8000, 0xDFFF] {
            let _ = fds.cpu_read(addr);
            fds.notify_cpu_cycle();
            fds.cpu_write(addr, 0x00);
            fds.notify_cpu_cycle();
        }
        assert_eq!((fds.wd_refresh, fds.wd_timer), (1, 4094 - 8));
        // The BIOS ($E000-$FFFF) and the registers are outside PRG-RAM.
        for addr in [0xE000u16, 0xFFFF, 0x4030, 0x4092] {
            let _ = fds.cpu_read(addr);
            fds.notify_cpu_cycle();
        }
        assert_eq!((fds.wd_refresh, fds.wd_timer), (5, 4094 - 12));
        // A side-effect-free peek is not a bus cycle and classifies nothing.
        let _ = fds.cpu_peek(0x6000);
        fds.notify_cpu_cycle();
        assert_eq!(
            fds.wd_refresh, 6,
            "a peek must not pause the refresh counter"
        );
    }

    #[test]
    fn watchdog_irq_on_underflow_with_d7_set() {
        let mut fds = make_device(1);
        fds.cpu_write(0x4023, 0x81);
        // From 4095 the timer reaches 0 after 4095 PRG-RAM-only cycles...
        wd_prg_cycles(&mut fds, 4095);
        assert_eq!(fds.wd_timer, 0);
        assert!(!fds.irq_pending());
        // ...and the next cycle underflows it (0 -> $FFF), raising the IRQ.
        wd_prg_cycles(&mut fds, 1);
        assert_eq!(fds.wd_timer, 0x0FFF);
        assert!(fds.irq_pending(), "underflow with D7 = 1 asserts /IRQ");
        assert_eq!(fds.cpu_read(0x4030) & 0x02, 0x02, "$4030.D1 reports it");
    }

    #[test]
    fn watchdog_d7_gates_the_irq() {
        let mut fds = make_device(1);
        fds.cpu_write(0x4023, 0x01); // D0 = 1, D7 = 0
        wd_prg_cycles(&mut fds, 4096);
        assert_eq!(fds.wd_timer, 0x0FFF, "the timer still underflows");
        assert!(!fds.irq_pending(), "but D7 = 0 raises no IRQ");
        assert_eq!(fds.cpu_read(0x4030) & 0x02, 0, "and $4030.D1 stays clear");
    }

    /// Bring a device to a pending watchdog IRQ (D0 = D7 = 1).
    fn wd_fire(fds: &mut Fds) {
        fds.cpu_write(0x4023, 0x83);
        wd_prg_cycles(fds, 4096);
        assert!(fds.irq_pending() && fds.wd_irq_flag);
    }

    #[test]
    fn watchdog_ack_by_clearing_d7_keeps_the_counters() {
        let mut fds = make_device(1);
        wd_fire(&mut fds);
        wd_cycle(&mut fds, false);
        let counters = (fds.wd_refresh, fds.wd_timer);
        fds.cpu_write(0x4023, 0x03); // D7 -> 0, D0 stays 1
        assert!(!fds.irq_pending(), "clearing D7 acknowledges the IRQ");
        assert_eq!(fds.cpu_read(0x4030) & 0x02, 0);
        assert_eq!(
            (fds.wd_refresh, fds.wd_timer),
            counters,
            "clearing D7 does not touch the watchdog state"
        );
        // And disables further IRQs from this source.
        wd_prg_cycles(&mut fds, 8192);
        assert!(!fds.irq_pending());
    }

    #[test]
    fn watchdog_ack_by_reading_4030() {
        let mut fds = make_device(1);
        wd_fire(&mut fds);
        assert_eq!(fds.cpu_read(0x4030) & 0x02, 0x02);
        assert!(!fds.irq_pending(), "reading $4030 acknowledges it");
        assert!(!fds.wd_irq_flag);
        assert_eq!(
            fds.cpu_read(0x4030) & 0x02,
            0,
            "a second read sees it clear"
        );
        // D7 stays set: the next underflow raises it again.
        wd_prg_cycles(&mut fds, 4096);
        assert!(fds.irq_pending());
    }

    #[test]
    fn watchdog_ack_by_clearing_d0() {
        let mut fds = make_device(1);
        wd_fire(&mut fds);
        wd_cycle(&mut fds, false);
        fds.cpu_write(0x4023, 0x82); // D0 -> 0, D7 stays 1
        assert!(!fds.irq_pending(), "disabling disk I/O acknowledges it");
        assert_eq!(fds.cpu_read(0x4030) & 0x02, 0);
        assert_eq!((fds.wd_refresh, fds.wd_timer), (0, 4095));
        wd_prg_cycles(&mut fds, 8192);
        assert!(!fds.irq_pending(), "and the held watchdog raises nothing");
    }

    #[test]
    fn watchdog_keeps_counting_while_irq_asserted() {
        let mut fds = make_device(1);
        wd_fire(&mut fds);
        // Unacknowledged: both counters keep running.
        for _ in 0..5 {
            wd_cycle(&mut fds, false);
        }
        assert_eq!((fds.wd_refresh, fds.wd_timer), (5, 0x0FFF - 5));
        assert!(fds.wd_irq_flag);
        // The CPU taking the IRQ drops the line; the next underflow (still
        // unacknowledged at $4030) raises it again.
        fds.irq_acknowledge();
        wd_prg_cycles(&mut fds, 0x0FFF - 5);
        assert_eq!(fds.wd_timer, 0);
        assert!(!fds.irq_pending());
        wd_prg_cycles(&mut fds, 1);
        assert!(fds.irq_pending(), "a second underflow re-asserts /IRQ");
    }

    #[test]
    fn watchdog_state_round_trips_and_v4_loads() {
        let mut fds = make_device(1);
        fds.cpu_write(0x4023, 0x83);
        for _ in 0..40 {
            wd_cycle(&mut fds, false);
        }
        let _ = fds.cpu_read(0x6000); // a pending PRG-RAM classification
        let blob = fds.save_state();
        assert_eq!(blob[0], 6);
        let mut other = make_device(1);
        other.load_state(&blob).expect("v6 loads");
        assert_eq!(
            (other.wd_refresh, other.wd_timer, other.wd_irq_enabled),
            (40, 4095 - 40, true)
        );
        assert!(other.wd_prg_ram_access);
        // A v4 blob (no watchdog tail) loads with the counters initialised to
        // their reset values and D7 clear.
        let v4 = legacy_blob(&fds, 4);
        other.load_state(&v4).expect("v4 still loads");
        assert_eq!(
            (other.wd_refresh, other.wd_timer, other.wd_irq_enabled),
            (0, 4095, false)
        );
        // An out-of-range field is refused, not masked, and the refusal
        // happens before anything is written: the device is left untouched.
        let n = legacy_blob(&fds, 5).len();
        for (at, byte, what) in [
            (n - 4, 0x80u8, "refresh $80: 8 bits"),
            (n - 2, 0x10, "timer $1xxx: 13 bits"),
            (n - 1, 0x08, "flags bit 3"),
        ] {
            let mut target = make_device(1);
            target.cpu_write(0x6123, 0x5A);
            let before = target.save_state();
            let mut bad = blob.clone();
            bad[at] = byte;
            assert!(
                matches!(target.load_state(&bad), Err(MapperError::Invalid(_))),
                "{what}"
            );
            assert_eq!(target.save_state(), before, "{what}: device untouched");
        }
    }

    #[test]
    fn watchdog_pending_irq_round_trips() {
        let mut fds = make_device(1);
        wd_fire(&mut fds);
        let blob = fds.save_state();
        let mut other = make_device(1);
        other.load_state(&blob).expect("v5 loads");
        assert!(other.wd_irq_flag && other.irq_pending());
        assert_eq!(other.cpu_read(0x4030) & 0x02, 0x02);
        assert!(!other.irq_pending());
        // A v4 load over a device with a pending watchdog IRQ clears it; the
        // line comes from the blob's own `irq_pending` bit.
        let v4 = legacy_blob(&make_device(1), 4);
        fds.load_state(&v4).expect("v4 loads");
        assert!(!fds.wd_irq_flag && !fds.irq_pending());
    }

    #[test]
    fn watchdog_reload_takes_precedence_over_underflow() {
        let mut fds = make_device(1);
        fds.cpu_write(0x4023, 0x81);
        // Timer at 0 on the same cycle the refresh counter overflows.
        fds.wd_timer = 0;
        fds.wd_refresh = 0x7F;
        wd_cycle(&mut fds, false);
        assert_eq!((fds.wd_refresh, fds.wd_timer), (0, 3245));
        assert!(!fds.irq_pending(), "the reload wins; no underflow");
    }

    #[test]
    fn watchdog_peek_of_4030_acknowledges_nothing() {
        let mut fds = make_device(1);
        wd_fire(&mut fds);
        for _ in 0..3 {
            assert_eq!(fds.cpu_peek(0x4030) & 0x02, 0x02);
        }
        assert!(
            fds.wd_irq_flag && fds.irq_pending(),
            "peeks keep D1 and /IRQ"
        );
        assert_eq!(
            fds.cpu_read(0x4030) & 0x02,
            0x02,
            "the real read still sees it"
        );
        assert!(!fds.irq_pending());
    }

    #[test]
    fn a_4023_write_that_clears_sources_never_raises_the_line() {
        // A timer IRQ still latched after the CPU took it (line dropped):
        // clearing D7, then D0, may only lower /IRQ, never raise it.
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4020, 1);
        fds.cpu_write(0x4022, 0x02);
        fds.notify_cpu_cycle();
        assert!(fds.timer_irq_flag && fds.irq_pending());
        fds.irq_acknowledge();
        fds.cpu_write(0x4023, 0x03); // D7 -> 0, D0 stays 1
        assert!(!fds.irq_pending(), "clearing D7 must not raise the line");
        assert!(fds.timer_irq_flag, "the timer flag is still latched");
    }

    #[test]
    fn truncated_v5_blob_is_wrong_length_and_untouched() {
        let mut fds = make_device(1);
        fds.cpu_write(0x4023, 0x83);
        let blob = fds.save_state();
        let mut target = make_device(1);
        target.cpu_write(0x6123, 0x5A);
        let before = target.save_state();
        // Dropping the last byte would leave arbitrary bytes as the tail.
        let short = &blob[..blob.len() - 1];
        assert!(matches!(
            target.load_state(short),
            Err(MapperError::WrongLength { .. })
        ));
        assert_eq!(target.save_state(), before, "device untouched");
    }

    #[test]
    fn peeks_of_4030_and_4031_acknowledge_nothing() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        // A pending timer IRQ survives a `$4030` peek.
        fds.cpu_write(0x4020, 1);
        fds.cpu_write(0x4022, 0x02);
        fds.notify_cpu_cycle();
        assert_eq!(fds.cpu_peek(0x4030) & 0x01, 0x01);
        assert!(fds.timer_irq_flag && fds.irq_pending());
        // A latched byte-transfer flag survives a `$4031` peek.
        fds.read_data = 0xA5;
        fds.byte_transfer_flag = true;
        assert_eq!(fds.cpu_peek(0x4031), 0xA5);
        assert!(
            fds.byte_transfer_flag,
            "a $4031 peek does not consume the byte"
        );
        assert_eq!(fds.cpu_read(0x4031), 0xA5);
        assert!(!fds.byte_transfer_flag, "the real read does");
    }

    #[test]
    fn watchdog_4023_write_keeping_sources_does_not_reassert() {
        let mut fds = make_device(1);
        wd_fire(&mut fds);
        fds.irq_acknowledge(); // the CPU took the IRQ
        fds.cpu_write(0x4023, 0x83); // D0 and D7 stay set
        assert!(
            !fds.irq_pending(),
            "a non-clearing $4023 write leaves the line alone"
        );
        assert!(fds.wd_irq_flag, "the flag is still pending at $4030.D1");
    }

    #[test]
    fn reload_value_writable_with_disk_io_off() {
        let mut fds = make_device(1);
        // $4020/$4021 are NOT gated on $4023.0 per nesdev.
        fds.cpu_write(0x4020, 0x34);
        fds.cpu_write(0x4021, 0x12);
        // Now enable disk I/O and the timer; the reload should be $1234.
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4022, 0x02);
        // Counter was loaded with $1234; verify via debug_info.
        let info = fds.debug_info();
        let counter = info
            .irq_state
            .iter()
            .find(|(k, _)| k == "counter")
            .map(|(_, v)| v.clone())
            .unwrap();
        assert_eq!(counter, "0x1234");
    }

    // --- Registers ---

    #[test]
    fn control_sets_mirroring() {
        // $4025 bit 3 = nametable arrangement. Corrected to match the nesdev
        // FDS register table + real-BIOS boot behaviour: bit 3 = 0 is the
        // "Horizontal arrangement" the wiki names, which is VERTICAL mirroring in
        // this codebase's enum ($2000 aliases $2800), and bit 3 = 1 is the
        // "Vertical arrangement" == HORIZONTAL mirroring ($2000 and $2800 are
        // distinct banks). The old assertions had these swapped, which made the
        // BIOS licence-screen clear of $2000 wipe the $2800 approval tilemap and
        // fail every real-BIOS boot ("DISK TROUBLE ERR.20").
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        // bit 3 = 0 -> Vertical mirroring ("Horizontal arrangement").
        fds.cpu_write(0x4025, 0b0010_0110); // motor stop, no transfer reset, read
        assert_eq!(fds.current_mirroring(), Mirroring::Vertical);
        // bit 3 = 1 -> Horizontal mirroring ("Vertical arrangement").
        fds.cpu_write(0x4025, 0b0010_1110);
        assert_eq!(fds.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn drive_status_4032() {
        let mut fds = make_device(1);
        // Disk inserted, motor off -> not-ready set; default disk is writable.
        let v = fds.cpu_read(0x4032);
        assert_eq!(v & 0x01, 0x00, "disk inserted -> bit 0 clear");
        assert_eq!(v & 0x04, 0x00, "stage-2b disks are writable by default");
        // Mark read-only -> write-protect bit set.
        fds.set_disk_write_protected(true);
        assert_eq!(fds.cpu_read(0x4032) & 0x04, 0x04, "write-protect reflected");
        fds.set_disk_write_protected(false);
        // Start the motor + read mode + transfer: ready clears.
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4025, 0b1110_0100); // motor on, no reset, read, IRQ-on-xfer
        settle_drive(&mut fds); // run out the motor spin-up window
        let v = fds.cpu_read(0x4032);
        assert_eq!(v & 0x02, 0x00, "motor on + spun-up -> ready");
    }

    #[test]
    fn ext_4033_battery_bit() {
        let mut fds = make_device(1);
        assert_eq!(fds.cpu_read(0x4033) & 0x80, 0x80, "battery good with disk");
    }

    // --- Disk read ---

    #[test]
    fn disk_read_consumes_bytes_in_order() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        // reset off (bit0=0), motor on (bit1=0), read (bit2=1).
        fds.cpu_write(0x4025, 0b0110_0100);
        settle_drive(&mut fds);
        // The controller bit-shifts past the synthesized lead-in gap + $80 start
        // mark in hardware, so the first delivered byte is the block's first
        // byte (the disk-info block code $01), then the raw block bytes stream in
        // order — exactly what the BIOS load routine expects.
        let side: Vec<u8> = fds.disk.side(0)[..4].to_vec();
        for (i, expected) in side.iter().enumerate() {
            for _ in 0..DISK_BYTE_CYCLES {
                fds.notify_cpu_cycle();
            }
            assert_eq!(fds.cpu_read(0x4030) & 0x80, 0x80, "byte-transfer flag set");
            assert_eq!(
                fds.cpu_read(0x4031),
                *expected,
                "wire block byte {i} in order"
            );
        }
    }

    #[test]
    fn disk_read_irq_on_transfer() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        // motor on, read, IRQ-on-transfer (bit7).
        fds.cpu_write(0x4025, 0b1110_0100);
        settle_drive(&mut fds);
        for _ in 0..DISK_BYTE_CYCLES {
            fds.notify_cpu_cycle();
        }
        assert!(fds.irq_pending(), "byte-transfer raises IRQ when bit7 set");
        // Reading $4031 acks the disk IRQ.
        let _ = fds.cpu_read(0x4031);
        assert!(!fds.irq_pending());
    }

    #[test]
    fn transfer_reset_rearms_gap_skip() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4025, 0b0110_0100); // start reading
        settle_drive(&mut fds);
        for _ in 0..(DISK_BYTE_CYCLES * 3) {
            fds.notify_cpu_cycle();
        }
        assert!(fds.head > 0);
        // Asserting transfer reset (bit 0) re-arms the read gap-skip and resets
        // the byte-transfer timing, but does NOT rewind the head — the head
        // tracks the physical disk rotation (it only returns to the start at the
        // inner track / end of head). The BIOS toggles reset between blocks to
        // re-sync to each block's start mark while the head keeps advancing.
        let head_before = fds.head;
        fds.cpu_write(0x4025, 0b0110_0101); // CRC + read + reset asserted
        assert_eq!(
            fds.head, head_before,
            "transfer reset does not rewind the head"
        );
        assert!(fds.read_skipping_gap, "transfer reset re-arms the gap-skip");
    }

    // --- Save state ---

    #[test]
    fn save_state_round_trip() {
        let mut fds = make_device(2);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x6000, 0xAB);
        fds.cpu_write(0x7FFF, 0xCD);
        fds.ppu_write(0x0100, 0xEF);
        fds.cpu_write(0x4020, 0x99);
        fds.cpu_write(0x4021, 0x01);
        fds.cpu_write(0x4022, 0x03);
        fds.cpu_write(0x4025, 0b1110_0100); // motor + read + irq-on-xfer
        settle_drive(&mut fds);
        for _ in 0..(DISK_BYTE_CYCLES + 5) {
            fds.notify_cpu_cycle();
        }
        let blob = fds.save_state();

        // Restore into a fresh device with the same disk + BIOS.
        let mut fresh = make_device(2);
        fresh.load_state(&blob).unwrap();
        // `cpu_peek`, not `cpu_read`: a read is a PRG-RAM bus cycle that the
        // watchdog records (v3.7.4), which would change the re-serialized blob.
        assert_eq!(fresh.cpu_peek(0x6000), 0xAB);
        assert_eq!(fresh.cpu_peek(0x7FFF), 0xCD);
        assert_eq!(fresh.ppu_read(0x0100), 0xEF);
        assert_eq!(fresh.timer_reload, fds.timer_reload);
        assert_eq!(fresh.timer_counter, fds.timer_counter);
        assert_eq!(fresh.head, fds.head);
        assert_eq!(fresh.control, fds.control);
        assert_eq!(fresh.current_mirroring(), fds.current_mirroring());
        // Re-serialize: byte-identical.
        assert_eq!(fresh.save_state(), blob);
    }

    #[test]
    fn load_state_rejects_truncated() {
        let mut fds = make_device(1);
        assert!(matches!(
            fds.load_state(&[FDS_SAVE_VERSION, 0, 0]),
            Err(MapperError::WrongLength { .. })
        ));
    }

    /// Core audit v2.9.2 AUD-01. The v3/v4 disk tail declares its own side
    /// count as a `u32`, and the loader sizes the tail as `sides * FDS_SIDE_LEN`.
    ///
    /// On a 64-bit host that product cannot overflow (`u32::MAX * 65500` is
    /// about 2.8e14), so a hostile count only makes the expected length absurd
    /// and the exact-length check rejects it. On a 32-bit target (`wasm32`,
    /// `armv7`, `i686` -- all shipped: the web build, Android, the libretro
    /// buildbot) `usize` is 32 bits and the product wraps. `65500 = 4 * 16375`,
    /// so a count of `2^30` wraps the side region to exactly zero bytes: a blob
    /// carrying NO side data then passes the length check, the restore loop
    /// copies `min(2^30, local_sides)` sides out of it, and the first copy
    /// slices past the end of the blob -- a panic in every build profile (in
    /// a `dev` build the multiplication's overflow check panics first). A save
    /// state is untrusted input: a file on disk, or a netplay peer's state.
    ///
    /// Red on `i686` before the fix; green on 64-bit either way, which is the
    /// point of recording it -- the host test suite could not see this.
    #[test]
    fn load_state_rejects_a_side_count_whose_length_wraps_on_32_bit() {
        let mut fds = make_device(2);
        let blob = fds.save_state();
        assert_eq!(blob[0], 6, "fixture assumes the v6 layout");
        let base = 1 + fds.prg_ram.len() + fds.chr_ram.len() + 4 + 4 + 2 + 2 + 4 + 4 + 2;
        let sides_at = base + FdsAudio::TAIL_LEN;
        // Everything after the side data: inserted(4) + insert_not_ready(4) +
        // disk_flags(1) and the v4, v5 and v6 tails.
        let trailer = blob.len() - (sides_at + 4 + 2 * FDS_SIDE_LEN);
        for hostile in [1u32 << 30, (1u32 << 30) + 1, 3u32 << 30, u32::MAX] {
            let mut crafted = blob[..sides_at].to_vec();
            crafted.extend_from_slice(&hostile.to_le_bytes());
            crafted.extend_from_slice(&blob[blob.len() - trailer..]);
            assert!(
                fds.load_state(&crafted).is_err(),
                "side count {hostile:#x} with no side data must be rejected"
            );
        }
        // The legitimate blob still loads after all that.
        fds.load_state(&blob).expect("the genuine blob still loads");
    }

    #[test]
    fn load_state_rejects_bad_version() {
        let mut fds = make_device(1);
        let mut blob = fds.save_state();
        blob[0] = 0xFF;
        assert!(matches!(
            fds.load_state(&blob),
            Err(MapperError::UnsupportedVersion(0xFF))
        ));
    }

    // --- FDS audio ($4040-$4097) ---

    /// Enable disk + sound I/O ($4023 = 0b11) so the sound registers function.
    fn enable_sound_io(fds: &mut Fds) {
        fds.cpu_write(0x4023, 0x03);
    }

    #[test]
    fn sound_io_gates_register_writes() {
        let mut fds = make_device(1);
        // Sound disabled: the volume is forced to 0.
        fds.cpu_write(0x4080, 0x9F); // direct gain 0x1F, would-be
        assert_eq!(fds.audio.vol_gain, 0, "no effect with sound I/O off");
        enable_sound_io(&mut fds);
        fds.cpu_write(0x4080, 0x9F); // M=1 (direct), gain = 0x1F
        assert_eq!(
            fds.audio.vol_gain, 0x1F,
            "direct gain set with sound I/O on"
        );
        // Disabled again, the other registers still take writes ("wavetable RAM
        // writes go through just fine while $4023.D1 = 0", thread 26313).
        fds.cpu_write(0x4023, 0x81);
        fds.cpu_write(0x4089, 0x82);
        fds.cpu_write(0x4041, 0x2A);
        fds.cpu_write(0x4082, 0x55);
        fds.cpu_write(0x4084, 0x8F);
        fds.cpu_write(0x4086, 0x66);
        fds.cpu_write(0x408A, 0x77);
        let a = &fds.audio;
        assert_eq!((a.wavetable[1], a.master_volume), (0x2A, 2));
        assert_eq!((a.wave_pitch, a.mod_gain), (0x55, 0x0F));
        assert_eq!((a.mod_pitch, a.env_speed_mult), (0x66, 0x77));
    }

    #[test]
    fn wavetable_write_gating() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        // $4089 bit 7 set -> wave RAM is writable + channel held.
        fds.cpu_write(0x4089, 0x80);
        fds.cpu_write(0x4040, 0x3F);
        fds.cpu_write(0x4041, 0x2A);
        assert_eq!(fds.audio.wavetable[0], 0x3F);
        assert_eq!(fds.audio.wavetable[1], 0x2A);
        // While write-enabled, reads return the RAM byte.
        assert_eq!(fds.cpu_read(0x4040), 0x40 | 0x3F);
        // Disable write-enable; further $4040 writes are ignored.
        fds.cpu_write(0x4089, 0x00);
        fds.cpu_write(0x4040, 0x11);
        assert_eq!(fds.audio.wavetable[0], 0x3F, "RAM write-protected");
        // Wave-RAM read while protected returns the current output latch.
        fds.audio.wave_out_latch = 0x07;
        assert_eq!(fds.cpu_read(0x4040), 0x40 | 0x07);
        assert_eq!(fds.cpu_peek(0x4040), 0x40 | 0x07);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn wave_accumulator_steps_table_index() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        // Fill wavetable with index-keyed values while write-enabled.
        fds.cpu_write(0x4089, 0x80);
        for i in 0..64u16 {
            fds.cpu_write(0x4040 + i, (i as u8) & 0x3F);
        }
        fds.cpu_write(0x4089, 0x00); // disable write -> channel runs.
        // Mod gain 0 (direct) -> unmodulated pitch add = P * 64 per wave tick.
        fds.cpu_write(0x4084, 0x80); // mod env disabled, gain 0
        fds.cpu_write(0x4085, 0x00); // mod counter 0
        // Wave pitch P = 0x400 (1024) -> add 1024*64 = 65536 per 16-cycle tick.
        fds.cpu_write(0x4082, 0x00);
        fds.cpu_write(0x4083, 0x04); // hi nibble 4 -> P = 0x400, not halted
        // After 4 wave ticks (64 CPU cycles), acc = 4*65536 = 2^18 -> index 1.
        for _ in 0..64 {
            fds.notify_cpu_cycle();
        }
        assert_eq!(fds.audio.wave_acc, 262_144);
        assert_eq!(fds.audio.wave_out_latch, 1, "index 1 -> wavetable[1] == 1");
        // $4096 reads the held wave value (bits 7-6 read as 01).
        assert_eq!(fds.cpu_read(0x4096), 0x40 | 1);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn wave_halt_resets_accumulator_and_holds_4040() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.cpu_write(0x4089, 0x80);
        fds.cpu_write(0x4040, 0x21); // wavetable[0]
        fds.cpu_write(0x4089, 0x00);
        // Run a bit, then halt via $4083 bit 7.
        fds.cpu_write(0x4082, 0x00);
        fds.cpu_write(0x4083, 0x04);
        for _ in 0..32 {
            fds.notify_cpu_cycle();
        }
        assert!(fds.audio.wave_acc > 0);
        fds.cpu_write(0x4083, 0x84); // halt (bit 7), keep freq hi = 4
        assert_eq!(fds.audio.wave_acc, 0, "halt resets the wave accumulator");
        // While halted, the wave unit holds the $4040 value.
        fds.notify_cpu_cycle();
        // Drive a full prescaler tick so clock_wave runs once.
        for _ in 0..16 {
            fds.notify_cpu_cycle();
        }
        assert_eq!(fds.audio.wave_out_latch, 0x21);
    }

    #[test]
    fn volume_envelope_direct_mode() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        // M=1 (disabled/direct), gain bits = 0x20 (32).
        fds.cpu_write(0x4080, 0x80 | 0x20);
        assert_eq!(fds.audio.vol_gain, 32);
        // $4090 reads back the gain with bits 7-6 = 01.
        assert_eq!(fds.cpu_read(0x4090), 0x40 | 32);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn volume_envelope_auto_increase() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        // Master env speed small so the period is short and deterministic.
        // $408A = 0 disables envelopes, so use 0 multiplier+1 via $408A=0?
        // Period c = 8 * (e+1) * (m+1); pick e=0, m=0 -> c = 8.
        fds.cpu_write(0x408A, 0x00); // m = 0 -> wait: 0 disables. Use m via... set below.
        // m must be non-zero to enable; use $408A = 1 -> m=1, c = 8*1*2 = 16.
        fds.cpu_write(0x408A, 0x01);
        // Volume envelope ON (M=0), direction increase (D=1), speed e=0.
        fds.cpu_write(0x4080, 0x40);
        assert_eq!(fds.audio.vol_gain, 0, "starts at 0");
        // c = 8 * (0+1) * (1+1) = 16 CPU cycles per envelope tick.
        // The $4080 write reset the timer to 16; one tick after 16 cycles.
        for _ in 0..16 {
            fds.notify_cpu_cycle();
        }
        assert_eq!(fds.audio.vol_gain, 1, "auto-increase ticks gain up by 1");
        for _ in 0..16 {
            fds.notify_cpu_cycle();
        }
        assert_eq!(fds.audio.vol_gain, 2);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn volume_envelope_caps_at_32_on_increase() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.cpu_write(0x408A, 0x01);
        fds.cpu_write(0x4080, 0x40); // ON, increase, speed 0
        // Drive many ticks; gain must saturate at 32.
        for _ in 0..(16 * 64) {
            fds.notify_cpu_cycle();
        }
        assert_eq!(fds.audio.vol_gain, 32, "auto-increase clamps at 32");
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn mod_table_push_and_counter_step() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        // Mod unit halted ($4087 bit 7) so $4088 pushes table entries.
        fds.cpu_write(0x4087, 0x80);
        // Push 32 entries: entry value 1 (=> +1 step) everywhere.
        for _ in 0..32 {
            fds.cpu_write(0x4088, 0x01);
        }
        assert!(fds.audio.mod_table.iter().all(|&e| e == 1));
        // Writing 32 entries wraps the write position back to start.
        assert_eq!(fds.audio.mod_write_pos, 0);
        // Direct-test the 3-bit step decode against the nesdev table.
        fds.audio.mod_counter = 0;
        fds.audio.step_mod_counter(3); // +4
        assert_eq!(fds.audio.mod_counter, 4);
        fds.audio.step_mod_counter(5); // -4
        assert_eq!(fds.audio.mod_counter, 0);
        fds.audio.step_mod_counter(4); // reset
        assert_eq!(fds.audio.mod_counter, 0);
        fds.audio.step_mod_counter(7); // -1
        assert_eq!(fds.audio.mod_counter, -1);
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn master_volumes_are_exact_ratios() {
        // 2/2, 2/3, 2/4 and 2/5 of the level, to the unit of the output scale:
        // every table value and gain keeps a level of its own. Before v3.7.6
        // the level was rounded down to a whole DAC step first, so a quiet wave
        // lost steps (62 and 61 at gain 1 and 2/5 were both 24).
        let mut a = FdsAudio::default();
        for gain in 0..=32u8 {
            for sample in 0..64u8 {
                let dac = (i32::from(sample) - 32) * i32::from(gain);
                for (select, thirtieths) in [(0u8, 30), (1, 20), (2, 15), (3, 12)] {
                    (a.vol_out, a.wave_out_latch, a.master_volume) = (gain, sample, select);
                    let unit = FDS_MIX_SCALE_DEN * 30;
                    let error = i32::from(a.output()) * unit - dac * thirtieths * FDS_MIX_SCALE_NUM;
                    assert!(error.abs() < unit, "{sample} at {gain}, {select}");
                }
            }
        }
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    #[allow(clippy::field_reassign_with_default)]
    fn mod_pitch_bias_formula() {
        // Worked values from the nesdev FDS_audio "Modulation unit" pseudo-code.
        let mut a = FdsAudio::default();
        // counter = 0, gain = 0: temp=0 -> +0x400 -> >>4 = 0x40 -> *pitch.
        a.mod_counter = 0;
        a.mod_gain = 0;
        a.wave_pitch = 0x100;
        // temp = 0x40 (64); wave_pitch = 0x100 * 64 = 0x4000.
        assert_eq!(a.modulated_pitch(), 0x4000);
        // counter = 1, gain = 16: temp = 16 = 0x10. (0x10 & 0x0F)==0 -> no round.
        // temp += 0x400 = 0x410; >>4 = 0x41; & 0xFF = 0x41 (65).
        // wave_pitch = 0x100 * 0x41 = 0x4100.
        a.mod_counter = 1;
        a.mod_gain = 16;
        assert_eq!(a.modulated_pitch(), 0x100 * 0x41);
        // counter = 1, gain = 1: temp = 1. (1 & 0x0F)!=0 && !(1 & 0x800) -> +0x20
        // temp = 0x21; +0x400 = 0x421; >>4 = 0x42; *pitch.
        a.mod_counter = 1;
        a.mod_gain = 1;
        assert_eq!(a.modulated_pitch(), 0x100 * 0x42);
        // Negative counter: counter = -1, gain = 16 -> temp = -16 = 0xFFFFFFF0.
        // (temp & 0x0F)==0 so no rounding; temp += 0x400 -> 0x3F0; >>4 = 0x3F.
        a.mod_counter = -1;
        a.mod_gain = 16;
        assert_eq!(a.modulated_pitch(), 0x100 * 0x3F);
    }

    #[test]
    #[cfg(feature = "mapper-audio")]
    fn master_volume_scaling() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        // Direct full gain (32), full master (0 -> 2/2).
        fds.cpu_write(0x4080, 0x80 | 0x20);
        fds.cpu_write(0x4089, 0x00); // master volume = 0 (full)
        fds.notify_cpu_cycle(); // the gain is latched at wave position 0
        // Force a known wave sample at the output.
        fds.audio.wave_out_latch = 63;
        let full = fds.mix_audio();
        // master volume = 3 (2/5) should be quieter than full (2/2).
        fds.cpu_write(0x4089, 0x03);
        let quiet = fds.mix_audio();
        assert!(
            quiet.unsigned_abs() < full.unsigned_abs(),
            "master volume 2/5 ({quiet}) is quieter than full ({full})"
        );
        // Centered output is positive for a top-of-range sample (63 > midpoint).
        assert!(full > 0);
        // A mid sample (32) sits near the DC midpoint -> near-zero output.
        fds.cpu_write(0x4089, 0x00);
        fds.audio.wave_out_latch = 32;
        assert_eq!(fds.mix_audio(), 0, "sample 32 is the centered midpoint");
    }

    #[test]
    fn mod_counter_read_4097() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.cpu_write(0x4085, 0x7F); // -1 (sign-extended 7-bit)
        assert_eq!(fds.audio.mod_counter, -1);
        // $4097 reads the 7-bit counter in bits 6-0; bit 7 reads 0.
        assert_eq!(fds.cpu_read(0x4097), 0x7F);
        fds.cpu_write(0x4085, 0x10); // +16
        assert_eq!(fds.audio.mod_counter, 16);
        assert_eq!(fds.cpu_read(0x4097), 0x10);
    }

    #[test]
    fn audio_save_state_round_trip() {
        let mut fds = make_device(2);
        enable_sound_io(&mut fds);
        // Exercise the full audio surface.
        fds.cpu_write(0x4089, 0x80);
        for i in 0..64u16 {
            fds.cpu_write(0x4040 + i, ((i * 3) as u8) & 0x3F);
        }
        fds.cpu_write(0x4089, 0x01); // write-disable + master volume 1
        fds.cpu_write(0x4080, 0x80 | 0x18); // direct gain 0x18
        fds.cpu_write(0x4082, 0x34);
        fds.cpu_write(0x4083, 0x05);
        fds.cpu_write(0x4087, 0x80); // halt mod -> table writable
        for k in 0..32 {
            fds.cpu_write(0x4088, (k & 0x07) as u8);
        }
        fds.cpu_write(0x4086, 0x21);
        fds.cpu_write(0x4084, 0x80 | 0x07); // direct mod gain 7
        fds.cpu_write(0x4085, 0x05);
        fds.cpu_write(0x408A, 0x40);
        for _ in 0..100 {
            fds.notify_cpu_cycle();
        }
        let blob = fds.save_state();
        assert_eq!(blob[0], 6, "FDS save version is 6 (v3.7.6 wire tail)");

        let mut fresh = make_device(2);
        fresh.load_state(&blob).unwrap();
        assert_eq!(fresh.audio.wavetable, fds.audio.wavetable);
        assert_eq!(fresh.audio.mod_table, fds.audio.mod_table);
        assert_eq!(fresh.audio.wave_acc, fds.audio.wave_acc);
        assert_eq!(fresh.audio.mod_acc, fds.audio.mod_acc);
        assert_eq!(fresh.audio.wave_pitch, fds.audio.wave_pitch);
        assert_eq!(fresh.audio.mod_pitch, fds.audio.mod_pitch);
        assert_eq!(fresh.audio.vol_gain, fds.audio.vol_gain);
        assert_eq!(fresh.audio.mod_gain, fds.audio.mod_gain);
        assert_eq!(fresh.audio.master_volume, fds.audio.master_volume);
        assert_eq!(fresh.audio.env_speed_mult, fds.audio.env_speed_mult);
        assert_eq!(fresh.audio.cycle_prescaler, fds.audio.cycle_prescaler);
        // Re-serialize: byte-identical.
        assert_eq!(fresh.save_state(), blob);
    }

    /// v2.9.0 re-audit NC-07: the audio `cycle_prescaler` is bounded on
    /// restore. It counts CPU cycles 0..=15 between wave/modulation clocks,
    /// and `clock` does `+= 1` then compares `>= 16`; restored raw, `0xFF`
    /// overflowed that add on the next cycle (a panic under overflow checks,
    /// which the re-audit's `fdsprobe` hit at state offset 41,108) and any
    /// value 16..=254 delayed one clock by up to 240 cycles in release.
    /// Checked through the whole device's `load_state`, at the byte's real
    /// position: `TAIL_LEN - 3` in the audio tail (two flag bytes follow).
    #[test]
    fn a_restored_audio_prescaler_outside_0_to_15_is_rejected() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        // A distinctive wavetable, so the audio tail can be found in the blob.
        fds.cpu_write(0x4089, 0x80);
        for i in 0..64u16 {
            fds.cpu_write(0x4040 + i, ((i * 5 + 7) as u8) & 0x3F);
        }
        fds.cpu_write(0x4089, 0x00);
        let blob = fds.save_state();
        let mut tail = Vec::new();
        fds.audio.write_tail(&mut tail);
        let hits: Vec<usize> = (0..=blob.len() - tail.len())
            .filter(|&o| blob[o..o + tail.len()] == tail[..])
            .collect();
        assert_eq!(hits.len(), 1, "the audio tail must occur once: {hits:?}");
        let at = hits[0] + FdsAudio::TAIL_LEN - 3;
        assert_eq!(
            blob[at], fds.audio.cycle_prescaler,
            "fixture: prescaler offset"
        );

        for value in [16u8, 0x80, 0xFF] {
            let mut bad = blob.clone();
            bad[at] = value;
            bad[1] ^= 0xFF; // PRG-RAM, which the state restores first
            let mut fresh = make_device(1);
            let before = fresh.save_state();
            assert!(
                matches!(fresh.load_state(&bad), Err(MapperError::Invalid(_))),
                "prescaler {value:#04x} must be rejected"
            );
            assert!(
                fresh.save_state() == before,
                "{value:#04x}: refused untouched"
            );
        }
        for value in 0..16u8 {
            let mut ok = blob.clone();
            ok[at] = value;
            let mut fresh = make_device(1);
            fresh.load_state(&ok).unwrap();
            for _ in 0..64 {
                fresh.notify_cpu_cycle();
            }
        }
    }

    #[test]
    #[cfg(not(feature = "mapper-audio"))]
    fn mix_audio_silent_without_feature() {
        // With `mapper-audio` off, the FDS device must be silent regardless of
        // any sound-register programming (byte-identical floor unchanged).
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.cpu_write(0x4089, 0x80);
        for i in 0..64u16 {
            fds.cpu_write(0x4040 + i, (i as u8) & 0x3F);
        }
        fds.cpu_write(0x4089, 0x00);
        fds.cpu_write(0x4080, 0x80 | 0x20); // full direct gain
        fds.cpu_write(0x4082, 0xFF);
        fds.cpu_write(0x4083, 0x0F);
        for _ in 0..1000 {
            fds.notify_cpu_cycle();
        }
        // Goes through the trait default (returns 0) since `mix_audio` is gated.
        assert_eq!(Mapper::mix_audio(&mut fds), 0);
    }

    /// v2.9.8 (ADR 0042): v1 (no audio tail), v2 (no disk tail) and v3 (no
    /// head-seek tail) used to load with those parts at their defaults and are
    /// refused now. v4 (no watchdog tail) still loads since v3.7.4 (see
    /// `watchdog_state_round_trips_and_v4_loads`).
    #[test]
    fn pre_v4_blobs_are_refused() {
        let mut fds = make_device(1);
        let blob = fds.save_state();
        let disk_tail = 4 + FDS_SIDE_LEN + 4 + 4 + 1;
        let v4 = legacy_blob(&fds, 4);
        let mut v3 = v4[..v4.len() - FDS_V4_TAIL_LEN].to_vec();
        v3[0] = 3;
        let mut v2 = v3[..v3.len() - disk_tail].to_vec();
        v2[0] = 2;
        let mut v1 = v2[..v2.len() - FdsAudio::TAIL_LEN].to_vec();
        v1[0] = 1;
        for (v, old) in [(1u8, &v1), (2, &v2), (3, &v3)] {
            assert!(matches!(
                fds.load_state(old),
                Err(MapperError::UnsupportedVersion(got)) if got == v
            ));
        }
        fds.load_state(&blob).expect("the current blob loads");
    }

    // --- Stage 2b: disk write path / eject-insert / persistence ---

    /// Drive the device into write mode and store `bytes` over consecutive
    /// byte-transfer ticks (one byte per `$4024` write + `DISK_BYTE_CYCLES`).
    fn write_bytes(fds: &mut Fds, bytes: &[u8]) {
        // reset off (bit0=0), motor on (bit1=0), WRITE mode (bit2=0), CRC
        // enable (bit6=1) + bit5 (required for the byte-transfer flag).
        fds.cpu_write(0x4025, 0b0110_0000);
        // Clear the motor-on spin-up not-ready window so the transfer engine is
        // active immediately (the spin-up handshake is covered by its own tests).
        fds.insert_not_ready = 0;
        fds.update_transfer_state();
        for &b in bytes {
            fds.cpu_write(0x4024, b); // load the next write byte
            for _ in 0..DISK_BYTE_CYCLES {
                fds.notify_cpu_cycle();
            }
        }
    }

    /// Wire offset of the first block's payload byte for a side whose first
    /// block is preceded only by the lead-in gap + start mark (the synth disks
    /// here always open with the disk-info block).
    const FIRST_BLOCK_WIRE_PAYLOAD: usize = WIRE_LEAD_IN_GAP + 1;

    /// Park the head directly at a wire offset (bypassing the read cadence) so a
    /// write/read test lands inside a block payload region. `head` is a wire
    /// offset since the v2.6.0 wire-format synthesis.
    fn seek_head(fds: &mut Fds, wire_off: usize) {
        fds.head = wire_off;
    }

    /// Close the motor-on spin-up not-ready window and re-evaluate the transfer
    /// state, so a transfer-level test runs immediately after a motor-on `$4025`
    /// write (the spin-up handshake itself is covered by the ready/insert tests).
    fn settle_drive(fds: &mut Fds) {
        fds.insert_not_ready = 0;
        fds.update_transfer_state();
    }

    #[test]
    fn write_mode_round_trips_through_read() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        // Park the head inside the disk-info block payload, after its code.
        seek_head(&mut fds, FIRST_BLOCK_WIRE_PAYLOAD + 1);
        let payload = [0x11u8, 0x22, 0x33, 0x44, 0x55];
        write_bytes(&mut fds, &payload);
        // Read them back in order through the wire image.
        seek_head(&mut fds, FIRST_BLOCK_WIRE_PAYLOAD + 1);
        fds.cpu_write(0x4025, 0b0110_0100); // motor on, read mode
        assert_eq!(read_bytes(&mut fds, 5), payload, "read back");
        // The block has no CRC of its own now, so the raw side keeps the old one.
        let before = fds.disk.side(0).to_vec();
        fds.cpu_write(0x4025, 0x26);
        assert_eq!(fds.disk.side(0), &before[..]);
    }

    #[test]
    fn write_sets_and_clears_dirty_flag() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        assert!(!fds.disk_is_dirty(), "clean at construction");
        write_bytes(&mut fds, &[0xAB]);
        assert!(fds.disk_is_dirty(), "a write marks the image dirty");
        fds.clear_disk_dirty();
        assert!(!fds.disk_is_dirty(), "clear_disk_dirty resets it");
    }

    #[test]
    fn disk_image_bytes_reflect_writes() {
        let mut fds = make_device(1);
        // Past the 16-byte signature; the write is over, the motor still on.
        rewrite_info(&mut fds, 16, &[0xDE, 0xAD, 0xBE, 0xEF]);
        let bytes = fds.disk_image_bytes();
        assert_eq!(bytes.len(), FDS_SIDE_LEN, "single side re-serialized");
        assert_eq!(&bytes[16..20], &[0xDE, 0xAD, 0xBE, 0xEF]);
        // The disk-info signature is intact, so the image re-parses to an equal
        // disk that reflects the writes.
        let reparsed = parse_fds(&bytes).unwrap();
        assert_eq!(&reparsed.side(0)[16..20], &[0xDE, 0xAD, 0xBE, 0xEF]);
    }

    #[test]
    fn write_protected_disk_does_not_modify_medium() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.set_disk_write_protected(true);
        let before: Vec<u8> = fds.disk.side(0)[..4].to_vec();
        write_bytes(&mut fds, &[0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!(&fds.disk.side(0)[..4], &before[..], "medium unchanged");
        assert!(!fds.disk_is_dirty(), "write-protected write is not dirty");
        // Nor past the last block, where a writable disk's wire grows; the head
        // reaches the end of the wire instead.
        let wire = fds.wire.clone();
        seek_head(&mut fds, wire.len() - 1);
        write_bytes(&mut fds, &[0xFF]);
        assert_eq!(fds.cpu_read(0x4030) & 0x40, 0);
        write_bytes(&mut fds, &[0xFF]);
        assert_eq!(fds.cpu_read(0x4030) & 0x40, 0x40, "the end of the disk");
        assert!(fds.wire == wire && !fds.wire_edited && fds.block_write == BlockWrite::Closed);
        // $4032 bit 2 reflects the protect flag.
        assert_eq!(fds.cpu_read(0x4032) & 0x04, 0x04);
    }

    #[test]
    fn eject_sets_not_inserted_and_reads_not_ready() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.set_disk_side(None); // eject
        assert_eq!(fds.inserted_disk_side(), None);
        let v = fds.cpu_read(0x4032);
        assert_eq!(v & 0x01, 0x01, "ejected -> disk-not-inserted bit set");
        assert_eq!(v & 0x02, 0x02, "ejected -> not-ready bit set");
        // A read transfer started while ejected delivers no real disk bytes.
        fds.cpu_write(0x4025, 0b0110_0100); // motor on, read
        for _ in 0..DISK_BYTE_CYCLES {
            fds.notify_cpu_cycle();
        }
        // The transfer is Idle (no insert), so no byte-transfer flag set.
        assert_eq!(
            fds.cpu_read(0x4030) & 0x80,
            0x00,
            "no transfer while ejected"
        );
    }

    #[test]
    fn insert_side_reads_from_that_side() {
        let mut fds = make_device(2);
        enable_disk_io(&mut fds);
        // Insert side 1 (its data byte at offset 16 is 1, per synth_fwnes).
        fds.set_disk_side(Some(1));
        assert_eq!(fds.inserted_disk_side(), Some(1));
        // Wait out the post-insert not-ready window before reading.
        for _ in 0..INSERT_NOT_READY_CYCLES {
            fds.notify_cpu_cycle();
        }
        assert_eq!(
            fds.cpu_read(0x4032) & 0x02,
            0x02,
            "motor off -> still not ready"
        );
        fds.cpu_write(0x4025, 0b0110_0100); // motor on, read mode
        settle_drive(&mut fds); // run out the motor spin-up window
        // Park at side 1's first block payload (past the lead-in gap + $80
        // mark); the first block byte is 0x01 (the disk-info block code).
        seek_head(&mut fds, FIRST_BLOCK_WIRE_PAYLOAD);
        for _ in 0..DISK_BYTE_CYCLES {
            fds.notify_cpu_cycle();
        }
        assert_eq!(
            fds.cpu_read(0x4031),
            0x01,
            "reads side 1's disk-info block code"
        );
    }

    #[test]
    fn swap_then_gap_skip_delivers_first_block_byte() {
        // Regression for the Kid Icarus side-B ERR.07 stall (T-101-002): after a
        // real disk swap the BIOS relies on the controller's gap-skip to re-sync
        // to the first block — it does NOT manually seek. This mirrors
        // `insert_side_reads_from_that_side` but WITHOUT the manual `seek_head`,
        // so the read engine must skip the lead-in gap + $80 mark from head 0 and
        // deliver side 1's disk-info block code (0x01) as the first byte.
        let mut fds = make_device(2);
        enable_disk_io(&mut fds);
        fds.set_disk_side(Some(1));
        for _ in 0..INSERT_NOT_READY_CYCLES {
            fds.notify_cpu_cycle();
        }
        fds.cpu_write(0x4025, 0b0110_0100); // motor on, read mode
        settle_drive(&mut fds); // run out the motor spin-up window
        // No seek: the gap-skip must re-sync from head 0 to the first block.
        for _ in 0..DISK_BYTE_CYCLES {
            fds.notify_cpu_cycle();
        }
        assert_eq!(
            fds.cpu_read(0x4031),
            0x01,
            "gap-skip after swap must deliver side 1's disk-info block code"
        );
    }

    #[test]
    fn multi_side_swap_isolates_writes() {
        let mut fds = make_device(2);
        rewrite_info(&mut fds, 16, &[0xA0, 0xA1]);
        // Swap to side 1 and write different bytes into its block.
        fds.set_disk_side(Some(1));
        assert_eq!(&fds.disk.side(0)[16..18], &[0xA0, 0xA1]);
        rewrite_info(&mut fds, 16, &[0xB0, 0xB1]);
        fds.cpu_write(0x4025, 0x26); // the drive stops
        assert_eq!(&fds.disk.side(1)[16..18], &[0xB0, 0xB1]);
        // Side 0 is untouched by the side-1 writes.
        assert_eq!(&fds.disk.side(0)[16..18], &[0xA0, 0xA1]);
        assert_eq!(fds.disk_side_count(), 2);
    }

    #[test]
    fn insert_opens_not_ready_window() {
        let mut fds = make_device(2);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4025, 0b0110_0100); // motor on, read
        fds.set_disk_side(Some(1)); // insert -> not-ready window opens
        // Immediately after insert: not-ready set even though motor is on.
        assert_eq!(
            fds.cpu_read(0x4032) & 0x02,
            0x02,
            "not ready right after insert"
        );
        // Run out the window; with the motor on, ready clears.
        for _ in 0..INSERT_NOT_READY_CYCLES {
            fds.notify_cpu_cycle();
        }
        assert_eq!(
            fds.cpu_read(0x4032) & 0x02,
            0x00,
            "ready after window + motor on"
        );
    }

    // --- FDS-proper (v1.6.0 Workstream F): CRC quirk table + timed head ---

    #[test]
    fn crc32_matches_known_vectors() {
        // The standard CRC-32/ISO-HDLC check values.
        assert_eq!(fds_crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(fds_crc32(b""), 0x0000_0000);
        assert_eq!(fds_crc32(b"a"), 0xE8B7_BE43);
    }

    #[test]
    fn quirk_lookup_returns_none_for_unknown_disk() {
        // A synthetic disk's CRC is not in the (real-dump-keyed) table.
        let fds = make_device(1);
        assert_eq!(fds.quirk(), FdsQuirk::NONE);
        // The table ships empty (entries are maintainer-measured from real
        // dumps only), so every CRC — synthetic or arbitrary — resolves to NONE
        // and no disk receives unverified timing slack.
        assert_eq!(quirk_for_crc(0xDEAD_BEEF), FdsQuirk::NONE);
        assert_eq!(quirk_for_crc(0x9CC9_C8A0), FdsQuirk::NONE);
        assert_eq!(quirk_for_crc(0x0000_0000), FdsQuirk::NONE);
    }

    #[test]
    fn quirk_keys_off_headerless_disk_crc() {
        // The quirk CRC is taken over the headerless side bytes, so a fwNES
        // dump and a headerless dump of the same disk resolve identically.
        let fwnes = parse_fds(&synth_fwnes(1)).unwrap();
        let headerless_bytes = fwnes.to_bytes();
        let crc = fds_crc32(&headerless_bytes);
        assert_eq!(
            quirk_for_crc(crc),
            quirk_for_crc(fds_crc32(&headerless_bytes))
        );
        // And it matches what the device computed at construction.
        let fds = Fds::new(fwnes, &dummy_bios()).unwrap();
        assert_eq!(fds.quirk(), quirk_for_crc(crc));
    }

    #[test]
    fn motor_restart_after_rewind_opens_reseek_window() {
        // Timed disk-head position: a motor restart after the cold spin-up,
        // with the head rewound to the disk start, must re-open a not-ready
        // window while the head re-seeks (rather than reading instantly).
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        // Cold spin-up: first motor-on opens the long spin-up window.
        fds.cpu_write(0x4025, 0b0110_0100); // motor on, read mode
        assert!(fds.insert_not_ready > 0, "cold spin-up window open");
        // Run it out -> ready.
        for _ in 0..MOTOR_SPIN_UP_CYCLES {
            fds.notify_cpu_cycle();
        }
        assert_eq!(fds.cpu_read(0x4032) & 0x02, 0x00, "ready after spin-up");
        // Motor stop rewinds the head to the disk start.
        fds.cpu_write(0x4025, 0b0110_0110); // motor off (bit1 set)
        assert_eq!(fds.head, 0, "motor-off rewinds head to start");
        // Motor restart: the head must re-seek, so not-ready re-opens for the
        // re-seek window (no full cold spin-up — the disk is still turning).
        fds.cpu_write(0x4025, 0b0110_0100); // motor on
        assert_eq!(
            fds.insert_not_ready, HEAD_RESEEK_CYCLES,
            "re-seek window opens on motor-restart rewind"
        );
        assert!(
            fds.insert_not_ready < MOTOR_SPIN_UP_CYCLES,
            "re-seek is shorter than the cold spin-up"
        );
        assert_eq!(
            fds.cpu_read(0x4032) & 0x02,
            0x02,
            "not-ready during the re-seek"
        );
        for _ in 0..HEAD_RESEEK_CYCLES {
            fds.notify_cpu_cycle();
        }
        assert_eq!(
            fds.cpu_read(0x4032) & 0x02,
            0x00,
            "ready -> the BIOS re-read loop observes the not-ready->ready edge"
        );
    }

    #[test]
    fn mid_read_motor_toggle_does_not_re_seek() {
        // A motor toggle while the head is NOT at the disk start (the between-
        // blocks toggles the BIOS does mid-read) must NOT open a re-seek window:
        // the disk never stopped spinning, so streaming continues seamlessly.
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4025, 0b0110_0100); // motor on
        settle_drive(&mut fds); // past cold spin-up
        // Advance the head off the disk start (simulate a partial read).
        seek_head(&mut fds, FIRST_BLOCK_WIRE_PAYLOAD + 8);
        // The BIOS does NOT toggle the motor off here (that would rewind); a
        // re-arm via transfer-reset keeps the head where it is. Toggle the motor
        // off then on WITHOUT a rewind by forcing the head back after the off
        // edge to model "disk kept spinning past the start".
        fds.cpu_write(0x4025, 0b0110_0110); // motor off (rewinds head to 0)
        seek_head(&mut fds, FIRST_BLOCK_WIRE_PAYLOAD + 8); // head not at start
        fds.insert_not_ready = 0;
        fds.cpu_write(0x4025, 0b0110_0100); // motor on, head != 0
        assert_eq!(
            fds.insert_not_ready, 0,
            "no re-seek window when the head is not at the disk start"
        );
    }

    #[test]
    fn quirk_is_not_part_of_save_state() {
        // The quirk is derived from immutable construction inputs, so it is not
        // serialized; a restored device recomputes it from its own disk.
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        let blob = fds.save_state();
        let mut fresh = make_device(1);
        fresh.load_state(&blob).unwrap();
        assert_eq!(fresh.quirk(), fds.quirk());
    }

    #[test]
    fn save_state_v3_round_trips_mid_write_dirty_disk() {
        let mut fds = make_device(2);
        enable_disk_io(&mut fds);
        // Partially write inside side 0's first block then capture mid-write
        // (transfer still active). Park the head 16 bytes into the disk-info
        // block payload (raw offset 16) so the written byte mirrors there
        // without clobbering the block-code byte (which would break the wire
        // re-parse on restore).
        fds.cpu_write(0x4025, 0b0110_0000); // motor on, write mode
        settle_drive(&mut fds); // run out the motor spin-up window
        seek_head(&mut fds, FIRST_BLOCK_WIRE_PAYLOAD + 16);
        fds.cpu_write(0x4024, 0x77);
        for _ in 0..DISK_BYTE_CYCLES {
            fds.notify_cpu_cycle();
        }
        fds.cpu_write(0x4024, 0x88); // queued for the next tick
        for _ in 0..(DISK_BYTE_CYCLES / 2) {
            fds.notify_cpu_cycle(); // mid-cadence: transfer_timer partway
        }
        assert!(fds.disk_is_dirty());
        assert_eq!(fds.transfer, TransferState::Writing);
        let blob = fds.save_state();
        assert_eq!(
            blob[0], 6,
            "FDS save version bumped to 6 (v3.7.6 wire tail)"
        );

        let mut fresh = make_device(2);
        fresh.load_state(&blob).unwrap();
        assert_eq!(
            fresh.wire[FIRST_BLOCK_WIRE_PAYLOAD + 16],
            0x77,
            "written byte restored"
        );
        assert!(fresh.disk_is_dirty(), "dirty flag restored");
        assert_eq!(
            fresh.transfer,
            TransferState::Writing,
            "write phase restored"
        );
        assert_eq!(fresh.write_data, 0x88);
        assert_eq!(fresh.head, fds.head);
        assert_eq!(fresh.transfer_timer, fds.transfer_timer);
        assert_eq!(fresh.inserted_disk_side(), fds.inserted_disk_side());
        // Byte-identical re-serialization.
        assert_eq!(fresh.save_state(), blob);
    }

    #[test]
    fn save_state_v3_round_trips_ejected() {
        let mut fds = make_device(2);
        enable_disk_io(&mut fds);
        fds.set_disk_side(None); // eject
        let blob = fds.save_state();
        let mut fresh = make_device(2);
        fresh.load_state(&blob).unwrap();
        assert_eq!(fresh.inserted_disk_side(), None, "ejected state restored");
        assert_eq!(fresh.save_state(), blob);
    }

    #[test]
    fn save_state_v3_round_trips_write_protect() {
        let mut fds = make_device(1);
        fds.set_disk_write_protected(true);
        let blob = fds.save_state();
        let mut fresh = make_device(1);
        fresh.load_state(&blob).unwrap();
        assert_eq!(
            fresh.cpu_read(0x4032) & 0x04,
            0x04,
            "write-protect restored"
        );
    }

    // --- v2.2.0 "Capstone" medium model ---

    #[test]
    fn freshly_built_wire_passes_write_verify() {
        // The synthesized wire image for a power-on disk must already satisfy the
        // oracle: every block has a $80 mark, a correct CRC-16, and all-$00 gaps.
        let fds = make_device(1);
        fds.medium_write_verify()
            .expect("power-on wire image is well-formed");
    }

    #[test]
    fn synthetic_write_verify_crc_and_gap_round_trip() {
        // The BIOS-free synthetic write-verify oracle: rewrite a block through
        // the registers, then re-walk the medium and assert its CRC-16 and the
        // gap/mark framing -- no copyright FDS BIOS required (see
        // docs/accuracy-ledger.md).
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        bios_write_block(&mut fds, &[0x02, 0x07]);
        fds.medium_write_verify()
            .expect("the write left a well-formed medium");
        let wire = fds.wire.clone();
        let (block, len) = parse_wire_blocks(&wire)[1];
        assert_eq!(wire[block..block + len], [0x02, 0x07]);
        // Prove the oracle bites: a payload byte its CRC does not cover, a byte
        // right after a CRC, and a byte where the next mark should be.
        fds.wire[block + 1] ^= 0xFF;
        assert!(matches!(
            fds.medium_write_verify(),
            Err(FdsMediumError::CrcMismatch { block: 1, .. })
        ));
        for (off, gap) in [(2, true), (40, false)] {
            fds.wire.clone_from(&wire);
            fds.wire[block + len + off] = 0x11;
            let found = fds.medium_write_verify();
            let want = if gap {
                matches!(found, Err(FdsMediumError::GapNotZero { block: 2, .. }))
            } else {
                matches!(
                    found,
                    Err(FdsMediumError::MissingStartMark { block: 2, .. })
                )
            };
            assert!(want, "{found:?}");
        }
    }

    #[test]
    fn analog_head_seek_defaults_off_and_matches_fixed_window() {
        // With the model OFF (default), a motor-restart re-seek opens the flat
        // HEAD_RESEEK_CYCLES window regardless of head distance — byte-identical
        // to prior releases.
        let mut fds = make_device(1);
        assert!(!fds.analog_head_seek(), "model is opt-in / default off");
        fds.pre_rewind_head = 40_000; // far-out head; ignored while disabled
        assert_eq!(fds.reseek_window_cycles(), HEAD_RESEEK_CYCLES);
    }

    #[test]
    fn analog_head_seek_scales_with_distance() {
        // With the model ON, the re-seek window grows with the pre-rewind head
        // distance (belt velocity) and clamps at a cold spin-up.
        let mut fds = make_device(1);
        fds.set_analog_head_seek(true);
        fds.pre_rewind_head = 0;
        let near = fds.reseek_window_cycles();
        assert_eq!(
            near, HEAD_SEEK_SETTLE_CYCLES,
            "zero-distance = settle floor"
        );
        fds.pre_rewind_head = 8_000;
        let mid = fds.reseek_window_cycles();
        assert_eq!(
            mid,
            HEAD_SEEK_SETTLE_CYCLES + 8_000 / HEAD_SEEK_BYTES_PER_CYCLE
        );
        assert!(mid > near, "a farther head takes longer to rewind");
        // A head parked deep past the whole disk clamps to the spin-up ceiling.
        fds.pre_rewind_head = 10_000_000;
        assert_eq!(fds.reseek_window_cycles(), MOTOR_SPIN_UP_CYCLES);
    }

    // --- v3.7.6: blocks written the way the BIOS writes them ---

    /// A one-side disk holding `files` (each a file header and its data), with
    /// `tail` right after the last block.
    fn make_files_device(files: &[&[u8]], tail: &[u8]) -> Fds {
        let mut side = vec![0x01u8];
        side.extend_from_slice(b"*NINTENDO-HVC*");
        side.resize(56, 0x20);
        side.extend_from_slice(&[0x02, files.len() as u8]);
        for (n, data) in files.iter().enumerate() {
            side.extend_from_slice(&file_header(n as u8, data.len() as u16));
            side.push(0x04);
            side.extend_from_slice(data);
        }
        side.extend_from_slice(tail);
        side.resize(FDS_SIDE_LEN, 0x00);
        Fds::new(parse_fds(&side).unwrap(), &dummy_bios()).unwrap()
    }

    fn file_header(number: u8, size: u16) -> [u8; 16] {
        let mut h = [0x40u8; 16];
        (h[0], h[1], h[2], h[15]) = (0x03, number, number, 0x00);
        h[13..15].copy_from_slice(&size.to_le_bytes());
        h
    }

    fn run_cycles(fds: &mut Fds, n: u32) {
        for _ in 0..n {
            fds.notify_cpu_cycle();
        }
    }

    /// The BIOS's `MilSecTimer`, in NTSC CPU cycles.
    fn delay_ms(fds: &mut Fds, ms: u32) {
        run_cycles(fds, ms * 1_790);
    }

    fn wait_flag(fds: &mut Fds) {
        for _ in 0..2 * DISK_BYTE_CYCLES {
            if fds.cpu_read(0x4030) & 0x80 != 0 {
                return;
            }
            fds.notify_cpu_cycle();
        }
        panic!("no byte transfer flag");
    }

    /// `WaitForRdy` (*FDS technical reference*): stop the motor, start it, and
    /// wait for the drive to report ready.
    fn bios_start(fds: &mut Fds) {
        fds.cpu_write(0x4023, 0x83);
        fds.cpu_write(0x4025, 0x26);
        fds.cpu_write(0x4025, 0x25);
        while fds.cpu_read(0x4032) & 0x02 != 0 {
            fds.notify_cpu_cycle();
        }
    }

    /// `CheckBlkType`, the block's bytes, then `EndOfBlkRead`: returns the
    /// block and its two CRC bytes.
    fn bios_read_block(fds: &mut Fds, len: usize) -> (Vec<u8>, u16) {
        delay_ms(fds, 5);
        fds.cpu_write(0x4025, 0x65);
        let next = |fds: &mut Fds| {
            wait_flag(fds);
            fds.cpu_read(0x4031)
        };
        let block = (0..len).map(|_| next(fds)).collect();
        let low = next(fds);
        fds.cpu_write(0x4025, 0x75);
        let high = next(fds);
        fds.cpu_write(0x4025, 0x25);
        (block, u16::from_le_bytes([low, high]))
    }

    /// `WriteBlkType`, the block's bytes, then `EndOfBlkWrite`.
    fn bios_write_block(fds: &mut Fds, block: &[u8]) {
        fds.cpu_write(0x4025, 0x21); // write mode, CRC unit off: the gap
        delay_ms(fds, 10);
        fds.cpu_write(0x4024, 0x00);
        fds.cpu_write(0x4025, 0x61);
        for &b in core::iter::once(&WIRE_START_MARK).chain(block) {
            wait_flag(fds);
            fds.cpu_write(0x4024, b);
        }
        // "pipes last byte written into shift registers": one more wait, and
        // the write to $4024 that comes with it, whatever A holds.
        wait_flag(fds);
        fds.cpu_write(0x4024, 0x5A);
        fds.cpu_write(0x4025, 0x71);
        run_cycles(fds, 890); // 0.5 ms
        fds.cpu_write(0x4025, 0x25);
    }

    /// Rewrite the disk-info block the way the BIOS does, with `bytes` at `at`.
    fn rewrite_info(fds: &mut Fds, at: usize, bytes: &[u8]) {
        let mut info = fds.disk.side(fds.inserted_side.unwrap())[..56].to_vec();
        info[at..at + bytes.len()].copy_from_slice(bytes);
        bios_start(fds);
        fds.cpu_write(0x4025, 0x21);
        delay_ms(fds, 398);
        bios_write_block(fds, &info);
    }

    /// Restart the drive and read `lens` blocks, checking each CRC.
    fn bios_read_side(fds: &mut Fds, lens: &[usize]) -> Vec<Vec<u8>> {
        bios_start(fds);
        lens.iter()
            .enumerate()
            .map(|(i, &len)| {
                let (block, crc) = bios_read_block(fds, len);
                let want = fds_block_crc(WIRE_START_MARK, &block);
                assert_eq!(crc, want, "block {i} {block:02X?}: its CRC");
                block
            })
            .collect()
    }

    #[test]
    fn a_rewritten_file_amount_block_reads_back_in_place() {
        // `T-FDS-TOBIDASE-FILECOUNT`: a game rewrites the file count and reads
        // the side again. The block used to land inside the gap, with zeros
        // for its CRC, and the old block still followed it.
        let mut fds = make_files_device(&[&[0xA1; 20], &[0xB2; 9]], &[]);
        let before = fds.disk_image_bytes();
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        bios_write_block(&mut fds, &[0x02, 0x01]);
        let blocks = bios_read_side(&mut fds, &[56, 2, 16, 21, 16, 10]);
        assert_eq!(blocks[1], [0x02, 0x01]);
        assert_eq!(blocks[2], file_header(0, 20));
        assert_eq!(blocks[3][1..], [0xA1; 20]);
        assert_eq!(blocks[5][1..], [0xB2; 9]);
        let mut want = before;
        want[57] = 0x01;
        assert!(fds.disk_is_dirty());
        assert_eq!(fds.disk_image_bytes(), want, "the image has the new count");
    }

    #[test]
    fn a_file_appended_after_the_last_block_reads_back() {
        // AppendFile. It used to run off the end of the wire after about 100
        // bytes, and nothing of it reached the disk image.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        for len in [56, 2, 16, 21] {
            bios_read_block(&mut fds, len);
        }
        let mut data = vec![0x04u8];
        data.extend((0..3000u16).map(|i| (i * 7) as u8));
        bios_write_block(&mut fds, &file_header(1, 3000));
        bios_write_block(&mut fds, &data);
        assert_eq!(fds.cpu_read(0x4030) & 0x40, 0, "the disk is not full");
        let blocks = bios_read_side(&mut fds, &[56, 2, 16, 21, 16, 3001]);
        assert_eq!(blocks[4], file_header(1, 3000));
        assert_eq!(blocks[5], data);
        // The saved image boots to the same disk.
        let image = parse_fds(&fds.disk_image_bytes()).unwrap();
        let mut again = Fds::new(image, &dummy_bios()).unwrap();
        let blocks = bios_read_side(&mut again, &[56, 2, 16, 21, 16, 3001]);
        assert_eq!(blocks[5], data);
    }

    #[test]
    fn files_rewritten_in_the_middle_leave_the_next_one_readable() {
        // Three files, six blocks, written in one go over the old ones: each
        // gap the BIOS writes is 976 bits, as long as the one it replaces, so
        // the file after them survives.
        let mut fds = make_files_device(&[&[0xA1; 20], &[0xB2; 9], &[0xC3; 7], &[0xF6; 30]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        bios_read_block(&mut fds, 2);
        for (n, len) in [(0u8, 20u16), (1, 9), (2, 7)] {
            bios_write_block(&mut fds, &file_header(n, len));
            let mut data = vec![0xD0 | n; 1 + usize::from(len)];
            data[0] = 0x04;
            bios_write_block(&mut fds, &data);
        }
        let blocks = bios_read_side(&mut fds, &[56, 2, 16, 21, 16, 10, 16, 8, 16, 31]);
        assert_eq!(blocks[3][1..], [0xD0; 20]);
        assert_eq!(blocks[5][1..], [0xD1; 9]);
        assert_eq!(blocks[7][1..], [0xD2; 7]);
        assert_eq!(blocks[9][1..], [0xF6; 30]);
        fds.medium_write_verify().expect("a well-formed medium");
    }

    #[test]
    fn a_block_given_up_leaves_nothing_in_the_next_crc() {
        // "Disabling the CRC resets its state": a block stopped halfway (no
        // CRC transfer) must not count towards the one written after it.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        fds.cpu_write(0x4025, 0x61);
        fds.cpu_write(0x4024, 0x5A);
        run_cycles(&mut fds, 3 * DISK_BYTE_CYCLES);
        assert_ne!(fds.crc, 0);
        fds.cpu_write(0x4025, 0x21);
        assert_eq!(fds.crc, 0);
    }

    #[test]
    fn a_state_taken_before_ready_starts_the_transfer_it_was_waiting_for() {
        // $4025.D5 and D6 arm a transfer that starts once the drive is ready.
        // They live only in the saved control byte; a fresh device that did not
        // decode them again after a load never started.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        fds.cpu_write(0x4023, 0x83);
        fds.cpu_write(0x4025, 0x65);
        run_cycles(&mut fds, 100);
        let mut fresh = make_files_device(&[&[0xA1; 20]], &[]);
        fresh.load_state(&fds.save_state()).expect("the blob loads");
        for dev in [&mut fds, &mut fresh] {
            run_cycles(dev, MOTOR_SPIN_UP_CYCLES - 100);
            assert_eq!(read_bytes(dev, 3), [0x01, b'*', b'N']);
        }
    }

    #[test]
    fn a_first_block_rewritten_after_the_documented_gap_lands_on_the_old_one() {
        // "writing first block on disk": 398 ms of gap once ready, then
        // WriteBlkType's own 10 ms.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        let mut info = fds.disk.side(0)[..56].to_vec();
        info[0x34] = 0x01;
        bios_start(&mut fds);
        fds.cpu_write(0x4025, 0x21);
        delay_ms(&mut fds, 398);
        bios_write_block(&mut fds, &info);
        let blocks = bios_read_side(&mut fds, &[56, 2, 16, 21]);
        assert_eq!(blocks[0], info);
        assert_eq!(blocks[3][1..], [0xA1; 20]);
    }

    #[test]
    fn a_write_stores_the_crc_then_zeros() {
        // After the CRC's two bytes its register is empty, so the rest of the
        // 0.5 ms sends zeros, not the CRC again and not the latch.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        bios_write_block(&mut fds, &[0x02, 0x03]);
        let (at, _) = parse_wire_blocks(&fds.wire)[1];
        let crc = fds_block_crc(WIRE_START_MARK, &[0x02, 0x03]).to_le_bytes();
        assert_eq!(fds.wire[at + 2..at + 4], crc);
        assert_eq!(fds.wire[at + 4..at + 8], [0; 4]);
        assert!(fds.head > at + 4, "the drive ran on after the CRC");
    }

    #[test]
    fn a_gap_is_written_only_by_a_turning_disk() {
        // Zeros go to the disk with the CRC unit off, at one byte a byte time
        // and with no transfer flag; not with the motor stopped, not with
        // $4025.D0 at reset, and not in read mode.
        for (control, moves) in [(0x21u8, true), (0x23, false), (0x20, false), (0x25, false)] {
            let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
            bios_start(&mut fds);
            seek_head(&mut fds, WIRE_LEAD_IN_GAP);
            fds.cpu_write(0x4025, control);
            let head = fds.head;
            run_cycles(&mut fds, 3 * DISK_BYTE_CYCLES);
            assert_eq!(fds.head - head, if moves { 3 } else { 0 }, "{control:02X}");
            assert_eq!(fds.cpu_read(0x4030) & 0x80, 0, "{control:02X}: no flag");
            let mark = fds.wire[WIRE_LEAD_IN_GAP];
            assert_eq!(mark, if moves { 0x00 } else { 0x80 }, "{control:02X}");
        }
    }

    #[test]
    fn the_image_is_not_taken_from_a_half_written_disk() {
        // Halfway through a block the medium has no valid block there; a host
        // that saves then gets the disk as it was, and is told again later.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        let before = fds.disk_image_bytes();
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        bios_read_block(&mut fds, 2);
        fds.cpu_write(0x4025, 0x21);
        delay_ms(&mut fds, 11); // over the old header's mark
        assert_eq!(fds.disk_image_bytes(), before, "in the gap");
        let mut header = file_header(7, 20).to_vec();
        header.insert(0, WIRE_START_MARK);
        fds.cpu_write(0x4025, 0x61);
        for (i, &b) in header.iter().enumerate() {
            fds.cpu_write(0x4024, b);
            run_cycles(&mut fds, DISK_BYTE_CYCLES);
            assert_eq!(fds.disk_image_bytes(), before, "{i} bytes in");
        }
        // Not when the drive stops there either, nor when the disk comes out.
        for stop in [true, false] {
            let mut cut = make_files_device(&[&[0xA1; 20]], &[]);
            cut.load_state(&fds.save_state()).unwrap();
            if stop {
                cut.cpu_write(0x4025, 0x26);
            }
            cut.set_disk_side(None);
            assert_eq!(cut.disk_image_bytes(), before, "stopped first: {stop}");
        }
        assert!(fds.disk_is_dirty());
        fds.cpu_write(0x4025, 0x71);
        run_cycles(&mut fds, 890);
        fds.clear_disk_dirty();
        fds.cpu_write(0x4025, 0x26);
        assert!(fds.disk_is_dirty(), "marked again when the drive stops");
        assert_eq!(fds.disk_image_bytes()[58 + 1], 7);
    }

    #[test]
    fn a_side_taken_out_keeps_what_was_written() {
        for side in [None, Some(1)] {
            let mut fds = make_device(2);
            rewrite_info(&mut fds, 20, &[0x77]);
            fds.set_disk_side(side);
            assert_eq!(fds.disk.side(0)[20], 0x77, "{side:?}");
            fds.set_disk_side(Some(0));
            assert_eq!(fds.wire[FIRST_BLOCK_WIRE_PAYLOAD + 20], 0x77, "{side:?}");
        }
    }

    #[test]
    fn the_raw_side_survives_the_wire_and_back() {
        // Bytes after the last block are not on the wire. They stay where they
        // are, and a disk with fewer blocks than before has zeros up to them.
        let tail = [0x77u8, 0x66, 0x55];
        let mut fds = make_files_device(&[&[0xA1; 20], &[0xB2; 9]], &tail);
        let old = fds.disk.side(0).to_vec();
        assert_eq!(fds.side_from_wire().as_deref(), Ok(&old[..]));
        let end = parse_side_blocks(&old).last().map_or(0, |b| b.0 + b.1);
        assert_eq!(old[end..end + 3], tail);
        // Lose the second file: its header's mark is gone. The file count still
        // promises it, so the side is not whole until the count goes down too.
        let blocks = parse_wire_blocks(&fds.wire);
        fds.wire[blocks[4].0 - 1] = 0x00;
        assert!(fds.side_from_wire().is_err());
        fds.wire[blocks[1].0 + 1] = 0x01;
        let crc = fds_block_crc(WIRE_START_MARK, &[0x02, 0x01]).to_le_bytes();
        fds.wire[blocks[1].0 + 2..blocks[1].0 + 4].copy_from_slice(&crc);
        let short = fds.side_from_wire().unwrap();
        let cut = end - 16 - 10;
        assert_eq!((&short[..57], short[57]), (&old[..57], 1));
        assert_eq!(short[58..cut], old[58..cut]);
        assert!(short[cut..end].iter().all(|&b| b == 0));
        assert_eq!(short[end..], old[end..]);
        // A side that no longer opens with a disk-info block is not a `.fds`
        // side at all.
        fds.wire[FIRST_BLOCK_WIRE_PAYLOAD] = 0x02;
        assert!(fds.side_from_wire().is_err());
        // A last block the side cuts short is read back as it was.
        let mut cut = make_files_device(&[&[0xA1; 20]], &[]).disk.side(0).to_vec();
        cut[58 + 13..58 + 15].copy_from_slice(&u16::MAX.to_le_bytes());
        cut[75..].fill(0xEE);
        let fds = Fds::new(parse_fds(&cut).unwrap(), &dummy_bios()).unwrap();
        assert_eq!(fds.side_from_wire(), Ok(cut));
    }

    #[test]
    fn a_full_side_ends_the_write() {
        // The wire stops growing at its capacity: the head is at the inner
        // track ($4030.D6) and nothing is written past it.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        seek_head(&mut fds, WIRE_CAPACITY - 2);
        write_bytes(&mut fds, &[0x11, 0x22]);
        assert_eq!(fds.cpu_read(0x4030) & 0x40, 0);
        write_bytes(&mut fds, &[0x33]);
        assert_eq!(fds.cpu_read(0x4030) & 0x40, 0x40);
        assert_eq!(fds.wire.len(), WIRE_CAPACITY);
        assert_eq!(fds.wire[WIRE_CAPACITY - 2..], [0x11, 0x22]);
    }

    #[test]
    fn a_state_taken_anywhere_in_a_block_write_changes_nothing() {
        // In the gap, in the data, and between the two CRC bytes.
        let run = |save_at: Option<u32>| {
            let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
            bios_start(&mut fds);
            bios_read_block(&mut fds, 56);
            let script = [(0x21u8, 0x00u8, 17_900u32), (0x61, 0x00, 149)];
            let data = [0x80u8, 0x02, 0x09].map(|b| (0x61, b, 149));
            let crc = [(0x71u8, 0x5Au8, 149u32); 6];
            let mut cycle = 0;
            let over = [(0x25u8, 0x00u8, 50u32)];
            for (control, latch, cycles) in script.into_iter().chain(data).chain(crc).chain(over) {
                fds.cpu_write(0x4024, latch);
                if fds.control != control {
                    fds.cpu_write(0x4025, control);
                }
                for _ in 0..cycles {
                    if save_at == Some(cycle) {
                        let blob = fds.save_state();
                        fds = make_files_device(&[&[0x00; 1]], &[]);
                        fds.load_state(&blob).expect("the blob loads");
                        assert_eq!(fds.save_state(), blob);
                    }
                    fds.notify_cpu_cycle();
                    cycle += 1;
                }
            }
            fds.cpu_write(0x4025, 0x26);
            let image = fds.disk_image_bytes();
            assert_eq!(image[57], 0x09, "state at {save_at:?}");
            bios_read_side(&mut fds, &[56, 2, 16, 21]);
            (fds.wire.clone(), image)
        };
        let want = run(None);
        let data_at = 17_900 + 149;
        let over_at = data_at + 9 * 149 + 25;
        for at in [
            9_000,
            data_at + 2 * 149 + 70,
            data_at + 4 * 149 + 70,
            over_at,
        ] {
            assert_eq!(run(Some(at)), want, "state at {at}");
        }
    }

    #[test]
    fn a_legacy_head_keeps_its_place_in_the_longer_gaps() {
        let fds = make_files_device(&[&[0xA1; 20]], &[]);
        let side = fds.disk.side(0);
        let blocks = parse_wire_blocks(&fds.wire);
        // v5 positions: a 200-byte lead-in, then 100 bytes between blocks.
        let info = 200 + 1;
        let count = info + 56 + 2 + 100 + 1;
        for (old, new) in [
            (0, 0),
            (info, blocks[0].0),
            (info + 57, blocks[0].0 + 57),   // the second CRC byte
            (count - 95, blocks[1].0 - 116), // six bytes into the gap
            (count + 1, blocks[1].0 + 1),    // inside block 2
            (count + 4, blocks[1].0 + 4),    // just past its CRC
        ] {
            assert_eq!(translate_legacy_head(side, old), new, "v5 head {old}");
        }
        // A v5 state taken mid-read goes on with the same byte.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        fds.cpu_write(0x4025, 0x65);
        read_bytes(&mut fds, 5);
        let mut blob = legacy_blob(&fds, 5);
        let head_at = 1 + PRG_RAM_LEN + CHR_RAM_LEN + 4;
        blob[head_at..head_at + 4].copy_from_slice(&(info as u32 + 5).to_le_bytes());
        let mut old = make_files_device(&[&[0xA1; 20]], &[]);
        old.load_state(&blob).expect("a v5 blob loads");
        assert_eq!(read_bytes(&mut old, 9), *b"TENDO-HVC");
    }

    #[test]
    fn status_4030_reports_the_nametable_arrangement() {
        // FDS-Mirroring-Test, "$4030.D3 R".
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        for (control, want) in [(0x2Eu8, 0x08), (0x26, 0x00), (0x2E, 0x08)] {
            fds.cpu_write(0x4025, control);
            assert_eq!(fds.cpu_read(0x4030) & 0x08, want, "{control:02X}");
            assert_eq!(fds.cpu_peek(0x4030) & 0x08, want, "{control:02X}: peek");
        }
    }

    #[test]
    fn clearing_4023_d0_resets_4025() {
        // FDS-Mirroring-Test, "$4023.D0=0": the arrangement goes back to
        // horizontal, and stays there when D0 is set again. $4025 takes no
        // write while D0 is clear.
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        fds.cpu_write(0x4025, 0xED); // a read with the disk IRQ on, D3 set
        settle_drive(&mut fds);
        run_cycles(&mut fds, 2 * DISK_BYTE_CYCLES);
        assert!(fds.irq_pending() && fds.head > 0);
        fds.cpu_write(0x4023, 0x00);
        assert_eq!(fds.control, 0x06);
        assert!(!fds.irq_pending(), "the disk IRQ is acknowledged");
        assert_eq!(fds.current_mirroring(), Mirroring::Vertical);
        assert_eq!(fds.cpu_read(0x4030) & 0x08, 0);
        assert_eq!((fds.motor_on, fds.head), (false, 0), "the drive stops");
        fds.cpu_write(0x4025, 0x2E);
        assert_eq!(fds.control, 0x06, "a write is ignored");
        fds.cpu_write(0x4023, 0x83);
        assert_eq!(fds.current_mirroring(), Mirroring::Vertical, "stays reset");
        fds.cpu_write(0x4025, 0x2E);
        assert_eq!(fds.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn the_byte_transfer_irq_runs_in_write_mode() {
        // "Some games for the Super Magic Card ... use this with $4025.D7 set
        // in order to use the byte transfer flag as an IRQ source for frame
        // timing": write mode, whatever the motor does. $4024 acknowledges it;
        // reading $4030 does not.
        for control in [0xE0u8, 0xE2] {
            let mut fds = make_device(1);
            enable_disk_io(&mut fds);
            fds.cpu_write(0x4025, control);
            settle_drive(&mut fds);
            for round in 0..3 {
                run_cycles(&mut fds, DISK_BYTE_CYCLES - 1);
                assert!(!fds.irq_pending(), "{control:02X}, round {round}: early");
                run_cycles(&mut fds, 1);
                assert!(fds.irq_pending(), "{control:02X}, round {round}");
                assert_eq!(fds.cpu_read(0x4030) & 0x80, 0x80);
                assert!(fds.irq_pending(), "$4030 does not acknowledge it");
                fds.cpu_write(0x4024, 0x00);
                assert!(!fds.irq_pending(), "$4024 does");
            }
            fds.cpu_write(0x4025, control & 0x7F);
            run_cycles(&mut fds, DISK_BYTE_CYCLES);
            assert!(!fds.irq_pending(), "{control:02X}: no IRQ without D7");
            assert_eq!(fds.cpu_read(0x4030) & 0x80, 0x80, "the flag still rises");
        }
    }

    /// A device playing a flat wave of `level`, its position moving one step
    /// every 16 CPU cycles, at gain 32 and full master volume.
    #[cfg(feature = "mapper-audio")]
    fn playing(level: u8) -> Fds {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.cpu_write(0x4083, 0x80); // halt: position 0
        fds.cpu_write(0x4089, 0x80);
        for i in 0..64 {
            fds.cpu_write(0x4040 + i, level);
        }
        fds.cpu_write(0x4089, 0x00);
        fds.cpu_write(0x4080, 0xA0);
        fds.cpu_write(0x4084, 0x80); // no modulation: pitch * $40
        fds.cpu_write(0x4082, 0x00);
        fds.cpu_write(0x4083, 0x40); // pitch $000, envelopes off
        fds.audio.wave_pitch = 0x1000; // one table step a tick
        run_cycles(&mut fds, 16);
        fds
    }

    /// The output for a table value of 63 at this gain and full master volume.
    #[cfg(feature = "mapper-audio")]
    const fn full_scale(gain: i32) -> i32 {
        31 * gain * FDS_MIX_SCALE_NUM / FDS_MIX_SCALE_DEN
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn a_gain_change_waits_for_wave_position_0() {
        let mut fds = playing(63);
        assert_eq!(fds.audio.wave_acc >> 18, 1);
        assert_eq!(fds.mix_audio(), full_scale(32));
        fds.cpu_write(0x4080, 0x90); // gain 16, at position 1
        assert_eq!(fds.cpu_read(0x4090), 0x50, "$4090 shows it at once");
        run_cycles(&mut fds, 16 * 63 - 1);
        assert_eq!(fds.audio.wave_acc >> 18, 63);
        assert_eq!(fds.mix_audio(), full_scale(32), "not before position 0");
        // `playing` steps one position at a time, with a pitch one above what the
        // 12-bit register holds, and no state carries that.
        let pitch = core::mem::take(&mut fds.audio.wave_pitch);
        let blob = fds.save_state();
        fds.audio.wave_pitch = pitch;
        run_cycles(&mut fds, 1);
        assert_eq!(fds.mix_audio(), full_scale(16), "at position 0");
        // Muting does not wait.
        run_cycles(&mut fds, 16);
        fds.cpu_write(0x4080, 0x80);
        assert_eq!(fds.mix_audio(), 0);
        // The latched gain is state.
        let mut fresh = make_device(1);
        fresh.load_state(&blob).expect("the blob loads");
        assert_eq!(fresh.mix_audio(), full_scale(32));
        assert_eq!(fresh.save_state(), blob);
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn a_forced_carry_steps_the_mod_table_every_cycle() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.cpu_write(0x4087, 0x80);
        for _ in 0..32 {
            fds.cpu_write(0x4088, 0x01); // every entry: +1
        }
        fds.cpu_write(0x4085, 0x00);
        // Forced, with a pitch of 0: one step a cycle, two per entry.
        fds.cpu_write(0x4087, 0x40);
        run_cycles(&mut fds, 10);
        assert_eq!(fds.cpu_read(0x4097), 10);
        assert_eq!(fds.audio.mod_acc >> 12, 10);
        let blob = fds.save_state();
        let mut fresh = make_device(1);
        fresh.load_state(&blob).expect("the blob loads");
        run_cycles(&mut fresh, 5);
        assert_eq!(fresh.cpu_read(0x4097), 15, "the bit is state");
        // Not forced, the same pitch stops the counter; halted, the bit does
        // nothing.
        for control in [0x00u8, 0xC0] {
            fds.cpu_write(0x4087, control);
            run_cycles(&mut fds, 40);
            assert_eq!(fds.cpu_read(0x4097), 10, "{control:02X}");
        }
        // Not forced, the pitch goes in once every 16 cycles.
        fds.cpu_write(0x4087, 0x80); // clears the low bits
        fds.cpu_write(0x4086, 0x21);
        fds.cpu_write(0x4087, 0x00);
        run_cycles(&mut fds, 5 * 16);
        assert_eq!(fds.audio.mod_acc & 0x0FFF, 5 * 0x21);
    }

    /// `$4083.7`: "envelopes run 4x faster (envelopes are NOT disabled). 4083.7 also
    /// stops the mod table accumulator" (loopy, on hardware).
    #[cfg(feature = "mapper-audio")]
    #[test]
    fn the_wave_halt_runs_both_envelopes_four_times_as_fast() {
        // Speed 1 and master speed 1: a tick every 8 * 2 * 2 = 32 cycles.
        for (gain, direction, start, step) in
            [(0x4090, 0x40u8, 0x40u8, 1i16), (0x4092, 0x00, 0x60, -1)]
        {
            let write = gain - 0x10 + if gain == 0x4092 { 2 } else { 0 };
            let mut fds = make_device(1);
            enable_sound_io(&mut fds);
            fds.cpu_write(0x408A, 0x01);
            let gain_after = |fds: &mut Fds, control: u8, cycles: u32| {
                fds.cpu_write(write, 0x80 | (start & 0x3F));
                fds.cpu_write(0x4083, control);
                fds.cpu_write(write, direction | 0x01);
                run_cycles(fds, cycles);
                (i16::from(fds.cpu_read(gain)) - i16::from(start)) * step
            };
            assert_eq!(gain_after(&mut fds, 0x00, 31), 0, "{gain:04X}");
            assert_eq!(gain_after(&mut fds, 0x00, 128), 4, "{gain:04X}");
            assert_eq!(gain_after(&mut fds, 0x80, 7), 0, "{gain:04X} halted");
            assert_eq!(gain_after(&mut fds, 0x80, 8), 1, "{gain:04X} halted");
            assert_eq!(gain_after(&mut fds, 0x80, 128), 16, "{gain:04X} halted");
            // Bit 6 stops them all the same, and so does a master speed of 0.
            assert_eq!(gain_after(&mut fds, 0xC0, 128), 0, "{gain:04X} bit 6");
            fds.cpu_write(0x408A, 0x00);
            assert_eq!(gain_after(&mut fds, 0x80, 128), 0, "{gain:04X} $408A");
            // Half a period at the usual speed leaves the other half: 16 cycles, or 4.
            fds.cpu_write(0x408A, 0x01);
            assert_eq!(gain_after(&mut fds, 0x00, 16), 0);
            fds.cpu_write(0x4083, 0x80);
            run_cycles(&mut fds, 3);
            assert_eq!(fds.cpu_read(gain), start, "{gain:04X}");
            run_cycles(&mut fds, 1);
            assert_ne!(fds.cpu_read(gain), start, "{gain:04X}");
        }
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn the_wave_halt_stops_the_mod_accumulator() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.cpu_write(0x4087, 0x80);
        for _ in 0..32 {
            fds.cpu_write(0x4088, 0x01); // every entry: +1
        }
        fds.cpu_write(0x4086, 0x21);
        for forced in [0x00, 0x40] {
            fds.cpu_write(0x4087, forced);
            fds.cpu_write(0x4083, 0x80);
            let before = (fds.audio.mod_acc, fds.cpu_read(0x4097));
            run_cycles(&mut fds, 64);
            assert_eq!((fds.audio.mod_acc, fds.cpu_read(0x4097)), before);
            fds.cpu_write(0x4083, 0x00);
            run_cycles(&mut fds, 64);
            assert_ne!(fds.audio.mod_acc, before.0, "{forced:02X}");
        }
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn a_held_wave_runs_on_underneath() {
        let mut fds = playing(10);
        fds.cpu_write(0x4089, 0x80);
        let held = fds.mix_audio();
        fds.cpu_write(0x4040 + 9, 50);
        fds.cpu_write(0x4040, 60);
        run_cycles(&mut fds, 16 * 8);
        assert_eq!(fds.audio.wave_acc >> 18, 9, "the position moved on");
        assert_eq!(fds.mix_audio(), held, "the level did not");
        fds.cpu_write(0x4089, 0x00);
        run_cycles(&mut fds, 16);
        assert_eq!(fds.audio.wave_acc >> 18, 10);
        // A halted wave is held too: the level does not follow $4040.
        fds.cpu_write(0x4083, 0x80);
        fds.cpu_write(0x4089, 0x80);
        let held = fds.mix_audio();
        fds.cpu_write(0x4040, 5);
        run_cycles(&mut fds, 16);
        assert_eq!(fds.mix_audio(), held);
        fds.cpu_write(0x4089, 0x00);
        run_cycles(&mut fds, 16);
        assert_eq!(fds.audio.wave_out_latch, 5);
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn clearing_4023_d1_resets_the_channel() {
        let mut fds = playing(63);
        fds.cpu_write(0x4085, 0x15);
        run_cycles(&mut fds, 40);
        assert_ne!(fds.mix_audio(), 0);
        assert_ne!(fds.audio.wave_acc, 0);
        fds.cpu_write(0x4023, 0x81);
        let check = |fds: &mut Fds, when: &str| {
            assert_eq!(fds.mix_audio(), 0, "{when}: silent");
            assert_eq!(fds.cpu_read(0x4090), 0x40, "{when}: volume");
            assert_eq!(fds.cpu_read(0x4097), 0x00, "{when}: mod counter");
            assert_eq!(fds.audio.wave_acc, 0, "{when}: wave accumulator");
        };
        check(&mut fds, "cleared");
        fds.cpu_write(0x4080, 0xA0);
        fds.cpu_write(0x4085, 0x15);
        run_cycles(&mut fds, 100);
        check(&mut fds, "held");
        // The hold survives a state: `sound_io_enabled` carries it.
        let blob = fds.save_state();
        let mut fresh = make_device(1);
        fresh.cpu_write(0x4023, 0x83);
        fresh.load_state(&blob).expect("the blob loads");
        run_cycles(&mut fresh, 100);
        check(&mut fresh, "loaded");
        // Enabled again it stays silent until the program sets a volume.
        fds.cpu_write(0x4023, 0x83);
        run_cycles(&mut fds, 100);
        assert_eq!(fds.mix_audio(), 0);
        assert_ne!(fds.audio.wave_acc, 0, "the wave runs again");
        fds.cpu_write(0x4080, 0xA0);
        run_cycles(&mut fds, 16 * 64);
        assert_ne!(fds.mix_audio(), 0);
    }

    #[test]
    fn drive_status_4032_reads_open_bus_above_its_three_bits() {
        // Forum thread 26313, on a Twin Famicom: $42 with a writable disk in
        // and the motor off, then $47 with the disk out.
        let mut fds = make_device(1);
        assert_eq!(fds.cpu_read(0x4032), 0x42);
        fds.set_disk_side(None);
        assert_eq!(fds.cpu_read(0x4032), 0x47);
        fds.set_disk_side(Some(0));
        bios_start(&mut fds);
        assert_eq!(fds.cpu_read(0x4032), 0x40, "ready");
    }

    #[test]
    fn the_test_registers_show_the_live_accumulators() {
        // *FDS audio*, $4091 and $4093-$4095 (loopy's measurements).
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.audio.wave_acc = 0x00AB_C123;
        assert_eq!(fds.cpu_read(0x4091), 0xBC, "bits 12-19");
        fds.audio.mod_acc = 0x0003_FAA0;
        assert_eq!(fds.cpu_read(0x4093), 0x55, "bits 5-11, bit 7 clear");
        for (counter, gain, want) in [(0x3Fu8, 0x3Fu8, 0xF8), (0x7F, 0x10, 0xFF), (5, 8, 2)] {
            fds.cpu_write(0x4085, counter);
            fds.cpu_write(0x4084, 0x80 | gain);
            assert_eq!(fds.cpu_read(0x4094), want, "{counter:02X} * {gain:02X}");
        }
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn register_4095_announces_the_next_increment() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        fds.cpu_write(0x4087, 0x80);
        for entry in 0..32u8 {
            fds.cpu_write(0x4088, entry & 0x07);
        }
        let announced = [0x0u8, 0x1, 0x2, 0x4, 0xC, 0xC, 0xE, 0xF];
        fds.cpu_write(0x4087, 0x40); // one step a cycle
        for step in 1..=64usize {
            let entry = (step / 2) % 8;
            assert_eq!(fds.cpu_read(0x4095), announced[entry], "step {step}");
            let before = fds.audio.mod_counter;
            run_cycles(&mut fds, 1);
            let change = [0i8, 1, 2, 4, -before, -4, -2, -1][entry];
            assert_eq!(fds.audio.mod_counter, before + change, "step {step}");
        }
    }

    #[test]
    fn status_4030_reports_a_block_that_fails_its_crc() {
        // EndOfBlkRead tests the bit after the second CRC byte (error 27).
        for damage in [None, Some(0usize), Some(1), Some(2), Some(3)] {
            let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
            let (block, _) = parse_wire_blocks(&fds.wire)[1];
            if let Some(at) = damage {
                // A payload byte or a CRC byte.
                fds.wire[block + at] ^= 0x10;
            }
            bios_start(&mut fds);
            bios_read_block(&mut fds, 56);
            fds.cpu_write(0x4025, 0x65);
            let d4 = [(); 4].map(|()| {
                read_bytes(&mut fds, 1);
                fds.cpu_read(0x4030) & 0x10
            });
            assert_eq!(d4[0], 0x10, "the register is live inside the block");
            let want = if damage.is_some() { 0x10 } else { 0 };
            assert_eq!(d4[3], want, "damage at {damage:?}");
            assert_eq!(fds.cpu_peek(0x4030) & 0x10, want);
            // It stays until the CRC unit is switched off.
            read_bytes(&mut fds, 1);
            assert_eq!(fds.cpu_read(0x4030) & 0x10, want);
            fds.cpu_write(0x4025, 0x25);
            assert_eq!(fds.cpu_read(0x4030) & 0x10, 0);
        }
    }

    #[test]
    fn a_v5_state_taken_inside_a_block_still_passes_its_crc() {
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        fds.cpu_write(0x4025, 0x65);
        read_bytes(&mut fds, 5);
        let mut blob = legacy_blob(&fds, 5);
        let head_at = 1 + PRG_RAM_LEN + CHR_RAM_LEN + 4;
        blob[head_at..head_at + 4].copy_from_slice(&206u32.to_le_bytes());
        let mut old = make_files_device(&[&[0xA1; 20]], &[]);
        old.load_state(&blob).expect("a v5 blob loads");
        read_bytes(&mut old, 51 + 2);
        assert_eq!(old.cpu_read(0x4030) & 0x10, 0);
    }

    #[test]
    fn a_legacy_head_past_the_wire_does_not_overflow() {
        // The field is a u32, all of `usize` on a 32-bit target.
        let fds = make_files_device(&[&[0xA1; 20]], &[]);
        let side = fds.disk.side(0);
        assert_eq!(translate_legacy_head(side, usize::MAX), usize::MAX);
        let mut blob = legacy_blob(&fds, 5);
        let head_at = 1 + PRG_RAM_LEN + CHR_RAM_LEN + 4;
        blob[head_at..head_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut fresh = make_files_device(&[&[0xA1; 20]], &[]);
        fresh.load_state(&blob).expect("a v5 blob loads");
        assert_eq!(fresh.head, fresh.wire.len(), "clamped to the wire");
    }

    #[test]
    fn a_saved_wire_stays_with_its_side() {
        let mut two = make_device(2);
        two.set_disk_side(Some(1));
        rewrite_info(&mut two, 20, &[0x77]);
        let blob = two.save_state();
        // A state from a disk with more sides: its side 1 is not here, and its
        // wire must not land on side 0.
        let mut one = make_device(1);
        one.load_state(&blob).expect("the overlap loads");
        assert_eq!(one.inserted_side, Some(0));
        assert_eq!(one.wire, build_side_wire(one.disk.side(0)));
        let again = one.save_state();
        one.load_state(&again)
            .expect("and saves a state that loads");
        // A side the state itself does not have is refused untouched.
        let at = blob.len() - two.wire_state_len - FDS_V6_FIXED_LEN;
        let side_at = at - FDS_V5_TAIL_LEN - FDS_V4_TAIL_LEN - 9;
        assert_eq!(blob[side_at], 1);
        let mut bad = blob;
        bad[side_at] = 2;
        let before = two.save_state();
        assert!(matches!(two.load_state(&bad), Err(MapperError::Invalid(_))));
        assert_eq!(two.save_state(), before);
    }

    #[test]
    fn a_disk_info_block_cut_short_keeps_the_old_side() {
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        let before = fds.disk_image_bytes();
        // Nothing after the first 30 bytes of block 1, even with a CRC there.
        fds.wire.truncate(FIRST_BLOCK_WIRE_PAYLOAD + 30);
        let crc = fds_block_crc(WIRE_START_MARK, &fds.wire[FIRST_BLOCK_WIRE_PAYLOAD..]);
        for tail in [&[][..], &crc.to_le_bytes()] {
            let mut cut = make_files_device(&[&[0xA1; 20]], &[]);
            cut.wire.clone_from(&fds.wire);
            cut.wire.extend_from_slice(tail);
            cut.wire_uncommitted = true;
            cut.set_disk_side(None);
            assert_eq!(cut.disk_image_bytes(), before);
        }
    }

    #[test]
    fn a_shorter_file_over_a_longer_one_keeps_the_files_after_it() {
        let mut long = [0xB2u8; 900];
        long[500..600].fill(0x00); // a run as long as a gap, then a mark
        long[600] = WIRE_START_MARK;
        long[601] = 0x02;
        let mut fds = make_files_device(&[&[0xA1; 20], &long, &[0xC3; 30]], &[]);
        bios_start(&mut fds);
        for len in [56, 2, 16, 21] {
            bios_read_block(&mut fds, len);
        }
        bios_write_block(&mut fds, &file_header(1, 9));
        bios_write_block(&mut fds, &[[0x04].as_slice(), &[0xE5; 9]].concat());
        fds.cpu_write(0x4025, 0x26);
        let image = fds.disk_image_bytes();
        let want = make_files_device(&[&[0xA1; 20], &[0xE5; 9], &[0xC3; 30]], &[]);
        assert!(image == want.disk_image_bytes(), "the third file is kept");
    }

    #[test]
    fn a_damaged_block_keeps_the_old_side() {
        // Each damages one block of a good write and leaves the rest readable.
        let device = || make_files_device(&[&[0xA1; 20], &[0xB2; 20], &[0xC3; 30]], &[]);
        let blocks = parse_wire_blocks(&device().wire);
        let before = device().disk_image_bytes();
        for (n, &(start, len)) in blocks.iter().enumerate() {
            for at in [
                start - 1,
                start,
                start + len - 1,
                start + len,
                start + len + 1,
            ] {
                let mut fds = device();
                fds.wire[at] ^= 0x41;
                fds.wire_uncommitted = true;
                fds.set_disk_side(None);
                assert!(fds.disk_image_bytes() == before, "block {n}, byte {at}");
            }
        }
        // A block with no CRC yet, whatever the old one left there.
        let mut fds = device();
        fds.block_write = BlockWrite::Broken;
        assert!(fds.side_from_wire().is_err());
    }

    #[test]
    fn a_disk_with_its_own_block_order_can_still_be_written() {
        // Two file-amount blocks: not the documented order, but this disk's.
        let mut side = make_files_device(&[&[0xA1; 20]], &[]).disk.side(0)[..58].to_vec();
        side.extend_from_slice(&[0x02, 0x00, 0x04]);
        side.resize(FDS_SIDE_LEN, 0x00);
        let mut fds = Fds::new(parse_fds(&side).unwrap(), &dummy_bios()).unwrap();
        rewrite_info(&mut fds, 20, &[0x77]);
        side[20] = 0x77;
        assert!(fds.disk_image_bytes() == side);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(300))]

        /// A block written whole is always finished, whatever is in it, with the
        /// CRC sent by the controller or by the program as data. Otherwise a good
        /// save would be refused.
        #[test]
        fn a_whole_block_is_always_finished(
            data in proptest::collection::vec(proptest::prelude::any::<u8>(), 20),
            own_crc in proptest::prelude::any::<bool>(),
        ) {
            let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
            bios_start(&mut fds);
            for len in [56, 2, 16] {
                bios_read_block(&mut fds, len);
            }
            let block = [&[0x04], &data[..]].concat();
            if own_crc {
                let crc = fds_block_crc(WIRE_START_MARK, &block).to_le_bytes();
                send_block(&mut fds, &[&block[..], &crc].concat());
            } else {
                bios_write_block(&mut fds, &block);
            }
            fds.cpu_write(0x4025, 0x26);
            proptest::prop_assert_eq!(fds.block_write, BlockWrite::Closed);
            proptest::prop_assert_eq!(fds.take_disk_save_refusal(), None);
            proptest::prop_assert_eq!(&fds.disk.side(0)[75..95], &data[..]);
        }

        /// Whatever a program makes of a disk-info block, the saved image loads:
        /// side A keeps the signature that `parse_fds` looks for.
        #[test]
        fn an_accepted_image_always_loads(
            at in 1usize..56,
            byte in proptest::prelude::any::<u8>(),
            side in 0usize..2,
        ) {
            let mut fds = make_device(2);
            fds.set_disk_side(Some(side));
            let before = fds.disk_image_bytes();
            rewrite_info(&mut fds, at, &[byte]);
            fds.cpu_write(0x4025, 0x26);
            let after = fds.disk_image_bytes();
            proptest::prop_assert!(parse_fds(&after).is_ok());
            // Only a lost signature is refused, and only where it is looked for.
            let mut want = before.clone();
            want[side * FDS_SIDE_LEN + at] = byte;
            let kept = side == 1 || parse_fds(&want).is_ok();
            proptest::prop_assert_eq!(fds.take_disk_save_refusal().is_none(), kept);
            proptest::prop_assert!(after == if kept { want } else { before }, "the image");
        }

        /// Whole blocks lost here and there, among files that may be empty: an
        /// accepted image holds exactly the blocks the disk does.
        #[test]
        fn lost_blocks_never_mix_up_the_rest(
            sizes in proptest::collection::vec(0usize..4, 1..7),
            hits in proptest::collection::vec(0u8..6, 14),
            count in 0u8..7,
        ) {
            let data: Vec<Vec<u8>> = sizes.iter().map(|&n| vec![0x04; n * 12]).collect();
            let files: Vec<&[u8]> = data.iter().map(|d| &d[..]).collect();
            let mut fds = make_files_device(&files, &[]);
            for (n, (start, len)) in parse_wire_blocks(&fds.wire).into_iter().enumerate().skip(1) {
                match hits[n - 1] {
                    _ if n == 1 => {
                        let crc = fds_block_crc(WIRE_START_MARK, &[0x02, count]).to_le_bytes();
                        fds.wire[start..start + 4].copy_from_slice(&[0x02, count, crc[0], crc[1]]);
                    }
                    0 => fds.wire[start + len - 1] ^= 0x55,
                    1 => fds.wire[start - 1] = 0x00,
                    2 => fds.wire[start - 1..start + len + 2].fill(0x00),
                    _ => {}
                }
            }
            if let Ok(side) = fds.side_from_wire() {
                let (read, wire) = (parse_side_blocks(&side), whole_wire_blocks(&fds.wire));
                proptest::prop_assert_eq!(payloads(&side, &read), payloads(&fds.wire, &wire));
            }
        }

        /// Whatever is on the wire, reading it back gives a whole side or leaves
        /// the old one alone, and a whole side still has every file the damage
        /// did not touch.
        #[test]
        fn a_damaged_wire_gives_a_whole_side_or_none(
            edits in proptest::collection::vec(
                (4_800usize..6_800, 1usize..400, 0u8..4, proptest::prelude::any::<u8>()), 0..4),
            cut in proptest::option::of(0usize..6_800),
            write_open in proptest::prelude::any::<bool>(),
        ) {
            let files: [&[u8]; 6] =
                [&[0xA1; 200], &[], &[0x00; 300], &[0x80; 64], &[], &[0xC3; 30]];
            let mut fds = make_files_device(&files, &[0x77; 5]);
            let old = fds.disk.side(0).to_vec();
            let pristine = fds.wire.clone();
            for (at, len, kind, byte) in edits {
                let end = (at + len).min(fds.wire.len());
                let at = at.min(end);
                match kind {
                    0 => fds.wire[at..end].fill(0x00),
                    1 => fds.wire[at..end].fill(byte),
                    // A whole block moved here, and the wire shifted.
                    2 => fds.wire.copy_within(4_902..4_902 + (end - at), at),
                    _ => fds.wire.rotate_left(len % 7),
                }
            }
            if let Some(cut) = cut {
                fds.wire.truncate(cut);
            }
            if write_open {
                fds.block_write = BlockWrite::Broken;
            }
            let damaged = fds.wire.clone();
            let read = fds.side_from_wire();
            fds.wire_uncommitted = true;
            fds.set_disk_side(None);
            let Ok(side) = read else {
                proptest::prop_assert!(fds.disk.side(0) == &old[..], "untouched");
                return Ok(());
            };
            proptest::prop_assert!(!write_open);
            proptest::prop_assert!(fds.disk.side(0) == &side[..]);
            proptest::prop_assert!(parse_fds(&fds.disk_image_bytes()).is_ok());
            // Whole: a fresh insert of it reads as the same blocks, in order.
            let blocks = parse_side_blocks(&side);
            let codes: Vec<u8> = blocks.iter().map(|&(at, _)| side[at]).collect();
            proptest::prop_assert!(in_disk_order(&codes) && blocks[0].1 == 56);
            let count = usize::from(side[57]);
            proptest::prop_assert!(whole_files(&codes) >= count.min(6));
            proptest::prop_assert_eq!(payloads(&side, &blocks), payloads(&damaged, &whole_wire_blocks(&damaged)));
            let whole = whole_wire_blocks(&build_side_wire(&side));
            proptest::prop_assert_eq!(whole.len(), blocks.len());
            // Nothing is dropped that the damage left alone.
            let places = parse_wire_blocks(&pristine);
            for pair in places[2..].chunks(2) {
                let span = pair[0].0 - 1 - WIRE_BLOCK_GAP..pair[1].0 + pair[1].1 + 2;
                if damaged.get(span.clone()) == pristine.get(span) {
                    let file = [&pristine[pair[0].0..][..16], &pristine[pair[1].0..][..pair[1].1]]
                        .concat();
                    proptest::prop_assert!(side.windows(file.len()).any(|w| w == file));
                }
            }
        }
    }

    #[test]
    fn whole_blocks_are_not_made_up_from_damage() {
        let with_crc = |block: &[u8]| {
            let crc = fds_block_crc(WIRE_START_MARK, block).to_le_bytes();
            [&[WIRE_START_MARK], block, &crc].concat()
        };
        let count = with_crc(&[0x02, 0x01]);
        let gap = [0x00; WIRE_MIN_GAP];
        // A mark inside leftover data is data. After the shortest gap it counts.
        let mut wire = [&count[..], &[0xAA, 0x00], &count].concat();
        assert_eq!(whole_wire_blocks(&wire), [(1, 2)]);
        wire.extend_from_slice(&gap);
        wire.extend_from_slice(&count);
        assert_eq!(whole_wire_blocks(&wire), [(1, 2), (wire.len() - 4, 2)]);
        // Two files of one size: the first one's data and the second one's
        // header are damaged. The second one's data does not go to the first.
        let header = with_crc(&file_header(0, 2));
        let data = with_crc(&[0x04, 0x0B, 0x0B]);
        let wire = [&header[..], &gap, &[0xAA], &gap, &data].concat();
        assert_eq!(whole_wire_blocks(&wire), [(1, 16)]);
    }

    #[test]
    fn the_wire_length_is_known_without_building_it() {
        let empty = vec![0u8; FDS_SIDE_LEN];
        let files = make_files_device(&[&[0xA1; 20], &[0xB2; 9]], &[]);
        for side in [&empty[..], files.disk.side(0)] {
            let wire = build_side_wire(side);
            assert_eq!(side_wire_len(&parse_side_blocks(side)), wire.len());
        }
    }

    #[test]
    fn clearing_4023_d0_resets_4026_and_locks_it() {
        // TakuikaNinja's monitor session on a Twin Famicom (forum thread 26313):
        // what was written, then what $4033 read.
        let mut fds = make_device(1);
        assert_eq!(fds.cpu_read(0x4033), 0xFF, "as at power-on");
        enable_disk_io(&mut fds);
        for (addr, value, want) in [
            (0x4026u16, 0x00u8, 0x80u8),
            (0x4023, 0x00, 0xFF),
            (0x4026, 0x55, 0xFF),
            (0x4023, 0x83, 0xFF),
            (0x4026, 0xAA, 0xAA),
            (0x4026, 0x75, 0xF5),
        ] {
            fds.cpu_write(addr, value);
            assert_eq!(fds.cpu_read(0x4033), want, "${addr:04X} = {value:02X}");
        }
        // $4024 takes no write then either.
        fds.cpu_write(0x4024, 0x11);
        fds.cpu_write(0x4023, 0x00);
        fds.cpu_write(0x4024, 0x22);
        assert_eq!(fds.write_data, 0x11);
    }

    #[cfg(feature = "mapper-audio")]
    #[test]
    fn a_wave_that_steps_over_position_0_latches_no_gain() {
        let mut fds = playing(63);
        fds.audio.wave_pitch = 0x2000; // two table steps a tick, from position 1
        fds.cpu_write(0x4080, 0x90);
        run_cycles(&mut fds, 16 * 64);
        assert_eq!(fds.audio.wave_acc >> 18, 1, "twice round the table");
        assert_eq!(fds.mix_audio(), full_scale(32), "the old gain");
    }

    #[test]
    fn a_restored_volume_latch_is_checked_and_held_in_reset() {
        let mut fds = make_device(1);
        let mut blob = fds.save_state();
        let at = blob.len() - fds.wire_state_len - 9;
        let before = blob.clone();
        blob[at] = 0x40;
        assert!(matches!(
            fds.load_state(&blob),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(fds.save_state(), before, "refused untouched");
        // The sound registers are off here, which forces the gain to 0.
        blob[at] = 0x20;
        fds.load_state(&blob).expect("a 6-bit gain loads");
        assert_eq!(fds.audio.vol_out, 0);
    }

    #[test]
    fn a_legacy_gain_wider_than_its_register_still_saves() {
        // The gains are 6 bits. A wider one in a v5 blob became a v6 state that
        // this core then refused.
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        let mut blob = legacy_blob(&fds, 5);
        let audio_at = 1 + PRG_RAM_LEN + CHR_RAM_LEN + 4 + 4 + 2 + 2 + 4 + 4 + 2;
        let gain_at = audio_at + FdsAudio::TAIL_LEN - 12;
        blob[gain_at] = 0xE1;
        fds.load_state(&blob).expect("a v5 blob loads");
        assert_eq!((fds.audio.vol_gain, fds.audio.vol_out), (0x21, 0x21));
        run_cycles(&mut fds, 20);
        let again = fds.save_state();
        fds.load_state(&again).expect("its own state loads");
    }

    #[test]
    fn protecting_a_disk_in_mid_write_does_not_finish_the_block() {
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        fds.cpu_write(0x4025, 0x61);
        fds.cpu_write(0x4024, 0x80);
        run_cycles(&mut fds, DISK_BYTE_CYCLES);
        assert_eq!(fds.block_write, BlockWrite::Open);
        fds.set_disk_write_protected(true);
        run_cycles(&mut fds, DISK_BYTE_CYCLES);
        assert_eq!(fds.block_write, BlockWrite::Open, "still half a block");
    }

    #[test]
    fn a_frame_timer_with_the_motor_off_leaves_the_disk_alone() {
        // $4025 = $E2: the byte-transfer IRQ in write mode, motor off, which some
        // programs time frames with. The flag runs; the disk does not turn.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        fds.cpu_write(0x4023, 0x83);
        fds.cpu_write(0x4025, 0xE2);
        for _ in 0..20_000 {
            run_cycles(&mut fds, DISK_BYTE_CYCLES);
            assert!(fds.irq_pending());
            fds.cpu_write(0x4024, 0xFF);
        }
        assert!(!fds.disk_is_dirty() && !fds.wire_edited);
        assert_eq!(fds.head, 0);
        let blocks = bios_read_side(&mut fds, &[56, 2, 16, 21]);
        assert_eq!(blocks[3][1..], [0xA1; 20]);
        assert!(!fds.disk_is_dirty());
    }

    /// Write `block` the BIOS's way but with `gap` zero bytes before its mark,
    /// and say whether the BIOS would call it written: no end of head after the
    /// data ($4030.6, error 29), and the drive still ready after the CRC
    /// ($4032.1, error 30).
    fn write_block_after(fds: &mut Fds, gap: usize, block: &[u8]) -> bool {
        fds.cpu_write(0x4025, 0x21);
        run_cycles(fds, (gap as u32 - 1) * DISK_BYTE_CYCLES);
        fds.cpu_write(0x4024, 0x00);
        fds.cpu_write(0x4025, 0x61);
        for &b in core::iter::once(&WIRE_START_MARK).chain(block) {
            wait_flag(fds);
            fds.cpu_write(0x4024, b);
        }
        wait_flag(fds);
        let room = fds.cpu_read(0x4030) & 0x40 == 0;
        fds.cpu_write(0x4024, 0x5A);
        fds.cpu_write(0x4025, 0x71);
        run_cycles(fds, 890);
        let ready = fds.cpu_read(0x4032) & 0x02 == 0;
        fds.cpu_write(0x4025, 0x25);
        room && ready
    }

    #[test]
    fn a_save_on_a_nearly_full_disk_is_kept_or_fails_in_sight() {
        // Never "saved" and then gone: if the BIOS would report success, the
        // image has the file and a fresh insert reads it back.
        let (mut kept, mut failed) = (0, 0);
        for (files, size) in [
            (1usize, 60_000usize),
            (1, 65_000),
            (1, 65_400),
            (2, 32_600),
            (15, 4_060),
            (60, 900),
            (200, 150),
            (255, 200),
        ] {
            let data = vec![0xA1u8; size];
            let device = || make_files_device(&vec![&data[..]; files], &[]);
            let end = parse_wire_blocks(&device().wire).last().unwrap().0 + 1 + size + 2;
            for extra in [1usize, 60, 1_000, 6_000] {
                for gap in [WIRE_MIN_GAP, WIRE_BLOCK_GAP] {
                    let what = format!("{files} of {size}, {extra} more after {gap}");
                    let mut fds = device();
                    let length = fds.save_state().len();
                    bios_start(&mut fds);
                    seek_head(&mut fds, end);
                    let mut block = vec![0xE5u8; 1 + extra];
                    block[0] = 0x04;
                    let header = file_header(files as u8, extra as u16);
                    let told = write_block_after(&mut fds, gap, &header)
                        && write_block_after(&mut fds, gap, &block);
                    fds.cpu_write(0x4025, 0x26);
                    assert_eq!(fds.save_state().len(), length, "{what}");
                    if !told {
                        failed += 1;
                        continue;
                    }
                    kept += 1;
                    assert_eq!(fds.take_disk_save_refusal(), None, "{what}");
                    let image = parse_fds(&fds.disk_image_bytes()).unwrap();
                    let blocks = parse_side_blocks(image.side(0));
                    let &(at, len) = blocks.last().unwrap();
                    assert!(image.side(0)[at..at + len] == block[..], "{what}");
                    let wire = build_side_wire(image.side(0));
                    assert_eq!(whole_wire_blocks(&wire).len(), blocks.len(), "{what}");
                }
            }
        }
        assert!(kept > 10 && failed > 10, "{kept} kept, {failed} failed");
    }

    #[test]
    fn a_disk_written_with_short_gaps_fits_again() {
        // 560 small files one zero byte apart: with the usual gaps they would
        // need twice the disk, and the state would outgrow its buffer.
        let mut fds = make_files_device(&[&[0xA1; 1]], &[]);
        let mut wire = fds.wire[..parse_wire_blocks(&fds.wire)[2].0 - 1].to_vec();
        for n in 0..560u16 {
            for block in [&file_header(n as u8, 1)[..], &[0x04, n as u8]] {
                wire.push(WIRE_START_MARK);
                wire.extend_from_slice(block);
                wire.extend_from_slice(&fds_block_crc(WIRE_START_MARK, block).to_le_bytes());
                wire.push(0x00);
            }
        }
        fds.wire = wire;
        let side = fds.side_from_wire().expect("a whole side");
        let blocks = parse_side_blocks(&side);
        assert_eq!(blocks.len(), 2 + 2 * 560);
        let again = build_side_wire(&side);
        assert!(again.len() <= fds.wire_state_len);
        assert_eq!(again.len(), side_wire_len(&blocks));
        assert_eq!(whole_wire_blocks(&again).len(), blocks.len());
    }

    #[test]
    fn a_file_over_foreign_bytes_is_kept() {
        // Bytes after the last block that no block code explains. A file added
        // over part of them must not leave one behind that reads as a block; the
        // rest of them goes then, not the save.
        for next in [0x77u8, 0x02] {
            let mut tail = [0x77u8; 40];
            tail[26] = next;
            let mut fds = make_files_device(&[&[0xA1; 20]], &tail);
            bios_start(&mut fds);
            for len in [56, 2, 16, 21] {
                bios_read_block(&mut fds, len);
            }
            bios_write_block(&mut fds, &file_header(1, 9));
            bios_write_block(&mut fds, &[[0x04].as_slice(), &[0xE5; 9]].concat());
            fds.cpu_write(0x4025, 0x26);
            let side = fds.disk.side(0);
            let &(at, len) = parse_side_blocks(side).last().unwrap();
            assert_eq!(side[at + 1..at + len], [0xE5; 9], "{next:02X}");
            assert_eq!(side[at + len], if next == 0x02 { 0 } else { next });
        }
    }

    #[test]
    fn a_disk_that_counts_data_without_a_header_does_not_lose_it() {
        // One file by its count, and that is a data block alone. Damaged, it is a loss,
        // though what is left has the documented order.
        let mut side = make_files_device(&[], &[]).disk.side(0)[..56].to_vec();
        side.extend_from_slice(&[0x02, 0x01, 0x04]);
        side.resize(FDS_SIDE_LEN, 0x00);
        let mut fds = Fds::new(parse_fds(&side).unwrap(), &dummy_bios()).unwrap();
        assert_eq!(fds.side_from_wire().as_deref(), Ok(&side[..]));
        let lone = whole_wire_blocks(&fds.wire)[2].0;
        fds.wire[lone] = 0x00;
        assert_eq!(whole_wire_blocks(&fds.wire).len(), 2, "fixture");
        assert!(fds.side_from_wire().is_err());
    }

    #[test]
    fn a_disk_with_its_own_block_order_can_take_a_new_file() {
        let mut side = make_files_device(&[&[0xA1; 20]], &[]).disk.side(0)[..58].to_vec();
        side.extend_from_slice(&[0x02, 0x00, 0x04]);
        side.resize(FDS_SIDE_LEN, 0x00);
        let mut fds = Fds::new(parse_fds(&side).unwrap(), &dummy_bios()).unwrap();
        bios_start(&mut fds);
        for len in [56, 2, 2, 1] {
            bios_read_block(&mut fds, len);
        }
        bios_write_block(&mut fds, &file_header(1, 2));
        bios_write_block(&mut fds, &[0x04, 0x0B, 0x0C]);
        fds.cpu_write(0x4025, 0x26);
        assert_eq!(fds.take_disk_save_refusal(), None);
        assert_eq!(fds.disk.side(0)[61 + 16..][..3], [0x04, 0x0B, 0x0C]);
    }

    /// Start a block at the old file-amount block and send `bytes` after the
    /// start mark, stopping once the last of them is on the disk.
    fn send_block(fds: &mut Fds, bytes: &[u8]) {
        fds.cpu_write(0x4025, 0x21);
        delay_ms(fds, 10);
        fds.cpu_write(0x4024, 0x00);
        fds.cpu_write(0x4025, 0x61);
        for &b in core::iter::once(&WIRE_START_MARK).chain(bytes) {
            wait_flag(fds);
            fds.cpu_write(0x4024, b);
        }
        wait_flag(fds);
        fds.cpu_write(0x4024, 0x00);
    }

    #[test]
    fn a_block_is_finished_by_both_bytes_of_its_crc() {
        let device = || {
            let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
            bios_start(&mut fds);
            bios_read_block(&mut fds, 56);
            fds
        };
        // A CRC with a zero high byte: the register is empty after the low one.
        let count = (0..=0xFFu8)
            .find(|&n| fds_block_crc(WIRE_START_MARK, &[0x02, n]) < 0x100)
            .expect("one of 256");
        let mut fds = device();
        send_block(&mut fds, &[0x02, count]);
        assert_eq!(fds.block_write, BlockWrite::Open);
        fds.cpu_write(0x4025, 0x71);
        run_cycles(&mut fds, DISK_BYTE_CYCLES);
        assert_eq!((fds.crc, fds.block_write), (0, BlockWrite::HalfCrc));
        run_cycles(&mut fds, DISK_BYTE_CYCLES);
        assert_eq!(fds.block_write, BlockWrite::Closed);
        // The zeros after it do not open it again, and leaving the write does not
        // break it.
        run_cycles(&mut fds, 4 * DISK_BYTE_CYCLES);
        fds.cpu_write(0x4025, 0x25);
        assert_eq!(fds.block_write, BlockWrite::Closed);

        // A CRC byte that ran off the disk was not written.
        let mut fds = device();
        send_block(&mut fds, &[0x02, count]);
        fds.cpu_write(0x4025, 0x71);
        run_cycles(&mut fds, DISK_BYTE_CYCLES);
        seek_head(&mut fds, WIRE_CAPACITY);
        run_cycles(&mut fds, 2 * DISK_BYTE_CYCLES);
        assert_eq!(fds.cpu_read(0x4030) & 0x40, 0x40, "in sight");
        fds.cpu_write(0x4025, 0x26);
        assert_eq!(fds.block_write, BlockWrite::Broken);

        // A register that passes through 0 inside a block finishes nothing.
        let mut fds = device();
        let before = fds.disk_image_bytes();
        let mut bytes = file_header(7, 20)[..8].to_vec();
        bytes.extend(fds_block_crc(WIRE_START_MARK, &bytes).to_le_bytes());
        send_block(&mut fds, &bytes);
        assert_eq!((fds.crc, fds.block_write), (0, BlockWrite::Open));
        fds.set_disk_side(None);
        assert_eq!(fds.disk_image_bytes(), before);

        // After a block given up, the zeros of the next gap do not finish it.
        // The next whole block does.
        let mut fds = device();
        send_block(&mut fds, &[0x02]);
        fds.cpu_write(0x4025, 0x21);
        assert_eq!(fds.block_write, BlockWrite::Broken);
        fds.cpu_write(0x4024, 0x00);
        fds.cpu_write(0x4025, 0x61);
        run_cycles(&mut fds, 3 * DISK_BYTE_CYCLES);
        fds.cpu_write(0x4025, 0x21);
        assert_eq!(fds.block_write, BlockWrite::Broken);
        bios_write_block(&mut fds, &[0x02, 0x01]);
        assert_eq!(fds.block_write, BlockWrite::Closed);
    }

    #[test]
    fn a_refused_write_is_reported_once() {
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        send_block(&mut fds, &[0x02]);
        for _ in 0..3 {
            fds.cpu_write(0x4025, 0x26);
            fds.cpu_write(0x4025, 0x25);
        }
        assert!(fds.take_disk_save_refusal().is_some());
        fds.cpu_write(0x4025, 0x26);
        assert_eq!(fds.take_disk_save_refusal(), None, "told already");
        // Repaired, it is taken, and nothing is reported.
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        bios_write_block(&mut fds, &[0x02, 0x00]);
        fds.cpu_write(0x4025, 0x26);
        assert_eq!(fds.take_disk_save_refusal(), None);
        assert_eq!(fds.disk.side(0)[57], 0x00);
    }

    /// v3.8.2 (`T-FDS-REFUSAL-REPORT`): a game closed with the motor still on
    /// has a reason too, and asking for it saves nothing and loses nothing.
    #[test]
    fn a_disk_that_goes_with_the_motor_on_says_why() {
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        fds.note_disk_going();
        assert_eq!(fds.take_disk_save_refusal(), None, "nothing was written");
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        send_block(&mut fds, &[0x02]);
        assert_eq!(fds.take_disk_save_refusal(), None, "it may yet go on");
        fds.clear_disk_dirty();
        let (image, state) = (fds.disk_image_bytes(), fds.save_state());
        fds.note_disk_going();
        fds.note_disk_going();
        assert_eq!(
            fds.take_disk_save_refusal(),
            Some("the game stopped in the middle of a block")
        );
        assert!(fds.disk_image_bytes() == image && fds.save_state() == state);
        assert!(!fds.disk_is_dirty(), "asking is no write");
        // Told once, also when the drive then stops.
        fds.note_disk_going();
        fds.cpu_write(0x4025, 0x26);
        assert_eq!(fds.take_disk_save_refusal(), None, "told already");

        // A block that was finished is in the image: nothing to say.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        bios_write_block(&mut fds, &[0x02, 0x00]);
        fds.note_disk_going();
        assert_eq!(fds.take_disk_save_refusal(), None);
    }

    /// v3.8.2: the report survives a step back over frames the host discards,
    /// and what those frames reported does not.
    #[test]
    fn a_report_is_carried_around_discarded_frames() {
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        send_block(&mut fds, &[0x02]);
        let (state, at) = (fds.save_state(), fds.disk_refusal());
        fds.cpu_write(0x4025, 0x26);
        fds.load_state(&state).unwrap();
        fds.set_disk_refusal(at);
        assert_eq!(fds.take_disk_save_refusal(), None, "that stop never was");

        fds.cpu_write(0x4025, 0x26);
        let (state, at) = (fds.save_state(), fds.disk_refusal());
        fds.load_state(&state).unwrap();
        fds.set_disk_refusal(at);
        assert!(fds.take_disk_save_refusal().is_some(), "not read yet");
        // Told, and the drive stops again behind another step back.
        let (state, at) = (fds.save_state(), fds.disk_refusal());
        fds.load_state(&state).unwrap();
        fds.set_disk_refusal(at);
        fds.cpu_write(0x4025, 0x25);
        fds.cpu_write(0x4025, 0x26);
        assert_eq!(fds.take_disk_save_refusal(), None, "told already");
    }

    #[test]
    fn positions_from_a_state_stay_on_the_disk() {
        // Every position a state carries, at the u32's end: all of `usize` on a
        // 32-bit target, where adding to one overflows. The drive must go on
        // from there, reading and writing.
        let source = make_files_device(&[&[0xA1; 20]], &[]);
        let head_at = 1 + PRG_RAM_LEN + CHR_RAM_LEN + 4;
        let v6 = source.save_state();
        let base = head_at + 4 + 2 + 2 + 4 + 4 + 2;
        let rewind_at = Fds::v4_blob_len(&v6, base).unwrap() - 4;
        for mut blob in [v6, legacy_blob(&source, 5), legacy_blob(&source, 4)] {
            for at in [head_at, rewind_at] {
                blob[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            }
            for control in [0x65u8, 0x61, 0x21] {
                let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
                fds.load_state(&blob).expect("the blob loads");
                let wire = fds.wire.len();
                assert!(fds.head <= wire);
                assert!(fds.pre_rewind_head <= fds.wire_state_len);
                fds.set_analog_head_seek(true);
                fds.cpu_write(0x4023, 0x83);
                fds.cpu_write(0x4025, control);
                settle_drive(&mut fds);
                run_cycles(&mut fds, 400 * DISK_BYTE_CYCLES);
                fds.cpu_write(0x4025, 0x26);
                fds.cpu_write(0x4025, 0x25);
                let again = fds.save_state();
                fds.load_state(&again).expect("its own state loads");
            }
        }
    }

    #[test]
    fn a_legacy_head_stays_in_a_gap_that_got_shorter() {
        // So many files that the usual gaps do not fit: today's are shorter than
        // the 100 bytes of v5.
        let data = [0xA1u8; 60];
        let fds = make_files_device(&vec![&data[..]; 255], &[]);
        let side = fds.disk.side(0);
        let blocks = parse_wire_blocks(&fds.wire);
        let gap = WireGaps::of(&parse_side_blocks(side)).between;
        assert!(gap < LEGACY_WIRE_GAPS.1, "fixture: {gap}");
        // The v5 gap after block 1 began at 200 + 1 + 56 + 2.
        for into in [0, gap, gap + 1, 99] {
            let head = translate_legacy_head(side, 259 + into);
            assert_eq!(head, blocks[0].0 + 58 + into.min(gap), "{into} bytes in");
            assert!(head < blocks[1].0, "before the mark's block");
        }
    }

    #[test]
    fn a_loaded_state_brings_no_refusal_and_no_longer_wire() {
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        let clean = fds.save_state();
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        send_block(&mut fds, &[0x02]);
        fds.cpu_write(0x4025, 0x26);
        assert!(fds.refusal.is_some());
        fds.load_state(&clean).unwrap();
        assert_eq!(fds.take_disk_save_refusal(), None, "from the other run");
        // A wire longer than this device makes room for.
        let mut long = make_files_device(&[&[0xA1; 20]], &[]);
        long.wire.resize(fds.wire_state_len + 1, 0x00);
        long.wire_edited = true;
        let blob = long.save_state();
        assert!(matches!(
            fds.load_state(&blob),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(fds.save_state(), clean, "refused untouched");
        // Nor sides that would build one: the state then outgrows the device's as
        // soon as the drive writes.
        let many = make_files_device(&[], &[0x02, 0x00].repeat(30_000));
        assert!(many.wire.len() > fds.wire_state_len, "fixture");
        fds.load_state(&legacy_blob(&many, 5)).unwrap();
        fds.cpu_write(0x4023, 0x83);
        fds.cpu_write(0x4025, 0x26);
        fds.cpu_write(0x4025, 0x61);
        settle_drive(&mut fds);
        run_cycles(&mut fds, 10 * DISK_BYTE_CYCLES);
        assert!(fds.wire_edited, "fixture");
        assert_eq!(fds.save_state().len(), clean.len());
    }

    #[test]
    fn a_finished_write_marks_the_disk_again() {
        // See `fds_autosave.rs` in `rustynes-core` for the whole path.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        send_block(&mut fds, &[0x02, 0x00]);
        fds.cpu_write(0x4025, 0x71);
        run_cycles(&mut fds, 890);
        fds.clear_disk_dirty();
        fds.cpu_write(0x4025, 0x25);
        assert!(fds.disk_is_dirty());
        assert_eq!(fds.disk_image_bytes()[57], 0x00);
        // Saved now, it stays clean while the drive reads on.
        fds.clear_disk_dirty();
        bios_read_block(&mut fds, 16);
        assert!(!fds.disk_is_dirty());
    }

    #[test]
    fn a_disk_change_in_mid_write_leaves_the_new_side_alone() {
        // Swap, or take the disk out and put the other in, at each phase of the
        // block that replaces the file-amount block. The program goes on writing.
        for phase in 0..7 {
            for eject in [false, true] {
                let what = format!("phase {phase}, eject {eject}");
                let side = make_files_device(&[&[0xA1; 20]], &[])
                    .disk
                    .side(0)
                    .repeat(2);
                let mut fds = Fds::new(parse_fds(&side).unwrap(), &dummy_bios()).unwrap();
                let old = fds.disk_image_bytes();
                let mut new = old.clone();
                new[57] = 0x00;
                bios_start(&mut fds);
                bios_read_block(&mut fds, 56);
                fds.cpu_write(0x4025, 0x21);
                delay_ms(&mut fds, if phase == 0 { 1 } else { 10 });
                if phase > 1 {
                    fds.cpu_write(0x4024, 0x00);
                    fds.cpu_write(0x4025, 0x61);
                    for &b in [WIRE_START_MARK, 0x02, new[57]].iter().take(phase - 1) {
                        wait_flag(&mut fds);
                        fds.cpu_write(0x4024, b);
                    }
                    wait_flag(&mut fds);
                }
                if phase > 4 {
                    fds.cpu_write(0x4025, 0x71);
                    run_cycles(&mut fds, (phase as u32 - 4) * DISK_BYTE_CYCLES);
                }
                if eject {
                    fds.set_disk_side(None);
                    assert_eq!(fds.transfer, TransferState::Idle, "{what}");
                    run_cycles(&mut fds, 20 * DISK_BYTE_CYCLES);
                    assert!(!fds.end_of_head, "{what}");
                }
                fds.set_disk_side(Some(1));
                let side = fds.disk.side(0);
                let (old, new) = (&old[..FDS_SIDE_LEN], &new[..FDS_SIDE_LEN]);
                assert!(side == old || side == new, "{what}: side A");
                assert_eq!(side == new, phase == 6, "{what}: side A is kept");
                fds.clear_disk_dirty();
                let (wire, before) = (fds.wire.clone(), fds.disk_image_bytes());
                let ready = INSERT_NOT_READY_CYCLES + 50 * DISK_BYTE_CYCLES;
                for _ in 0..ready / DISK_BYTE_CYCLES {
                    fds.cpu_write(0x4024, 0xE5);
                    run_cycles(&mut fds, DISK_BYTE_CYCLES);
                }
                assert_eq!(fds.insert_not_ready, 0, "fixture");
                assert!(fds.wire == wire && !fds.wire_edited, "{what}: the wire");
                assert_eq!(fds.cpu_read(0x4032) & 0x02, 0x02, "{what}: in sight");
                fds.cpu_write(0x4025, 0x26);
                assert!(fds.disk_image_bytes() == before, "{what}: the image");
                assert!(!fds.disk_is_dirty(), "{what}");
                // Started properly, the new side can be written.
                rewrite_info(&mut fds, 20, &[0x77]);
                assert_eq!(fds.disk_image_bytes()[FDS_SIDE_LEN + 20], 0x77, "{what}");
            }
        }
    }

    /// The wire position after `n` whole blocks.
    fn after_block(fds: &Fds, n: usize) -> usize {
        let (at, len) = whole_wire_blocks(&fds.wire)[n - 1];
        at + len + 2
    }

    /// Write file `n` (0 is the first) with `size` bytes over what is there, and
    /// stop the drive. Returns whether the BIOS would call it written, and whether
    /// the write ran over the start of the next file.
    fn rewrite_file(fds: &mut Fds, n: usize, size: usize, gap: usize) -> (bool, bool) {
        let next = whole_wire_blocks(&fds.wire).get(4 + 2 * n).map(|b| b.0 - 1);
        let at = after_block(fds, 2 + 2 * n);
        bios_start(fds);
        seek_head(fds, at);
        let mut block = vec![0xE5u8; 1 + size];
        block[0] = 0x04;
        let told = write_block_after(fds, gap, &file_header(n as u8, size as u16))
            && write_block_after(fds, gap, &block);
        let over = next.is_some_and(|next| fds.head > next);
        fds.cpu_write(0x4025, 0x26);
        (told, over)
    }

    #[test]
    fn only_the_files_count_against_the_room_of_a_side() {
        let data = vec![0xA1u8; 65_400];
        // Rewritten in place, as long as it was.
        let mut fds = make_files_device(&[&data], &[]);
        assert_eq!(rewrite_file(&mut fds, 0, 65_400, 121), (true, false));
        assert_eq!(fds.take_disk_save_refusal(), None);
        let written = &fds.disk.side(0)[75..][..65_400];
        assert!(written.iter().all(|&b| b == 0xE5));
        // 25 bytes are free: the last file that fits, and the first that does not.
        for (size, fits) in [(1, true), (8, true), (9, false)] {
            let mut fds = make_files_device(&[&data], &[]);
            assert_eq!(rewrite_file(&mut fds, 1, size, 121).0, fits, "{size}");
            let side = fds.disk.side(0);
            let blocks = parse_side_blocks(side);
            assert_eq!(blocks.len(), if fits { 6 } else { 4 }, "{size}");
            let untouched = make_files_device(&[&data], &[]).disk.side(0).to_vec();
            assert!(fits || side == untouched, "{size}");
        }
    }

    #[test]
    fn a_file_grown_in_the_middle_counts_the_files_after_it() {
        // Shrink the first file, fill the room with a third, and grow the first
        // back into its old place. The disk has room for that; the file has not.
        let device = || {
            let mut fds = make_files_device(&[&[0xA1; 800], &vec![0xB2; 60_000]], &[]);
            assert_eq!(rewrite_file(&mut fds, 0, 10, 121), (true, false));
            assert_eq!(rewrite_file(&mut fds, 2, 5_300, 121), (true, false));
            assert_eq!(fds.take_disk_save_refusal(), None);
            fds
        };
        // 58 + 3 * 17 + 10 + 60,000 + 5,300 is 81 short of the 65,500.
        for (size, fits) in [(91, true), (92, false), (800, false)] {
            let mut fds = device();
            let before = fds.disk_image_bytes();
            assert_eq!(rewrite_file(&mut fds, 0, size, 121).0, fits, "{size}");
            let refusal = fds.take_disk_save_refusal();
            assert_eq!(refusal.is_none(), fits, "{size}");
            assert_eq!(fds.disk_image_bytes() == before, !fits, "{size}");
        }
        // A program that sends the CRC itself sees it when the write ends.
        let mut fds = device();
        let at = after_block(&fds, 2);
        bios_start(&mut fds);
        seek_head(&mut fds, at);
        assert!(write_block_after(&mut fds, 121, &file_header(0, 800)));
        let mut block = vec![0xE5u8; 801];
        block[0] = 0x04;
        let crc = fds_block_crc(WIRE_START_MARK, &block).to_le_bytes();
        send_block(&mut fds, &[&block[..], &crc].concat());
        assert_eq!(fds.cpu_read(0x4030) & 0x40, 0, "fixture: not by the disk");
        fds.cpu_write(0x4025, 0x25);
        assert_eq!(fds.cpu_read(0x4030) & 0x40, 0x40);
        // Data that runs off the disk leaves its block unfinished, whatever the
        // emptied CRC register says.
        let mut fds = device();
        bios_start(&mut fds);
        seek_head(&mut fds, WIRE_CAPACITY - 130);
        bios_write_block(&mut fds, &[0x04; 60]);
        assert_eq!(fds.block_write, BlockWrite::Broken);
    }

    #[test]
    fn a_rewritten_file_is_kept_or_fails_in_sight() {
        // Every file of several disks, larger and smaller, with the BIOS's gap and
        // the shortest one. "Written" and then refused happens in one case only:
        // the file ran over the start of the next one and the program left it at
        // that. A real disk has lost that file then.
        let (mut kept, mut failed, mut ran_over) = (0, 0, 0);
        for (files, size) in [
            (1usize, 65_400usize),
            (3, 400),
            (3, 21_700),
            (15, 4_290),
            (60, 900),
        ] {
            let data = vec![0xA1u8; size];
            for n in [0, files / 2, files - 1] {
                for new in [
                    1,
                    size / 2,
                    size,
                    size + 1,
                    size + 40,
                    size + 400,
                    size + 7_000,
                ] {
                    if new > usize::from(u16::MAX) {
                        continue; // no header can say so
                    }
                    for gap in [WIRE_MIN_GAP, WIRE_BLOCK_GAP] {
                        let what = format!("file {n} of {files}, {size} to {new} after {gap}");
                        let mut fds = make_files_device(&vec![&data[..]; files], &[]);
                        let before = fds.disk_image_bytes();
                        let (told, over) = rewrite_file(&mut fds, n, new, gap);
                        let refusal = fds.take_disk_save_refusal();
                        let after = fds.disk_image_bytes();
                        assert!(parse_fds(&after).is_ok(), "{what}");
                        if told && refusal.is_none() {
                            kept += 1;
                            let blocks = parse_side_blocks(&after);
                            assert!(blocks.len() >= 2 + 2 * files, "{what}");
                            let (at, len) = blocks[3 + 2 * n];
                            assert_eq!(len, 1 + new, "{what}");
                            assert!(after[at + 1..at + len].iter().all(|&b| b == 0xE5), "{what}");
                        } else if told {
                            ran_over += 1;
                            assert!(over, "{what}: {refusal:?}");
                            assert!(after == before, "{what}");
                        } else {
                            failed += 1;
                            assert!(refusal.is_some() && after == before, "{what}");
                        }
                    }
                }
            }
        }
        let seen = format!("{kept} kept, {failed} failed, {ran_over} ran over");
        assert!(kept > 50 && failed > 10 && ran_over > 10, "{seen}");
    }

    #[test]
    fn a_blank_side_takes_no_files_without_a_disk_info_block() {
        let mut image = synth_raw_side();
        image.resize(2 * FDS_SIDE_LEN, 0x00);
        let mut fds = Fds::new(parse_fds(&image).unwrap(), &dummy_bios()).unwrap();
        fds.set_disk_side(Some(1));
        bios_start(&mut fds);
        seek_head(&mut fds, 600);
        bios_write_block(&mut fds, &file_header(0, 1));
        bios_write_block(&mut fds, &[0x04, 0xE5]);
        fds.cpu_write(0x4025, 0x26);
        assert!(fds.take_disk_save_refusal().is_some());
        assert!(fds.disk.side(1).iter().all(|&b| b == 0));
    }

    #[test]
    fn restored_sound_registers_are_cut_to_their_width() {
        let mut fds = make_device(1);
        enable_sound_io(&mut fds);
        let mut blob = fds.save_state();
        let at = 1 + PRG_RAM_LEN + CHR_RAM_LEN + 4 + 4 + 2 + 2 + 4 + 4 + 2;
        // All of the tail but the prescaler, which is refused instead.
        blob[at..at + FdsAudio::TAIL_LEN].fill(0xFF);
        blob[at + FdsAudio::TAIL_LEN - 3] = 0;
        fds.load_state(&blob).unwrap();
        let a = &fds.audio;
        assert_eq!((a.wave_acc, a.mod_acc), (0x00FF_FFFF, 0x0003_FFFF));
        assert_eq!((a.wave_pitch, a.mod_pitch), (0x0FFF, 0x0FFF));
        assert_eq!((a.vol_env_speed, a.mod_env_speed), (0x3F, 0x3F));
        assert_eq!((a.wavetable[63], a.mod_table[31]), (0x3F, 0x07));
        assert_eq!((a.mod_counter, a.vol_gain, a.mod_gain), (-1, 0x3F, 0x3F));
        for addr in 0x4090..=0x4097 {
            fds.cpu_peek(addr);
        }
        run_cycles(&mut fds, 100);
        // A negative counter keeps its sign, and a positive one gains none.
        for (raw, want) in [(0x40, -64), (0xC0, -64), (0x3F, 63), (0xBF, 63)] {
            blob[at + 64 + 32 + 4 + 4 + 2 + 2 + 4 + 4 + 4] = raw;
            fds.load_state(&blob).unwrap();
            assert_eq!(fds.audio.mod_counter, want, "{raw:02X}");
        }
        // A wide accumulator set past the load, as the arithmetic sees it.
        fds.audio.mod_acc = u32::MAX;
        assert!(fds.audio.read_reg(0x4095).is_some());
    }

    /// What `blocks` hold, one after the other.
    fn payloads<'a>(bytes: &'a [u8], blocks: &[(usize, usize)]) -> Vec<&'a [u8]> {
        blocks
            .iter()
            .map(|&(at, len)| &bytes[at..at + len])
            .collect()
    }

    #[test]
    fn a_data_block_never_takes_another_files_header() {
        // The first file's data and the second one's header are damaged. The second
        // file is empty: its data block is the code alone, which is also the length
        // of a block whose header is unknown. Paired with the first file's header
        // it made the image swallow the third file.
        let files: [&[u8]; 3] = [&[0xA1; 20], &[], &[0xC3; 30]];
        let mut fds = make_files_device(&files, &[]);
        let before = fds.disk_image_bytes();
        let blocks = parse_wire_blocks(&fds.wire);
        fds.wire[blocks[3].0 + 5] ^= 0xFF;
        fds.wire[blocks[4].0 + 5] ^= 0xFF;
        let crc = fds_block_crc(WIRE_START_MARK, &[0x02, 0x02]).to_le_bytes();
        let count = blocks[1].0;
        fds.wire[count..count + 4].copy_from_slice(&[0x02, 0x02, crc[0], crc[1]]);
        let codes: Vec<u8> = whole_wire_blocks(&fds.wire)
            .iter()
            .map(|b| fds.wire[b.0])
            .collect();
        assert_eq!(codes, [0x01, 0x02, 0x03, 0x03, 0x04]);
        fds.wire_uncommitted = true;
        fds.set_disk_side(None);
        assert!(fds.take_disk_save_refusal().is_some());
        assert!(fds.disk_image_bytes() == before);
    }

    #[test]
    fn an_image_is_only_taken_if_it_reads_as_the_same_blocks() {
        // A disk with an order of its own: a count block between a header and its
        // empty data. The header now says 20 bytes, and damage follows it, so on
        // the disk the data block stands alone. In a file the 20 would count.
        let mut side = make_files_device(&[], &[]).disk.side(0)[..58].to_vec();
        side.extend_from_slice(&file_header(0, 0));
        side.extend_from_slice(&[0x02, 0x00, 0x04]);
        side.resize(FDS_SIDE_LEN, 0x00);
        let mut fds = Fds::new(parse_fds(&side).unwrap(), &dummy_bios()).unwrap();
        let header = parse_wire_blocks(&fds.wire)[2].0;
        let new = file_header(0, 20);
        fds.wire[header..header + 16].copy_from_slice(&new);
        let crc = fds_block_crc(WIRE_START_MARK, &new).to_le_bytes();
        fds.wire[header + 16..header + 18].copy_from_slice(&crc);
        fds.wire[header + 30] = 0x55;
        let blocks = whole_wire_blocks(&fds.wire);
        let lens: Vec<usize> = blocks.iter().map(|b| b.1).collect();
        assert_eq!(lens, [56, 2, 16, 2, 1], "fixture");
        assert_eq!(fds.side_from_wire(), Err("the blocks do not fit together"));
    }

    #[test]
    fn a_write_cut_short_keeps_the_blocks_finished_before_it() {
        for stop in 0..3 {
            let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
            let mut want = fds.disk_image_bytes();
            want[20] = 0x77;
            rewrite_info(&mut fds, 20, &[0x77]);
            fds.clear_disk_dirty();
            send_block(&mut fds, &[0x02]);
            assert!(fds.disk_image_bytes() == want, "while it runs");
            match stop {
                0 => fds.cpu_write(0x4025, 0x26),
                1 => fds.set_disk_side(None),
                _ => fds.cpu_write(0x4025, 0x25),
            }
            assert!(fds.disk_image_bytes() == want, "stopped by {stop}");
            assert_eq!(fds.take_disk_save_refusal().is_some(), stop < 2, "{stop}");
        }
        // Two blocks without leaving write mode in between.
        let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        send_block(&mut fds, &[0x02, 0x00]);
        fds.cpu_write(0x4025, 0x71);
        run_cycles(&mut fds, 2 * DISK_BYTE_CYCLES);
        fds.cpu_write(0x4025, 0x21);
        delay_ms(&mut fds, 12); // over the next header
        assert_eq!(fds.disk_image_bytes()[57], 0x00);
    }

    /// Send `blocks` one after the other without leaving write mode: the gap and the marks
    /// go out as data. The CRC comes from the controller (`$4025.D4`), or, with `own_crc`,
    /// from the program, as data too. Stops after the last byte sent.
    fn send_blocks_in_one_go(fds: &mut Fds, blocks: &[&[u8]], own_crc: bool, stop: usize) {
        fds.cpu_write(0x4025, 0x21);
        delay_ms(fds, 10);
        fds.cpu_write(0x4024, 0x00);
        fds.cpu_write(0x4025, 0x61);
        let send = |fds: &mut Fds, byte| {
            wait_flag(fds);
            fds.cpu_write(0x4024, byte);
        };
        for (n, block) in blocks.iter().enumerate() {
            let last = n + 1 == blocks.len();
            for _ in 0..if n == 0 { 0 } else { WIRE_BLOCK_GAP } {
                send(fds, 0x00);
            }
            let end = if last { stop } else { block.len() };
            for &b in core::iter::once(&WIRE_START_MARK).chain(&block[..end]) {
                send(fds, b);
            }
            if last {
                break;
            }
            if own_crc {
                for b in fds_block_crc(WIRE_START_MARK, block).to_le_bytes() {
                    send(fds, b);
                }
            } else {
                wait_flag(fds);
                fds.cpu_write(0x4024, 0x00);
                fds.cpu_write(0x4025, 0x71);
                run_cycles(fds, 2 * DISK_BYTE_CYCLES);
                fds.cpu_write(0x4025, 0x61);
            }
        }
    }

    #[test]
    fn a_program_that_never_leaves_write_mode_keeps_the_blocks_it_finished() {
        // `T-FDS-WRITE-CORNERS`: what was written is on the track, whatever comes after.
        // The file is written again, and a second one is cut off at each of its bytes.
        let data = [[0x04].as_slice(), &[0xE5; 20]].concat();
        let (first, second) = (file_header(7, 20), file_header(8, 3));
        for own_crc in [false, true] {
            for stop in 0..second.len() {
                let mut fds = make_files_device(&[&[0xA1; 20]], &[]);
                let want = make_files_device(&[&[0xE5; 20]], &[]);
                let mut want = want.disk_image_bytes();
                want[58..74].copy_from_slice(&first);
                bios_start(&mut fds);
                bios_read_block(&mut fds, 56);
                bios_read_block(&mut fds, 2);
                send_blocks_in_one_go(&mut fds, &[&first, &data, &second], own_crc, stop);
                fds.cpu_write(0x4025, 0x26);
                let what = format!("own CRC {own_crc}, {stop} bytes");
                assert!(fds.disk_image_bytes() == want, "{what}");
                assert!(
                    fds.take_disk_save_refusal().is_some() || stop == 0,
                    "{what}"
                );
            }
        }
    }

    /// The codes and lengths of the blocks in side A of the disk image.
    fn image_blocks(fds: &Fds) -> Vec<(u8, usize)> {
        let side = fds.disk.side(0);
        let blocks = parse_side_blocks(side).into_iter();
        blocks.map(|(at, len)| (side[at], len)).collect()
    }

    #[test]
    fn a_shorter_rewrite_leaves_a_data_block_without_a_header() {
        // A disk of its own order ends in a data block with no header. The file before it
        // is written again, shorter: its old end stays behind it, and so does the block.
        let mut side = make_files_device(&[&[0xB2; 900]], &[])
            .disk
            .side(0)
            .to_vec();
        let end = 58 + 16 + 901;
        side[end] = 0x04;
        let mut fds = Fds::new(parse_fds(&side).unwrap(), &dummy_bios()).unwrap();
        let before = [(1, 56), (2, 2), (3, 16), (4, 901), (4, 1)];
        assert_eq!(image_blocks(&fds), before, "fixture");
        assert_eq!(rewrite_file(&mut fds, 0, 9, 121), (true, false));
        assert_eq!(fds.take_disk_save_refusal(), None);
        assert_eq!(
            image_blocks(&fds),
            [(1, 56), (2, 2), (3, 16), (4, 10), (4, 1)]
        );
        // Put in again, the track still has it.
        fds.set_disk_side(None);
        fds.set_disk_side(Some(0));
        assert_eq!(whole_wire_blocks(&fds.wire).len(), 5);
    }

    #[test]
    fn a_file_grows_into_the_gap_before_a_data_block_without_a_header() {
        // Two files, the second empty. The first one grows over the second one's header:
        // short of the empty data block, into it, and past it.
        let device = || {
            let mut fds = make_files_device(&[&[0xA1; 20], &[]], &[]);
            // One file is to be left, as the BIOS counts before it writes.
            bios_start(&mut fds);
            bios_read_block(&mut fds, 56);
            bios_write_block(&mut fds, &[0x02, 0x01]);
            assert_eq!(fds.take_disk_save_refusal(), None);
            fds
        };
        // From the end of the file as it is to the mark of the empty block.
        let blocks = whole_wire_blocks(&device().wire);
        let room = blocks[5].0 - 1 - (blocks[3].0 + 21 + 2);
        for (more, orphan) in [
            (room - WIRE_BLOCK_GAP + 1, true),
            (room - 10, true),
            // The BIOS lets the write run on for half a millisecond, four zeros after the
            // CRC: that is enough for the mark.
            (room - 1, false),
            (room, false),
            (room + 4, false),
            (room + 40, false),
        ] {
            let mut fds = device();
            let size = 20 + more;
            assert!(rewrite_file(&mut fds, 0, size, 121).0, "{more}");
            assert_eq!(fds.take_disk_save_refusal(), None, "{more} of {room}");
            let mut want = vec![(1, 56), (2, 2), (3, 16), (4, 1 + size)];
            if orphan {
                want.push((4, 1));
            }
            assert_eq!(image_blocks(&fds), want, "{more} of {room}");
            let side = fds.disk.side(0);
            assert!(side[75..75 + size].iter().all(|&b| b == 0xE5), "{more}");
        }
        // With the second file still promised, its loss is no save.
        let mut fds = make_files_device(&[&[0xA1; 20], &[]], &[]);
        let before = fds.disk_image_bytes();
        rewrite_file(&mut fds, 0, 20 + room - 1, 121);
        assert!(fds.take_disk_save_refusal().is_some());
        assert!(fds.disk_image_bytes() == before);
    }

    #[test]
    fn a_save_records_no_refusal_on_its_way() {
        // A file rewritten with another size, one added, and the count: after most
        // of these blocks the disk is not whole.
        let mut fds = make_files_device(&[&[0xA1; 20], &[0xB2; 9]], &[]);
        bios_start(&mut fds);
        for len in [56, 2, 16, 21] {
            bios_read_block(&mut fds, len);
        }
        let mut not_whole = 0;
        for block in [
            &file_header(1, 5)[..],
            &[0x04, 1, 2, 3, 4, 5],
            &file_header(2, 3),
            &[0x04, 6, 7, 8],
        ] {
            bios_write_block(&mut fds, block);
            not_whole += u32::from(fds.wire_uncommitted);
            assert_eq!(fds.refusal, None);
        }
        assert_eq!(not_whole, 2, "fixture: after each header");
        bios_start(&mut fds);
        bios_read_block(&mut fds, 56);
        bios_write_block(&mut fds, &[0x02, 0x03]);
        fds.cpu_write(0x4025, 0x26);
        assert_eq!(fds.take_disk_save_refusal(), None);
        let side = fds.disk.side(0);
        let blocks = parse_side_blocks(side);
        assert_eq!((blocks.len(), side[57]), (8, 3));
        assert_eq!(side[blocks[7].0..][..4], [0x04, 6, 7, 8]);
    }

    #[test]
    fn a_protected_disk_is_not_run_to_its_end() {
        // Two empty files are on the disk already, and one is too many.
        let data = vec![0xA1u8; 65_400];
        for own_crc in [false, true] {
            let mut fds = make_files_device(&[&data], &[]);
            bios_start(&mut fds);
            let mut end = after_block(&fds, 4);
            let header = file_header(9, 0);
            for block in [&header[..], &[0x04], &header, &[0x04]] {
                let (at, crc_at) = (end + 1, end + 1 + block.len());
                fds.wire[end] = WIRE_START_MARK;
                fds.wire[at..crc_at].copy_from_slice(block);
                let crc = fds_block_crc(WIRE_START_MARK, block).to_le_bytes();
                fds.wire[crc_at..crc_at + 2].copy_from_slice(&crc);
                end = crc_at + 2;
            }
            assert!(overfills_a_side(&fds.wire), "fixture");
            assert!(fds.side_from_wire().is_err(), "no image holds that");
            seek_head(&mut fds, end);
            send_block(&mut fds, &[0x04; 12]);
            assert_eq!(fds.block_write, BlockWrite::Open, "fixture");
            fds.set_disk_write_protected(true);
            let (wire, head) = (fds.wire.clone(), fds.head);
            fds.cpu_write(0x4025, if own_crc { 0x25 } else { 0x71 });
            run_cycles(&mut fds, 2 * DISK_BYTE_CYCLES);
            assert!(fds.wire == wire, "{own_crc}");
            assert!(fds.head <= head + 130, "{own_crc}"); // one gap read past at most
        }
    }

    /// Read `n` disk bytes through `$4031`, one byte time each.
    fn read_bytes(fds: &mut Fds, n: usize) -> Vec<u8> {
        (0..n)
            .map(|_| {
                for _ in 0..DISK_BYTE_CYCLES {
                    fds.notify_cpu_cycle();
                }
                fds.cpu_read(0x4031)
            })
            .collect()
    }

    #[test]
    fn a_state_taken_mid_write_keeps_the_bytes_only_the_wire_holds() {
        // `T-FDS-STATE-WIRE-EDITS`. Bytes written to a gap have no place in
        // the raw `.fds` side, so a state that carries only the raw side loses
        // them. Write four such bytes, take the state halfway through, finish
        // the write on both machines, and read the medium back on both.
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        let gap = WIRE_LEAD_IN_GAP / 2;
        seek_head(&mut fds, gap);
        write_bytes(&mut fds, &[0x80, 0x5A]);
        fds.cpu_write(0x4024, 0xC3);
        for _ in 0..DISK_BYTE_CYCLES / 2 {
            fds.notify_cpu_cycle();
        }
        let blob = fds.save_state();
        let mut fresh = make_device(1);
        fresh.load_state(&blob).expect("the blob loads");
        assert_eq!(fresh.save_state(), blob, "byte-identical round trip");
        for dev in [&mut fds, &mut fresh] {
            for _ in 0..DISK_BYTE_CYCLES {
                dev.notify_cpu_cycle();
            }
            write_bytes(dev, &[0x3C]);
            seek_head(dev, gap);
            dev.cpu_write(0x4025, 0b0110_0100); // motor on, read mode
            assert_eq!(read_bytes(dev, 3), [0x5A, 0xC3, 0x3C]);
        }
        assert_eq!(fresh.save_state(), fds.save_state(), "the runs agree");
    }

    #[test]
    fn a_state_has_one_length_and_an_edited_wire_needs_a_side() {
        // libretro sizes its buffers once, at load, so writing to the disk
        // must not make the state longer.
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        let clean = fds.save_state();
        write_bytes(&mut fds, &[0x11]);
        let edited = fds.save_state();
        assert_eq!(edited.len(), clean.len());
        // A wire longer than its region, or one that belongs to no side, is
        // refused before anything is written.
        let wire_len_at = clean.len() - fds.wire_state_len - 8;
        let side_at = wire_len_at - 3 - FDS_V5_TAIL_LEN - FDS_V4_TAIL_LEN - 9;
        let mut long = edited.clone();
        long[wire_len_at + 3] = 0x7F;
        let mut ejected = edited;
        ejected[side_at..side_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        for (bad, what) in [(long, "too long"), (ejected, "no side")] {
            let mut target = make_device(1);
            assert!(
                matches!(target.load_state(&bad), Err(MapperError::Invalid(_))),
                "{what}"
            );
            assert_eq!(target.save_state(), make_device(1).save_state(), "{what}");
        }
    }

    #[test]
    fn a_v5_blob_still_loads_with_the_wire_rebuilt() {
        let mut fds = make_device(1);
        enable_disk_io(&mut fds);
        let mut fresh = make_device(1);
        enable_disk_io(&mut fresh);
        seek_head(&mut fresh, 10);
        write_bytes(&mut fresh, &[0x80, 0x5A]);
        fresh
            .load_state(&legacy_blob(&fds, 5))
            .expect("a v5 blob loads");
        assert!(!fresh.wire_edited);
        assert_eq!(fresh.wire, build_side_wire(fresh.disk.side(0)));
    }

    #[test]
    fn v4_save_state_round_trips_analog_head_seek() {
        // The v4 tail persists the head-seek model state.
        let mut fds = make_device(2);
        enable_disk_io(&mut fds);
        fds.set_analog_head_seek(true);
        fds.pre_rewind_head = 12_345;
        let blob = fds.save_state();
        assert_eq!(blob[0], 6);
        let mut fresh = make_device(2);
        fresh.load_state(&blob).unwrap();
        assert!(fresh.analog_head_seek(), "v4 restores the opt-in flag");
        assert_eq!(
            fresh.pre_rewind_head, 12_345,
            "v4 restores the seek distance"
        );
        assert_eq!(fresh.save_state(), blob, "re-serialize is byte-identical");
    }
}
