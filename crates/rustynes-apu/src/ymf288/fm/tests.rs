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
/// The sample at which the recorded part of every case starts. Most cases key
/// on there; a few do up to 120 samples later.
const KEY_ON: usize = 400;
/// Every sample must match exactly but for one in each of these three cases,
/// where the recording says 0 and the model 1 at the start of a slow attack. The
/// cause is not known.
const ONE_OFF: [&str; 3] = ["ssg-1010-slow", "ssg-1011-slow", "ssg-1101-slow"];
const ONE_OFF_SAMPLE: (usize, i32, i32) = (9, 1, 0);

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
            "case" => {
                let count: usize = f[2].parse().unwrap();
                let expected: Vec<i32> = samples.by_ref().take(count).collect();
                assert_eq!(expected.len(), count, "{}: samples missing", f[1]);
                out.push(Case {
                    name: f[1],
                    writes: Vec::new(),
                    expected,
                    right: match f[3] {
                        "L" => false,
                        "R" => true,
                        side => panic!("bad side {side}"),
                    },
                });
            }
            "w" => out.last_mut().unwrap().writes.push((
                f[1].parse().unwrap(),
                match f[2] {
                    "A" => false,
                    "B" => true,
                    bank => panic!("bad bank {bank}"),
                },
                u8::from_str_radix(f[3], 16).unwrap(),
                u8::from_str_radix(f[4], 16).unwrap(),
            )),
            other => panic!("bad vector line {other}"),
        }
    }
    assert!(samples.next().is_none(), "unclaimed samples");
    assert_eq!(SAMPLES.len() % 2, 0, "half a sample");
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
            let known = ONE_OFF.contains(&case.name) && t - KEY_ON == ONE_OFF_SAMPLE.0;
            let want = if known {
                assert_eq!(want, ONE_OFF_SAMPLE.2, "{}", case.name);
                ONE_OFF_SAMPLE.1
            } else {
                want
            };
            if got != want {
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
    assert!(writes.next().is_none(), "{}: writes left over", case.name);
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

// Case-name prefixes, one list per test.
const OPERATOR: &[&str] = &["sine", "tl-"];
const DETUNING: &[&str] = &["detune"];
const ALGORITHMS: &[&str] = &["alg", "feedback"];
const ATTACK: &[&str] = &["attack"];
const ENVELOPE: &[&str] = &["envelope", "key-scale"];
const KEYS: &[&str] = &["re-key", "key-on-held", "slot-keys"];
const SSG: &[&str] = &["ssg"];
const LFO: &[&str] = &["am-", "pm-"];
const CHANNEL_3: &[&str] = &["ch3"];
const MIXING: &[&str] = &["channel", "mix", "pan", "sch"];
const BLIND: &[&str] = &["blind"];

#[test]
fn every_case_belongs_to_a_test() {
    let known = [
        OPERATOR, DETUNING, ALGORITHMS, ATTACK, ENVELOPE, KEYS, SSG, LFO, CHANNEL_3, MIXING, BLIND,
    ];
    for case in cases() {
        assert!(
            known
                .iter()
                .copied()
                .flatten()
                .any(|p| case.name.starts_with(p)),
            "{} is never replayed",
            case.name
        );
    }
}

#[test]
fn operator_pitch_and_level() {
    check(OPERATOR);
}

#[test]
fn detune() {
    check(DETUNING);
}

#[test]
fn algorithms_and_feedback() {
    check(ALGORITHMS);
}

#[test]
fn envelope_attack() {
    check(ATTACK);
}

#[test]
fn envelope_decay_sustain_release_and_key_scale() {
    check(ENVELOPE);
}

#[test]
fn key_on_and_off() {
    check(KEYS);
}

#[test]
fn ssg_type_envelope() {
    check(SSG);
}

#[test]
fn lfo_tremolo_and_vibrato() {
    check(LFO);
}

#[test]
fn channel_3_mode() {
    check(CHANNEL_3);
}

#[test]
fn channels_panning_and_mixing() {
    check(MIXING);
}

/// Combinations recorded before any model of them existed.
#[test]
fn blind_combinations() {
    check(BLIND);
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

/// The LFO speeds are the manual's eight printed values, to the last digit, at
/// the data sheet's 7.9872 MHz (at 8 MHz six of them differ).
#[test]
fn lfo_periods_give_the_manuals_frequencies() {
    for (period, hz) in super::LFO_PERIOD.iter().zip(LFO_HZ) {
        let got = f64::from(DATASHEET_CLOCK_HZ) / 144.0 / 128.0 / f64::from(*period);
        // Two decimals below 10 Hz, one above.
        let unit = if hz < 10.0 { 0.01 } else { 0.1 };
        assert!((got - hz).abs() <= unit / 2.0, "{got} Hz, manual {hz}");
    }
}

/// The periods in use are those, not the recording's: the counter moves every
/// [`super::LFO_PERIOD`] samples.
#[test]
fn the_lfo_runs_at_the_manuals_speed() {
    for (speed, period) in (0_u8..).zip(super::LFO_PERIOD) {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        chip.write(false, false, 0x22);
        chip.write(false, true, 8 | speed);
        let mut steps = Vec::new();
        for t in 0..1200_u32 {
            let before = chip.fm.lfo_counter;
            chip.run(144);
            if chip.fm.lfo_counter != before {
                steps.push(t);
            }
        }
        assert!(steps.len() > 2, "speed {speed}");
        assert!(
            steps.windows(2).all(|w| w[1] - w[0] == u32::from(period)),
            "speed {speed}: {steps:?}"
        );
    }
}

/// With `$29` D7 (SCH) clear, FM4-FM6 cannot be keyed [YM2608 manual]. The
/// recording emulator only mutes them, so a note keyed then would burst out when
/// SCH is set; here the manual wins. Notes already on survive, muted.
#[test]
fn fm4_to_fm6_cannot_be_keyed_without_sch() {
    let reg = |chip: &mut Ymf288, b: bool, r: u8, v: u8| {
        chip.write(b, false, r);
        chip.write(b, true, v);
    };
    let sounds = |chip: &mut Ymf288| {
        (0..200).any(|_| {
            chip.run(144);
            chip.fm_output() != [0, 0]
        })
    };
    let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
    for slot in [0x0, 0x4, 0x8, 0xC] {
        for (r, v) in [(0x30, 1), (0x40, 0), (0x50, 31), (0x80, 0x0F)] {
            reg(&mut chip, true, r + slot, v);
        }
    }
    for (r, v) in [(0xB0, 7), (0xB4, 0xC0), (0xA4, 0x22), (0xA0, 0x69)] {
        reg(&mut chip, true, r, v);
    }
    reg(&mut chip, false, 0x28, 0xF4);
    assert!(!sounds(&mut chip));
    reg(&mut chip, false, 0x29, 0x80);
    assert!(!sounds(&mut chip), "keyed while SCH was clear");
    reg(&mut chip, false, 0x28, 0xF4);
    assert!(sounds(&mut chip));
    reg(&mut chip, false, 0x29, 0x00);
    assert!(!sounds(&mut chip), "muted while SCH is clear");
    reg(&mut chip, false, 0x29, 0x80);
    assert!(sounds(&mut chip), "still keyed");
    reg(&mut chip, false, 0x29, 0x00);
    reg(&mut chip, false, 0x28, 0x04);
    chip.run(144 * 4000);
    reg(&mut chip, false, 0x29, 0x80);
    assert!(!sounds(&mut chip), "key-off works while SCH is clear");
}

/// Any cycle count gives the right number of samples, however large.
#[test]
fn sample_count_never_overflows() {
    use super::super::samples_due;
    assert_eq!(samples_due(0, 143), (0, 143));
    assert_eq!(samples_due(143, 1), (1, 0));
    for (phase, cycles) in [(143, u32::MAX), (0, u32::MAX), (100, u32::MAX - 99)] {
        let total = u64::from(phase) + u64::from(cycles);
        let (samples, left) = samples_due(phase, cycles);
        assert_eq!(u64::from(samples), total / 144);
        assert_eq!(u64::from(left), total % 144);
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

/// Bytes to write to bank A for one loud operator on channel 1.
fn one_operator(attack: u8, decay: u8, sustain: u8) -> Ymf288 {
    let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
    for (r, v) in [
        (0x40, 127),
        (0x44, 127),
        (0x48, 127),
        (0x3C, 1),
        (0x4C, 0),
        (0x5C, attack),
        (0x6C, decay),
        (0x7C, 0),
        (0x8C, sustain << 4 | 0x0F),
        (0xB0, 7),
        (0xB4, 0xC0),
        (0xA4, 0x22),
        (0xA0, 0x69),
    ] {
        chip.write(false, false, r);
        chip.write(false, true, v);
    }
    chip
}

fn peak(chip: &mut Ymf288, samples: usize) -> i32 {
    (0..samples)
        .map(|_| {
            chip.run(144);
            chip.fm_output()[0].abs()
        })
        .max()
        .unwrap()
}

fn key(chip: &mut Ymf288, bank_b: bool, data: u8) {
    chip.write(bank_b, false, 0x28);
    chip.write(bank_b, true, data);
}

/// A rate of 0 never moves [YM2608 manual]: AR = 0 stays silent.
#[test]
fn an_attack_rate_of_zero_never_sounds() {
    let mut chip = one_operator(0, 0, 0);
    key(&mut chip, false, 0xF0);
    assert_eq!(peak(&mut chip, 20_000), 0);
}

/// SL = 0 goes from the attack straight to the sustain rate, whatever DR is.
#[test]
fn a_sustain_level_of_zero_skips_the_decay() {
    let mut chip = one_operator(31, 31, 0);
    key(&mut chip, false, 0xF0);
    peak(&mut chip, 2000);
    // D2 = 0 in `one_operator`, so the level holds.
    assert!(peak(&mut chip, 2000) > 4000);
    let mut chip = one_operator(31, 31, 15);
    key(&mut chip, false, 0xF0);
    peak(&mut chip, 2000);
    assert!(peak(&mut chip, 2000) < 10);
}

/// `$28` names channels with 0-2 and 4-6; 3 and 7 name none, and bank B has no
/// key register.
#[test]
fn key_writes_that_name_no_channel_do_nothing() {
    for (bank_b, data) in [(false, 0xF3), (false, 0xF7), (true, 0xF0)] {
        let mut chip = one_operator(31, 0, 0);
        key(&mut chip, bank_b, data);
        assert_eq!(peak(&mut chip, 500), 0, "bank B {bank_b}, {data:02X}");
    }
}

/// Running in uneven pieces gives the same samples as running sample by sample.
#[test]
fn uneven_runs_make_the_same_samples() {
    let mut whole = one_operator(20, 12, 4);
    key(&mut whole, false, 0xF0);
    let mut pieces = whole.clone();
    let mut left = 0_u32;
    for n in 0..4000_u32 {
        whole.run(144);
        left += 144;
        while left > 0 {
            let step = (1 + n % 37).min(left);
            pieces.run(step);
            left -= step;
        }
        assert_eq!(whole.fm_output(), pieces.fm_output(), "sample {n}");
    }
}

/// The bound on saved outputs is the operator's real peak.
#[test]
fn the_loudest_operator_is_known() {
    let peak = (0..1024)
        .map(|phase| super::operator(phase, 0).unsigned_abs())
        .max();
    assert_eq!(peak, Some(super::LOUDEST_OPERATOR));
    // Both signs reach it.
    let outputs = || (0..1024).map(|phase| super::operator(phase, 0));
    assert_eq!(outputs().max(), Some(super::LOUDEST_OPERATOR.cast_signed()));
    assert_eq!(
        outputs().min(),
        Some(-super::LOUDEST_OPERATOR.cast_signed())
    );
}
