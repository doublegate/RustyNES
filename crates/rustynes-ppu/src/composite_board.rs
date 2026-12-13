//! Board-level composite output stage (v3.7.4 `VC-1`): the console's video
//! amplifier and RC network, as an optional FIR filter on the composite signal.
//!
//! # What this models
//!
//! The 2C02 drives its composite waveform out of pin 21 (`VOUT`), but a TV
//! never sees that pin directly. The console buffers it through a PNP emitter
//! follower (a 2SA937) and couples it to the jack through a series resistor and
//! a shunt capacitor. The `NESdev` wiki's *PPU pinout* page ("Composite Video
//! Output") documents that circuit with its component values, citing
//! <https://forums.nesdev.org/viewtopic.php?f=9&t=18508>:
//!
//! ```text
//!   +5 V --- 300 ohm ---+ (emitter)
//!                       |
//!   PPU.21 --- (base) 2SA937 --- 220 uF --- 110 ohm ---+--- jack (75 ohm TV)
//!                                                      |
//!                                                    560 pF
//!                                                      |
//!   PPU.20 (GND) --------------------------------------+
//! ```
//!
//! This module is written from that published schematic and from the wiki's
//! *NTSC video* page (the 12-phase, ~42.95 MHz colour generator). It does not
//! derive from, and was not written with reference to, any emulator or HDL
//! source; `NES_MiSTer` PR #468 (an HDL composite encoder) was never read.
//!
//! # The circuit as a filter
//!
//! * **The emitter follower** is a unity-gain buffer. Its output resistance is
//!   the small-signal `r_e = V_T / I_E` (about 2 ohm at the ~12 mA the 300 ohm
//!   emitter resistor sets) plus the PPU's own output impedance divided by the
//!   transistor's beta. Neither is on the schematic, so
//!   [`BoardStage::NES_FRONT_LOADER`] carries a nominal 5 ohm and says so: it
//!   moves the pole by about 3 %.
//! * **The 220 uF coupling capacitor** with the 185 ohm loop makes a high-pass
//!   corner near 4 Hz. That is far below the line rate, the TV clamps each line
//!   at the back porch anyway, and a FIR a few samples long cannot express it,
//!   so it is omitted.
//! * **The 110 ohm series resistor and 560 pF shunt**, seen from a 75 ohm
//!   terminated input, are a single-pole low-pass. The capacitor sees the
//!   source and load resistances in parallel, so
//!   `tau = C * (R_s * R_L) / (R_s + R_L)`, about 25.4 ns, a -3 dB corner
//!   near 6.26 MHz. The DC gain `R_L / (R_s + R_L)` is the ordinary 75 ohm
//!   termination divider, which the wiki's terminated level measurements
//!   already include, so the filter is normalised to unity DC gain.
//!
//! # Discretisation
//!
//! The composite model holds each of its 12 phase samples for one tick of the
//! ~42.95 MHz colour clock (`T = 1 / (12 * f_sc)`). An RC driven by a
//! piecewise-constant input is solved exactly at the sample instants by the
//! step-invariant recurrence `y[n] = a*y[n-1] + (1-a)*x[n-1]` with
//! `a = exp(-T/tau)`. Its impulse response `(1-a) * a^k` decays to under 0.1 %
//! within [`BOARD_FIR_TAPS`] samples, so the stage is that response truncated
//! to a causal FIR and renormalised to unit DC gain. The one-sample pure delay
//! of the exact form is dropped: it shifts the whole picture (sync included)
//! by an eighth of a pixel and changes nothing a TV shows.
//!
//! # What a TV does with the filtered colour burst
//!
//! The colour burst leaves the PPU through the same network, so the TV's
//! subcarrier reference is phase-locked to the *filtered* burst and its
//! automatic chroma control (ACC) normalises the *filtered* burst amplitude.
//! The stage's phase lag and attenuation at `f_sc` therefore cancel for a flat
//! colour field; what survives is the frequency-dependent part (softened luma
//! edges, asymmetric chroma sidebands at colour transitions).
//! [`BoardStage::burst_compensation`] is the complex factor a decoder applies
//! to its demodulated `(I, Q)` (or `(U, V)`) to model that lock.
//!
//! Presentation only: nothing here touches the deterministic core.

/// NTSC colour subcarrier, Hz (`315/88` MHz).
pub const NTSC_SUBCARRIER_HZ: f64 = 315.0e6 / 88.0;

/// Composite sample rate of the 12-phase model, Hz (12 phases per subcarrier
/// cycle, the wiki's "effective ~42.95 MHz clock rate").
pub const COMPOSITE_SAMPLE_HZ: f64 = 12.0 * NTSC_SUBCARRIER_HZ;

/// FIR length of the board stage. `a^8` is below 0.1 % for the documented
/// component values, so longer filters change nothing visible.
pub const BOARD_FIR_TAPS: usize = 8;

/// Component values of a board-level composite output stage.
///
/// Every field must be finite and non-negative, with `c_shunt`, `r_load` and
/// `r_series + r_source` strictly positive (an ideal zero-impedance buffer,
/// `r_source = 0`, is fine): the methods divide by those, so a value outside
/// that range yields `inf` or `NaN` rather than an error. [`Self::NES_FRONT_LOADER`] is the only
/// value the frontend uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoardStage {
    /// Series resistor between the buffer and the jack, ohms.
    pub r_series: f64,
    /// Output resistance of the emitter-follower buffer, ohms (an estimate;
    /// see the module documentation).
    pub r_source: f64,
    /// Shunt capacitor at the jack, farads.
    pub c_shunt: f64,
    /// Terminating load of the display, ohms.
    pub r_load: f64,
}

impl BoardStage {
    /// The wiki-documented stage: 110 ohm series, 560 pF shunt, a 75 ohm TV,
    /// and a nominal 5 ohm buffer output resistance.
    pub const NES_FRONT_LOADER: Self = Self {
        r_series: 110.0,
        r_source: 5.0,
        c_shunt: 560.0e-12,
        r_load: 75.0,
    };

    /// RC time constant, seconds: `C * (R_s || R_L)` with
    /// `R_s = r_series + r_source`.
    #[must_use]
    pub fn tau_seconds(&self) -> f64 {
        debug_assert!(
            [self.r_series, self.r_source, self.c_shunt, self.r_load]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.0)
                && self.r_series + self.r_source > 0.0
                && self.c_shunt > 0.0
                && self.r_load > 0.0,
            "BoardStage fields must be finite, the capacitor, the load and the \
             total source resistance positive: {self:?}"
        );
        let rs = self.r_series + self.r_source;
        self.c_shunt * (rs * self.r_load) / (rs + self.r_load)
    }

    /// Analog -3 dB corner, Hz.
    #[must_use]
    pub fn cutoff_hz(&self) -> f64 {
        1.0 / (2.0 * core::f64::consts::PI * self.tau_seconds())
    }

    /// Magnitude of the continuous-time stage at `f_hz`, normalised to unity
    /// at DC: `1 / sqrt(1 + (2 pi f tau)^2)`.
    #[must_use]
    pub fn analog_magnitude(&self, f_hz: f64) -> f64 {
        let wt = 2.0 * core::f64::consts::PI * f_hz * self.tau_seconds();
        1.0 / libm::sqrt(1.0 + wt * wt)
    }

    /// The step-invariant pole `a = exp(-T / tau)` at the composite rate.
    #[must_use]
    pub fn pole(&self) -> f64 {
        libm::exp(-1.0 / (COMPOSITE_SAMPLE_HZ * self.tau_seconds()))
    }

    /// Causal FIR taps, `h[0]` applied to the current sample, summing to 1.
    #[must_use]
    pub fn fir_taps(&self) -> [f32; BOARD_FIR_TAPS] {
        let a = self.pole();
        let mut raw = [0.0f64; BOARD_FIR_TAPS];
        let mut p = 1.0 - a;
        for t in &mut raw {
            *t = p;
            p *= a;
        }
        let sum: f64 = raw.iter().sum();
        let mut out = [0.0f32; BOARD_FIR_TAPS];
        for (o, r) in out.iter_mut().zip(raw) {
            *o = (r / sum) as f32;
        }
        out
    }

    /// Complex response `(re, im)` of the FIR at `f_hz`:
    /// `H = sum_k h[k] * exp(-j 2 pi f k T)`.
    #[must_use]
    pub fn fir_response(&self, f_hz: f64) -> (f64, f64) {
        let w = 2.0 * core::f64::consts::PI * f_hz / COMPOSITE_SAMPLE_HZ;
        let mut re = 0.0;
        let mut im = 0.0;
        let mut ang = 0.0;
        for &h in &self.fir_taps() {
            re += f64::from(h) * libm::cos(ang);
            im -= f64::from(h) * libm::sin(ang);
            ang += w;
        }
        (re, im)
    }

    /// The factor `H / |H|^2` (at the subcarrier) a burst-locked decoder with
    /// ACC applies to its demodulated chroma pair, returned as `(re, im)`.
    ///
    /// A chroma tone `A cos(phi n - theta)` leaves the FIR as
    /// `A |H| cos(phi n - theta + arg H)`; quadrature demodulation against a
    /// reference at `phi n` recovers `(I + jQ) * conj(H)`. Multiplying by
    /// `1 / conj(H) = H / |H|^2` restores the unfiltered pair, which is what a
    /// TV locked to the equally filtered burst sees for a flat colour.
    #[must_use]
    pub fn burst_compensation(&self) -> (f32, f32) {
        let (re, im) = self.fir_response(NTSC_SUBCARRIER_HZ);
        let m2 = re * re + im * im;
        ((re / m2) as f32, (im / m2) as f32)
    }

    /// Filter one line of composite samples in place (causal; samples before
    /// the start of the line are taken as the first sample, a settled level).
    pub fn apply(&self, line: &mut [f32]) {
        let taps = self.fir_taps();
        let Some(&first) = line.first() else {
            return;
        };
        let mut hist = [first; BOARD_FIR_TAPS];
        for s in line.iter_mut() {
            hist.rotate_right(1);
            hist[0] = *s;
            *s = taps.iter().zip(hist.iter()).map(|(h, x)| h * x).sum();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    const B: BoardStage = BoardStage::NES_FRONT_LOADER;

    #[test]
    fn time_constant_and_corner_follow_the_schematic() {
        // 560 pF * (115 * 75 / 190) ohm = 25.42 ns; 1 / (2 pi tau) = 6.26 MHz.
        assert!(
            (B.tau_seconds() - 25.421e-9).abs() < 0.01e-9,
            "{}",
            B.tau_seconds()
        );
        assert!(
            (B.cutoff_hz() - 6.261e6).abs() < 0.005e6,
            "{}",
            B.cutoff_hz()
        );
        // The corner really is the -3 dB point.
        let m = B.analog_magnitude(B.cutoff_hz());
        assert!((m - core::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
    }

    #[test]
    fn fir_is_unity_dc_and_decays_geometrically() {
        let h = B.fir_taps();
        let sum: f32 = h.iter().sum();
        assert!((sum - 1.0).abs() < 1e-6, "{sum}");
        let a = B.pole() as f32;
        for k in 1..BOARD_FIR_TAPS {
            assert!((h[k] / h[k - 1] - a).abs() < 1e-5, "tap {k}");
        }
        assert!(h[0] > 0.5, "first tap {}", h[0]);
    }

    #[test]
    fn fir_tracks_the_analog_stage_through_the_chroma_band() {
        // The discrete stage stays within 0.25 dB of the analog magnitude up to
        // the subcarrier and its upper chroma sideband.
        for f in [0.5e6, 1.5e6, 3.0e6, NTSC_SUBCARRIER_HZ, 4.2e6] {
            let (re, im) = B.fir_response(f);
            let fir_db = 10.0 * libm::log10(re * re + im * im);
            let an_db = 20.0 * libm::log10(B.analog_magnitude(f));
            assert!(
                (fir_db - an_db).abs() < 0.25,
                "f={f}: fir {fir_db} analog {an_db}"
            );
        }
        // At the subcarrier the analog stage costs about 1.23 dB.
        let m = B.analog_magnitude(NTSC_SUBCARRIER_HZ);
        assert!((20.0 * libm::log10(m) + 1.23).abs() < 0.02, "{m}");
    }

    /// Quadrature-demodulate `samples` against `cos/sin(2 pi n / 12)`.
    fn demod(samples: &[f32]) -> (f64, f64) {
        let mut i = 0.0;
        let mut q = 0.0;
        let mut ph = 0.0f64;
        let mut count = 0.0f64;
        for &s in samples {
            i += f64::from(s) * libm::cos(ph);
            q += f64::from(s) * libm::sin(ph);
            ph += core::f64::consts::PI / 6.0;
            count += 1.0;
        }
        let k = 2.0 / count;
        (i * k, q * k)
    }

    #[test]
    fn burst_lock_restores_a_flat_colour() {
        // A flat colour field: a pure subcarrier tone of amplitude 0.3 at hue
        // 50 degrees on a 0.4 pedestal, 120 cycles long.
        let theta = 50.0f64.to_radians();
        let mut line: Vec<f32> = (0..12 * 120)
            .map(|n: u32| {
                let ph = 2.0 * core::f64::consts::PI * f64::from(n) / 12.0;
                (0.4 + 0.3 * libm::cos(ph - theta)) as f32
            })
            .collect();
        B.apply(&mut line);
        // Skip the settling taps, demodulate whole cycles.
        let (i, q) = demod(&line[12..]);
        let (cr, ci) = B.burst_compensation();
        let (cr, ci) = (f64::from(cr), f64::from(ci));
        let (i2, q2) = (i * cr - q * ci, i * ci + q * cr);
        assert!((i2 - 0.3 * libm::cos(theta)).abs() < 1e-4, "I {i2}");
        assert!((q2 - 0.3 * libm::sin(theta)).abs() < 1e-4, "Q {q2}");
        // Without the lock, the same field decodes visibly desaturated and
        // hue-shifted: the stage is not a no-op.
        let mag = libm::sqrt(i * i + q * q);
        assert!(mag < 0.3 * 0.9, "uncompensated amplitude {mag}");
        let hue = libm::atan2(q, i).to_degrees();
        assert!((hue - 50.0).abs() > 10.0, "uncompensated hue {hue}");
    }

    #[test]
    fn luma_step_is_softened_but_settles() {
        let mut line = [0.0f32; 24];
        for s in &mut line[8..] {
            *s = 1.0;
        }
        B.apply(&mut line);
        assert!(line[..8].iter().all(|&v| v == 0.0));
        // The edge rises over several samples instead of jumping.
        assert!(line[8] > 0.5 && line[8] < 0.7, "{}", line[8]);
        assert!(line[9] > line[8] && line[9] < 0.95, "{}", line[9]);
        assert!((line[23] - 1.0).abs() < 1e-6, "settles to the step height");
    }

    #[test]
    fn empty_line_is_a_no_op() {
        let mut line: [f32; 0] = [];
        B.apply(&mut line);
    }
}
