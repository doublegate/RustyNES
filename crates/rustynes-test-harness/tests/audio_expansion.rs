// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: the expansion-audio target levels are derived from Mesen2 (GPL-3.0-or-later), `NesSoundMixer::GetOutputVolume` (the per-chip weights and the 5B `_volumeLut`) and `Mmc5Audio.h`, as the module doc and the per-chip comments below say; the same weights are attributed in the mapper files that implement them. The VRC6 targets are the exception: v2.2.7 recalibrated them away from Mesen2's ~1.506 to ~1.0 (the NESdev / bbbradsmith consensus, see the `level_db_vrc6a` comment), so the current VRC6 assertion is not Mesen2-derived. Nor are the VRC7, Sunsoft 5B and FDS assertions since v3.8.0, whose targets are the NESdev NSFe page's. The Nestopia, puNES, FCEUX and TetaNES cross-checks named there are comparisons. Recorded v3.7.4 (T-PROV-OPEN-QUESTIONS, maintainer's approval 2026-12-12); the in-source citations are kept as written. See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! Expansion-audio characterization corpus (`tests/roms/audio-tests/`).
//!
//! Wires the 19 bbbradsmith `nes-audio-tests` ROMs (the only in-tree
//! expansion-audio — VRC6 / VRC7 / Namco 163 / Sunsoft 5B / MMC5 —
//! characterization ROMs) into two complementary layers.
//!
//! **Layer 1 — a real decibel-level oracle** (`level_db_*`). The bbbradsmith
//! `db_*` "hotswap" ROMs each play a sustained full-volume 2A03 reference
//! square in one time segment and the expansion-chip square (or, for `db_apu`,
//! the APU triangle) in a later segment. On real hardware you compare the two
//! by ear / oscilloscope; the emulator equivalent is measuring the peak
//! amplitude of each segment in the rendered waveform and taking the ratio.
//! Each `level_db_*` test does exactly that via
//! [`common::capture_frame_peaks`] and asserts the measured expansion/reference
//! ratio against the documented Mesen2 / hardware target — a machine-verifiable
//! accuracy criterion, not just a hash. Targets (v2.1.6, all derived from
//! Mesen2 `NesSoundMixer::GetOutputVolume` — the project's stated accuracy bar —
//! cross-checked against nestopia / `puNES` / fceux / tetanes; see
//! `docs/apu-2a03.md` §Expansion-audio levels and the audio-tests README):
//!
//! | ROM        | comparison                        | target ratio |
//! |------------|-----------------------------------|--------------|
//! | `db_apu`   | APU triangle / APU square         | ~ 1.35       |
//! | `db_vrc6a` | VRC6 square / APU square           | ~ 1.000      |
//! | `db_vrc6b` | VRC6 square / APU square (Madara)  | ~ 1.000      |
//! | `db_mmc5`  | MMC5 square / APU square           | ~ 1.000      |
//! | `db_n163`  | N163 1-ch square / APU square      | ~ 6.02       |
//!
//! Three chips are measured in RMS decibels instead, against the levels of
//! `nesdev_wiki/NSFe.xhtml`, "mixe" (v3.8.0): the VRC7 (`db_vrc7`, +11.00 dB), the
//! Sunsoft 5B (`db_5b`, -1.30 dB at volume 12) and the FDS (a tone of our own,
//! +7.00 dB). The 5B was 23 dB too quiet until v2.2.3, when `Mapper::mix_audio`
//! became `i32` and could hold it, and then followed Mesen2's weights
//! (`63 * 15 / 746.9 = 1.265`) until v3.8.0.
//!
//! The VRC7 instrument patch ROM is verified byte-for-byte against the canonical
//! Nuke.YKT dump by a `rustynes_apu::opll` unit test (the real `patch_vrc7` criterion); the 5B logarithmic volume DAC
//! step law by a `rustynes_mappers::m069_sunsoft_fme7` unit test. See
//! `docs/accuracy-ledger.md` §Expansion-audio levels.
//!
//! **Layer 2 — a byte-exact regression guard** (`snapshot_*`). Every ROM (all
//! 19) is also captured with [`common::run_and_capture_full`] (framebuffer
//! FNV-1a + CPU cycle count + audio sample count + audio-buffer FNV-1a) and
//! snapshotted via `insta`. The audio hash is the load-bearing sentinel: most
//! of these ROMs hold a near-static palette frame while emitting tones through
//! the APU + expansion mixer, so any regression in the VRC6/VRC7/N163/5B/MMC5
//! audio path surfaces as an audio-hash change. A snapshot must be re-blessed
//! only when the new output is provably MORE accurate (measured vs the ROM
//! target), documented in the commit.
//!
//! **That claim was FALSE until v2.2.3** — see [`SNAPSHOT_FRAMES`]. The capture
//! ran 120 frames while these ROMs do not switch the expansion chip in until
//! ~frame 560, so the hashes covered boot and the 2A03 reference tone and never
//! observed the chip under test. It was caught by accident: the A1 change moved
//! the Sunsoft 5B level by 18.5x and every 5B snapshot stayed byte-identical.
//! The window now spans the expansion segment, so the sentinel guards what its
//! name says. Verified by perturbation, not assumed: a **one-unit** change to
//! `SUNSOFT5B_MIX_SCALE_NUM` — a 0.04% level change — now fails **all six** 5B
//! snapshots (`db_5b`, `clip_5b`, `envelope_5b`, `phase_5b`, `noise_5b`,
//! `sweep_5b`), where an 18.5x change previously failed none.
//!
//! Getting the last two took per-ROM windows rather than a bigger shared one:
//! `noise_5b` and `sweep_5b` start much later than the rest (frames ~900 and
//! ~4740 — see `NOISE_5B_FRAMES` / `SWEEP_5B_FRAMES`), which is why a single
//! 660-frame window still missed them. Neither is broken and neither awaits
//! input; that was measured off the 5B register file, not guessed.
//!
//! Determinism: the whole core is deterministic, so both the `(fb, cycles,
//! audio)` capture and the per-frame peak envelope are byte-stable run-to-run
//! (verified by a second pass after `INSTA_UPDATE=always` generation) — which
//! is why the level oracle can pin frame windows.
//!
//! Per `docs/testing-strategy.md` §Layer 4 and the audio-tests README.

#![cfg(feature = "test-roms")]
#![allow(clippy::doc_markdown)]

mod common;

use common::{capture_frame_peaks, run_and_capture_full, snapshot_line_full, window_peak};

const CORPUS: &str = "audio_expansion";

// -------------------------------------------------------------------------
// Layer 1 — decibel-level oracle (real accuracy assertions)
// -------------------------------------------------------------------------

/// Frame count for the level oracle. The expansion `db_*` ROMs copy
/// themselves to RAM, buzz, wait ~4 s for the (emulated no-op) hotswap, buzz
/// again, then play the reference square followed by the expansion square;
/// 660 frames (~11 s NES time) reaches the sustained expansion segment.
const DB_FRAMES: u64 = 660;

/// Peak amplitude of a full-volume 2A03 square through the non-linear mixer +
/// band-limited synthesis, as it appears in every `db_*` capture. The
/// reference-window alignment guard checks against this so a shifted ROM
/// timeline fails loudly instead of silently measuring noise.
const APU_SQUARE_PEAK: f32 = 0.10136;

/// Deterministic frame windows bounding the sustained **reference-square** and
/// **expansion-square** segments shared by the six expansion `db_*` ROMs
/// (`db_vrc6a/b`, `db_mmc5`, `db_n163`, `db_vrc7`, `db_5b`). Empirically located and stable
/// because the core is deterministic.
const REF_WINDOW: (usize, usize) = (400, 470);
const EXP_WINDOW: (usize, usize) = (560, 650);

/// Run an expansion `db_*` ROM and return `(ref_peak, exp_peak, ratio)` — the
/// reference-square peak, the expansion-square peak, and `exp / ref`. Panics
/// (via the alignment guard) if the reference window doesn't hold the APU
/// square, i.e. if the ROM timeline drifted out from under the pinned windows.
fn db_ratio(rom: &str) -> (f32, f32, f32) {
    let peaks = capture_frame_peaks(&format!("audio-tests/{rom}"), DB_FRAMES);
    let ref_peak = window_peak(&peaks, REF_WINDOW.0, REF_WINDOW.1);
    let exp_peak = window_peak(&peaks, EXP_WINDOW.0, EXP_WINDOW.1);
    assert!(
        (ref_peak - APU_SQUARE_PEAK).abs() < 0.01,
        "{rom}: reference window peak {ref_peak:.5} is not the full-volume APU \
         square (~{APU_SQUARE_PEAK}); the ROM timeline drifted — re-locate the \
         REF/EXP windows before trusting the ratio"
    );
    (ref_peak, exp_peak, exp_peak / ref_peak)
}

/// Assert an expansion-chip level ratio against `target` within `tol`
/// (absolute), printing the measured triple for diagnosis.
fn assert_ratio(rom: &str, target: f32, tol: f32) {
    let (ref_peak, exp_peak, ratio) = db_ratio(rom);
    assert!(
        (ratio - target).abs() <= tol,
        "{rom}: expansion/APU level ratio {ratio:.4} (exp={exp_peak:.5} ref={ref_peak:.5}) \
         is outside target {target} ± {tol}"
    );
}

#[test]
fn level_db_apu() {
    // Reference ROM: full-volume APU triangle vs full-volume APU square, both at
    // 440 Hz. The target is computed, not recorded: the wiki's two DAC formulas
    // (`APU_Mixer`) through ideal 90 Hz high-pass and 14 kHz low-pass stages give
    // a square peak of 0.0945, a triangle peak of 0.1278 and a ratio of 1.352.
    // (A peak ratio depends on the filters: up to v3.7.5 this asserted 0.524,
    // which was our own output through a 440 Hz high-pass that has since been
    // withdrawn, described here as a property of the DAC.)
    //
    // Hardware agrees, weakly. In bbbradsmith's level survey (NESdev forum topic
    // 17741) two Famicoms and two NES recordings put the two tones' RMS levels
    // within 0.3 dB of each other; the same calculation gives +0.15 dB now and
    // -0.42 dB with the 440 Hz stage, too close to tell the filters apart alone.
    // The band-limited synthesis overshoots both ideal peaks: the square measures
    // 0.1014 (+7 %) and the stepped triangle 0.1336 (+5 %), a ratio of 1.318.
    // Hence +-0.06, where a target recorded from our own output had +-0.02.
    // db_apu has NO hotswap wait, so it uses its own square/triangle windows.
    let peaks = capture_frame_peaks("audio-tests/db_apu.nes", DB_FRAMES);
    let square_peak = window_peak(&peaks, 120, 200);
    let triangle_peak = window_peak(&peaks, 300, 380);
    assert!(
        (square_peak - APU_SQUARE_PEAK).abs() < 0.01,
        "db_apu: square window peak {square_peak:.5} is not the APU square (~{APU_SQUARE_PEAK})"
    );
    let ratio = triangle_peak / square_peak;
    assert!(
        (ratio - 1.352).abs() <= 0.06,
        "db_apu: triangle/square peak ratio {ratio:.4} (tri={triangle_peak:.5} \
         sq={square_peak:.5}) outside 1.352 ± 0.06"
    );
}

#[test]
fn level_db_vrc6a() {
    // VRC6a (Akumajou Densetsu pinout): a full-volume VRC6 square is ~1.0× the
    // 2A03 pulse. Recalibrated in v2.2.7 "Timbre II" from the prior Mesen2-derived
    // ~1.506× (Mesen2 weights VRC6 louder) to the NESdev / bbbradsmith-`db_vrc6` /
    // wider-field consensus that a VRC6 pulse ≈ a 2A03 pulse (rustico / tetanes /
    // BizHawk encode exactly 1.0×). See `VRC6_MIX_SCALE` (= 650) in `m024_vrc6.rs`.
    assert_ratio("db_vrc6a.nes", 1.0, 0.04);
}

#[test]
fn level_db_vrc6b() {
    // VRC6b (Madara pinout): identical audio path to VRC6a, same target.
    assert_ratio("db_vrc6b.nes", 1.0, 0.04);
}

#[test]
fn level_db_mmc5() {
    // MMC5 pulses reuse the 2A03 pulse DAC: "equivalent in volume to the
    // corresponding APU channels" (Mesen2 `Mmc5Audio.h`), i.e. ~1.0×. See the
    // 650/40 scale in `m005_mmc5.rs::mix_audio`.
    assert_ratio("db_mmc5.nes", 1.000, 0.04);
}

/// The Sunsoft 5B, by the page's method (see [`level_db_vrc7`]): "Device 7 (5B)
/// is compared using only volume 12 ($C) due to nonlinearity of its internal
/// amplifier at higher volumes", and the default is -130 millibels. `db_5b.nes`
/// plays that square after the APU's. From v2.2.3 to v3.7.6 the level came from an
/// emulator's mixer weights and was 3.3 dB above the page.
#[test]
fn level_db_5b() {
    assert_db("Sunsoft 5B", db_rom_decibels("db_5b.nes"), -1.30);
}

/// The two routines of [`level_fds`]: the APU's 50 % square at volume 15 (timer
/// 253, 440.4 Hz), and from the 60th call of the second one a square in the FDS
/// wave table, 32 steps of 63 and 32 of 0, at volume gain 32, master volume 0
/// ("full") and pitch 1031 (439.9 Hz).
fn fds_tone() -> (Vec<u8>, Vec<u8>) {
    #[rustfmt::skip]
    let init = [
        0xA9, 0x01, 0x8D, 0x15, 0x40, // LDA #$01; STA $4015
        0xA9, 0xBF, 0x8D, 0x00, 0x40, // $4000: 50 %, constant volume 15
        0xA9, 0x08, 0x8D, 0x01, 0x40,
        0xA9, 0xFD, 0x8D, 0x02, 0x40,
        0xA9, 0x00, 0x8D, 0x03, 0x40,
        0x85, 0x00,                   // STA $00, the frame count
        0xA9, 0x02, 0x8D, 0x23, 0x40, // $4023: sound registers on
        0xA9, 0x80, 0x8D, 0x87, 0x40, // $4087: modulator off
        0x8D, 0x89, 0x40,             // $4089: wave table writable
        0xA2, 0x3F,                   // LDX #63
        0xA9, 0x00,                   // loop: LDA #0
        0xE0, 0x20, 0xB0, 0x02,       // CPX #32; BCS +2
        0xA9, 0x3F,                   // LDA #63
        0x9D, 0x40, 0x40,             // STA $4040,X
        0xCA, 0x10, 0xF2,             // DEX; BPL loop
        0xA9, 0x00, 0x8D, 0x89, 0x40, // $4089: master volume full, table locked
        0x60,
    ];
    #[rustfmt::skip]
    let play = [
        0xE6, 0x00, 0xA5, 0x00,       // INC $00; LDA $00
        0xC9, 0x3C, 0xD0, 0x14,       // CMP #60; BNE to RTS
        0xA9, 0x00, 0x8D, 0x15, 0x40, // the APU's square stops
        0xA9, 0xA0, 0x8D, 0x80, 0x40, // $4080: gain 32, held
        0xA9, 0x07, 0x8D, 0x82, 0x40, // pitch $407
        0xA9, 0x04, 0x8D, 0x83, 0x40,
        0x60,
    ];
    (init.to_vec(), play.to_vec())
}

/// The FDS: "Default: 700" millibels, with "a single channel at its maximum
/// volume, playing a square wave if possible". The corpus has no ROM for it, so
/// this is an NSF of our own ([`fds_tone`]). The page does not name the master
/// volume; "maximum" says it. Up to v3.7.6 this was 3.8 dB under the page.
///
/// The drive plays the same code from a BIOS of our own, at the same level: the two
/// have one sound path (`FdsAudio::output`) and may not part.
#[test]
fn level_fds() {
    let (init, play) = fds_tone();
    let mut nsf = vec![0u8; 0x80];
    nsf[..8].copy_from_slice(b"NESM\x1A\x01\x01\x01");
    nsf[8..14].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x81]); // load, init, play
    nsf[0x6E..0x70].copy_from_slice(&16_639u16.to_le_bytes());
    nsf[0x7B] = 0x04; // FDS
    nsf.extend_from_slice(&init);
    nsf.resize(0x80 + 0x100, 0xEA);
    nsf.extend_from_slice(&play);
    nsf.resize(0x80 + 0x1000, 0xEA);
    let mut nes = rustynes_core::Nes::from_nsf(&nsf).unwrap();
    let from_nsf = decibels(&mut nes, (20, 50), (80, 110));
    assert_db("FDS", from_nsf, 7.00);

    // SEI; CLD; LDX #$FF; TXS; JSR init; loop: BIT $2002; BPL loop; JSR play;
    // JMP loop. The first routine is at $E100, the second at $E200.
    let mut bios = vec![0xEAu8; 0x2000];
    bios[..19].copy_from_slice(&[
        0x78, 0xD8, 0xA2, 0xFF, 0x9A, 0x20, 0x00, 0xE1, 0x2C, 0x02, 0x20, 0x10, 0xFB, 0x20, 0x00,
        0xE2, 0x4C, 0x08, 0xE0,
    ]);
    bios[0x100..0x100 + init.len()].copy_from_slice(&init);
    bios[0x200..0x200 + play.len()].copy_from_slice(&play);
    bios[0x1FFA..].copy_from_slice(&[0x00, 0xE0, 0x00, 0xE0, 0x00, 0xE0]);
    let mut disk = vec![0u8; 65_500];
    disk[..15].copy_from_slice(b"\x01*NINTENDO-HVC*");
    let mut nes = rustynes_core::Nes::from_disk(&disk, &bios).unwrap();
    let from_disk = decibels(&mut nes, (20, 50), (80, 110));
    assert!(
        (from_disk - from_nsf).abs() < 0.01,
        "disk {from_disk:.3} dB, NSF {from_nsf:.3} dB"
    );
}

#[test]
fn level_db_n163() {
    // Namco 163, 1-channel mode: ~6.0× the 2A03 pulse — the Mesen2 `*20`
    // weight on the un-attenuated `(sample-8)*volume` channel (no reference
    // emulator attenuates 1-channel N163). See `NAMCO163_MIX_SCALE` (261) in
    // `m019_namco163.rs`. This is the v2.1.6 fix (was ~1.48×, ~12 dB too quiet).
    assert_ratio("db_n163.nes", 6.02, 0.20);
}

/// The VRC7, by the method of `nesdev_wiki/NSFe.xhtml`, "mixe": "Level
/// comparisons, particularly for non-square waves, are based on RMS amplitude",
/// against the APU square "at a matched frequency, close to A440Hz", and "Device
/// 3 (VRC7) uses a "pseudo square" FM instrument with the modulator at a 2:1
/// ratio and 50% modulation strength with full feedback (instrument data: $22,
/// $21, $20, $07, $F0, $F0, $0F, $0F)". `db_vrc7.nes` plays those two tones. The
/// page's default is 1100 millibels. Up to v3.7.6 the mix was 8.3 dB BELOW the
/// square, 19 dB under the page.
#[test]
fn level_db_vrc7() {
    assert_db("VRC7", db_rom_decibels("db_vrc7.nes"), 11.00);
}

/// The RMS level of the tone in frames `tone` against the APU square in frames
/// `square`, in decibels, with the DC of each taken out. Either may come first.
fn decibels(nes: &mut rustynes_core::Nes, square: (usize, usize), tone: (usize, usize)) -> f64 {
    let frames: Vec<Vec<f32>> = (0..square.1.max(tone.1))
        .map(|_| {
            nes.run_frame();
            nes.drain_audio()
        })
        .collect();
    let rms = |(from, to): (usize, usize)| {
        let tone: Vec<f64> = frames[from..to]
            .iter()
            .flatten()
            .map(|&v| f64::from(v))
            .collect();
        #[allow(clippy::cast_precision_loss)]
        let n = tone.len() as f64;
        let mean = tone.iter().sum::<f64>() / n;
        (tone.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt()
    };
    let (square, tone) = (rms(square), rms(tone));
    assert!(square > 0.07, "the reference square plays: {square}");
    20.0 * (tone / square).log10()
}

/// [`decibels`] of a `db_*` ROM's two tones.
fn db_rom_decibels(rom: &str) -> f64 {
    let path = common::rom_path(&format!("audio-tests/{rom}"));
    let mut nes = rustynes_core::Nes::from_rom(&std::fs::read(path).unwrap()).unwrap();
    decibels(&mut nes, REF_WINDOW, EXP_WINDOW)
}

/// Against the figure of `nesdev_wiki/NSFe.xhtml`, "mixe".
fn assert_db(chip: &str, db: f64, page: f64) {
    println!("{chip}: {db:+.3} dB");
    assert!(
        (db - page).abs() < 0.1,
        "{chip}: {db:+.3} dB against the APU square; the page says {page:+.2}"
    );
}

// -------------------------------------------------------------------------
// Layer 2 — byte-exact regression guards (insta snapshots)
// -------------------------------------------------------------------------

/// Run one audio-tests ROM for `frames` frames and return the stable
/// snapshot line (fb + cycles + audio samples + audio hash).
fn capture(rom: &str, frames: u64) -> String {
    let rel = format!("audio-tests/{rom}");
    let (fb, cycles, samples, audio) = run_and_capture_full(CORPUS, &rel, frames);
    snapshot_line_full(&rel, frames, fb, cycles, samples, audio)
}

/// Frames captured per snapshot.
///
/// **Was 120 through v2.2.2, which made this whole layer blind to expansion
/// audio.** These ROMs hold an APU reference tone first and only switch the
/// expansion chip in around frame 560 (see [`EXP_WINDOW`]) — more than 4x past
/// a 120-frame capture. The snapshots therefore hashed boot + the 2A03
/// reference section and never once observed the chip under test.
///
/// That was not a theoretical gap. The v2.2.3 A1 change altered the Sunsoft 5B
/// output level by **18.5x**, and all six 5B snapshots stayed byte-identical.
/// A sentinel that cannot see an 18x change in the thing it guards is not a
/// sentinel. [`DB_FRAMES`] covers the expansion window, so the capture uses it.
const SNAPSHOT_FRAMES: u64 = DB_FRAMES;

/// Generate one `insta` snapshot test per ROM. [`SNAPSHOT_FRAMES`] (~11 s NES
/// time) covers boot, the APU reference tone AND the expansion-chip section;
/// combined with the level oracle above, the snapshot is a byte-exact
/// regression sentinel for the whole APU + expansion-mixer path.
macro_rules! audio_expansion_test {
    // Default window ([`SNAPSHOT_FRAMES`]).
    ($name:ident, $rom:literal) => {
        audio_expansion_test!($name, $rom, SNAPSHOT_FRAMES);
    };
    // Explicit window, for ROMs whose chip section starts later (see
    // `LATE-STARTING ROMS` below).
    ($name:ident, $rom:literal, $frames:expr) => {
        #[test]
        fn $name() {
            let snap = capture($rom, $frames);
            insta::assert_snapshot!(concat!("audio_expansion_", stringify!($name)), snap);
        }
    };
}

// LATE-STARTING ROMS — measured, not guessed.
//
// Instrumenting the 5B register file (`Nes::mapper_info()`, `5b_*` rows added
// to the FME-7 debug window in v2.2.3) over a long run gives each ROM's first
// non-zero 5B output:
//
//   db_5b        frame ~540   (matches the pinned EXP_WINDOW)
//   envelope_5b  frame ~420
//   noise_5b     frame ~900   -> needs more than SNAPSHOT_FRAMES
//   sweep_5b     frame ~4740  -> needs far more
//
// Neither late ROM is broken and neither needs input: `noise_5b` enables noise
// on channel A (mixer `$37`, volume 12) about 15 s in, and `sweep_5b` runs a
// slow volume sweep from about 79 s in, holding mixer `$3F` — the wiki's
// "both bits 1 => constant output at volume" case — while modulating the
// volume registers directly. They simply take longer than the shared window,
// so they get their own.
const NOISE_5B_FRAMES: u64 = 1_200;
const SWEEP_5B_FRAMES: u64 = 5_400;

// Decibel-comparison family (db_*): reference + per-chip square comparisons.
// The levels are additionally
// asserted by the `level_db_*` oracle above; these snapshots are the
// byte-exact regression layer.
audio_expansion_test!(db_apu, "db_apu.nes");
audio_expansion_test!(db_vrc6a, "db_vrc6a.nes");
audio_expansion_test!(db_vrc6b, "db_vrc6b.nes");
audio_expansion_test!(db_vrc7, "db_vrc7.nes");
audio_expansion_test!(db_n163, "db_n163.nes");
audio_expansion_test!(db_5b, "db_5b.nes");
audio_expansion_test!(db_mmc5, "db_mmc5.nes");

// VRC7 characterization. `patch_vrc7`'s real criterion (the built-in
// instrument set) is asserted by `rustynes_apu::opll` unit tests; `clip_vrc7`
// (amplifier clipping), `test_vrc7` (chip-reset `$0F` register) and
// `noise_vrc7` (internal-filter white noise) are listening/characterization
// ROMs kept as byte-exact regression guards only.
audio_expansion_test!(test_vrc7, "test_vrc7.nes");
audio_expansion_test!(patch_vrc7, "patch_vrc7.nes");
audio_expansion_test!(clip_vrc7, "clip_vrc7.nes");
audio_expansion_test!(noise_vrc7, "noise_vrc7.nes");

// Namco 163 characterization. `test_n163_longwave` exercises the long-period
// wavetable edge case; RustyNES's N163 uses the canonical `256-(reg&0xFC)`
// wave length + 64-bit phase accumulator wrapped at `length<<16` (verified by
// a m069_sunsoft_fme7.rs unit test), so this is a regression guard.
audio_expansion_test!(test_n163_longwave, "test_n163_longwave.nes");

// Sunsoft 5B / FME-7 characterization. `clip_5b` (amplifier nonlinearity) is a
// deep amplifier-model gap; `noise_5b`/`sweep_5b`/`envelope_5b`/`phase_5b` are
// pure listening/filter-characterization ROMs — all regression-guard only.
audio_expansion_test!(clip_5b, "clip_5b.nes");
audio_expansion_test!(noise_5b, "noise_5b.nes", NOISE_5B_FRAMES);
audio_expansion_test!(sweep_5b, "sweep_5b.nes", SWEEP_5B_FRAMES);
audio_expansion_test!(envelope_5b, "envelope_5b.nes");
audio_expansion_test!(phase_5b, "phase_5b.nes");

// Base-APU quirks. `dac_square` (square DAC linearity) is pinned by the
// `rustynes_apu::mixer` `pulse_table_*` unit tests; `tri_silence`
// ($4008/$400B linear-counter interaction) is covered by the blargg APU +
// AccuracyCoin suites. Both kept here as byte-exact regression guards.
audio_expansion_test!(tri_silence, "tri_silence.nes");
audio_expansion_test!(dac_square, "dac_square.nes");
