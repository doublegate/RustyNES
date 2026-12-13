//! v3.7.4 (IN-2 / IN-4) — the Hori Track and the Famicom Network Controller
//! read by a real 6502 program.
//!
//! An in-test NROM program strobes `$4016` and stores 32 reads of each port
//! at `$0200` (`$4016`) and `$0300` (`$4017`). Each device's report must
//! appear on D1 of its port in the order the `NESdev` page gives, while the
//! standard pad on the same port keeps D0, so the two coexist as they do on
//! a Famicom.

use rustynes_core::{Buttons, Nes};

/// Strobe, then store 32 reads of `$4016` at `$0200,X` and of `$4017` at
/// `$0300,X`; then spin.
const READ_PROGRAM: &[u8] = &[
    0x78, // SEI
    0xA9, 0x01, // LDA #$01
    0x8D, 0x16, 0x40, // STA $4016
    0xA9, 0x00, // LDA #$00
    0x8D, 0x16, 0x40, // STA $4016
    0xA2, 0x00, // LDX #$00
    0xAD, 0x16, 0x40, // loop: LDA $4016
    0x9D, 0x00, 0x02, // STA $0200,X
    0xAD, 0x17, 0x40, // LDA $4017
    0x9D, 0x00, 0x03, // STA $0300,X
    0xE8, // INX
    0xE0, 0x20, // CPX #$20
    0xD0, 0xEF, // BNE loop
    0x4C, 0x1E, 0xC0, // JMP *
];

fn nrom(program: &[u8]) -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
    rom[..4].copy_from_slice(b"NES\x1A");
    rom[4] = 1;
    rom[5] = 1;
    let prg = &mut rom[16..16 + 0x4000];
    prg[..program.len()].copy_from_slice(program);
    for v in [0x3FFA, 0x3FFC, 0x3FFE] {
        prg[v] = 0x00;
        prg[v + 1] = 0xC0;
    }
    rom
}

/// Run the program with `setup` applied before every frame and return the
/// 32 reads of each port.
fn reads(setup: impl Fn(&mut Nes)) -> ([u8; 32], [u8; 32]) {
    let mut nes = Nes::from_rom(&nrom(READ_PROGRAM)).expect("in-test NROM parses");
    for _ in 0..3 {
        setup(&mut nes);
        nes.run_frame();
    }
    let p0 = std::array::from_fn(|i| nes.peek(0x0200 + u16::try_from(i).unwrap()));
    let p1 = std::array::from_fn(|i| nes.peek(0x0300 + u16::try_from(i).unwrap()));
    (p0, p1)
}

fn bit(reads: &[u8; 32], line: u8) -> Vec<u8> {
    reads.iter().map(|r| (r >> line) & 1).collect()
}

fn msb_first(bits: &[u8]) -> u8 {
    bits.iter().fold(0, |acc, &b| (acc << 1) | b)
}

#[test]
fn hori_track_reports_on_4017_d1_beside_the_p2_pad() {
    let (_, p1) = reads(|nes| {
        nes.set_buttons(1, Buttons::START);
        // Pad: B + Down; axis 1 = +2, axis 2 = -1; rotation L, speed Hi.
        nes.set_hori_track(1, 0b0010_0010, 2, -1, false, true);
    });
    let d1 = bit(&p1, 1);
    assert_eq!(&d1[..8], &[0, 1, 0, 0, 0, 1, 0, 0], "embedded pad, A first");
    let b2 = msb_first(&d1[8..16]);
    // Axis 1 = +2 -> 2 ^ $F = $D; axis 2 = -1 -> $F ^ $F = 0.
    assert_eq!(b2, 0xD0, "axes, XOR $F");
    let b3 = msb_first(&d1[16..24]);
    assert_eq!(b3, 0x80 | (rustynes_core::input_device::HORI_TRACK_ID << 4));
    assert!(d1[24..].iter().all(|&b| b == 1), "1s after the report");
    // The P2 pad still answers on D0 (Start is its fourth bit).
    let d0 = bit(&p1, 0);
    assert_eq!(&d0[..8], &[0, 0, 0, 1, 0, 0, 0, 0], "P2 pad on D0");
}

#[test]
fn network_controller_reports_on_4016_d1_beside_the_p1_pad() {
    let (p0, p1) = reads(|nes| {
        nes.set_buttons(0, Buttons::A);
        // Select, key 5, '.', End.
        nes.set_network_controller(0, 0b100 | (1 << 13) | (1 << 20) | (1 << 23));
    });
    let d1 = bit(&p0, 1);
    let want: Vec<u8> = (0..24)
        .map(|i| u8::from(matches!(i, 2 | 13 | 20 | 23)))
        .collect();
    assert_eq!(&d1[..24], &want[..]);
    assert!(d1[24..].iter().all(|&b| b == 1), "1s after the 24th read");
    assert_eq!(&bit(&p0, 0)[..8], &[1, 0, 0, 0, 0, 0, 0, 0], "P1 pad on D0");
    // Nothing leaks onto $4017 D1.
    assert!(bit(&p1, 1).iter().all(|&b| b == 0));
}

#[test]
fn without_a_device_d1_stays_clear() {
    let (p0, p1) = reads(|nes| nes.set_buttons(0, Buttons::A));
    assert!(bit(&p0, 1).iter().all(|&b| b == 0));
    assert!(bit(&p1, 1).iter().all(|&b| b == 0));
}

#[test]
fn both_devices_survive_a_snapshot_round_trip() {
    let mut nes = Nes::from_rom(&nrom(READ_PROGRAM)).unwrap();
    nes.set_hori_track(1, 0x81, -8, 7, true, false);
    nes.set_network_controller(
        0,
        0x00AB_CDEF & rustynes_core::input_device::NETWORK_CONTROLLER_MASK,
    );
    nes.run_frame();
    let state = nes.snapshot();
    let mut other = Nes::from_rom(&nrom(READ_PROGRAM)).unwrap();
    other.restore(&state).unwrap();
    assert_eq!(other.snapshot(), state);
    assert!(matches!(
        other.expansion_device(1),
        Some(rustynes_core::InputDevice::HoriTrack(_))
    ));
    assert!(matches!(
        other.expansion_device(0),
        Some(rustynes_core::InputDevice::NetworkController(_))
    ));
}
