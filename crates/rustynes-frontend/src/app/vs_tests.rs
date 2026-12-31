// SPDX-License-Identifier: GPL-3.0-or-later
//! The Vs. System's light gun and protection notice in the shell (v3.8.4).

use super::App;
use crate::config::ExpansionDevice;
use rustynes_core::InputDevice;

/// Our own gun ROM (`tests/roms/vs/build.py`), its Vs. hardware type set to `hardware`.
fn opened(hardware: u8, expansion: ExpansionDevice) -> (App, tempfile::TempDir) {
    let rom = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/roms/vs/gun.nes");
    let mut rom = std::fs::read(rom).expect("the ROM");
    rom[13] |= hardware << 4;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.nes");
    std::fs::write(&path, rom).unwrap();
    let mut config = crate::config::Config::default();
    config.input.expansion_device = expansion;
    let mut app = App::new_native(None, config, None, None);
    app.load_rom_at(&path, 0);
    (app, dir)
}

/// Whether port 1 has the Vs. gun, and whether port 2 has anything.
fn ports(app: &App) -> (bool, bool) {
    let emu = app.emu.lock();
    let nes = emu.nes.as_ref().expect("a game");
    let gun = matches!(nes.expansion_device(0), Some(InputDevice::Zapper(z)) if z.is_vs());
    (gun, nes.expansion_device(1).is_some())
}

fn said(app: &App) -> String {
    let said = app.ui.status_message.as_ref().expect("said");
    said.text.clone()
}

#[test]
fn a_game_whose_header_asks_for_the_gun_gets_it_and_the_player_is_told() {
    let (mut app, _dir) = opened(0, ExpansionDevice::None);
    assert_eq!(ports(&app), (true, false));
    assert!(
        said(&app).contains(crate::t!(StatusVsGunConnected)),
        "{}",
        said(&app)
    );
    app.latch_input();
    assert_eq!(ports(&app), (true, false), "and keeps it");
    app.do_power_cycle();
    assert_eq!(ports(&app), (true, false), "over a power cycle too");
}

#[test]
fn the_players_own_choice_comes_first() {
    let (app, _dir) = opened(0, ExpansionDevice::Vaus);
    app.latch_input();
    assert_eq!(ports(&app), (false, true));
    assert!(
        said(&app).contains(crate::t!(StatusVsGunMissing)),
        "{}",
        said(&app)
    );
    // "Zapper" is the cabinet's own on a cabinet.
    let (app, _dir) = opened(0, ExpansionDevice::Zapper);
    app.latch_input();
    assert_eq!(ports(&app), (true, false));
}

/// The mouse aims and shoots, by the events the window gives, with nothing chosen under
/// Input: what the game reads changes with it.
#[test]
fn the_mouse_is_the_gun() {
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    for chosen in [ExpansionDevice::None, ExpansionDevice::Zapper] {
        let (mut app, _dir) = opened(0, chosen);
        app.window_size = (1024, 960);
        // The trigger, and the lines on which the gun sees light.
        let report = |app: &App| {
            app.latch_input();
            let mut emu = app.emu.lock();
            let nes = emu.nes.as_mut().unwrap();
            for _ in 0..12 {
                nes.run_frame();
            }
            (nes.cpu_bus_peek(0x6008), nes.cpu_bus_peek(0x600E) > 0)
        };
        // The box is around pixel (128, 112) of the picture.
        let aim = |app: &mut App, (x, y): (u16, u16)| {
            let at = crate::gfx::window_to_nes_pixel;
            let (w, h) = app.window_size;
            let aspect = app.config.ui.pixel_aspect_correction;
            let crop = crate::gfx::effective_overscan(
                app.config.graphics.hide_overscan,
                app.config.graphics.overscan,
            );
            let position = (0..h)
                .step_by(2)
                .flat_map(|cy| {
                    (0..w)
                        .step_by(2)
                        .map(move |cx| (f64::from(cx), f64::from(cy)))
                })
                .find(|&(cx, cy)| at(w, h, aspect, crop, cx, cy) == Some((x, y)))
                .expect("a place in the window");
            app.pointer_event(&WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: position.into(),
            });
        };
        let button = |app: &mut App, state| {
            app.pointer_event(&WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state,
                button: MouseButton::Left,
            });
        };
        assert_eq!(report(&app), (0, false), "no pointer yet");
        aim(&mut app, (128, 112));
        assert_eq!(report(&app), (0, true), "in the box");
        button(&mut app, ElementState::Pressed);
        assert_eq!(report(&app), (1, true), "pulled");
        aim(&mut app, (20, 200));
        assert_eq!(report(&app), (1, false), "in the dark");
        button(&mut app, ElementState::Released);
        assert_eq!(report(&app), (0, false), "let go");
    }
}

/// A movie brings its own gun, whatever is chosen under Input; and the settings' device is
/// named where there is none.
#[test]
fn the_replay_window_names_the_gun_that_is_there() {
    let (app, _dir) = opened(0, ExpansionDevice::NetworkController);
    let port1 = |gun| {
        app.build_replay_info((rustynes_core::Region::Ntsc, gun))
            .port1
    };
    assert_eq!(
        (port1(true), port1(false)),
        ("Vs. light gun", "Network Controller")
    );
}

/// Netplay sends pads only, so neither side has a gun: a peer on another host has none.
#[test]
fn netplay_plays_without_the_gun() {
    let (mut app, _dir) = opened(0, ExpansionDevice::None);
    app.handle_netplay_request(crate::debugger::NetplayRequest::Host {
        port: 0,
        num_players: 2,
    });
    assert!(app.netplay.is_active());
    rustynes_core::power_on_for_movie(app.emu.lock().nes.as_mut().unwrap());
    app.latch_input();
    app.sync_expansion_device();
    assert_eq!(ports(&app), (false, false));
    app.handle_netplay_request(crate::debugger::NetplayRequest::Leave);
    assert_eq!(ports(&app), (true, false), "back once it is over");
}

#[test]
fn a_missing_protection_is_said() {
    let (app, _dir) = opened(0, ExpansionDevice::None);
    assert!(!said(&app).contains("copy protection"), "{}", said(&app));
    let (app, _dir) = opened(4, ExpansionDevice::None);
    let said = said(&app);
    assert!(said.contains("copy protection"), "{said}");
    assert!(said.contains(crate::t!(StatusVsGunConnected)), "{said}");
    // Not the green of "Loaded", and the same English the core has for the other hosts.
    let line = app.ui.status_message.as_ref().unwrap();
    assert_eq!(line.color, crate::ui_shell::StatusMessage::info("").color);
    let emu = app.emu.lock();
    let core = emu.nes.as_ref().unwrap().vs_protection_notice();
    assert_eq!(core, Some(crate::t!(StatusVsProtectionMissing)));
}
