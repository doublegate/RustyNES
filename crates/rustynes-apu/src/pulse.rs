// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to Mesen2 (GPL-3.0-or-later): lines of this file date
// from commit 6ce5baa3 (2025-12-30), whose message says it ported the core from Mesen2
// ("accuracy patterns") and puNES ("mapper implementations"). Whether these lines derive from
// Mesen2 was not examined: the firewall forbids the comparison. The behaviour itself is the
// NESdev "APU Pulse" page's (maintainer's decision, 2026-12-21, ADR 0055).
// See docs/originality-and-provenance.md (Section 1) and NOTICE for the derivation record.

//! Pulse channel (1 of 2). 4-step duty sequencer + envelope + sweep + length.
//!
//! Per `docs/apu-2a03.md` §Behavior and NESdev wiki "APU Pulse" page.
//!
//! Two pulse channels share the same architecture but differ in sweep
//! negation: pulse 1 uses one's-complement (`!t`), pulse 2 uses two's-
//! complement (`-t`).  This produces an audible difference at low periods.

use crate::envelope::Envelope;
use crate::length::LengthCounter;

/// Duty waveforms for the pulse channels.  Each entry is the 8-step output
/// pattern for one of the four duty values.  Index = duty selection
/// (`$4000` bits 6-7).  Step index runs 0..8 with 0 being the "current"
/// position; the LSB is the output bit at the current step.
const DUTY_TABLE: [[u8; 8]; 4] = [
    [0, 1, 0, 0, 0, 0, 0, 0], // 12.5%
    [0, 1, 1, 0, 0, 0, 0, 0], // 25.0%
    [0, 1, 1, 1, 1, 0, 0, 0], // 50.0%
    [1, 0, 0, 1, 1, 1, 1, 1], // 25.0% negated
];

/// Pulse channel state.
#[derive(Debug, Clone, Copy)]
pub struct Pulse {
    /// Duty selection (0..=3).
    pub(crate) duty: u8,
    /// Step index into the duty table (0..=7), advanced on each timer underflow.
    /// The 2A03's sequencer counts DOWN from zero (NESdev wiki "APU Pulse");
    /// `DUTY_TABLE` lists its outputs in time order, so the index counts up.
    pub(crate) step: u8,
    /// 11-bit timer reload (from `$4002`/`$4003` low+high writes).
    pub(crate) timer_period: u16,
    /// Internal countdown timer.
    pub(crate) timer: u16,
    /// Envelope generator.
    pub envelope: Envelope,
    /// Length counter.
    pub length: LengthCounter,
    /// Sweep enabled (`$4001` bit 7).
    pub(crate) sweep_enabled: bool,
    /// Sweep divider period (3 bits, +1 -> 1..=8).
    pub(crate) sweep_period: u8,
    /// Sweep negate flag.
    pub(crate) sweep_negate: bool,
    /// Sweep shift count (3 bits).
    pub(crate) sweep_shift: u8,
    /// Sweep reload flag — set by `$4001` write; consumed at next half-frame.
    pub(crate) sweep_reload: bool,
    /// Internal sweep divider.
    pub(crate) sweep_divider: u8,
    /// Pulse 1 vs pulse 2 (controls one's-complement vs two's-complement).
    pub(crate) is_pulse1: bool,
}

impl Pulse {
    /// Construct a new pulse channel. `is_pulse1=true` for the pulse-1 sweep
    /// negation flavor (one's complement).
    #[must_use]
    pub const fn new(is_pulse1: bool) -> Self {
        Self {
            duty: 0,
            step: 0,
            timer_period: 0,
            timer: 0,
            envelope: Envelope {
                start: false,
                loop_flag: false,
                constant: false,
                volume_or_period: 0,
                divider: 0,
                decay: 0,
            },
            length: LengthCounter {
                count: 0,
                halt: false,
                new_halt: false,
                enabled: false,
                reload_val: 0,
                previous_count: 0,
            },
            sweep_enabled: false,
            sweep_period: 0,
            sweep_negate: false,
            sweep_shift: 0,
            sweep_reload: false,
            sweep_divider: 0,
            is_pulse1,
        }
    }

    /// `$4000` / `$4004` write: duty + length-halt + envelope.
    pub fn write_ctrl(&mut self, value: u8) {
        self.duty = (value >> 6) & 0x03;
        let halt = (value & 0x20) != 0;
        // Length-halt is deferred (applied after the same-cycle half-frame
        // clock, per `LengthCounter::reload`); the envelope loop flag is not.
        self.length.set_halt(halt);
        self.envelope.loop_flag = halt;
        self.envelope.constant = (value & 0x10) != 0;
        self.envelope.volume_or_period = value & 0x0F;
    }

    /// `$4001` / `$4005` write: sweep config.
    pub fn write_sweep(&mut self, value: u8) {
        self.sweep_enabled = (value & 0x80) != 0;
        self.sweep_period = (value >> 4) & 0x07;
        self.sweep_negate = (value & 0x08) != 0;
        self.sweep_shift = value & 0x07;
        self.sweep_reload = true;
    }

    /// `$4002` / `$4006` write: timer low.
    pub fn write_timer_lo(&mut self, value: u8) {
        self.timer_period = (self.timer_period & 0xFF00) | u16::from(value);
    }

    /// `$4003` / `$4007` write: length load + timer high.
    pub fn write_timer_hi(&mut self, value: u8) {
        self.timer_period = (self.timer_period & 0x00FF) | (u16::from(value & 0x07) << 8);
        self.length.load(value);
        self.step = 0;
        self.envelope.start = true;
    }

    /// One APU clock (half CPU clock).
    pub fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.timer_period;
            // 8-step duty sequencer (NESdev wiki). The hardware counter runs
            // down; `DUTY_TABLE` is in time order, so the index runs up.
            self.step = (self.step + 1) & 0x07;
        } else {
            self.timer -= 1;
        }
    }

    /// Half-frame clock: sweep + length.
    pub fn clock_half_frame(&mut self) {
        // Sweep first (because length might mute the channel).
        let target = self.sweep_target();
        if self.sweep_divider == 0 && self.sweep_enabled && self.sweep_shift > 0 && !self.muted() {
            // Apply sweep: write the new period.
            self.timer_period = target;
        }
        if self.sweep_divider == 0 || self.sweep_reload {
            self.sweep_divider = self.sweep_period;
            self.sweep_reload = false;
        } else {
            self.sweep_divider -= 1;
        }
        self.length.clock();
    }

    /// Quarter-frame clock: envelope.
    pub fn clock_quarter_frame(&mut self) {
        self.envelope.clock();
    }

    /// Compute the sweep target period (one's vs two's complement per channel).
    ///
    /// A negated sum below zero CLAMPS to zero (NESdev "APU Sweep": "the
    /// target period is the sum of the current period and the change amount,
    /// clamped to zero if this sum is negative"). The only way to get there on
    /// an unmuted channel is pulse 1 with shift 0, where the ones'-complement
    /// change amount is `-period - 1` and the sum is `-1`. That is the `$08`
    /// write games use to fully disable the sweep; wrapping it to `$FFFF`
    /// instead made the `> $7FF` rule mute pulse 1 for as long as the write
    /// stood. Saturating arithmetic is the clamp, and for every non-negative
    /// sum it yields the same value the wrapping form did.
    fn sweep_target(&self) -> u16 {
        let shifted = self.timer_period >> self.sweep_shift;
        if self.sweep_negate {
            if self.is_pulse1 {
                self.timer_period.saturating_sub(shifted).saturating_sub(1)
            } else {
                self.timer_period.saturating_sub(shifted)
            }
        } else {
            self.timer_period.wrapping_add(shifted)
        }
    }

    /// Sweep mute: timer < 8 OR target > $7FF.
    #[must_use]
    pub fn muted(&self) -> bool {
        self.timer_period < 8 || self.sweep_target() > 0x7FF
    }

    /// Per-cycle output volume (0..=15).
    #[must_use]
    pub fn output(&self) -> u8 {
        if self.length.count == 0
            || DUTY_TABLE[self.duty as usize][self.step as usize] == 0
            || self.muted()
        {
            0
        } else {
            self.envelope.output()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_ctrl_sets_duty_and_envelope_period() {
        let mut p = Pulse::new(true);
        p.write_ctrl(0b1011_0101); // duty=2, halt=1, const=1, period=5
        assert_eq!(p.duty, 2);
        // Halt is deferred: latched in `new_halt`, promoted to `halt` by
        // `LengthCounter::reload` (after the half-frame clock).
        assert!(p.length.new_halt);
        p.length.reload();
        assert!(p.length.halt);
        assert!(p.envelope.loop_flag);
        assert!(p.envelope.constant);
        assert_eq!(p.envelope.volume_or_period, 5);
    }

    #[test]
    fn timer_underflow_advances_duty_step() {
        let mut p = Pulse::new(true);
        p.timer_period = 1;
        p.timer = 0;
        p.clock_timer();
        assert_eq!(p.step, 1);
    }

    #[test]
    fn pulse1_sweep_negation_is_ones_complement() {
        let mut p = Pulse::new(true);
        p.timer_period = 0x100;
        p.sweep_negate = true;
        p.sweep_shift = 1;
        // shifted = 0x80; 0x100 - 0x80 - 1 = 0x7F.
        assert_eq!(p.sweep_target(), 0x7F);
    }

    #[test]
    fn pulse2_sweep_negation_is_twos_complement() {
        let mut p = Pulse::new(false);
        p.timer_period = 0x100;
        p.sweep_negate = true;
        p.sweep_shift = 1;
        // 0x100 - 0x80 = 0x80.
        assert_eq!(p.sweep_target(), 0x80);
    }

    /// The `$4001 = $08` idiom (negate on, shift 0) must NOT mute pulse 1.
    ///
    /// NESdev "APU Sweep": the target period is the current period plus the
    /// change amount, "clamped to zero if this sum is negative", and writing
    /// `$08` is the documented way to *fully disable* the sweep unit precisely
    /// because it keeps the target from exceeding `$7FF`. With shift 0 the
    /// ones'-complement change amount is `-period - 1`, so the sum is `-1`,
    /// which clamps to 0. Unclamped 16-bit arithmetic instead wraps it to
    /// `$FFFF`, which is `> $7FF` and mutes the channel. Core audit ledger T-01.
    #[test]
    fn pulse1_negate_shift0_clamps_to_zero_and_does_not_mute() {
        let mut p = Pulse::new(true);
        p.write_sweep(0x08); // negate on, shift 0, sweep disabled
        p.timer_period = 0x100;
        assert_eq!(p.sweep_target(), 0, "negative target clamps to zero");
        assert!(!p.muted(), "$4001=$08 must leave pulse 1 audible");
    }

    /// Pulse 2 (two's complement) reaches exactly 0 on the same idiom; it was
    /// never affected, and must stay that way.
    #[test]
    fn pulse2_negate_shift0_targets_zero_and_does_not_mute() {
        let mut p = Pulse::new(false);
        p.write_sweep(0x08);
        p.timer_period = 0x100;
        assert_eq!(p.sweep_target(), 0);
        assert!(!p.muted());
    }

    /// The clamp changes nothing when the sum is non-negative, which for
    /// pulse 1 is every shift >= 1 at every period >= 8 (the only periods that
    /// are not already muted by the `period < 8` rule).
    #[test]
    fn pulse1_negate_clamp_is_inert_for_nonzero_shift() {
        let mut p = Pulse::new(true);
        for shift in 1..=7u8 {
            for period in 8..=0x7FFu16 {
                p.write_sweep(0x08 | shift);
                p.timer_period = period;
                let expect = period - (period >> shift) - 1;
                assert_eq!(p.sweep_target(), expect, "shift {shift} period {period:#x}");
            }
        }
    }

    #[test]
    fn sweep_mutes_when_period_too_low() {
        let mut p = Pulse::new(true);
        p.timer_period = 7;
        assert!(p.muted());
        p.timer_period = 8;
        assert!(!p.muted());
    }

    #[test]
    fn sweep_mutes_when_target_above_7ff() {
        let mut p = Pulse::new(true);
        p.timer_period = 0x780;
        p.sweep_negate = false;
        p.sweep_shift = 1; // target = 0x780 + 0x3C0 = 0xB40 > $7FF
        assert!(p.muted());
    }

    #[test]
    fn output_zero_when_length_zero() {
        let mut p = Pulse::new(true);
        p.length.count = 0;
        p.envelope.constant = true;
        p.envelope.volume_or_period = 15;
        assert_eq!(p.output(), 0);
    }

    #[test]
    fn timer_hi_write_resets_duty_phase_not_divider() {
        // NESdev "APU Pulse": writing $4003/$4007 resets the duty sequencer
        // phase to step 0 but does NOT reset the timer divider.
        let mut p = Pulse::new(true);
        p.step = 5;
        p.timer = 42;
        p.write_timer_hi(0x03);
        assert_eq!(p.step, 0, "duty sequencer phase must reset to 0");
        assert_eq!(p.timer, 42, "timer divider must be preserved");
        assert!(p.envelope.start, "envelope restart flag must be set");
    }

    #[test]
    fn length_load_only_when_enabled() {
        let mut p = Pulse::new(true);
        p.length.enabled = false;
        p.write_timer_hi(0x08);
        // The load is deferred; resolve it (no half-frame clock in between, so
        // `reload` applies it in-cycle). A disabled channel still ignores it.
        p.length.reload();
        assert_eq!(p.length.count, 0);
        p.length.enabled = true;
        p.write_timer_hi(0x08);
        p.length.reload();
        assert_ne!(p.length.count, 0);
    }
}
