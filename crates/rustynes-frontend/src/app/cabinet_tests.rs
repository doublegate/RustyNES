// SPDX-License-Identifier: GPL-3.0-or-later
//! A Vs. `DualSystem` cabinet in the shell (v3.8.3, S5.4): it lies in `dual` and leaves
//! `nes` empty, which much of `App` took for "no game".

use super::App;

fn app() -> App {
    let rom = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/roms/nestest/nestest.nes"
    );
    let rom = std::fs::read(rom).expect("nestest");
    let app = App::new_native(None, crate::config::Config::default(), None, None);
    let dual = rustynes_core::VsDualSystem::from_rom(&rom).expect("a cabinet");
    app.emu.lock().set_dual(Box::new(dual));
    app
}

/// Reset reaches both consoles. It did nothing.
#[test]
fn reset_resets_both_consoles() {
    let mut app = app();
    let pcs = |app: &App| {
        let emu = app.emu.lock();
        let dual = emu.dual.as_ref().unwrap();
        [dual.main().cpu().pc, dual.sub().cpu().pc]
    };
    let start = {
        app.do_reset();
        pcs(&app)
    };
    app.emu.lock().dual.as_mut().unwrap().run_frame();
    assert!(pcs(&app).iter().zip(start).all(|(now, then)| *now != then));
    app.do_reset();
    assert_eq!(pcs(&app), start);
}

/// A screenshot is of both screens, as they are shown.
#[test]
fn a_screenshot_shows_both_screens() {
    let mut app = app();
    let dir = tempfile::tempdir().unwrap();
    app.data_dir = Some(dir.path().into());
    app.take_screenshot();
    let shot = std::fs::read_dir(dir.path().join("screenshots"))
        .expect("written")
        .next()
        .expect("one")
        .unwrap()
        .path();
    let png = std::fs::read(shot).unwrap();
    let size = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    let (_, w, h) = app.game_picture().unwrap();
    assert_eq!((size(16), size(20)), (w, h));
    assert!(w > 256 || h > 240);
}

/// A movie or a match is refused for what it is, and not for want of a game.
#[test]
fn netplay_is_refused_as_a_cabinet() {
    let mut app = app();
    app.handle_netplay_request(crate::debugger::NetplayRequest::Host {
        port: 0,
        num_players: 2,
    });
    let said = app.ui.status_message.as_ref().expect("said");
    assert!(
        said.text.contains(crate::t!(MovieRefusedCabinet)),
        "{}",
        said.text
    );
}
