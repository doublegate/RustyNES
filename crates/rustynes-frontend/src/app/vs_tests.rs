// SPDX-License-Identifier: GPL-3.0-or-later
//! The Vs. System's light gun and protection notice in the shell (v3.8.4).

use super::App;
use crate::config::ExpansionDevice;
use rustynes_core::InputDevice;

/// Our own gun ROM (`tests/roms/vs/build.py`), its Vs. hardware type set to `hardware`.
fn opened(hardware: u8, expansion: ExpansionDevice) -> (App, tempfile::TempDir) {
    opened_as(hardware, expansion, true)
}

/// [`opened`], and whether the header `asks` for the gun.
fn opened_as(hardware: u8, expansion: ExpansionDevice, asks: bool) -> (App, tempfile::TempDir) {
    let rom = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/roms/vs/gun.nes");
    let mut rom = std::fs::read(rom).expect("the ROM");
    rom[13] |= hardware << 4;
    if !asks {
        rom[15] = 0;
    }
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

/// A game opened from the menu has its settings saved, for the list of recent games. That
/// this failed stands first and in red, and the notice is added to it.
#[test]
fn the_notice_stands_beside_settings_that_could_not_be_saved() {
    let (mut app, dir) = opened(0, ExpansionDevice::None);
    let blocker = dir.path().join("not-a-dir");
    std::fs::write(&blocker, b"x").unwrap();
    app.config_path = Some(blocker.join("config.toml"));
    app.load_rom_at(&dir.path().join("game.nes"), 0);
    let line = app.ui.status_message.as_ref().unwrap();
    assert!(line.is_error(), "{}", line.text);
    assert!(
        line.text.ends_with(crate::t!(StatusVsGunConnected)),
        "{}",
        line.text
    );
}

/// The first frame after a movie's last is the player's, in a turn of several frames too,
/// between which nothing is latched: the pads and the gun are theirs, not the movie's last.
#[test]
fn the_first_frame_after_a_movie_is_the_players() {
    use rustynes_core::{Buttons, FrameInput};
    for (chosen, gun_stays) in [
        (ExpansionDevice::None, true),
        (ExpansionDevice::Vaus, false),
    ] {
        let (app, _dir) = opened(0, chosen);
        let inputs = app.frame_inputs();
        let mut emu = app.emu.lock();
        let crate::emu::EmuCore { movie, nes, .. } = &mut *emu;
        let nes = nes.as_mut().unwrap();
        movie.start_recording_power_on(nes, false);
        let mut recorded = movie.finish_recording().unwrap();
        nes.set_expansion_device(1, None);
        nes.set_light_gun(128, 112, true);
        let mut input = FrameInput::new(Buttons::A, Buttons::B);
        input.extra = Some(rustynes_core::ExtraInput::capture(nes));
        recorded.frames = vec![input; 2];
        movie.start_playback(nes, recorded).unwrap();
        emu.latch(&inputs);
        let mut sinks = crate::emu::FrameSinks {
            audio: None,
            #[cfg(feature = "retroachievements")]
            ra: None,
        };
        for _ in 0..3 {
            emu.produce_one_frame(&inputs, &mut sinks);
        }
        assert!(!emu.movie.is_playing());
        let nes = emu.nes.as_ref().unwrap();
        let held = rustynes_core::FrameInput::held_on(nes);
        assert_eq!((held.p1, held.p2), (Buttons::empty(), Buttons::empty()));
        let gun = format!("{:?}", nes.expansion_device(0));
        assert!(!gun.contains("trigger: true"), "{chosen:?}: {gun}");
        drop(emu);
        assert_eq!(ports(&app), (gun_stays, !gun_stays), "{chosen:?}");
    }
}

/// Two consoles have no gun here: neither gets one, from the settings, the header or a
/// state, so that the pads of players 1 and 3 work, and the player is told.
#[test]
fn a_cabinet_of_two_consoles_has_no_gun() {
    for chosen in [ExpansionDevice::None, ExpansionDevice::Zapper] {
        let (app, _dir) = opened(5, chosen);
        assert!(
            said(&app).contains(crate::t!(StatusVsGunTwoConsoles)),
            "{}",
            said(&app)
        );
        let guns = |app: &App| {
            let emu = app.emu.lock();
            let dual = emu.dual.as_ref().expect("a cabinet");
            [dual.main(), dual.sub()].map(|nes| nes.expansion_device(0).is_some())
        };
        app.latch_input();
        assert_eq!(guns(&app), [false; 2], "{chosen:?}");
        {
            let mut emu = app.emu.lock();
            let dual = emu.dual.as_mut().unwrap();
            dual.main_mut().set_light_gun(1, 2, true);
            dual.sub_mut().set_light_gun(1, 2, true);
            let state = dual.snapshot();
            dual.restore(&state).unwrap();
        }
        assert_eq!(guns(&app), [true; 2]);
        app.latch_input();
        assert_eq!(guns(&app), [false; 2], "{chosen:?}, from a state");
    }
}

/// The replay window and the input display name what is plugged in: a movie takes the
/// chosen device off and brings its own.
#[test]
fn what_is_plugged_in_is_named_and_not_the_setting() {
    use crate::debugger::ExpansionMini;
    let (app, _dir) = opened(0, ExpansionDevice::Vaus);
    let named = |app: &App| {
        let emu = app.emu.lock();
        let (region, ports) = super::region_and_ports(emu.nes.as_ref());
        drop(emu);
        let info = app.build_replay_info((region, ports));
        let pads = [rustynes_core::Buttons::empty(); 4];
        let mini = app.input_miniatures_snapshot(pads, 2, ports);
        ((info.port1, info.port2), mini)
    };
    let (ports, mini) = named(&app);
    assert_eq!(ports, ("Standard pad", "Arkanoid Vaus"));
    assert!(
        matches!(mini.expansion, ExpansionMini::Vaus { .. }),
        "{mini:?}"
    );
    assert_eq!(mini.port, 1, "drawn in the place of its own port's pad");
    {
        // As a movie with the gun and a pad leaves it.
        let mut emu = app.emu.lock();
        let nes = emu.nes.as_mut().unwrap();
        nes.set_expansion_device(1, None);
        nes.set_light_gun(1, 2, false);
    }
    let (ports, mini) = named(&app);
    assert_eq!(ports, ("Vs. light gun", "Standard pad"));
    assert!(
        matches!(mini.expansion, ExpansionMini::Zapper { .. }),
        "{mini:?}"
    );
    assert_eq!(mini.port, 0);
    // Its trigger and aim are the plugged gun's, a movie's here, and not the mouse's.
    for (x, trigger) in [(1, true), (1, false), (u16::MAX, true)] {
        app.emu
            .lock()
            .nes
            .as_mut()
            .unwrap()
            .set_light_gun(x, 2, trigger);
        let on_screen = x == 1;
        assert_eq!(
            named(&app).1.expansion,
            ExpansionMini::Zapper { trigger, on_screen }
        );
    }
    // With both ports taken the display has room for port 1's.
    app.emu.lock().nes.as_mut().unwrap().set_paddle(1, 0, false);
    let (ports, mini) = named(&app);
    assert_eq!(ports, ("Vs. light gun", "Arkanoid Vaus"));
    assert!(
        matches!(mini.expansion, ExpansionMini::Zapper { .. }),
        "{mini:?}"
    );
    assert_eq!(mini.port, 0);
}

/// The option that allows opposite directions reaches the frame, where the two pads beside
/// the gun are joined.
#[test]
fn the_option_for_opposite_directions_reaches_the_frame() {
    let (mut app, _dir) = opened(0, ExpansionDevice::None);
    for allowed in [true, false] {
        app.config.input.allow_opposing_directions = allowed;
        assert_eq!(app.frame_inputs().opposing_directions, allowed);
    }
}

/// The editor's movie is exported without devices, and played without the gun.
#[test]
fn the_tas_editor_begins_without_the_gun() {
    let (app, _dir) = opened(0, ExpansionDevice::None);
    app.latch_input();
    assert!(ports(&app).0);
    let mut emu = app.emu.lock();
    let _ = crate::tastudio::TasEditor::new_from_power_on(emu.nes.as_mut().unwrap(), 1 << 20, 8);
    drop(emu);
    assert!(!ports(&app).0);
}

/// A state made with the gun, loaded where another device is chosen or where the header
/// asks for none: the gun goes with the next frame, or player 1 had no pad for good.
#[test]
fn a_states_gun_does_not_stay_where_none_is_chosen() {
    let gun = {
        let (app, _dir) = opened(0, ExpansionDevice::Zapper);
        app.latch_input();
        assert_eq!(ports(&app), (true, false));
        app.emu.lock().nes.as_ref().unwrap().snapshot()
    };
    for (asks, chosen, left) in [
        (true, ExpansionDevice::None, (true, false)),
        (true, ExpansionDevice::Zapper, (true, false)),
        (true, ExpansionDevice::Vaus, (false, true)),
        (false, ExpansionDevice::None, (false, false)),
        (false, ExpansionDevice::Vaus, (false, true)),
    ] {
        let (app, _dir) = opened_as(0, chosen, asks);
        app.emu.lock().nes.as_mut().unwrap().restore(&gun).unwrap();
        assert!(ports(&app).0, "the state brings it");
        app.latch_input();
        assert_eq!(ports(&app), left, "asks {asks}, {chosen:?}");
    }
}

/// A movie has its own devices. One of pads alone, as an imported one is, plays with pads,
/// though the header asks for the gun; one with the gun plays with it; and the player's own
/// comes back afterwards.
#[test]
fn a_movie_plays_with_its_own_devices() {
    use rustynes_core::{Buttons, FrameInput};
    for chosen in [
        ExpansionDevice::None,
        ExpansionDevice::Zapper,
        ExpansionDevice::NetworkController,
    ] {
        for with_gun in [false, true] {
            let (app, _dir) = opened(0, chosen);
            app.latch_input();
            let mut emu = app.emu.lock();
            let crate::emu::EmuCore { movie, nes, .. } = &mut *emu;
            let nes = nes.as_mut().unwrap();
            movie.start_recording_power_on(nes, false);
            let mut recorded = movie.finish_recording().unwrap();
            nes.set_light_gun(128, 112, true);
            let extra = with_gun.then(|| rustynes_core::ExtraInput::capture(nes));
            let mut input = FrameInput::new(Buttons::A, Buttons::empty());
            input.extra = extra;
            recorded.frames = vec![input; 12];
            movie.start_playback(nes, recorded).unwrap();
            drop(emu);
            // Whole, with what the game has read of it: a gun plugged in anew has read
            // nothing.
            let on_port_1 = |app: &App| {
                let emu = app.emu.lock();
                format!("{:?}", emu.nes.as_ref().unwrap().expansion_device(0))
            };
            for frame in 0..12 {
                let before = on_port_1(&app);
                app.latch_input();
                app.sync_expansion_device();
                assert_eq!(on_port_1(&app), before, "{chosen:?}, frame {frame}");
                let mut emu = app.emu.lock();
                let crate::emu::EmuCore { movie, nes, .. } = &mut *emu;
                let nes = nes.as_mut().unwrap();
                assert!(movie.before_frame(nes));
                nes.run_frame();
                drop(emu);
                assert_eq!(ports(&app).0, with_gun, "{chosen:?}, frame {frame}");
            }
            // The first of the ten bits is the pad's A, or nothing on the gun; the eighth
            // is the pad's Right, or the trigger.
            let mut emu = app.emu.lock();
            let nes = emu.nes.as_mut().unwrap();
            let read = [0x6001, 0x6008].map(|at| nes.cpu_bus_peek(at));
            assert_eq!(read, if with_gun { [0, 1] } else { [1, 0] });
            let crate::emu::EmuCore { movie, nes, .. } = &mut *emu;
            movie.stop_playback(nes.as_mut());
            drop(emu);
            app.latch_input();
            let own = chosen != ExpansionDevice::NetworkController;
            assert_eq!(ports(&app).0, own, "the player's own again");
        }
    }
}

/// The gun that is connected stays as it is when the devices are connected again, in the
/// middle of a report too; any other goes, and so does whatever covers the cabinet's stick.
#[test]
fn connecting_the_devices_again_does_not_reset_the_gun() {
    let (app, _dir) = opened(0, ExpansionDevice::None);
    let whole = |app: &App| {
        let emu = app.emu.lock();
        format!("{:?}", emu.nes.as_ref().unwrap().expansion_device(0))
    };
    app.latch_input();
    let fresh = whole(&app);
    for _ in 0..12 {
        app.emu.lock().nes.as_mut().unwrap().run_frame();
    }
    let before = whole(&app);
    assert_ne!(before, fresh, "it has been read");
    app.sync_expansion_device();
    assert_eq!(whole(&app), before);
    let zapper = InputDevice::Zapper(rustynes_core::ZapperState::new());
    app.emu
        .lock()
        .nes
        .as_mut()
        .unwrap()
        .set_expansion_device(1, Some(zapper));
    app.sync_expansion_device();
    assert_eq!((whole(&app), ports(&app)), (before.clone(), (true, false)));
    app.emu.lock().nes.as_mut().unwrap().set_paddle(1, 9, true);
    app.sync_expansion_device();
    assert_eq!((whole(&app), ports(&app)), (before, (true, false)));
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
