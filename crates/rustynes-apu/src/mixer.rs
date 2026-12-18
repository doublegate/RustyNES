//! Non-linear lookup-table mixer + analog-style filter chain.
//!
//! Per `docs/apu-2a03.md` §Mixer.  Two stages:
//!
//! 1. **Mixer** — non-linear sum of channel outputs into a normalized
//!    floating-point sample in `[0.0, ~1.0]`.  Implemented as two lookup
//!    tables computed once at construction.
//!
//! 2. **Filter chain** — first-order high-pass at 90 Hz, first-order low-pass
//!    at 14 kHz (see [`FilterModel`]).  Applied at the host sample
//!    rate (44.1 kHz default; configurable).  Bilinear-transform coefficients.

use core::f32::consts::PI;

// `f32::exp` is in `std::f32::FloatCore` (auto-imported in libstd) but not in
// `core` (no_std). We route through `libm::expf` so the same math compiles on
// both desktop and the `thumbv7em-none-eabihf` no_std target. The numeric
// output matches `f32::exp` for the inputs we use (filter coefficient
// initialization only; not on the per-sample hot path).
#[inline]
fn expf(x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        x.exp()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::expf(x)
    }
}

/// Pre-computed mixer state.
#[derive(Debug, Clone)]
pub struct Mixer {
    /// `pulse_table[i]` for `i = pulse1 + pulse2`, 0..=30.
    pulse_table: [f32; 31],
    /// `tnd_table[i]` for `i = 3*tri + 2*noise + dmc`, 0..=202.
    tnd_table: [f32; 203],
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    /// Build the lookup tables.  Closed-form formulas from blargg's
    /// "APU Mixer" docs.
    #[must_use]
    pub fn new() -> Self {
        let mut pulse_table = [0.0f32; 31];
        for (i, slot) in pulse_table.iter_mut().enumerate().skip(1) {
            #[allow(clippy::cast_precision_loss)]
            let n = i as f32;
            *slot = 95.52 / (8128.0 / n + 100.0);
        }
        let mut tnd_table = [0.0f32; 203];
        for (i, slot) in tnd_table.iter_mut().enumerate().skip(1) {
            #[allow(clippy::cast_precision_loss)]
            let n = i as f32;
            *slot = 163.67 / (24329.0 / n + 100.0);
        }
        Self {
            pulse_table,
            tnd_table,
        }
    }

    /// Mix one sample.  Inputs are the per-cycle channel outputs:
    /// pulse 1/2 (0..=15), triangle (0..=15), noise (0..=15), dmc (0..=127).
    /// Returns a value in `[0.0, ~1.0]`.
    #[must_use]
    pub fn mix(&self, p1: u8, p2: u8, tri: u8, noise: u8, dmc: u8) -> f32 {
        let p_idx = (p1 + p2) as usize;
        let t_idx = (3 * u16::from(tri) + 2 * u16::from(noise) + u16::from(dmc)) as usize;
        // Indexing is safe since p1+p2 <= 30 and 3*tri+2*noise+dmc <= 3*15+2*15+127 = 202.
        self.pulse_table[p_idx] + self.tnd_table[t_idx]
    }
}

/// Single-pole IIR filter.  `lpf` flag controls whether it's a low-pass or
/// high-pass.
///
/// Bilinear-transform of the analog single-pole prototype.  See nesdev wiki
/// "APU Mixer" §Emulation.
#[derive(Debug, Clone, Copy)]
pub struct OnePole {
    /// Filter coefficient.  For HPF: `b1 = exp(-2*pi*fc/fs)`.  For LPF:
    /// `a0 = 1 - exp(-2*pi*fc/fs)`.
    pub(crate) coeff: f32,
    /// Last input sample.
    pub(crate) prev_in: f32,
    /// Last output sample.
    pub(crate) prev_out: f32,
    /// Filter mode.
    pub(crate) is_hpf: bool,
}

impl OnePole {
    /// New high-pass filter at `cutoff` Hz, sample rate `fs` Hz.
    #[must_use]
    pub fn high_pass(cutoff: f32, fs: f32) -> Self {
        // y[n] = b1 * (y[n-1] + x[n] - x[n-1])
        // b1 = exp(-2*pi*fc/fs)
        let coeff = expf(-2.0 * PI * cutoff / fs);
        Self {
            coeff,
            prev_in: 0.0,
            prev_out: 0.0,
            is_hpf: true,
        }
    }

    /// New low-pass filter at `cutoff` Hz, sample rate `fs` Hz.
    #[must_use]
    pub fn low_pass(cutoff: f32, fs: f32) -> Self {
        // y[n] = y[n-1] + a0 * (x[n] - y[n-1])
        let a0 = 1.0 - expf(-2.0 * PI * cutoff / fs);
        Self {
            coeff: a0,
            prev_in: 0.0,
            prev_out: 0.0,
            is_hpf: false,
        }
    }

    /// One sample through the filter as a high-pass:
    /// `y = coeff * (prev_out + x - prev_in)`. [`Self::process`] picks this or
    /// [`Self::process_lpf`] from `is_hpf` per call; [`FilterChain`] knows each
    /// stage's kind and calls the right one directly, which drops that branch
    /// from every output sample (v3.2.0, byte-identical: the same expression).
    #[inline]
    pub fn process_hpf(&mut self, x: f32) -> f32 {
        let y = self.coeff * (self.prev_out + x - self.prev_in);
        self.prev_in = x;
        self.prev_out = y;
        y
    }

    /// One sample through the filter as a low-pass:
    /// `y = prev_out + coeff * (x - prev_out)`. See [`Self::process_hpf`].
    #[inline]
    pub fn process_lpf(&mut self, x: f32) -> f32 {
        let y = self.prev_out + self.coeff * (x - self.prev_out);
        self.prev_in = x;
        self.prev_out = y;
        y
    }

    /// Process one sample, as a high-pass or a low-pass per `is_hpf`.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if self.is_hpf {
            self.process_hpf(x)
        } else {
            self.process_lpf(x)
        }
    }

    /// Reset filter state.
    pub fn reset(&mut self) {
        self.prev_in = 0.0;
        self.prev_out = 0.0;
    }
}

/// v2.1.3 — the analog output-filter model the APU emulates.
///
/// The console hardware genuinely differs here (nesdev "APU Mixer"): the NES
/// front-loader high-passes at 90 Hz, while the
/// Famicom uses a gentler 37 Hz high-pass. `Clean` is a modern full-range
/// option (no audible high-pass — the character Mesen2 / FCEUX / Nestopia
/// produce). This only affects the tonal
/// balance of the output; it never changes channel content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterModel {
    /// **NES front-loader** — HPF 90 Hz → LPF 14 kHz (nesdev "APU Mixer"). Default.
    ///
    /// Up to v3.7.5 this also had a 440 Hz high-pass, which the wiki listed until
    /// 2026-10-27 and then withdrew as wrong (revision 24528). It cut the bass and
    /// the triangle hard: 13 dB at 100 Hz. Removing it changed every sample, so
    /// `EMULATION_EPOCH` rose to 13 with it.
    #[default]
    NesRf,
    /// **Famicom** — a single HPF ~37 Hz → LPF 14 kHz (nesdev Famicom spec).
    /// A little more low end than the NES circuit.
    Famicom,
    /// **Clean / full-range** — only a gentle ~10 Hz DC-block HPF → LPF 14 kHz.
    /// Keeps all bass; closest to Mesen2 / FCEUX (which apply no high-pass).
    Clean,
}

/// 3-stage filter chain. The stages are model-dependent (see [`FilterModel`]);
/// the default [`FilterModel::NesRf`] is HPF 90 Hz → LPF 14 kHz.
#[derive(Debug, Clone, Copy)]
pub struct FilterChain {
    pub(crate) hp1: OnePole,
    pub(crate) hp2: OnePole,
    pub(crate) lp: OnePole,
}

impl FilterChain {
    /// Build the default (NES front-loader) filter chain at `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        Self::for_model(sample_rate, FilterModel::NesRf)
    }

    /// Build the filter chain for a specific [`FilterModel`] at `sample_rate` Hz.
    ///
    /// The struct always keeps three one-pole stages. Since v3.8.0 no model has a
    /// second high-pass: the NES model bypasses the stage (a 0 Hz corner, see
    /// [`Self::process`]), and the softer models still neutralize it by setting its corner near-DC (~1 Hz, coefficient
    /// ≈ 1.0 → effectively transparent), so no struct/save-state layout changes.
    #[must_use]
    pub fn for_model(sample_rate: u32, model: FilterModel) -> Self {
        #[allow(clippy::cast_precision_loss)]
        let fs = sample_rate as f32;
        // A ~1 Hz high-pass is an all-but-transparent DC blocker used to
        // "disable" the second HPF stage, kept so the save-state layout holds.
        let neutral_hpf = 1.0;
        match model {
            FilterModel::NesRf => Self {
                hp1: OnePole::high_pass(90.0, fs),
                hp2: OnePole::high_pass(0.0, fs), // bypassed, see `process`
                lp: OnePole::low_pass(14_000.0, fs),
            },
            FilterModel::Famicom => Self {
                hp1: OnePole::high_pass(37.0, fs),
                hp2: OnePole::high_pass(neutral_hpf, fs),
                lp: OnePole::low_pass(14_000.0, fs),
            },
            FilterModel::Clean => Self {
                hp1: OnePole::high_pass(10.0, fs),
                hp2: OnePole::high_pass(neutral_hpf, fs),
                lp: OnePole::low_pass(14_000.0, fs),
            },
        }
    }

    /// Process one sample through all three stages: two high-passes, then the
    /// low-pass. Each stage's kind is fixed at construction, so this calls
    /// [`OnePole::process_hpf`] / [`OnePole::process_lpf`] directly.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let a = self.hp1.process_hpf(x);
        // A 0 Hz corner (coefficient exactly 1) means "no such stage". Running it
        // would be `y = prev_out + x - prev_in`, which keeps any offset a save
        // state from v3.7.5 left between the two for ever, so the stage is skipped
        // and follows its input. A 1 Hz corner is not the same as no stage: it
        // adds a tail that fades over a second, which the circuit does not have.
        let b = if self.hp2.coeff < 1.0 {
            self.hp2.process_hpf(a)
        } else {
            self.hp2.prev_in = a;
            self.hp2.prev_out = a;
            a
        };
        self.lp.process_lpf(b)
    }

    /// Reset filter state.
    pub fn reset(&mut self) {
        self.hp1.reset();
        self.hp2.reset();
        self.lp.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulse_table_zero_at_zero() {
        let m = Mixer::new();
        assert_eq!(m.pulse_table[0], 0.0);
    }

    #[test]
    fn pulse_table_within_tolerance() {
        // Spot-check pulse_table[15+15] (max pulse output).
        let m = Mixer::new();
        // Closed-form: 95.52 / (8128/30 + 100) = ~0.2581.
        let expected = 95.52 / (8128.0 / 30.0 + 100.0);
        let diff = (m.pulse_table[30] - expected).abs();
        assert!(diff < 0.001 * expected.max(0.0001));
    }

    #[test]
    fn tnd_table_zero_at_zero() {
        let m = Mixer::new();
        assert_eq!(m.tnd_table[0], 0.0);
    }

    #[test]
    fn filter_models_differ_in_low_end() {
        // v2.1.3 — the softer models keep more bass. For a one-pole HPF,
        // coeff = exp(-2*pi*fc/fs): a HIGHER corner → SMALLER coeff → more
        // low-end removed. Every model's second stage is neutral since v3.8.0.
        let fs = 44_100;
        let nes = FilterChain::for_model(fs, FilterModel::NesRf);
        let fami = FilterChain::for_model(fs, FilterModel::Famicom);
        let clean = FilterChain::for_model(fs, FilterModel::Clean);
        // NesRf default is byte-identical to the historical `new`.
        let legacy = FilterChain::new(fs);
        assert_eq!(nes.hp1.coeff, legacy.hp1.coeff);
        assert_eq!(nes.hp2.coeff, legacy.hp2.coeff);
        // No model has a second high-pass: the 440 Hz one was withdrawn.
        assert_eq!(nes.hp2.coeff, 1.0, "NesRf bypasses hp2");
        assert!(fami.hp2.coeff > 0.999, "Famicom hp2 near-transparent");
        assert!(clean.hp2.coeff > 0.999, "Clean hp2 near-transparent");
        // First HPF corner gentler on Famicom (37) than NesRf (90), gentlest on
        // Clean (10): gentler corner → larger coeff.
        assert!(
            fami.hp1.coeff > nes.hp1.coeff,
            "Famicom 37Hz gentler than 90Hz"
        );
        assert!(clean.hp1.coeff > fami.hp1.coeff, "Clean 10Hz gentlest");
        // All keep the same 14 kHz low-pass.
        assert_eq!(nes.lp.coeff, fami.lp.coeff);
        assert_eq!(nes.lp.coeff, clean.lp.coeff);
    }

    /// The default chain's gain, measured with sines, against the two corners the
    /// nesdev "APU Mixer" page gives for the NES: a first-order high-pass at 90 Hz
    /// and a first-order low-pass at 14 kHz. The sweep stops at 1 kHz because the
    /// low-pass stage's discretisation, which is older and unchanged, departs from
    /// the analog curve near its own corner. The 440 Hz high-pass that shipped up
    /// to v3.7.5 misses by 13 dB at 100 Hz.
    #[test]
    fn the_nes_filter_matches_the_documented_corners() {
        let fs = 48_000_u32;
        for hz in [20.0_f64, 40.0, 60.0, 100.0, 200.0, 440.0, 1000.0] {
            let mut chain = FilterChain::new(fs);
            let w = 2.0 * core::f64::consts::PI * hz / f64::from(fs);
            let (mut re, mut im) = (0.0_f64, 0.0_f64);
            // One second to settle, then one second: whole cycles at every `hz`.
            for n in 0..2 * fs {
                let phase = w * f64::from(n);
                #[allow(clippy::cast_possible_truncation)]
                let y = f64::from(chain.process(libm::sin(phase) as f32));
                if n >= fs {
                    re += y * libm::sin(phase);
                    im += y * libm::cos(phase);
                }
            }
            let gain = 2.0 * libm::sqrt(re * re + im * im) / f64::from(fs);
            let high = (hz / 90.0) / libm::sqrt(1.0 + (hz / 90.0) * (hz / 90.0));
            let low = 1.0 / libm::sqrt(1.0 + (hz / 14_000.0) * (hz / 14_000.0));
            let off_db = 20.0 * libm::log10(gain / (high * low));
            assert!(off_db.abs() < 0.1, "{hz} Hz is {off_db:.2} dB off");
        }
    }

    /// A v3.7.5 state carries the 440 Hz stage's history. The bypass must drop it,
    /// not hold it as a constant offset.
    #[test]
    fn an_old_second_stage_leaves_no_offset() {
        let mut chain = FilterChain::new(44_100);
        chain.hp2.prev_in = 0.4;
        chain.hp2.prev_out = -0.3;
        let mut last = 1.0;
        for _ in 0..44_100 {
            last = chain.process(0.0);
        }
        assert!(last.abs() < 1e-6, "{last}");
    }

    /// A step dies away at the 90 Hz stage's rate: gone in a tenth of a second. A
    /// 1 Hz stage behind it would still hold about 0.006 then. The bound is above
    /// the 0.000005 or so where `f32` rounding stops the decay.
    #[test]
    fn the_nes_filter_has_no_slow_tail() {
        let mut chain = FilterChain::new(44_100);
        let mut last = 0.0;
        for _ in 0..4_410 {
            last = chain.process(1.0);
        }
        assert!(last.abs() < 1e-4, "{last}");
    }

    #[test]
    fn mix_zero_when_all_silent() {
        let m = Mixer::new();
        assert_eq!(m.mix(0, 0, 0, 0, 0), 0.0);
    }

    #[test]
    fn mix_within_unit_range() {
        let m = Mixer::new();
        let v = m.mix(15, 15, 15, 15, 127);
        assert!(v > 0.0 && v < 1.5, "max-mixed sample = {v}");
    }

    #[test]
    fn highpass_decays_dc() {
        let mut hp = OnePole::high_pass(90.0, 44_100.0);
        let mut last = 0.0;
        for _ in 0..1000 {
            last = hp.process(0.5);
        }
        // DC should be heavily attenuated -- result near zero.
        assert!(last.abs() < 0.01);
    }

    #[test]
    fn lowpass_passes_dc() {
        let mut lp = OnePole::low_pass(14_000.0, 44_100.0);
        let mut last = 0.0;
        for _ in 0..100 {
            last = lp.process(0.5);
        }
        // After settling, output ~= input.
        assert!((last - 0.5).abs() < 0.01);
    }
}
