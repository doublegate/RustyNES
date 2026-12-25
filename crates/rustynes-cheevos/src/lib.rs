//! `rustynes-cheevos` — a native-only, safe Rust wrapper around the vendored
//! `RetroAchievements` [`rcheevos`](https://github.com/RetroAchievements/rcheevos)
//! C library (MIT), exposing [`RaClient`].
//!
//! The crate links a static build of the `rc_client` runtime (see `build.rs`)
//! and provides:
//!
//! - [`RaClient`] — owns the `rc_client_t`, drives per-frame achievement
//!   processing, login/load, progress (de)serialization, and rich presence.
//! - [`RaEvent`] — a safe enum mirror of `rc_client_event_t`.
//! - [`memory::ra_addr_to_nes`] — the RetroAchievements-flat -> NES CPU-bus
//!   address map (pure, unit-tested).
//!
//! ## Memory-source agnostic
//!
//! This crate does **not** depend on `rustynes-core`. The memory source is a
//! caller-supplied closure `&mut dyn FnMut(u16) -> u8` taking a NES CPU-bus
//! address (`|nes_addr| nes.cpu_bus_peek(nes_addr)`); the RA-flat translation
//! is handled internally.
//!
//! ## Platform
//!
//! The entire crate body is gated on `cfg(not(target_arch = "wasm32"))`. On
//! `wasm32` it compiles to an empty crate (no C toolchain, no HTTP worker), so
//! a wasm workspace build still succeeds.
//!
//! ## Threading
//!
//! [`RaClient`] is single-threaded (`!Send`/`!Sync`): all `rc_client` calls and
//! callback bridging run on the emulator/main thread. An internal HTTP worker
//! thread performs blocking network I/O and communicates only via channels;
//! rcheevos completion callbacks are invoked back on the main thread from
//! [`RaClient::poll_http_completions`].

#![cfg(not(target_arch = "wasm32"))]
// rcheevos returns wide error codes; allow the cast-heavy FFI bridge.
#![allow(clippy::missing_panics_doc)]

mod client;
mod events;
mod ffi;
mod http;
pub mod memory;
mod util;

pub use client::{RaAchievement, RaClient, RaGameSummary, RaLeaderboard, RaUser};
pub use events::{RaEvent, RaScoreboardEntry};
#[doc(hidden)] // for `RaClient::with_fetch`
pub use http::{Fetch, Request};
pub use memory::ra_addr_to_nes;

#[cfg(test)]
mod regressions;

#[cfg(test)]
mod smoke {
    use super::*;

    /// Offline FFI smoke test: create a client, drive `do_frame`/`idle`/`reset`
    /// against a stub read closure (all-zero memory), drain events, serialize
    /// progress, and destroy cleanly. Proves the static link, the trampoline
    /// wiring, and the thread-local ownership discipline (no crash/UB) without
    /// any network. The HTTP worker is spawned and joined on drop but never
    /// receives a job here.
    #[test]
    fn create_drive_destroy() {
        let mut client = RaClient::new();

        // Stub memory: every NES address reads 0.
        let mut read = |_addr: u16| -> u8 { 0 };

        // Default state: hardcore on.
        assert!(client.get_hardcore_enabled());
        client.set_hardcore_enabled(false);
        assert!(!client.get_hardcore_enabled());
        client.set_hardcore_enabled(true);

        client.set_unofficial_enabled(true);

        // Drive the per-frame paths a few times with no game loaded. These must
        // not crash and should produce no events.
        for _ in 0..8 {
            client.do_frame(&mut read);
            client.idle(&mut read);
            client.poll_http_completions();
        }
        client.reset(&mut read);

        let events = client.take_events();
        assert!(
            events.is_empty(),
            "no events expected with no game loaded, got {events:?}"
        );

        // With no game loaded these are empty/zero but must not crash.
        assert_eq!(client.achievement_list(), [] as [client::RaAchievement; 0]);
        assert_eq!(client.leaderboard_list(), [] as [client::RaLeaderboard; 0]);
        assert_eq!(client.user_game_summary(), RaGameSummary::default());
        assert!(client.user_info().is_none());
        let _ = client.rich_presence();
        let _ = client.serialize_progress();

        // Drop joins the HTTP worker and destroys the client cleanly.
        drop(client);
    }

    /// Verify the read trampoline is actually invoked and routes RA addresses
    /// through the NES map: load no game, but call `do_frame` with a counting
    /// closure. (With no game loaded rcheevos may not read memory, so we only
    /// assert the closure machinery is sound — it must compile, run, and not
    /// double-free the thread-local on nested calls.)
    #[test]
    fn nested_read_guard_restores() {
        let mut client = RaClient::new();
        let mut count = 0u32;
        {
            let mut read = |_addr: u16| -> u8 {
                count += 1;
                0
            };
            client.do_frame(&mut read);
        }
        // A second, independent closure on the same client must work (the guard
        // restored the previous (None) state).
        let mut read2 = |_addr: u16| -> u8 { 7 };
        client.idle(&mut read2);
        let _ = count;
    }

    /// The async login completion bridge: begin a token login whose exchange
    /// fails without an HTTP response (a dead network), then verify the boxed
    /// `FnOnce` completion fires with an `Err` during `poll_http_completions`,
    /// exactly once — proving the userdata round-trip and that the completion is
    /// freed once.
    ///
    /// The failure is scripted over the HTTP seam. Until v3.8.2 this test used
    /// the real transport, so every `cargo test` with a network sent a login for
    /// a made-up user to the `RetroAchievements` server, and it could not insist
    /// on the completion because a slow network was no failure.
    #[test]
    fn login_completion_fires_on_transport_error() {
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut client = RaClient::with_fetch(Box::new(|_| Err("connection refused".into())));
        let outcomes: Rc<RefCell<Vec<Result<(), String>>>> = Rc::default();
        let sink = outcomes.clone();
        client.begin_login_token("nobody", "deadbeeftoken", move |res| {
            sink.borrow_mut().push(res);
        });

        let start = std::time::Instant::now();
        while outcomes.borrow().is_empty() {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(30),
                "the completion never fired"
            );
            client.poll_http_completions();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        client.poll_http_completions();
        let outcomes = outcomes.borrow();
        assert_eq!(outcomes.len(), 1);
        assert!(outcomes[0].is_err(), "{outcomes:?}");
    }
}
