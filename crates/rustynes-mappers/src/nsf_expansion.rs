//! NSF expansion-audio synthesis routing (v1.7.0 "Forge", Workstream G2/G3).
//!
//! Classic `.nsf` files may declare on-cart expansion audio in the `$07B`
//! expansion bitfield. The synthesis cores for every NES expansion chip
//! already exist and are battle-tested for cartridge playback:
//!
//! | Bit | Chip          | Synth core (reused verbatim)               |
//! |-----|---------------|--------------------------------------------|
//! | 0   | VRC6          | [`crate::m024_vrc6`] `Vrc6Pulse` / `Vrc6Saw`  |
//! | 1   | VRC7 (OPLL)   | [`rustynes_apu::Opll`]                      |
//! | 2   | FDS           | [`crate::fds`] `FdsAudio`                   |
//! | 3   | MMC5          | [`crate::m005_mmc5`] `Mmc5Audio`                 |
//! | 4   | Namco 163     | [`crate::m019_namco163`] `Namco163Audio`          |
//! | 5   | Sunsoft 5B    | [`crate::m069_sunsoft_fme7`] `Sunsoft5BAudio`         |
//!
//! This module does **not** reimplement any synthesis. It is a thin router:
//! it owns instances of the existing cores, forwards the NSF register-window
//! writes to them (the same register addresses the cartridge mappers decode),
//! clocks them on the master timebase, and sums their outputs into one signed
//! sample for the bus's external-audio mix. The bit-for-bit synthesis math is
//! identical to the cartridge path, so an NSF that drives, e.g., a VRC6 tune
//! produces the same audio a VRC6 cartridge would.
//!
//! Determinism / oracle contract: this state is constructed **only** for NSF
//! files (`NsfMapper`), and only when the expansion bitfield requests a chip.
//! It is never reachable from any cartridge ROM in the AccuracyCoin / blargg /
//! kevtris oracle, so it cannot perturb existing audio. When the `mapper-audio`
//! feature is off, every core's `clock`/`mix`/`output` is a feature-off no-op
//! shim (silence), matching the cartridge feature-off behaviour.

// These match the allow-set the owning synth modules already carry: the
// small register-bit unpackers trip `missing_const_for_fn`/`const fn`
// suggestions that don't change behaviour, the audio mix biasing casts a
// clamped `i32` to `i16` (always in range by construction), and the
// per-chip write/clock fan-out is a readable `let mut handled = false; if ..`
// sequence rather than an expression.
#![allow(
    clippy::missing_const_for_fn,
    clippy::cast_possible_truncation,
    clippy::useless_let_if_seq,
    clippy::doc_markdown
)]

use crate::fds::FdsAudio;
use crate::m005_mmc5::{MMC5_AUDIO_FRAME_DIVIDER, Mmc5Audio};
use crate::m019_namco163::Namco163Audio;
use crate::m024_vrc6::{VRC6_MIX_SCALE, Vrc6, Vrc6Pulse, Vrc6Saw};
use crate::m069_sunsoft_fme7::Sunsoft5BAudio;
use crate::m085_vrc7::VRC7_V2_TAIL_LEN;
use crate::mapper::MapperError;
use alloc::boxed::Box;
use alloc::vec::Vec;

/// Expansion-bitfield bit positions in NSF header byte `$07B`.
const EXP_VRC6: u8 = 0x01;
const EXP_VRC7: u8 = 0x02;
pub(crate) const EXP_FDS: u8 = 0x04;
const EXP_MMC5: u8 = 0x08;
const EXP_N163: u8 = 0x10;
const EXP_5B: u8 = 0x20;

/// VRC6 audio sub-state: the two pulse channels + sawtooth + the `$9003`
/// global control byte (halt + frequency-scale shift). Mirrors the live
/// state the [`crate::m024_vrc6`] `Vrc6` mapper keeps; the clock/output math
/// is reused verbatim from that mapper's channel cores.
#[derive(Default)]
struct Vrc6Exp {
    audio_ctrl: u8,
    pulse1: Vrc6Pulse,
    pulse2: Vrc6Pulse,
    saw: Vrc6Saw,
}

impl Vrc6Exp {
    /// The `$9003`-derived frequency-scale right-shift (0 / 4 / 8), matching
    /// `Vrc6::effective_period_*`.
    fn shift(&self) -> u8 {
        match (self.audio_ctrl >> 1) & 0x03 {
            0 => 0,
            1 => 4,
            _ => 8,
        }
    }

    fn clock(&mut self) {
        // `$9003` bit 0 = halt-all.
        if (self.audio_ctrl & 0x01) != 0 {
            return;
        }
        let shift = self.shift();
        let saved = (self.pulse1.period, self.pulse2.period, self.saw.period);
        self.pulse1.period >>= shift;
        self.pulse2.period >>= shift;
        self.saw.period >>= shift;
        self.pulse1.clock();
        self.pulse2.clock();
        self.saw.clock();
        self.pulse1.period = saved.0;
        self.pulse2.period = saved.1;
        self.saw.period = saved.2;
    }

    /// Same mix as `Vrc6::mix_audio`: linear sum of the three channels,
    /// centred and scaled by the shared [`VRC6_MIX_SCALE`] factor (v2.1.6; see
    /// `Vrc6::mix_audio` and `docs/apu-2a03.md` §Expansion-audio levels).
    /// Referencing the SAME const as the cartridge path keeps this
    /// bit-identical to it, so an NSF VRC6 tune is level-matched to a VRC6
    /// cartridge and the two mixers can never drift.
    fn mix(&self) -> i16 {
        let p1 = i16::from(self.pulse1.output());
        let p2 = i16::from(self.pulse2.output());
        let saw = i16::from(self.saw.output());
        ((p1 + p2 + saw) - 30) * VRC6_MIX_SCALE
    }

    fn write(&mut self, addr: u16, value: u8) {
        match addr & 0xF003 {
            0x9000 => self.pulse1.ctrl = value,
            0x9001 => self.pulse1.period = (self.pulse1.period & 0x0F00) | u16::from(value),
            0x9002 => {
                self.pulse1.period = (self.pulse1.period & 0x00FF) | (u16::from(value & 0x0F) << 8);
                self.pulse1.enabled = (value & 0x80) != 0;
                if !self.pulse1.enabled {
                    self.pulse1.step = 0;
                }
            }
            0x9003 => self.audio_ctrl = value,
            0xA000 => self.pulse2.ctrl = value,
            0xA001 => self.pulse2.period = (self.pulse2.period & 0x0F00) | u16::from(value),
            0xA002 => {
                self.pulse2.period = (self.pulse2.period & 0x00FF) | (u16::from(value & 0x0F) << 8);
                self.pulse2.enabled = (value & 0x80) != 0;
                if !self.pulse2.enabled {
                    self.pulse2.step = 0;
                }
            }
            0xB000 => self.saw.rate = value & 0x3F,
            0xB001 => self.saw.period = (self.saw.period & 0x0F00) | u16::from(value),
            0xB002 => {
                self.saw.period = (self.saw.period & 0x00FF) | (u16::from(value & 0x0F) << 8);
                self.saw.enabled = (value & 0x80) != 0;
                if !self.saw.enabled {
                    self.saw.step = 0;
                    self.saw.acc = 0;
                }
            }
            _ => {}
        }
    }
}

/// MMC5 audio sub-state for NSF. Reuses the [`Mmc5Audio`] core directly so the
/// pulse + PCM synthesis is identical to the cartridge path (Workstream G3).
/// The envelope / length clocks come from the chip's own M2/7424 frame
/// divider ([`Mmc5Audio::clock_frame_divider`], v3.7.4 AO-1), advanced from
/// [`Self::clock`] exactly as a cartridge MMC5 advances it, and never from the
/// 2A03 frame sequencer (before v3.7.4 the NSF mapper fanned the APU's quarter
/// and half frame events in here, which followed `$4017`).
struct Mmc5Exp {
    audio: Mmc5Audio,
    /// Every-other-CPU-cycle phase for the pulse timer/duty sequencer.
    apu_phase: bool,
    /// `$5205` / `$5206`, "a hardware 8 * 8 multiplier".
    factors: [u8; 2],
    /// "$5C00-5FF5 should be RAM to emulate EXRAM while in MMC5 mode".
    exram: [u8; MMC5_EXRAM_LEN],
}

/// `$5C00-$5FF5`.
const MMC5_EXRAM_LEN: usize = 0x3F6;

impl Default for Mmc5Exp {
    fn default() -> Self {
        Self {
            audio: Mmc5Audio::default(),
            apu_phase: false,
            factors: [0; 2],
            exram: [0; MMC5_EXRAM_LEN],
        }
    }
}

impl Mmc5Exp {
    /// A byte of the RAM or the product, `None` elsewhere.
    fn read(&self, addr: u16) -> Option<u8> {
        match addr {
            0x5205 | 0x5206 => {
                let product = u16::from(self.factors[0]) * u16::from(self.factors[1]);
                Some(product.to_le_bytes()[usize::from(addr - 0x5205)])
            }
            0x5C00..=0x5FF5 => Some(self.exram[usize::from(addr - 0x5C00)]),
            _ => None,
        }
    }

    fn clock(&mut self) {
        self.apu_phase = !self.apu_phase;
        if self.apu_phase {
            self.audio.pulse1.clock_timer();
            self.audio.pulse2.clock_timer();
        }
        self.audio.clock_frame_divider();
    }

    /// Same mix as `Mmc5::mix_audio`: both call [`Mmc5Audio::mix`] (two
    /// pulses + the 8-bit PCM DAC, biased towards zero, on the shared
    /// `MMC5_PULSE_SCALE` / `MMC5_PCM_SCALE` /
    /// `MMC5_MIX_BIAS` levels), so an NSF MMC5 tune is level-matched to an
    /// MMC5 cartridge and the two mixers can never drift.
    fn mix(&self) -> i16 {
        self.audio.mix()
    }

    fn write(&mut self, addr: u16, value: u8) {
        match addr {
            0x5000 => self.audio.pulse1.write_ctrl(value),
            0x5002 => self.audio.pulse1.write_timer_lo(value),
            0x5003 => self.audio.pulse1.write_timer_hi(value),
            0x5004 => self.audio.pulse2.write_ctrl(value),
            0x5006 => self.audio.pulse2.write_timer_lo(value),
            0x5007 => self.audio.pulse2.write_timer_hi(value),
            0x5010 => self.audio.pcm_ctrl = value,
            // v3.7.4 (AO-2): 8 bits, write mode only, and a `$00` leaves the
            // DAC where it was. The trip it latches never reaches a CPU: the
            // NSF mapper's IRQ line is its play timer's, and an NSF has no
            // `$5010` read port or read-mode `$8000-$BFFF` feed.
            0x5011 => self.audio.write_pcm_data(value),
            0x5015 => {
                self.audio.pulse1.set_length_enabled((value & 0x01) != 0);
                self.audio.pulse2.set_length_enabled((value & 0x02) != 0);
            }
            0x5205 | 0x5206 => self.factors[usize::from(addr - 0x5205)] = value,
            0x5C00..=0x5FF5 => self.exram[usize::from(addr - 0x5C00)] = value,
            _ => {}
        }
    }

    /// `$5015` status read: bit 0/1 = pulse 1/2 length > 0.
    fn status(&self) -> u8 {
        let mut v = 0u8;
        if self.audio.pulse1.length > 0 {
            v |= 0x01;
        }
        if self.audio.pulse2.length > 0 {
            v |= 0x02;
        }
        v
    }
}

/// Bundle of expansion synth cores requested by an NSF's `$07B` bitfield.
///
/// Constructed by [`NsfExpansion::from_bits`]; only the chips whose bit is set
/// are allocated. Each per-CPU-cycle [`Self::clock`] call advances all present
/// cores (the MMC5's frame divider included, v3.7.4), and [`Self::mix`] sums
/// their outputs.
pub(crate) struct NsfExpansion {
    vrc6: Option<Box<Vrc6Exp>>,
    vrc7: Option<Vrc7Exp>,
    fds: Option<Box<FdsAudio>>,
    mmc5: Option<Box<Mmc5Exp>>,
    n163: Option<Box<Namco163Audio>>,
    s5b: Option<Box<Sunsoft5BAudio>>,
}

/// VRC7 (OPLL) sub-state: the cartridge's own sound path
/// ([`crate::m085_vrc7::Vrc7Fm`]) behind the NSF's `$9010` / `$9030` / `$E000`
/// writes. Without `mapper-audio` it decodes the writes and makes no sound.
struct Vrc7Exp {
    #[cfg(feature = "mapper-audio")]
    fm: crate::m085_vrc7::Vrc7Fm,
    addr_latch: u8,
    /// `$E000` bit 6.
    silenced: bool,
}

impl Vrc7Exp {
    fn new() -> Self {
        Self {
            #[cfg(feature = "mapper-audio")]
            fm: crate::m085_vrc7::Vrc7Fm::new(),
            addr_latch: 0,
            silenced: false,
        }
    }

    fn write(&mut self, addr: u16, value: u8) {
        // Both are "disregarded" while silenced (`nesdev_wiki/VRC7_audio.xhtml`).
        if self.silenced {
            return;
        }
        // $9010 = OPLL register address latch; $9030 = data write.
        match addr & 0xF030 {
            0x9010 => self.addr_latch = value,
            0x9030 => {
                #[cfg(feature = "mapper-audio")]
                self.fm.write_reg(self.addr_latch, value);
            }
            _ => {}
        }
    }

    /// `$E000` bit 6, as [`crate::Vrc7`] does it. The other bits are the
    /// cartridge's mirroring and WRAM enable, which an NSF does not have.
    fn write_silence(&mut self, value: u8) {
        self.silenced = value & 0x40 != 0;
        if self.silenced {
            self.addr_latch = 0;
            #[cfg(feature = "mapper-audio")]
            self.fm.silence();
        }
    }

    #[cfg_attr(
        not(feature = "mapper-audio"),
        allow(clippy::needless_pass_by_ref_mut, clippy::unused_self)
    )]
    fn clock(&mut self) {
        #[cfg(feature = "mapper-audio")]
        self.fm.clock(self.silenced);
    }

    #[cfg_attr(not(feature = "mapper-audio"), allow(clippy::unused_self))]
    fn mix(&self) -> i32 {
        #[cfg(feature = "mapper-audio")]
        return self.fm.mix();
        #[cfg(not(feature = "mapper-audio"))]
        0
    }
}

impl NsfExpansion {
    /// Build the requested chips from the NSF `$07B` expansion bitfield.
    /// Returns `None` when no expansion-audio bit is set (the common case),
    /// so a base-2A03 NSF carries no extra state and stays byte-identical.
    pub(crate) fn from_bits(expansion: u8) -> Option<Self> {
        if expansion & (EXP_VRC6 | EXP_VRC7 | EXP_FDS | EXP_MMC5 | EXP_N163 | EXP_5B) == 0 {
            return None;
        }
        Some(Self {
            vrc6: (expansion & EXP_VRC6 != 0).then(|| Box::new(Vrc6Exp::default())),
            vrc7: (expansion & EXP_VRC7 != 0).then(Vrc7Exp::new),
            fds: (expansion & EXP_FDS != 0).then(|| Box::new(FdsAudio::default())),
            mmc5: (expansion & EXP_MMC5 != 0).then(|| Box::new(Mmc5Exp::default())),
            n163: (expansion & EXP_N163 != 0).then(|| Box::new(Namco163Audio::default())),
            s5b: (expansion & EXP_5B != 0).then(|| Box::new(Sunsoft5BAudio::default())),
        })
    }

    /// Route a CPU write to whichever expansion chip owns the address. The
    /// NSF mapper calls this for the chips' register windows; an address no
    /// chip claims is ignored. Returns `true` when an expansion chip handled
    /// the address (so the NSF mapper can suppress its default handling for
    /// overlapping windows like FDS `$4023` / MMC5 `$5xxx`).
    pub(crate) fn cpu_write(&mut self, addr: u16, value: u8) -> bool {
        // A chip alone answers its mirrors too, as on its cartridges. Of several, some have
        // their ports in another's mirrors, or in an FDS tune's RAM, so each has only the
        // addresses the page lists: "many NSF players only support the lowest address,
        // which avoids these conflicts" (v3.8.3).
        let several = self.presence_bits().count_ones() > 1;
        if several
            && !matches!(
                addr,
                0x4000..=0x5FFF
                    | 0x9000..=0x9003
                    | 0x9010
                    | 0x9030
                    | 0xA000..=0xA002
                    | 0xB000..=0xB002
                    | 0xC000
                    | 0xE000
                    | 0xF800
            )
        {
            return false;
        }
        let mut handled = false;
        if let Some(vrc7) = self.vrc7.as_mut()
            && matches!(addr & 0xF030, 0x9010 | 0x9030)
        {
            vrc7.write(addr, value);
            handled = true;
        }
        // `nesdev_wiki/NSF.xhtml`: "writing $E000 with bit 6 set will silence"
        // the VRC7; "an emulator may wish to ignore writes to $E000 ... if 5B
        // is also present", whose data port it is.
        if addr == 0xE000
            && self.s5b.is_none()
            && let Some(vrc7) = self.vrc7.as_mut()
        {
            vrc7.write_silence(value);
            handled = true;
        }
        if let Some(vrc6) = self.vrc6.as_mut()
            && matches!(addr & 0xF000, 0x9000 | 0xA000 | 0xB000)
            && !(several && matches!(addr, 0x9010 | 0x9030))
        {
            vrc6.write(addr, value);
            handled = true;
        }
        if let Some(fds) = self.fds.as_mut()
            && (0x4040..=0x408A).contains(&addr)
        {
            fds.write_reg(addr, value);
            handled = true;
        }
        if let Some(mmc5) = self.mmc5.as_mut()
            && matches!(addr, 0x5000..=0x5015 | 0x5205..=0x5206 | 0x5C00..=0x5FF5)
        {
            mmc5.write(addr, value);
            handled = true;
        }
        if let Some(n163) = self.n163.as_mut() {
            match addr {
                0x4800..=0x4FFF => {
                    n163.write_data_port(value);
                    handled = true;
                }
                0xF800..=0xFFFF => {
                    n163.write_addr_port(value);
                    handled = true;
                }
                _ => {}
            }
        }
        if let Some(s5b) = self.s5b.as_mut() {
            match addr {
                0xC000..=0xDFFF => {
                    s5b.write_addr(value);
                    handled = true;
                }
                0xE000..=0xFFFF if !(several && addr == 0xF800) => {
                    s5b.write_data(value);
                    handled = true;
                }
                _ => {}
            }
        }
        handled
    }

    /// What [`Self::cpu_read`] would answer, the Namco 163's address left where it is.
    pub(crate) fn cpu_peek(&mut self, addr: u16) -> Option<u8> {
        match self.n163.as_ref() {
            Some(n163) if (0x4800..=0x4FFF).contains(&addr) => Some(n163.peek_data_port()),
            _ => self.cpu_read(addr),
        }
    }

    /// Route a CPU read to an expansion chip that exposes a readable port.
    /// Returns `Some(byte)` only for the (few) expansion read ports;
    /// everything else is left to the NSF mapper.
    pub(crate) fn cpu_read(&mut self, addr: u16) -> Option<u8> {
        if let Some(n163) = self.n163.as_mut()
            && (0x4800..=0x4FFF).contains(&addr)
        {
            return Some(n163.read_data_port());
        }
        if let Some(mmc5) = self.mmc5.as_ref() {
            if addr == 0x5015 {
                return Some(mmc5.status());
            }
            if let Some(byte) = mmc5.read(addr) {
                return Some(byte);
            }
        }
        self.fds.as_ref().and_then(|fds| fds.read_port(addr))
    }

    /// Whether [`Self::cpu_read`] answers `addr`, without the read's side effect.
    pub(crate) fn drives_read(&self, addr: u16) -> bool {
        (self.n163.is_some() && (0x4800..=0x4FFF).contains(&addr))
            || (self.mmc5.is_some() && matches!(addr, 0x5015 | 0x5205..=0x5206 | 0x5C00..=0x5FF5))
            || self
                .fds
                .as_ref()
                .is_some_and(|fds| fds.read_port(addr).is_some())
    }

    /// Advance every present chip by one CPU cycle.
    pub(crate) fn clock(&mut self) {
        if let Some(c) = self.vrc6.as_mut() {
            c.clock();
        }
        if let Some(c) = self.vrc7.as_mut() {
            c.clock();
        }
        if let Some(c) = self.fds.as_mut() {
            c.clock();
        }
        if let Some(c) = self.mmc5.as_mut() {
            c.clock();
        }
        if let Some(c) = self.n163.as_mut() {
            c.clock();
        }
        if let Some(c) = self.s5b.as_mut() {
            c.clock();
        }
    }

    /// Sum every live expansion chip into one sample.
    ///
    /// **`i32`, and no longer clamped, as of v2.2.3 (A1).** It used to return
    /// `i16` and `clamp` into it, which was harmless while every chip fitted —
    /// but the calibrated Sunsoft 5B reaches ~71 k at full scale (three tones
    /// at volume 15), so an NSF 5B tune would have CLIPPED where the identical
    /// cartridge 5B path does not. The whole point of `nsf_expansion` is that
    /// an NSF tune sounds bit-for-bit like the cartridge, so the clamp had to
    /// go with the widening rather than silently diverge the two paths.
    pub(crate) fn mix(&mut self) -> i32 {
        let mut sum: i32 = 0;
        if let Some(c) = self.vrc6.as_ref() {
            sum += i32::from(c.mix());
        }
        if let Some(c) = self.vrc7.as_ref() {
            sum += c.mix();
        }
        if let Some(c) = self.fds.as_ref() {
            sum += i32::from(c.output());
        }
        if let Some(c) = self.mmc5.as_ref() {
            sum += i32::from(c.mix());
        }
        if let Some(c) = self.n163.as_mut() {
            sum += i32::from(c.mix());
        }
        if let Some(c) = self.s5b.as_ref() {
            // No conversion: `Sunsoft5BAudio::mix` returns i32 as of v2.2.3 (A1),
            // because the calibrated 5B level overflows i16 at full scale.
            sum += c.mix();
        }
        sum
    }

    /// The chips' part of an NSF save state (v3 of `NsfMapper::save_state`): which
    /// ones there are, then each one's state in the order of the bits, as its
    /// cartridge board writes it plus what that board keeps elsewhere.
    ///
    /// | Chip | Bytes |
    /// |------|-------|
    /// | VRC6 | `$9003`, two pulses (7 each), saw (8) |
    /// | VRC7 | `$9010` latch, `$E000` bit 6, synthesizer present, and the synthesizer |
    /// | FDS  | [`FdsAudio::write_tail`], the latched volume gain |
    /// | MMC5 | [`Mmc5Audio::write_tail`], frame divider (2), pulse phase, `$5205-$5206`, RAM |
    /// | N163, 5B | their `write_tail` |
    ///
    /// Up to v3.7.6 only the first byte was saved and a load rebuilt the chips, so a
    /// state, a rewind step and every run-ahead frame lost the notes playing and the
    /// registers behind them.
    pub(crate) fn save_state(&self, out: &mut Vec<u8>) {
        out.push(self.presence_bits());
        if let Some(c) = &self.vrc6 {
            out.push(c.audio_ctrl);
            Vrc6::write_pulse(out, &c.pulse1);
            Vrc6::write_pulse(out, &c.pulse2);
            Vrc6::write_saw(out, &c.saw);
        }
        if let Some(c) = &self.vrc7 {
            out.push(c.addr_latch);
            out.push(u8::from(c.silenced));
            out.push(u8::from(cfg!(feature = "mapper-audio")));
            #[cfg(feature = "mapper-audio")]
            c.fm.write_state(out);
        }
        if let Some(c) = &self.fds {
            c.write_tail(out);
            out.push(c.latched_gain());
        }
        if let Some(c) = &self.mmc5 {
            c.audio.write_tail(out);
            out.extend_from_slice(&c.audio.frame_divider.to_le_bytes());
            out.push(u8::from(c.apu_phase));
            out.extend_from_slice(&c.factors);
            out.extend_from_slice(&c.exram);
        }
        if let Some(c) = &self.n163 {
            c.write_tail(out);
        }
        if let Some(c) = &self.s5b {
            c.write_tail(out);
        }
    }

    /// The chips as [`Self::save_state`] wrote them at the start of `src`, and how
    /// many bytes that took. Takes chips of the caller's making and gives them back
    /// only when all of `src` was good, so no running chip can be left half changed.
    pub(crate) fn load_state(mut self, src: &[u8]) -> Result<(Self, usize), MapperError> {
        let mut at = 0;
        let mut take = |len: usize| {
            let part = src.get(at..at + len).ok_or(MapperError::WrongLength {
                expected: at + len,
                got: src.len(),
            });
            at += len;
            part
        };
        let present = take(1)?[0];
        if present != self.presence_bits() {
            return Err(crate::nsf::wrong_chips(present, self.presence_bits()));
        }
        if let Some(c) = &mut self.vrc6 {
            c.audio_ctrl = take(1)?[0];
            Vrc6::read_pulse(take(7)?, &mut c.pulse1);
            Vrc6::read_pulse(take(7)?, &mut c.pulse2);
            c.saw = Vrc6::read_saw(*take(8)?.first_chunk().expect("eight bytes"))?;
        }
        if let Some(c) = &mut self.vrc7 {
            let head = take(3)?;
            c.addr_latch = head[0];
            c.silenced = head[1] != 0;
            if head[2] != 0 {
                let synthesizer = take(VRC7_V2_TAIL_LEN)?;
                // A build without the sound has nowhere to put it.
                #[cfg(feature = "mapper-audio")]
                c.fm.read_state(synthesizer)?;
                #[cfg(not(feature = "mapper-audio"))]
                let _ = synthesizer;
            }
        }
        if let Some(c) = &mut self.fds {
            c.read_tail(take(FdsAudio::TAIL_LEN)?)?;
            c.set_latched_gain(take(1)?[0]);
        }
        if let Some(c) = &mut self.mmc5 {
            c.audio.read_tail(take(Mmc5Audio::TAIL_LEN)?)?;
            let divider = take(2)?;
            c.audio.frame_divider = u16::from_le_bytes([divider[0], divider[1]]);
            if c.audio.frame_divider >= MMC5_AUDIO_FRAME_DIVIDER {
                return Err(MapperError::Invalid(alloc::format!(
                    "MMC5 audio frame divider {} is past its end",
                    c.audio.frame_divider
                )));
            }
            c.apu_phase = take(1)?[0] != 0;
            c.factors.copy_from_slice(take(2)?);
            c.exram.copy_from_slice(take(MMC5_EXRAM_LEN)?);
        }
        if let Some(c) = &mut self.n163 {
            c.read_tail(take(Namco163Audio::TAIL_LEN)?)?;
        }
        if let Some(c) = &mut self.s5b {
            c.read_tail(take(Sunsoft5BAudio::TAIL_LEN)?)?;
        }
        Ok((self, at))
    }

    /// The presence bitfield this expansion bundle serializes — the same byte
    /// [`Self::save_state`] writes. Used by the NSF mapper's `load_state` to
    /// confirm the v2 tail's presence byte matches the chips rebuilt from the
    /// `$07B` bitfield (a self-consistency check; the byte carries no phase).
    pub(crate) fn presence_bits(&self) -> u8 {
        let mut present = 0u8;
        present |= u8::from(self.vrc6.is_some()) * EXP_VRC6;
        present |= u8::from(self.vrc7.is_some()) * EXP_VRC7;
        present |= u8::from(self.fds.is_some()) * EXP_FDS;
        present |= u8::from(self.mmc5.is_some()) * EXP_MMC5;
        present |= u8::from(self.n163.is_some()) * EXP_N163;
        present |= u8::from(self.s5b.is_some()) * EXP_5B;
        present
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_bits_none_for_base_2a03() {
        assert!(NsfExpansion::from_bits(0).is_none());
    }

    #[test]
    fn from_bits_allocates_only_requested() {
        let exp = NsfExpansion::from_bits(EXP_VRC6).expect("vrc6 present");
        assert!(exp.vrc6.is_some());
        assert!(exp.vrc7.is_none());
        assert!(exp.fds.is_none());
        assert!(exp.mmc5.is_none());
        assert!(exp.n163.is_none());
        assert!(exp.s5b.is_none());
    }

    /// `nesdev_wiki/NSF.xhtml`: "writing $E000 with bit 6 set will silence"
    /// the VRC7, and a player may ignore it "if 5B is also present", because
    /// `$E000` is the 5B's data port.
    #[cfg(feature = "mapper-audio")]
    #[test]
    fn vrc7_e000_bit_6_silences_unless_a_5b_owns_the_port() {
        let peak = |chips: u8, e000: u8| {
            let mut e = NsfExpansion::from_bits(chips).unwrap();
            for (reg, val) in [(0x30, 0x10), (0x10, 0xAD), (0x20, 0x15)] {
                e.cpu_write(0x9010, reg);
                e.cpu_write(0x9030, val);
            }
            e.cpu_write(0xE000, e000);
            (0..16_384).fold(0, |peak, _| {
                e.clock();
                peak.max(e.vrc7.as_ref().unwrap().mix().unsigned_abs())
            })
        };
        assert!(peak(EXP_VRC7, 0x80) > 0, "bit 7 does not silence");
        assert_eq!(peak(EXP_VRC7, 0x40), 0, "bit 6 does");
        assert!(peak(EXP_VRC7 | EXP_5B, 0x40) > 0, "the 5B's data port");
    }

    /// The NSF player and the cartridge are the same chip: the same writes, a
    /// silence pulse shorter than one sample and writes sent into it included,
    /// give the same samples.
    #[cfg(feature = "mapper-audio")]
    #[test]
    fn vrc7_nsf_and_cartridge_play_the_same_samples() {
        use crate::{Mapper as _, Mirroring};
        let prg = alloc::vec![0_u8; 8 * 0x2000].into_boxed_slice();
        let mut cart = crate::Vrc7::new(prg, Box::new([]), Mirroring::Vertical).unwrap();
        let mut nsf = NsfExpansion::from_bits(EXP_VRC7).unwrap();
        let note = [(0x30_u8, 0x10_u8), (0x10, 0xAD), (0x20, 0x15)];
        let pair = |(reg, val): &(u8, u8)| [(0x9010, *reg), (0x9030, *val)];
        let notes: Vec<(u16, u8)> = note.iter().flat_map(pair).collect();
        let mut script: Vec<(u32, u16, u8)> = Vec::new();
        let mut at = |cycle: u32, writes: &[(u16, u8)]| {
            script.extend(writes.iter().map(|&(addr, value)| (cycle, addr, value)));
        };
        at(0, &notes);
        at(40_000, &[(0xE000, 0x40)]);
        at(40_005, &[(0x9010, 0x20)]); // disregarded
        at(40_010, &[(0xE000, 0x00)]);
        at(40_015, &[(0x9030, 0x15)]); // so this is register $00
        at(60_000, &notes);
        at(80_000, &[(0xE000, 0x40)]);
        at(90_000, &notes); // disregarded
        at(95_000, &[(0xE000, 0x80)]);
        at(100_000, &notes);
        let (mut silent, mut heard) = (0, 0);
        for cycle in 0..120_000_u32 {
            for &(_, addr, value) in script.iter().filter(|w| w.0 == cycle) {
                cart.cpu_write(addr, value);
                nsf.cpu_write(addr, value);
            }
            cart.notify_cpu_cycle();
            nsf.clock();
            let sample = nsf.mix();
            assert_eq!(sample, cart.mix_audio(), "cycle {cycle}");
            if (40_000..60_000).contains(&cycle) || (80_000..100_000).contains(&cycle) {
                assert_eq!(sample, 0, "silenced, and no note since: cycle {cycle}");
                silent += 1;
            } else {
                heard += u32::from(sample != 0);
            }
        }
        assert!(silent == 40_000 && heard > 40_000, "fixture: {heard} heard");
    }

    #[test]
    fn vrc6_write_then_clock_produces_signal() {
        let mut exp = NsfExpansion::from_bits(EXP_VRC6).expect("vrc6");
        // Pulse 1: max volume, ignore-duty, short period, enabled.
        assert!(exp.cpu_write(0x9000, 0x8F)); // ctrl: ignore-duty + vol 15
        assert!(exp.cpu_write(0x9001, 0x04)); // period lo
        assert!(exp.cpu_write(0x9002, 0x80)); // period hi + enable
        // Clock a bunch; with ignore-duty + enable, output is a constant 15.
        for _ in 0..64 {
            exp.clock();
        }
        // mix = ((15 + 0 + 0) - 30) * 256 = -3840 (non-silent).
        assert_ne!(exp.mix(), 0);
    }

    #[test]
    fn mmc5_status_reports_length() {
        let mut exp = NsfExpansion::from_bits(EXP_MMC5).expect("mmc5");
        // Enable pulse-1 length, then load a length via $5003.
        exp.cpu_write(0x5015, 0x01);
        exp.cpu_write(0x5003, 0x08); // length index 1 -> table[1] = 254
        assert_eq!(exp.cpu_read(0x5015), Some(0x01));
    }

    /// v3.7.4 (AO-1): an NSF MMC5 runs on the same M2/7424 frame clock as
    /// the cartridge, not on the 2A03 frame sequencer. Length index 3 (= 2)
    /// expires on the second divider tick, clocked by `clock` alone.
    #[test]
    fn mmc5_length_expires_on_the_m2_divider_without_frame_events() {
        use crate::m005_mmc5::MMC5_AUDIO_FRAME_DIVIDER;
        let mut exp = NsfExpansion::from_bits(EXP_MMC5).expect("mmc5");
        exp.cpu_write(0x5015, 0x01);
        exp.cpu_write(0x5000, 0x00); // halt 0
        exp.cpu_write(0x5002, 0x10);
        exp.cpu_write(0x5003, 3 << 3); // length index 3 -> 2
        for _ in 0..MMC5_AUDIO_FRAME_DIVIDER - 1 {
            exp.clock();
        }
        assert_eq!(
            exp.cpu_read(0x5015),
            Some(0x01),
            "no tick before cycle 7424"
        );
        exp.clock();
        assert_eq!(exp.cpu_read(0x5015), Some(0x01), "first tick: length 1");
        for _ in 0..MMC5_AUDIO_FRAME_DIVIDER {
            exp.clock();
        }
        assert_eq!(exp.cpu_read(0x5015), Some(0x00), "second tick: length 0");
    }

    /// v3.7.4 (AO-2): the NSF MMC5 PCM shares the cartridge rules through the
    /// shared [`Mmc5Audio`] core: `$5011` is 8 bits wide, a `$00` write leaves
    /// the DAC where it was, and read mode no longer silences the DAC.
    #[test]
    fn mmc5_pcm_is_eight_bit_and_a_zero_write_keeps_the_dac() {
        use crate::m005_mmc5::MMC5_PCM_SCALE;
        let mut exp = NsfExpansion::from_bits(EXP_MMC5).expect("mmc5");
        let silent = exp.mix();
        exp.cpu_write(0x5011, 0x90);
        let level = exp.mix();
        assert_eq!(level - silent, 0x90 * i32::from(MMC5_PCM_SCALE));
        exp.cpu_write(0x5011, 0x00);
        assert_eq!(exp.mix(), level, "a $00 write does not change the DAC");
        exp.cpu_write(0x5010, 0x01);
        assert_eq!(exp.mix(), level, "read mode keeps the DAC audible");
    }

    #[test]
    fn unrequested_chip_write_is_ignored() {
        // VRC6-only: an FDS register write must not be "handled".
        let mut exp = NsfExpansion::from_bits(EXP_VRC6).expect("vrc6");
        assert!(!exp.cpu_write(0x4040, 0x12));
    }

    #[test]
    fn n163_data_port_round_trips() {
        let mut exp = NsfExpansion::from_bits(EXP_N163).expect("n163");
        exp.cpu_write(0xF800, 0x05); // addr latch (no auto-inc)
        exp.cpu_write(0x4800, 0x42); // data
        assert_eq!(exp.cpu_read(0x4800), Some(0x42));
    }
}
