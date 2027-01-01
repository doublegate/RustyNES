// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: the Power Pad's serial layout (`PowerPadState` and its `reload`, written in v1.1.0 citing "Mesen's implementation" beside the NESdev "Power Pad" page) is treated as derived from Mesen2 (GPL-3.0-or-later), by the maintainer's decision of 2026-10-21: whether Mesen2 source was read in June 2026 is not recorded, and the conservative reading was chosen. The layout itself is stated verbatim on `nesdev_wiki/Power_Pad.xhtml`. Only the Power Pad region is covered. See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! Optional non-standard input-device overlays for the `$4016`/`$4017`
//! controller ports: the Arkanoid "Vaus" paddle and the NES Zapper light gun.
//!
//! These are **opt-in overlays**. The bus holds an `Option<InputDevice>` per
//! port; when a port has no overlay device (the default) the standard
//! controller / Four Score serial path runs completely unchanged, so the
//! default + Four Score reads stay byte-identical and the determinism
//! contract is preserved. A device is only consulted when explicitly attached
//! via [`crate::Nes::set_paddle`] / [`crate::Nes::set_zapper`].
//!
//! ## Vaus paddle (Arkanoid controller)
//!
//! Per the `NESdev` "Arkanoid controller" page (NES 7-pin version), the device
//! reports on the player-2 port (`$4017`):
//!
//! ```text
//! 7  bit  0
//! ---- ----
//! xxxD Bxxx
//!    | |
//!    | +---- Fire button (1: pressed)        -> bit 3
//!    +------ Serial control knob data        -> bit 4
//!            (8/9-bit, inverted, MSb first)
//! ```
//!
//! A write of `$4016` bit 0 = 1 -> 0 (the standard controller strobe) starts a
//! "conversion": the 8-bit potentiometer value is latched MSb-first into the
//! shift register. Each `$4017` read shifts out the next bit (on bit 4),
//! **inverted** on the wire. After the register empties, reads repeat the
//! serial-in bit (the 9th / `LSb`). The fire button (bit 3) is returned directly
//! and is unaffected by the strobe.
//!
//! The in-tree `vaus-test` ROM (Damian Yerrick) documents the NES wiring as
//! `$4017 D3: Button`, `$4017 D4: Position (8 bits, MSB first)` — matching the
//! wiki layout above.
//!
//! ## Zapper light gun
//!
//! Per the `NESdev` "Zapper" page (NES variant), the device reports on its port:
//!
//! ```text
//! 7  bit  0
//! ---- ----
//! xxxT Wxxx
//!    | |
//!    | +---- Light sensed (0: detected; 1: NOT detected)  -> bit 3
//!    +------ Trigger (1: pulled/half-pulled; 0: released)  -> bit 4
//! ```
//!
//! Note the inverted light polarity: bit 3 is **0** while light is detected and
//! **1** otherwise. The light sensor stays active for roughly 19-26 scanlines
//! after seeing a bright pixel (the photodiode capacitor drains exponentially);
//! we use a simpler frame-granular model: a luminance threshold sampled at the
//! aim point once per completed frame (sufficient because games re-sample every
//! frame). The Zapper has no shift register — its byte is read in parallel and
//! is independent of the strobe.
//!
//! ## Vs. System light gun (v3.8.4)
//!
//! The same gun, wired otherwise ([`ZapperState::new_vs`]). The two lines the NES
//! variant answers on carry DIP switches in the cabinet, so there the gun's signals
//! go to inputs of the right stick's shift register, on `$4016`. After a strobe the
//! eight reads give (nesdev "Zapper", section "Vs. System"; Nocash's Everynes,
//! "VS System Lightguns", says the same):
//!
//! ```text
//! read   1  2  3  4  5  6  7      8
//!        0  0  0  0  1  0  light  trigger
//! ```
//!
//! - Read 5, the stick's Up, is 1 as long as the gun's cable is whole. Everynes: a
//!   game sounds an alarm when it is 0.
//! - Light is **1** when the gun sees some, the inverse of the NES variant, whose
//!   wiring has a transistor more. The trigger is 1 when pulled.
//! - The register takes its inputs while the strobe is high, so the light is what the
//!   gun saw at the end of the strobe, not at the seventh read. A game that waits for
//!   the light strobes again and again.
//! - Neither page says what follows the eighth read. It is 1, as with the pads
//!   (`BestEffort`).

use crate::controller::{Buttons, Controller};

/// The Arkanoid "Vaus" paddle overlay state.
///
/// Models the NES 7-pin variant on `$4017`: an 8-bit potentiometer value
/// shifted out MSb-first (inverted on the wire) on bit 4, plus a fire button
/// on bit 3.
#[derive(Clone, Copy, Debug)]
pub struct VausState {
    /// The raw (pre-inversion) 8-bit potentiometer position. `$00` is the far
    /// left, `$FF` the far right (per the wiki, turning right increases the
    /// value).
    pub(crate) position: u8,
    /// Whether the fire button is currently held.
    pub(crate) fire: bool,
    /// 8-bit shift register, MSb-first readout. Reloaded from `position` on the
    /// strobe falling edge (conversion latch). The serial-in bit (repeated
    /// after the register empties) is the current `LSb`.
    pub(crate) shift: u8,
    /// Last strobe level written (bit 0 of `$4016`).
    pub(crate) strobe: bool,
}

impl Default for VausState {
    fn default() -> Self {
        Self::new()
    }
}

impl VausState {
    /// New paddle centered, button released.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            position: 0x80,
            fire: false,
            shift: 0x80,
            strobe: false,
        }
    }

    /// Update the live paddle position + fire state. Takes effect on the next
    /// conversion (strobe falling edge), matching the standard controller's
    /// latch-on-strobe semantics.
    pub const fn set(&mut self, position: u8, fire: bool) {
        self.position = position;
        self.fire = fire;
        if self.strobe {
            self.shift = position;
        }
    }

    /// Handle a `$4016` strobe write. On the rising edge the conversion latches
    /// the current position into the shift register (we model the conversion as
    /// instantaneous, which is the standard fixed-position emulation choice).
    pub const fn write_strobe(&mut self, value: u8) {
        let new_strobe = value & 1 != 0;
        if new_strobe {
            self.shift = self.position;
        }
        self.strobe = new_strobe;
    }

    /// Read the device byte for a `$4017` access, advancing the shift register.
    /// Returns the full 8-bit value already positioned on bits 3 (fire) and 4
    /// (knob data); the caller ORs in the open-bus upper bits.
    ///
    /// Bit 4 carries the **inverted** `MSb` of the shift register (knob data is
    /// inverted on the wire per the wiki). Bit 3 carries the fire button (1 =
    /// pressed). All other bits are 0.
    pub const fn read(&mut self) -> u8 {
        // Knob data bit: MSb of the shift register, inverted on the wire.
        let data_bit = (self.shift >> 7) & 1;
        let wire_data = data_bit ^ 1;
        // Shift left, feeding the LSb back into the serial-in position so that
        // post-empty reads repeat the 9th (serial-in) bit per the wiki.
        let serial_in = self.shift & 1;
        self.shift = (self.shift << 1) | serial_in;
        let fire = self.fire as u8;
        (wire_data << 4) | (fire << 3)
    }

    /// Side-effect-free sample of the next device byte (debugger peek).
    #[must_use]
    pub const fn peek(&self) -> u8 {
        let data_bit = (self.shift >> 7) & 1;
        let wire_data = data_bit ^ 1;
        let fire = self.fire as u8;
        (wire_data << 4) | (fire << 3)
    }

    /// Reconstruct from save-state parts.
    #[must_use]
    pub const fn from_parts(position: u8, fire: bool, shift: u8, strobe: bool) -> Self {
        Self {
            position,
            fire,
            shift,
            strobe,
        }
    }

    /// Raw potentiometer position (save-state).
    #[must_use]
    pub const fn position_raw(&self) -> u8 {
        self.position
    }
    /// Raw fire state (save-state).
    #[must_use]
    pub const fn fire_raw(&self) -> bool {
        self.fire
    }
    /// Raw shift register (save-state).
    #[must_use]
    pub const fn shift_raw(&self) -> u8 {
        self.shift
    }
    /// Raw strobe state (save-state).
    #[must_use]
    pub const fn strobe_raw(&self) -> bool {
        self.strobe
    }
}

/// The NES Zapper light-gun overlay state.
///
/// Models the NES variant: bit 3 = light sensed (0 detected / 1 not), bit 4 =
/// trigger (1 pulled). Light detection samples the PPU framebuffer luminance at
/// the aim point once per frame (a frame-granular model — see `light_seen`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ZapperState {
    /// Aim point X (0..256), screen pixel. Out-of-range = aimed off-screen.
    pub(crate) x: u16,
    /// Aim point Y (0..240), screen scanline. Out-of-range = aimed off-screen.
    pub(crate) y: u16,
    /// Whether the trigger is currently pulled.
    pub(crate) trigger: bool,
    /// Whether the photodiode currently sees light. Set by [`Self::sample_light`]
    /// each frame from the framebuffer luminance at the aim point; while `true`,
    /// bit 3 reads 0 (light detected), else bit 3 reads 1 (no light). This is a
    /// frame-granular model: games re-sample every frame, so per-frame
    /// resolution is sufficient (the wiki's ~19-26-scanline photodiode hold
    /// matters only for sub-frame timing tricks, which the supported games do
    /// not require).
    pub(crate) light_seen: bool,
    /// `Some` for the Vs. System's gun: the shift register its signals go through.
    pub(crate) vs: Option<Controller>,
}

/// Luminance threshold (0..255, Rec.601-ish) above which a sampled framebuffer
/// pixel counts as "bright enough" to trigger the photodiode.
pub(crate) const ZAPPER_LUMA_THRESHOLD: u16 = 0x80;

/// Photodiode **aperture radius** in pixels (v2.2.0 "Capstone" light-timing
/// hardening). The real Zapper's lens focuses light from a small solid angle
/// onto the photodiode, so the sensor integrates a *region* of the CRT phosphor,
/// not a single dot. Sampling a `(2r+1) x (2r+1)` window around the aim point
/// (rather than one pixel) hardens detection against sub-pixel aim error and
/// single-pixel dropouts in the PPU output — matching how the hardware responds
/// to the bright target the game flashes. Radius 1 = a 3x3 aperture.
pub(crate) const ZAPPER_APERTURE_RADIUS: i32 = 1;

/// Minimum number of bright pixels within the aperture required to assert
/// "light detected". Requiring more than one rejects a lone stray-bright pixel
/// (PPU edge artefact) as a false positive while still firing on the target
/// flash, which lights the whole aperture. Calibrated for the 3x3 aperture.
pub(crate) const ZAPPER_APERTURE_MIN_BRIGHT: u32 = 2;

/// Photodiode hold, in scanlines (A3, v2.2.3 — used only by the opt-in
/// temporal model).
///
/// The Zapper's photodiode charges when the CRT beam paints a bright pixel in
/// its field of view, then drains exponentially: `NESdev` "Zapper" puts the
/// resulting light-sense window at roughly **19-26 scanlines**. 22 is the
/// midpoint, and the span is wide enough that no supported title distinguishes
/// values inside it.
pub(crate) const ZAPPER_LIGHT_HOLD_SCANLINES: u16 = 22;

/// The pixels of an RGBA8 framebuffer, for the light gun.
fn pixels_of(framebuffer: &[u8]) -> impl Fn(usize) -> Option<[u8; 3]> + '_ {
    let (pixels, _) = framebuffer.as_chunks::<4>();
    move |at| pixels.get(at).map(|&[r, g, b, _]| [r, g, b])
}

impl ZapperState {
    /// New zapper aimed off-screen, trigger released, no light.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            x: u16::MAX,
            y: u16::MAX,
            trigger: false,
            light_seen: false,
            vs: None,
        }
    }

    /// The Vs. System's gun, aimed off-screen, trigger released, no light. It belongs
    /// on port 0 (`$4016`); see the module documentation.
    #[must_use]
    pub const fn new_vs() -> Self {
        let mut gun = Self::new();
        gun.vs = Some(Controller::new());
        gun
    }

    /// Whether this is the Vs. System's gun, which reports in series.
    #[must_use]
    pub const fn is_vs(&self) -> bool {
        self.vs.is_some()
    }

    /// Whether a write of `value` to `$4016` has the Vs. gun's shift register take the
    /// gun's signals: the strobe is high, or falls. The write that banks a mapper 99 game
    /// is neither, and nobody needs to ask what the gun sees then.
    pub(crate) const fn takes_signals(&self, value: u8) -> bool {
        match &self.vs {
            Some(register) => register.strobe || value & 1 != 0,
            None => false,
        }
    }

    /// `$4016` was written: the Vs. gun's shift register takes the gun's signals while
    /// the strobe is high, the last time as it falls. `light` is what the gun sees now.
    /// The NES variant has no register.
    pub(crate) const fn write_strobe(&mut self, value: u8, light: bool) {
        let takes = self.takes_signals(value);
        let Some(register) = &mut self.vs else {
            return;
        };
        if takes {
            let mut inputs = Buttons::UP.bits();
            if light {
                inputs |= Buttons::LEFT.bits();
            }
            if self.trigger {
                inputs |= Buttons::RIGHT.bits();
            }
            register.set_buttons(Buttons::from_bits_retain(inputs));
        }
        register.write_strobe(value);
    }

    /// Update the live aim point + trigger state.
    pub const fn set(&mut self, x: u16, y: u16, trigger: bool) {
        self.x = x;
        self.y = y;
        self.trigger = trigger;
    }

    /// Sample the framebuffer luminance over the photodiode **aperture** around
    /// the aim point, setting `light_seen` when enough of the aperture is bright.
    /// `framebuffer` is the PPU's RGBA8 256x240 buffer. Called once per frame by
    /// the bus after the frame completes.
    ///
    /// v2.2.0 "Capstone" light-timing hardening: rather than sampling a single
    /// pixel, the sensor integrates a `(2r+1) x (2r+1)` aperture
    /// (`ZAPPER_APERTURE_RADIUS`) and asserts light only when at least
    /// `ZAPPER_APERTURE_MIN_BRIGHT` pixels cross `ZAPPER_LUMA_THRESHOLD`. This
    /// models the lens/photodiode field-of-view against the PPU's per-dot output:
    /// the bright target the game flashes lights the whole aperture (robust
    /// detection), while a black "blanked" background frame — or a lone stray
    /// bright pixel — yields no light (no false positive). The computation is a
    /// pure, deterministic function of the framebuffer + aim point, so it needs
    /// no additional save-state and preserves the determinism contract.
    ///
    /// The temporal light-sense window (the ~19-26-scanline photodiode hold) is
    /// finer than the per-frame sample resolution used here; the supported
    /// light-gun titles re-poll every frame, so frame-granular sampling of the
    /// presented framebuffer is sufficient. A full per-dot temporal integration
    /// against the beam position is a documented future refinement — see
    /// `docs/frontend.md`.
    pub fn sample_light(&mut self, framebuffer: &[u8]) {
        self.sample_light_by(pixels_of(framebuffer));
    }

    /// [`Self::sample_light`] of a screen whose pixel `at` (row by row) is `pixel(at)`.
    pub(crate) fn sample_light_by(&mut self, pixel: impl Fn(usize) -> Option<[u8; 3]>) {
        self.light_seen = Self::aperture_is_bright(pixel, self.x, self.y);
    }

    /// Shared aperture test: is the `(2r+1)x(2r+1)` photodiode field of view at
    /// `(x, y)` bright enough to charge the sensor?
    ///
    /// A3 (v2.2.3) factored this out of [`Self::sample_light`] so the
    /// frame-granular and beam-relative models cannot drift apart — the
    /// temporal model differs from the frame model ONLY in *when* it samples,
    /// never in what counts as light.
    fn aperture_is_bright(pixel: impl Fn(usize) -> Option<[u8; 3]>, x: u16, y: u16) -> bool {
        Self::aperture_is_bright_painted(pixel, x, y, None)
    }

    /// [`Self::aperture_is_bright`], restricted to rows the CRT beam has
    /// **finished painting this frame**.
    ///
    /// `painted_before` is the scanline the beam is currently on: rows at or
    /// after it are excluded, because the current row is only part-way drawn and
    /// later rows still hold the PREVIOUS frame's pixels. `None` means the whole
    /// framebuffer is current, which is true only for the end-of-frame sampler.
    ///
    /// # Why this is load-bearing
    ///
    /// A photodiode can only respond to light the phosphor has already emitted.
    /// Without this clip the beam-relative model samples stale rows and reports
    /// light on a screen that is entirely black — measured directly on *Duck
    /// Hunt*'s light-test frame, where at scanline 96 the beam was 5 dots into
    /// row 96 and the sampler read the previous frame's bright sky (`aim_luma
    /// 152` on a frame whose mean luma is 0), then did it again at scanline 97
    /// via the still-unpainted row 97 of the 3x3 aperture.
    ///
    /// That matters because *Duck Hunt* requires the gun to see **nothing** for
    /// one frame before it will accept a shot, so a false positive here discards
    /// every shot: the gun fires and nothing can ever be hit (v2.3.6).
    fn aperture_is_bright_painted(
        pixel: impl Fn(usize) -> Option<[u8; 3]>,
        x: u16,
        y: u16,
        painted_before: Option<u16>,
    ) -> bool {
        const W: i32 = 256;
        const H: i32 = 240;
        let (ax, ay) = (i32::from(x), i32::from(y));
        if ax >= W || ay >= H {
            return false; // aimed off-screen: never sees light
        }
        // Rows `>= painted_before` are not yet emitted this frame. `None` (the
        // end-of-frame sampler) admits the whole screen.
        let row_limit = painted_before.map_or(H, i32::from);
        let mut bright = 0u32;
        let r = ZAPPER_APERTURE_RADIUS;
        for dy in -r..=r {
            for dx in -r..=r {
                let (px, py) = (ax + dx, ay + dy);
                if !(0..W).contains(&px) || !(0..H).contains(&py) {
                    continue; // aperture clipped by the screen edge
                }
                if py >= row_limit {
                    continue; // the beam has not finished this row this frame
                }
                // px/py are now bounded to the screen, so the linear index is
                // non-negative and fits a usize.
                let Ok(at) = usize::try_from(py * W + px) else {
                    continue;
                };
                let Some(rgb) = pixel(at) else {
                    continue; // guard against a partial framebuffer
                };
                let [cr, cg, cb] = rgb.map(u16::from);
                // Rec.601 luma approximation (integer): (77*R + 150*G + 29*B) >> 8.
                let luma = (77 * cr + 150 * cg + 29 * cb) >> 8;
                if luma >= ZAPPER_LUMA_THRESHOLD {
                    bright += 1;
                }
            }
        }
        bright >= ZAPPER_APERTURE_MIN_BRIGHT
    }

    /// A3 (v2.2.3): does the photodiode see light **right now**, given where
    /// the CRT beam currently is?
    ///
    /// The frame-granular [`Self::sample_light`] answers "was the aim point
    /// bright in the completed frame", which is constant for the whole frame —
    /// so a game polling immediately after its flash and one polling 100
    /// scanlines later get the same answer. Real hardware does not work that
    /// way: the photodiode charges as the beam *passes* the aim point and
    /// drains over ~19-26 scanlines afterwards.
    ///
    /// This models that directly, as a pure function of
    /// `(framebuffer, aim, current scanline)`:
    ///
    /// * before the beam reaches the aim row (`scanline < y`) — dark, because
    ///   this frame has not painted it yet;
    /// * from the aim row until the hold expires — bright iff the aperture is
    ///   bright **over the rows the beam has already finished**, per
    ///   `aperture_is_bright_painted` (a plain code span, not an intra-doc link:
    ///   that item is private and `rustdoc::private_intra_doc_links` is denied);
    /// * after the hold — dark again, the capacitor having drained.
    ///
    /// Holding **no extra state** is deliberate: light is derived on demand at
    /// read time rather than latched by a per-scanline callback, so it adds no
    /// field to serialize, cannot desync a save state or a netplay rollback,
    /// and keeps the determinism contract (same framebuffer + aim + scanline
    /// always yields the same answer).
    ///
    /// # A wrong claim this used to make (v2.3.6)
    ///
    /// This doc previously ended: *"One consequence is physically right rather
    /// than a compromise: the aperture rows below the beam still hold the
    /// previous frame's pixels, which is exactly what the sensor sees, since the
    /// beam has not repainted them yet."*
    ///
    /// **That is backwards.** A photodiode responds to light the phosphor has
    /// *emitted*; a row the beam has not reached this frame is emitting nothing,
    /// and its stale framebuffer contents are an artefact of how the emulator
    /// stores pixels, not something a sensor could see. Reading those rows made
    /// the model report light on an all-black screen — measured at scanline 96,
    /// where the beam was 5 dots into row 96 and the sampler returned the
    /// previous frame's sky at luma 152 on a frame whose mean luma was 0.
    ///
    /// Because *Duck Hunt* requires the gun to see nothing for one frame before
    /// it will accept a shot, that false positive discarded every shot: the gun
    /// fired and no duck could ever be hit. The rows are now clipped, and the
    /// paragraph is kept rather than deleted because the plausible-sounding
    /// wrong reasoning is what made the defect look intentional.
    #[must_use]
    pub fn light_at_scanline(&self, framebuffer: &[u8], scanline: u16) -> bool {
        self.light_at_scanline_by(pixels_of(framebuffer), scanline)
    }

    pub(crate) fn light_at_scanline_by(
        self,
        pixel: impl Fn(usize) -> Option<[u8; 3]>,
        scanline: u16,
    ) -> bool {
        let y = self.y;
        if scanline < y {
            return false; // beam has not painted the aim row yet this frame
        }
        if scanline - y >= ZAPPER_LIGHT_HOLD_SCANLINES {
            return false; // photodiode has drained
        }
        // Only rows the beam has FINISHED this frame can have emitted light —
        // see `aperture_is_bright_painted` for what goes wrong without this.
        Self::aperture_is_bright_painted(pixel, self.x, y, Some(scanline))
    }

    /// The device byte as [`Self::read`] would return it, but using the
    /// beam-relative light state from [`Self::light_at_scanline`].
    #[must_use]
    pub fn read_at_scanline(&self, framebuffer: &[u8], scanline: u16) -> u8 {
        self.read_at_scanline_by(pixels_of(framebuffer), scanline)
    }

    /// [`Self::read_at_scanline`] of a screen given as [`Self::sample_light_by`]'s.
    pub(crate) fn read_at_scanline_by(
        self,
        pixel: impl Fn(usize) -> Option<[u8; 3]>,
        scanline: u16,
    ) -> u8 {
        let light_not_detected = u8::from(!self.light_at_scanline_by(pixel, scanline));
        let trigger = u8::from(self.trigger);
        (trigger << 4) | (light_not_detected << 3)
    }

    /// The device byte for a read taken **before the visible frame begins** —
    /// the answer when the PPU's scanline is *negative*, which no light is
    /// detectable for (the beam has painted nothing this frame yet).
    ///
    /// This is a total-conversion fallback, not a fix for a live defect. In this
    /// engine `Ppu::scanline()` is non-negative on every region — the pre-render
    /// line is 261 (NTSC) / 311 (PAL), not -1 — so the visible/vblank path
    /// through [`Self::read_at_scanline`] already yields no-light for pre-render
    /// (`prerender - y >= ZAPPER_LIGHT_HOLD_SCANLINES` for every on-screen aim),
    /// and this branch is not reached. It exists so that the caller's
    /// `u16::try_from(scanline)` has a *correct* `Err` answer — "no light yet" —
    /// rather than the row-0 fold a bare `unwrap_or(0)` would produce, should a
    /// future scanline convention (a -1 pre-render, as some emulators use) ever
    /// hand this a negative value.
    #[must_use]
    pub const fn read_before_visible(&self) -> u8 {
        let trigger = self.trigger as u8;
        (trigger << 4) | (1 << 3) // light NOT detected (bit 3 is inverted)
    }

    /// The device byte for a `$4016`/`$4017` access. Bit 3 = light (0 detected /
    /// 1 not), bit 4 = trigger (1 pulled). Independent of the strobe (the
    /// Zapper has no shift register). The caller ORs in the open-bus upper bits.
    #[must_use]
    pub const fn read(&self) -> u8 {
        let light_not_detected = (!self.light_seen) as u8;
        let trigger = self.trigger as u8;
        (trigger << 4) | (light_not_detected << 3)
    }

    /// Reconstruct from save-state parts.
    #[must_use]
    pub const fn from_parts(x: u16, y: u16, trigger: bool, light_seen: bool) -> Self {
        Self {
            x,
            y,
            trigger,
            light_seen,
            vs: None,
        }
    }

    /// Raw aim X (save-state).
    #[must_use]
    pub const fn x_raw(&self) -> u16 {
        self.x
    }
    /// Raw aim Y (save-state).
    #[must_use]
    pub const fn y_raw(&self) -> u16 {
        self.y
    }
    /// Raw trigger state (save-state).
    #[must_use]
    pub const fn trigger_raw(&self) -> bool {
        self.trigger
    }
    /// Raw light-seen state (save-state).
    #[must_use]
    pub const fn light_seen_raw(&self) -> bool {
        self.light_seen
    }
}

/// The NES Power Pad (a.k.a. Family Fun Fitness / Family Trainer mat) overlay.
///
/// A 12-button mat read on the player-2 port (`$4017`) through two 8-bit
/// parallel-in/serial-out shift registers (a pair of 4021s), strobed by the
/// standard `$4016` controller strobe. The 12 buttons are indexed 0..=11
/// (matching the mat's "1".."12" labels); the frontend decides which physical
/// keys map to which mat button (and any Side-A/Side-B row inversion).
///
/// Per the `NESdev` "Power Pad" page (and Mesen's implementation), the button
/// bits load into two registers and shift out LSb-first on bits 3 and 4 of each
/// `$4017` read:
///
/// - register L (bit 3 of the read): buttons 2, 1, 5, 9, 6, 10, 11, 7;
/// - register H (bit 4 of the read): buttons 4, 3, 12, 8, then four `1` bits.
///
/// (Button numbers are 1-based here, matching the mat labels; the code uses
/// 0-based indices.) Each read shifts both registers right and feeds `1`s in
/// from the top, so post-shift reads settle to "no button".
///
/// Provenance: derived from Mesen2 (GPL-3.0-or-later); see this file's
/// header and `docs/originality-and-provenance.md` Section 1.
#[derive(Clone, Copy, Debug, Default)]
pub struct PowerPadState {
    /// Live pressed-button mask: bit `i` (0..=11) set = mat button `i+1` held.
    pub(crate) buttons: u16,
    /// Low shift register (read out on bit 3).
    pub(crate) shift_l: u8,
    /// High shift register (read out on bit 4).
    pub(crate) shift_h: u8,
    /// Last strobe level written (bit 0 of `$4016`).
    pub(crate) strobe: bool,
}

impl PowerPadState {
    /// New mat with no buttons pressed.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buttons: 0,
            shift_l: 0,
            shift_h: 0,
            strobe: false,
        }
    }

    /// Reload both shift registers from the live button mask (the parallel
    /// latch). The bit order matches the `NESdev` / Mesen serial layout.
    ///
    /// Provenance: the derived region (Mesen2); see this file's header.
    const fn reload(&mut self) {
        // bit(i) = (buttons >> i) & 1, as u8. Inlined (no closures in const fn).
        let p = self.buttons;
        // L: buttons 2,1,5,9,6,10,11,7 (0-based 1,0,4,8,5,9,10,6).
        self.shift_l = (((p >> 1) & 1) as u8)
            | (((p & 1) as u8) << 1)
            | ((((p >> 4) & 1) as u8) << 2)
            | ((((p >> 8) & 1) as u8) << 3)
            | ((((p >> 5) & 1) as u8) << 4)
            | ((((p >> 9) & 1) as u8) << 5)
            | ((((p >> 10) & 1) as u8) << 6)
            | ((((p >> 6) & 1) as u8) << 7);
        // H: buttons 4,3,12,8 (0-based 3,2,11,7), then four 1 bits (read as H=1).
        self.shift_h = (((p >> 3) & 1) as u8)
            | ((((p >> 2) & 1) as u8) << 1)
            | ((((p >> 11) & 1) as u8) << 2)
            | ((((p >> 7) & 1) as u8) << 3)
            | 0xF0;
    }

    /// Update the live pressed-button mask (bit `i` = mat button `i+1`). While
    /// the strobe is held high the registers track the live mask (parallel
    /// load), matching the standard controller's latch-while-strobed semantics.
    pub const fn set(&mut self, buttons: u16) {
        self.buttons = buttons & 0x0FFF;
        if self.strobe {
            self.reload();
        }
    }

    /// Handle a `$4016` strobe write. While bit 0 is high the registers are
    /// (re)loaded from the live buttons; the falling edge leaves the latched
    /// snapshot to shift out.
    pub const fn write_strobe(&mut self, value: u8) {
        let new_strobe = value & 1 != 0;
        if new_strobe {
            self.reload();
        }
        self.strobe = new_strobe;
    }

    /// Read the device byte for a `$4017` access, shifting both registers.
    /// Bit 4 = the current serial-out (`LSb`) of register H, bit 3 = register L;
    /// each read then shifts both right (feeding `1`s in from the top). The
    /// caller ORs in the open-bus upper bits. While the strobe is high the
    /// registers are continuously reloaded (reads return the first button).
    pub const fn read(&mut self) -> u8 {
        if self.strobe {
            self.reload();
        }
        let out = ((self.shift_h & 1) << 4) | ((self.shift_l & 1) << 3);
        self.shift_l = (self.shift_l >> 1) | 0x80;
        self.shift_h = (self.shift_h >> 1) | 0x80;
        out
    }

    /// Side-effect-free sample of the next device byte (debugger peek).
    #[must_use]
    pub const fn peek(&self) -> u8 {
        ((self.shift_h & 1) << 4) | ((self.shift_l & 1) << 3)
    }

    /// Reconstruct from save-state parts. `buttons` is masked to the 12 mat
    /// bits, matching [`Self::set`], so a malformed save-state cannot inject
    /// out-of-range bits.
    #[must_use]
    pub const fn from_parts(buttons: u16, shift_l: u8, shift_h: u8, strobe: bool) -> Self {
        Self {
            buttons: buttons & 0x0FFF,
            shift_l,
            shift_h,
            strobe,
        }
    }

    /// Raw live button mask (save-state).
    #[must_use]
    pub const fn buttons_raw(&self) -> u16 {
        self.buttons
    }
    /// Raw low shift register (save-state).
    #[must_use]
    pub const fn shift_l_raw(&self) -> u8 {
        self.shift_l
    }
    /// Raw high shift register (save-state).
    #[must_use]
    pub const fn shift_h_raw(&self) -> u8 {
        self.shift_h
    }
    /// Raw strobe state (save-state).
    #[must_use]
    pub const fn strobe_raw(&self) -> bool {
        self.strobe
    }
}

/// The (Hyperkin / Nintendo) mouse overlay state — the SNES-style serial mouse
/// as wired to an NES `$4016`/`$4017` port (D0 serial-out).
///
/// Per the `NESdev` "Mouse" page (the SNES mouse, the canonical serial mouse
/// reused on the NES), a strobe latches a fixed-format 32-bit report that is
/// then shifted out **MSb-first on D0** (one bit per port read):
///
/// ```text
/// bits 31..28 : signature 0b0001 (device id nibble)
/// bits 27..26 : 00
/// bits 25..24 : sensitivity (00 low / 01 medium / 10 high; cycled by pressing
///               both buttons on real hardware — we expose it as a field)
/// bit  23     : left button  (1 = pressed)
/// bit  22     : right button (1 = pressed)
/// bits 21..16 : 0
/// bits 15..8  : Y movement — bit 15 = direction sign (1 = up/-), bits 14..8 =
///               magnitude (0..127); 0 when not moving
/// bits  7..0  : X movement — bit  7 = direction sign (1 = left/-), bits  6..0 =
///               magnitude (0..127); 0 when not moving
/// ```
///
/// After the 32 real bits are shifted out, further reads return `1` (the open
/// serial line idles high), matching the standard controller's post-sequence
/// behavior. Like the standard controller, while the strobe is held high the
/// report is continuously re-latched, so reads return the first (signature) bit.
#[derive(Clone, Copy, Debug, Default)]
pub struct SnesMouseState {
    /// Live delta-X this frame (signed; clamped into +/-127 on latch).
    pub(crate) dx: i16,
    /// Live delta-Y this frame (signed; clamped into +/-127 on latch).
    pub(crate) dy: i16,
    /// Left button held.
    pub(crate) left: bool,
    /// Right button held.
    pub(crate) right: bool,
    /// Sensitivity (0 low / 1 medium / 2 high). Reported in the latched word.
    pub(crate) sensitivity: u8,
    /// 32-bit shift register, MSb-first readout. Reloaded from the live state on
    /// the strobe (the parallel latch).
    pub(crate) shift: u32,
    /// Count of real bits shifted out (0..=32); beyond 32, reads idle high (`1`).
    pub(crate) read_count: u8,
    /// Last strobe level written (bit 0 of `$4016`).
    pub(crate) strobe: bool,
}

impl SnesMouseState {
    /// New mouse at rest (no movement, buttons up, low sensitivity).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            dx: 0,
            dy: 0,
            left: false,
            right: false,
            sensitivity: 0,
            shift: 0,
            read_count: 0,
            strobe: false,
        }
    }

    /// Encode one axis into the 8-bit serial field: bit 7 = direction sign
    /// (1 = negative), bits 6..0 = magnitude clamped to 0..=127.
    const fn enc_axis(v: i16) -> u32 {
        // `v.unsigned_abs()` avoids the `-i16::MIN` overflow panic that `-v`
        // would hit for `v == i16::MIN` (32768 is unrepresentable as `i16`).
        let mag = v.unsigned_abs() as u32;
        let mag = if mag > 127 { 127 } else { mag };
        let sign = if v < 0 { 1u32 } else { 0 };
        (sign << 7) | mag
    }

    /// Encode the current live state into the 32-bit report word (MSb-first
    /// serial order; bit 31 is shifted out first).
    const fn encode(&self) -> u32 {
        let dx = Self::enc_axis(self.dx);
        let dy = Self::enc_axis(self.dy);
        let sig = 0b0001u32 << 28;
        let sens = ((self.sensitivity & 0b11) as u32) << 24;
        let left = (self.left as u32) << 23;
        let right = (self.right as u32) << 22;
        sig | sens | left | right | (dy << 8) | dx
    }

    /// Update the live movement + button + sensitivity state. Takes effect on
    /// the next latch (strobe), matching the standard controller semantics.
    pub const fn set(&mut self, dx: i16, dy: i16, left: bool, right: bool, sensitivity: u8) {
        self.dx = dx;
        self.dy = dy;
        self.left = left;
        self.right = right;
        self.sensitivity = sensitivity & 0b11;
        if self.strobe {
            self.shift = self.encode();
            self.read_count = 0;
        }
    }

    /// Handle a `$4016` strobe write. On a high level the 32-bit report is
    /// (re)latched from the live state; the read counter resets.
    pub const fn write_strobe(&mut self, value: u8) {
        let new_strobe = value & 1 != 0;
        if new_strobe {
            self.shift = self.encode();
            self.read_count = 0;
        }
        self.strobe = new_strobe;
    }

    /// Read the device byte for a port access, shifting out one MSb-first bit on
    /// D0. After 32 bits the line idles high (`1` on D0). While the strobe is
    /// held high the report is continuously re-latched (reads return bit 31).
    /// The caller ORs in the open-bus upper bits.
    pub const fn read(&mut self) -> u8 {
        if self.strobe {
            self.shift = self.encode();
            self.read_count = 0;
        }
        if self.read_count >= 32 {
            return 1; // serial line idles high after the report
        }
        let bit = (self.shift >> 31) & 1;
        self.shift <<= 1;
        self.read_count += 1;
        bit as u8
    }

    /// Side-effect-free sample of the next D0 bit (debugger peek).
    #[must_use]
    pub const fn peek(&self) -> u8 {
        if self.read_count >= 32 {
            return 1;
        }
        ((self.shift >> 31) & 1) as u8
    }

    /// Reconstruct from save-state parts.
    #[must_use]
    #[allow(clippy::too_many_arguments)] // one arg per persisted field
    pub const fn from_parts(
        dx: i16,
        dy: i16,
        left: bool,
        right: bool,
        sensitivity: u8,
        shift: u32,
        read_count: u8,
        strobe: bool,
    ) -> Self {
        Self {
            dx,
            dy,
            left,
            right,
            sensitivity: sensitivity & 0b11,
            shift,
            read_count,
            strobe,
        }
    }

    /// Raw delta-X (save-state).
    #[must_use]
    pub const fn dx_raw(&self) -> i16 {
        self.dx
    }
    /// Raw delta-Y (save-state).
    #[must_use]
    pub const fn dy_raw(&self) -> i16 {
        self.dy
    }
    /// Raw left button (save-state).
    #[must_use]
    pub const fn left_raw(&self) -> bool {
        self.left
    }
    /// Raw right button (save-state).
    #[must_use]
    pub const fn right_raw(&self) -> bool {
        self.right
    }
    /// Raw sensitivity (save-state).
    #[must_use]
    pub const fn sensitivity_raw(&self) -> u8 {
        self.sensitivity
    }
    /// Raw shift register (save-state).
    #[must_use]
    pub const fn shift_raw(&self) -> u32 {
        self.shift
    }
    /// Raw read counter (save-state).
    #[must_use]
    pub const fn read_count_raw(&self) -> u8 {
        self.read_count
    }
    /// Raw strobe state (save-state).
    #[must_use]
    pub const fn strobe_raw(&self) -> bool {
        self.strobe
    }
}

/// Number of physical keys on the Famicom Family BASIC keyboard matrix
/// (`9 rows x 8 columns / 2` halves; 72 keys, with a handful of unused matrix
/// positions reported as `1` / not-pressed).
pub const FAMILY_KEYBOARD_KEYS: usize = 72;

/// Number of key rows in the Family BASIC keyboard matrix.
const FAMILY_KEYBOARD_ROWS: usize = 9;

/// The keyless tenth row the row counter reaches after the last key row
/// (v3.7.4: the wiki's "keyless 10th row"; incrementing past it wraps to 0).
const FAMILY_KEYBOARD_KEYLESS_ROW: u8 = 9;

/// The Famicom **Family BASIC keyboard** overlay state.
///
/// Per the `NESdev` "Family BASIC Keyboard" page, the keyboard is a `9 x 8`
/// switch matrix scanned by a CD4017 decade counter and read through the
/// expansion port on `$4017`. The protocol (v3.7.4: rewritten to the page's
/// `xxxx xKCR` layout; until then bit 0 was taken for the column and bit 1 for
/// a rising-edge clock, which Family BASIC's own scan could not drive):
///
/// - **`$4016` write** — bit 0 (R) resets the counter to the first row; bit 1
///   (C) selects the column half (0 = low four keys, 1 = high four), and a
///   high-to-low change of C advances to the next row; bit 2 (K) enables the
///   matrix. After the nine key rows the counter reaches a keyless tenth row,
///   and advancing from it wraps to the first.
/// - **`$4017` read** — bits 4..1 carry the four key switches of the selected
///   (row, column half), **active-low** (0 = held). With the matrix disabled
///   every switch reads 0; the keyless row reads all 1s (nothing held). *Lode
///   Runner* detects the keyboard on exactly those two facts.
///
/// We model the live pressed state as a 72-bit key bitmap (`[u8; 9]`, one byte
/// per row: low nibble = column-half 0, high nibble = column-half 1) and the
/// row counter + column select per the write protocol. Determinism holds: it is
/// a pure function of the writes + the live key bitmap.
#[derive(Clone, Copy, Debug)]
pub struct FamilyKeyboardState {
    /// Per-row key bitmap. `keys[row]` bits 0..=3 = column-half 0 keys, bits
    /// 4..=7 = column-half 1 keys. A set bit = that key is held.
    pub(crate) keys: [u8; FAMILY_KEYBOARD_ROWS],
    /// Current matrix row: 0..=8 are the key rows, 9 the keyless row.
    pub(crate) row: u8,
    /// Column-half select, C (bit 1 of the last `$4016` write): 0 = low
    /// nibble, 1 = high nibble. Its high-to-low change advances the row.
    pub(crate) column: bool,
    /// Whether the matrix is enabled (bit 2 of the last `$4016` write). When
    /// disabled, `$4017` reads return `0` on all four key lines.
    pub(crate) enabled: bool,
    /// The reset line, R (bit 0 of the last `$4016` write). Held only for the
    /// save state; the reset acts on each write that sets it.
    pub(crate) clock: bool,
}

impl Default for FamilyKeyboardState {
    fn default() -> Self {
        Self::new()
    }
}

impl FamilyKeyboardState {
    /// New keyboard with no keys held, matrix reset + disabled.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            keys: [0; FAMILY_KEYBOARD_ROWS],
            row: 0,
            column: false,
            enabled: false,
            clock: false,
        }
    }

    /// Set the full pressed-key bitmap (one byte per matrix row; low nibble =
    /// column-half 0, high nibble = column-half 1). The frontend builds this
    /// from host keys via its key map.
    pub const fn set_keys(&mut self, keys: [u8; FAMILY_KEYBOARD_ROWS]) {
        self.keys = keys;
    }

    /// Set one key by linear index (0..72) — `index = row * 8 + bit`, matching
    /// the matrix layout (`bit` 0..=3 = column-half 0, 4..=7 = column-half 1).
    /// Out-of-range indices are ignored.
    pub const fn set_key(&mut self, index: usize, pressed: bool) {
        if index >= FAMILY_KEYBOARD_KEYS {
            return;
        }
        let row = index / 8;
        #[allow(clippy::cast_possible_truncation)] // index % 8 is always 0..=7
        let bit = (index % 8) as u8;
        if pressed {
            self.keys[row] |= 1 << bit;
        } else {
            self.keys[row] &= !(1 << bit);
        }
    }

    /// Handle a `$4016` write: R (bit 0) resets the row counter, a
    /// high-to-low change of C (bit 1) advances it (the keyless row wraps to
    /// the first), C selects the column half, and K (bit 2) enables the
    /// matrix. Family BASIC's scan is `$05`, then `$04` / `$06` per row.
    pub const fn write_strobe(&mut self, value: u8) {
        let reset = value & 0x01 != 0;
        let column = value & 0x02 != 0;
        let enabled = value & 0x04 != 0;
        if reset {
            self.row = 0;
        } else if self.column && !column {
            self.row = if self.row >= FAMILY_KEYBOARD_KEYLESS_ROW {
                0
            } else {
                self.row + 1
            };
        }
        self.column = column;
        self.enabled = enabled;
        self.clock = reset;
    }

    /// Read the device byte for a `$4017` access. The four selected key switches
    /// are returned on bits 4..1, **active-low** (0 = pressed). With the matrix
    /// disabled all four read `0`; the keyless row reads all `1`. The caller
    /// ORs in the open-bus upper bits.
    #[must_use]
    pub const fn read(&self) -> u8 {
        if !self.enabled {
            // Disabled matrix: every line sits at 5 V, read back as 0.
            return 0;
        }
        if self.row as usize >= FAMILY_KEYBOARD_ROWS {
            // The keyless tenth row: nothing held.
            return 0b0001_1110;
        }
        let row = self.row as usize;
        let byte = self.keys[row];
        let nibble = if self.column {
            (byte >> 4) & 0x0F
        } else {
            byte & 0x0F
        };
        // Active-low: pressed key (1 in our bitmap) reads 0 on the wire.
        let wire = (!nibble) & 0x0F;
        wire << 1
    }

    /// Side-effect-free sample of the device byte (debugger peek) — identical to
    /// [`Self::read`] (the keyboard read has no side effects).
    #[must_use]
    pub const fn peek(&self) -> u8 {
        self.read()
    }

    /// Reconstruct from save-state parts.
    #[must_use]
    pub const fn from_parts(
        keys: [u8; FAMILY_KEYBOARD_ROWS],
        row: u8,
        column: bool,
        enabled: bool,
        clock: bool,
    ) -> Self {
        // Clamp the restored row to the counter's range (the key rows plus
        // the keyless row): a corrupt/malicious save-state must not drive a
        // row the live `write_strobe` path cannot reach.
        let row = if row > FAMILY_KEYBOARD_KEYLESS_ROW {
            FAMILY_KEYBOARD_KEYLESS_ROW
        } else {
            row
        };
        Self {
            keys,
            row,
            column,
            enabled,
            clock,
        }
    }

    /// Raw per-row key bitmap (save-state).
    #[must_use]
    pub const fn keys_raw(&self) -> [u8; FAMILY_KEYBOARD_ROWS] {
        self.keys
    }
    /// Raw row counter (save-state).
    #[must_use]
    pub const fn row_raw(&self) -> u8 {
        self.row
    }
    /// Raw column select (save-state).
    #[must_use]
    pub const fn column_raw(&self) -> bool {
        self.column
    }
    /// Raw matrix-enable (save-state).
    #[must_use]
    pub const fn enabled_raw(&self) -> bool {
        self.enabled
    }
    /// Raw clock level (save-state).
    #[must_use]
    pub const fn clock_raw(&self) -> bool {
        self.clock
    }
}

/// The **Konami Hyper Shot** overlay state (v1.3.0 Workstream F1).
///
/// A simple 4-button expansion controller (two players, each with a Run and a
/// Jump button) used by _Hyper Olympic_ / _Hyper Sports_. Per the `NESdev`
/// "Konami Hyper Shot" page it is read in **parallel** on `$4017` (no shift
/// register), with `$4016` writes selecting which player's buttons are
/// enabled:
///
/// ```text
/// $4016 write:               $4017 read:
/// 7  bit  0                  7  bit  0
/// ---- ----                  ---- ----
/// xxxx xEFx                  xxxD CBAx
///       ||                      | |||
///       |+- 0 = enable P1          | ||+-- P1 Run
///       +-- 0 = enable P2          | |+--- P1 Jump
///                                  | +---- P2 Run
///                                  +------ P2 Jump
/// ```
///
/// The Jump/Run bits for a player read `0` while that player's enable bit
/// ($4016 bit 1 for P1, bit 2 for P2) is **set** (i.e. disabled). Determinism
/// holds: the read is a pure function of the live button mask + the last write.
#[derive(Clone, Copy, Debug, Default)]
pub struct KonamiHyperShotState {
    /// Live button mask: bit 0 = P1 Run, bit 1 = P1 Jump, bit 2 = P2 Run,
    /// bit 3 = P2 Jump.
    pub(crate) buttons: u8,
    /// `true` if P1's buttons are enabled (`$4016` bit 1 == 0).
    pub(crate) p1_enabled: bool,
    /// `true` if P2's buttons are enabled (`$4016` bit 2 == 0).
    pub(crate) p2_enabled: bool,
}

impl KonamiHyperShotState {
    /// New controller with no buttons held and both players enabled (the
    /// power-on `$4016` write has not happened yet; enable is active-low, so the
    /// quiescent state matches a write of 0).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buttons: 0,
            p1_enabled: true,
            p2_enabled: true,
        }
    }

    /// Set the live 4-button mask (bit 0 = P1 Run, 1 = P1 Jump, 2 = P2 Run,
    /// 3 = P2 Jump). Bits above 3 are ignored.
    pub const fn set(&mut self, buttons: u8) {
        self.buttons = buttons & 0x0F;
    }

    /// Handle a `$4016` write: bit 1 = 0 enables P1, bit 2 = 0 enables P2
    /// (active-low).
    pub const fn write_strobe(&mut self, value: u8) {
        self.p1_enabled = value & 0x02 == 0;
        self.p2_enabled = value & 0x04 == 0;
    }

    /// Read the device byte for a `$4017` access. Bit 1 = P1 Run, bit 2 = P1
    /// Jump, bit 3 = P2 Run, bit 4 = P2 Jump; a player's bits read `0` while
    /// disabled. The caller ORs in the open-bus upper bits.
    #[must_use]
    pub const fn read(&self) -> u8 {
        let p1_run = (self.buttons & 0x01 != 0) && self.p1_enabled;
        let p1_jump = (self.buttons & 0x02 != 0) && self.p1_enabled;
        let p2_run = (self.buttons & 0x04 != 0) && self.p2_enabled;
        let p2_jump = (self.buttons & 0x08 != 0) && self.p2_enabled;
        ((p1_run as u8) << 1)
            | ((p1_jump as u8) << 2)
            | ((p2_run as u8) << 3)
            | ((p2_jump as u8) << 4)
    }

    /// Side-effect-free sample (debugger peek) — identical to [`Self::read`].
    #[must_use]
    pub const fn peek(&self) -> u8 {
        self.read()
    }

    /// Reconstruct from save-state parts.
    #[must_use]
    pub const fn from_parts(buttons: u8, p1_enabled: bool, p2_enabled: bool) -> Self {
        Self {
            buttons: buttons & 0x0F,
            p1_enabled,
            p2_enabled,
        }
    }

    /// Raw button mask (save-state).
    #[must_use]
    pub const fn buttons_raw(&self) -> u8 {
        self.buttons
    }
    /// Raw P1-enable (save-state).
    #[must_use]
    pub const fn p1_enabled_raw(&self) -> bool {
        self.p1_enabled
    }
    /// Raw P2-enable (save-state).
    #[must_use]
    pub const fn p2_enabled_raw(&self) -> bool {
        self.p2_enabled
    }
}

/// The **Bandai Hyper Shot** (Exciting Boxing punching bag) overlay state
/// (v1.3.0 Workstream F1).
///
/// The punching bag has 8 sensors read on `$4017`, multiplexed by `$4016`
/// bit 1 (the "A" select) into two groups of four returned on bits 4..1. Per
/// the `NESdev` "Exciting Boxing Punching Bag" page:
///
/// ```text
/// $4016 write:               $4017 read:
/// 7  bit  0                  7  bit  0
/// ---- ----                  ---- ----
/// xxxx xxAx                  xxxE DCBx
///        |                      | |||
///        +- select group        | ||+-- Left Hook (A=0) / Left Jab  (A=1)
///                               | |+--- Move Right (A=0) / Body      (A=1)
///                               | +---- Move Left (A=0) / Right Jab  (A=1)
///                               +------ Right Hook (A=0) / Straight   (A=1)
/// ```
///
/// We model the 8 sensors as a live bitmask and the `A` select from the last
/// `$4016` write; the read is a pure function of both (deterministic).
#[derive(Clone, Copy, Debug, Default)]
pub struct BandaiHyperShotState {
    /// Live sensor mask. Group A=0 (bits 0..=3): Left Hook, Move Right, Move
    /// Left, Right Hook. Group A=1 (bits 4..=7): Left Jab, Body, Right Jab,
    /// Straight. A set bit = that sensor is active.
    pub(crate) sensors: u8,
    /// The `A` select latched from the last `$4016` write (bit 1). `false`
    /// selects the A=0 group (bits 0..=3), `true` the A=1 group (bits 4..=7).
    pub(crate) select: bool,
}

impl BandaiHyperShotState {
    /// New punching bag with no sensor active, group A=0 selected.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            sensors: 0,
            select: false,
        }
    }

    /// Set the live 8-sensor mask. Bits 0..=3 are the A=0 group (Left Hook,
    /// Move Right, Move Left, Right Hook); bits 4..=7 are the A=1 group (Left
    /// Jab, Body, Right Jab, Straight).
    pub const fn set(&mut self, sensors: u8) {
        self.sensors = sensors;
    }

    /// Handle a `$4016` write: bit 1 (`A`) selects which sensor group is
    /// returned on the next reads.
    pub const fn write_strobe(&mut self, value: u8) {
        self.select = value & 0x02 != 0;
    }

    /// Read the device byte for a `$4017` access. The selected group's four
    /// sensors appear on bits 4..1. The caller ORs in the open-bus upper bits.
    #[must_use]
    pub const fn read(&self) -> u8 {
        let nibble = if self.select {
            (self.sensors >> 4) & 0x0F
        } else {
            self.sensors & 0x0F
        };
        nibble << 1
    }

    /// Side-effect-free sample (debugger peek) — identical to [`Self::read`].
    #[must_use]
    pub const fn peek(&self) -> u8 {
        self.read()
    }

    /// Reconstruct from save-state parts.
    #[must_use]
    pub const fn from_parts(sensors: u8, select: bool) -> Self {
        Self { sensors, select }
    }

    /// Raw sensor mask (save-state).
    #[must_use]
    pub const fn sensors_raw(&self) -> u8 {
        self.sensors
    }
    /// Raw `A`-select (save-state).
    #[must_use]
    pub const fn select_raw(&self) -> bool {
        self.select
    }
}

/// A 24-bit serial report clocked out one bit per read, the shape the Hori
/// Track and the Famicom Network Controller share (v3.7.4, IN-2 / IN-4).
///
/// Written from the `NESdev` "Hori Track" and "Famicom Network Controller"
/// pages alone. Both devices behave like a standard controller stretched to
/// 24 bits: while the strobe (`$4016` bit 0) is high the report is reloaded
/// continuously and every read returns its first bit; the falling edge
/// latches it; each read then returns the next bit, and reads after the 24th
/// return 1 (the Network Controller page says so; for the Hori Track it is
/// the same assumption, recorded as `BestEffort` in `docs/input-devices.md`).
///
/// `report` holds the bits in READ order: bit 0 is the first bit read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Serial24 {
    /// The latched report still to be shifted out (bit 0 next).
    shift: u32,
    /// Reads served since the latch, saturating at 24.
    count: u8,
    /// Last strobe level (`$4016` bit 0).
    strobe: bool,
}

/// Number of report bits in a [`Serial24`] report.
const SERIAL24_BITS: u8 = 24;

impl Serial24 {
    /// Handle a `$4016` write against the current `report`.
    const fn write_strobe(&mut self, value: u8, report: u32) {
        let strobe = value & 0x01 != 0;
        if strobe || self.strobe {
            // High, or the falling edge: (re)load the report.
            self.shift = report;
            self.count = 0;
        }
        self.strobe = strobe;
    }

    /// The bit the next read returns, without shifting.
    const fn peek(self, report: u32) -> u8 {
        if self.strobe {
            (report & 1) as u8
        } else if self.count >= SERIAL24_BITS {
            1
        } else {
            (self.shift & 1) as u8
        }
    }

    /// Return the next bit and shift (no shift while the strobe is high).
    const fn read(&mut self, report: u32) -> u8 {
        let bit = self.peek(report);
        if !self.strobe && self.count < SERIAL24_BITS {
            self.shift >>= 1;
            self.count += 1;
        }
        bit
    }
}

/// Lowest value a Hori Track axis can report (signed 4-bit).
pub const HORI_TRACK_AXIS_MIN: i8 = -8;
/// Highest value a Hori Track axis can report (signed 4-bit).
pub const HORI_TRACK_AXIS_MAX: i8 = 7;
/// The Hori Track's two ID bits (report byte 3, bits 5-4).
///
/// The wiki says only "1 or 2 depending on version"; 1 is a `BestEffort` pick,
/// recorded in `docs/input-devices.md`.
pub const HORI_TRACK_ID: u8 = 1;

/// The **Hori Track** trackball (v3.7.4, IN-2; NES 2.0 expansion device
/// `$50`).
///
/// `BestEffort`, from the `NESdev` "Hori Track" page and the "Input devices"
/// expansion-port table (strobe on OUT0, report on `$4017` D1). The report is
/// three bytes:
///
/// ```text
/// byte 1: the embedded standard controller, A first (LSB first)
/// byte 2, MSB first: 7654 3210
///                    |||| ++++- axis 2, signed 4 bit, XOR $F
///                    ++++------ axis 1, signed 4 bit, XOR $F
/// byte 3, MSB first: 7654 3210
///                    |||| ++++- unknown (reported as 0)
///                    ||++------ ID bits (HORI_TRACK_ID)
///                    |+-------- speed switch (0: Hi, 1: Lo)
///                    +--------- rotation mode switch (0: R, 1: L)
/// ```
///
/// The speed switch scales the axis values inside the device, so the host
/// supplies the axes as the console should see them; the switch is only
/// reported. The device shares `$4017` with the standard player-2 pad (its
/// bit is D1, the pad's is D0), see [`InputDevice::shares_port`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoriTrackState {
    /// Embedded pad, in [`crate::Buttons`] bit order (bit 0 = A ... bit 7 =
    /// Right), 1 = pressed.
    pub(crate) buttons: u8,
    /// Axis 1, `HORI_TRACK_AXIS_MIN..=HORI_TRACK_AXIS_MAX`.
    pub(crate) axis1: i8,
    /// Axis 2, same range.
    pub(crate) axis2: i8,
    /// Speed switch at Lo.
    pub(crate) speed_lo: bool,
    /// Rotation mode switch at L.
    pub(crate) rotation_l: bool,
    serial: Serial24,
}

impl HoriTrackState {
    /// A centred trackball, no buttons, both switches at their 0 position.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buttons: 0,
            axis1: 0,
            axis2: 0,
            speed_lo: false,
            rotation_l: false,
            serial: Serial24 {
                shift: 0,
                count: 0,
                strobe: false,
            },
        }
    }

    /// Set the host-driven fields. The axes are clamped to the signed 4-bit
    /// range the report can carry.
    pub const fn set(
        &mut self,
        buttons: u8,
        axis1: i8,
        axis2: i8,
        speed_lo: bool,
        rotation_l: bool,
    ) {
        self.buttons = buttons;
        self.axis1 = clamp_axis(axis1);
        self.axis2 = clamp_axis(axis2);
        self.speed_lo = speed_lo;
        self.rotation_l = rotation_l;
    }

    /// The 24-bit report in read order (bit 0 = first bit read).
    #[must_use]
    pub const fn report(&self) -> u32 {
        #[allow(clippy::cast_sign_loss)] // two's-complement nibble, by design
        let a1 = ((self.axis1 as u8) & 0x0F) ^ 0x0F;
        #[allow(clippy::cast_sign_loss)]
        let a2 = ((self.axis2 as u8) & 0x0F) ^ 0x0F;
        let byte2 = (a1 << 4) | a2;
        let byte3 = ((self.rotation_l as u8) << 7)
            | ((self.speed_lo as u8) << 6)
            | ((HORI_TRACK_ID & 0b11) << 4);
        // Bytes 2 and 3 go out MSB first, so they enter the read-order word
        // bit-reversed.
        (self.buttons as u32)
            | ((byte2.reverse_bits() as u32) << 8)
            | ((byte3.reverse_bits() as u32) << 16)
    }

    /// Handle a `$4016` write (bit 0 = strobe).
    pub const fn write_strobe(&mut self, value: u8) {
        let report = self.report();
        self.serial.write_strobe(value, report);
    }

    /// Read the device byte for a `$4017` access: the next report bit on D1.
    pub const fn read(&mut self) -> u8 {
        let report = self.report();
        self.serial.read(report) << 1
    }

    /// Side-effect-free sample (debugger peek).
    #[must_use]
    pub const fn peek(&self) -> u8 {
        self.serial.peek(self.report()) << 1
    }

    /// Reconstruct from save-state parts (the axes are clamped, the read
    /// count saturates at 24, so a corrupt state cannot drive an impossible
    /// report).
    #[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
    #[must_use]
    pub const fn from_parts(
        buttons: u8,
        axis1: i8,
        axis2: i8,
        speed_lo: bool,
        rotation_l: bool,
        shift: u32,
        count: u8,
        strobe: bool,
    ) -> Self {
        Self {
            buttons,
            axis1: clamp_axis(axis1),
            axis2: clamp_axis(axis2),
            speed_lo,
            rotation_l,
            serial: Serial24 {
                shift,
                count: if count > SERIAL24_BITS {
                    SERIAL24_BITS
                } else {
                    count
                },
                strobe,
            },
        }
    }

    /// Raw pad byte (save-state).
    #[must_use]
    pub const fn buttons_raw(&self) -> u8 {
        self.buttons
    }
    /// Raw axis 1 (save-state).
    #[must_use]
    pub const fn axis1_raw(&self) -> i8 {
        self.axis1
    }
    /// Raw axis 2 (save-state).
    #[must_use]
    pub const fn axis2_raw(&self) -> i8 {
        self.axis2
    }
    /// Raw speed switch (save-state).
    #[must_use]
    pub const fn speed_lo_raw(&self) -> bool {
        self.speed_lo
    }
    /// Raw rotation switch (save-state).
    #[must_use]
    pub const fn rotation_l_raw(&self) -> bool {
        self.rotation_l
    }
    /// Raw shift register (save-state).
    #[must_use]
    pub const fn shift_raw(&self) -> u32 {
        self.serial.shift
    }
    /// Raw read count (save-state).
    #[must_use]
    pub const fn count_raw(&self) -> u8 {
        self.serial.count
    }
    /// Raw strobe level (save-state).
    #[must_use]
    pub const fn strobe_raw(&self) -> bool {
        self.serial.strobe
    }
}

/// Clamp a host axis value to the Hori Track's signed 4-bit range.
const fn clamp_axis(v: i8) -> i8 {
    if v < HORI_TRACK_AXIS_MIN {
        HORI_TRACK_AXIS_MIN
    } else if v > HORI_TRACK_AXIS_MAX {
        HORI_TRACK_AXIS_MAX
    } else {
        v
    }
}

/// Mask of the Network Controller report bits a host can set: all 24 but
/// bit 22, which the wiki lists as "always 0".
pub const NETWORK_CONTROLLER_MASK: u32 = 0x00BF_FFFF;

/// The **Famicom Network Controller** (HVC-051) state (v3.7.4, IN-4; NES 2.0
/// expansion device `$3B`).
///
/// From the `NESdev` "Famicom Network Controller" page: a standard controller
/// plus a number pad, read through `$4016` D1 like a Famicom expansion-port
/// pad. The first eight reads are the standard controller; the next sixteen
/// are, in order: `0`-`9`, `*`, `#`, `.`, `C`, an always-0 bit, and the
/// End-of-Communication key; reads after the 24th return 1.
///
/// The host mask is in read order: bits 0-7 = [`crate::Buttons`] (A first),
/// bit 8 = key `0` ... bit 17 = key `9`, bit 18 = `*`, 19 = `#`, 20 = `.`,
/// 21 = `C`, bit 22 forced 0, bit 23 = End. The device shares `$4016` with the
/// player-1 pad (its bit is D1), see [`InputDevice::shares_port`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkControllerState {
    /// Held buttons and keys, read order, masked by
    /// [`NETWORK_CONTROLLER_MASK`].
    pub(crate) buttons: u32,
    serial: Serial24,
}

impl NetworkControllerState {
    /// No button or key held.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buttons: 0,
            serial: Serial24 {
                shift: 0,
                count: 0,
                strobe: false,
            },
        }
    }

    /// Set the held mask (read order; bit 22 and bits above 23 are dropped).
    pub const fn set(&mut self, buttons: u32) {
        self.buttons = buttons & NETWORK_CONTROLLER_MASK;
    }

    /// Handle a `$4016` write (bit 0 = strobe).
    pub const fn write_strobe(&mut self, value: u8) {
        self.serial.write_strobe(value, self.buttons);
    }

    /// Read the device byte for a `$4016` access: the next report bit on D1.
    pub const fn read(&mut self) -> u8 {
        self.serial.read(self.buttons) << 1
    }

    /// Side-effect-free sample (debugger peek).
    #[must_use]
    pub const fn peek(&self) -> u8 {
        self.serial.peek(self.buttons) << 1
    }

    /// Reconstruct from save-state parts.
    #[must_use]
    pub const fn from_parts(buttons: u32, shift: u32, count: u8, strobe: bool) -> Self {
        Self {
            buttons: buttons & NETWORK_CONTROLLER_MASK,
            serial: Serial24 {
                shift,
                count: if count > SERIAL24_BITS {
                    SERIAL24_BITS
                } else {
                    count
                },
                strobe,
            },
        }
    }

    /// Raw held mask (save-state).
    #[must_use]
    pub const fn buttons_raw(&self) -> u32 {
        self.buttons
    }
    /// Raw shift register (save-state).
    #[must_use]
    pub const fn shift_raw(&self) -> u32 {
        self.serial.shift
    }
    /// Raw read count (save-state).
    #[must_use]
    pub const fn count_raw(&self) -> u8 {
        self.serial.count
    }
    /// Raw strobe level (save-state).
    #[must_use]
    pub const fn strobe_raw(&self) -> bool {
        self.serial.strobe
    }
}

/// An optional non-standard device overlaid on a controller port. When set,
/// the bus's `$4016`/`$4017` read path returns this device's byte instead of
/// the standard controller / Four Score serial byte.
#[derive(Clone, Copy, Debug)]
pub enum InputDevice {
    /// A light gun: the NES Zapper, or the Vs. System's ([`ZapperState::new_vs`]).
    Zapper(ZapperState),
    /// Arkanoid "Vaus" paddle.
    Vaus(VausState),
    /// NES Power Pad / Family Fun Fitness mat (12 buttons).
    PowerPad(PowerPadState),
    /// SNES-style serial mouse (Hyperkin / Nintendo), D0 serial-out.
    SnesMouse(SnesMouseState),
    /// Famicom Family BASIC keyboard (72-key matrix on `$4017`).
    FamilyKeyboard(FamilyKeyboardState),
    /// Bandai **Family Trainer** mat (v1.3.0 Workstream F1). Layout-equivalent
    /// to the [`PowerPad`](Self::PowerPad): the Famicom mat reuses the exact
    /// 12-button parallel-in/serial-out scan (it differs only in the expansion-
    /// port wiring vs the NES controller-port Power Pad), so the same
    /// [`PowerPadState`] drives it.
    FamilyTrainer(PowerPadState),
    /// **Subor keyboard** (v1.3.0 Workstream F1). A Family BASIC keyboard
    /// work-alike (the Subor clone matrix), reusing the same
    /// [`FamilyKeyboardState`] `9 x 8` matrix scan.
    SuborKeyboard(FamilyKeyboardState),
    /// **Konami Hyper Shot** (v1.3.0 Workstream F1): a 4-button (2-player
    /// Run/Jump) parallel-read expansion controller.
    KonamiHyperShot(KonamiHyperShotState),
    /// **Bandai Hyper Shot** / Exciting Boxing punching bag (v1.3.0 Workstream
    /// F1): an 8-sensor expansion controller multiplexed into two groups.
    BandaiHyperShot(BandaiHyperShotState),
    /// **Hori Track** trackball (v3.7.4, IN-2): a 24-bit report on `$4017`
    /// D1, sharing the port with the player-2 pad.
    HoriTrack(HoriTrackState),
    /// **Famicom Network Controller** (v3.7.4, IN-4): a 24-bit report on
    /// `$4016` D1, sharing the port with the player-1 pad.
    NetworkController(NetworkControllerState),
}

impl InputDevice {
    /// Forward a `$4016` strobe write to the device. The NES Zapper ignores it; the
    /// Vs. System's gun takes the light of the last whole frame here, where the bus
    /// gives it the light of the moment.
    pub const fn write_strobe(&mut self, value: u8) {
        match self {
            Self::Vaus(v) => v.write_strobe(value),
            Self::PowerPad(p) | Self::FamilyTrainer(p) => p.write_strobe(value),
            Self::SnesMouse(m) => m.write_strobe(value),
            Self::FamilyKeyboard(k) | Self::SuborKeyboard(k) => k.write_strobe(value),
            Self::KonamiHyperShot(h) => h.write_strobe(value),
            Self::BandaiHyperShot(b) => b.write_strobe(value),
            Self::HoriTrack(h) => h.write_strobe(value),
            Self::NetworkController(n) => n.write_strobe(value),
            Self::Zapper(z) => z.write_strobe(value, z.light_seen),
        }
    }

    /// Read the device byte (already bit-positioned), advancing any internal
    /// shift register.
    pub const fn read(&mut self) -> u8 {
        match self {
            Self::Vaus(v) => v.read(),
            Self::Zapper(z) => match &mut z.vs {
                Some(register) => register.read(false),
                None => z.read(),
            },
            Self::PowerPad(p) | Self::FamilyTrainer(p) => p.read(),
            Self::SnesMouse(m) => m.read(),
            Self::FamilyKeyboard(k) | Self::SuborKeyboard(k) => k.read(),
            Self::KonamiHyperShot(h) => h.read(),
            Self::BandaiHyperShot(b) => b.read(),
            Self::HoriTrack(h) => h.read(),
            Self::NetworkController(n) => n.read(),
        }
    }

    /// Side-effect-free sample of the device byte (debugger peek).
    #[must_use]
    pub const fn peek(&self) -> u8 {
        match self {
            Self::Vaus(v) => v.peek(),
            Self::Zapper(z) => match &z.vs {
                Some(register) => register.peek(),
                None => z.read(),
            },
            Self::PowerPad(p) | Self::FamilyTrainer(p) => p.peek(),
            Self::SnesMouse(m) => m.peek(),
            Self::FamilyKeyboard(k) | Self::SuborKeyboard(k) => k.peek(),
            Self::KonamiHyperShot(h) => h.peek(),
            Self::BandaiHyperShot(b) => b.peek(),
            Self::HoriTrack(h) => h.peek(),
            Self::NetworkController(n) => n.peek(),
        }
    }

    /// Whether the device answers on a data line beside the standard pad's
    /// D0 instead of taking the port over (v3.7.4).
    ///
    /// The Hori Track and the Network Controller drive D1 only, so the bus
    /// ORs their bit into the standard controller (or Four Score) read of the
    /// same port. Every older device takes the port over, unchanged.
    #[must_use]
    pub const fn shares_port(&self) -> bool {
        matches!(self, Self::HoriTrack(_) | Self::NetworkController(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vaus_fire_button_on_bit3_independent_of_strobe() {
        let mut v = VausState::new();
        v.set(0x80, true);
        // No strobe yet; fire is returned directly regardless.
        assert_eq!(v.read() & (1 << 3), 1 << 3, "fire = bit 3 set");
        v.set(0x80, false);
        assert_eq!(v.read() & (1 << 3), 0, "fire released = bit 3 clear");
    }

    #[test]
    fn vaus_knob_shifts_out_msb_first_inverted_on_bit4() {
        let mut v = VausState::new();
        // position 0b1010_0000: MSb-first raw bits = 1,0,1,0,0,0,0,0
        v.set(0b1010_0000, false);
        v.write_strobe(1);
        v.write_strobe(0);
        // Wire is inverted, so expected wire bits (bit 4) = 0,1,0,1,1,1,1,1.
        let expect_raw = [1u8, 0, 1, 0, 0, 0, 0, 0];
        for (i, raw) in expect_raw.iter().enumerate() {
            let byte = v.read();
            let wire_bit = (byte >> 4) & 1;
            assert_eq!(wire_bit, raw ^ 1, "read {i}: wire bit must be inverted raw");
        }
    }

    #[test]
    fn vaus_post_empty_repeats_serial_in_bit() {
        let mut v = VausState::new();
        // LSb (serial-in) = 1 -> after the 8 real bits, reads repeat inverted 1 = 0.
        v.set(0b0000_0001, false);
        v.write_strobe(1);
        v.write_strobe(0);
        for _ in 0..8 {
            let _ = v.read();
        }
        // Now the register is all serial-in (1); wire bit = inverted = 0.
        for _ in 0..4 {
            assert_eq!((v.read() >> 4) & 1, 0);
        }
    }

    /// The Vs. gun's register takes its inputs as long as the strobe is high, so what
    /// counts is the light at its end, and a write without a strobe takes nothing.
    #[test]
    fn the_vs_guns_register_holds_the_light_of_the_strobes_end() {
        let seventh = |writes: &[(u8, bool)]| {
            let mut gun = ZapperState::new_vs();
            for &(value, light) in writes {
                gun.write_strobe(value, light);
            }
            let mut gun = InputDevice::Zapper(gun);
            let bits: [u8; 8] = core::array::from_fn(|_| gun.read());
            assert_eq!(bits[..6], [0, 0, 0, 0, 1, 0]);
            bits[6]
        };
        assert_eq!(seventh(&[(1, false), (0, true)]), 1);
        assert_eq!(seventh(&[(1, true), (0, false)]), 0);
        assert_eq!(seventh(&[(1, true), (0, true), (0, false)]), 1);
        assert_eq!(seventh(&[(1, false), (0, false), (2, true)]), 0);
    }

    #[test]
    fn zapper_light_detected_for_bright_region() {
        let mut z = ZapperState::new();
        z.set(10, 10, false);
        let mut fb = alloc::vec![0u8; 256 * 240 * 4];
        // Bright white 3x3 target block centred on the aim point (10, 10) — the
        // target flash lights the whole photodiode aperture.
        for py in 9..=11usize {
            for px in 9..=11usize {
                let idx = (py * 256 + px) * 4;
                fb[idx] = 0xFF;
                fb[idx + 1] = 0xFF;
                fb[idx + 2] = 0xFF;
            }
        }
        z.sample_light(&fb);
        // Light detected -> bit 3 = 0.
        assert_eq!(
            z.read() & (1 << 3),
            0,
            "bright target region -> light detected (bit3=0)"
        );
    }

    #[test]
    fn zapper_aperture_rejects_lone_bright_pixel() {
        // A single stray-bright pixel (below ZAPPER_APERTURE_MIN_BRIGHT) is not
        // enough to fire the photodiode — the aperture rejects PPU edge noise.
        let mut z = ZapperState::new();
        z.set(50, 50, false);
        let mut fb = alloc::vec![0u8; 256 * 240 * 4];
        let idx = (50 * 256 + 50) * 4;
        fb[idx] = 0xFF;
        fb[idx + 1] = 0xFF;
        fb[idx + 2] = 0xFF;
        z.sample_light(&fb);
        assert_eq!(
            z.read() & (1 << 3),
            1 << 3,
            "lone bright pixel -> no light (bit3=1)"
        );
    }

    #[test]
    fn zapper_no_light_for_dark_pixel() {
        let mut z = ZapperState::new();
        z.set(10, 10, false);
        let fb = alloc::vec![0u8; 256 * 240 * 4]; // all black
        z.sample_light(&fb);
        assert_eq!(
            z.read() & (1 << 3),
            1 << 3,
            "dark pixel -> no light (bit3=1)"
        );
    }

    #[test]
    fn zapper_off_screen_never_sees_light() {
        let mut z = ZapperState::new();
        z.set(1000, 1000, false);
        let mut fb = alloc::vec![0u8; 256 * 240 * 4];
        fb.fill(0xFF);
        z.sample_light(&fb);
        assert_eq!(z.read() & (1 << 3), 1 << 3, "off-screen aim -> no light");
    }

    #[test]
    fn zapper_trigger_on_bit4() {
        let mut z = ZapperState::new();
        z.set(10, 10, true);
        assert_eq!(z.read() & (1 << 4), 1 << 4, "trigger pulled -> bit4 set");
        z.set(10, 10, false);
        assert_eq!(z.read() & (1 << 4), 0, "trigger released -> bit4 clear");
    }

    /// Read 8 device bytes after a strobe, returning the bit-3 (L) and bit-4 (H)
    /// streams as bool arrays.
    fn powerpad_read8(p: &mut PowerPadState) -> ([bool; 8], [bool; 8]) {
        p.write_strobe(1);
        p.write_strobe(0);
        let mut l = [false; 8];
        let mut h = [false; 8];
        for i in 0..8 {
            let b = p.read();
            l[i] = b & (1 << 3) != 0;
            h[i] = b & (1 << 4) != 0;
        }
        (l, h)
    }

    #[test]
    fn powerpad_no_buttons_reads_clear_then_h_ones() {
        // No buttons: L is all 0; H reads 0 for the first 4 (buttons 4,3,12,8),
        // then 1 for the trailing "read as H=1" bits.
        let mut p = PowerPadState::new();
        let (l, h) = powerpad_read8(&mut p);
        assert_eq!(l, [false; 8], "no L bits with nothing pressed");
        assert_eq!(h, [false, false, false, false, true, true, true, true]);
    }

    #[test]
    fn powerpad_button_maps_to_expected_serial_position() {
        // Mat button "1" (index 0) is bit 1 of L -> appears on the 2nd read.
        let mut p = PowerPadState::new();
        p.set(1 << 0);
        let (l, _h) = powerpad_read8(&mut p);
        assert_eq!(l, [false, true, false, false, false, false, false, false]);

        // Mat button "2" (index 1) is bit 0 of L -> appears on the 1st read.
        let mut p = PowerPadState::new();
        p.set(1 << 1);
        let (l, _h) = powerpad_read8(&mut p);
        assert_eq!(l, [true, false, false, false, false, false, false, false]);

        // Mat button "4" (index 3) is bit 0 of H -> 1st read on bit 4.
        let mut p = PowerPadState::new();
        p.set(1 << 3);
        let (_l, h) = powerpad_read8(&mut p);
        assert_eq!(h, [true, false, false, false, true, true, true, true]);
    }

    #[test]
    fn powerpad_strobe_high_reloads_each_read() {
        // While strobe is high, every read re-latches, so the first serial bit
        // is returned repeatedly (standard controller strobe semantics).
        let mut p = PowerPadState::new();
        p.set(1 << 1); // button "2" -> L bit 0 (1st-read position).
        p.write_strobe(1); // strobe held high
        for _ in 0..5 {
            assert_eq!(p.read() & (1 << 3), 1 << 3, "strobe-high repeats bit 0");
        }
    }

    #[test]
    fn powerpad_save_state_round_trip() {
        let mut p = PowerPadState::new();
        p.set(0b1010_0101_0011);
        p.write_strobe(1);
        p.write_strobe(0);
        let _ = p.read(); // advance the registers
        let restored = PowerPadState::from_parts(
            p.buttons_raw(),
            p.shift_l_raw(),
            p.shift_h_raw(),
            p.strobe_raw(),
        );
        assert_eq!(restored.peek(), p.peek());
        assert_eq!(restored.buttons_raw(), 0b1010_0101_0011);
    }

    #[test]
    fn powerpad_masks_to_12_bits() {
        // Bits above 11 are ignored (the mat has 12 buttons).
        let mut p = PowerPadState::new();
        p.set(0xFFFF);
        assert_eq!(p.buttons_raw(), 0x0FFF);
    }

    #[test]
    fn input_device_enum_dispatch() {
        let mut d = InputDevice::Vaus(VausState::new());
        d.write_strobe(1);
        d.write_strobe(0);
        let _ = d.read();
        let mut z = InputDevice::Zapper(ZapperState::new());
        // Strobe is a no-op for the Zapper.
        z.write_strobe(1);
        assert_eq!(z.read() & (1 << 3), 1 << 3, "zapper: no light by default");
    }

    /// Shift out `n` D0 bits (MSb-first), returning them packed into a u64 in
    /// read order (first bit = most significant of the returned `n`-bit value).
    fn mouse_read_bits(m: &mut SnesMouseState, n: usize) -> u64 {
        m.write_strobe(1);
        m.write_strobe(0);
        let mut acc = 0u64;
        for _ in 0..n {
            acc = (acc << 1) | u64::from(m.read() & 1);
        }
        acc
    }

    #[test]
    fn snes_mouse_signature_nibble_is_0b0001() {
        let mut m = SnesMouseState::new();
        // First 4 bits are the device-id signature nibble 0b0001.
        let bits = mouse_read_bits(&mut m, 4);
        assert_eq!(bits, 0b0001, "signature nibble must be 0b0001");
    }

    #[test]
    fn snes_mouse_full_report_encodes_buttons_and_movement() {
        let mut m = SnesMouseState::new();
        // dx = +5, dy = -3, left pressed, sensitivity = 2 (high).
        m.set(5, -3, true, false, 2);
        let word = mouse_read_bits(&mut m, 32);
        // Reconstruct the full 32-bit word and check each field.
        assert_eq!((word >> 28) & 0x0F, 0b0001, "signature");
        assert_eq!((word >> 24) & 0b11, 2, "sensitivity");
        assert_eq!((word >> 23) & 1, 1, "left button");
        assert_eq!((word >> 22) & 1, 0, "right button");
        // Y field (bits 15..8): sign=1 (negative), magnitude 3.
        let y = (word >> 8) & 0xFF;
        assert_eq!((y >> 7) & 1, 1, "Y sign negative");
        assert_eq!(y & 0x7F, 3, "Y magnitude");
        // X field (bits 7..0): sign=0 (positive), magnitude 5.
        let x = word & 0xFF;
        assert_eq!((x >> 7) & 1, 0, "X sign positive");
        assert_eq!(x & 0x7F, 5, "X magnitude");
    }

    #[test]
    fn snes_mouse_idles_high_after_32_bits() {
        let mut m = SnesMouseState::new();
        m.write_strobe(1);
        m.write_strobe(0);
        for _ in 0..32 {
            let _ = m.read();
        }
        for _ in 0..4 {
            assert_eq!(m.read() & 1, 1, "serial line idles high after the report");
        }
    }

    #[test]
    fn snes_mouse_clamps_movement_to_127() {
        let mut m = SnesMouseState::new();
        m.set(1000, -1000, false, false, 0);
        let word = mouse_read_bits(&mut m, 32);
        assert_eq!(word & 0x7F, 127, "X magnitude clamps to 127");
        assert_eq!((word >> 8) & 0x7F, 127, "Y magnitude clamps to 127");
    }

    #[test]
    fn snes_mouse_enc_axis_handles_i16_extremes_without_panic() {
        // Regression: `enc_axis(i16::MIN)` must not panic on the `-v` overflow
        // (`-(-32768)` is unrepresentable as i16). Both extremes encode sanely:
        // sign bit set/clear and magnitude clamped to the 7-bit max of 127.
        let mut m = SnesMouseState::new();
        m.set(i16::MIN, i16::MAX, false, false, 0);
        let word = mouse_read_bits(&mut m, 32);
        // X = i16::MIN: negative -> sign bit (bit 7) set, magnitude clamped 127.
        assert_eq!(word & 0x80, 0x80, "i16::MIN encodes as negative");
        assert_eq!(word & 0x7F, 127, "i16::MIN magnitude clamps to 127");
        // Y = i16::MAX: positive -> sign bit clear, magnitude clamped 127.
        assert_eq!((word >> 8) & 0x80, 0, "i16::MAX encodes as positive");
        assert_eq!((word >> 8) & 0x7F, 127, "i16::MAX magnitude clamps to 127");
    }

    #[test]
    fn snes_mouse_strobe_high_repeats_signature_bit() {
        let mut m = SnesMouseState::new();
        m.write_strobe(1); // held high
        for _ in 0..5 {
            // Signature MSb (bit 31 of 0b0001 << 28) is 0; repeats while strobed.
            assert_eq!(m.read() & 1, 0, "strobe-high repeats bit 31");
        }
    }

    #[test]
    fn family_keyboard_disabled_reads_all_low() {
        let mut k = FamilyKeyboardState::new();
        // Not enabled (bit 2 unset): every line at 5 V reads back as 0
        // (v3.7.4; it read all 1s before, which Lode Runner's detection
        // rejects).
        assert_eq!(k.read(), 0, "disabled matrix reads 0");
        k.set_key(0, true);
        k.write_strobe(0b0000_0001);
        assert_eq!(k.read(), 0, "disabled, even with a key held");
    }

    /// Family BASIC's scan, per the wiki: `$05`, then `$04` (column 0) and
    /// `$06` (column 1) for each row. Returns the 18 nibbles read.
    fn family_basic_scan(k: &mut FamilyKeyboardState) -> Vec<u8> {
        let mut out = Vec::new();
        k.write_strobe(0x05);
        for _ in 0..9 {
            k.write_strobe(0x04);
            out.push((k.read() >> 1) & 0x0F);
            k.write_strobe(0x06);
            out.push((k.read() >> 1) & 0x0F);
        }
        out
    }

    #[test]
    fn family_basic_scan_sees_every_key_where_the_matrix_puts_it() {
        for index in 0..FAMILY_KEYBOARD_KEYS {
            let mut k = FamilyKeyboardState::new();
            k.set_key(index, true);
            let scan = family_basic_scan(&mut k);
            for (i, nibble) in scan.iter().enumerate() {
                // Group i = row i/2, column half i%2, i.e. key bits
                // (i%2)*4..+4 of row i/2.
                let held = (index / 8 == i / 2) && ((index % 8) / 4 == i % 2);
                let want = if held {
                    0x0F & !(1 << (index % 4))
                } else {
                    0x0F
                };
                assert_eq!(*nibble, want, "key {index}, group {i}");
            }
        }
    }

    #[test]
    fn family_keyboard_keyless_tenth_row_reads_high_then_wraps() {
        // Lode Runner's detection: the tenth row reads $1E, disabled reads 0.
        let mut k = FamilyKeyboardState::new();
        k.set_key(0, true);
        k.write_strobe(0x05);
        for _ in 0..9 {
            k.write_strobe(0x06);
            k.write_strobe(0x04); // C high -> low: next row
        }
        assert_eq!(k.row_raw(), 9);
        assert_eq!(k.read(), 0b0001_1110, "keyless row: nothing held");
        k.write_strobe(0x00);
        assert_eq!(k.read(), 0, "disabled");
        // Advancing from the keyless row wraps to row 0, where the key is.
        k.write_strobe(0x06);
        k.write_strobe(0x04);
        assert_eq!(k.row_raw(), 0);
        assert_eq!(k.read() & 0b10, 0, "row 0 key 0 held");
    }

    #[test]
    fn family_keyboard_pressed_key_reads_active_low() {
        let mut k = FamilyKeyboardState::new();
        // Press key at row 0, column-half 0, switch 0 (linear index 0).
        k.set_key(0, true);
        // Enable (bit 2) and reset to row 0 (bit 0), column half 0 (bit 1 = 0).
        k.write_strobe(0b0000_0101);
        let r = k.read();
        // The pressed switch (bit 0 of the nibble) appears active-low on bit 1.
        assert_eq!(r & (1 << 1), 0, "pressed key reads 0 (active-low) on bit 1");
        // The other three switches are not pressed -> read 1.
        assert_eq!(r & (1 << 2), 1 << 2);
        assert_eq!(r & (1 << 3), 1 << 3);
        assert_eq!(r & (1 << 4), 1 << 4);
    }

    #[test]
    fn family_keyboard_column_select_picks_high_nibble() {
        let mut k = FamilyKeyboardState::new();
        // Key at row 0, column-half 1, switch 0 = linear index 4 (row*8 + 4).
        k.set_key(4, true);
        // Enable, reset to row 0, select column half 1 (bit 1).
        k.write_strobe(0b0000_0111);
        let r = k.read();
        assert_eq!(
            r & (1 << 1),
            0,
            "column-half-1 key reads active-low on bit 1"
        );
        // Selecting column-half 0 instead (with reset held, so the C fall
        // does not advance the row) shows nothing pressed there.
        k.write_strobe(0b0000_0101);
        assert_eq!(k.read() & (1 << 1), 1 << 1, "column-half 0 has no key here");
    }

    #[test]
    fn family_keyboard_column_fall_advances_row() {
        let mut k = FamilyKeyboardState::new();
        // Press a key on row 1, column-half 0, switch 0 = linear index 8.
        k.set_key(8, true);
        // Enable + reset -> row 0.
        k.write_strobe(0b0000_0101);
        assert_eq!(k.read() & (1 << 1), 1 << 1, "row 0 has no key");
        // A rising C does not advance; its fall does.
        k.write_strobe(0b0000_0110);
        assert_eq!(k.row_raw(), 0, "C rising keeps the row");
        k.write_strobe(0b0000_0100);
        assert_eq!(
            k.read() & (1 << 1),
            0,
            "row 1 key now selected (active-low)"
        );
    }

    #[test]
    fn family_keyboard_save_state_round_trip() {
        let mut k = FamilyKeyboardState::new();
        k.set_key(8, true);
        k.set_key(40, true);
        k.write_strobe(0b0000_0110);
        let restored = FamilyKeyboardState::from_parts(
            k.keys_raw(),
            k.row_raw(),
            k.column_raw(),
            k.enabled_raw(),
            k.clock_raw(),
        );
        assert_eq!(restored.read(), k.read());
        assert_eq!(restored.keys_raw(), k.keys_raw());
    }

    #[test]
    fn family_keyboard_from_parts_clamps_out_of_range_row() {
        // A corrupt/malicious save-state must not be able to drive a row value
        // that would index `self.keys[row]` out of bounds in `read()`.
        let keys = [0u8; FAMILY_KEYBOARD_ROWS];
        let restored = FamilyKeyboardState::from_parts(keys, 250, false, true, false);
        assert!(
            restored.row_raw() == FAMILY_KEYBOARD_KEYLESS_ROW,
            "out-of-range row saturated to the counter's last (keyless) row"
        );
        // Must not panic: enabled matrix indexes keys[row] in read().
        let _ = restored.read();
    }

    #[test]
    fn family_keyboard_set_key_out_of_range_is_noop() {
        let mut k = FamilyKeyboardState::new();
        k.set_key(FAMILY_KEYBOARD_KEYS, true); // index == 72, out of range
        k.set_key(1000, true);
        assert_eq!(k.keys_raw(), [0; FAMILY_KEYBOARD_ROWS]);
    }

    // --- v1.3.0 Workstream F1 — niche peripheral aliases + Hyper Shots ---

    #[test]
    fn family_trainer_reuses_power_pad_scan() {
        // The Family Trainer is layout-equivalent to the Power Pad: an identical
        // PowerPadState must produce an identical serial readout through both
        // InputDevice variants.
        let mut pad = InputDevice::PowerPad(PowerPadState::new());
        let mut mat = InputDevice::FamilyTrainer(PowerPadState::new());
        if let (InputDevice::PowerPad(p), InputDevice::FamilyTrainer(m)) = (&mut pad, &mut mat) {
            p.set(0b1010_0101_0011);
            m.set(0b1010_0101_0011);
        }
        pad.write_strobe(1);
        pad.write_strobe(0);
        mat.write_strobe(1);
        mat.write_strobe(0);
        for i in 0..8 {
            assert_eq!(pad.read(), mat.read(), "read {i}: trainer == power pad");
        }
    }

    #[test]
    fn subor_keyboard_reuses_family_keyboard_scan() {
        // The Subor keyboard reuses the Family BASIC keyboard matrix scan; the
        // same key state must read identically through both variants.
        let mut fam = FamilyKeyboardState::new();
        let mut sub = FamilyKeyboardState::new();
        fam.set_key(8, true);
        sub.set_key(8, true);
        let mut famd = InputDevice::FamilyKeyboard(fam);
        let mut subd = InputDevice::SuborKeyboard(sub);
        // Reset to row 0, then a C fall -> row 1.
        for v in [0b0000_0101u8, 0b0000_0110, 0b0000_0100] {
            famd.write_strobe(v);
            subd.write_strobe(v);
        }
        assert_eq!(famd.read(), subd.read(), "subor == family keyboard read");
        assert_eq!(famd.peek(), subd.peek());
    }

    #[test]
    fn konami_hyper_shot_buttons_on_expected_bits() {
        let mut h = KonamiHyperShotState::new();
        // P1 Run (bit0) -> read bit 1; P2 Jump (bit3) -> read bit 4.
        h.set(0b1001);
        h.write_strobe(0); // enable both players (active-low)
        let r = h.read();
        assert_eq!(r & (1 << 1), 1 << 1, "P1 Run on bit 1");
        assert_eq!(r & (1 << 4), 1 << 4, "P2 Jump on bit 4");
        assert_eq!(r & (1 << 2), 0, "P1 Jump not pressed");
        assert_eq!(r & (1 << 3), 0, "P2 Run not pressed");
    }

    #[test]
    fn konami_hyper_shot_disabled_player_reads_zero() {
        let mut h = KonamiHyperShotState::new();
        h.set(0b1111); // all four buttons held
        // Disable P1 (bit 1 set), enable P2 (bit 2 clear).
        h.write_strobe(0b0000_0010);
        let r = h.read();
        assert_eq!(r & (1 << 1), 0, "disabled P1 Run reads 0");
        assert_eq!(r & (1 << 2), 0, "disabled P1 Jump reads 0");
        assert_eq!(r & (1 << 3), 1 << 3, "enabled P2 Run reads pressed");
        assert_eq!(r & (1 << 4), 1 << 4, "enabled P2 Jump reads pressed");
    }

    #[test]
    fn konami_hyper_shot_save_state_round_trip() {
        let mut h = KonamiHyperShotState::new();
        h.set(0b0110);
        h.write_strobe(0b0000_0100); // disable P2
        let r = KonamiHyperShotState::from_parts(
            h.buttons_raw(),
            h.p1_enabled_raw(),
            h.p2_enabled_raw(),
        );
        assert_eq!(r.peek(), h.peek());
        assert_eq!(r.buttons_raw(), 0b0110);
    }

    #[test]
    fn bandai_hyper_shot_select_picks_sensor_group() {
        let mut b = BandaiHyperShotState::new();
        // Group A=0 = bits 0..=3 (Left Hook = bit 0), A=1 = bits 4..=7.
        b.set(0b0001_0001); // Left Hook (group0) + Left Jab (group1)
        b.write_strobe(0); // A=0 group
        assert_eq!(b.read() & (1 << 1), 1 << 1, "group0 sensor 0 on bit 1");
        b.write_strobe(0b0000_0010); // A=1 group
        assert_eq!(b.read() & (1 << 1), 1 << 1, "group1 sensor 0 on bit 1");
        // A sensor only in group0 must vanish when the A=1 group is selected.
        let mut b2 = BandaiHyperShotState::new();
        b2.set(0b0000_1000); // only group0 bit 3 (Right Hook)
        b2.write_strobe(0b0000_0010); // select A=1
        assert_eq!(b2.read() & 0b1_1110, 0, "group0-only sensor absent in A=1");
    }

    #[test]
    fn bandai_hyper_shot_save_state_round_trip() {
        let mut b = BandaiHyperShotState::new();
        b.set(0b1100_0011);
        b.write_strobe(0b0000_0010);
        let r = BandaiHyperShotState::from_parts(b.sensors_raw(), b.select_raw());
        assert_eq!(r.peek(), b.peek());
        assert_eq!(r.sensors_raw(), 0b1100_0011);
        assert!(r.select_raw());
    }

    #[test]
    fn hyper_shots_dispatch_through_input_device() {
        let mut k = InputDevice::KonamiHyperShot(KonamiHyperShotState::new());
        k.write_strobe(0);
        let _ = k.read();
        let _ = k.peek();
        let mut bd = InputDevice::BandaiHyperShot(BandaiHyperShotState::new());
        bd.write_strobe(0);
        let _ = bd.read();
        let _ = bd.peek();
    }

    // ---------------------------------------------------------------
    // A3 (v2.2.3): beam-relative temporal light integration.
    // ---------------------------------------------------------------

    /// Build a framebuffer with a bright 3x3 target centred on `(x, y)`.
    /// Clamped at the edges so a target on row/column 0 is expressible (the
    /// pre-render regression test needs `y == 0`); the 3x3 aperture is simply
    /// clipped there, exactly as it is on hardware at the screen edge.
    fn fb_with_target(x: usize, y: usize) -> alloc::vec::Vec<u8> {
        let mut fb = alloc::vec![0u8; 256 * 240 * 4];
        for py in y.saturating_sub(1)..=(y + 1).min(239) {
            for px in x.saturating_sub(1)..=(x + 1).min(255) {
                let idx = (py * 256 + px) * 4;
                fb[idx] = 0xFF;
                fb[idx + 1] = 0xFF;
                fb[idx + 2] = 0xFF;
            }
        }
        fb
    }

    /// The core of A3: light is a function of WHERE THE BEAM IS, not merely of
    /// the frame. Before the beam paints the aim row there is no light, however
    /// bright the target; during the photodiode hold there is; after it drains
    /// there is not.
    #[test]
    fn zapper_temporal_light_follows_the_beam() {
        let mut z = ZapperState::new();
        z.set(100, 120, false);
        let fb = fb_with_target(100, 120);

        // Beam still above the aim row: the row has not been painted yet.
        assert!(!z.light_at_scanline(&fb, 0));
        assert!(!z.light_at_scanline(&fb, 119));

        // Beam reaches the aim row -> charged.
        assert!(z.light_at_scanline(&fb, 120));
        // Still within the ~19-26 scanline hold.
        assert!(z.light_at_scanline(&fb, 120 + ZAPPER_LIGHT_HOLD_SCANLINES - 1));
        // Drained.
        assert!(!z.light_at_scanline(&fb, 120 + ZAPPER_LIGHT_HOLD_SCANLINES));
        assert!(!z.light_at_scanline(&fb, 239));
    }

    /// The frame-granular model cannot express the above: it reports the SAME
    /// answer at every scanline. This test is what makes A3 worth having.
    #[test]
    fn zapper_frame_model_is_scanline_invariant_but_temporal_is_not() {
        let mut z = ZapperState::new();
        z.set(100, 120, false);
        let fb = fb_with_target(100, 120);
        z.sample_light(&fb);
        // Frame model: one answer for the whole frame.
        assert!(z.light_seen);
        // Temporal model: three different answers within that same frame.
        let before = z.light_at_scanline(&fb, 10);
        let during = z.light_at_scanline(&fb, 125);
        let after = z.light_at_scanline(&fb, 200);
        assert!(
            !before && during && !after,
            "temporal model must vary within a frame"
        );
    }

    /// The temporal path must reuse the SAME aperture rule, not a looser one:
    /// a lone bright pixel still fails to charge the sensor even at the exact
    /// beam position.
    #[test]
    fn zapper_temporal_rejects_lone_bright_pixel() {
        let mut z = ZapperState::new();
        z.set(50, 60, false);
        let mut fb = alloc::vec![0u8; 256 * 240 * 4];
        let idx = (60 * 256 + 50) * 4;
        fb[idx] = 0xFF;
        fb[idx + 1] = 0xFF;
        fb[idx + 2] = 0xFF;
        assert!(
            !z.light_at_scanline(&fb, 60),
            "one pixel must not trip the aperture"
        );
        z.sample_light(&fb);
        assert!(!z.light_seen, "frame model must agree");
    }

    /// Aiming off-screen never sees light at any beam position.
    #[test]
    fn zapper_temporal_off_screen_never_sees_light() {
        let mut z = ZapperState::new();
        z.set(300, 250, false);
        let fb = alloc::vec![0xFFu8; 256 * 240 * 4];
        for sl in [0u16, 120, 239] {
            assert!(!z.light_at_scanline(&fb, sl));
        }
    }

    /// `read_at_scanline` carries the same inverted polarity and trigger bit as
    /// `read`, so a caller can swap models without re-deriving the byte format.
    #[test]
    fn zapper_temporal_read_byte_matches_the_documented_bit_layout() {
        let mut z = ZapperState::new();
        z.set(100, 120, true); // trigger pulled
        let fb = fb_with_target(100, 120);
        // In the hold: light detected -> bit 3 = 0; trigger -> bit 4 = 1.
        assert_eq!(z.read_at_scanline(&fb, 121) & 0b0001_1000, 0b0001_0000);
        // Drained: light NOT detected -> bit 3 = 1.
        assert_eq!(z.read_at_scanline(&fb, 200) & 0b0001_1000, 0b0001_1000);
    }

    /// [`ZapperState::read_before_visible`] — the total-conversion fallback for a
    /// negative scanline — reports no light regardless of the framebuffer, and
    /// still carries the trigger bit.
    ///
    /// This pins the fallback's contract, not a live defect: `Ppu::scanline()`
    /// is non-negative on every region (pre-render is line 261 NTSC / 311 PAL,
    /// not -1), so the bus reaches this only if a future convention ever hands a
    /// negative scanline to `u16::try_from`. The paired assertion below shows the
    /// difference the fallback guards against — the real pre-render line, being
    /// past the photodiode hold window, already reads no-light through the normal
    /// `read_at_scanline` path.
    #[test]
    fn zapper_read_before_visible_reports_no_light() {
        let mut z = ZapperState::new();
        z.set(100, 0, true); // aim on visible row 0, trigger pulled
        let fb = fb_with_target(100, 0);

        // v2.3.6: reading WHILE the beam is on the aim row reports no light —
        // the row is only part-way painted, so the phosphor has not emitted it
        // yet and the framebuffer still holds the previous frame there. (This
        // assertion read "light IS detected at row 0" until v2.3.6; sampling
        // rows the beam had not finished is what let the sensor report light on
        // a fully black screen, which made a Duck Hunt hit impossible. See
        // `aperture_is_bright_painted`.)
        assert_eq!(
            z.read_at_scanline(&fb, 0) & 0b0000_1000,
            0b0000_1000,
            "the aim row is still being painted at scanline == y: no light yet"
        );

        // The first scanline PAST the aim row: the row is complete, the
        // photodiode is inside its hold window, so light IS detected. This is
        // the contrast the fallback below is measured against.
        assert_eq!(
            z.read_at_scanline(&fb, 1) & 0b0000_1000,
            0,
            "scanline 1 detects the light emitted by the completed row 0"
        );

        // The real pre-render line (261 NTSC) is already no-light via the normal
        // path — it is past the hold window, so no fallback is needed there.
        assert_eq!(
            z.read_at_scanline(&fb, 261) & 0b0000_1000,
            0b0000_1000,
            "the real pre-render line (261) already reads no-light",
        );

        // The negative-scanline fallback: no light regardless of framebuffer.
        assert_eq!(
            z.read_before_visible() & 0b0000_1000,
            0b0000_1000,
            "read_before_visible reports light NOT detected",
        );
        // ...and it still carries the trigger bit like every other read.
        assert_eq!(z.read_before_visible() & 0b0001_0000, 0b0001_0000);
    }

    use alloc::vec::Vec;

    /// Strobe, then read `n` bits from a device's D1.
    fn read_bits(dev: &mut InputDevice, n: usize) -> Vec<u8> {
        dev.write_strobe(1);
        dev.write_strobe(0);
        (0..n).map(|_| (dev.read() >> 1) & 1).collect()
    }

    fn byte_msb_first(bits: &[u8]) -> u8 {
        bits.iter().fold(0, |acc, &b| (acc << 1) | b)
    }

    #[test]
    fn hori_track_report_follows_the_wiki_layout() {
        let mut h = HoriTrackState::new();
        // A + Right held; axis 1 = -3, axis 2 = +5; speed Lo, rotation R.
        h.set(0b1000_0001, -3, 5, true, false);
        let mut dev = InputDevice::HoriTrack(h);
        let bits = read_bits(&mut dev, 26);
        // Byte 1: the standard controller, A first.
        assert_eq!(&bits[..8], &[1, 0, 0, 0, 0, 0, 0, 1]);
        // Byte 2, MSB first: axis 1 then axis 2, each XOR $F.
        let b2 = byte_msb_first(&bits[8..16]);
        assert_eq!(b2 >> 4, (0xFD & 0x0F) ^ 0x0F, "axis 1 = -3");
        assert_eq!(b2 & 0x0F, 5 ^ 0x0F, "axis 2 = +5");
        // Byte 3, MSB first: rotation, speed, ID, unknown.
        let b3 = byte_msb_first(&bits[16..24]);
        assert_eq!(b3, (1 << 6) | (HORI_TRACK_ID << 4));
        // After the 24th read: 1s.
        assert_eq!(&bits[24..], &[1, 1]);
    }

    #[test]
    fn hori_track_axes_clamp_to_four_bits() {
        let mut h = HoriTrackState::new();
        h.set(0, -100, 100, false, true);
        assert_eq!((h.axis1, h.axis2), (-8, 7));
        let mut dev = InputDevice::HoriTrack(h);
        let bits = read_bits(&mut dev, 24);
        let b2 = byte_msb_first(&bits[8..16]);
        assert_eq!(b2, (0x8 ^ 0xF) << 4 | (0x7 ^ 0xF));
        assert_eq!(byte_msb_first(&bits[16..24]) >> 7, 1, "rotation L");
    }

    #[test]
    fn network_controller_report_follows_the_wiki_order() {
        let mut n = NetworkControllerState::new();
        // B, key 0, key 9, '#', End, and the always-0 bit 22.
        n.set(0b10 | (1 << 8) | (1 << 17) | (1 << 19) | (1 << 22) | (1 << 23));
        let mut dev = InputDevice::NetworkController(n);
        let bits = read_bits(&mut dev, 26);
        let want: Vec<u8> = (0..24)
            .map(|i| u8::from(matches!(i, 1 | 8 | 17 | 19 | 23)))
            .collect();
        assert_eq!(&bits[..24], &want[..], "bit 22 always reads 0");
        assert_eq!(&bits[24..], &[1, 1], "reads past 24 are 1");
    }

    #[test]
    fn serial_devices_reload_while_the_strobe_is_high() {
        let mut n = NetworkControllerState::new();
        n.set(0b1);
        let mut dev = InputDevice::NetworkController(n);
        dev.write_strobe(1);
        // Strobe held: every read returns the first bit, nothing shifts.
        assert_eq!(dev.read(), 0b10);
        assert_eq!(dev.read(), 0b10);
        dev.write_strobe(0);
        assert_eq!(dev.read(), 0b10);
        assert_eq!(dev.read(), 0, "shifted to the second bit");
    }

    #[test]
    fn only_the_d1_devices_share_their_port() {
        assert!(InputDevice::HoriTrack(HoriTrackState::new()).shares_port());
        assert!(InputDevice::NetworkController(NetworkControllerState::new()).shares_port());
        assert!(!InputDevice::Zapper(ZapperState::default()).shares_port());
        assert!(!InputDevice::KonamiHyperShot(KonamiHyperShotState::new()).shares_port());
    }
}
