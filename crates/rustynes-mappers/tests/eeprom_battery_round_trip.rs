// SPDX-License-Identifier: GPL-3.0-or-later
//! Battery round trip through the serial EEPROM of the Bandai boards that
//! carry a 24C02: mapper 16 submapper 5 (LZ93D50 with a 256-byte EEPROM) and
//! mapper 157 (Datach, whose 256-byte X24C02 lives in the main unit).
//!
//! A digest follow-up found no gate for these: the generic battery tests write
//! through a CPU-visible `$6000` window, and these boards have none. Their
//! save memory sits behind an I²C bus that the game bit-bangs through `$800D`
//! and reads back on `$6000-$7FFF` bit 4. So this test plays the game's side
//! of that bus, written from the public description alone:
//!
//! - `nesdev_wiki/INES_Mapper_157` ("EEPROM Control ($800D write)"): bit 5 is
//!   the internal EEPROM's SCL, bit 6 SDA, bit 7 the direction bit (1 = enable
//!   read); "Read Serial EEPROM/Barcode ($6000-$7FFF read)": bit 4 is the data
//!   out from the EEPROM. `nesdev_wiki/Bandai_FCG_board` gives mapper 16
//!   submapper 5 the same LZ93D50 with "no or 256-byte serial EEPROM".
//! - The internal X24C02 answers device address `1010 000b` (the same page);
//!   the transfers below are the standard I²C byte write and random read
//!   (START, device byte, word address, data, STOP), as that page directs.
//!
//! It drives the boards only through the public [`Mapper`] trait. The
//! EEPROM model itself is a declared derived region of `m016_bandai_fcg.rs`
//! (see its `Provenance:` header); this file treats it as a black box.
//!
//! The round trip: write a pattern over I²C, check it reads back over I²C,
//! take [`Mapper::save_data`] (what a host writes to its battery file), build
//! a FRESH board from the same image, [`Mapper::load_save_data`] that file
//! into it, and read the pattern back over I²C again. A host that loses an
//! EEPROM save, or a board that exposes the wrong bytes, fails here.

use rustynes_mappers::{Mapper, parse};

/// `$800D` bits, from the wiki page cited above.
const SCL: u8 = 0x20;
const SDA: u8 = 0x40;
const DIR_READ: u8 = 0x80;
/// The EEPROM's data line on a `$6000-$7FFF` read.
const DATA_IN: u8 = 0x10;
/// The internal X24C02's device byte for a write; `| 1` reads.
const DEV_WRITE: u8 = 0xA0;

/// An NES 2.0 image for `mapper`/`submapper` with a battery, `nvram_shift`
/// in byte 10's PRG-NVRAM nibble (64 << n bytes; 0 = none) and either 256 KiB
/// of CHR-ROM or CHR-RAM.
// The `as u8` casts build byte PATTERNS (ROM fill, header nibbles), where
// keeping only the low byte is the intent.
#[allow(clippy::cast_possible_truncation)]
fn image(mapper: u16, submapper: u8, nvram_shift: u8, chr_rom: bool, battery: bool) -> Vec<u8> {
    let prg_units: u8 = 16; // 256 KiB
    let chr_units: u8 = if chr_rom { 32 } else { 0 };
    let mut h = [0u8; 16];
    h[0..4].copy_from_slice(b"NES\x1A");
    h[4] = prg_units;
    h[5] = chr_units;
    h[6] = (((mapper & 0x0F) as u8) << 4) | if battery { 0b0000_0010 } else { 0 };
    h[7] = ((mapper & 0xF0) as u8) | 0b0000_1000; // NES 2.0
    h[8] = (submapper << 4) | ((mapper >> 8) as u8 & 0x0F);
    h[10] = nvram_shift << 4;
    if !chr_rom {
        h[11] = 7; // 64 << 7 = 8 KiB CHR-RAM
    }
    let mut v = h.to_vec();
    v.extend((0..usize::from(prg_units) * 0x4000).map(|i| (i as u8) | 0x80));
    v.extend((0..usize::from(chr_units) * 0x2000).map(|i| i as u8));
    v
}

/// The game's side of the I²C bus on one board.
struct Bus<'a> {
    m: &'a mut dyn Mapper,
    /// The last value written to `$800D`, so one line changes at a time.
    reg: u8,
}

impl Bus<'_> {
    fn put(&mut self, reg: u8) {
        self.reg = reg;
        self.m.cpu_write(0x800D, reg);
    }
    fn set(&mut self, line: u8, high: bool) {
        let r = if high {
            self.reg | line
        } else {
            self.reg & !line
        };
        self.put(r);
    }
    /// Drive SDA as an output (direction bit clear).
    fn drive(&mut self) {
        self.put(self.reg & !DIR_READ);
    }
    /// Release SDA so the EEPROM can drive it (direction bit set, SDA high).
    fn release(&mut self) {
        self.put(self.reg | DIR_READ | SDA);
    }
    fn sample(&mut self) -> bool {
        self.m.cpu_read(0x6000) & DATA_IN != 0
    }
    fn start(&mut self) {
        self.drive();
        self.set(SDA, true);
        self.set(SCL, true);
        self.set(SDA, false); // SDA falls while SCL is high
        self.set(SCL, false);
    }
    fn stop(&mut self) {
        self.drive();
        self.set(SDA, false);
        self.set(SCL, true);
        self.set(SDA, true); // SDA rises while SCL is high
    }
    /// Shift out one byte MSB first; returns the EEPROM's ACK (SDA low).
    fn write_byte(&mut self, byte: u8) -> bool {
        self.drive();
        for bit in (0..8).rev() {
            self.set(SDA, byte >> bit & 1 != 0);
            self.set(SCL, true);
            self.set(SCL, false);
        }
        self.release();
        self.set(SCL, true);
        let ack = !self.sample();
        self.set(SCL, false);
        ack
    }
    /// Shift in one byte MSB first, then ACK (more to come) or NACK.
    fn read_byte(&mut self, ack: bool) -> u8 {
        self.release();
        let mut byte = 0u8;
        for _ in 0..8 {
            self.set(SCL, true);
            byte = byte << 1 | u8::from(self.sample());
            self.set(SCL, false);
        }
        self.drive();
        self.set(SDA, !ack);
        self.set(SCL, true);
        self.set(SCL, false);
        byte
    }
    /// I²C byte write of `value` at word address `addr`.
    fn eeprom_write(&mut self, addr: u8, value: u8) {
        self.start();
        assert!(self.write_byte(DEV_WRITE), "no ACK for the device byte");
        assert!(self.write_byte(addr), "no ACK for word address {addr:#04x}");
        assert!(self.write_byte(value), "no ACK for the data at {addr:#04x}");
        self.stop();
    }
    /// I²C random read of `len` bytes from word address `addr`.
    fn eeprom_read(&mut self, addr: u8, len: usize) -> Vec<u8> {
        self.start();
        assert!(self.write_byte(DEV_WRITE), "no ACK for the device byte");
        assert!(self.write_byte(addr), "no ACK for word address {addr:#04x}");
        self.start(); // repeated START, then the read device byte
        assert!(self.write_byte(DEV_WRITE | 1), "no ACK for the read byte");
        let out = (0..len).map(|i| self.read_byte(i + 1 < len)).collect();
        self.stop();
        out
    }
}

fn bus(m: &mut dyn Mapper) -> Bus<'_> {
    let mut b = Bus { m, reg: 0 };
    b.put(SDA | SCL); // idle: both lines high
    b
}

/// Write `pattern` at word addresses `base..`, then run the full round trip.
fn round_trip(img: &[u8], label: &str) {
    let base = 0x40u8;
    let pattern: Vec<u8> = (0..24u8).map(|i| i.wrapping_mul(37) ^ 0x5A).collect();

    let (_cart, mut first) = parse(img).unwrap_or_else(|e| panic!("{label}: parse: {e}"));
    {
        let mut b = bus(first.as_mut());
        for (addr, &v) in (base..).zip(pattern.iter()) {
            b.eeprom_write(addr, v);
        }
        // The two ends of the 256-byte array, against an off-by-one.
        b.eeprom_write(0x00, 0xA5);
        b.eeprom_write(0xFF, 0x3C);
        assert_eq!(b.eeprom_read(0x00, 1), vec![0xA5], "{label}: address $00");
        assert_eq!(b.eeprom_read(0xFF, 1), vec![0x3C], "{label}: address $FF");
        assert_eq!(
            b.eeprom_read(base, pattern.len()),
            pattern,
            "{label}: the bytes written over I2C do not read back over I2C"
        );
    }

    // What a host persists as the battery file.
    let save = first.save_data().to_vec();
    assert_eq!(save.len(), 256, "{label}: a 24C02 save is 256 bytes");
    assert_eq!(
        &save[usize::from(base)..usize::from(base) + pattern.len()],
        &pattern[..],
        "{label}: save_data() does not hold the EEPROM's bytes at their addresses"
    );

    // Power off, power on: a fresh board, the battery file loaded back.
    let (_cart, mut second) = parse(img).unwrap_or_else(|e| panic!("{label}: parse: {e}"));
    assert!(
        second.load_save_data(&save),
        "{label}: the board refused its own 256-byte save"
    );
    let mut b = bus(second.as_mut());
    assert_eq!(
        b.eeprom_read(base, pattern.len()),
        pattern,
        "{label}: after load_save_data the EEPROM does not read back over I2C"
    );
    assert_eq!(
        (save[0x00], save[0xFF]),
        (0xA5, 0x3C),
        "{label}: save_data() does not hold the array's two ends"
    );
    assert_eq!(
        (b.eeprom_read(0x00, 1)[0], b.eeprom_read(0xFF, 1)[0]),
        (0xA5, 0x3C),
        "{label}: the array's two ends do not survive the round trip"
    );
    // And an address never written still reads the fresh-EEPROM value the
    // first board's save carried for it.
    assert_eq!(
        b.eeprom_read(0x10, 1),
        vec![save[0x10]],
        "{label}: an unwritten address does not match the saved image"
    );
}

#[test]
fn mapper_16_submapper_5_24c02_battery_round_trip() {
    // 64 << 2 = 256 bytes of PRG-NVRAM: the 24C02.
    round_trip(
        &image(16, 5, 2, true, true),
        "mapper 16/5 (LZ93D50 + 24C02)",
    );
}

#[test]
fn mapper_157_datach_main_unit_24c02_battery_round_trip() {
    // No PRG-NVRAM in the header: the main unit's 24C02 is not the cartridge's
    // (nesdev_wiki/INES_Mapper_157), and CHR is 8 KiB of RAM.
    round_trip(
        &image(157, 0, 0, false, true),
        "mapper 157 (Datach main unit 24C02)",
    );
}

#[test]
fn mapper_157_main_unit_24c02_round_trips_without_a_cartridge_battery_bit() {
    // The main unit's EEPROM belongs to the main unit, not the cartridge
    // (`INES_Mapper_157`), and five of the six local Datach dumps carry no
    // battery bit. The board keeps and exposes it, and since v3.8.2 the hosts
    // persist it (`an_eeprom_is_a_save_whatever_the_battery_bit_says`).
    round_trip(
        &image(157, 0, 0, false, false),
        "mapper 157 without the battery bit",
    );
}

/// v3.8.2 (`T-EEPROM-MOVIE-CLEAR`): a cleared EEPROM is an erased one, read over
/// the bus as a game reads it, and the same as a board nobody has saved to. A
/// power-on movie and a netplay session start here (`power_on_for_movie`).
#[test]
fn a_cleared_eeprom_reads_as_an_erased_one() {
    for (img, label) in [
        (image(16, 5, 2, true, true), "16/5"),
        (image(157, 0, 0, false, true), "157"),
        (image(157, 0, 1, false, true), "157 with the cartridge chip"),
    ] {
        let (_cart, fresh) = parse(&img).expect(label);
        let (_cart, mut used) = parse(&img).expect(label);
        bus(used.as_mut()).eeprom_write(0x40, 0x00);
        assert_ne!(used.save_data(), fresh.save_data(), "{label}: fixture");
        used.clear_save_data();
        assert_eq!(used.save_data(), fresh.save_data(), "{label}");
        let cells = bus(used.as_mut()).eeprom_read(0x3F, 3);
        assert_eq!(cells, [0xFF; 3], "{label}: over the bus");
    }
}

/// v3.8.2 (`T-EEPROM-NO-BATTERY-BIT`): a host persists the save, and a Power
/// Cycle keeps it, where `Cartridge::has_battery` is set. An EEPROM needs no
/// battery, so it is set wherever there is one, and nowhere else.
#[test]
fn an_eeprom_is_a_save_whatever_the_battery_bit_says() {
    let ines1 = |mapper: u16| {
        let mut img = image(mapper, 0, 0, mapper != 157, false);
        img[7] &= 0xF0;
        img[8..16].fill(0);
        img
    };
    for (img, saves, label) in [
        (image(157, 0, 0, false, false), true, "157"),
        (image(157, 0, 1, false, false), true, "157, both chips"),
        (image(159, 0, 1, true, false), true, "159"),
        (image(16, 5, 2, true, false), true, "16/5 with 256 bytes"),
        (
            image(16, 5, 0, true, false),
            false,
            "16/5 that declares none",
        ),
        (image(16, 4, 0, true, false), false, "16/4, the FCG-1/2"),
        (ines1(157), true, "157, iNES 1.0"),
        (ines1(159), true, "159, iNES 1.0"),
        (ines1(16), true, "16, iNES 1.0, built with the 24C02"),
        (image(1, 0, 0, true, false), false, "MMC1: no EEPROM"),
    ] {
        let (cart, mapper) = parse(&img).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(cart.has_battery, saves, "{label}");
        assert!(!saves || !mapper.save_data().is_empty(), "{label}");
    }
}
