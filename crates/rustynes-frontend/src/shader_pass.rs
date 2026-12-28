// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: attributed on uncertainty to GeraNES (GPL-3.0-only): the composable shader stack, its parameter type and the `#pragma parameter` parser (`ShaderPass::Parameter`, `parseShaderParameters`, `GeraNESApp.ShaderWindowUI.inl`); until v2.3.0 (`be4fbef0`) the comments below named its source files and identifiers, and that wording is restored beside the present one. This is why the file is GPL-3.0-only (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

#![allow(clippy::too_many_arguments, clippy::doc_markdown)]

//! Composable post-process shader stack (v1.2.0 C2, following the RetroArch
//! multi-pass shader-preset model, as the `GeraNES` reference emulator also does).
//!
//! Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) that sentence read "Composable post-process shader stack
//! (v1.2.0 C2, GeraNES `ShaderPass`-inspired)."
//!
//! This module turns the frontend's single-select post-process filter (the
//! mutually-exclusive CRT / NTSC / composite-rt chain in [`crate::gfx`]) into a
//! *composable* stack: an ordered list of enabled passes, each rendered by
//! ping-ponging between two NES-resolution intermediate render targets, with the
//! final pass blitting to the swapchain.
//!
//! ## The load-bearing invariant
//!
//! An **empty (or all-disabled) stack falls through to the existing direct blit**
//! — pixel-identical to the pre-C2 output. The ping-pong render-target path
//! engages only when [`ShaderStackConfig::has_enabled_passes`] is `true`. The default
//! config deserializes to an empty stack (`#[serde(default)]`), so a stock build
//! / stock config is byte-for-byte unchanged. See [`crate::gfx::Gfx`].
//!
//! ## Special case: the Bisqwit composite-rt pass
//!
//! The true-composite NES_NTSC pass ([`crate::ntsc_bisqwit`]) consumes the
//! `R16Uint` palette-index texture, not the RGBA framebuffer. It therefore can
//! only be the **first** pass in the stack (it has no RGBA input). The stack
//! enforces this: a `composite-rt` pass anywhere other than position 0 is
//! ignored. Because that filter is already wired (with its live `NtscKnobs`)
//! through the legacy [`crate::gfx::Gfx`] path, the stack treats it as a marker
//! that defers to the existing wiring rather than re-implementing it here.
//!
//! ## Tunable parameters
//!
//! Each built-in shader declares its knobs with RetroArch-style header lines:
//!
//! ```text
//! // #pragma parameter <name> "<label>" <default> <min> <max> <step>
//! ```
//!
//! [`parse_pragma_parameters`] parses them (following RetroArch's documented
//! `#pragma parameter` convention) to drive generic egui sliders, and the
//! per-pass parameter overrides persist in the config.
//!
//! Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) it read "(mirroring GeraNES' `parseShaderParameters` in
//! `ShaderWindowUI.inl`)".

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One tunable parameter declared by a shader via a `#pragma parameter` header.
///
/// Follows RetroArch's documented `#pragma parameter` convention:
/// `#pragma parameter <name> "<label>" <default> <min> <max> <step>`.
///
/// Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) this read "Mirrors GeraNES' `ShaderPass::Parameter`
/// (RetroArch's parameter convention)".
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderParam {
    /// Uniform/identifier name (the persistence key).
    pub name: String,
    /// Human-readable slider label.
    pub label: String,
    /// Default value.
    pub default: f32,
    /// Inclusive minimum.
    pub min: f32,
    /// Inclusive maximum.
    pub max: f32,
    /// Slider step (informational; egui sliders are continuous).
    pub step: f32,
}

/// Parse the `#pragma parameter` declarations out of a shader source string.
///
/// Recognizes lines of the form (the leading `//` is optional, matching how the
/// built-in WGSL embeds them as comments so the WGSL still validates):
///
/// ```text
/// #pragma parameter NAME "Label text" 1.0 0.0 2.0 0.05
/// ```
///
/// `min`/`max`/`step` are optional and default to `0.0` / `1.0` / `0.01` when
/// absent. Malformed lines are skipped. This follows RetroArch's documented
/// `#pragma parameter` convention.
///
/// Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) the last sentence read "This mirrors GeraNES'
/// `parseShaderParameters` (`GeraNESApp.ShaderWindowUI.inl`)."
#[must_use]
pub fn parse_pragma_parameters(src: &str) -> Vec<ShaderParam> {
    let mut out = Vec::new();
    for raw in src.lines() {
        let line = raw.trim().trim_start_matches("//").trim();
        let Some(rest) = line.strip_prefix("#pragma parameter") else {
            continue;
        };
        let rest = rest.trim();
        // name is the first whitespace-delimited token.
        let name_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        if name_end == 0 {
            continue;
        }
        let name = rest[..name_end].to_string();
        let after_name = rest[name_end..].trim_start();
        // label is a "double-quoted" string (fall back to the next token).
        let (label, after_label) = if let Some(stripped) = after_name.strip_prefix('"') {
            match stripped.find('"') {
                Some(close) => (
                    stripped[..close].to_string(),
                    stripped[close + 1..].trim_start(),
                ),
                None => continue,
            }
        } else {
            let end = after_name
                .find(char::is_whitespace)
                .unwrap_or(after_name.len());
            (
                after_name[..end].to_string(),
                after_name[end..].trim_start(),
            )
        };
        // Remaining numeric tokens: default [min [max [step]]].
        let nums: Vec<f32> = after_label
            .split_whitespace()
            .filter_map(|t| t.parse::<f32>().ok())
            .collect();
        let default = nums.first().copied().unwrap_or(0.0);
        let min = nums.get(1).copied().unwrap_or(0.0);
        let max = nums.get(2).copied().unwrap_or(1.0);
        let step = nums.get(3).copied().unwrap_or(0.01);
        let label = if label.is_empty() {
            name_label_fallback(&name)
        } else {
            label
        };
        out.push(ShaderParam {
            name,
            label,
            default,
            min,
            max,
            step,
        });
    }
    out
}

/// Title-case-ish fallback label when a `#pragma parameter` omits the quoted text.
fn name_label_fallback(name: &str) -> String {
    name.replace('_', " ")
}

/// Floats in every shader-stack pass's uniform buffer: rect, crop, params and
/// knobs (one `vec4` each), plus the signal-decode pass's `board` vec4
/// (v3.7.4 `VC-1`). A shader that declares a shorter struct binds the prefix.
const UNIFORM_FLOATS: usize = 20;

/// A built-in shader pass kind. The id strings are the stable config keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinPass {
    /// CRT / scanline pass (the [`crate::crt`] shader, parameterized).
    Crt,
    /// Simplified Blargg-style NTSC blur (the [`crate::ntsc`] shader).
    Ntsc,
    /// True-composite NES_NTSC (Bisqwit). Special-cased: must be first; the
    /// legacy [`crate::gfx::Gfx`] wiring renders it (with its live knobs).
    CompositeRt,
    /// v1.6.0 "Studio" I1 — LMP88959-style RGBA composite NTSC/PAL pass
    /// ([`crate::ntsc_lmp88959`]). Unlike [`Self::CompositeRt`] this samples the
    /// RGBA framebuffer, so it can sit anywhere in the stack.
    Lmp88959,
    /// v1.6.0 "Studio" I2 — hqNx-style pixel-art upscaler ([`crate::upscale`]).
    Hqx,
    /// v1.6.0 "Studio" I2 — xBRZ-style pixel-art upscaler ([`crate::upscale`]).
    Xbrz,
    /// v2.1.9 B6 — CRT-Royale single-pass port (Gaussian beam, mask, gamma
    /// scanlines, curvature). RGBA pass; WGSL in `rustynes-gfx-shaders`.
    CrtRoyale,
    /// v2.1.9 B6 — CRT Guest Advanced / guest-dr-venom single-pass port (beam,
    /// halation glow, mask, curvature). RGBA pass.
    CrtGuest,
    /// v2.1.9 B6 — Sony Megatron single-pass port (per-subpixel phosphor
    /// lighting, HDR headroom + SDR fallback). RGBA pass.
    Megatron,
    /// v2.1.9 P4 — raw NTSC signal-decode. Like [`Self::CompositeRt`] it samples
    /// the `R16Uint` palette-index texture (must be first) and consumes the live
    /// colour phase, but decodes the true 2C02 two-level signal.
    SignalDecode,
}

impl BuiltinPass {
    /// Resolve a config id string to a built-in pass kind.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "crt" => Some(Self::Crt),
            "ntsc" => Some(Self::Ntsc),
            "composite-rt" => Some(Self::CompositeRt),
            "lmp88959" => Some(Self::Lmp88959),
            "hqx" => Some(Self::Hqx),
            "xbrz" => Some(Self::Xbrz),
            "crt-royale" => Some(Self::CrtRoyale),
            "crt-guest" => Some(Self::CrtGuest),
            "megatron" => Some(Self::Megatron),
            "signal-decode" => Some(Self::SignalDecode),
            _ => None,
        }
    }

    /// The stable config id for this pass.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Crt => "crt",
            Self::Ntsc => "ntsc",
            Self::CompositeRt => "composite-rt",
            Self::Lmp88959 => "lmp88959",
            Self::Hqx => "hqx",
            Self::Xbrz => "xbrz",
            Self::CrtRoyale => "crt-royale",
            Self::CrtGuest => "crt-guest",
            Self::Megatron => "megatron",
            Self::SignalDecode => "signal-decode",
        }
    }

    /// Human-readable label for the stack editor.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Crt => "CRT / scanlines",
            Self::Ntsc => "NTSC (simplified blur)",
            Self::CompositeRt => "NTSC composite (Bisqwit)",
            Self::Lmp88959 => "NTSC/PAL composite (LMP88959)",
            Self::Hqx => "hqNx upscale (edge-smooth)",
            Self::Xbrz => "xBRZ upscale (edge-smooth)",
            Self::CrtRoyale => "CRT-Royale (B6)",
            Self::CrtGuest => "CRT Guest Advanced (B6)",
            Self::Megatron => "Sony Megatron (B6, HDR)",
            Self::SignalDecode => "Raw NTSC signal decode (P4)",
        }
    }

    /// True when this pass samples the `R16Uint` palette-index texture rather
    /// than the RGBA framebuffer (so it must be the first pass). Both the Bisqwit
    /// composite-rt pass and the v2.1.9 raw signal-decode pass decode the palette
    /// index directly.
    #[must_use]
    pub const fn is_index_source(self) -> bool {
        matches!(self, Self::CompositeRt | Self::SignalDecode)
    }

    /// True when this pass consumes the live per-frame NES colour phase
    /// (`video_phase`, 0..=2) for emulator-synced dot-crawl: the Bisqwit
    /// composite pass (`videoPhase`) and the LMP88959 composite pass (whose base
    /// subcarrier phase is advanced each frame). Every other pass ignores it, so
    /// the frontend only needs to snapshot the phase when one of these is active.
    #[must_use]
    pub const fn uses_phase(self) -> bool {
        matches!(
            self,
            Self::CompositeRt | Self::Lmp88959 | Self::SignalDecode
        )
    }

    /// The ordered list of built-in passes a user can add to the stack.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::Crt,
            Self::Ntsc,
            Self::CompositeRt,
            Self::Lmp88959,
            Self::Hqx,
            Self::Xbrz,
            Self::CrtRoyale,
            Self::CrtGuest,
            Self::Megatron,
            Self::SignalDecode,
        ]
    }

    /// The `#pragma parameter` declarations this pass exposes (parsed from the
    /// pass's WGSL, so the source is the single source of truth).
    #[must_use]
    pub fn params(self) -> Vec<ShaderParam> {
        match self {
            Self::Crt => parse_pragma_parameters(crate::crt::stack_shader_src()),
            Self::Lmp88959 => parse_pragma_parameters(crate::ntsc_lmp88959::stack_shader_params()),
            Self::Hqx => parse_pragma_parameters(crate::upscale::hqx_params()),
            Self::Xbrz => parse_pragma_parameters(crate::upscale::xbrz_params()),
            Self::CrtRoyale => parse_pragma_parameters(crate::crt::ROYALE_STACK_PARAMS),
            Self::CrtGuest => parse_pragma_parameters(crate::crt::GUEST_STACK_PARAMS),
            Self::Megatron => parse_pragma_parameters(crate::crt::MEGATRON_STACK_PARAMS),
            Self::SignalDecode => parse_pragma_parameters(crate::crt::SIGNAL_DECODE_STACK_PARAMS),
            // The simplified NTSC blur and the Bisqwit composite-rt pass expose
            // no stack-tunable knobs here (the latter keeps its own dedicated
            // NtscKnobs UI in the legacy path).
            Self::Ntsc | Self::CompositeRt => Vec::new(),
        }
    }
}

/// One pass in the persisted shader stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShaderPassDesc {
    /// The built-in pass id (see [`BuiltinPass::id`]). Unknown ids are tolerated
    /// (and ignored at render time) so a config from a newer build still loads;
    /// so is none at all, which is an unknown one.
    #[serde(default)]
    pub id: String,
    /// Whether this pass is enabled. A disabled pass is skipped (it does not
    /// occupy a ping-pong slot), so a stack of all-disabled passes is equivalent
    /// to an empty stack — the byte-identical fall-through still applies.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Per-parameter overrides (keyed by `#pragma parameter` name). Missing keys
    /// use the shader's declared default. `BTreeMap` for stable serialization.
    #[serde(default)]
    pub params: BTreeMap<String, f32>,
}

const fn default_enabled() -> bool {
    true
}

impl ShaderPassDesc {
    /// Construct an enabled pass with default parameters.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            enabled: true,
            params: BTreeMap::new(),
        }
    }

    /// Resolve the built-in pass kind, if the id is recognized.
    #[must_use]
    pub fn builtin(&self) -> Option<BuiltinPass> {
        BuiltinPass::from_id(&self.id)
    }

    /// The effective value of parameter `name`: the override if present (clamped
    /// to the declared range), else the shader's declared default.
    #[must_use]
    pub fn param_value(&self, p: &ShaderParam) -> f32 {
        self.params
            .get(&p.name)
            .copied()
            .map_or(p.default, |v| v.clamp(p.min, p.max))
    }
}

/// The persisted composable shader stack (`[graphics] shader_stack`).
///
/// `#[serde(default)]` on the field in `GraphicsConfig` plus the empty default
/// here mean a pre-C2 config (no `shader_stack` key) deserializes to an empty
/// stack — i.e. the byte-identical direct-blit path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShaderStackConfig {
    /// Ordered passes (top to bottom = first to last applied).
    #[serde(default)]
    pub passes: Vec<ShaderPassDesc>,
}

impl ShaderStackConfig {
    /// `true` when at least one pass is enabled (so the ping-pong path engages).
    /// An empty stack, or a stack whose passes are all disabled, returns `false`
    /// and the caller MUST take the unchanged direct-blit path.
    #[must_use]
    pub fn has_enabled_passes(&self) -> bool {
        self.passes
            .iter()
            .any(|p| p.enabled && p.builtin().is_some())
    }

    /// The enabled, recognized passes in render order, with the
    /// `composite-rt`-must-be-first rule enforced (a composite-rt pass at any
    /// position other than 0 is dropped).
    #[must_use]
    pub fn effective_passes(&self) -> Vec<&ShaderPassDesc> {
        self.passes
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                if !p.enabled {
                    return false;
                }
                match p.builtin() {
                    None => false,
                    Some(b) if b.is_index_source() => *i == 0,
                    Some(_) => true,
                }
            })
            .map(|(_, p)| p)
            .collect()
    }
}

/// A named, persisted bank of saved stacks (`[graphics] shader_presets`).
///
/// `BTreeMap` for a deterministic on-disk ordering. Empty by default, so a
/// pre-C2 config is byte-identical.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShaderPresetBank {
    /// preset name -> stack.
    #[serde(default, deserialize_with = "crate::config::entries_that_load")]
    pub presets: BTreeMap<String, ShaderStackConfig>,
}

impl ShaderPresetBank {
    /// Is the bank empty — no user-saved presets at all?
    ///
    /// Exists for `Config`'s `skip_serializing_if` (v2.4.0 item D). A bank with
    /// no presets writes nothing, so a user who has never saved one keeps a
    /// config that genuinely round-trips byte-identically rather than gaining an
    /// empty `[graphics.shader_presets]` table on their first save.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.presets.is_empty()
    }

    /// Resolve a preset by name for the per-game apply path (v2.1.9 B6): a user
    /// preset of that name wins, else a built-in of the same name, else `None`
    /// (an unknown name applies nothing, keeping the load byte-identical).
    #[must_use]
    pub fn resolve(&self, name: &str) -> Option<ShaderStackConfig> {
        if let Some(cfg) = self.presets.get(name) {
            return Some(cfg.clone());
        }
        Self::builtins()
            .into_iter()
            .find(|(n, _)| n == name)
            .map(|(_, cfg)| cfg)
    }

    /// The built-in CRT preset bank, merged into a user bank on first run (only
    /// when the user has no preset of the same name — never clobbering a user
    /// edit). Each reuses the existing [`crate::crt`] shader at varying knobs.
    #[must_use]
    pub fn builtins() -> Vec<(String, ShaderStackConfig)> {
        let crt = |scanline: f32, mask: f32| {
            let mut params = BTreeMap::new();
            params.insert("scanline".to_string(), scanline);
            params.insert("mask".to_string(), mask);
            ShaderStackConfig {
                passes: vec![ShaderPassDesc {
                    id: "crt".to_string(),
                    enabled: true,
                    params,
                }],
            }
        };
        // v2.1.9 B6/P4 — a preset that is just the named pass at its shader
        // defaults (empty params map -> each `#pragma parameter` default). One
        // optional (name, value) override lets the Megatron preset flip a knob.
        let single = |id: &str, overrides: &[(&str, f32)]| {
            let mut params = BTreeMap::new();
            for (k, v) in overrides {
                params.insert((*k).to_string(), *v);
            }
            ShaderStackConfig {
                passes: vec![ShaderPassDesc {
                    id: id.to_string(),
                    enabled: true,
                    params,
                }],
            }
        };
        vec![
            ("CRT - Sharp".to_string(), crt(0.25, 0.05)),
            ("CRT - Classic".to_string(), crt(0.5, 0.10)),
            ("CRT - Heavy Aperture".to_string(), crt(0.8, 0.25)),
            // v2.1.9 marquee CRT stack.
            ("CRT-Royale".to_string(), single("crt-royale", &[])),
            (
                "CRT-Royale - Curved".to_string(),
                single("crt-royale", &[("curvature", 0.4)]),
            ),
            ("CRT Guest Advanced".to_string(), single("crt-guest", &[])),
            ("Sony Megatron".to_string(), single("megatron", &[])),
            // v2.1.9 raw NTSC signal decode (index-source, must be first).
            ("Raw NTSC Signal".to_string(), single("signal-decode", &[])),
        ]
    }
}

// =============================================================================
// Runtime: the ping-pong render-target executor.
// =============================================================================

use wgpu::util::DeviceExt;

use crate::gfx::{NES_H, NES_W};

/// One compiled pass in the live stack (pipeline + uniform + bind group).
struct CompiledPass {
    kind: BuiltinPass,
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// Resolved parameter values, in [`BuiltinPass::params`] declaration order.
    param_values: Vec<f32>,
    /// `true` for the final pass (blits to the swapchain with letterbox); the
    /// rest render NES-res -> NES-res with an identity transform.
    is_final: bool,
}

/// The live, compiled shader stack.
///
/// Owns the two ping-pong intermediate RTs and the per-pass pipelines. Rebuilt
/// from a [`ShaderStackConfig`] whenever the config changes (cheap — only a few
/// passes). When the stack has no enabled passes this is never constructed and
/// [`crate::gfx::Gfx`] takes the unchanged direct-blit path.
pub struct ShaderStack {
    /// Two NES-resolution RGBA intermediates for ping-ponging. Kept alive so the
    /// derived `target_views` (and the bind groups referencing them) stay valid.
    _targets: [wgpu::Texture; 2],
    target_views: [wgpu::TextureView; 2],
    /// The compiled passes in render order.
    passes: Vec<CompiledPass>,
    /// Linear sampler shared by every RGBA-sampling pass. Kept alive for the
    /// bind groups that reference it.
    _sampler: wgpu::Sampler,
    /// `true` when the first pass samples the `R16Uint` palette-index texture
    /// (a leading composite-rt pass), so the caller must supply the index FB.
    needs_index: bool,
    /// `true` when any pass consumes the live per-frame NES colour phase
    /// (composite-rt or LMP88959), so the caller must snapshot `ntsc_phase()`.
    needs_phase: bool,
}

impl ShaderStack {
    /// Build the live stack from `cfg` (which MUST satisfy
    /// [`ShaderStackConfig::has_enabled_passes`]). Returns `None` when no pass
    /// could be compiled (e.g. every id was unknown), so the caller falls back
    /// to the direct blit.
    #[must_use]
    pub fn new(
        device: &wgpu::Device,
        surface_format: wgpu::TextureFormat,
        nes_texture: &wgpu::Texture,
        index_texture: &wgpu::Texture,
        cfg: &ShaderStackConfig,
    ) -> Option<Self> {
        let effective = cfg.effective_passes();
        if effective.is_empty() {
            return None;
        }

        // Intermediate RTs share the NES texture's format so the sRGB decode /
        // encode round-trips to identity (same rule the direct blit relies on).
        let rt_format = nes_texture.format();
        let make_rt = || {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shader-stack-rt"),
                size: wgpu::Extent3d {
                    width: NES_W,
                    height: NES_H,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: rt_format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
        };
        let targets = [make_rt(), make_rt()];
        let target_views = [
            targets[0].create_view(&wgpu::TextureViewDescriptor::default()),
            targets[1].create_view(&wgpu::TextureViewDescriptor::default()),
        ];

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shader-stack-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let nes_view = nes_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let index_view = index_texture.create_view(&wgpu::TextureViewDescriptor::default());

        let last = effective.len() - 1;
        let mut passes = Vec::with_capacity(effective.len());
        for (i, desc) in effective.iter().enumerate() {
            let kind = desc
                .builtin()
                .expect("effective_passes filters to builtins");
            let is_final = i == last;
            // Input for pass i: pass 0 reads the source (nes/index texture);
            // later passes ping-pong the intermediate written by pass i-1.
            let input_index_src = kind.is_index_source();
            let rgba_input_view: &wgpu::TextureView = if i == 0 {
                &nes_view
            } else {
                // Pass i-1 wrote into target[(i-1) % 2].
                &target_views[(i - 1) % 2]
            };
            let params = kind.params();
            let param_values: Vec<f32> = params.iter().map(|p| desc.param_value(p)).collect();
            let compiled = compile_pass(
                device,
                kind,
                if is_final { surface_format } else { rt_format },
                if input_index_src {
                    &index_view
                } else {
                    rgba_input_view
                },
                &sampler,
                input_index_src,
                &param_values,
                is_final,
            );
            passes.push(compiled);
        }

        let needs_index = effective
            .first()
            .and_then(|d| d.builtin())
            .is_some_and(BuiltinPass::is_index_source);
        let needs_phase = effective
            .iter()
            .filter_map(|d| d.builtin())
            .any(BuiltinPass::uses_phase);

        Some(Self {
            _targets: targets,
            target_views,
            passes,
            _sampler: sampler,
            needs_index,
            needs_phase,
        })
    }

    /// Whether the first pass samples the palette-index texture (composite-rt).
    #[must_use]
    pub const fn needs_index_source(&self) -> bool {
        self.needs_index
    }

    /// Whether any pass consumes the live per-frame NES colour phase
    /// (composite-rt or LMP88959), so the caller must snapshot `ntsc_phase()`.
    #[must_use]
    pub const fn needs_phase(&self) -> bool {
        self.needs_phase
    }

    /// Render every pass, ping-ponging the intermediates; the final pass blits
    /// to `out_view` (the swapchain) with the letterbox + overscan crop. The
    /// `video_phase` + knobs are forwarded to a leading composite-rt pass.
    pub fn render(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        out_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        par_correction: bool,
        overscan: crate::config::Overscan,
        video_phase: u8,
        ntsc_knobs: crate::ntsc_bisqwit::NtscKnobs,
    ) {
        // Identity transform for the NES-res -> NES-res intermediate passes (full
        // [0,1] UV, no crop). Only the FINAL pass letterboxes to the swapchain.
        // crop = (scale_v=1, offset_v=0, scale_u=1, offset_u=0) leaves UV intact.
        const IDENTITY: [f32; 8] = [1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0];
        let lb = crate::gfx::letterbox_uniform(width, height, par_correction, overscan);

        for (i, pass) in self.passes.iter().enumerate() {
            let transform = if pass.is_final { lb } else { IDENTITY };
            // Build the 20-float uniform: rect(4) + crop(4) + params(4) + knobs(4)
            // + board(4). Only the signal-decode pass declares the fifth vec4
            // (v3.7.4 VC-1); every other shader binds the 16-float prefix.
            let mut u = [0.0f32; UNIFORM_FLOATS];
            u[..8].copy_from_slice(&transform);
            match pass.kind {
                BuiltinPass::Crt => {
                    // params.x = scanline, params.y = mask (declaration order).
                    u[8] = pass.param_values.first().copied().unwrap_or(0.5);
                    u[9] = pass.param_values.get(1).copied().unwrap_or(0.1);
                }
                BuiltinPass::CompositeRt => {
                    // params.x = videoPhase; knobs = contrast/sat/bright/hue.
                    u[8] = f32::from(video_phase);
                    u[12] = ntsc_knobs.contrast;
                    u[13] = ntsc_knobs.saturation;
                    u[14] = ntsc_knobs.brightness;
                    u[15] = ntsc_knobs.hue;
                }
                // v1.6.0 I — RGBA passes with declared `#pragma parameter` knobs
                // fill the uniform generically in declaration order: the first 4
                // values land in params.x..w, then a 5th (the LMP `pal` flag) in
                // aux.x. Each shader reads only the prefix it declares.
                // v2.1.9 B6 — the CRT-stack passes declare their `#pragma
                // parameter` sliders in exact uniform-slot order (params.x..w
                // then aux.x..), so the same generic declaration-order fill
                // places every knob correctly; the trailing "source rows" aux
                // slot stays 0 and each shader falls back to 240 via `select`.
                BuiltinPass::Lmp88959
                | BuiltinPass::Hqx
                | BuiltinPass::Xbrz
                | BuiltinPass::CrtRoyale
                | BuiltinPass::CrtGuest
                | BuiltinPass::Megatron => {
                    for (k, v) in pass.param_values.iter().enumerate() {
                        if 8 + k < u.len() {
                            u[8 + k] = *v;
                        }
                    }
                    // v2.1.2 F2.2 — emulator-synced dot-crawl for LMP88959. The
                    // NES steps its colour phase through 3 frame states (the
                    // source of the crawl); advance the pass's base subcarrier
                    // phase (`params.w` = u[11], in turns) by `video_phase / 3`
                    // (0, 1/3, 2/3 turn) ON TOP OF the user's static `phase`
                    // slider, wrapping into [0, 1). Without this the LMP artifact
                    // pattern is frozen (its phase was a static knob only).
                    if matches!(pass.kind, BuiltinPass::Lmp88959) {
                        let live = f32::from(video_phase) / 3.0;
                        // `rem_euclid` (not `fract`) so a negative static `phase`
                        // offset still wraps into [0, 1) rather than staying
                        // negative — the WGSL treats the phase as a turn count.
                        u[11] = (u[11] + live).rem_euclid(1.0);
                    }
                }
                // v2.1.9 P4 — raw signal decode: params.x is the live NES video
                // phase (dot-crawl, like composite-rt), NOT a slider; the five
                // declared sliders (saturation, sharpness, brightness, contrast,
                // hue) land at params.y/z then knobs.x/y/z. params.w (rows) stays
                // 0 -> the shader's 240 default.
                BuiltinPass::SignalDecode => {
                    u[8] = f32::from(video_phase);
                    let pv = |k: usize, d: f32| pass.param_values.get(k).copied().unwrap_or(d);
                    u[9] = pv(0, 1.0); // params.y = saturation
                    u[10] = pv(1, 0.5); // params.z = sharpness
                    u[12] = pv(2, 1.0); // knobs.x  = brightness
                    u[13] = pv(3, 1.0); // knobs.y  = contrast
                    u[14] = pv(4, 0.0); // knobs.z  = hue
                    // v3.1.0: knobs.w = differential phase, degrees -> radians.
                    u[15] = pv(5, 0.0).to_radians();
                    // v3.7.4 VC-1: board.x = the board composite output stage
                    // (0 = off). A stack saved before VC-1 carries six values,
                    // so the seventh defaults to off and decodes as before.
                    u[16] = pv(6, 0.0);
                }
                BuiltinPass::Ntsc => {}
            }
            queue.write_buffer(&pass.uniforms, 0, bytemuck::cast_slice(&u));

            let target: &wgpu::TextureView = if pass.is_final {
                out_view
            } else {
                &self.target_views[i % 2]
            };
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shader-stack-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&pass.pipeline);
            rp.set_bind_group(0, &pass.bind_group, &[]);
            rp.draw(0..3, 0..1);
        }
    }
}

/// The fragment WGSL a built-in pass compiles. CRT / NTSC reuse their
/// existing bodies; composite-rt reuses the Bisqwit generator. This is the
/// only place a stack pass's shader source is chosen, so every host that runs
/// the stack (native, the `wasm-winit` web host, through this same module)
/// binds the same [`UNIFORM_FLOATS`] buffer to it.
fn pass_wgsl(kind: BuiltinPass) -> std::borrow::Cow<'static, str> {
    match kind {
        BuiltinPass::Crt => crate::crt::SHADER_SRC.into(),
        BuiltinPass::Ntsc => crate::ntsc::SHADER_SRC.into(),
        BuiltinPass::CompositeRt => crate::ntsc_bisqwit::shader_src().into(),
        BuiltinPass::Lmp88959 => crate::ntsc_lmp88959::SHADER_SRC.into(),
        BuiltinPass::Hqx => crate::upscale::hqx_shader_src().into(),
        BuiltinPass::Xbrz => crate::upscale::xbrz_shader_src().into(),
        BuiltinPass::CrtRoyale => rustynes_gfx_shaders::CRT_ROYALE_WGSL.into(),
        BuiltinPass::CrtGuest => rustynes_gfx_shaders::CRT_GUEST_WGSL.into(),
        BuiltinPass::Megatron => rustynes_gfx_shaders::MEGATRON_WGSL.into(),
        BuiltinPass::SignalDecode => rustynes_gfx_shaders::SIGNAL_DECODE_WGSL.into(),
    }
}

/// Compile one stack pass. RGBA passes (CRT / NTSC) sample a float texture with
/// a filtering sampler; the index pass (composite-rt) samples the `R16Uint`
/// texture with no sampler (textureLoad), mirroring `NtscBisqwitFilter`.
#[allow(clippy::too_many_lines)]
fn compile_pass(
    device: &wgpu::Device,
    kind: BuiltinPass,
    target_format: wgpu::TextureFormat,
    input_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    index_source: bool,
    param_values: &[f32],
    is_final: bool,
) -> CompiledPass {
    // The uniform buffer is always UNIFORM_FLOATS (rect+crop+params+knobs+
    // board); each shader declares only the prefix it needs, and a larger
    // backing buffer is valid for a smaller binding (`pass_wgsl`'s test
    // checks every pass against the size).
    let src = pass_wgsl(kind);
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("shader-stack-shader"),
        source: wgpu::ShaderSource::Wgsl(src),
    });

    // Bind-group layout: index passes have (idx_tex, uniform); RGBA passes have
    // (tex, sampler, uniform) — matching each shader's declared bindings.
    let bgl = if index_source {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shader-stack-bgl-index"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        })
    } else {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shader-stack-bgl-rgba"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        })
    };

    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("shader-stack-pipeline-layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shader-stack-pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: target_format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    // 20-float uniform backing buffer (rect+crop+params+knobs+board).
    let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("shader-stack-uniforms"),
        contents: bytemuck::cast_slice(&[0.0f32; UNIFORM_FLOATS]),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    });

    let bind_group = if index_source {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shader-stack-bg-index"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(input_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        })
    } else {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shader-stack-bg-rgba"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(input_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        })
    };

    CompiledPass {
        kind,
        pipeline,
        uniforms,
        bind_group,
        param_values: param_values.to_vec(),
        is_final,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_retroarch_pragma_parameter() {
        let src = "// #pragma parameter SCANLINE \"Scanline Strength\" 0.5 0.0 1.0 0.05\n\
                   #pragma parameter MASK \"Mask\" 0.1 0.0 0.5 0.01\n";
        let params = parse_pragma_parameters(src);
        assert_eq!(params.len(), 2);
        assert_eq!(params[0].name, "SCANLINE");
        assert_eq!(params[0].label, "Scanline Strength");
        assert!((params[0].default - 0.5).abs() < 1e-6);
        assert!((params[0].min - 0.0).abs() < 1e-6);
        assert!((params[0].max - 1.0).abs() < 1e-6);
        assert!((params[0].step - 0.05).abs() < 1e-6);
        assert_eq!(params[1].name, "MASK");
    }

    #[test]
    fn unquoted_label_and_missing_numbers_default() {
        let params = parse_pragma_parameters("#pragma parameter gain 1.0\n");
        assert_eq!(params.len(), 1);
        assert_eq!(params[0].name, "gain");
        // unquoted label -> the second token is the label; "1.0" is consumed as
        // the label, leaving no numbers -> all numeric defaults.
        assert_eq!(params[0].label, "1.0");
        assert!((params[0].min - 0.0).abs() < 1e-6);
        assert!((params[0].max - 1.0).abs() < 1e-6);
    }

    #[test]
    fn ignores_non_pragma_lines() {
        assert_eq!(
            parse_pragma_parameters("let x = 1.0;\n// a comment\n"),
            [] as [crate::shader_pass::ShaderParam; 0]
        );
    }

    #[test]
    fn phase_and_index_source_classification() {
        // v2.1.2 F2.2 — the capture gating (which decides whether the frontend
        // snapshots the index framebuffer and/or the live colour phase) rests on
        // these classifications; they are the display-only contract's boundary.
        // Only composite-rt samples the index texture (must be first); both
        // composite passes consume the live phase, nothing else does.
        for p in BuiltinPass::all() {
            match p {
                // v2.1.9 P4 — the raw signal-decode pass also samples the index
                // texture (must be first) and consumes the live phase.
                BuiltinPass::CompositeRt | BuiltinPass::SignalDecode => {
                    assert!(p.is_index_source() && p.uses_phase(), "{p:?}");
                }
                BuiltinPass::Lmp88959 => {
                    assert!(!p.is_index_source() && p.uses_phase(), "{p:?}");
                }
                BuiltinPass::Crt
                | BuiltinPass::Ntsc
                | BuiltinPass::Hqx
                | BuiltinPass::Xbrz
                | BuiltinPass::CrtRoyale
                | BuiltinPass::CrtGuest
                | BuiltinPass::Megatron => {
                    assert!(!p.is_index_source() && !p.uses_phase(), "{p:?}");
                }
            }
        }
    }

    #[test]
    fn v219_passes_declare_params_and_roundtrip_ids() {
        // Every v2.1.9 CRT-stack pass must expose stack knobs and round-trip its
        // id, so the composable-stack UI can add + persist it.
        for (id, min_params) in [
            ("crt-royale", 7usize),
            ("crt-guest", 7),
            ("megatron", 7),
            ("signal-decode", 7),
        ] {
            let p = BuiltinPass::from_id(id).unwrap_or_else(|| panic!("{id} must resolve"));
            assert_eq!(p.id(), id);
            assert_eq!(p.params().len(), min_params, "{id} param count");
        }
        // v3.1.0 (`T-COMPOSITE-ARTIFACTS`): the sixth signal-decode knob is the
        // differential phase, and it defaults to OFF, so a saved stack decodes
        // exactly as it did.
        let params = BuiltinPass::SignalDecode.params();
        let dp = &params[5];
        assert_eq!(dp.name, "diff_phase");
        assert!(
            dp.default.abs() < f32::EPSILON,
            "differential phase is off by default"
        );
        // v3.7.4 (`VC-1`): the seventh is the board composite output stage,
        // also off by default.
        let bs = params.last().expect("seven params");
        assert_eq!(bs.name, "board_stage");
        assert!(
            bs.default.abs() < f32::EPSILON,
            "board stage is off by default"
        );
    }

    /// Parse `name: array<f32, N> = array<f32, N>( ... );` or
    /// `const name: f32 = v;` floats out of WGSL text.
    fn wgsl_floats(src: &str, name: &str) -> Vec<f32> {
        // Only a declaration, never a mention in a comment.
        let start = [format!("const {name}:"), format!("var<private> {name}:")]
            .iter()
            .find_map(|decl| src.find(decl.as_str()))
            .unwrap_or_else(|| panic!("{name} not declared in WGSL"));
        let rest = &src[start..];
        let end = rest.find(';').expect("terminated");
        // Drop `//` comments line by line before reading the numbers.
        let body: String = rest[..end]
            .lines()
            .map(|l| l.split_once("//").map_or(l, |(code, _)| code))
            .collect::<Vec<_>>()
            .join(" ");
        let body = body.as_str();
        let body = body.rsplit_once('=').expect("initialiser").1;
        let body = body.rsplit_once('(').map_or(body, |(_, b)| b);
        body.split([',', ')'])
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| {
                t.parse::<f32>()
                    .unwrap_or_else(|e| panic!("{name}: {t}: {e}"))
            })
            .collect()
    }

    #[test]
    fn signal_decode_board_stage_matches_the_rust_model() {
        // v3.7.4 VC-1: the shader bakes the FIR and the burst-lock factor as
        // constants; they must be what `rustynes_ppu::BoardStage` computes from
        // the schematic's component values.
        let src = rustynes_gfx_shaders::SIGNAL_DECODE_WGSL;
        let stage = rustynes_core::rustynes_ppu::BoardStage::NES_FRONT_LOADER;
        let taps = wgsl_floats(src, "BOARD_TAPS");
        let want = stage.fir_taps();
        assert_eq!(taps.len(), want.len());
        for (k, (got, want)) in taps.iter().zip(want).enumerate() {
            assert!(
                (got - want).abs() < 1e-6,
                "tap {k}: WGSL {got} vs model {want}"
            );
        }
        let (cr, ci) = stage.burst_compensation();
        let re = wgsl_floats(src, "BOARD_COMP_RE");
        let im = wgsl_floats(src, "BOARD_COMP_IM");
        assert!((re[0] - cr).abs() < 1e-5, "re {} vs {cr}", re[0]);
        assert!((im[0] - ci).abs() < 1e-5, "im {} vs {ci}", im[0]);
        // The stage is gated on the fifth uniform vec4, which the render arm
        // fills from the seventh pragma parameter.
        assert!(src.contains("board: vec4<f32>"));
        assert!(src.contains("let board_on = u.board.x >= 0.5;"));
    }

    /// v3.7.4 VC-1 (review): the plot script recomputes the stage from its
    /// own copy of the component values; it must use the model's.
    #[test]
    fn board_stage_plot_script_uses_the_model_values() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/video/board_stage_response.py");
        let script = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let rhs = |lhs: &str| -> Vec<f64> {
            let line = script
                .lines()
                .find(|l| l.starts_with(lhs))
                .unwrap_or_else(|| panic!("no `{lhs}` line"));
            line.split_once('=')
                .expect("assignment")
                .1
                .split(',')
                .map(|t| t.trim().parse::<f64>().expect("number"))
                .collect()
        };
        let b = rustynes_core::rustynes_ppu::BoardStage::NES_FRONT_LOADER;
        assert_eq!(
            rhs("R_SERIES, R_SOURCE, C_SHUNT, R_LOAD ="),
            vec![b.r_series, b.r_source, b.c_shunt, b.r_load]
        );
        // `BOARD_FIR_TAPS` is 8, exactly representable in an f64; the script
        // writes it as a Python number, so the comparison is in f64.
        #[allow(clippy::cast_precision_loss)]
        let taps = rustynes_core::rustynes_ppu::BOARD_FIR_TAPS as f64;
        assert_eq!(rhs("TAPS ="), vec![taps]);
    }

    /// v3.7.4 VC-1 (review): the uniform ABI. Every stack pass's uniform
    /// struct, as naga lays it out, must fit the [`super::UNIFORM_FLOATS`]
    /// buffer every pass is given, and the signal-decode pass's is exactly
    /// that size (its `board` vec4 is the last slot). `pass_wgsl` is the only
    /// source selection, so this covers every host that runs the stack.
    #[test]
    fn every_stack_pass_uniform_fits_the_shared_buffer() {
        let buffer = u32::try_from(super::UNIFORM_FLOATS * 4).expect("small");
        for &kind in BuiltinPass::all() {
            let src = super::pass_wgsl(kind);
            let module = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{kind:?} WGSL must parse: {e:?}"));
            let mut layouter = naga::proc::Layouter::default();
            layouter.update(module.to_ctx()).expect("layout");
            let sizes: Vec<u32> = module
                .global_variables
                .iter()
                .filter(|(_, g)| g.space == naga::AddressSpace::Uniform)
                .map(|(_, g)| layouter[g.ty].size)
                .collect();
            assert!(!sizes.is_empty(), "{kind:?} declares a uniform");
            for size in &sizes {
                assert!(
                    *size <= buffer,
                    "{kind:?}: uniform {size} B > buffer {buffer} B"
                );
            }
            if kind == BuiltinPass::SignalDecode {
                assert_eq!(sizes, vec![buffer], "signal-decode uses the whole buffer");
            }
        }
    }

    /// The WGSL constants the CPU mirror below needs, read from the shader.
    struct DecodeConsts {
        levels: Vec<f32>,
        black: f32,
        white: f32,
        atten: f32,
        taps: Vec<f32>,
        comp: (f32, f32),
    }

    fn decode_consts() -> DecodeConsts {
        let src = rustynes_gfx_shaders::SIGNAL_DECODE_WGSL;
        DecodeConsts {
            levels: wgsl_floats(src, "LEVELS"),
            black: wgsl_floats(src, "BLACK")[0],
            white: wgsl_floats(src, "WHITE")[0],
            atten: wgsl_floats(src, "ATTEN")[0],
            taps: wgsl_floats(src, "BOARD_TAPS"),
            comp: (
                wgsl_floats(src, "BOARD_COMP_RE")[0],
                wgsl_floats(src, "BOARD_COMP_IM")[0],
            ),
        }
    }

    /// CPU mirror of `composite_at_packed` in `signal_decode.wgsl`.
    fn mirror_composite(c: &DecodeConsts, packed: i32, col: i32, sub: i32, lp: i32) -> f32 {
        let in_phase = |color: i32, phase: i32| (color + phase) % 12 < 6;
        let index = packed & 0x3F;
        let emphasis = (packed >> 6) & 0x7;
        let color = index & 0x0F;
        let level = if color < 0x0E { (index >> 4) & 0x3 } else { 1 };
        let phase = (col * 8 + sub + lp).rem_euclid(12);
        let is_high = in_phase(color, phase) || color == 0;
        let lo_i = if color == 0 { level + 4 } else { level };
        let hi_i = if color < 0x0D { level + 4 } else { level };
        let mut wave = c.levels[usize::try_from(if is_high { hi_i } else { lo_i }).unwrap()];
        let emph = ((emphasis & 1) != 0 && in_phase(0, phase))
            || ((emphasis & 2) != 0 && in_phase(4, phase))
            || ((emphasis & 4) != 0 && in_phase(8, phase));
        if emph {
            wave *= c.atten;
        }
        (wave - c.black) / (c.white - c.black)
    }

    /// CPU mirror of `fs_main`'s per-pixel decode up to the hue rotation:
    /// returns `(Y, I, Q)`. `edge_fix` selects the reviewed `composite_at_abs`
    /// arithmetic (`sub = floor - col * 8`) over the earlier `floor % 8` in
    /// the board-stage helper; the main window loop always uses the
    /// non-negative form, as the shader does since T-SIGNAL-DECODE-LEFT-EDGE;
    /// `dc_sep` selects the reviewed window-matrix compensation (DC and
    /// chroma separated before the burst lock) over the naive rotation.
    // It mirrors the WGSL operation for operation (f32 casts, no fused
    // multiply-add, the shader's own TAU literal and variable names), so the
    // lints that would "improve" that arithmetic are allowed here on purpose.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::suboptimal_flops,
        clippy::approx_constant,
        clippy::too_many_arguments,
        clippy::fn_params_excessive_bools,
        clippy::many_single_char_names
    )]
    fn mirror_decode(
        c: &DecodeConsts,
        row: &[i32],
        fcol: f32,
        half: i32,
        line_phase: i32,
        board_on: bool,
        edge_fix: bool,
        dc_sep: bool,
    ) -> (f32, f32, f32) {
        const TAU: f32 = 6.283_185_3;
        let last = i32::try_from(row.len()).unwrap() - 1;
        let texel = |col: i32| row[usize::try_from(col.clamp(0, last)).unwrap()];
        let at_abs = |abs_sub: f32| {
            let abs_i = abs_sub.floor() as i32;
            let col = (abs_sub / 8.0).floor() as i32;
            let sub = if edge_fix { abs_i - col * 8 } else { abs_i % 8 };
            mirror_composite(c, texel(col), col, sub, line_phase)
        };
        let centre = fcol * 8.0;
        let dph = TAU / 12.0;
        let (cd, sd) = (dph.cos(), dph.sin());
        let start_ph = TAU * ((centre - half as f32) / 12.0);
        let (mut cs, mut sn) = (start_ph.cos(), start_ph.sin());
        let (mut y_acc, mut i_acc, mut q_acc, mut w_sum) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        // Window matrix accumulators, as the shader's dc_i .. s_s.
        let (mut dc_i, mut dc_q, mut c_y, mut s_y) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut c_c, mut c_s, mut s_s) = (0.0f32, 0.0f32, 0.0f32);
        for s in -half..=half {
            let abs_sub = centre + s as f32;
            let col = (abs_sub / 8.0).floor() as i32;
            // As the shader's main loop: non-negative, so the phase stays
            // continuous left of position 0 (T-SIGNAL-DECODE-LEFT-EDGE).
            let sub = (abs_sub.floor() as i32) - col * 8;
            let comp = if board_on {
                let mut filtered = c.taps[0] * at_abs(abs_sub);
                for (k, t) in c.taps.iter().enumerate().skip(1) {
                    filtered += t * at_abs(abs_sub - k as f32);
                }
                filtered
            } else {
                mirror_composite(c, texel(col), col, sub, line_phase)
            };
            let w = 1.0 - (s as f32).abs() / (half as f32 + 1.0);
            y_acc += comp * w;
            i_acc += comp * cs * w * 2.0;
            q_acc += comp * sn * w * 2.0;
            w_sum += w;
            if board_on {
                dc_i += cs * w * 2.0;
                dc_q += sn * w * 2.0;
                c_y += cs * w;
                s_y += sn * w;
                c_c += cs * cs * w * 2.0;
                c_s += cs * sn * w * 2.0;
                s_s += sn * sn * w * 2.0;
            }
            let ncs = cs * cd - sn * sd;
            let nsn = sn * cd + cs * sd;
            cs = ncs;
            sn = nsn;
        }
        let inv = 1.0 / w_sum.max(1e-4);
        let mut y = y_acc * inv;
        let mut i = i_acc * inv;
        let mut q = q_acc * inv;
        if board_on {
            let (cr, ci) = c.comp;
            if dc_sep {
                let m = [
                    [1.0, c_y * inv, s_y * inv],
                    [dc_i * inv, c_c * inv, c_s * inv],
                    [dc_q * inv, c_s * inv, s_s * inv],
                ];
                let a = [
                    [
                        m[1][1] * m[2][2] - m[1][2] * m[2][1],
                        m[0][2] * m[2][1] - m[0][1] * m[2][2],
                        m[0][1] * m[1][2] - m[0][2] * m[1][1],
                    ],
                    [
                        m[1][2] * m[2][0] - m[1][0] * m[2][2],
                        m[0][0] * m[2][2] - m[0][2] * m[2][0],
                        m[0][2] * m[1][0] - m[0][0] * m[1][2],
                    ],
                    [
                        m[1][0] * m[2][1] - m[1][1] * m[2][0],
                        m[0][1] * m[2][0] - m[0][0] * m[2][1],
                        m[0][0] * m[1][1] - m[0][1] * m[1][0],
                    ],
                ];
                let det = m[0][0] * a[0][0] + m[0][1] * a[1][0] + m[0][2] * a[2][0];
                if det.abs() > 1e-6 {
                    let v = [y, i, q];
                    let x: Vec<f32> = a
                        .iter()
                        .map(|r| (r[0] * v[0] + r[1] * v[1] + r[2] * v[2]) / det)
                        .collect();
                    let c1 = x[1] * cr - x[2] * ci;
                    let c2 = x[1] * ci + x[2] * cr;
                    y = m[0][0] * x[0] + m[0][1] * c1 + m[0][2] * c2;
                    i = m[1][0] * x[0] + m[1][1] * c1 + m[1][2] * c2;
                    q = m[2][0] * x[0] + m[2][1] * c1 + m[2][2] * c2;
                }
            } else {
                // The naive lock: rotate the whole pair, leakage included.
                let (ic, qc) = (i, q);
                i = ic * cr - qc * ci;
                q = ic * ci + qc * cr;
            }
        }
        (y, i, q)
    }

    /// The mirror must track the shader text it mirrors.
    #[test]
    fn signal_decode_mirror_matches_the_shader_text() {
        let src = rustynes_gfx_shaders::SIGNAL_DECODE_WGSL;
        for line in [
            "let abs_i = i32(floor(abs_sub));",
            "let sub = abs_i - col * 8;",
            // The main window loop's index (T-SIGNAL-DECODE-LEFT-EDGE).
            "let sub = i32(floor(abs_sub)) - col * 8;",
            // `composite_at_packed` wraps the phase non-negatively, which the
            // mirror's `rem_euclid(12)` assumes for negative columns.
            "let phase = pmod(col * 8 + sub + line_phase, 12);",
            "var filtered = BOARD_TAPS[0] * composite_at_abs(abs_sub, row, line_phase, dim);",
            "c_c = c_c + cs * cs * w * 2.0;",
            "c_s = c_s + cs * sn * w * 2.0;",
            "let m01 = c_y * inv;",
            "let det = m00 * a00 + m01 * a10 + m02 * a20;",
            "let c1 = x1 * BOARD_COMP_RE - x2 * BOARD_COMP_IM;",
            "i = (m10 * x0 + m11 * c1 + m12 * c2) * sat;",
        ] {
            assert!(
                src.contains(line),
                "signal_decode.wgsl no longer has `{line}`"
            );
        }
        // And the truncating remainder is gone from the code
        // (T-SIGNAL-DECODE-LEFT-EDGE); comments name it only as
        // `floor(abs_sub) % 8`, without the cast.
        assert!(
            !src.contains("i32(floor(abs_sub)) % 8"),
            "signal_decode.wgsl has the truncating `% 8` index again"
        );
    }

    /// v3.7.4 VC-1 (review, two rounds): with the left edge visible the FIR
    /// reads negative positions. A flat colour field then decodes the
    /// same at the edge as mid-line (same subcarrier alignment, 99 pixels =
    /// 66 cycles apart) with the stage on; the earlier `floor % 8` broke
    /// that by an eight-sub-sample phase jump.
    #[test]
    fn board_stage_decodes_the_left_edge_like_mid_line() {
        let c = decode_consts();
        let row = vec![0x16; 256];
        // Every sharpness (half-width 8, 16, 24) at the first few pixels,
        // including centres whose window itself crosses position 0: with the
        // stage on, all eight FIR taps (tap 0 included) read through the
        // continuous-phase helper, so the edge matches mid-line everywhere.
        let lp = 4;
        for half in [8, 16, 24] {
            for fcol in [0.5f32, 1.0, 1.5, 2.5] {
                let edge = mirror_decode(&c, &row, fcol, half, lp, true, true, true);
                let mid = mirror_decode(&c, &row, fcol + 99.0, half, lp, true, true, true);
                let d = (edge.0 - mid.0).abs() + (edge.1 - mid.1).abs() + (edge.2 - mid.2).abs();
                assert!(
                    d < 1e-4,
                    "half {half} fcol {fcol}: edge {edge:?} vs mid {mid:?}"
                );
            }
        }
        // The pre-review `floor % 8` in the helper fails the same check.
        let half = 8;
        for (edge_fix, expect_equal) in [(true, true), (false, false)] {
            let edge = mirror_decode(&c, &row, 1.0, half, lp, true, edge_fix, true);
            let mid = mirror_decode(&c, &row, 100.0, half, lp, true, edge_fix, true);
            let d = (edge.0 - mid.0).abs() + (edge.1 - mid.1).abs() + (edge.2 - mid.2).abs();
            if expect_equal {
                assert!(d < 1e-4, "fixed: edge {edge:?} vs mid {mid:?}");
            } else {
                assert!(
                    d > 1e-2,
                    "the old arithmetic really was wrong: {edge:?} {mid:?}"
                );
            }
        }
        // With the stage off, at centre 8 and half-width 8 nothing reaches a
        // negative position, so the edge matched there even before the main
        // loop's fix (wider windows: the test below).
        let edge = mirror_decode(&c, &row, 1.0, half, lp, false, true, true);
        let mid = mirror_decode(&c, &row, 100.0, half, lp, false, true, true);
        assert!((edge.1 - mid.1).abs() + (edge.2 - mid.2).abs() < 1e-4);
    }

    /// `T-SIGNAL-DECODE-LEFT-EDGE` (found in the VC-1 review, pinned red in
    /// #738, fixed in v3.7.4): the pass's main window loop used
    /// `floor(abs_sub) % 8`, and the window reaches negative positions on the
    /// leftmost pixels (pixel 0, centre 4 sub-samples, at every sharpness,
    /// since the narrowest half-width is 8; the next pixels at the default
    /// and softer settings), so they decoded with a phase eight sub-samples
    /// off. With the non-negative index a flat colour field decodes the same
    /// at the edge as mid-line (99 pixels = 66 subcarrier cycles apart) with
    /// the stage off, at every sharpness and line phase, including centres
    /// whose window crosses position 0 and centres off the sub-sample grid
    /// (`fcol` 0.2, as non-integer viewport scaling gives), where `floor`
    /// and a truncating cast differ.
    #[test]
    fn signal_decode_main_loop_left_edge_matches_mid_line() {
        let c = decode_consts();
        let row = vec![0x16; 256];
        for half in [8, 16, 24] {
            for fcol in [0.2f32, 0.5, 1.0, 1.5, 2.5] {
                for lp in [0, 4, 8] {
                    let edge = mirror_decode(&c, &row, fcol, half, lp, false, true, true);
                    let mid = mirror_decode(&c, &row, fcol + 99.0, half, lp, false, true, true);
                    let d =
                        (edge.0 - mid.0).abs() + (edge.1 - mid.1).abs() + (edge.2 - mid.2).abs();
                    assert!(
                        d < 1e-4,
                        "half {half} fcol {fcol} lp {lp}: edge {edge:?} vs mid {mid:?}"
                    );
                }
            }
        }
    }

    /// v3.7.4 VC-1 (review): the window's DC leakage is not chroma. A flat
    /// grey decodes identically with the stage on and off once DC and chroma
    /// are separated before the burst-lock factor; with the naive rotation it
    /// moved (the review measured about 17 codes of blue at sharpness 1).
    #[test]
    fn board_stage_leaves_flat_grey_unchanged() {
        let c = decode_consts();
        let row = vec![0x10; 256];
        for half in [8, 16, 24] {
            for lp in [0, 4, 8] {
                let off = mirror_decode(&c, &row, 128.5, half, lp, false, true, true);
                let on = mirror_decode(&c, &row, 128.5, half, lp, true, true, true);
                let d = (off.0 - on.0).abs() + (off.1 - on.1).abs() + (off.2 - on.2).abs();
                assert!(d < 1e-4, "half {half} lp {lp}: off {off:?} on {on:?}");
            }
        }
        let off = mirror_decode(&c, &row, 128.5, 8, 0, false, true, true);
        let leaky = mirror_decode(&c, &row, 128.5, 8, 0, true, true, false);
        assert!(
            (off.1 - leaky.1).abs() + (off.2 - leaky.2).abs() > 1e-3,
            "the leakage is real at sharpness 1: {off:?} {leaky:?}"
        );
    }

    /// v3.7.4 VC-1 (review, two rounds): a flat colour keeps its hue,
    /// saturation and luma with the stage on, at every sharpness and every
    /// line phase. The window-matrix compensation removes what a short window
    /// mixes between DC and chroma; what remains is the square wave's
    /// harmonics, which the stage attenuates differently from the
    /// fundamental. Measured worst cases over all 48 chroma entries and 12
    /// line phases: half-width 8 hue 0.008 rad, saturation 3.3 %, luma 0.0013;
    /// half-width 24 hue 0.001 rad, saturation 0.05 %. (The DC-only
    /// separation of the first review round left 0.05 rad and 10 % at
    /// half-width 8.)
    #[test]
    fn board_stage_keeps_flat_colour() {
        let c = decode_consts();
        let wrap = |d: f32| {
            let d = d.abs();
            if d > std::f32::consts::PI {
                std::f32::consts::TAU - d
            } else {
                d
            }
        };
        for (half, hue_tol, sat_tol, luma_tol) in [
            (8, 0.01, 0.04, 0.002),
            (16, 0.004, 0.004, 0.002),
            (24, 0.002, 0.002, 0.001),
        ] {
            for index in (0..64).filter(|i| (1..=12).contains(&(i & 15))) {
                let row = vec![index; 256];
                for lp in 0..12 {
                    let off = mirror_decode(&c, &row, 128.5, half, lp, false, true, true);
                    let on = mirror_decode(&c, &row, 128.5, half, lp, true, true, true);
                    let (mo, mn) = (off.1.hypot(off.2), on.1.hypot(on.2));
                    let dh = wrap(off.2.atan2(off.1) - on.2.atan2(on.1));
                    let at = format!("${index:02X} half {half} lp {lp}");
                    assert!(
                        (mo - mn).abs() / mo < sat_tol,
                        "{at}: saturation {mo} vs {mn}"
                    );
                    assert!(dh < hue_tol, "{at}: hue off by {dh}");
                    assert!(
                        (off.0 - on.0).abs() < luma_tol,
                        "{at}: luma {} vs {}",
                        off.0,
                        on.0
                    );
                }
            }
        }
    }

    #[test]
    fn builtin_presets_resolve_and_are_valid_stacks() {
        // The v2.1.9 showcase presets must resolve by name and produce a stack
        // whose passes are all recognized builtins (so they actually render).
        let bank = ShaderPresetBank::default();
        for name in [
            "CRT-Royale",
            "CRT Guest Advanced",
            "Sony Megatron",
            "Raw NTSC Signal",
        ] {
            let stack = bank
                .resolve(name)
                .unwrap_or_else(|| panic!("{name} missing"));
            assert!(stack.has_enabled_passes(), "{name} has no enabled pass");
            for p in &stack.passes {
                assert!(p.builtin().is_some(), "{name}: unknown id {}", p.id);
            }
        }
        assert!(bank.resolve("nonexistent-preset").is_none());
    }

    #[test]
    fn empty_stack_takes_direct_blit_path() {
        // The load-bearing invariant at the config level.
        let cfg = ShaderStackConfig::default();
        assert!(!cfg.has_enabled_passes());
        assert_eq!(
            cfg.effective_passes(),
            [] as [&crate::shader_pass::ShaderPassDesc; 0]
        );
    }

    #[test]
    fn all_disabled_stack_is_equivalent_to_empty() {
        let cfg = ShaderStackConfig {
            passes: vec![ShaderPassDesc {
                id: "crt".into(),
                enabled: false,
                params: BTreeMap::new(),
            }],
        };
        assert!(!cfg.has_enabled_passes());
    }

    #[test]
    fn composite_rt_only_allowed_first() {
        let cfg = ShaderStackConfig {
            passes: vec![
                ShaderPassDesc::new("crt"),
                ShaderPassDesc::new("composite-rt"),
            ],
        };
        // composite-rt is not first -> dropped; only crt survives.
        let eff = cfg.effective_passes();
        assert_eq!(eff.len(), 1);
        assert_eq!(eff[0].id, "crt");

        let cfg2 = ShaderStackConfig {
            passes: vec![
                ShaderPassDesc::new("composite-rt"),
                ShaderPassDesc::new("crt"),
            ],
        };
        let eff2 = cfg2.effective_passes();
        assert_eq!(eff2.len(), 2);
        assert_eq!(eff2[0].id, "composite-rt");
    }

    #[test]
    fn unknown_pass_ids_are_ignored() {
        let cfg = ShaderStackConfig {
            passes: vec![ShaderPassDesc::new("from-a-newer-build")],
        };
        assert!(!cfg.has_enabled_passes());
        assert_eq!(
            cfg.effective_passes(),
            [] as [&crate::shader_pass::ShaderPassDesc; 0]
        );
    }

    #[test]
    fn config_round_trips_through_toml() {
        let cfg = ShaderStackConfig {
            passes: vec![{
                let mut p = ShaderPassDesc::new("crt");
                p.params.insert("scanline".into(), 0.7);
                p
            }],
        };
        let s = toml::to_string(&cfg).unwrap();
        let back: ShaderStackConfig = toml::from_str(&s).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn crt_pass_exposes_parsed_params() {
        // The CRT pass advertises its #pragma parameter knobs (parsed from WGSL).
        let params = BuiltinPass::Crt.params();
        assert!(params.iter().any(|p| p.name == "scanline"));
        assert!(params.iter().any(|p| p.name == "mask"));
    }

    #[test]
    fn builtin_presets_are_crt_stacks() {
        // Every built-in preset is a single enabled pass drawn from the CRT
        // family (the legacy `crt` scanline pass or, since v2.1.9, one of the
        // marquee CRT-stack / raw-signal passes) and must resolve to a builtin.
        let presets = ShaderPresetBank::builtins();
        assert_ne!(
            presets,
            [] as [(std::string::String, crate::shader_pass::ShaderStackConfig); 0]
        );
        for (name, stack) in presets {
            assert!(stack.has_enabled_passes(), "{name}");
            assert_eq!(stack.passes.len(), 1, "{name} should be a single pass");
            let pass = &stack.passes[0];
            assert!(pass.builtin().is_some(), "{name}: unknown id {}", pass.id);
        }
    }
}
