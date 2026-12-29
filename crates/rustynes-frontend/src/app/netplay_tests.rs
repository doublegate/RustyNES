// SPDX-License-Identifier: GPL-3.0-or-later
//! What `App` does around a netplay session (v3.8.3): why none starts, what the console
//! is kept from while one runs, and the pause before it. The sessions here listen on a
//! free port of this machine, and nobody joins them.

use super::App;
use crate::config::ExpansionDevice;
use crate::debugger::NetplayRequest;
use crate::netplay_ui::NetplayPhase;

const HOST: NetplayRequest = NetplayRequest::Host {
    port: 0,
    num_players: 2,
};

fn app(game: bool) -> App {
    let mut app = App::new_native(None, crate::config::Config::default(), None, None);
    if game {
        let rom = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/roms/nestest/nestest.nes"
        );
        app.load_rom_at(std::path::Path::new(rom), 0);
    }
    app
}

fn hosting() -> App {
    let mut app = app(true);
    app.handle_netplay_request(HOST);
    assert_eq!(app.netplay.phase(), NetplayPhase::Connecting);
    app
}

/// Every refusal is on the status line, and leaves the game alone.
#[test]
fn a_refusal_is_shown() {
    let join = |to: &str| NetplayRequest::Join { remote: to.into() };
    let spectate = |to: &str| NetplayRequest::Spectate { remote: to.into() };
    let watch = |id: &str| NetplayRequest::EdgeSpectate {
        match_id: id.into(),
    };
    for (game, request, says) in [
        (false, HOST, crate::t!(NpNeedsGame)),
        (false, join("127.0.0.1:7000"), crate::t!(NpNeedsGame)),
        (true, join("127.0.0.1"), "\"127.0.0.1\""),
        (true, spectate("some.host:7000"), "\"some.host:7000\""),
        (true, watch("abc"), crate::t!(NpEdgeNeeds)),
    ] {
        let mut app = app(game);
        app.ui.status_message = None;
        app.handle_netplay_request(request.clone());
        let said = app.ui.status_message.as_ref().expect("said");
        assert!(
            said.is_error() && said.text.contains(says),
            "{request:?}: {}",
            said.text
        );
        assert!(!app.netplay.is_active());
    }
}

/// Nothing of this side's own reaches a console that netplay runs: not the microphone key,
/// not a mouse or light gun, not a setting. What was set waits for the end.
#[test]
fn netplay_has_the_console_to_itself() {
    let mut app = hosting();
    let key = winit::keyboard::PhysicalKey::Code(crate::input::MICROPHONE_KEY);
    app.input
        .handle_key(key, winit::event::ElementState::Pressed);
    assert!(app.frame_inputs().microphone);
    app.config.input.expansion_device = ExpansionDevice::Zapper;
    app.config.input.four_score = true;
    app.latch_input();
    app.sync_expansion_device();
    let device = |app: &App| {
        let mut emu = app.emu.lock();
        let nes = emu.nes.as_mut().unwrap();
        (
            nes.expansion_device(1).is_some(),
            nes.bus_mut().microphone(),
        )
    };
    assert_eq!(device(&app), (false, false));
    app.handle_netplay_request(NetplayRequest::Leave);
    assert_eq!(device(&app), (true, false), "the setting, once it is over");
    app.latch_input();
    assert_eq!(device(&app), (true, true));
}

/// A session cannot be paused, so asking for one ends the pause, and with it the silence.
/// If nothing comes of it, the pause is back.
#[test]
fn a_pause_gives_way_to_netplay() {
    // It is back before the emulation thread has the game again.
    let source = include_str!("../app.rs");
    let leave = source.split("fn end_netplay(&mut self) {").nth(1).unwrap();
    let find = |what: &str| leave.find(what).unwrap();
    assert!(find("self.now_paused(true);") < find("set_netplay_paused(false)"));
    assert!(find("self.apply_what_netplay_held_back();") < find("set_netplay_paused(false)"));
    let mut app = app(true);
    app.set_paused(true);
    app.handle_netplay_request(HOST);
    assert!(!app.ui.paused, "the sound would stand still");
    app.handle_netplay_request(NetplayRequest::Leave);
    assert!(app.ui.paused, "as it was");
    app.set_paused(false);
    app.handle_netplay_request(HOST);
    app.handle_netplay_request(NetplayRequest::Leave);
    assert!(!app.ui.paused);
}

/// There is one way out ([`App::end_netplay`]), and one state that is outside.
#[test]
fn there_is_one_way_out_of_netplay() {
    let production = |text: &'static str| text.split("\nmod tests {").next().unwrap();
    let app = production(include_str!("../app.rs"));
    let all = [
        app,
        include_str!("leave_ops.rs"),
        include_str!("race_ops.rs"),
        include_str!("find_ops.rs"),
    ];
    let leaves = all.map(|text| text.matches("netplay.leave()").count());
    assert_eq!(
        leaves,
        [1, 0, 0, 0],
        "somebody ends a session by themselves"
    );
    let end = app.split("fn end_netplay(&mut self) {").nth(1).unwrap();
    assert!(end.find("self.netplay.leave();") < end.find("\n    }\n"));
    let ui = production(include_str!("../netplay_ui.rs"));
    assert_eq!(ui.matches("self.state = NetplayState::Idle").count(), 1);
}

/// Whichever way a session ends, it ends whole: the game is the player's again with its
/// memory as it was, the settings changed meanwhile are in it, the pause is back, and the
/// emulation thread has it. Closing the game and opening another one end it too: the match
/// went on over a game that was gone, or on another one.
#[cfg(feature = "emu-thread")]
#[test]
fn every_way_out_of_netplay_is_whole() {
    type Out = fn(&mut App);
    let leave: Out = |app| app.handle_netplay_request(NetplayRequest::Leave);
    let nestest = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/roms/nestest/nestest.nes"
    );
    assert!(std::path::Path::new(nestest).exists());
    let ways: [(&str, Out); 7] = [
        ("leave", leave),
        ("unwritten save", App::leave_netplay_for_unwritten_save),
        ("a failed one", |app| {
            let taken = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
            app.handle_netplay_request(NetplayRequest::Host {
                port: taken.local_addr().unwrap().port(),
                num_players: 2,
            });
            assert_eq!(app.netplay.phase(), NetplayPhase::Error);
            app.handle_netplay_request(NetplayRequest::Leave);
        }),
        ("another in its place", |app| {
            app.handle_netplay_request(HOST);
            app.handle_netplay_request(NetplayRequest::Leave);
        }),
        ("close", App::close_rom),
        ("open", |app| {
            let rom = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tests/roms/nestest/nestest.nes"
            );
            app.load_rom_from_path(std::path::Path::new(rom));
        }),
        ("quit", App::shut_down),
    ];
    for (name, out) in ways {
        let mut app = app(true);
        app.emu_thread = Some(crate::emu_thread::EmuThread::without_thread());
        app.emu.lock().nes.as_mut().unwrap().wram_mut()[0x300] = 0x5A;
        app.set_paused(true);
        app.handle_netplay_request(HOST);
        app.config.input.four_score = true;
        app.config.input.expansion_device = ExpansionDevice::Zapper;
        out(&mut app);
        assert!(!app.netplay.is_active(), "{name}: the session goes on");
        // A game that is opened runs, as it does without netplay.
        assert_eq!(app.ui.paused, name != "open", "{name}: the pause");
        let held = app
            .emu_thread
            .as_ref()
            .map(|t| t.control().is_netplay_paused());
        assert!(held != Some(true), "{name}: the thread is still kept off");
        let mut emu = app.emu.lock();
        let Some(nes) = emu.nes.as_mut() else {
            assert_eq!(name, "close");
            continue;
        };
        assert!(
            nes.expansion_device(1).is_some(),
            "{name}: the settings are lost"
        );
        if name != "open" {
            assert_eq!(nes.wram()[0x300], 0x5A, "{name}: the memory is wiped");
        }
    }
}
