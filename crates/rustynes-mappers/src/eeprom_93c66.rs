// SPDX-License-Identifier: GPL-3.0-or-later
//! A 93C66 Microwire serial EEPROM in its x8 organisation: 512 bytes, the
//! `ORG` pin tied to ground (v3.7.4, `T-BESTEFFORT-217-BOARDS`); and its
//! smaller sibling, the 93C56 in the x16 organisation (v3.8.0, mapper 529).
//!
//! # Sources
//!
//! Written from public documentation only; no emulator source and no HDL was
//! read:
//!
//! - `nesdev_wiki/NES_2_0_Mapper_558` fixes the part and its width: "a 93C66
//!   512-byte serial EEPROM, its "ORG" pin tied to GND, selecting a word size
//!   of 8 bits". The board's ports are mapper 558's business
//!   (`m558_yc0309.rs`); this module is the chip.
//! - Microchip's AT93C56B/AT93C66B datasheet, "2/4-Kbit Microwire Serial
//!   EEPROM, Industrial Grade" (Microchip online documentation, sections 3,
//!   4.4 and 5.1-5.7), for everything the wiki leaves to the part:
//!   - **Table 5-1, the instruction set.** Every instruction is a start bit
//!     `1`, a two-bit opcode and, in the x8 organisation, nine address bits
//!     `A8-A0`: READ `10`, WRITE `01` (then data `D7-D0`), ERASE `11`, and
//!     under opcode `00` the top two address bits select EWEN (`11`), ERAL
//!     (`10`), WRAL (`01`, then data) and EWDS (`00`); the other address bits
//!     are don't-care but "must be sent to the device".
//!   - **5.1 READ.** "A dummy bit (logic '0') precedes the initial 8-bit or
//!     16-bit data output string"; "Output data changes are synchronized with
//!     the rising edges of the SK pin"; reads are sequential while CS stays
//!     high, and "the dummy bit (Logic '0') will not be clocked out between
//!     memory locations".
//!   - **5.2 EWEN / 5.3 EWDS.** "the part automatically goes into the
//!     Erase/Write Disable (EWDS) state when power is first applied"; "An
//!     Erase/Write Enable (EWEN) instruction must be executed first before
//!     any programming instructions"; programming "remains enabled until an
//!     EWDS instruction is executed or VCC power is removed"; "The operation
//!     of the READ instruction is independent of both the EWEN and EWDS
//!     instructions".
//!   - **5.4 ERASE / 5.7 ERAL.** ERASE "programs all bits in the specified
//!     memory location to the logic '1' state"; ERAL erases all locations.
//!   - **5.5 WRITE / 5.6 WRAL.** "The self-timed programming cycle, tWP,
//!     starts after the last bit of data is received at DI pin"; section 3:
//!     "no separate erase cycle is required before write". After a
//!     programming instruction, "The DO pin outputs the Ready/Busy status of
//!     the part if CS is brought high after being kept low for a minimum of
//!     tCS"; "A logic '1' indicates that the memory location ... has been
//!     written ... and the part is ready".
//!
//! # The 93C56 in x16 (v3.8.0)
//!
//! `nesdev_wiki/NES_2_0_Mapper_529` fixes the part and its width: "The 93C56's
//! EEPROM's "ORG" pin is unconnected, indicating a 16-bit word length". The
//! datasheet above covers both parts. In x16 an instruction has eight address
//! bits, `A7-A0`, of which the 93C56's 128 words need seven (`A7` is sent and
//! ignored), the data is `D15-D0`, and the rest of the protocol is the same, so it
//! is an [`Organisation`] here and not another chip. The byte array holds each word high byte first, the order it is
//! shifted in; no source gives a save-file order for this part.
//!
//! # Modelling choices (the datasheet's analog timing, mapped onto CPU writes)
//!
//! The CPU reaches the chip only through a register latch, so every line
//! change is a whole CPU write, microseconds apart: far longer than any of
//! the part's setup, hold or output-delay figures (all at most 250 ns in
//! section 4.4). What the datasheet leaves to its timing diagrams, which the
//! online text does not describe, is chosen here and pinned by a test:
//!
//! 1. **DI is sampled on the rising edge of SK**, the edge the datasheet ties
//!    DO's changes to. An edge counts only while CS was already high: a write
//!    that raises CS and SK together does not meet the CS setup time
//!    (`tCSS`, "relative to SK"), so it starts the instruction without
//!    clocking it.
//! 2. **Leading zeros before the start bit are ignored**: the chip waits for
//!    the first `1` clocked in with CS high.
//! 3. **The self-timed programming cycle (`tWP`, 0.1-5 ms) completes at
//!    once**, when its last bit is clocked in. The datasheet's status read
//!    ("if CS is brought high after being kept low") therefore always reads
//!    ready (`1`); the busy (`0`) window is not modelled. The status output
//!    stays driven until CS falls or the next start bit is clocked in.
//! 4. **An undriven DO reads as `1`.** The pin is high-impedance with CS low
//!    (`tDF`, "CS to DO in High-impedance") and while an instruction is being
//!    shifted in; what the CPU then reads depends on the board's wiring,
//!    which the mapper 558 page does not describe. `1` is the choice: a game
//!    that polls for ready after a programming instruction the part ignored
//!    (one sent while write-disabled) is not stalled forever by it.
//! 5. **A programming instruction sent while write-disabled is ignored
//!    whole**: nothing is written and no status is armed ("The write cycle is
//!    only enabled when the part is in the Erase/Write Enable state").
//! 6. **ERAL and WRAL run at the 5 V supply**, where the datasheet allows
//!    them ("Valid only at VCC3").
//! 7. **Data and addresses are shifted most significant bit first**, the
//!    order Table 5-1 lists them in (`A8-A0`, `D7-D0`).

use alloc::{boxed::Box, vec, vec::Vec};

/// The x8 array: 512 bytes.
pub(crate) const EEPROM_93C66_LEN: usize = 512;
/// The 93C56's array: 128 words of 16 bits.
const EEPROM_93C56_LEN: usize = 256;

/// The part and how its `ORG` pin is strapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Organisation {
    /// A 93C66 as 512 x 8 (mapper 558).
    X8Of93c66,
    /// A 93C56 as 128 x 16 (mapper 529).
    X16Of93c56,
}

impl Organisation {
    const fn len(self) -> usize {
        match self {
            Self::X8Of93c66 => EEPROM_93C66_LEN,
            Self::X16Of93c56 => EEPROM_93C56_LEN,
        }
    }

    /// Address bits in an instruction: A8-A0 or A7-A0.
    const fn address_bits(self) -> u8 {
        match self {
            Self::X8Of93c66 => 9,
            Self::X16Of93c56 => 8,
        }
    }

    /// Opcode (2) plus address bits after the start bit.
    const fn command_bits(self) -> u8 {
        2 + self.address_bits()
    }

    /// Bits in one location.
    const fn data_bits(self) -> u8 {
        match self {
            Self::X8Of93c66 => 8,
            Self::X16Of93c56 => 16,
        }
    }

    const fn address_mask(self) -> u16 {
        (1 << self.address_bits()) - 1
    }
}

/// The serialised state's length, ahead of the data bytes.
const STATE_HEADER_LEN: usize = 11;

/// Where the chip is within an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Waiting for a start bit with CS high (or CS is low).
    Idle,
    /// Shifting in the opcode and the address bits.
    Command,
    /// Shifting in WRITE's (or WRAL's) data bits.
    Data,
    /// READ: streaming data out on DO.
    Reading,
    /// The instruction is complete; further clocks are ignored until CS falls.
    Done,
}

impl Phase {
    const fn code(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Command => 1,
            Self::Data => 2,
            Self::Reading => 3,
            Self::Done => 4,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Idle),
            1 => Some(Self::Command),
            2 => Some(Self::Data),
            3 => Some(Self::Reading),
            4 => Some(Self::Done),
            _ => None,
        }
    }
}

/// A 93C66 in the x8 organisation (`ORG` = GND), or a 93C56 in x16.
// The five bools are independent hardware facts (two pin levels, WRAL vs
// WRITE, the EWEN latch, an armed status read), not a mode that an enum
// would name; folding them into a bitfield would only hide them.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone)]
pub(crate) struct Eeprom93c66 {
    /// Construction-time, so not in the state.
    organisation: Organisation,
    /// The array; this is the board's non-volatile save.
    data: Box<[u8]>,
    /// The last levels of CS and SK (DI matters only at an SK edge, so it is
    /// not kept).
    cs: bool,
    sk: bool,
    /// Instruction progress.
    phase: Phase,
    /// Bits shifted in for the current phase (MSB first).
    shift: u16,
    /// How many bits `shift` holds.
    count: u8,
    /// The decoded address (READ's running pointer, WRITE's target).
    address: u16,
    /// WRAL rather than WRITE in [`Phase::Data`].
    write_all: bool,
    /// The Erase/Write Enable latch: `false` at power-up (EWDS).
    write_enabled: bool,
    /// DO: `None` is high-impedance, `Some(level)` driven.
    data_out: Option<bool>,
    /// READ: how many bits of the current location have been output.
    read_bit: u8,
    /// A programming cycle has finished since CS last fell; the next CS rise
    /// shows the Ready/Busy status on DO.
    status_armed: bool,
}

impl Eeprom93c66 {
    /// A power-on 93C66 in x8: erased (all bits `1`, ERASE's state) and in
    /// EWDS.
    pub(crate) fn new() -> Self {
        Self::with_organisation(Organisation::X8Of93c66)
    }

    /// [`Self::new`] for either part.
    pub(crate) fn with_organisation(organisation: Organisation) -> Self {
        Self {
            organisation,
            data: vec![0xFF; organisation.len()].into_boxed_slice(),
            cs: false,
            sk: false,
            phase: Phase::Idle,
            shift: 0,
            count: 0,
            address: 0,
            write_all: false,
            write_enabled: false,
            data_out: None,
            read_bit: 0,
            status_armed: false,
        }
    }

    /// The array, for the battery save.
    pub(crate) fn data(&self) -> &[u8] {
        &self.data
    }

    /// The array, for loading a battery save.
    pub(crate) fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// The CS and SK levels the chip last saw, so a board can check them
    /// against the latch that drives them.
    pub(crate) const fn pins(&self) -> (bool, bool) {
        (self.cs, self.sk)
    }

    /// Whether the Erase/Write Enable latch is set (for the debugger).
    pub(crate) const fn write_enabled(&self) -> bool {
        self.write_enabled
    }

    /// The level the CPU reads on DO. An undriven pin reads `1` (modelling
    /// choice 4 in the module docs).
    pub(crate) fn data_out(&self) -> bool {
        self.data_out.unwrap_or(true)
    }

    /// Present new levels on CS, SK and DI.
    pub(crate) fn set_lines(&mut self, cs: bool, sk: bool, di: bool) {
        let was_selected = self.cs;
        let sk_rose = sk && !self.sk;
        self.cs = cs;
        self.sk = sk;
        if !cs {
            if was_selected {
                // CS low ends any instruction and floats DO.
                self.phase = Phase::Idle;
                self.count = 0;
                self.shift = 0;
                self.data_out = None;
            }
            return;
        }
        if !was_selected {
            // CS rising: a finished programming cycle shows Ready on DO.
            self.phase = Phase::Idle;
            self.count = 0;
            self.shift = 0;
            if self.status_armed {
                self.status_armed = false;
                self.data_out = Some(true);
            }
            // The CS setup time is not met by an SK edge in the same write
            // (modelling choice 1), so no bit is clocked here.
            return;
        }
        if sk_rose {
            self.clock(di);
        }
    }

    /// One rising SK edge with CS high, DI at `di`.
    fn clock(&mut self, di: bool) {
        match self.phase {
            Phase::Idle => {
                if di {
                    // The start bit also ends any Ready/Busy display.
                    self.data_out = None;
                    self.phase = Phase::Command;
                    self.shift = 0;
                    self.count = 0;
                }
            }
            Phase::Command => {
                self.shift = (self.shift << 1) | u16::from(di);
                self.count += 1;
                if self.count == self.organisation.command_bits() {
                    self.decode();
                }
            }
            Phase::Data => {
                self.shift = (self.shift << 1) | u16::from(di);
                self.count += 1;
                if self.count == self.organisation.data_bits() {
                    let value = self.shift;
                    if self.write_all {
                        self.program_all(value);
                    } else {
                        self.program(self.address, value);
                    }
                    // The data is consumed: `Done` holds no partial bits, so
                    // a save state taken before CS falls restores.
                    self.shift = 0;
                    self.count = 0;
                    self.phase = Phase::Done;
                }
            }
            Phase::Reading => {
                let last = self.organisation.data_bits() - 1;
                let value = self.location(self.address);
                self.data_out = Some(value >> (last - self.read_bit) & 1 != 0);
                self.read_bit += 1;
                if self.read_bit > last {
                    // Sequential read: on to the next location, no dummy bit.
                    self.read_bit = 0;
                    self.address = (self.address + 1) & self.organisation.address_mask();
                }
            }
            Phase::Done => {}
        }
    }

    /// The opcode and address are in: act on the instruction.
    fn decode(&mut self) {
        let bits = self.organisation.address_bits();
        let opcode = (self.shift >> bits) & 0b11;
        let address = self.shift & self.organisation.address_mask();
        self.shift = 0;
        self.count = 0;
        self.address = address;
        match opcode {
            0b10 => {
                // READ: the dummy 0 now, the data from the next edge on.
                self.data_out = Some(false);
                self.read_bit = 0;
                self.phase = Phase::Reading;
            }
            0b01 => {
                self.write_all = false;
                self.phase = Phase::Data;
            }
            0b11 => {
                self.program(address, 0xFFFF);
                self.phase = Phase::Done;
            }
            _ => {
                match address >> (bits - 2) {
                    0b11 => self.write_enabled = true,
                    0b00 => self.write_enabled = false,
                    0b10 => self.program_all(0xFFFF),
                    _ => {
                        // WRAL: the data bits follow.
                        self.write_all = true;
                        self.phase = Phase::Data;
                        return;
                    }
                }
                self.phase = Phase::Done;
            }
        }
    }

    /// The contents of one location, in the low bits.
    fn location(&self, address: u16) -> u16 {
        match self.organisation {
            Organisation::X8Of93c66 => u16::from(self.data[usize::from(address)]),
            Organisation::X16Of93c56 => {
                // A7 is a don't care: 128 words.
                let at = usize::from(address & 0x7F) * 2;
                u16::from_be_bytes([self.data[at], self.data[at + 1]])
            }
        }
    }

    fn set_location(&mut self, address: u16, value: u16) {
        let [high, low] = value.to_be_bytes();
        match self.organisation {
            Organisation::X8Of93c66 => self.data[usize::from(address)] = low,
            Organisation::X16Of93c56 => {
                let at = usize::from(address & 0x7F) * 2;
                self.data[at] = high;
                self.data[at + 1] = low;
            }
        }
    }

    /// Program one location (WRITE or ERASE), if enabled.
    fn program(&mut self, address: u16, value: u16) {
        if self.write_enabled {
            self.set_location(address, value);
            self.status_armed = true;
        }
    }

    /// Program every location (WRAL or ERAL), if enabled.
    fn program_all(&mut self, value: u16) {
        if self.write_enabled {
            for address in 0..=self.organisation.address_mask() {
                self.set_location(address, value);
            }
            self.status_armed = true;
        }
    }

    /// Serialise the chip: the line and instruction state, then the array.
    pub(crate) fn save_state(&self, out: &mut Vec<u8>) {
        out.push(u8::from(self.cs) | (u8::from(self.sk) << 1));
        out.push(self.phase.code());
        out.extend_from_slice(&self.shift.to_le_bytes());
        out.push(self.count);
        out.extend_from_slice(&self.address.to_le_bytes());
        out.push(
            u8::from(self.write_all)
                | (u8::from(self.write_enabled) << 1)
                | (u8::from(self.status_armed) << 2),
        );
        out.push(match self.data_out {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        });
        out.push(self.read_bit);
        out.push(0); // reserved
        out.extend_from_slice(&self.data);
    }

    /// The serialised length.
    pub(crate) const fn state_len(&self) -> usize {
        STATE_HEADER_LEN + self.organisation.len()
    }

    /// Test helper: restore in place from [`Self::save_state`]'s bytes;
    /// `false`, changing nothing, where [`Self::from_state`] refuses. The
    /// board restores through `from_state` directly.
    #[cfg(test)]
    fn load_state(&mut self, data: &[u8]) -> bool {
        Self::from_state(self.organisation, data).is_some_and(|chip| {
            *self = chip;
            true
        })
    }

    /// Build a chip from [`Self::save_state`]'s bytes, or `None` for a blob
    /// of the wrong length or with a field no sequence of line changes
    /// produces. Every field is validated before the array is allocated.
    pub(crate) fn from_state(organisation: Organisation, data: &[u8]) -> Option<Self> {
        if data.len() != STATE_HEADER_LEN + organisation.len() {
            return None;
        }
        let phase = Phase::from_code(data[1])?;
        let shift = u16::from_le_bytes([data[2], data[3]]);
        let count = data[4];
        let address = u16::from_le_bytes([data[5], data[6]]);
        let flags = data[7];
        let data_out = match data[8] {
            0 => None,
            1 => Some(false),
            2 => Some(true),
            _ => return None,
        };
        let read_bit = data[9];
        let cs = data[0] & 1 != 0;
        let write_enabled = flags & 2 != 0;
        let status_armed = flags & 4 != 0;
        // The pin/phase invariants the line handling keeps. CS low means
        // Idle with DO floating; DO floats while an instruction is shifted
        // in or done; READ always drives DO; an idle chip with CS high drives
        // only the Ready 1; a status stays armed only in Done (CS high) or
        // Idle with CS low, until the next CS rise shows it.
        //
        // And both the armed status and the Ready 1 imply the part is still
        // write-enabled: a status is armed only by an enabled programming
        // cycle; the CS rise that ends the armed window comes before any
        // EWDS can be shifted in, and the start bit of that EWDS floats the
        // Ready 1 before EWDS decodes.
        let showing_ready = data_out == Some(true) && phase == Phase::Idle;
        let status_needs_ewen = !(status_armed || showing_ready) || write_enabled;
        let pins_consistent = status_needs_ewen
            && match phase {
                Phase::Idle => match (cs, data_out) {
                    (false, None) | (true, None | Some(true)) => !(cs && status_armed),
                    _ => false,
                },
                Phase::Command | Phase::Data => cs && data_out.is_none() && !status_armed,
                Phase::Done => cs && data_out.is_none(),
                Phase::Reading => cs && data_out.is_some() && !status_armed,
            };
        let valid = data[0] & !0b11 == 0
            && pins_consistent
            && flags & !0b111 == 0
            && address <= organisation.address_mask()
            && read_bit < organisation.data_bits()
            && data[10] == 0
            && match phase {
                Phase::Command => count < organisation.command_bits() && shift >> count == 0,
                Phase::Data => count < organisation.data_bits() && shift >> count == 0,
                _ => count == 0 && shift == 0,
            };
        if !valid {
            return None;
        }
        Some(Self {
            organisation,
            data: data[STATE_HEADER_LEN..].into(),
            cs,
            sk: data[0] & 2 != 0,
            phase,
            shift,
            count,
            address,
            write_all: flags & 1 != 0,
            write_enabled,
            data_out,
            read_bit,
            status_armed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drive the chip as a game would: one line change per call.
    struct Pins {
        chip: Eeprom93c66,
    }

    impl Pins {
        fn new() -> Self {
            Self {
                chip: Eeprom93c66::new(),
            }
        }
        fn select(&mut self) {
            self.chip.set_lines(true, false, false);
        }
        fn deselect(&mut self) {
            self.chip.set_lines(false, false, false);
        }
        fn bit(&mut self, di: bool) {
            self.chip.set_lines(true, false, di);
            self.chip.set_lines(true, true, di);
        }
        fn bits(&mut self, value: u16, n: u8) {
            for i in (0..n).rev() {
                self.bit(value >> i & 1 != 0);
            }
        }
        fn command(&mut self, opcode: u8, address: u16) {
            self.select();
            self.bit(true);
            self.bits(u16::from(opcode), 2);
            self.bits(address, 9);
        }
        fn ewen(&mut self) {
            self.command(0b00, 0b11 << 7);
            self.deselect();
        }
        fn ewds(&mut self) {
            self.command(0b00, 0b00 << 7);
            self.deselect();
        }
        fn write(&mut self, address: u16, value: u8) {
            self.command(0b01, address);
            self.bits(u16::from(value), 8);
            self.deselect();
        }
        /// Clock one bit out (DI low) and return DO.
        fn out(&mut self) -> bool {
            self.bit(false);
            self.chip.data_out()
        }
        fn read_byte(&mut self) -> u8 {
            (0..8).fold(0u8, |v, _| (v << 1) | u8::from(self.out()))
        }
    }

    /// Table 5-1 READ and 5.1: "A dummy bit (logic '0') precedes the initial
    /// 8-bit ... data output string", then D7-D0.
    #[test]
    fn read_outputs_a_dummy_zero_then_the_byte_msb_first() {
        let mut p = Pins::new();
        p.chip.data_mut()[0x123] = 0b1011_0010;
        p.command(0b10, 0x123);
        assert!(!p.chip.data_out(), "the dummy bit is a logic 0");
        assert_eq!(p.read_byte(), 0b1011_0010);
    }

    /// 5.1: sequential reads while CS stays high, "the dummy bit ... will not
    /// be clocked out between memory locations"; the pointer wraps at 512.
    #[test]
    fn sequential_read_streams_the_next_location_without_a_dummy_bit() {
        let mut p = Pins::new();
        p.chip.data_mut()[0x1FF] = 0x3C;
        p.chip.data_mut()[0x000] = 0xC3;
        p.command(0b10, 0x1FF);
        assert_eq!(p.read_byte(), 0x3C);
        assert_eq!(p.read_byte(), 0xC3, "no dummy bit; the pointer wraps");
    }

    /// 5.2: power-up is EWDS; a WRITE before EWEN changes nothing, and after
    /// EWEN it programs the byte ("no separate erase cycle is required").
    #[test]
    fn write_needs_ewen_and_needs_no_erase_first() {
        let mut p = Pins::new();
        p.write(0x040, 0x12);
        assert_eq!(p.chip.data()[0x040], 0xFF, "EWDS at power-up");
        p.ewen();
        assert!(p.chip.write_enabled());
        p.write(0x040, 0x12);
        assert_eq!(p.chip.data()[0x040], 0x12);
        p.write(0x040, 0x35);
        assert_eq!(
            p.chip.data()[0x040],
            0x35,
            "a WRITE over data needs no ERASE"
        );
    }

    /// 5.2 note: programming "remains enabled until an EWDS instruction is
    /// executed"; 5.3: EWDS disables it again; READ ignores both.
    #[test]
    fn ewen_persists_across_instructions_until_ewds() {
        let mut p = Pins::new();
        p.ewen();
        p.write(0x001, 0x01);
        p.write(0x002, 0x02);
        assert_eq!(&p.chip.data()[1..3], &[0x01, 0x02]);
        p.ewds();
        assert!(!p.chip.write_enabled());
        p.write(0x003, 0x03);
        assert_eq!(p.chip.data()[3], 0xFF, "EWDS blocks WRITE");
        p.command(0b10, 0x001);
        assert_eq!(p.read_byte(), 0x01, "READ works in EWDS");
    }

    /// 5.4: ERASE "programs all bits in the specified memory location to the
    /// logic '1' state"; 5.7 ERAL erases them all; 5.6 WRAL writes them all.
    #[test]
    fn erase_eral_and_wral() {
        let mut p = Pins::new();
        p.ewen();
        p.write(0x100, 0x00);
        p.command(0b11, 0x100);
        p.deselect();
        assert_eq!(p.chip.data()[0x100], 0xFF, "ERASE");
        p.command(0b00, 0b01 << 7);
        p.bits(0x5A, 8);
        p.deselect();
        assert!(p.chip.data().iter().all(|&b| b == 0x5A), "WRAL");
        p.command(0b00, 0b10 << 7);
        p.deselect();
        assert!(p.chip.data().iter().all(|&b| b == 0xFF), "ERAL");
    }

    /// 5.5: "The DO pin outputs the Ready/Busy status of the part if CS is
    /// brought high after being kept low"; "A logic '1' indicates ... the
    /// part is ready". The cycle completes at once (modelling choice 3);
    /// the next start bit ends the status display.
    #[test]
    fn ready_status_shows_after_a_programming_instruction() {
        let mut p = Pins::new();
        p.ewen();
        p.write(0x010, 0x77);
        p.select();
        assert_eq!(p.chip.data_out, Some(true), "DO drives Ready");
        p.bit(true); // a start bit
        assert_eq!(p.chip.data_out, None, "the start bit floats DO again");
        p.deselect();
        p.select();
        assert_eq!(p.chip.data_out, None, "the status is shown once");
    }

    /// A write while write-disabled programs nothing, so it arms no status.
    #[test]
    fn an_ignored_write_arms_no_status() {
        let mut p = Pins::new();
        p.write(0x010, 0x77);
        p.select();
        assert_eq!(p.chip.data_out, None);
        assert!(p.chip.data_out(), "an undriven DO reads 1 (choice 4)");
    }

    /// CS low abandons a part-sent instruction; leading zeros before the
    /// start bit are ignored (choice 2).
    #[test]
    fn cs_low_aborts_and_leading_zeros_are_ignored() {
        let mut p = Pins::new();
        p.ewen();
        p.command(0b01, 0x020);
        p.bits(0b1010, 4); // half the data
        p.deselect();
        p.select();
        p.bits(0, 5); // leading zeros
        p.bit(true);
        p.bits(0b10, 2);
        p.bits(0x020, 9);
        assert_eq!(p.read_byte(), 0xFF, "the aborted WRITE wrote nothing");
    }

    /// Choice 1: an SK edge in the same write that raises CS is not a clock.
    #[test]
    fn raising_cs_and_sk_together_clocks_nothing() {
        let mut p = Pins::new();
        p.chip.set_lines(true, true, true);
        assert_eq!(p.chip.phase, Phase::Idle, "no start bit was taken");
    }

    /// A state saved after WRITE's (or WRAL's) last data bit but before CS
    /// falls is reachable, so it must restore, whether the
    /// write was programmed or ignored as write-disabled.
    #[test]
    fn state_after_the_last_data_bit_before_cs_falls_round_trips() {
        for enabled in [false, true] {
            let mut p = Pins::new();
            if enabled {
                p.ewen();
            }
            p.command(0b01, 0x055);
            p.bits(0xA5, 8);
            let mut blob = Vec::new();
            p.chip.save_state(&mut blob);
            let mut q = Pins::new();
            assert!(q.chip.load_state(&blob), "enabled={enabled}");
            let mut again = Vec::new();
            q.chip.save_state(&mut again);
            assert_eq!(again, blob);
        }
        let mut p = Pins::new();
        p.ewen();
        p.command(0b00, 0b01 << 7); // WRAL
        p.bits(0x3C, 8);
        let mut blob = Vec::new();
        p.chip.save_state(&mut blob);
        assert!(Pins::new().chip.load_state(&blob), "WRAL completed");
    }

    /// Every phase the chip reaches round-trips: mid-command, mid-data,
    /// done before CS falls, the Ready display, and idle with CS low.
    #[test]
    fn every_reachable_phase_round_trips() {
        let mut stops: Vec<Pins> = Vec::new();
        let mut p = Pins::new();
        p.ewen();
        p.command(0b01, 0x0F0);
        p.bits(0b101, 3);
        stops.push(Pins {
            chip: p.chip.clone(),
        }); // Data
        p.bits(0b10101, 5);
        stops.push(Pins {
            chip: p.chip.clone(),
        }); // Done, CS high, armed
        p.deselect();
        stops.push(Pins {
            chip: p.chip.clone(),
        }); // Idle, CS low, armed
        p.select();
        stops.push(Pins {
            chip: p.chip.clone(),
        }); // Idle, Ready shown
        p.bit(true);
        p.bits(0b10, 2);
        stops.push(Pins {
            chip: p.chip.clone(),
        }); // Command
        for (i, s) in stops.iter().enumerate() {
            let mut blob = Vec::new();
            s.chip.save_state(&mut blob);
            let mut q = Eeprom93c66::new();
            assert!(q.load_state(&blob), "stop {i} must restore");
        }
    }

    /// States no sequence of line changes produces are refused: a non-idle
    /// phase or a driven DO with CS low; a driven DO while an instruction is
    /// shifted in; READ with DO floating; a driven 0 while idle; an armed
    /// status outside Done or a deselected Idle; an armed status or the
    /// Ready 1 while write-disabled (`flags` bit 1 is EWEN, bit 2 armed).
    #[test]
    fn unreachable_pin_and_phase_combinations_are_refused() {
        let mut p = Pins::new();
        p.select();
        let mut base = Vec::new();
        p.chip.save_state(&mut base); // CS high, Idle, DO floating
        let set = |cs: u8, phase: u8, flags: u8, out: u8| {
            let mut b = base.clone();
            b[0] = cs;
            b[1] = phase;
            b[7] = flags;
            b[8] = out;
            Eeprom93c66::new().load_state(&b)
        };
        assert!(set(1, 0, 0, 0), "the baseline is reachable");
        assert!(!set(0, 4, 0, 0), "CS low but Done");
        assert!(!set(0, 0, 0, 2), "CS low but DO driven");
        assert!(!set(1, 4, 0, 1), "DO driven in Done");
        assert!(!set(1, 3, 0, 0), "READ with DO floating");
        assert!(!set(1, 0, 0, 1), "a driven 0 while idle");
        assert!(!set(1, 0, 6, 0), "armed while selected and idle");
        assert!(set(1, 0, 2, 2), "the Ready display is reachable");
        assert!(set(0, 0, 6, 0), "armed after CS fell is reachable");
        assert!(set(1, 4, 6, 0), "armed in Done is reachable");
        // Only an enabled programming cycle arms the status, and EWDS cannot
        // be shifted in before the CS rise that consumes it; its start bit
        // floats the Ready 1 before EWDS decodes.
        assert!(!set(0, 0, 4, 0), "armed after CS fell, write-disabled");
        assert!(!set(1, 4, 4, 0), "armed in Done, write-disabled");
        assert!(!set(1, 0, 0, 2), "the Ready 1 while write-disabled");
    }

    /// The remaining validator branches: partial bits outside Command/Data,
    /// bits above `count` inside them, reserved bits in the pin byte, and
    /// Command/Data with CS low, a driven DO or an armed status.
    #[test]
    fn partial_bits_and_reserved_bits_are_refused() {
        let mut p = Pins::new();
        p.ewen();
        p.command(0b01, 0x040);
        p.bits(0b101, 3);
        let mut data_base = Vec::new();
        p.chip.save_state(&mut data_base); // Data, count 3, shift 0b101
        let mut p = Pins::new();
        p.select();
        p.bit(true);
        p.bits(0b10, 2);
        let mut cmd_base = Vec::new();
        p.chip.save_state(&mut cmd_base); // Command, count 2, shift 0b10
        let mut idle_base = Vec::new();
        Pins::new().chip.save_state(&mut idle_base);

        let try_with = |base: &[u8], index: usize, value: u8| {
            let mut b = base.to_vec();
            b[index] = value;
            Eeprom93c66::from_state(Organisation::X8Of93c66, &b).is_some()
        };
        assert!(Eeprom93c66::from_state(Organisation::X8Of93c66, &data_base).is_some());
        assert!(Eeprom93c66::from_state(Organisation::X8Of93c66, &cmd_base).is_some());
        // Partial bits outside Command/Data.
        assert!(!try_with(&idle_base, 4, 1), "count in Idle");
        assert!(!try_with(&idle_base, 2, 1), "shift in Idle");
        // Bits above `count` inside Command/Data.
        assert!(!try_with(&data_base, 2, 0b1101), "Data shift past count");
        assert!(!try_with(&cmd_base, 2, 0b110), "Command shift past count");
        assert!(!try_with(&data_base, 4, 8), "Data count of 8");
        // Reserved bits of the pin byte.
        assert!(!try_with(&data_base, 0, 0b101), "reserved pin bit");
        // Command/Data with CS low, a driven DO or an armed status.
        for (name, base) in [("Data", &data_base), ("Command", &cmd_base)] {
            assert!(!try_with(base, 0, 0), "{name} with CS low");
            assert!(!try_with(base, 8, 2), "{name} with DO driven");
            assert!(
                !try_with(base, 7, base[7] | 4),
                "{name} with a status armed"
            );
        }
    }

    /// 5.2: the part powers up in EWDS; ERASE, ERAL and WRAL sent then are
    /// ignored and arm no Ready status.
    #[test]
    fn erase_eral_and_wral_are_ignored_while_write_disabled() {
        let mut p = Pins::new();
        p.chip.data_mut()[0x011] = 0x00;
        p.command(0b11, 0x011);
        p.deselect();
        p.command(0b00, 0b10 << 7);
        p.deselect();
        p.command(0b00, 0b01 << 7);
        p.bits(0x5A, 8);
        p.deselect();
        assert_eq!(p.chip.data()[0x011], 0x00);
        assert!(p.chip.data()[0x012..].iter().all(|&b| b == 0xFF));
        p.select();
        assert_eq!(p.chip.data_out, None, "no programming, no status");
    }

    #[test]
    fn state_round_trips_mid_instruction_and_refuses_bad_blobs() {
        let mut p = Pins::new();
        p.ewen();
        p.write(0x0AA, 0x99);
        p.command(0b10, 0x0AA);
        p.bit(false);
        p.bit(false);
        let mut blob = Vec::new();
        p.chip.save_state(&mut blob);
        assert_eq!(blob.len(), Eeprom93c66::new().state_len());

        let mut q = Pins::new();
        assert!(q.chip.load_state(&blob));
        let mut again = Vec::new();
        q.chip.save_state(&mut again);
        assert_eq!(again, blob);
        // Six bits of 0x99 remain: 0b01_1001.
        let rest = (0..6).fold(0u8, |v, _| (v << 1) | u8::from(q.out()));
        assert_eq!(rest, 0b01_1001);

        let mut fresh = Eeprom93c66::new();
        for (index, value) in [(1, 9), (8, 3), (9, 8), (10, 1), (7, 8), (6, 2)] {
            let mut bad = blob.clone();
            bad[index] = value;
            let mut r = fresh.clone();
            assert!(
                !r.load_state(&bad),
                "byte {index} = {value} must be refused"
            );
            let mut kept = Vec::new();
            r.save_state(&mut kept);
            let mut base = Vec::new();
            fresh.save_state(&mut base);
            assert_eq!(kept, base, "a refused load changes nothing");
        }
        assert!(!fresh.load_state(&blob[1..]), "a short blob is refused");
    }

    // --- The 93C56 in x16 (v3.8.0) ------------------------------------------

    /// Clock `n` bits of `value` into `chip`, MSB first.
    fn clock_in(chip: &mut Eeprom93c66, value: u32, n: u32) {
        for i in (0..n).rev() {
            let di = value >> i & 1 != 0;
            chip.set_lines(true, false, di);
            chip.set_lines(true, true, di);
        }
    }

    /// A start bit, the opcode and eight address bits, after a CS pulse.
    fn instruct(chip: &mut Eeprom93c66, opcode: u32, address: u32) {
        chip.set_lines(false, false, false);
        chip.set_lines(true, false, false);
        clock_in(chip, 1 << 10 | opcode << 8 | address, 11);
    }

    fn clock_out(chip: &mut Eeprom93c66) -> u16 {
        (0..16).fold(0, |word, _| {
            chip.set_lines(true, false, false);
            chip.set_lines(true, true, false);
            word << 1 | u16::from(chip.data_out())
        })
    }

    /// Words, not bytes: WRITE, a sequential READ across the end of the array,
    /// ERASE, WRAL and ERAL, with A7 ignored.
    #[test]
    fn x16_words_and_a_seven_bit_array() {
        let mut c = Eeprom93c66::with_organisation(Organisation::X16Of93c56);
        assert_eq!(c.data().len(), 256);
        instruct(&mut c, 0b01, 0x7F);
        clock_in(&mut c, 0x1234, 16);
        assert_eq!(&c.data()[254..], &[0xFF, 0xFF], "EWDS at power-on");
        instruct(&mut c, 0b00, 0xC0);
        instruct(&mut c, 0b01, 0x7F);
        clock_in(&mut c, 0x1234, 16);
        instruct(&mut c, 0b01, 0x80);
        clock_in(&mut c, 0xABCD, 16);
        assert_eq!(&c.data()[254..], &[0x12, 0x34]);
        assert_eq!(&c.data()[..2], &[0xAB, 0xCD], "A7 is ignored");
        instruct(&mut c, 0b10, 0x7F);
        assert!(!c.data_out(), "the dummy bit");
        assert_eq!((clock_out(&mut c), clock_out(&mut c)), (0x1234, 0xABCD));
        instruct(&mut c, 0b11, 0x00);
        assert_eq!(&c.data()[..2], &[0xFF, 0xFF], "ERASE");
        instruct(&mut c, 0b00, 0x40);
        clock_in(&mut c, 0x00FF, 16);
        assert!(c.data().chunks(2).all(|w| w == [0x00, 0xFF]), "WRAL");
        instruct(&mut c, 0b00, 0x80);
        assert!(c.data().iter().all(|&b| b == 0xFF), "ERAL");
    }

    /// A state taken after any number of bits of a WRITE and of a READ
    /// restores, and neither part takes the other's.
    #[test]
    fn x16_states_round_trip_at_every_bit() {
        const X16: Organisation = Organisation::X16Of93c56;
        for opcode in [0b01, 0b10] {
            for bits in 0..=26 {
                let mut c = Eeprom93c66::with_organisation(X16);
                instruct(&mut c, 0b00, 0xC0);
                c.set_lines(false, false, false);
                c.set_lines(true, false, false);
                clock_in(
                    &mut c,
                    (1 << 10 | opcode << 8 | 5) << 15 >> (26 - bits),
                    bits,
                );
                let mut blob = Vec::new();
                c.save_state(&mut blob);
                assert_eq!(blob.len(), c.state_len());
                let d = Eeprom93c66::from_state(X16, &blob).expect("a state the chip reached");
                let mut again = Vec::new();
                d.save_state(&mut again);
                assert_eq!(again, blob, "opcode {opcode} after {bits} bits");
                assert!(Eeprom93c66::from_state(Organisation::X8Of93c66, &blob).is_none());
            }
        }
    }
}
