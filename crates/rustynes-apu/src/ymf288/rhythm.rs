//! The YMF288's rhythm unit (v3.7.5, deliverable D3): six ADPCM drums played
//! from a ROM the user supplies.
//!
//! # Sources
//!
//! The registers, levels and panning come from Yamaha's documents, which say
//! nothing about the sample format (decision D-3 in the v3.7.5 plan). The step
//! table is published: Dialogic Corporation, "Dialogic ADPCM Algorithm",
//! 00-1366-001, 1988. The rest, that is the increment, the index steps, the
//! wrapping accumulator, the ROM layout, the rates and the timing of starts and
//! stops, was **measured on a black-box emulator** (MAME 0.289, the released
//! binary) playing sample data made for this project. No emulator source was
//! read. These are facts about that emulator, not proof about the chip, so the
//! rhythm unit is BestEffort. `docs/epsm.md` ("Rhythm unit") has the details.
//!
//! One disagreement: the emulator is silent once the two levels together reach
//! 63 steps of attenuation. Yamaha prints about -47.5 dB for that setting of the
//! total level, so this model keeps going down.
//!
//! # The ROM
//!
//! RustyNES never contains, bundles or downloads Yamaha's samples (decision
//! D-1). Without them every register works and the drums are silent.

use super::Ymf288StateError;
use super::state::Codec;
use alloc::sync::Arc;

/// Size of the rhythm ROM in bytes.
pub const RHYTHM_ROM_SIZE: usize = 0x2000;

/// The user's rhythm ROM. Shared, so that cloning a chip does not copy it.
pub type RhythmRom = Arc<[u8; RHYTHM_ROM_SIZE]>;

/// ADPCM step sizes: `16 * 1.1^n`, rounded down [Dialogic 1988, table 2].
#[rustfmt::skip]
const STEP: [u16; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45,
    50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143,
    157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411,
    1552,
];

/// How the step index moves for the low three bits of a nibble.
const INDEX_STEP: [i8; 8] = [-1, -1, -1, -1, 2, 5, 7, 9];

/// Where a drum lies in the ROM, and how fast it plays.
struct Drum {
    start: u16,
    bytes: u16,
    /// Output samples per nibble: 3 (432 master cycles) or 6.
    period: u8,
}

/// In the order of `$10`'s key bits and of `$18-$1D`: bass drum, snare drum, top
/// cymbal, hi-hat, tom-tom, rim shot.
#[rustfmt::skip]
const DRUMS: [Drum; 6] = [
    Drum { start: 0x0000, bytes: 448, period: 3 },
    Drum { start: 0x01C0, bytes: 640, period: 3 },
    Drum { start: 0x0440, bytes: 5952, period: 3 },
    Drum { start: 0x1B80, bytes: 384, period: 3 },
    Drum { start: 0x1D00, bytes: 640, period: 6 },
    Drum { start: 0x1F80, bytes: 128, period: 6 },
];

/// Every drum's period divides this.
const GRID: u8 = 6;

#[derive(Clone, Copy, Debug)]
struct Voice {
    playing: bool,
    /// Nibbles decoded since the key-on.
    position: u16,
    /// 12 bits signed.
    accumulator: i16,
    index: u8,
}

impl Voice {
    const fn new() -> Self {
        Self {
            playing: false,
            position: 0,
            accumulator: 0,
            index: 0,
        }
    }

    /// Decode the next nibble, or fall silent at the end or after a stop.
    fn step(&mut self, drum: &Drum, rom: &[u8; RHYTHM_ROM_SIZE]) {
        if self.position >= drum.bytes * 2 {
            self.playing = false;
        }
        if !self.playing {
            self.accumulator = 0;
            return;
        }
        let byte = rom[usize::from(drum.start + self.position / 2)];
        let nibble = if self.position & 1 == 0 {
            byte >> 4
        } else {
            byte & 0x0F
        };
        self.position += 1;

        let magnitude = nibble & 7;
        let step = STEP[usize::from(self.index)];
        let change = (((2 * u16::from(magnitude) + 1) * step) >> 3).cast_signed();
        let sum = if nibble & 8 == 0 {
            self.accumulator + change
        } else {
            self.accumulator - change
        };
        // Twelve bits that wrap: shift out the rest and bring the sign down.
        self.accumulator = sum << 4 >> 4;
        self.index = self
            .index
            .saturating_add_signed(INDEX_STEP[usize::from(magnitude)])
            .min(48);
    }

    /// The voice's output after `attenuation` steps of 0.75 dB. The factor goes
    /// down from 15/2 to 8/2 over eight steps and then starts again at half the
    /// size; the result is rounded down to a multiple of four.
    fn level(self, attenuation: u8) -> i32 {
        let factor = 15 - i32::from(attenuation & 7);
        let product = i32::from(self.accumulator) * factor;
        debug_assert!(attenuation <= 63 + 31, "two level registers' worth");
        let shift = 1 + (attenuation >> 3);
        if attenuation < 63 {
            (product >> shift) & !3
        } else {
            // Below where the recording goes silent. Rounding down would leave
            // every negative sample at -4, however quiet, so round to zero. The
            // smallest negative values step from -4 to 0 at this boundary.
            product / (1 << shift) / 4 * 4
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Rhythm {
    rom: Option<RhythmRom>,
    voices: [Voice; 6],
    /// Output samples modulo [`GRID`]. The drums step on this fixed grid, not
    /// on one that starts with the key-on.
    grid: u8,
    /// Each drum's part of the latest sample, left then right, after its
    /// panning. Saved in parts, not as a total, so that what is heard with
    /// voices muted can be rebuilt exactly after a load (run-ahead loads a
    /// state every frame).
    parts: [[i32; 2]; 6],
}

impl Rhythm {
    pub(super) const fn new() -> Self {
        Self {
            rom: None,
            voices: [Voice::new(); 6],
            grid: 0,
            parts: [[0; 2]; 6],
        }
    }

    /// Changing the ROM silences every drum: none carries on in other data.
    pub(super) fn set_rom(&mut self, rom: Option<RhythmRom>) {
        self.rom = rom;
        self.voices = [Voice::new(); 6];
        self.parts = [[0; 2]; 6];
    }

    pub(super) fn rom(&self) -> Option<RhythmRom> {
        self.rom.clone()
    }

    /// A loaded state may hold drums that this machine has no data for.
    pub(super) fn silence_without_rom(&mut self) {
        if self.rom.is_none() {
            self.set_rom(None);
        }
    }

    /// Whether drum `number` (register order) is sounding.
    pub(super) fn playing(&self, number: usize) -> Option<bool> {
        Some(self.voices.get(number)?.playing)
    }

    pub(super) const fn has_rom(&self) -> bool {
        self.rom.is_some()
    }

    pub(super) const fn output(&self) -> [i32; 2] {
        self.audible(0)
    }

    /// [`Self::output`] without the drums whose bits are set in `muted`.
    pub(super) const fn audible(&self, muted: u8) -> [i32; 2] {
        let mut sum = [0; 2];
        let mut voice = 0;
        while voice < 6 {
            if muted >> voice & 1 == 0 {
                sum[0] += self.parts[voice][0];
                sum[1] += self.parts[voice][1];
            }
            voice += 1;
        }
        sum
    }

    /// Save or load; see the `state` module. The ROM is the user's, so it is
    /// neither written nor replaced.
    pub(super) fn visit(&mut self, c: &mut impl Codec) -> Result<(), Ymf288StateError> {
        for (voice, drum) in self.voices.iter_mut().zip(&DRUMS) {
            c.flag("drum playing", &mut voice.playing)?;
            c.u16("drum position", &mut voice.position, drum.bytes * 2)?;
            // Offset by 2048, so that the 12-bit range is 0 to 4095.
            let mut level = voice.accumulator.wrapping_add(2048).cast_unsigned();
            c.u16("drum level", &mut level, 4095)?;
            voice.accumulator = level.cast_signed().wrapping_sub(2048);
            c.u8("drum step index", &mut voice.index, 48)?;
        }
        c.u8("drum grid", &mut self.grid, GRID - 1)?;
        for side in self.parts.iter_mut().flatten() {
            // One voice at 15 / 2 of 2048.
            c.i32("drum output", side, 15_360)?;
        }
        Ok(())
    }

    /// `$10`: bits 5-0 select drums, bit 7 stops them instead of starting them.
    /// A start is silent at once and sounds from the next grid step; a stop
    /// holds the last value until then.
    ///
    /// Without a ROM there is nothing to start.
    pub(super) fn key(&mut self, data: u8) {
        if self.rom.is_none() {
            return;
        }
        for (number, voice) in self.voices.iter_mut().enumerate() {
            if (data >> number) & 1 == 0 {
                continue;
            }
            if data & 0x80 != 0 {
                voice.playing = false;
            } else {
                *voice = Voice {
                    playing: true,
                    ..Voice::new()
                };
            }
        }
    }

    /// Make the next output sample from bank A's registers.
    pub(super) fn clock(&mut self, registers: &[u8; 256]) {
        let grid = self.grid;
        self.grid = (grid + 1) % GRID;
        self.parts = [[0; 2]; 6];
        let Some(rom) = &self.rom else {
            return;
        };
        let total = !registers[0x11] & 0x3F;
        for (number, (voice, drum)) in self.voices.iter_mut().zip(&DRUMS).enumerate() {
            if grid.is_multiple_of(drum.period) {
                voice.step(drum, rom);
            }
            let control = registers[0x18 + number];
            let sample = voice.level(total + (!control & 0x1F));
            for (side, part) in self.parts[number].iter_mut().enumerate() {
                if control & (0x80 >> side) != 0 {
                    *part = sample;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
