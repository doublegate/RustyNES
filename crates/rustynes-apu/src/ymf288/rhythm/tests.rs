//! The rhythm unit against recorded vectors (D3).
//!
//! `scripts/epsm/rhythm_vectors.py` recorded them from a black-box emulator
//! playing drum data made by [`drum_data`], so no Yamaha data is involved. They
//! pin what that emulator does, not what a real chip does.

use super::super::{EPSM_CLOCK_HZ, SAMPLE_CYCLES, Ymf288};
use super::{RHYTHM_ROM_SIZE, RhythmRom, STEP};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write as _;

const SCRIPT: &str = include_str!("../../../tests/fixtures/ymf288_rhythm.vec");
const SAMPLES: &[u8] = include_bytes!("../../../tests/fixtures/ymf288_rhythm.bin");

/// The sample at which the cases key on; recording starts there.
const KEY_ON: usize = 400;
/// Samples run before the timeline starts, as in the FM vectors.
const LEAD_IN: u32 = 6145;

/// The generator in `rhythm_vectors.py`.
fn drum_data() -> RhythmRom {
    let mut x = 2608_u32;
    Arc::new(core::array::from_fn::<u8, RHYTHM_ROM_SIZE, _>(|_| {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7FFF_FFFF;
        x.to_le_bytes()[2]
    }))
}

fn reg(chip: &mut Ymf288, r: u8, v: u8) {
    chip.write(false, false, r);
    chip.write(false, true, v);
}

struct Case {
    name: &'static str,
    writes: Vec<(usize, u8, u8)>,
    expected: Vec<i32>,
    right: bool,
    skip: usize,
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
                    skip: f[4].parse().unwrap(),
                });
            }
            "w" if f[2] != "A" => panic!("the rhythm unit is in bank A"),
            "w" => out.last_mut().unwrap().writes.push((
                f[1].parse().unwrap(),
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

/// Every recorded sample must match exactly.
fn check(prefixes: &[&str]) {
    let (mut ran, mut report) = (0, String::new());
    for case in cases() {
        if !prefixes.iter().any(|p| case.name.starts_with(p)) {
            continue;
        }
        ran += 1;
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        chip.set_rhythm_rom(Some(drum_data()));
        chip.run(SAMPLE_CYCLES * LEAD_IN);
        let mut writes = case.writes.iter().peekable();
        let (mut wrong, mut first) = (0, None);
        let start = KEY_ON + case.skip;
        for t in 0..start + case.expected.len() {
            chip.run(SAMPLE_CYCLES);
            if t >= start {
                let got = chip.rhythm_output()[usize::from(case.right)];
                let want = case.expected[t - start];
                if got != want {
                    wrong += 1;
                    first = first.or(Some((t - start, got, want)));
                }
            }
            while let Some(&&(_, r, v)) = writes.peek().filter(|w| w.0 == t) {
                reg(&mut chip, r, v);
                writes.next();
            }
        }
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
fn whole_drums() {
    check(&["whole"]);
}

#[test]
fn drums_step_on_a_fixed_grid() {
    check(&["grid"]);
}

#[test]
fn levels_and_panning() {
    check(&["level", "pan"]);
}

#[test]
fn stopping_and_retriggering() {
    check(&["stop", "retrigger"]);
}

#[test]
fn all_six_together() {
    check(&["all"]);
}

#[test]
fn every_case_belongs_to_a_test() {
    let known = ["whole", "grid", "level", "pan", "stop", "retrigger", "all"];
    for case in cases() {
        assert!(
            known.iter().any(|p| case.name.starts_with(p)),
            "{}",
            case.name
        );
    }
}

/// Without the user's ROM the registers work and nothing sounds (D-1).
#[test]
fn silent_without_a_rom() {
    let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
    assert!(!chip.has_rhythm_rom());
    let play = |chip: &mut Ymf288| {
        reg(chip, 0x11, 0x3F);
        reg(chip, 0x18, 0xDF);
        reg(chip, 0x10, 0x01);
        (0..500).any(|_| {
            chip.run(SAMPLE_CYCLES);
            chip.rhythm_output() != [0, 0]
        })
    };
    assert!(!play(&mut chip));
    assert_eq!(chip.register(super::super::Bank::A, 0x18), 0xDF);
    // A drum keyed on without the ROM does not start when the ROM arrives.
    reg(&mut chip, 0x10, 0x01);
    chip.run(SAMPLE_CYCLES);
    chip.set_rhythm_rom(Some(drum_data()));
    assert!(chip.has_rhythm_rom());
    for _ in 0..500 {
        chip.run(SAMPLE_CYCLES);
        assert_eq!(chip.rhythm_output(), [0, 0]);
    }
    assert!(play(&mut chip));
    // Taking the ROM away stops a sounding drum.
    reg(&mut chip, 0x10, 0x01);
    chip.set_rhythm_rom(None);
    chip.run(SAMPLE_CYCLES);
    assert_eq!(chip.rhythm_output(), [0, 0]);
}

/// Yamaha: both level controls are 0.75 dB a step, and the total level's lowest
/// setting is about -47.5 dB, not silence [YM2608 manual]. The recording
/// emulator is silent from 63 steps down; here the manual wins.
#[test]
fn levels_follow_the_manual() {
    let peak = |tl: u8, il: u8| {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        chip.set_rhythm_rom(Some(drum_data()));
        reg(&mut chip, 0x11, tl);
        reg(&mut chip, 0x19, 0xC0 | il);
        reg(&mut chip, 0x10, 0x02);
        (0..3000)
            .map(|_| {
                chip.run(SAMPLE_CYCLES);
                chip.rhythm_output()[0].abs()
            })
            .max()
            .unwrap()
    };
    let full = f64::from(peak(63, 31));
    // Rounding to a multiple of 4 hides the law below about 40 dB.
    for (tl, il, steps, tolerance) in [
        (62, 31, 1, 0.2),
        (63, 30, 1, 0.2),
        (55, 31, 8, 0.1),
        (63, 0, 31, 0.6),
        (47, 23, 24, 0.2),
        (31, 31, 32, 0.2),
        (0, 31, 63, 1.0),
    ] {
        let db = 20.0 * libm::log10(f64::from(peak(tl, il)) / full);
        let want = -0.75 * f64::from(steps);
        assert!(
            (db - want).abs() < tolerance,
            "TL {tl} IL {il}: {db:.2} dB, want {want}"
        );
    }
}

/// The published step table is a rule: each entry is the whole number below
/// `16 * 1.1^n`, for all 49 [Dialogic 1988, table 2].
#[test]
fn step_table_grows_by_a_tenth() {
    for (n, &step) in (0_u16..).zip(&STEP) {
        let ideal = libm::floor(16.0 * libm::pow(1.1, f64::from(n)));
        assert!(
            (f64::from(step) - ideal).abs() < 0.5,
            "step {n}: {step}, {ideal}"
        );
    }
    assert_eq!((STEP[0], STEP[48]), (16, 1552));
}

/// A key-on without the ROM is lost at once, not at the next sample, and
/// changing the ROM silences whatever was playing.
#[test]
fn changing_the_rom_leaves_nothing_behind() {
    let ready = || {
        let mut chip = Ymf288::new(EPSM_CLOCK_HZ);
        reg(&mut chip, 0x11, 0x3F);
        reg(&mut chip, 0x18, 0xDF);
        chip
    };
    let quiet = |chip: &mut Ymf288| {
        (0..500).all(|_| {
            chip.run(SAMPLE_CYCLES);
            chip.rhythm_output() == [0, 0]
        })
    };
    let mut chip = ready();
    reg(&mut chip, 0x10, 0x01);
    chip.set_rhythm_rom(Some(drum_data()));
    assert!(quiet(&mut chip), "keyed on before the ROM came");

    reg(&mut chip, 0x10, 0x01);
    chip.run(SAMPLE_CYCLES * 200);
    assert_ne!(chip.rhythm_output(), [0, 0]);
    chip.set_rhythm_rom(None);
    assert_eq!(chip.rhythm_output(), [0, 0], "output left standing");
    chip.set_rhythm_rom(Some(drum_data()));
    assert!(quiet(&mut chip), "resumed on the new ROM");
}

/// Far down, where the recording emulator is already silent, levels round toward
/// zero: rounding down would leave a one-sided offset. They still fall steadily.
#[test]
fn the_quietest_levels_have_no_offset() {
    let level = |accumulator: i16, attenuation: u8| {
        let mut voice = super::Voice::new();
        voice.accumulator = accumulator;
        voice.level(attenuation)
    };
    for attenuation in 63..=94 {
        for accumulator in 0..=2047 {
            assert_eq!(
                level(-accumulator, attenuation),
                -level(accumulator, attenuation),
                "{accumulator} at {attenuation}"
            );
        }
        for accumulator in [2047, 900, -900, -2048] {
            let quieter = level(accumulator, attenuation).abs();
            assert!(quieter <= level(accumulator, attenuation - 1).abs());
        }
    }
    // 63 steps is about -47 dB of 15,352; the quietest is the smallest step.
    assert_eq!(level(2047, 63), 60);
    assert_eq!((level(-2048, 94), level(900, 94)), (-4, 0));
}
