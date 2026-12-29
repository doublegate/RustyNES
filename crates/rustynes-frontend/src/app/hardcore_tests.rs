// SPDX-License-Identifier: GPL-3.0-or-later
//! `RetroAchievements` hardcore against a login, through `App` (v3.8.2): what is
//! refused, when the game is restarted, and what an unlock is reported as.
//!
//! `App` runs its frames on this thread here, without a window, and the server is
//! a script. Nothing reaches the network, a config file or a data directory.

#[path = "../../../rustynes-core/tests/support/disk_game.rs"]
mod disk_game;
#[path = "../../../rustynes-ra/src/fake_server.rs"]
#[allow(dead_code)] // the game without achievements is for the session's own tests
mod fake_server;

use std::time::{Duration, Instant};

use fake_server::{FakeServer, Login};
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

/// Start recording a movie from here.
fn record(app: &mut App) {
    let mut emu = app.emu.lock();
    let emu = &mut *emu;
    emu.movie
        .start_recording_branch(emu.nes.as_mut().unwrap(), false);
}

fn edit_rom(app: &mut App) {
    let mut emu = app.emu.lock();
    let patch = emu.rom_patch.as_mut().unwrap();
    patch.set_prg(0x100, 0x42).unwrap();
    assert!(emu.has_rom_edits());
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
        std::thread::yield_now();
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
    let stop: Do = |app| {
        app.emu.lock().finish_recording().unwrap();
    };
    let nothing: Do = |_| {};
    let power_cycle: Do = |app| assert!(!app.power_cycle_by_player());
    // The console's Reset keeps RAM, so it does not count as a power-on.
    let soft_reset: Do = |app| {
        app.do_reset();
        app.produce_one_frame();
        assert!(!session(app).hardcore_blocks());
    };
    for (begin, end, next) in [
        (record as Do, stop, power_cycle),
        (record, stop, load),
        (edit_rom, nothing, load),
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
    // The answer may come with any frame of a burst. The last one says nothing, as no
    // frame of the burst follows the restart: then once more.
    for _ in 0..100 {
        let mut app = app(&FakeServer::default(), "");
        load(&mut app);
        type_a_login(&mut app);
        let hardcore = |a: &App| session(a).hardcore_blocks();
        until(&mut app, App::produce_fast_forward_frames, hardcore);
        let core = app.emu.lock();
        if core.nes.as_ref().unwrap().cycle() > POWER_ON_CYCLES {
            assert!(core.hardcore, "the last frame of the burst");
            return;
        }
    }
    panic!("in 100 tries every login was answered in the last frame of its burst");
}

/// More than a console's reset takes, less than a frame.
const POWER_ON_CYCLES: u64 = 1000;

/// A game that has only just been opened is not restarted: hardcore that waited for
/// it starts with it, and nothing is said about a restart.
#[test]
fn a_new_game_starts_in_hardcore_without_a_restart() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    record(&mut app);
    log_in(&mut app);
    assert!(!session(&app).hardcore_blocks());
    // Else loading a game asks where to save it, in a real dialog.
    app.emu.lock().finish_recording().unwrap();
    app.set_speed(0.5);
    load(&mut app);
    assert_refuses(&mut app, true);
    assert!((app.speed - 1.0).abs() < f32::EPSILON);
    assert!(!said(&app, "restarted"));
    let cycle = |app: &App| app.emu.lock().nes.as_ref().unwrap().cycle();
    assert!(cycle(&app) < POWER_ON_CYCLES);
}

/// Loading a game tells the emulation thread of a hardcore that starts with it while
/// the console is locked. That must not wait for the lock, and the thread's first turn
/// on the game is in hardcore.
#[cfg(feature = "emu-thread")]
#[test]
fn a_new_game_tells_the_emulation_thread_at_once() {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut app = app(&FakeServer::default(), "");
        load(&mut app);
        record(&mut app);
        log_in(&mut app);
        app.emu.lock().finish_recording().unwrap();
        app.emu_thread = Some(crate::emu_thread::EmuThread::without_thread());
        load(&mut app);
        assert!(session(&app).hardcore_blocks());
        app.emu_thread.as_ref().unwrap().turn(&app.emu);
        done.send(app.emu.lock().hardcore).unwrap();
    });
    let in_hardcore = finished.recv_timeout(Duration::from_secs(60));
    assert_eq!(in_hardcore, Ok(true), "an error: it hangs, or failed above");
}

/// The player's own Power Cycle is one power cycle, and says what it did.
#[test]
fn a_power_cycle_starts_the_hardcore_that_waited() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    record(&mut app);
    log_in(&mut app);
    app.emu.lock().finish_recording().unwrap();
    let generation = |app: &App| app.emu.lock().nes.as_ref().unwrap().timeline_generation();
    let before = generation(&app);
    assert!(!app.power_cycle_by_player(), "it has said so itself");
    assert_eq!(generation(&app), before + 1);
    assert!(session(&app).hardcore_blocks());
    assert!(!said(&app, "restarted") && said(&app, "Power cycled"));
    assert!(app.power_cycle_by_player(), "an ordinary one after");
}

/// Unsaved ROM edits outlive a Power Cycle, so the player is told what helps, and
/// ticking the box again neither starts hardcore nor forgets that it is wanted.
#[test]
fn unsaved_rom_edits_are_named() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    edit_rom(&mut app);
    log_in(&mut app);
    assert!(said(&app, "unsaved ROM edits"));
    app.ui.status_message = None;
    assert!(!app.power_cycle_by_player(), "it has said why not");
    let status = app.ui.status_message.as_ref().unwrap();
    assert!(status.text.contains("Reset edits and Power Cycle"));
    app.set_ra_hardcore(true);
    assert!(!session(&app).hardcore_blocks());
    assert!(session(&app).hardcore_wanted());
    assert!(app.config.retroachievements.hardcore);
}

/// Only a login that has succeeded costs the player a running game. Here the box is
/// ticked while the saved login is still being tried.
#[test]
fn a_login_that_is_being_tried_restarts_nothing() {
    for accepted in [false, true] {
        let server = FakeServer::new(Login::Hold);
        let mut app = app(&server, "ApiToken");
        app.set_ra_hardcore(false);
        load(&mut app);
        mark(&app);
        app.set_ra_hardcore(true);
        app.produce_one_frame();
        assert!(!restarted(&app) && !session(&app).hardcore_blocks());
        server.set_login(if accepted {
            Login::Accept
        } else {
            Login::Refuse
        });
        frames_until(&mut app, |a| *login(a) != LoginState::LoggingIn);
        assert_eq!(restarted(&app), accepted);
        assert_eq!(session(&app).hardcore_blocks(), accepted);
    }
}

/// What the game has written to its disk survives the restart, in the drive and in
/// the save file.
#[test]
fn a_disk_save_survives_the_restart() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        crate::atomic_write::write_atomic(&path, bytes).unwrap();
        path
    };
    let mut app = app(&FakeServer::default(), "");
    app.config.fds.bios_path = Some(write("bios.bin", &disk_game::bios()));
    app.data_dir = Some(dir.path().join("data"));
    app.load_rom_at(&write("game.fds", &disk_game::disk()), 0);
    disk_game::play(app.emu.lock().nes.as_mut().unwrap());

    mark(&app);
    log_in(&mut app);
    assert!(restarted(&app) && session(&app).hardcore_blocks());
    let image = app.emu.lock().nes.as_ref().unwrap().disk_image_bytes();
    assert!(disk_game::is_saved(&image), "in the drive");
    let sha = {
        let mut core = app.emu.lock();
        assert!(core.flush_battery_now());
        core.fds_disk_sha256.unwrap()
    };
    let save = app.fds_save_path(&sha).unwrap();
    let file = std::fs::read(save).unwrap();
    assert!(disk_game::is_saved(&file), "in the file");
}

/// Where the program would make a session on the real server, a test gets one that
/// reaches nothing.
#[test]
fn a_test_never_reaches_the_real_server() {
    let mut app = App::new_native(None, crate::config::Config::default(), None, None);
    type_a_login(&mut app);
    until(&mut app, App::poll_ra_login, |a| {
        *login(a) == LoginState::Error("no network in tests".into())
    });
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
    record(&mut app);
    log_in(&mut app);
    assert!(note(&app).contains("A Power Cycle starts it"));
}

/// The emulation thread may take its next turn at any moment, so the change of mode
/// is published before `App` lets go of the console it changed. Else the codes given
/// back at the end of hardcore are cleared once more, for good, and the first frame
/// after its start is a casual one.
#[cfg(feature = "emu-thread")]
#[test]
fn the_emulation_thread_is_told_with_every_change() {
    type Do = fn(&mut App);
    let off: Do = |app| app.handle_cheevos_request(CheevosRequest::SetHardcore(false));
    let out: Do = |app| app.handle_cheevos_request(CheevosRequest::Logout);
    for end in [off, out] {
        let mut app = app(&FakeServer::default(), "");
        load(&mut app);
        app.emu_thread = Some(crate::emu_thread::EmuThread::without_thread());
        let turn = |app: &App| app.emu_thread.as_ref().unwrap().turn(&app.emu);
        type_a_login(&mut app);
        until(&mut app, App::poll_ra, |a| session(a).hardcore_blocks());
        turn(&app);
        assert!(app.emu.lock().hardcore, "started");
        end(&mut app);
        // What the cheats window gives back.
        (app.emu.lock().nes.as_mut().unwrap())
            .add_genie_code("SXIOPO")
            .unwrap();
        turn(&app);
        let core = app.emu.lock();
        assert_eq!(core.nes.as_ref().unwrap().genie_codes().count(), 1);
    }
}

/// The codes hardcore took away change the program, so a recording under way does not
/// get them back in the middle. They come once it is over.
#[test]
fn codes_wait_for_the_end_of_a_recording() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    log_in(&mut app);
    record(&mut app);
    app.handle_cheevos_request(CheevosRequest::Logout);
    app.produce_one_frame();
    assert!(!session(&app).hardcore_blocks() && app.genie_codes_due);
    app.emu.lock().finish_recording().unwrap();
    app.give_back_genie_codes(); // `pace_frames`, so with no frame in between
    assert!(!app.genie_codes_due, "given back");
}

/// Nor does a netplay session, whose peer would go on without them.
#[test]
fn codes_wait_for_the_end_of_netplay() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    log_in(&mut app);
    let identity = { rustynes_netplay::SessionIdentity::of(app.emu.lock().nes.as_ref().unwrap()) };
    app.netplay.start_host(0, 2, identity);
    assert!(app.netplay_is_active());
    app.handle_cheevos_request(CheevosRequest::Logout);
    for _ in 0..3 {
        app.give_back_genie_codes();
        assert!(!session(&app).hardcore_blocks() && app.genie_codes_due);
    }
    app.netplay.leave();
    app.give_back_genie_codes();
    assert!(!app.genie_codes_due, "given back");
}

/// With the game paused no frame polls the session, and the achievements of the game
/// come after the login all the same.
#[test]
fn a_login_while_paused_brings_the_achievements() {
    let mut app = app(&FakeServer::default(), "");
    app.set_ra_hardcore(false);
    load(&mut app);
    type_a_login(&mut app);
    until(&mut app, App::poll_ra_login, |a| {
        !session(a).achievements.is_empty()
    });
}

/// A login still under way when a netplay session begins is answered during it. The
/// session's frames earn nothing: a rollback may take them back.
#[test]
fn a_login_is_answered_during_netplay() {
    for accepted in [false, true] {
        let server = FakeServer::new(Login::Hold);
        let mut app = app(&server, "ApiToken");
        load(&mut app);
        assert!(session(&app).hardcore_blocks());
        let identity =
            { rustynes_netplay::SessionIdentity::of(app.emu.lock().nes.as_ref().unwrap()) };
        app.netplay.start_host(0, 2, identity);
        app.produce_one_frame();
        server.set_login(if accepted {
            Login::Accept
        } else {
            Login::Refuse
        });
        frames_until(&mut app, |a| *login(a) != LoginState::LoggingIn);
        assert!(app.netplay_is_active());
        assert_eq!(session(&app).hardcore_blocks(), accepted);
        if !accepted {
            continue;
        }
        frames_until(&mut app, |a| session(a).game_loaded);
        for value in [0, 1] {
            poke(&app, value);
            for _ in 0..20 {
                app.produce_one_frame();
            }
        }
        assert!(session(&app).achievements.iter().all(|a| !a.unlocked));
        app.netplay.leave();
        earn(&mut app, &server);
    }
}

/// Logging in once more as the same player goes on with the achievements as they
/// are: loading them again would lose the progress of the running game.
#[test]
fn the_same_player_keeps_the_progress() {
    let mut app = app(&FakeServer::default(), "");
    load(&mut app);
    log_in(&mut app);
    frames_until(&mut app, |a| session(a).game_loaded);
    log_in(&mut app);
    assert!(session(&app).game_loaded);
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

/// v3.8.3 — signing in with a saved login begins hardcore before there is an emulation
/// thread. The thread's first turn on the first game is in hardcore all the same: no
/// Game Genie code in the console, and no RAM cheat poked.
#[cfg(feature = "emu-thread")]
#[test]
fn the_first_threaded_frame_of_a_saved_login_is_in_hardcore() {
    let server = FakeServer::new(Login::Hold);
    let mut app = app(&server, "ApiToken");
    assert!(
        app.new_shared_input().load().hardcore_blocked,
        "at its start"
    );
    // As a thread that nothing has been published to since.
    app.emu_thread = Some(crate::emu_thread::EmuThread::without_thread());
    load(&mut app);
    {
        let mut emu = app.emu.lock();
        emu.raw_cheats = vec![crate::cheats::RawCheat {
            address: 0x0300,
            value: 0x5A,
            compare: None,
            enabled: true,
        }];
        let nes = emu.nes.as_mut().unwrap();
        nes.add_genie_code("SXIOPO").unwrap();
    }
    assert!(app.emu_thread.as_ref().unwrap().turn(&app.emu));
    let emu = app.emu.lock();
    let nes = emu.nes.as_ref().unwrap();
    assert!(emu.hardcore);
    assert_eq!(nes.genie_codes().count(), 0);
    assert_ne!(nes.wram()[MARK], 0x5A);
}

/// v3.8.3 — an achievement that holds for one frame only is earned, though the window
/// comes to look when the emulation thread is two frames further on.
#[cfg(feature = "emu-thread")]
#[test]
fn each_frame_of_the_thread_is_evaluated() {
    let server = FakeServer::default();
    let mut app = app(&server, "ApiToken");
    app.emu_thread = Some(crate::emu_thread::EmuThread::without_thread());
    load(&mut app);
    let step = |app: &mut App| {
        app.emu_thread.as_ref().unwrap().turn(&app.emu);
        app.on_emu_frame();
    };
    poke(&app, 0);
    until(&mut app, step, |a| session(a).game_loaded);
    for _ in 0..10 {
        step(&mut app);
    }
    assert_eq!(server.awards().len(), 0);
    for value in [0, 1, 0] {
        poke(&app, value);
        app.emu_thread.as_ref().unwrap().turn(&app.emu);
    }
    app.on_emu_frame();
    until(&mut app, step, |_| !server.awards().is_empty());
    assert_eq!(server.awards(), [true]);
}

/// Nothing is kept for achievements once the player has logged out in the game.
#[cfg(feature = "emu-thread")]
#[test]
fn logging_out_ends_the_keeping_of_frames() {
    let server = FakeServer::default();
    let mut app = app(&server, "ApiToken");
    app.emu_thread = Some(crate::emu_thread::EmuThread::without_thread());
    load(&mut app);
    let step = |app: &mut App| {
        app.emu_thread.as_ref().unwrap().turn(&app.emu);
        app.on_emu_frame();
    };
    until(&mut app, step, |a| session(a).game_loaded);
    step(&mut app);
    app.emu_thread.as_ref().unwrap().turn(&app.emu);
    assert_eq!(app.emu.lock().ra_frames_waiting(), 1);
    app.handle_cheevos_request(CheevosRequest::Logout);
    app.on_emu_frame();
    for _ in 0..3 {
        app.emu_thread.as_ref().unwrap().turn(&app.emu);
    }
    assert_eq!(app.emu.lock().ra_frames_waiting(), 0);
}
