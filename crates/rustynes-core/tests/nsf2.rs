// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.8.3: NSF2's playback features (`nesdev_wiki/NSF2.xhtml`), and the power cycle of the
//! devices the bus keeps. Tunes and disks written here.

use rustynes_core::Nes;

/// A tune of version 2 at `$8000`: `init` there, `play` at `$8080`, `irq` at `$8100`.
fn tune(flags: u8, init: &[u8], play: &[u8], irq: &[u8]) -> Nes {
    let mut file = vec![0u8; 0x80 + 0x200];
    file[..8].copy_from_slice(b"NESM\x1A\x02\x01\x01");
    file[0x08..0x0E].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x80, 0x80]);
    file[0x7C] = flags;
    for (at, code) in [(0x80, init), (0x100, play), (0x180, irq)] {
        file[at..at + code.len()].copy_from_slice(code);
    }
    Nes::from_nsf(&file).expect("the tune opens")
}

fn run(nes: &mut Nes, frames: usize) {
    for _ in 0..frames {
        nes.run_frame();
    }
}

fn same_after_a_state(nes: &mut Nes) {
    let state = nes.snapshot();
    run(nes, 5);
    let then = nes.snapshot();
    nes.restore(&state).expect("its own state");
    run(nes, 5);
    assert!(nes.snapshot() == then);
}

/// "The period of this timer with a reload value of N will repeat every N+1 cycles."
#[test]
fn the_irq_timer() {
    let init = [
        0xA9, 0xE7, 0x8D, 0x1B, 0x40, // 999 cycles
        0xA9, 0x03, 0x8D, 0x1C, 0x40, //
        0xA9, 0x00, 0x8D, 0xFE, 0xFF, // the handler: $8100
        0xA9, 0x81, 0x8D, 0xFF, 0xFF, //
        0xAD, 0x1C, 0x40, 0x85, 0x13, // it reads back
        0xA9, 0x01, 0x8D, 0x1D, 0x40, 0x58, 0x60, // on; CLI; RTS
    ];
    // PHA; $401D to $12; count in $10-$11; PLA; RTI
    let irq = [
        0x48, 0xAD, 0x1D, 0x40, 0x85, 0x12, 0xE6, 0x10, 0xD0, 0x02, 0xE6, 0x11, 0x68, 0x40,
    ];
    let mut nes = tune(0x10, &init, &[0xE6, 0x14, 0x60], &irq);
    run(&mut nes, 3);
    let count = |nes: &Nes| u64::from(u16::from_le_bytes([nes.wram()[0x10], nes.wram()[0x11]]));
    let (from, cycle) = (count(&nes), nes.cycle());
    assert!(from > 0);
    run(&mut nes, 60);
    assert!((count(&nes) - from).abs_diff((nes.cycle() - cycle) / 1000) <= 1);
    assert_eq!((nes.wram()[0x12], nes.wram()[0x13]), (0x81, 0x03));
    assert!(nes.wram()[0x14] > 55, "PLAY goes on");
    same_after_a_state(&mut nes);
    // Without the feature the addresses are nothing's, and the vector is the program's.
    let mut plain = tune(0, &init, &[0x60], &irq);
    run(&mut plain, 30);
    assert_eq!(count(&plain), 0);
}

/// "The INIT routine will be called twice", and PLAY interrupts the second.
#[test]
fn an_init_that_goes_on() {
    let init = [
        0xC0, 0x81, 0xF0, 0x07, // CPY #$81; BEQ +7
        0x84, 0x10, 0x85, 0x16, 0xE6, 0x11, 0x60, // Y to $10, A to $16; INC $11; RTS
        0x85, 0x17, 0xA2, 0x07, 0xA0, 0x09, 0xA9, 0x05, // A to $17; X = 7, Y = 9, A = 5
        0xE0, 0x07, 0xD0, 0x0D, 0xC0, 0x09, 0xD0, 0x09, // $8013: all as they were?
        0xC9, 0x05, 0xD0, 0x05, 0xE6, 0x12, 0x4C, 0x13, 0x80, // INC $12; again
        0xE6, 0x13, 0x4C, 0x13, 0x80, // no: INC $13
    ];
    let play = [0xE6, 0x14, 0xA9, 0, 0xAA, 0xA8, 0x60]; // INC $14; A = X = Y = 0
    let mut nes = tune(0x20, &init, &play, &[]);
    run(&mut nes, 60);
    let ram = |nes: &Nes, at: usize| nes.wram()[at];
    assert_eq!(
        (ram(&nes, 0x10), ram(&nes, 0x11)),
        (0x80, 1),
        "the first call"
    );
    assert_eq!(
        (ram(&nes, 0x16), ram(&nes, 0x17)),
        (0, 0),
        "the song, both times"
    );
    assert_eq!(ram(&nes, 0x13), 0, "A, X and Y are kept");
    let calls = ram(&nes, 0x14);
    assert!((55..=60).contains(&calls), "{calls} calls in 60 frames");
    // The period and the picture pass each other in here, and no call is lost.
    run(&mut nes, 100);
    assert!((ram(&nes, 0x14) - calls).abs_diff(100) <= 1);
    same_after_a_state(&mut nes);

    // "If this bit is set, the PLAY routine will never be called."
    let mut silent = tune(0x60, &init, &play, &[]);
    run(&mut silent, 60);
    assert_eq!((ram(&silent, 0x14), ram(&silent, 0x11)), (0, 1));
    let turns = ram(&silent, 0x12);
    silent.step_instruction();
    run(&mut silent, 1);
    assert_ne!(ram(&silent, 0x12), turns, "INIT runs");
    // One that returns leaves the player in a loop of its own.
    let mut returns = tune(0x20, &[0x84, 0x10, 0xE6, 0x11, 0x60], &play, &[]);
    run(&mut returns, 60);
    assert_eq!((ram(&returns, 0x10), ram(&returns, 0x11)), (0x81, 2));
    assert!(ram(&returns, 0x14) > 50);
}

/// PLAY suppressed for an ordinary tune.
#[test]
fn a_tune_without_play() {
    let mut nes = tune(0x40, &[0xE6, 0x11, 0x60], &[0xE6, 0x14, 0x60], &[]);
    run(&mut nes, 30);
    assert_eq!((nes.wram()[0x11], nes.wram()[0x14]), (1, 0));
}

/// A power cycle puts the player and the disk drive back to where they start.
#[test]
fn a_power_cycle_is_a_fresh_start_without_a_rom_too() {
    // INIT writes to $6000; PLAY counts there and at $5FF9.
    let play = [0xEE, 0x00, 0x60, 0xAD, 0x00, 0x60, 0x8D, 0xF9, 0x5F, 0x60];
    let mut fresh = tune(0x30, &[0x60], &play, &[]);
    let first = fresh.snapshot();
    run(&mut fresh, 20);
    assert!(fresh.snapshot() != first);
    fresh.power_cycle();
    assert!(fresh.snapshot() == first, "the NSF player");

    // A BIOS that fills PRG-RAM and CHR-RAM, starts the motor, a timer and a sound.
    let mut bios = vec![0u8; 0x2000];
    let program = [
        0xA9, 0x03, 0x8D, 0x23, 0x40, 0xA9, 0x65, 0x8D, 0x25, 0x40, 0x8D, 0x20, 0x40, 0x8D, 0x21,
        0x40, 0xA9, 0x03, 0x8D, 0x22, 0x40, 0x8D, 0x80, 0x40, 0x8D, 0x00, 0x60, 0x8D, 0x00, 0xDF,
        0xA9, 0x00, 0x8D, 0x06, 0x20, 0x8D, 0x06, 0x20, 0xA9, 0x55, 0x8D, 0x07, 0x20, 0x4C, 0x2B,
        0xE0,
    ];
    bios[..program.len()].copy_from_slice(&program);
    bios[0x80] = 0x40;
    bios[0x1FFA..].copy_from_slice(&[0x80, 0xE0, 0x00, 0xE0, 0x80, 0xE0]);
    let mut disk = vec![0x01];
    disk.extend_from_slice(b"*NINTENDO-HVC*");
    disk.resize(65_500, 0);
    let mut nes = Nes::from_disk(&disk, &bios).expect("the disk opens");
    let first = nes.snapshot();
    run(&mut nes, 40);
    assert_eq!(nes.cpu_bus_peek(0x6000), 3);
    nes.power_cycle();
    assert!(nes.snapshot() == first, "the drive");
    nes.set_disk_side(None);
    nes.power_cycle();
    assert_eq!(nes.inserted_disk_side(), None, "nobody put a disk in");
}
