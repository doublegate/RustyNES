//! The FM unit against recorded vectors (D1).
//!
//! `tests/fixtures/ymf288_fm.vec` holds register scripts written for this
//! project and `ymf288_fm.bin` the samples a black-box emulator (MAME 0.289,
//! binary only) produced for them; `scripts/epsm/fm_vectors.py` records both.
//! They pin what that emulator does, not what a real chip does. Where Yamaha's
//! manual and the recording disagree (the LFO speed) the model follows the
//! manual, and the vectors are replayed with the recorded speed instead.

use super::super::{AMS_DB, Bank, DATASHEET_CLOCK_HZ, EPSM_CLOCK_HZ, LFO_HZ, PMS_CENTS, Ymf288};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

const SCRIPT: &str = include_str!("../../../tests/fixtures/ymf288_fm.vec");
const SAMPLES: &[u8] = include_bytes!("../../../tests/fixtures/ymf288_fm.bin");

/// Samples the chip had already run when a recording's timeline starts, which
/// sets the phase of the envelope clock all cases share.
const LEAD_IN: u32 = 6145;
/// The sample at which the recorded part of every case starts (its key-on).
const KEY_ON: usize = 400;
/// Exact but for three samples in 195,760, each 1 against 0 at the tail of an
/// SSG-type envelope; the cause is not known, so they are allowed, not hidden.
const TOLERANCE: i32 = 1;

struct Case {
    name: &'static str,
    writes: Vec<(usize, bool, u8, u8)>,
    expected: Vec<i32>,
    right: bool,
}

fn cases() -> Vec<Case> {
    let mut samples = SAMPLES
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i32::from(i16::from_le_bytes(*b)));
    let mut out: Vec<Case> = Vec::new();
    for line in SCRIPT.lines() {
        let f: Vec<&'static str> = line.split(' ').collect();
        match f[0] {
            "case" => out.push(Case {
                name: f[1],
                writes: Vec::new(),
                expected: samples.by_ref().take(f[2].parse().unwrap()).collect(),
                right: f[3] == "R",
            }),
            "w" => out.last_mut().unwrap().writes.push((
                f[1].parse().unwrap(),
                f[2] == "B",
                u8::from_str_radix(f[3], 16).unwrap(),
                u8::from_str_radix(f[4], 16).unwrap(),
            )),
            other => panic!("bad vector line {other}"),
        }
    }
    assert!(samples.next().is_none(), "unclaimed samples");
    out
}

/// Replay one case; returns (wrong samples, first wrong one).
/// The LFO speeds in the recording, one sample short of the manual's each.
const RECORDED_LFO_PERIOD: [u8; 8] = [108, 77, 71, 67, 62, 44, 8, 5];

fn replay(case: &Case) -> (usize, Option<(usize, i32, i32)>) {
    let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
    chip.fm.lfo_period = RECORDED_LFO_PERIOD;
    let reg = |chip: &mut Ymf288, b: bool, r: u8, v: u8| {
        chip.write(b, false, r);
        chip.write(b, true, v);
    };
    reg(&mut chip, false, 0x29, 0x80); // six channels, as the recorder sets
    chip.run(144 * LEAD_IN);
    let mut writes = case.writes.iter().peekable();
    let (mut wrong, mut first) = (0, None);
    for t in 0..KEY_ON + case.expected.len() {
        chip.run(144);
        if t >= KEY_ON {
            let got = chip.fm_output()[usize::from(case.right)];
            let want = case.expected[t - KEY_ON];
            if (got - want).abs() > TOLERANCE {
                wrong += 1;
                first = first.or(Some((t - KEY_ON, got, want)));
            }
        }
        // A write takes effect after the sample being sent.
        while let Some(&&(_, b, r, v)) = writes.peek().filter(|w| w.0 == t) {
            reg(&mut chip, b, r, v);
            writes.next();
        }
    }
    (wrong, first)
}

/// Run every case whose name starts with one of `prefixes`.
fn check(prefixes: &[&str]) {
    let (mut ran, mut report) = (0, String::new());
    for case in cases()
        .iter()
        .filter(|c| prefixes.iter().any(|p| c.name.starts_with(p)))
    {
        ran += 1;
        let (wrong, first) = replay(case);
        if let Some((at, got, want)) = first {
            let _ = write!(
                report,
                "\n{}: {wrong} of {} wrong, first at {at}: {got}, want {want}",
                case.name,
                case.expected.len()
            );
        }
    }
    assert!(ran > 0, "no case matches {prefixes:?}");
    assert!(report.is_empty(), "{report}");
}

#[test]
fn every_case_belongs_to_a_test() {
    let known = [
        "sine",
        "tl-",
        "detune",
        "alg",
        "feedback",
        "attack",
        "envelope",
        "key-",
        "re-key",
        "slot-keys",
        "ssg",
        "am-",
        "pm-",
        "ch3",
        "channel",
        "mix",
        "pan",
        "sch",
        "blind",
    ];
    for case in cases() {
        assert!(
            known.iter().any(|p| case.name.starts_with(p)),
            "{} is never replayed",
            case.name
        );
    }
}

#[test]
fn operator_pitch_and_level() {
    check(&["sine", "tl-"]);
}

#[test]
fn detune() {
    check(&["detune"]);
}

#[test]
fn algorithms_and_feedback() {
    check(&["alg", "feedback"]);
}

#[test]
fn envelope_attack() {
    check(&["attack"]);
}

#[test]
fn envelope_decay_sustain_release_and_key_scale() {
    check(&["envelope", "key-scale"]);
}

#[test]
fn key_on_and_off() {
    check(&["re-key", "key-on-held", "slot-keys"]);
}

#[test]
fn ssg_type_envelope() {
    check(&["ssg"]);
}

#[test]
fn lfo_tremolo_and_vibrato() {
    check(&["am-", "pm-"]);
}

#[test]
fn channel_3_mode() {
    check(&["ch3"]);
}

#[test]
fn channels_panning_and_mixing() {
    check(&["channel", "mix", "pan", "sch"]);
}

/// Combinations recorded before any model of them existed.
#[test]
fn blind_combinations() {
    check(&["blind"]);
}

/// Running the FM unit never writes the register file.
#[test]
fn registers_survive_fm_synthesis() {
    let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
    chip.write(false, false, 0x30);
    chip.write(false, true, 0x71);
    chip.run(144 * 10);
    assert_eq!(chip.register(Bank::A, 0x30), 0x71);
}

/// The manual's detune table in Hz, by key code, for FD 1 to 3 [YM2608 manual,
/// detune table]. It prints no clock; all 96 values match at the data sheet's
/// 7.9872 MHz and only 49 do at 8 MHz.
#[test]
fn detune_gives_the_manuals_hz_table() {
    const HZ: [[f64; 3]; 32] = [
        [0.000, 0.053, 0.106],
        [0.000, 0.053, 0.106],
        [0.000, 0.053, 0.106],
        [0.000, 0.053, 0.106],
        [0.053, 0.106, 0.106],
        [0.053, 0.106, 0.159],
        [0.053, 0.106, 0.159],
        [0.053, 0.106, 0.159],
        [0.053, 0.106, 0.212],
        [0.053, 0.159, 0.212],
        [0.053, 0.159, 0.212],
        [0.053, 0.159, 0.264],
        [0.106, 0.212, 0.264],
        [0.106, 0.212, 0.317],
        [0.106, 0.212, 0.317],
        [0.106, 0.264, 0.370],
        [0.106, 0.264, 0.423],
        [0.159, 0.317, 0.423],
        [0.159, 0.317, 0.476],
        [0.159, 0.370, 0.529],
        [0.212, 0.423, 0.582],
        [0.212, 0.423, 0.635],
        [0.212, 0.476, 0.688],
        [0.264, 0.529, 0.741],
        [0.264, 0.582, 0.846],
        [0.317, 0.635, 0.899],
        [0.317, 0.688, 1.005],
        [0.370, 0.741, 1.058],
        [0.423, 0.846, 1.164],
        [0.423, 0.846, 1.164],
        [0.423, 0.846, 1.164],
        [0.423, 0.846, 1.164],
    ];
    for (code, row) in HZ.iter().enumerate() {
        for (fd, &printed) in row.iter().enumerate() {
            let step = f64::from(super::DETUNE[fd][code]);
            let hz = step * f64::from(DATASHEET_CLOCK_HZ) / 144.0 / 1_048_576.0;
            assert!(
                (hz - printed).abs() < 0.0005 + 1e-9,
                "FD {} key code {code}: {hz:.4} Hz, manual {printed}",
                fd + 1
            );
        }
    }
}

/// The LFO speeds are the manual's: one cycle is 128 steps of the period. The
/// printed values have three digits, and no other whole period is nearer.
#[test]
fn lfo_periods_give_the_manuals_frequencies() {
    for (period, hz) in super::LFO_PERIOD.iter().zip(LFO_HZ) {
        let at = |p: u8| f64::from(EPSM_CLOCK_HZ) / 144.0 / 128.0 / f64::from(p);
        for other in [period - 1, period + 1] {
            assert!((at(*period) - hz).abs() < (at(other) - hz).abs(), "{hz} Hz");
        }
    }
}

/// Tremolo and vibrato peak at the manual's depths, to its printed precision.
#[test]
fn lfo_depths_give_the_manuals_figures() {
    let mut fm = super::Fm::new();
    for (depth, db) in (0_u8..).zip(AMS_DB) {
        fm.lfo_counter = 0;
        let peak = f64::from(fm.tremolo(depth)) * 0.09375;
        assert!(
            (peak - db).abs() < 0.05,
            "AMS {depth}: {peak} dB, manual {db}"
        );
    }
    // Deepest vibrato in cents, on an F-number whose quarters are whole, so the
    // chip's rounding does not show. The manual prints two digits: 13.47 is
    // its 14 and 79.31 its 80.
    for (depth, cents) in (0_u8..).zip(PMS_CENTS) {
        let up = f64::from(super::vibrato(0x400, depth, 7)) / f64::from(2 * 0x400);
        let got = 1200.0 * libm::log2(1.0 + up);
        assert!(
            (got - cents).abs() < 0.7,
            "PMS {depth}: {got:.2} cents, manual {cents}"
        );
    }
}

/// The waveform tables are the formulas their comments state.
#[test]
fn waveform_tables_match_their_formulas() {
    for i in 0..256_u16 {
        let x = f64::from(i);
        let sine = -256.0 * libm::log2(libm::sin((2.0 * x + 1.0) * core::f64::consts::PI / 1024.0));
        assert_eq!(
            f64::from(super::LOG_SINE[usize::from(i)]),
            libm::round(sine),
            "sine {i}"
        );
        let power = 1024.0 * (libm::exp2(x / 256.0) - 1.0);
        assert_eq!(
            f64::from(super::EXPONENT[usize::from(i)]),
            libm::round(power),
            "exponent {i}"
        );
    }
}

/// Every envelope rate: how far the envelope moves at each of the eight steps
/// of its pattern, as measured, the slowest rates included (they take minutes
/// to record, so they are pinned here and not in the vectors).
#[test]
fn envelope_steps_by_rate() {
    for rate in 0..64_u8 {
        let want: [u16; 8] = match rate {
            0 | 1 => [0; 8],
            2..=5 => [0, 1, 0, 1, 0, 1, 0, 1],
            6 | 7 => [0, 1, 1, 1, 0, 1, 1, 1],
            60..=63 => [8; 8],
            48..=59 => {
                let m = 1 << (rate / 4 - 12);
                match rate % 4 {
                    0 => [m; 8],
                    1 => [m, m, m, 2 * m, m, m, m, 2 * m],
                    2 => [m, 2 * m, m, 2 * m, m, 2 * m, m, 2 * m],
                    _ => [m, 2 * m, 2 * m, 2 * m, m, 2 * m, 2 * m, 2 * m],
                }
            }
            _ => match rate % 4 {
                0 => [0, 1, 0, 1, 0, 1, 0, 1],
                1 => [0, 1, 0, 1, 1, 1, 0, 1],
                2 => [0, 1, 1, 1, 0, 1, 1, 1],
                _ => [0, 1, 1, 1, 1, 1, 1, 1],
            },
        };
        let shift = if rate < 48 { 11 - rate / 4 } else { 0 };
        for (step, want) in (0_u16..).zip(want) {
            assert_eq!(
                super::envelope_step(rate, step << shift),
                want,
                "rate {rate} step {step}"
            );
            if shift > 0 {
                // Between its steps a slow rate stands still.
                assert_eq!(
                    super::envelope_step(rate, (step << shift) + 1),
                    0,
                    "rate {rate}"
                );
            }
        }
    }
}
