// SPDX-License-Identifier: GPL-3.0-or-later
//! `RetroAchievements` hardcore against a login, through `App` (v3.8.2): what is
//! refused, when the game is restarted, and what an unlock is reported as.
//!
//! `App` runs its frames on this thread here, without a window, and the server is
//! a script. Nothing reaches the network, a config file or a data directory.

#[path = "../../../rustynes-ra/src/fake_server.rs"]
mod fake_server;

use std::time::{Duration, Instant};

use fake_server::{FakeServer, Login};
use rustynes_core::Nes;
use rustynes_ra::{LoginState, RaSession};

use super::{App, HardcoreFeature, TimelineAction};
use crate::debugger::CheevosRequest;

/// A battery-backed cartridge that does nothing: `$C000: JMP $C000`.
fn rom() -> Vec<u8> {
    let mut rom = b"NES\x1A\x01\x01\x02\0\0\0\0\0\0\0\0\0".to_vec();
    let mut prg = vec![0xEAu8; 0x4000];
    prg[..3].copy_from_slice(&[0x4C, 0x00, 0xC0]);
    prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
    rom.extend_from_slice(&prg);
    rom.resize(rom.len() + 0x2000, 0);
    rom
}

/// An `App` with no game, on `server`, with hardcore at its default (wanted) and
/// the saved login `token`, if any.
fn app(server: &FakeServer, token: &str) -> App {
    let mut config = crate::config::Config::default();
    assert!(config.retroachievements.hardcore, "the default");
    let mut app = App::new_native(None, config.clone(), None, None);
    config.retroachievements.enabled = !token.is_empty();
    config.retroachievements.username = "User".into();
    config.retroachievements.token = token.into();
    let ra = App::ra_config_from(&config.retroachievements);
    let server = server.clone();
    let session = RaSession::with_fetch(&ra, Box::new(move |r| server.answer(r.url, r.post)));
    app.ra = Some(App::sign_in(session, &ra));
    app.config = config;
    app
}

/// Load the cartridge, as opening a file does.
fn load(app: &mut App) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.nes");
    crate::atomic_write::write_atomic(&path, &rom()).unwrap();
    app.load_rom_at(&path, 0);
    assert!(app.emu.lock().nes.is_some());
}

fn poke(app: &App, value: u8) {
    app.emu.lock().nes.as_mut().unwrap().wram_mut()[0] = value;
}

/// The mark a test leaves in RAM. A power cycle clears it.
const MARK: usize = 0x0300;

fn mark(app: &App) {
    app.emu.lock().nes.as_mut().unwrap().wram_mut()[MARK] = 0x5A;
}

fn restarted(app: &App) -> bool {
    app.emu.lock().nes.as_ref().unwrap().wram()[MARK] != 0x5A
}

const fn session(app: &App) -> &RaSession {
    app.ra.as_ref().unwrap()
}

const fn login(app: &App) -> &LoginState {
    &session(app).login
}

fn until(app: &mut App, mut step: impl FnMut(&mut App), mut done: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            login(app)
        );
        step(app);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn frames_until(app: &mut App, done: impl FnMut(&App) -> bool) {
    until(app, App::produce_one_frame, done);
}

fn type_a_login(app: &mut App) {
    app.handle_cheevos_request(CheevosRequest::LoginPassword {
        username: "User".into(),
        password: "dummy".into(),
    });
}

fn log_in(app: &mut App) {
    type_a_login(app);
    frames_until(app, |a| *login(a) == LoginState::LoggedIn);
}

/// Earn the achievement: the byte at `$0000` goes from 0 to 1.
fn earn(app: &mut App, server: &FakeServer) {
    let had = server.awards().len();
    frames_until(app, |a| session(a).game_loaded);
    poke(app, 0);
    for _ in 0..10 {
        app.produce_one_frame();
    }
    poke(app, 1);
    frames_until(app, |_| server.awards().len() > had);
}

fn said(app: &App, what: &str) -> bool {
    session(app).toasts.iter().any(|t| t.detail.contains(what))
}

/// Everything hardcore refuses, each through the question its own route asks.
fn refused(app: &mut App) -> Vec<bool> {
    let mut out: Vec<bool> = HardcoreFeature::ALL
        .into_iter()
        .filter(|f| f.refused_in_hardcore())
        .map(|f| app.refuse_hardcore(f))
        .collect();
    out.push(app.refuse_timeline_action(TimelineAction::LoadState));
    out.push(app.frame_inputs().hardcore_blocked);
    out
}

#[track_caller]
fn assert_refuses(app: &mut App, everything: bool) {
    let got = refused(app);
    assert!(got.iter().all(|r| *r == everything), "{got:?}");
}

#[test]
fn without_a_login_nothing_is_refused() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    for _ in 0..10 {
        app.produce_one_frame();
        assert_refuses(&mut app, false);
    }
}

/// Signing in with a saved login: hardcore from the first frame, so its success
/// restarts nothing.
#[test]
fn a_saved_login_is_hardcore_from_the_start() {
    let server = FakeServer::new(Login::Hold);
    let mut app = app(&server, "ApiToken");
    load(&mut app);
    app.produce_one_frame();
    assert_eq!(*login(&app), LoginState::LoggingIn);
    assert_refuses(&mut app, true);
    mark(&app);
    server.set_login(Login::Accept);
    frames_until(&mut app, |a| *login(a) == LoginState::LoggedIn);
    earn(&mut app, &server);
    assert!(!restarted(&app));
    assert_refuses(&mut app, true);
    assert_eq!(server.awards(), [true]);
}

/// Refused, or out of reach: the saved login ends, hardcore with it, and the
/// player is told. The same with a game running, paused, and with none.
#[test]
fn a_saved_login_that_fails_lifts_hardcore() {
    type Step = fn(&mut App);
    let steps: [(bool, Step); 3] = [
        (true, App::produce_one_frame),
        (true, App::poll_ra_login),
        (false, App::poll_ra_login),
    ];
    for (game, step) in steps {
        for offline in [false, true] {
            let server = FakeServer::new(Login::Refuse);
            server.set_offline(offline);
            let mut app = app(&server, "ApiToken");
            assert_refuses(&mut app, true);
            if game {
                load(&mut app);
                mark(&app);
            }
            until(&mut app, step, |a| matches!(login(a), LoginState::Error(_)));
            assert_refuses(&mut app, false);
            assert!(said(&app, "Hardcore mode is off"));
            assert!(!game || !restarted(&app));
            assert!(app.config.retroachievements.hardcore, "still wanted");
        }
    }
}

/// Logging in over a running game restarts it, keeps its battery save and says
/// why.
#[test]
fn logging_in_restarts_the_game() {
    let server = FakeServer::default();
    let mut app = app(&server, "");
    load(&mut app);
    let saves = tempfile::tempdir().unwrap();
    let refused = app.emu.lock().attach_battery(Some(saves.path()));
    assert_eq!(refused, None);
    app.set_speed(0.5);
    mark(&app);
    app.emu.lock().nes.as_mut().unwrap().sram_mut()[7] = 0xC3;
    log_in(&mut app);
    assert!(restarted(&app));
    assert!(said(&app, "the game was restarted"));
    let status = app.ui.status_message.as_ref().unwrap();
    assert!(status.text.contains("was restarted"), "{}", status.text);
    assert!((app.speed - 1.0).abs() < f32::EPSILON);
    assert_refuses(&mut app, true);
    let mut emu = app.emu.lock();
    assert_eq!(emu.nes.as_mut().unwrap().sram_mut()[7], 0xC3);
    emu.detach_battery();
    drop(emu);
    let saved: Vec<Vec<u8>> = walk(saves.path());
    assert!(saved.iter().any(|f| f.get(7) == Some(&0xC3)), "on disk");
}

fn walk(dir: &std::path::Path) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            found.extend(walk(&entry.path()));
        } else {
            found.push(std::fs::read(entry.path()).unwrap());
        }
    }
    found
}

/// What the reset would destroy is not destroyed: the game goes on, casual to the
/// server as well, until the next power-on. Whatever happens between, no unlock
/// of a game that was casual since its last reset is a hardcore one.
#[test]
fn a_game_that_cannot_be_restarted_stays_casual() {
    type Do = fn(&mut App);
    let record: Do = |app| {
        let mut emu = app.emu.lock();
        let emu = &mut *emu;
        emu.movie
            .start_recording_branch(emu.nes.as_mut().unwrap(), false);
    };
    let stop: Do = |app| {
        app.emu.lock().finish_recording().unwrap();
    };
    let edit: Do = |app| {
        let mut emu = app.emu.lock();
        emu.rom_patch
            .as_mut()
            .unwrap()
            .set_prg(0x100, 0x42)
            .unwrap();
        assert!(emu.has_rom_edits());
    };
    let nothing: Do = |_| {};
    let power_cycle: Do = |app| assert!(app.start_ra_hardcore_if_due());
    // The console's Reset keeps RAM, so it does not count as a power-on.
    let soft_reset: Do = |app| {
        app.do_reset();
        app.produce_one_frame();
        assert!(!session(app).hardcore_blocks());
    };
    for (begin, end, next) in [
        (record, stop, power_cycle),
        (record, stop, load as Do),
        (edit, nothing, load as Do),
    ] {
        let server = FakeServer::default();
        let mut app = app(&server, "");
        load(&mut app);
        begin(&mut app);
        mark(&app);
        log_in(&mut app);
        assert!(!restarted(&app));
        // (A recording refuses a state load by itself.)
        assert!(!app.refuse_hardcore(HardcoreFeature::Cheats));
        assert!(!app.frame_inputs().hardcore_blocked);
        assert!(said(&app, "goes on without hardcore"));
        earn(&mut app, &server);
        end(&mut app);
        soft_reset(&mut app);
        assert_eq!(server.awards(), [false]);

        next(&mut app);
        assert!(restarted(&app));
        assert_refuses(&mut app, true);
        earn(&mut app, &server);
        assert_eq!(server.awards(), [false, true]);
    }
}

/// The integrity rule over the ways in and out: casual play first (a state could
/// have been loaded), then hardcore. The unlock in between is a casual one, and
/// the hardcore one comes from a console that was reset.
#[test]
fn only_a_game_reset_into_hardcore_earns_hardcore() {
    // The panel's switch, off and on again.
    let server = FakeServer::default();
    let mut app = app(&server, "ApiToken");
    load(&mut app);
    frames_until(&mut app, |a| *login(a) == LoginState::LoggedIn);
    app.handle_cheevos_request(CheevosRequest::SetHardcore(false));
    assert_refuses(&mut app, false);
    earn(&mut app, &server);
    mark(&app);
    app.handle_cheevos_request(CheevosRequest::SetHardcore(true));
    assert!(restarted(&app));
    earn(&mut app, &server);
    assert_eq!(server.awards(), [false, true]);

    // Out and in again.
    app.handle_cheevos_request(CheevosRequest::Logout);
    assert_refuses(&mut app, false);
    mark(&app);
    log_in(&mut app);
    assert!(restarted(&app));
    assert_refuses(&mut app, true);
}

/// Without a login the switch is remembered and restarts nothing.
#[test]
fn the_switch_without_a_login_is_only_remembered() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    mark(&app);
    for on in [false, true] {
        app.handle_cheevos_request(CheevosRequest::SetHardcore(on));
        assert_eq!(app.config.retroachievements.hardcore, on);
        assert_eq!(session(&app).hardcore_wanted(), on);
        assert_refuses(&mut app, false);
    }
    assert!(!restarted(&app));
}

/// Losing the server is not logging out.
#[test]
fn a_lost_connection_keeps_hardcore() {
    let server = FakeServer::default();
    let mut app = app(&server, "ApiToken");
    load(&mut app);
    frames_until(&mut app, |a| session(a).game_loaded);
    server.set_offline(true);
    poke(&app, 0);
    for _ in 0..10 {
        app.produce_one_frame();
    }
    poke(&app, 1);
    frames_until(&mut app, |a| said(a, "Server disconnected"));
    assert_refuses(&mut app, true);
}

/// A fast-forward burst that starts hardcore runs its later frames in hardcore,
/// not on what was allowed when it began: no Game Genie code is left in the core.
#[test]
fn a_fast_forward_burst_turns_hardcore_at_the_login() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    type_a_login(&mut app);
    std::thread::sleep(Duration::from_millis(100)); // answered in the first frame
    app.produce_fast_forward_frames();
    assert!(session(&app).hardcore_blocks());
    assert!(app.emu.lock().hardcore, "the last frame of the burst");
}

/// The panel says why a ticked box is not the mode being played.
#[test]
fn the_panel_says_when_hardcore_applies() {
    let note = |app: &App| {
        crate::debugger::CheevosStatusView::from_session(session(app))
            .hardcore_note()
            .unwrap_or_default()
    };
    let server = FakeServer::new(Login::Hold);
    let mut app = app(&server, "ApiToken");
    assert!(note(&app).contains("being logged in"));
    server.set_login(Login::Accept);
    until(&mut app, App::poll_ra_login, |a| {
        *login(a) == LoginState::LoggedIn
    });
    assert_eq!(note(&app), "");
    app.handle_cheevos_request(CheevosRequest::Logout);
    assert!(note(&app).contains("until you log in"));
    load(&mut app);
    {
        let mut emu = app.emu.lock();
        let emu = &mut *emu;
        let nes: &mut Nes = emu.nes.as_mut().unwrap();
        emu.movie.start_recording_branch(nes, false);
    }
    log_in(&mut app);
    assert!(note(&app).contains("next Power Cycle"));
}

/// "Find my character" serves the ghost of a race, so hardcore refuses it as it
/// refuses the race, and ends a search that is under way.
#[test]
fn hardcore_refuses_to_look_for_the_player() {
    use crate::debugger::find_view::{FindRequest, FindView};
    use crate::debugger::race_panel::RaceRequest;
    let searching = |app: &App| matches!(app.race_ui.find_view(true), FindView::Searching(_));
    let look = |app: &mut App| app.handle_race_request(RaceRequest::Find(FindRequest::Start));
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    app.handle_race_request(RaceRequest::Record);
    for _ in 0..400 {
        app.produce_one_frame();
    }
    app.handle_race_request(RaceRequest::End);
    look(&mut app);
    assert!(searching(&app), "casual: {}", app.race_ui.message);
    log_in(&mut app);
    assert!(session(&app).hardcore_blocks());
    assert!(!searching(&app), "ended with the restart");
    look(&mut app);
    assert!(!searching(&app));
    assert!(app.race_ui.message.contains("hardcore"));
    app.handle_cheevos_request(CheevosRequest::Logout);
    look(&mut app);
    assert!(searching(&app), "after: {}", app.race_ui.message);
}

/// A race under way is one of the things the restart would destroy.
#[test]
fn a_race_goes_on_after_a_login() {
    let mut app = app(&FakeServer::default(), "");
    *app.emu.lock() = crate::race::waiting();
    log_in(&mut app);
    assert!(app.emu.lock().race.is_active());
    assert!(!session(&app).hardcore_blocks());
    assert!(said(&app, "goes on without hardcore"));
}
