// SPDX-License-Identifier: GPL-3.0-or-later
//! What the window's own events do to the game (v3.8.3, S5.5): keys held when something
//! else takes the keyboard, the pacing of a game of another region, and what a script
//! paints.

use super::{ActivePacing, App};
use winit::event::ElementState::{Pressed, Released};
use winit::keyboard::{KeyCode, PhysicalKey::Code};

fn app() -> App {
    App::new_native(None, crate::config::Config::default(), None, None)
}

/// nestest, for a console of the given NES 2.0 region.
fn game(dir: &std::path::Path, region: u8) -> std::path::PathBuf {
    let rom = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/roms/nestest/nestest.nes"
    );
    let mut rom = std::fs::read(rom).expect("nestest");
    rom[7] = (rom[7] & 0xF3) | 0x08;
    rom[8..16].fill(0);
    rom[12] = region;
    let path = dir.join(format!("game{region}.nes"));
    std::fs::write(&path, rom).unwrap();
    path
}

/// A key's release reaches the game, and with the window's focus all of them are let go.
#[test]
fn nothing_stays_held_behind_another_window() {
    let mut app = app();
    let held = |app: &App| (app.input.player1().bits(), app.input.fast_forward_held());
    for key in [KeyCode::KeyZ, KeyCode::Tab] {
        app.game_key(Code(key), Pressed);
    }
    app.game_key(Code(crate::input::MICROPHONE_KEY), Pressed);
    app.mouse_pressed = true;
    app.mouse_right_pressed = true;
    assert_ne!(held(&app).0, 0);
    assert!(held(&app).1 && app.input.microphone());
    app.let_go_of_everything();
    assert_eq!(held(&app), (0, false));
    assert!(!app.input.microphone() && !app.mouse_pressed && !app.mouse_right_pressed);

    app.game_key(Code(KeyCode::KeyZ), Pressed);
    app.game_key(Code(KeyCode::KeyZ), Released);
    assert_eq!(held(&app).0, 0);
    // The event itself needs a window; that a release goes by every question of who has
    // the keyboard is in the order of the arm.
    let source = include_str!("../app.rs");
    let arm = source
        .find("WindowEvent::KeyboardInput { event, .. } =>")
        .unwrap();
    let find = |what: &str| source[arm..].find(what).expect("there");
    assert!(find("ElementState::Released {") < find("DebuggerOverlay::wants_keyboard"));
    assert!(source.contains("if !focused {\n                    self.let_go_of_everything();"));
    assert!(source.contains("egui_pointer && state == winit::event::ElementState::Pressed;"));
}

/// A game of another region is paced anew: one frame per refresh of a 60 Hz display is
/// right for one and a fifth too fast for the other.
#[test]
fn a_game_of_another_region_is_paced_anew() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app();
    app.dsync.measured_hz = Some(60.1);
    for (region, pacing) in [
        (0, ActivePacing::Display),
        (1, ActivePacing::Wallclock),
        (0, ActivePacing::Display),
    ] {
        app.load_rom_at(&game(dir.path(), region), 0);
        assert_eq!(app.active_pacing, pacing, "region {region}");
        let period = app.emu.lock().frame_duration;
        assert_eq!(app.dsync.period, period, "region {region}");
    }
}

/// `emu:setScreenBuffer` is on the screen in the redraw it was called in, and gone in the
/// next. The frame shown had been copied before the script ran, so it never was.
#[cfg(feature = "scripting")]
#[test]
fn what_a_script_paints_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = app();
    app.load_rom_at(&game(dir.path(), 0), 0);
    let script = dir.path().join("paint.lua");
    std::fs::write(
        &script,
        "local n = 0\nemu.onFrame(function()\n  n = n + 1\n  if n == 1 then\n    \
         local t = {}\n    for i = 1, 256 * 240 do t[i] = 0x112233FF end\n    \
         emu:setScreenBuffer(t)\n  end\nend)\n",
    )
    .unwrap();
    app.load_script_from_path(&script);
    assert!(app.script.is_some());
    let mut wait = std::time::Duration::ZERO;
    app.pump_scripts(&mut wait);
    let painted = app.script_screen.as_ref().expect("painted");
    assert_eq!(painted.len(), 256 * 240 * 4);
    assert!(painted.chunks(4).all(|px| px == [0x11, 0x22, 0x33, 0xFF]));
    app.pump_scripts(&mut wait);
    assert!(app.script_screen.is_none());
    // Nor does it stay when the game is gone.
    app.script_screen = Some(vec![0; 4]);
    app.close_rom();
    app.pump_scripts(&mut wait);
    assert!(app.script_screen.is_none());
    // Every present path of one console shows it.
    let source = include_str!("../app.rs");
    let shows = |what: &str| source.matches(what).count();
    assert_eq!(shows("gfx.render_with_overlay("), 5);
    assert_eq!(shows("gfx.render_with_overlay(shown,"), 5);
}

/// v3.8.3 (`T-LUA-TAS-CELLS`) — a script's looks reach the cells the piano roll has shown,
/// and a script that raises is asked no further in that redraw.
#[cfg(feature = "scripting")]
#[test]
fn a_script_is_asked_about_the_cells_on_the_screen() {
    use crate::debugger::tas_cells::{CellLook, TasCells};
    let mut engine = rustynes_script::ScriptEngine::new().unwrap();
    engine
        .load(
            "calls = 0\ntastudio:onqueryitembg(function(frame, column)\n  calls = calls + 1\n  \
             if frame == 9 then error('no') end\n  \
             if frame == 2 and column == 1 then return 0x102030FF end\nend)\n\
             tastudio:onqueryitemicon(function(frame, column)\n  \
             if column == 0 then return 'eye' end\nend)\n",
        )
        .unwrap();
    let mut cells = TasCells::default();
    let draw = |cells: &mut TasCells, frame| {
        cells.begin();
        [cells.draw((frame, 0)), cells.draw((frame, 1))]
    };
    assert_eq!(draw(&mut cells, 2), [None, None]);
    super::ask_for_cells(&engine, &mut cells, (1, 1)).unwrap();
    let icon = CellLook {
        icon: Some("eye".into()),
        ..CellLook::default()
    };
    let colour = CellLook {
        background: Some(0x1020_30FF),
        ..CellLook::default()
    };
    assert_eq!(draw(&mut cells, 2), [Some(icon), Some(colour)]);
    assert_eq!(cells.wanted(1, 1), []);
    assert!(crate::debugger::tas_cells::icon("eye").is_some());
    draw(&mut cells, 9);
    assert!(super::ask_for_cells(&engine, &mut cells, (1, 1)).is_err());
    assert_eq!(cells.wanted(1, 1).len(), 1, "it goes on with the next cell");
}
