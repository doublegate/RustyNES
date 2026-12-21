# CRT / Composite Video

**References:** the authoritative detail is in [`frontend.md`](frontend.md) (§ Display pipeline / shader ladder); the palette generator is in [`ppu-2c02.md`](ppu-2c02.md). This page is a curated handbook entry point.

RustyNES reproduces the NES's analog look with GPU post-passes over the PPU
framebuffer. Every filter here is **display-only**: it never touches the core, the
index framebuffer, audio, or any golden vector — the `visual_regression` corpus
stays byte-identical with any filter active (introduced in v2.1.2 "Prism").

## In-core generated NTSC palette

Rather than ship a hand-authored RGB table, RustyNES *generates* its base palette
from a model of the 2C02's composite-video output:
`rustynes_ppu::generate_base_palette` (a Bisqwit / ares YIQ integration), with the
standard 2C02 composite emphasis applied. This is a core function (deterministic,
no GPU), so the same colors appear headless and on screen.

## Decoder-matrix palette presets (v3.7.4, `VC-2`)

A television does not decode with the textbook NTSC matrix: its chroma chip
demodulates R-Y and G-Y on axes, and with gains, its designer chose. The
palette selector offers presets that decode the 2C02's signal under a named
chip's published axes (`rustynes_ppu::generate_decoder_palette`, in
`crates/rustynes-ppu/src/palette_decoder.rs`):

| Preset id | Source | R-Y axis, gain | G-Y axis, gain | Black level |
| --- | --- | --- | --- | --- |
| `fcc` | NESdev "NTSC video" YUV matrix (SMPTE 170M) | 90 deg, 0.561 | 235.8 deg, 0.345 | 7.5 IRE setup |
| `cxa1870s-japan` | Sony CXA1870S datasheet E95431-TE, items 60-63, `AXIS` = 0 | 96 deg, 0.8 | 240 deg, 0.3 | blanking (no setup) |
| `cxa1870s-usa` | Same datasheet, items 64-67, `AXIS` = 1 | 112 deg, 0.8 | 252 deg, 0.3 | 7.5 IRE setup |

Angles are from the B-Y axis and gains relative to B-Y (typical datasheet
values). The method, all of it from the wiki's "NTSC video" page:

1. Each colour is 12 samples of the terminated level table ("Brightness
   Levels"): `$x0` the row's high level, `$xD` its low, `$xE`/`$xF` the `$1D`
   level, `$x1`-`$xC` alternating on the phases the "Color Phases" diagram
   draws.
2. `Y` is the mean; `U` and `V` are quadrature products against a reference
   that puts the burst (phase 8) on `-U`, times 2, times the ACC factor that
   scales the burst's 3.58 MHz fundamental to SMPTE 170M's 20 IRE amplitude.
   A decoder's ACC sees the burst through its chroma band-pass (the CXA1870S
   takes a band-limited chroma input, datasheet p. 29), so it measures the
   fundamental of the 2C02's square-wave burst, `1 / (6 sin 15 deg)` (about
   0.644) of the swing. Scaling the raw swing to 40 IRE instead (the wiki's
   optional shortcut) over-saturates every colour by `1 / (3 sin 15 deg)`,
   about 1.288x.
3. Each `k - Y` is `2.032062 * g_k * (U cos a_k + V sin a_k)`; the B-Y gain is
   the textbook one, as a calibrated colour control would set it.
4. Black is blanking plus the setup (US) or blanking itself (Japan); white is
   100 IRE. Channels are clipped and quantised. No white-point or phosphor
   conversion is applied, since the datasheet gives neither.

Unit tests check the matrices against the datasheet angles and ratios, the
`fcc` preset against the textbook matrix, the burst against `-U`, neutral
greys, and the wiki's named hues. The Blackstripe palettes discussed on the
NESdev forum have no licence and are not bundled; the default palette is
unchanged.

## Board composite output stage (v3.7.4, `VC-1`)

The signal-decode pass's `board_stage` knob (default off) models the console's
video output network between PPU pin 21 and the jack, from the schematic on
the NESdev wiki's "PPU pinout" page: a 2SA937 emitter follower, a 110 ohm series
resistor and a 560 pF shunt, into a 75 ohm TV. That is a single-pole low-pass,
`tau = C (R_s || R_L)` = 25.4 ns with a nominal 5 ohm buffer output resistance,
a -3 dB corner of 6.26 MHz and 1.23 dB of loss at the 3.58 MHz subcarrier. The
220 uF coupling capacitor's ~4 Hz high-pass is omitted (the TV clamps every
line). It runs as an 8-tap FIR at the 42.95 MHz composite rate, and the
decoder is locked to the equally filtered burst, so flat colours are unchanged
and edges soften.

<picture><source media="(prefers-color-scheme: dark)" srcset="images/board-composite-response-dark.svg"><img src="images/board-composite-response-light.svg" alt="Board stage frequency response"></picture>

| f (MHz) | analog (dB) | FIR (dB) |
| --- | --- | --- |
| 1.5 | -0.24 | -0.22 |
| 3.0 | -0.90 | -0.82 |
| 3.58 | -1.23 | -1.12 |
| 4.2 | -1.61 | -1.48 |
| 6.0 | -2.83 | -2.56 |

The FIR's phase is shallower than the analog curve because the exact
step-invariant form's one-sample pure delay is dropped (it shifts the whole
line, sync included, by an eighth of a pixel). Regenerate the plot and table
with `python3 scripts/video/board_stage_response.py`. Details:
[`frontend.md`](frontend.md) and `rustynes_ppu::BoardStage`.

### Left-edge subcarrier phase (v3.7.4, `T-SIGNAL-DECODE-LEFT-EDGE`)

The signal-decode pass reconstructs each composite sample at an absolute
sub-sample position (8 per pixel) and splits it into a column `col =
floor(pos / 8)` and a sub-sample index `sub`. The subcarrier phase is taken
from `col * 8 + sub`, so `sub` must be the non-negative remainder
`floor(pos) - col * 8` (0 to 7). On the leftmost pixels the demodulation
window (half-width 8 to 24 sub-samples, by sharpness) reaches negative
positions, where WGSL's `%` keeps the dividend's sign: the main window loop's
former `floor(pos) % 8` gave `sub = -1` at `pos = -1` and a phase eight
sub-samples off, so the first pixels of a flat colour decoded with a
different hue from the rest of the line. Both the board stage's taps (#738)
and the main loop now use the non-negative form. The pass is an opt-in
display shader outside the core framebuffer: no golden, snapshot or
`EMULATION_EPOCH` is affected. Test:
`shader_pass::tests::signal_decode_main_loop_left_edge_matches_mid_line`
(CPU mirror; edge equals mid-line at every sharpness).

## The shader ladder (v2.1.2 "Prism")

Presentation filters run as GPU post-passes. Two selection surfaces coexist:

- **Legacy single-select** (Settings → Video): an **NTSC filter** dropdown
  (`[graphics] ntsc_filter` = `off` / `composite` / `rgb` / `composite-rt`) plus a
  binary **CRT** toggle (`crt_filter` + `crt_scanline`). The `composite-rt`
  (Bisqwit) option is the only place the Bisqwit picture knobs (contrast /
  saturation / brightness / hue) have a UI.
- **Composable stack** (Settings → Shaders): add / reorder / toggle / remove any
  of the six `BuiltinPass` variants, each with `#pragma parameter` sliders, plus a
  preset bank and constrained `.slangp` / `.cgp` import.

**Precedence:** when the stack has any enabled pass it owns the post-process path
and the legacy single-select is bypassed; otherwise the legacy filter applies.
The fixed render order is: stack → CRT → Bisqwit → NTSC → direct blit
(`Gfx::render_with_overlay`). It is an order of precedence, not a chain: the first
of them that is set draws the frame and the rest are skipped (an `if` / `else if`
chain in `crates/rustynes-frontend/src/gfx.rs`).

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 420, "curve": "basis"}}}%%
flowchart TB
    FB["The PPU's Frame"]
    S{"shader stack<br/>with a pass on?"}
    C{"no: CRT<br/>toggle on?"}
    B{"no: NTSC filter<br/>composite-rt?"}
    N{"no: NTSC filter<br/>composite, rgb?"}
    RS["yes: the stack draws"]
    RC["yes: the CRT pass draws"]
    RB["yes: the Bisqwit pass draws"]
    RN["yes: the NTSC pass draws"]
    BL["no: direct blit"]
    FB --> S
    S --> RS
    S --> C
    C --> RC
    C --> B
    B --> RB
    B --> N
    N --> RN
    N --> BL
  %% style: subject classes (docs/images/STYLE.md)
  classDef cpu fill:#E98592,stroke:#D7263D,stroke-width:1.5px,color:#471922
  classDef ppu fill:#89A5DE,stroke:#2D5FC4,stroke-width:1.5px,color:#1A2845
  classDef apu fill:#7DBC9A,stroke:#17874A,stroke-width:1.5px,color:#153226
  classDef cartridge fill:#F6C960,stroke:#55545E,stroke-width:1.5px,color:#24242B
  classDef bus fill:#BAB1E2,stroke:#5C547E,stroke-width:1.5px,color:#37344A
  classDef frontend fill:#A092D3,stroke:#4F3C93,stroke-width:1.5px,color:#231E39
  classDef service fill:#EFD495,stroke:#55545E,stroke-width:1.5px,color:#24242B
  classDef mister fill:#A3334A,stroke:#58131D,stroke-width:1.5px,color:#FFFFFF
  classDef refused fill:#FDEAE2,stroke:#8C3E1A,stroke-width:1.5px,color:#24242B,stroke-dasharray:6 3
  classDef neutral fill:#EFEFF1,stroke:#58575E,stroke-width:1.5px,color:#24242B
  classDef release fill:#F9BD82,stroke:#55545E,stroke-width:1.5px,color:#24242B
  class FB ppu
```

Since v3.8.0 a race ghost (`docs/ghost-racing.md`) is not drawn while a composite
NTSC filter is on.

### The three composite rungs

1. **`Ntsc`** — a cheap simplified blur (5-tap + scanline dim + coarse fringe);
   not a real signal encode/decode.
2. **`Lmp88959`** — a real single-pass composite encode→decode (the EMMIR/LMP
   model), an RGBA post-pass that composes anywhere in the stack.
3. **`CompositeRt`** — the faithful **Bisqwit** per-dot composite
   (`bisqwit.wgsl`, `rustynes-gfx-shaders`); it samples the `R16Uint` palette-
   **index** framebuffer, so it must be the first pass in the stack.

The shared WGSL lives in `crates/rustynes-gfx-shaders`. See
[`frontend.md`](frontend.md) for the full pipeline, the CRT / scanline passes,
and the preset / import machinery.

### Base scanline pass — gamma + sharpness (v2.2.8 "Aperture II")

The base CRT/scanline pass (`CRT_WGSL`) reads a 16-float uniform
(`rect + crop + params + aux`). Two `aux` slots were added in v2.2.8:

- **`aux.y` — gamma round-trip.** The scanline + aperture-mask *darkening* must
  happen in **linear light** to be perceptually correct. On the native path (an
  sRGB texture + sRGB surface) the sampler decodes and the surface re-encodes, so
  the math is already linear and `aux.y = 0` (the shipped native output is
  byte-identical to pre-v2.2.8). On a plain UNORM path (**WebGL2**, which does
  neither) the host sets `aux.y = 1` and the shader sRGB-decodes on read /
  re-encodes before output — fixing a browser-only gamma error. The decode/encode
  use the **exact IEC 61966-2-1 piecewise sRGB transfer** (`srgb_to_linear` /
  `linear_to_srgb` in `CRT_WGSL`: a linear segment below `0.04045` / `0.0031308`,
  a 2.4-exponent power segment above), i.e. the same curve a hardware sRGB surface
  applies — not a `pow(2.2)` approximation — so the WebGL2 path matches the native
  sRGB path where the two curves would otherwise diverge (the shadows).
- **`aux.x` — scanline sharpness (0..1, default 0.5).** The profile blends from
  the original soft parabola (0) to a narrow Gaussian beam (1) for crisp vertical
  row boundaries instead of the linear-sampler blur. `aux.x = 0` reproduces the
  pre-v2.2.8 profile exactly; it is only visible when scanlines are enabled.

The advanced CRT stacks (CRT-Royale / Guest / Megatron) were already gamma-correct
via their own `gamma_in`/`gamma_out` knobs and are unchanged. Both the desktop
(`crt.rs`) and Android (`gfx.rs`) hosts feed the same `aux`.
