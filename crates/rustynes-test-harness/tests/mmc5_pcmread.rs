//! v3.7.4 (AO-2, defect D3): a local-only probe against `HeeminTV`'s
//! `mmc5_pcmread_test`, the MMC5 PCM **read-mode** test listed on the
//! `NESdev` Wiki "Emulator tests" page.
//!
//! No licence is stated for the ROM or its source, so neither is committed:
//! both live gitignored under `tests/roms/external/mmc5-pcmread/`, the
//! staging convention of `fds_takuikaninja.rs` and the commercial dumps. The
//! test is a no-op skip (with a printed notice) when the ROM is absent, so CI
//! stays green without it.
//!
//! # What the ROM does
//!
//! It writes `$5010 = $01` (read mode, PCM IRQ **disabled**), then streams
//! `sample2.raw`, packed at the start of PRG, through `$8000-$BFFF`: the
//! scanline IRQ handler reads one byte per visible line, and the NMI handler
//! reads 19 more in vblank, stepping the 16 KiB `$5115` bank every `$4000`
//! bytes. In read mode each of those reads is a DAC input
//! (`nesdev_wiki/MMC5_audio.xhtml`, `$5011`: "Write-by-read writes to this
//! register in PCM read-mode"). Per the page's IRQ pseudocode a `$00` input
//! leaves the DAC alone and sets `irqTrip`, and any other value clears it.
//!
//! The source appends 256 `$00` bytes to the sample. Each NMI first peeks the
//! byte at the stream pointer and, if it is `$00`, rewinds the stream to the
//! start, so playback restarts.
//!
//! The sample itself holds 72 lone `$00` bytes before that run (the first at
//! PRG offset 383,315). Each trips the IRQ and the next byte clears it. An NMI
//! whose peek lands on one rewinds the stream there, before the 256-byte run:
//! where that happens depends on the CPU's timing, so the probe accepts a
//! rewind at any `$00` and reports which one it was. When this probe was
//! written it was the lone `$00` at PRG offset 876,426 (frame 3,400); that is
//! printed, never asserted. The ROM never sets `$5010` bit 7, so no
//! trip reaches the CPU's /IRQ line ("Cart /IRQ line= NOT(irqTrip AND
//! irqEnable)"). The probe reads the trip latch itself, through the
//! side-effect-free `Nes::debug_pcm_dac` accessor; a `$5010` read would
//! acknowledge it.
//!
//! # What the probe asserts
//!
//! The expected behaviour is derived from the ROM file alone: PRG starts at
//! file offset 16, and the stream runs up to the first 256-byte `$00` run.
//! Feeding those bytes, in order, to the page's DAC rules gives the expected
//! DAC changes and the points where the trip rises.
//!
//! 1. The DAC changes up to the first `$00` equal the sample's own bytes,
//!    with runs of equal bytes collapsed (a repeated byte is a DAC input but
//!    not a change): 355,265 changes for the md5 `33e3b896...` copy. The trip
//!    rises there and not before.
//! 2. Every later change follows the stream until the rewind, and the trip
//!    rises at each `$00` the stream passes and nowhere else.
//! 3. The rewind happens at a `$00` (the trip is set when it does), and the
//!    next [`RESTART_CHANGES`] changes replay the sample from its first byte;
//!    the restart's first non-zero input clears the trip.
//!
//! The DAC is polled once per CPU instruction. No instruction in the ROM makes
//! two `$8000-$BFFF` reads, so no input can hide between two polls. The NMI's
//! peek reads the byte at the pointer one extra time; a repeated input is
//! neither a change nor a new trip, so it does not disturb the expectation.
//!
//! Run it (release keeps it near 20 seconds; the ROM must be present):
//! ```text
//! cargo test --release -p rustynes-test-harness --features test-roms \
//!     --test mmc5_pcmread -- --nocapture
//! ```

#![cfg(feature = "test-roms")]

use rustynes_core::Nes;

/// The ROM, relative to the workspace root.
const ROM_PATH: &str = "tests/roms/external/mmc5-pcmread/mmc5_pcmread_test.nes";

/// iNES header length; PRG (and so the sample) starts right after it.
const HEADER_LEN: usize = 16;

/// The length of the `$00` run the source appends after the sample.
const TERMINATOR_LEN: usize = 256;

/// A floor on stream reads per frame, for the frame budget. The program reads
/// one byte per scanline IRQ (`$5203` stepped from 1 through the visible
/// lines, about 239 a frame) plus 19 in its NMI handler, so about 258; 200
/// leaves room for a frame where the IRQ chain starts late.
const MIN_READS_PER_FRAME: usize = 200;

/// Extra frames past the read-rate estimate: boot (two `$2002` polls) and
/// slack.
const SLACK_FRAMES: u64 = 120;

/// How many changes after the restart must replay the sample from its start.
const RESTART_CHANGES: usize = 256;

/// Frames allowed for the restart check: one NMI to rewind, then about 258
/// reads a frame.
const RESTART_FRAMES: u64 = 10;

/// What feeding a byte stream to the DAC should produce.
struct Expectation {
    /// Each DAC change, in order.
    changes: Vec<u8>,
    /// For each rise of the trip, how many changes came before it.
    trip_rises: Vec<usize>,
}

/// Feed `bytes` to a DAC holding `level` with the trip clear, by the page's
/// rules: `$00` keeps the level and sets the trip, anything else clears the
/// trip and becomes the level.
fn feed(mut level: u8, bytes: &[u8]) -> Expectation {
    let mut changes = Vec::with_capacity(bytes.len());
    let mut trip_rises = Vec::new();
    let mut trip = false;
    for &b in bytes {
        if b == 0 {
            if !trip {
                trip_rises.push(changes.len());
            }
            trip = true;
        } else {
            trip = false;
            if b != level {
                changes.push(b);
                level = b;
            }
        }
    }
    Expectation {
        changes,
        trip_rises,
    }
}

/// The index of the first element where `got` and `want` differ, if any
/// (including one running out before the other).
fn first_divergence(got: &[u8], want: &[u8]) -> Option<usize> {
    got.iter()
        .zip(want)
        .position(|(g, w)| g != w)
        .or_else(|| (got.len() != want.len()).then(|| got.len().min(want.len())))
}

/// Panic with the neighbourhood of the first difference between `got` and
/// `want`, if there is one.
fn assert_changes(what: &str, got: &[u8], want: &[u8]) {
    if let Some(i) = first_divergence(got, want) {
        let lo = i.saturating_sub(4);
        panic!(
            "{what}: DAC change {i} of {} diverges: got {:02X?}, want {:02X?} (from change {lo})",
            want.len(),
            &got[lo.min(got.len())..got.len().min(i + 4)],
            &want[lo.min(want.len())..want.len().min(i + 4)],
        );
    }
}

/// What [`record`] saw.
struct Recording {
    /// Each DAC change, in order.
    got: Vec<u8>,
    /// `(changes before the rise, frame)` for each rise of the trip.
    rises: Vec<(usize, u64)>,
    /// The index of the first change that leaves the expected stream.
    left: usize,
    /// The trip at the last poll.
    trip: bool,
}

/// Step `nes` one instruction at a time, polling the DAC and the trip after
/// each, until the DAC leaves `want` (the rewind) and then for
/// [`RESTART_CHANGES`] more changes.
fn record(nes: &mut Nes, want: &Expectation, budget: u64) -> Recording {
    let (mut level, mut trip) = nes
        .debug_pcm_dac()
        .expect("mapper 5 exposes its PCM channel");
    assert_eq!(level, 0, "the DAC powers on at 0 in this model");
    assert!(!trip, "the trip is clear at power-on");
    let mut got: Vec<u8> = Vec::with_capacity(want.changes.len());
    let mut rises: Vec<(usize, u64)> = Vec::with_capacity(want.trip_rises.len());
    // (change index, frame) of the first change that leaves the stream.
    let mut left: Option<(usize, u64)> = None;
    loop {
        if let Some((d, f)) = left {
            if got.len() >= d + RESTART_CHANGES {
                return Recording {
                    got,
                    rises,
                    left: d,
                    trip,
                };
            }
            assert!(
                nes.frame() <= f + RESTART_FRAMES,
                "playback did not restart within {RESTART_FRAMES} frames"
            );
        } else {
            assert!(
                nes.frame() <= budget,
                "the stream did not end within {budget} frames: {} of {} changes, {} of {} \
                 trips",
                got.len(),
                want.changes.len(),
                rises.len(),
                want.trip_rises.len(),
            );
        }
        nes.step_instruction();
        // A jammed CPU steps without bus activity, so neither the frame nor
        // the DAC would move again and the frame deadline would never fire.
        assert!(
            !nes.is_jammed(),
            "the CPU jammed at frame {} after {} DAC changes",
            nes.frame(),
            got.len()
        );
        let (dac, now_trip) = nes.debug_pcm_dac().expect("still mapper 5");
        if dac != level {
            // A change is a non-zero input, and every non-zero input clears
            // the trip at once ("irqTrip = 0"), not at some later event.
            assert!(
                !now_trip,
                "DAC change {} (to ${dac:02X}) left the PCM IRQ trip set",
                got.len()
            );
            let i = got.len();
            got.push(dac);
            level = dac;
            if left.is_none() && want.changes.get(i) != Some(&dac) {
                left = Some((i, nes.frame()));
            }
        }
        // Trips in the replay window are the next pass's business: record
        // only those of the pass that leaves the stream.
        if now_trip && !trip && left.is_none() {
            rises.push((got.len(), nes.frame()));
        }
        trip = now_trip;
    }
}

/// Where the stream rewound, as `(j, r, replay)`: the `j`-th trip rise, `r`
/// changes in, and the changes a restart from there produces. It is the
/// latest `$00` at or before the departure `d` from which the WHOLE recorded
/// tail (`got[r..]`, through the replay window) replays the sample: a restart
/// whose first changes happen to continue the stream moves the departure later
/// than the rewind, which this search allows for, and matching the whole tail
/// rather than `got[r..=d]` keeps a one-change coincidence at a later `$00`
/// from being taken for the rewind.
fn find_rewind(got: &[u8], want: &Expectation, stream: &[u8], d: usize) -> (usize, usize, Vec<u8>) {
    want.trip_rises
        .iter()
        .enumerate()
        .rev()
        .filter(|&(_, &r)| r <= d)
        .find_map(|(j, &r)| {
            let before = if r == 0 { 0 } else { want.changes[r - 1] };
            let replay = feed(before, stream).changes;
            got[r..]
                .iter()
                .eq(replay.iter().take(got.len() - r))
                .then_some((j, r, replay))
        })
        .unwrap_or_else(|| {
            panic!(
                "DAC change {d} leaves the stream, but not by a restart at a $00: got \
                 {:02X?}, want {:02X?}",
                &got[d.saturating_sub(4)..(d + 4).min(got.len())],
                &want.changes[d.saturating_sub(4)..(d + 4).min(want.changes.len())],
            )
        })
}

/// The PRG of `rom`, after checking its header: an iNES mapper 5 image, no
/// trainer (so PRG starts at offset 16), and as many PRG bytes as it declares.
/// A wrong or truncated file fails here with a message, not on a slice index.
fn prg_of<'a>(rom: &'a [u8], path: &std::path::Path) -> &'a [u8] {
    assert!(
        rom.len() > HEADER_LEN && rom[..4] == *b"NES\x1A",
        "{} is not an iNES image",
        path.display()
    );
    assert_eq!(
        (rom[6] >> 4) | (rom[7] & 0xF0),
        5,
        "{} is not a mapper 5 image",
        path.display()
    );
    assert_eq!(rom[6] & 0x04, 0, "a trainer would move PRG off offset 16");
    let prg_len = usize::from(rom[4]) * 0x4000;
    assert!(
        rom.len() >= HEADER_LEN + prg_len,
        "{} is truncated: {} bytes for {prg_len} bytes of PRG",
        path.display(),
        rom.len()
    );
    &rom[HEADER_LEN..HEADER_LEN + prg_len]
}

#[test]
fn mmc5_pcm_read_mode_streams_the_sample_and_trips_at_its_end() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(ROM_PATH);
    let rom = match std::fs::read(&path) {
        Ok(r) => r,
        // Only an absent ROM is a skip. A staged ROM that cannot be read (a
        // permission error, a dangling symlink, an I/O failure) is a failure,
        // or a broken local setup would report green.
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            panic!("cannot read the staged ROM {}: {e}", path.display())
        }
        Err(e) => {
            eprintln!(
                "SKIP mmc5_pcmread: cannot read {}: {e}. HeeminTV's mmc5_pcmread_test \
                 carries no licence, so it is never committed; place it there to run \
                 this probe.",
                path.display()
            );
            return;
        }
    };

    let prg = prg_of(&rom, &path);
    let first_zero = prg
        .iter()
        .position(|&b| b == 0)
        .expect("the sample has a $00 byte");
    let stream_len = prg
        .windows(TERMINATOR_LEN)
        .position(|w| w.iter().all(|&b| b == 0))
        .expect("the stream ends in a run of 256 $00 bytes");
    // `stream_len` indexes the terminator's first byte, inside `prg`.
    let stream = &prg[..stream_len];
    // The terminator's first byte trips the IRQ too; feed it with the stream.
    let want = feed(0, &prg[..=stream_len]);
    let first_part = feed(0, &prg[..first_zero]).changes.len();
    assert!(
        first_part >= 256,
        "the sample must give at least 256 DAC changes before its first $00, got {first_part}"
    );
    assert_eq!(
        want.trip_rises.first(),
        Some(&first_part),
        "the model's first trip is at the first $00"
    );

    let mut nes = Nes::from_rom(&rom).expect("the ROM parses as mapper 5");

    let budget = (stream_len / MIN_READS_PER_FRAME) as u64 + SLACK_FRAMES;
    let Recording {
        got,
        rises,
        left: d,
        trip,
    } = record(&mut nes, &want, budget);

    // 1. The sample up to its first $00, and the first trip there.
    assert!(
        d >= first_part,
        "DAC change {d} leaves the sample before its first $00 (change {first_part}): \
         got {:02X?}, want {:02X?}",
        &got[d.saturating_sub(4)..(d + 4).min(got.len())],
        &want.changes[d.saturating_sub(4)..(d + 4).min(want.changes.len())],
    );
    assert_eq!(
        rises.first().map(|r| r.0),
        Some(first_part),
        "the first trip must rise at the first $00, after change {first_part}"
    );
    eprintln!(
        "mmc5_pcmread: the first {first_part} DAC changes equal the sample's bytes up to its \
         first $00 (PRG offset {first_zero}); the trip rose there at frame {}",
        rises[0].1,
    );

    // 2. Where the stream rewound, and every trip up to it and no other.
    let (j, r, replay) = find_rewind(&got, &want, stream, d);
    let got_rises: Vec<usize> = rises.iter().map(|r| r.0).collect();
    assert_eq!(
        got_rises,
        want.trip_rises[..=j],
        "the trip must rise at each $00 the stream passes, and nowhere else"
    );
    let at_terminator = j + 1 == want.trip_rises.len();
    // The j-th rise is at the first `$00` of the j-th run of them.
    let zero_run_starts: Vec<usize> = (0..=stream_len)
        .filter(|&i| prg[i] == 0 && (i == 0 || prg[i - 1] != 0))
        .collect();
    eprintln!(
        "mmc5_pcmread: {r} DAC changes and {} trips matched the stream; it rewound at the \
         {} at PRG offset {} (frame {})",
        got_rises.len(),
        if at_terminator {
            "terminator"
        } else {
            "lone $00"
        },
        zero_run_starts[j],
        rises[j].1,
    );

    // 3. The restart replays the sample and clears the trip.
    let n = RESTART_CHANGES.min(replay.len());
    assert_changes("after the restart", &got[r..r + n], &replay[..n]);
    assert!(
        !trip,
        "the restart's non-zero inputs must clear the PCM IRQ trip"
    );
    eprintln!(
        "mmc5_pcmread: playback restarted; the next {n} changes replay the sample from its \
         first byte and the trip cleared (frame {})",
        nes.frame(),
    );
}
