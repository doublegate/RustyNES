// Raw NTSC signal-decode post-pass — v2.1.9 "Presentation & Signal" (P4).
//
// The companion shader for `rustynes-ppu::raw_signal`. Unlike the LMP composite
// filter (which re-encodes an already-decoded RGB framebuffer to a 1-D signal
// and back — losing everything the per-color palette already threw away), this
// pass reconstructs the 2C02's ACTUAL two-level chroma square wave from the
// palette-INDEX framebuffer, then demodulates it. Because it works from the
// signal the chip really emits, it reproduces the signal-domain artifacts a
// per-color decode structurally cannot: composite colour bleed between adjacent
// pixels, dot crawl, and the "waterfall"/dither transparency effects (Kirby's
// Adventure waterfalls, the 240p test suite colour-bleed screens).
//
// Input: an index texture (`texture_2d<u32>`, binding 0) where each texel packs
//   bits 0..5  = the 6-bit NES palette index (0..=63)
//   bits 6..8  = the 3-bit emphasis state (0..=7)
// exactly as the PPU emits per dot (the same source the Bisqwit pass consumes).
//
// Model (matches raw_signal.rs, the Bisqwit `nes_ntsc` generator):
//   * 8 signal sub-samples per source pixel; subcarrier phase advances 8 units
//     per pixel over a 12-unit (one-subcarrier) wheel, so `InColorPhase` both
//     positions the hue and produces per-line dot crawl from `params.x`.
//   * two voltage LEVELS per luma; three emphasis bits attenuate by 0.746 on
//     the phases overlapping their primary.
//   * a windowed quadrature demod recovers Y/I/Q, then a standard YIQ->RGB.
//
// Uniform layout (20 f32 / 80 bytes):
//   rect, crop as in CRT_WGSL.
//   params: (x = video phase / line offset, y = saturation, z = sharpness 0..1,
//            w = source rows, default 240)
//   knobs : (x = brightness, y = contrast, z = hue radians,
//            w = differential phase, radians per palette row; v3.1.0, 0 = off)
//   board : (x = board composite output stage, v3.7.4 VC-1: 0 = off, 1 = on;
//            y..w reserved)
//
// Presentation only — reads the index framebuffer, never the core state.

struct Uniforms {
    rect: vec4<f32>,
    crop: vec4<f32>,
    params: vec4<f32>,
    knobs: vec4<f32>,
    board: vec4<f32>,
};

@group(0) @binding(0) var idx_tex: texture_2d<u32>;
@group(0) @binding(1) var<uniform> u: Uniforms;

// LEVELS baked as var<private> so the fragment shader can dynamically index them
// (naga forbids dynamic indexing of const/let value arrays; matches bisqwit.wgsl).
var<private> LEVELS: array<f32, 8> = array<f32, 8>(
    0.350, 0.518, 0.962, 1.550,
    1.094, 1.506, 1.962, 1.962,
);
const BLACK: f32 = 0.518;
const WHITE: f32 = 1.962;
const ATTEN: f32 = 0.746;
const TAU: f32 = 6.28318530717959;

// v3.7.4 VC-1: the board-level composite output stage (the console's 2SA937
// emitter follower, 110 ohm series resistor and 560 pF shunt into a 75 ohm TV,
// from the schematic on the NESdev wiki's "PPU pinout" page). A causal FIR at
// the 12-phase composite rate, unit DC gain. These are the values
// `rustynes_ppu::BoardStage::NES_FRONT_LOADER.fir_taps()` computes; a frontend
// test parses this text and holds the two equal.
var<private> BOARD_TAPS: array<f32, 8> = array<f32, 8>(
    0.60019579, 0.24019783, 0.09612696, 0.03846993,
    0.01539563, 0.00616132, 0.00246575, 0.00098679,
);
// `BoardStage::burst_compensation()`: H(f_sc) / |H(f_sc)|^2. The burst passes
// through the same stage, so a TV locked to it (with ACC) undoes the stage's
// phase lag and loss at the subcarrier; multiplying the demodulated (I, Q) by
// this factor models that lock.
const BOARD_COMP_RE: f32 = 1.08812549;
const BOARD_COMP_IM: f32 = -0.33390067;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 3.0,  1.0),
    );
    var uv = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 2.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(2.0, 0.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(pos[vid], 0.0, 1.0);
    out.uv = (uv[vid] - vec2<f32>(0.5, 0.5) - vec2<f32>(u.rect.z, u.rect.w))
        / vec2<f32>(u.rect.x, u.rect.y) + vec2<f32>(0.5, 0.5);
    return out;
}

fn in_color_phase(color: i32, phase: i32) -> bool {
    return ((color + phase) % 12) < 6;
}

// Non-negative modulo. WGSL `%` takes the sign of the dividend, so a filter tap
// sampling off the LEFT edge (negative absolute sub-sample position) would give
// a negative `phase`, flipping `in_color_phase` / emphasis decisions and making
// the reconstructed signal inconsistent with the (edge-clamped) texel load — a
// visible edge artifact. Wrapping into [0, n) keeps the subcarrier phase
// continuous across the edge and consistent with the (also-continuous) demod
// reference, so edge pixels reconstruct correctly.
fn pmod(x: i32, n: i32) -> i32 {
    return ((x % n) + n) % n;
}

// Reconstruct one normalized composite sample for source column `col` at
// sub-sample `sub` (0..8), given the packed index texel and the line phase.
fn composite_at_packed(packed: i32, col: i32, sub: i32, line_phase: i32) -> f32 {
    let index = packed & 0x3F;
    let emphasis = (packed >> 6) & 0x7;

    let color = index & 0x0F;
    var level = 1;
    if (color < 0x0E) {
        level = (index >> 4) & 0x3;
    }
    // Absolute subcarrier phase (8 phase units per pixel + per-line offset),
    // wrapped non-negative so off-left-edge taps (negative `col`/`sub`) don't
    // flip the in-phase/emphasis decisions (see `pmod`).
    let phase = pmod(col * 8 + sub + line_phase, 12);
    let is_high = in_color_phase(color, phase) || color == 0x00;
    var lo_i = level;
    if (color == 0x00) { lo_i = level + 4; }
    var hi_i = level;
    if (color < 0x0D) { hi_i = level + 4; }
    var wave = LEVELS[lo_i];
    if (is_high) { wave = LEVELS[hi_i]; }

    let emph = ((emphasis & 1) != 0 && in_color_phase(0, phase))
        || ((emphasis & 2) != 0 && in_color_phase(4, phase))
        || ((emphasis & 4) != 0 && in_color_phase(8, phase));
    if (emph) { wave = wave * ATTEN; }
    return (wave - BLACK) / (WHITE - BLACK);
}

// One composite sample at absolute sub-sample position `abs_sub`, for the
// board-stage FIR's earlier taps. Those reach up to 7 sub-samples left of the
// window, so near the left edge `abs_sub` is negative: `sub` is the floored
// position minus `col * 8` (always 0..7), so `col * 8 + sub` is exactly the
// floored position and the subcarrier phase stays continuous across the edge.
// (WGSL's `%` keeps the dividend's sign; `floor(abs_sub) % 8` would give
// `sub = -1` at `abs_sub = -1` and a phase eight sub-samples off.)
fn composite_at_abs(abs_sub: f32, row: i32, line_phase: i32, dim: vec2<u32>) -> f32 {
    let abs_i = i32(floor(abs_sub));
    let col = i32(floor(abs_sub / 8.0));
    let sub = abs_i - col * 8;
    let cx = clamp(col, 0, i32(dim.x) - 1);
    let cy = clamp(row, 0, i32(dim.y) - 1);
    let packed = i32(textureLoad(idx_tex, vec2<i32>(cx, cy), 0).r);
    return composite_at_packed(packed, col, sub, line_phase);
}

fn yiq2rgb(y: f32, i: f32, q: f32) -> vec3<f32> {
    let r = y + 0.9563 * i + 0.6210 * q;
    let g = y - 0.2721 * i - 0.6474 * q;
    let b = y - 1.1070 * i + 1.7046 * q;
    return vec3<f32>(r, g, b);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if (in.uv.x < 0.0 || in.uv.x > 1.0 || in.uv.y < 0.0 || in.uv.y > 1.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let suv = vec2<f32>(in.uv.x * u.crop.z + u.crop.w, in.uv.y * u.crop.x + u.crop.y);
    let dim = textureDimensions(idx_tex);
    let rows = select(240.0, u.params.w, u.params.w >= 1.0);

    let sat = u.params.y;
    let sharp = clamp(u.params.z, 0.0, 1.0);
    let brightness = u.knobs.x;
    let contrast = u.knobs.y;
    let hue = u.knobs.z;
    let board_on = u.board.x >= 0.5;

    let row = i32(floor(suv.y * rows));
    // Per-line phase offset gives the 3-phase dot crawl (params.x is the frame
    // videoPhase; the row parity contributes the per-line shift). Wrapped
    // non-negative for the same edge-consistency reason as `composite_at_packed`'s caller.
    let line_phase = pmod(i32(round(u.params.x)) + row * 8, 12);

    // Centre position in absolute sub-samples: 8 per pixel.
    let fcol = suv.x * f32(dim.x);
    let centre = fcol * 8.0;

    // Window half-width in sub-samples; sharper => narrower (less bleed).
    let half = i32(round(mix(24.0, 8.0, sharp)));

    // Rotating-oscillator demod. The reference subcarrier phase advances by a
    // CONSTANT `TAU/12` per tap (each tap steps the absolute sub-sample by 1), so
    // rather than a `sin()`/`cos()` per tap (~49 transcendental pairs/pixel — a
    // real fullscreen-pass cost) we evaluate the pair ONCE at the window start
    // and rotate it forward with the angle-addition identity:
    //   cos(p+d) = cos p cos d - sin p sin d
    //   sin(p+d) = sin p cos d + cos p sin d
    // costing 3 transcendentals/pixel total (the start pair + the fixed
    // `cos d`/`sin d`). f32 drift over the ~49-step recurrence is ~1e-5 and this
    // is an opt-in display pass (default-off, never on the deterministic path),
    // so the output stays visually identical to the per-tap form. (Mirrors the
    // Bisqwit pass's avoidance of per-tap transcendentals.)
    let dph = TAU / 12.0;
    let cd = cos(dph);
    let sd = sin(dph);
    let start_ph = TAU * ((centre - f32(half)) / 12.0);
    var cs = cos(start_ph);
    var sn = sin(start_ph);

    var y_acc = 0.0;
    var i_acc = 0.0;
    var q_acc = 0.0;
    var w_sum = 0.0;
    // v3.7.4 VC-1: the window's response to the three components of a flat
    // field (DC, and the subcarrier's cosine and sine), accumulated only with
    // the stage on. Row by row it is the decoder's (Y, I, Q) for each basis
    // signal; see the compensation after the loop.
    var dc_i = 0.0;
    var dc_q = 0.0;
    var c_y = 0.0;
    var s_y = 0.0;
    var c_c = 0.0;
    var c_s = 0.0;
    var s_s = 0.0;
    var last_col: i32 = -999999;
    var packed: i32 = 0;
    for (var s = -half; s <= half; s = s + 1) {
        let abs_sub = centre + f32(s);
        let col = i32(floor(abs_sub / 8.0));
        // Non-negative sub-sample index, as in `composite_at_abs`: `sub` is
        // the floored position minus `col * 8` (always 0..7), so
        // `col * 8 + sub` is the floored position and the subcarrier phase
        // stays continuous where the window reaches left of position 0. The
        // earlier `floor(abs_sub) % 8` kept the dividend's sign there and put
        // the leftmost pixels' phase eight sub-samples off
        // (T-SIGNAL-DECODE-LEFT-EDGE).
        let sub = i32(floor(abs_sub)) - col * 8;
        if (col != last_col) {
            let cx = clamp(col, 0, i32(dim.x) - 1);
            let cy = clamp(row, 0, i32(dim.y) - 1);
            packed = i32(textureLoad(idx_tex, vec2<i32>(cx, cy), 0).r);
            last_col = col;
        }
        var comp = composite_at_packed(packed, col, sub, line_phase);
        // v3.7.4 VC-1: run the signal through the board stage first. Off (the
        // default) leaves `comp` exactly as before.
        if (board_on) {
            // Every tap of the FIR, tap 0 included, reads through
            // `composite_at_abs` so they share one continuous phase. Since
            // T-SIGNAL-DECODE-LEFT-EDGE the main loop's `sub` uses the same
            // arithmetic, so tap 0 equals `comp`; it stays a helper call to
            // keep the FIR a single uniform expression.
            var filtered = BOARD_TAPS[0] * composite_at_abs(abs_sub, row, line_phase, dim);
            for (var k = 1; k < 8; k = k + 1) {
                filtered = filtered
                    + BOARD_TAPS[k] * composite_at_abs(abs_sub - f32(k), row, line_phase, dim);
            }
            comp = filtered;
        }
        // Triangular low-pass window.
        let w = 1.0 - abs(f32(s)) / (f32(half) + 1.0);
        y_acc = y_acc + comp * w;
        i_acc = i_acc + comp * cs * w * 2.0;
        q_acc = q_acc + comp * sn * w * 2.0;
        w_sum = w_sum + w;
        if (board_on) {
            dc_i = dc_i + cs * w * 2.0;
            dc_q = dc_q + sn * w * 2.0;
            c_y = c_y + cs * w;
            s_y = s_y + sn * w;
            c_c = c_c + cs * cs * w * 2.0;
            c_s = c_s + cs * sn * w * 2.0;
            s_s = s_s + sn * sn * w * 2.0;
        }
        // Advance the oscillator by one tap (dph) for the next iteration.
        let ncs = cs * cd - sn * sd;
        let nsn = sn * cd + cs * sd;
        cs = ncs;
        sn = nsn;
    }
    let inv = 1.0 / max(w_sum, 1e-4);
    var y = y_acc * inv;
    var i = i_acc * inv * sat;
    var q = q_acc * inv * sat;

    // v3.7.4 VC-1: the decoder locks to the equally filtered burst (see
    // BOARD_COMP_*). The stage passes DC unchanged and multiplies the
    // subcarrier phasor by conj(H); the finite window then mixes DC and
    // chroma into all of (Y, I, Q) (a short window is not a whole number of
    // cycles). So the measured (Y, I, Q) is M * (dc, a1, a2) for the window
    // matrix M accumulated above: solve for the flat-field components, apply
    // the burst lock to the chroma pair only, and re-apply M. A flat grey
    // then decodes exactly as with the stage off, and a flat colour up to the
    // square wave's harmonics.
    if (board_on) {
        let m00 = 1.0;
        let m01 = c_y * inv;
        let m02 = s_y * inv;
        let m10 = dc_i * inv;
        let m11 = c_c * inv;
        let m12 = c_s * inv;
        let m20 = dc_q * inv;
        let m21 = c_s * inv;
        let m22 = s_s * inv;
        let a00 = m11 * m22 - m12 * m21;
        let a01 = m02 * m21 - m01 * m22;
        let a02 = m01 * m12 - m02 * m11;
        let a10 = m12 * m20 - m10 * m22;
        let a11 = m00 * m22 - m02 * m20;
        let a12 = m02 * m10 - m00 * m12;
        let a20 = m10 * m21 - m11 * m20;
        let a21 = m01 * m20 - m00 * m21;
        let a22 = m00 * m11 - m01 * m10;
        let det = m00 * a00 + m01 * a10 + m02 * a20;
        if (abs(det) > 1e-6) {
            let vy = y;
            let vi = i_acc * inv;
            let vq = q_acc * inv;
            let x0 = (a00 * vy + a01 * vi + a02 * vq) / det;
            let x1 = (a10 * vy + a11 * vi + a12 * vq) / det;
            let x2 = (a20 * vy + a21 * vi + a22 * vq) / det;
            let c1 = x1 * BOARD_COMP_RE - x2 * BOARD_COMP_IM;
            let c2 = x1 * BOARD_COMP_IM + x2 * BOARD_COMP_RE;
            y = m00 * x0 + m01 * c1 + m02 * c2;
            i = (m10 * x0 + m11 * c1 + m12 * c2) * sat;
            q = (m20 * x0 + m21 * c1 + m22 * c2) * sat;
        }
    }

    // v3.1.0 (`T-COMPOSITE-ARTIFACTS`, ACC-02): differential phase distortion,
    // opt-in. NESdev "NTSC video": the PPU's output impedance depends on the
    // signal level, which delays the chroma phase more at higher levels, so the
    // hue rotates "about 2.5 degrees (2C02E) or 5 degrees (2C02G) ... for each
    // row of the palette". Modelled as that rotation for the centre pixel's
    // palette row (0-3). A DELAY subtracts from the recovered phase, hence the
    // minus sign. Greys carry no chroma, so they are unaffected; `knobs.w` = 0
    // (every host's default) is the previous output exactly.
    if (u.knobs.w != 0.0) {
        let ccx = clamp(i32(floor(fcol)), 0, i32(dim.x) - 1);
        let ccy = clamp(row, 0, i32(dim.y) - 1);
        let cpk = i32(textureLoad(idx_tex, vec2<i32>(ccx, ccy), 0).r);
        let prow = f32(((cpk & 0x3F) >> 4) & 0x3);
        let dpa = -u.knobs.w * prow;
        let ca = cos(dpa);
        let sa = sin(dpa);
        let ir = i * ca - q * sa;
        let qr = i * sa + q * ca;
        i = ir;
        q = qr;
    }

    // Hue rotate.
    let ct = cos(hue);
    let st = sin(hue);
    let i2 = i * ct - q * st;
    let q2 = i * st + q * ct;

    // Brightness / contrast on luma.
    y = (y - 0.5) * contrast + 0.5 + (brightness - 1.0);

    let rgb = yiq2rgb(y, i2, q2);
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
