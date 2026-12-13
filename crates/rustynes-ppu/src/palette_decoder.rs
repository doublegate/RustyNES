//! Palette presets from TV decoder matrices (v3.7.4 `VC-2`).
//!
//! A real television does not decode composite colour with the textbook
//! NTSC matrix. Its colour-difference demodulators sit on axes the chip
//! designer chose (often not 90 degrees apart) with gains that are not the
//! textbook ratio, because the set's maker tuned the picture for flesh tones,
//! for a cooler white point, or for a market. The NES palette a player saw
//! therefore depended on the TV's decoder chip. This module computes the 64
//! base colours of the 2C02 under a named decoder, from that chip's
//! published datasheet.
//!
//! # Sources (written from documentation only)
//!
//! * **The signal.** `NESdev` wiki, *NTSC video*: the terminated level
//!   measurements ("Brightness Levels"), the 12 colour square waves and the
//!   rule that colour burst is phase 8 ("Color Phases"), the burst levels used
//!   for the saturation reference, and the decoding and normalisation recipe
//!   ("Composite decoding"), which itself cites SMPTE 170M.
//! * **The textbook matrix** ([`DecoderPreset::Fcc`]): the same wiki section's
//!   YUV-to-RGB matrix (`R = Y + 1.139883 V`, `G = Y - 0.394642 U - 0.580622 V`,
//!   `B = Y + 2.032062 U`).
//! * **Sony CXA1870S** ([`DecoderPreset::Cxa1870sJapan`],
//!   [`DecoderPreset::Cxa1870sUsa`]): Sony datasheet E95431-TE, *CXA1870S
//!   Color TV Y/C/Jungle*, Electrical Characteristics items 60-67 ("Detective
//!   axis" and "Detective output ratio", typical values) and the I2C register
//!   `AXIS` (0 = JAPAN, 1 = USA). Typical values: R-Y axis 96 degrees (Japan)
//!   or 112 degrees (USA); G-Y axis 240 or 252 degrees; output ratios R/B 0.8
//!   and G/B 0.3 in both modes. Angles are measured from the B-Y axis.
//!
//! This module is independent code: it does not derive from, and was not
//! written with reference to, any emulator's palette generator or any `.pal`
//! file. (It sits beside `palette_gen.rs` rather than inside it so that file's
//! `// Provenance:` region stays a separate, clearly bounded block.) The
//! Blackstripe palettes discussed on the `NESdev` forum carry no licence and
//! are not bundled; nothing here reproduces them.
//!
//! # Method
//!
//! 1. **Signal.** Each colour `$xy` is 12 samples, one per phase of the
//!    ~42.95 MHz colour clock, in volts at a 75 ohm termination. `$x0` holds
//!    the row's high level, `$xD` its low level, `$xE`/`$xF` the `$1D` level,
//!    and `$x1`-`$xC` alternate, high on the six phases where the wiki's
//!    diagram draws wave `y`.
//! 2. **Demodulation.** `Y` is the mean of the 12 samples. `U` and `V` are the
//!    quadrature products against a subcarrier reference locked so that the
//!    burst (wave 8) decodes to pure `-U`, times 2 (the wiki's demodulator
//!    correction), times an ACC factor that scales the burst's *fundamental*
//!    to SMPTE 170M's 20 IRE amplitude (40 IRE peak-to-peak of a sinusoid).
//!    A decoder's ACC sees the burst through its chroma band-pass (the
//!    CXA1870S takes a band-limited chroma input and normalises its burst,
//!    datasheet p. 29), so it measures the 3.58 MHz fundamental of the 2C02's
//!    square-wave burst, which is `1 / (6 sin 15 deg)` (about 0.644) of the
//!    square wave's swing, not half of it. Scaling the raw swing to 40 IRE
//!    instead (the wiki's optional shortcut) over-saturates by
//!    `1 / (3 sin 15 deg)`, about 1.288x.
//! 3. **Decoder matrix.** Each colour-difference output `k - Y`
//!    (`k` = R, G, B) is `2.032062 * g_k * (U cos(a_k) + V sin(a_k))` for the
//!    chip's axis angle `a_k` and gain `g_k` relative to B-Y (`a_B = 0`,
//!    `g_B = 1`). The B-Y gain is the textbook one: it is what a calibrated
//!    colour control sets.
//! 4. **Normalisation.** Black is the `$1D` (blanking) level plus the 7.5 IRE
//!    setup for a US decoder, or the blanking level itself for a Japanese one
//!    (Japanese NTSC has no setup); white is 100 IRE above blanking. Channels
//!    are clipped to [0, 1] and quantised to 8 bits. The result is the
//!    decoder's gamma-encoded RGB drive: no white-point or phosphor-gamut
//!    conversion is applied (that would need each set's phosphors, which the
//!    datasheet does not give).
//!
//! Presentation only: nothing here touches the deterministic core.

/// Volts per IRE unit (140 IRE = 1 V).
const VOLTS_PER_IRE: f64 = 1.0 / 140.0;

/// Terminated `$xD` (low) level per row, volts (`NESdev` *NTSC video*).
const LOW_V: [f64; 4] = [0.228, 0.312, 0.552, 0.880];
/// Terminated `$x0` (high) level per row, volts; `$30` equals `$20`.
const HIGH_V: [f64; 4] = [0.616, 0.840, 1.100, 1.100];
/// Blanking: the `$1D` level, which the wiki takes as 0 IRE.
const BLANK_V: f64 = 0.312;
/// Colour burst high and low levels, volts.
const BURST_HIGH_V: f64 = 0.524;
const BURST_LOW_V: f64 = 0.148;

/// Textbook B-Y demodulator gain on `U` (the wiki's `2.032062`).
const B_Y_GAIN: f64 = 2.032_062;

/// The axes and gains of a chroma decoder, relative to its B-Y demodulator
/// (B-Y at 0 degrees with gain 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecoderAxes {
    /// R-Y demodulation axis, degrees from B-Y.
    pub r_angle_deg: f64,
    /// R-Y output relative to B-Y.
    pub r_gain: f64,
    /// G-Y demodulation axis, degrees from B-Y.
    pub g_angle_deg: f64,
    /// G-Y output relative to B-Y.
    pub g_gain: f64,
    /// `true` for a decoder that expects 7.5 IRE setup (US NTSC).
    pub setup: bool,
}

impl DecoderAxes {
    /// The 3x2 matrix taking `(U, V)` to `(R-Y, G-Y, B-Y)`.
    #[must_use]
    pub fn uv_to_color_difference(&self) -> [[f64; 2]; 3] {
        let axis = |deg: f64, gain: f64| {
            let a = deg.to_radians();
            [
                B_Y_GAIN * gain * libm::cos(a),
                B_Y_GAIN * gain * libm::sin(a),
            ]
        };
        [
            axis(self.r_angle_deg, self.r_gain),
            axis(self.g_angle_deg, self.g_gain),
            [B_Y_GAIN, 0.0],
        ]
    }
}

/// A named decoder whose matrix comes from a published source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecoderPreset {
    /// The textbook NTSC (FCC / SMPTE 170M) matrix, with 7.5 IRE setup.
    Fcc,
    /// Sony CXA1870S, `AXIS` = 0 (Japan): R-Y 96 deg, G-Y 240 deg; no setup.
    Cxa1870sJapan,
    /// Sony CXA1870S, `AXIS` = 1 (USA): R-Y 112 deg, G-Y 252 deg; 7.5 IRE setup.
    Cxa1870sUsa,
}

impl DecoderPreset {
    /// Every preset, in menu order.
    pub const ALL: [Self; 3] = [Self::Fcc, Self::Cxa1870sJapan, Self::Cxa1870sUsa];

    /// Stable identifier, used in the configuration file.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Fcc => "fcc",
            Self::Cxa1870sJapan => "cxa1870s-japan",
            Self::Cxa1870sUsa => "cxa1870s-usa",
        }
    }

    /// Look a preset up by [`Self::id`].
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// Human-readable name for menus.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fcc => "Decoder: textbook NTSC (FCC)",
            Self::Cxa1870sJapan => "Decoder: Sony CXA1870S (Japan axis)",
            Self::Cxa1870sUsa => "Decoder: Sony CXA1870S (USA axis)",
        }
    }

    /// The preset's demodulation axes.
    #[must_use]
    pub fn axes(self) -> DecoderAxes {
        match self {
            // Derived from the wiki's matrix: R-Y = 1.139883 V is the V axis at
            // 1.139883 / 2.032062 of B-Y; G-Y = -0.394642 U - 0.580622 V.
            Self::Fcc => {
                let (gu, gv) = (-0.394_642, -0.580_622);
                DecoderAxes {
                    r_angle_deg: 90.0,
                    r_gain: 1.139_883 / B_Y_GAIN,
                    // atan2 lands in (-180, -90) for this third-quadrant
                    // vector; `rem_euclid` is not in `core`, so wrap by hand.
                    g_angle_deg: 360.0 + libm::atan2(gv, gu).to_degrees(),
                    g_gain: libm::sqrt(gu * gu + gv * gv) / B_Y_GAIN,
                    setup: true,
                }
            }
            Self::Cxa1870sJapan => DecoderAxes {
                r_angle_deg: 96.0,
                r_gain: 0.8,
                g_angle_deg: 240.0,
                g_gain: 0.3,
                setup: false,
            },
            Self::Cxa1870sUsa => DecoderAxes {
                r_angle_deg: 112.0,
                r_gain: 0.8,
                g_angle_deg: 252.0,
                g_gain: 0.3,
                setup: true,
            },
        }
    }
}

/// The 12 terminated-voltage samples of palette entry `index` (0..64). Only
/// the low six bits are used, so `index` wraps modulo 64 like a palette RAM
/// value; the emphasis bits are not modelled here.
#[must_use]
pub fn composite_samples(index: usize) -> [f64; 12] {
    let row = (index >> 4) & 3;
    let hue = index & 0x0F;
    let mut out = [0.0; 12];
    for (p, o) in out.iter_mut().enumerate() {
        *o = match hue {
            0x0 => HIGH_V[row],
            0xD => LOW_V[row],
            0xE | 0xF => BLANK_V,
            // Wave `hue` is high on six consecutive phases, shifted one phase
            // earlier per wave number (wave 1 on phases 0-5, wave 2 on 11 and
            // 0-4, ..., wave 8 on 5-10).
            _ => {
                if (p + hue - 1) % 12 < 6 {
                    HIGH_V[row]
                } else {
                    LOW_V[row]
                }
            }
        };
    }
    out
}

/// Demodulate 12 samples to `(Y, U, V)` in volts, burst-locked with ACC.
#[must_use]
pub fn demodulate(samples: &[f64; 12]) -> (f64, f64, f64) {
    let y = samples.iter().sum::<f64>() / 12.0;
    // Reference phase: chroma = U sin(wt) + V cos(wt) with wt = 30p + 45
    // degrees puts the burst (wave 8, high on phases 5-10, centred on 7.5)
    // exactly on -U.
    let mut u = 0.0;
    let mut v = 0.0;
    let mut wt_deg = 45.0f64;
    for &s in samples {
        let wt = wt_deg.to_radians();
        u += s * libm::sin(wt);
        v += s * libm::cos(wt);
        wt_deg += 30.0;
    }
    // ACC: the burst's demodulated fundamental becomes 20 IRE. A 6-of-12
    // sampled square wave of swing `D` demodulates (with the factor 2 below)
    // to `D / (6 sin 15 deg)`.
    let burst_fundamental = (BURST_HIGH_V - BURST_LOW_V) / (6.0 * libm::sin(15f64.to_radians()));
    let acc = (20.0 * VOLTS_PER_IRE) / burst_fundamental;
    let k = 2.0 / 12.0 * acc;
    (y, u * k, v * k)
}

/// Decode one palette entry to normalised, unclipped `[R, G, B]`.
#[must_use]
pub fn decode_entry(index: usize, axes: &DecoderAxes) -> [f64; 3] {
    let (y, u, v) = demodulate(&composite_samples(index));
    let m = axes.uv_to_color_difference();
    let black = BLANK_V + if axes.setup { 7.5 * VOLTS_PER_IRE } else { 0.0 };
    let white = BLANK_V + 100.0 * VOLTS_PER_IRE;
    let mut rgb = [0.0; 3];
    for (c, row) in rgb.iter_mut().zip(m) {
        let level = y + row[0] * u + row[1] * v;
        *c = (level - black) / (white - black);
    }
    rgb
}

/// The 64-colour base palette of `preset`.
#[must_use]
pub fn generate_decoder_palette(preset: DecoderPreset) -> [[u8; 3]; 64] {
    let axes = preset.axes();
    let mut out = [[0u8; 3]; 64];
    for (i, o) in out.iter_mut().enumerate() {
        let rgb = decode_entry(i, &axes);
        for (b, c) in o.iter_mut().zip(rgb) {
            // Clamped to [0, 1] first, so the rounded value is 0..=255.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            {
                *b = libm::round(c.clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, eps: f64) -> bool {
        (a - b).abs() < eps
    }

    #[test]
    fn fcc_axes_reproduce_the_textbook_matrix() {
        let m = DecoderPreset::Fcc.axes().uv_to_color_difference();
        // R-Y = 1.139883 V; G-Y = -0.394642 U - 0.580622 V; B-Y = 2.032062 U.
        assert!(
            close(m[0][0], 0.0, 1e-9) && close(m[0][1], 1.139_883, 1e-9),
            "{m:?}"
        );
        assert!(close(m[1][0], -0.394_642, 1e-9) && close(m[1][1], -0.580_622, 1e-9));
        assert!(close(m[2][0], 2.032_062, 1e-12) && close(m[2][1], 0.0, 1e-12));
        // And the familiar derived angles: G-Y near 235.8 degrees at 0.345.
        let a = DecoderPreset::Fcc.axes();
        assert!(close(a.g_angle_deg, 235.80, 0.01), "{}", a.g_angle_deg);
        assert!(close(a.g_gain, 0.3455, 0.0005) && close(a.r_gain, 0.5609, 0.0005));
    }

    #[test]
    fn cxa1870s_matrix_follows_the_datasheet_axes() {
        // Japan: R-Y at 96 deg, 0.8 of B-Y. USA: 112 deg. G-Y at 240 / 252
        // deg, 0.3 of B-Y.
        for (preset, r_deg, g_deg) in [
            (DecoderPreset::Cxa1870sJapan, 96.0f64, 240.0f64),
            (DecoderPreset::Cxa1870sUsa, 112.0, 252.0),
        ] {
            let m = preset.axes().uv_to_color_difference();
            let ang = |row: [f64; 2]| libm::atan2(row[1], row[0]).to_degrees().rem_euclid(360.0);
            let mag = |row: [f64; 2]| libm::sqrt(row[0] * row[0] + row[1] * row[1]);
            assert!(close(ang(m[0]), r_deg, 1e-9), "{preset:?} R {}", ang(m[0]));
            assert!(close(ang(m[1]), g_deg, 1e-9), "{preset:?} G {}", ang(m[1]));
            assert!(close(mag(m[0]) / mag(m[2]), 0.8, 1e-12));
            assert!(close(mag(m[1]) / mag(m[2]), 0.3, 1e-12));
        }
    }

    #[test]
    fn burst_decodes_to_minus_u() {
        // Wave 8 between the burst levels: pure -U, and after the ACC its
        // fundamental is SMPTE 170M's 20 IRE amplitude.
        let mut s = [BURST_LOW_V; 12];
        for v in &mut s[5..=10] {
            *v = BURST_HIGH_V;
        }
        let (_, u, v) = demodulate(&s);
        assert!(close(v, 0.0, 1e-12), "V {v}");
        assert!(u < 0.0, "U {u}");
        let ire = -u / VOLTS_PER_IRE;
        assert!(close(ire, 20.0, 1e-9), "{ire}");
        // Normalising the raw swing instead would over-saturate by
        // 1 / (3 sin 15 deg): the mid-row blue $12 would clip its blue drive.
        // With the burst fundamental at 20 IRE it stays inside the range.
        let pal = generate_decoder_palette(DecoderPreset::Fcc);
        assert_eq!(pal[0x12], [81, 51, 239], "$12 under the textbook decoder");
    }

    #[test]
    fn greys_are_neutral_under_every_decoder() {
        for preset in DecoderPreset::ALL {
            let pal = generate_decoder_palette(preset);
            for i in [0x00, 0x0D, 0x0F, 0x10, 0x1D, 0x20, 0x2D, 0x30, 0x3D] {
                let [r, g, b] = pal[i];
                assert!(r == g && g == b, "{preset:?} ${i:02X} {:?}", pal[i]);
            }
            // $0F is black, and so is every row's $xE / $xF (the wiki: they
            // output the $1D level); $20 / $30 are the brightest entries.
            for i in [0x0E, 0x0F, 0x1E, 0x1F, 0x2E, 0x2F, 0x3E, 0x3F] {
                assert_eq!(pal[i], [0, 0, 0], "{preset:?} ${i:02X}");
            }
            assert_eq!(pal[0x20], [255, 255, 255], "{preset:?}");
        }
    }

    #[test]
    fn hues_land_where_the_wiki_says() {
        // The wiki names the tint complements: wave 2 blue, wave 6 red,
        // wave A green. Under the textbook decoder each is its channel's max.
        let pal = generate_decoder_palette(DecoderPreset::Fcc);
        let [r, g, b] = pal[0x12];
        assert!(b > r && b > g, "$12 {:?}", pal[0x12]);
        let [r, g, b] = pal[0x16];
        assert!(r > g && r > b, "$16 {:?}", pal[0x16]);
        let [r, g, b] = pal[0x1A];
        assert!(g > r && g > b, "$1A {:?}", pal[0x1A]);
    }

    #[test]
    fn cxa1870s_pushes_red_relative_to_the_textbook() {
        // The 0.8 R/B ratio (vs 0.56) and the rotated R-Y axis raise the red
        // drive of the reddish entries; the Japan mode's missing setup also
        // lifts every level.
        let fcc = generate_decoder_palette(DecoderPreset::Fcc);
        let jp = generate_decoder_palette(DecoderPreset::Cxa1870sJapan);
        let us = generate_decoder_palette(DecoderPreset::Cxa1870sUsa);
        assert!(jp[0x16][0] > fcc[0x16][0] || fcc[0x16][0] == 255);
        assert!(us[0x15][0] > fcc[0x15][0], "{:?} {:?}", us[0x15], fcc[0x15]);
        assert_ne!(jp, us, "the two AXIS settings decode differently");
        assert_ne!(us, fcc);
        assert!(jp[0x00][0] > fcc[0x00][0], "no setup is brighter");
    }

    #[test]
    fn preset_ids_round_trip() {
        for p in DecoderPreset::ALL {
            assert_eq!(DecoderPreset::from_id(p.id()), Some(p));
        }
        assert_eq!(DecoderPreset::from_id("blackstripe"), None);
    }
}
