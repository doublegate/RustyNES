// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 558's Yànchéng save: the 93C66 serial EEPROM behind the board's
//! Microwire ports, driven from the game's side through the public
//! [`Mapper`] trait only (v3.7.4, `T-BESTEFFORT-217-BOARDS`, plan row KI-3).
//!
//! Written from public documentation alone:
//!
//! - `nesdev_wiki/NES_2_0_Mapper_558`: "The Yànchéng games save the game
//!   state to a 93C66 512-byte serial EEPROM, its "ORG" pin tied to GND,
//!   selecting a word size of 8 bits. The Wàixīng games save to 8 KiB
//!   battery-backed WRAM. The NES 2.0 Header's PRG-NVRAM field distinguishes
//!   between the two board variants." `$5200` (write) is `.... .SDC`: CS, and
//!   "93C66 EEPROM CLK ($5300.0=0)/DAT ($5300.0=1)" on D0, "DAT
//!   ($5300.0=0)/CLK ($5300.0=1)" on D1. `$5500` (read) is `.... .A..`, "93C66
//!   EEPROM DAT input", and "Unlike INES Mapper 164, the EEPROM input is not
//!   inverted."
//! - Microchip's AT93C56B/AT93C66B datasheet ("2/4-Kbit Microwire Serial
//!   EEPROM, Industrial Grade", Table 5-1, sections 5.1-5.7) for the command
//!   set: start bit 1, a two-bit opcode, nine address bits A8-A0 in the x8
//!   organisation, and for WRITE eight data bits D7-D0; READ is preceded by a
//!   dummy logic 0; the part powers up in the Erase/Write Disable state; the
//!   DO pin shows Ready/Busy when CS is brought high again after a
//!   programming instruction.
//!
//! The round trip: write a byte over Microwire, read it back over Microwire,
//! take [`Mapper::save_data`] (what a host writes to its battery file), build
//! a FRESH board from the same image, [`Mapper::load_save_data`] that file
//! into it, and read the byte back over Microwire again.

use rustynes_mappers::{Mapper, parse};

/// `$5200` bits as latched with the D0/D1 swap off (`$5300.0 = 1`).
const DI: u8 = 0x01;
const CLK: u8 = 0x02;
const CS: u8 = 0x04;
/// The EEPROM's data line on a `$5500` read.
const DO: u8 = 0x04;

/// An NES 2.0 mapper-558 image: 256 KiB of PRG-ROM, 8 KiB of CHR-RAM,
/// `nvram_shift` in byte 10's PRG-NVRAM nibble (64 << n bytes; 3 = 512 bytes,
/// the 93C66; 7 = 8 KiB, the Wàixīng WRAM) and `battery` in byte 6.
#[allow(clippy::cast_possible_truncation)]
fn image(nvram_shift: u8, battery: bool) -> Vec<u8> {
    let mapper: u16 = 558;
    let prg_units: u8 = 16;
    let mut h = [0u8; 16];
    h[0..4].copy_from_slice(b"NES\x1A");
    h[4] = prg_units;
    h[5] = 0;
    h[6] = (((mapper & 0x0F) as u8) << 4) | if battery { 0b0000_0010 } else { 0 };
    h[7] = ((mapper & 0xF0) as u8) | 0b0000_1000; // NES 2.0
    h[8] = (mapper >> 8) as u8 & 0x0F;
    h[10] = nvram_shift << 4;
    h[11] = 7; // 64 << 7 = 8 KiB CHR-RAM
    let mut v = h.to_vec();
    v.extend((0..usize::from(prg_units) * 0x4000).map(|i| (i as u8) | 0x80));
    v
}

/// The game's side of the Microwire bus, with the swap off (`$5300 = $07`,
/// the page's dumping value: bits 0-2 set).
struct Wire<'a> {
    m: &'a mut dyn Mapper,
}

impl<'a> Wire<'a> {
    fn new(m: &'a mut dyn Mapper) -> Self {
        m.cpu_write(0x5300, 0x07);
        m.cpu_write(0x5200, 0x00);
        Self { m }
    }
    /// Raise CS with the clock low.
    fn select(&mut self) {
        self.m.cpu_write(0x5200, CS);
    }
    /// Drop CS, ending the instruction.
    fn deselect(&mut self) {
        self.m.cpu_write(0x5200, 0x00);
    }
    /// Clock one bit in: DI set up with the clock low, then a rising edge.
    fn bit(&mut self, high: bool) {
        let di = if high { DI } else { 0 };
        self.m.cpu_write(0x5200, CS | di);
        self.m.cpu_write(0x5200, CS | CLK | di);
    }
    /// Clock `n` bits of `value` in, most significant first.
    fn bits(&mut self, value: u16, n: u8) {
        for i in (0..n).rev() {
            self.bit(value >> i & 1 != 0);
        }
    }
    /// The DO line as the CPU reads it at `$5500`.
    fn data_out(&mut self) -> bool {
        self.m.cpu_read(0x5500) & DO != 0
    }
    /// One instruction: start bit, opcode, nine address bits.
    fn command(&mut self, opcode: u8, address: u16) {
        self.select();
        self.bit(true);
        self.bits(u16::from(opcode), 2);
        self.bits(address & 0x1FF, 9);
    }
    fn ewen(&mut self) {
        self.command(0b00, 0b11 << 7);
        self.deselect();
    }
    /// WRITE, then the Ready/Busy check the datasheet describes.
    fn write(&mut self, address: u16, value: u8) -> bool {
        self.command(0b01, address);
        self.bits(u16::from(value), 8);
        self.deselect();
        self.select();
        let ready = self.data_out();
        self.deselect();
        ready
    }
    /// READ: after the address the dummy 0, then D7..D0.
    fn read(&mut self, address: u16) -> (bool, u8) {
        self.command(0b10, address);
        let dummy = self.data_out();
        let mut v = 0u8;
        for _ in 0..8 {
            self.m.cpu_write(0x5200, CS);
            self.m.cpu_write(0x5200, CS | CLK);
            v = (v << 1) | u8::from(self.data_out());
        }
        self.deselect();
        (dummy, v)
    }
}

#[test]
fn the_yancheng_variant_saves_to_the_93c66_and_the_save_round_trips() {
    // The header names 512 bytes of PRG-NVRAM, the 93C66's size, and sets no
    // battery bit: an EEPROM keeps its data without one, so the loader must
    // still report non-volatile save data for the host to persist.
    let img = image(3, false);
    let (cart, mut first) = parse(&img).expect("parse");
    assert!(
        cart.has_battery,
        "a 93C66 board's save must be persisted whatever the battery bit says"
    );
    assert_eq!(
        first.save_data().len(),
        512,
        "the save is the 93C66's 512 bytes"
    );
    assert!(
        first.save_data().iter().all(|&b| b == 0xFF),
        "a never-written 93C66 is erased (all bits 1, the ERASE state)"
    );
    assert!(
        !first.cpu_read_unmapped(0x5500),
        "$5500 is the EEPROM's DAT input on this variant"
    );

    let mut w = Wire::new(first.as_mut());
    w.ewen();
    assert!(
        w.write(0x1A5, 0x5C),
        "Ready/Busy reads ready after the write"
    );
    assert_eq!(w.read(0x1A5), (false, 0x5C), "dummy 0, then D7..D0");
    assert_eq!(
        first.save_data()[0x1A5],
        0x5C,
        "the save holds the written byte"
    );

    let file = first.save_data().to_vec();
    let (_cart, mut second) = parse(&img).expect("parse");
    assert!(second.load_save_data(&file), "the 512-byte file loads");
    let mut w = Wire::new(second.as_mut());
    assert_eq!(
        w.read(0x1A5),
        (false, 0x5C),
        "the byte survives the round trip"
    );
}

#[test]
fn the_93c66_powers_up_write_disabled() {
    let (_cart, mut m) = parse(&image(3, true)).expect("parse");
    let mut w = Wire::new(m.as_mut());
    w.write(0x010, 0x00);
    assert_eq!(
        w.read(0x010),
        (false, 0xFF),
        "a WRITE before EWEN changes nothing (the part powers up in EWDS)"
    );
}

#[test]
fn with_the_swap_on_d0_is_clk_and_d1_is_dat() {
    // "$5200: 93C66 EEPROM CLK ($5300.0=0)/DAT ($5300.0=1)" on D0 and the
    // reverse on D1. Program the byte with the swap off, then read it with
    // the swap on, writing CLK on CPU D0 and DAT on CPU D1.
    let (_cart, mut m) = parse(&image(3, true)).expect("parse");
    {
        let mut w = Wire::new(m.as_mut());
        w.ewen();
        w.write(0x0FF, 0xA6);
    }
    m.cpu_write(0x5300, 0x06); // bit 0 clear: swap on; bit 2 kept
    let put = |m: &mut Box<dyn Mapper>, clk: bool, dat: bool| {
        m.cpu_write(0x5200, 0x04 | u8::from(clk) | (u8::from(dat) << 1));
    };
    put(&mut m, false, false);
    // Start bit, READ (10), address $0FF.
    let mut stream = vec![true, true, false];
    stream.extend((0..9).rev().map(|i| 0x0FFu16 >> i & 1 != 0));
    for b in stream {
        put(&mut m, false, b);
        put(&mut m, true, b);
    }
    assert_eq!(m.cpu_read(0x5500) & DO, 0, "the dummy 0 precedes the data");
    let mut v = 0u8;
    for _ in 0..8 {
        put(&mut m, false, false);
        put(&mut m, true, false);
        v = (v << 1) | u8::from(m.cpu_read(0x5500) & DO != 0);
    }
    assert_eq!(v, 0xA6, "CLK on D0 and DAT on D1 read the byte back");
}

#[test]
fn the_waixing_variant_keeps_its_8_kib_wram_save() {
    // PRG-NVRAM 8 KiB: the Wàixīng board, whose save is the WRAM at $6000.
    let (cart, mut m) = parse(&image(7, true)).expect("parse");
    assert!(cart.has_battery);
    assert_eq!(m.save_data().len(), 0x2000, "the save is the 8 KiB WRAM");
    m.cpu_write(0x6123, 0x77);
    assert_eq!(m.save_data()[0x123], 0x77);
    assert!(
        m.cpu_read_unmapped(0x5500),
        "no EEPROM is fitted, so $5500 floats"
    );
}

#[test]
fn clocks_after_a_finished_instruction_are_ignored_until_cs_falls() {
    // The datasheet ends every instruction at CS low. With CS still high, the
    // bits of a whole second WRITE must not reach the array.
    let (_cart, mut m) = parse(&image(3, true)).expect("parse");
    let mut w = Wire::new(m.as_mut());
    w.ewen();
    w.command(0b01, 0x010);
    w.bits(0x5C, 8);
    // No deselect: start bit, WRITE, address $011, data $00.
    w.bit(true);
    w.bits(0b01, 2);
    w.bits(0x011, 9);
    w.bits(0x00, 8);
    w.deselect();
    assert_eq!(w.read(0x010), (false, 0x5C), "the first WRITE landed");
    assert_eq!(
        w.read(0x011),
        (false, 0xFF),
        "the bits after it started nothing"
    );
    // The part is not stuck: the next selected instruction works.
    w.write(0x011, 0x3A);
    assert_eq!(w.read(0x011), (false, 0x3A));
}

#[test]
fn debug_info_names_the_save_device_and_its_write_enable() {
    let save = |m: &dyn Mapper| {
        let info = m.debug_info();
        let mut lines = info.extra.into_iter().filter(|(k, _)| k == "save");
        let (_, value) = lines.next().expect("a save line");
        assert!(lines.next().is_none(), "one save line");
        value
    };
    let (_cart, mut m) = parse(&image(3, true)).expect("parse");
    assert_eq!(save(m.as_ref()), "93C66 EEPROM (512 B), write-disabled");
    Wire::new(m.as_mut()).ewen();
    assert_eq!(save(m.as_ref()), "93C66 EEPROM (512 B), write-enabled");
    let (_cart, m) = parse(&image(7, true)).expect("parse");
    assert_eq!(save(m.as_ref()), "8 KiB WRAM");
}
