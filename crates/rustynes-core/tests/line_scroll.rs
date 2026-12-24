//! v3.8.2 S2.3: the scroll each line of the picture was really drawn with, which
//! the sprite-owner capture records beside the sprites. A ghost race finds the
//! camera of a game nobody made a map for from it.
//!
//! Run on `ghost_demo.nes` (CC0), whose camera follows its player across two
//! screens and is in RAM, so the right answer is known without the PPU.

#![cfg(feature = "debug-hooks")]

use std::path::Path;

use rustynes_core::rustynes_cpu::Bus as _;
use rustynes_core::rustynes_ppu::LineScroll;
use rustynes_core::{Buttons, Nes};

fn demo() -> Nes {
    let rom = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/ghost/ghost_demo.nes");
    let mut nes = Nes::from_rom(&std::fs::read(rom).expect("the demo")).expect("loads");
    for _ in 0..8 {
        nes.run_frame();
    }
    nes
}

/// Where in the 512 pixels of two nametables a line's left edge is.
fn left_edge(line: LineScroll) -> u16 {
    assert_eq!(line.nt_addr >> 12, 2, "a nametable address: {line:?}");
    let x = (line.nt_addr >> 10 & 1) * 256 + (line.nt_addr & 31) * 8 + u16::from(line.fine_x);
    (x + 512 - LineScroll::X) % 512
}

fn row(line: LineScroll) -> u16 {
    (line.nt_addr >> 5 & 31) * 8 + u16::from(line.fine_y)
}

/// The camera of the demo, at every fine scroll and across the seam between the
/// nametables; and the same bytes the debugger's record of every pixel has.
#[test]
fn every_line_says_the_scroll_it_was_drawn_with() {
    let mut nes = demo();
    nes.set_sprite_owner_capture(true);
    nes.set_pixel_provenance(true);
    let mut seen = std::collections::BTreeSet::new();
    let mut shown = 0;
    for _ in 0..400 {
        nes.set_buttons(0, Buttons::RIGHT);
        // The demo's vertical blank shows the camera, then moves it on.
        let wram = nes.wram();
        let next = u16::from_le_bytes([wram[0x13], wram[0x14]]);
        nes.run_frame();
        let lines = nes.sprite_owner_frame().expect("armed").lines();
        assert_eq!(lines.len(), 240);
        let prov = nes.pixel_provenance().expect("armed");
        // Line 0 of the other record is the next picture's already.
        for (y, line) in (1..240u16).zip(&lines[1..]) {
            assert_eq!((left_edge(*line), row(*line)), (shown, y));
            let p = prov.get(LineScroll::X.into(), y.into()).expect("on screen");
            assert_eq!(
                (line.nt_addr, line.fine_x, line.fine_y),
                (p.nt_addr, p.fine_x, p.fine_y)
            );
        }
        seen.insert(shown % 8);
        shown = next;
    }
    assert_eq!(seen.len(), 8, "every fine scroll");
    assert!(shown > 200, "the seam was in the picture: {shown}");
}

/// A scroll written in mid-frame, as a status bar is made, is on the lines after it
/// and not on those before.
#[test]
fn a_split_screen_has_two_scrolls() {
    let mut nes = demo();
    nes.set_sprite_owner_capture(true);
    while nes.ppu_snapshot().scanline != 100 {
        nes.step_instruction();
    }
    nes.bus_mut().cpu_write(0x2005, 43);
    nes.bus_mut().cpu_write(0x2005, 0);
    nes.run_frame();
    let lines = nes.sprite_owner_frame().expect("armed").lines();
    assert!((1..100).all(|y| left_edge(lines[y]) == 0));
    assert!((102..240).all(|y| left_edge(lines[y]) == 43), "{lines:?}");
}

/// What was drawn before a restore is not said of the picture after it.
#[test]
fn a_restore_forgets_the_lines_too() {
    let mut nes = demo();
    nes.set_sprite_owner_capture(true);
    nes.run_frame();
    let state = nes.snapshot();
    let lines = |nes: &Nes| nes.sprite_owner_frame().expect("armed").lines().to_vec();
    assert!(lines(&nes)[1..].iter().all(|l| l.nt_addr != 0));
    nes.restore(&state).expect("its own state");
    assert!(lines(&nes).iter().all(|l| *l == LineScroll::default()));
    nes.run_frame();
    assert!(lines(&nes)[1..].iter().all(|l| l.nt_addr != 0));
}
