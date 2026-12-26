//! The safe [`RaClient`] wrapper around `rc_client_t`.
//!
//! ## Ownership & callback bridging
//!
//! `rc_client_t` invokes three C callbacks, all of which run synchronously on
//! the thread that drove the `rc_client` call:
//!
//! - **read-memory** (during `do_frame`/`idle`/`reset`/`deserialize`): bridged
//!   to a caller-supplied `&mut dyn FnMut(u16) -> u8` via a thread-local raw
//!   pointer installed by a [drop-guard][Guard] for exactly the duration of the
//!   `rc_client` call. The trampoline maps the RA flat address to a NES bus
//!   address ([`crate::memory::ra_addr_to_nes`]) and calls the closure.
//! - **server-call** (whenever rcheevos needs the network): bridged to the
//!   off-thread [`HttpTransport`] via a thread-local pointer installed for the
//!   duration of any `rc_client` call that may issue requests.
//! - **event-handler**: pushes owned [`RaEvent`]s onto a thread-local queue
//!   (see [`crate::events`]); drained into [`RaClient::take_events`].
//!
//! Async completions (login / load game) are bridged with a boxed `FnOnce`
//! whose raw pointer is passed as rcheevos' `callback_userdata`; the C
//! completion trampoline reconstitutes and runs it. These fire while the main
//! thread is inside [`RaClient::poll_http_completions`].

use std::cell::Cell;
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};

use crate::events::{self, RaEvent};
use crate::ffi;
use crate::http::{self, HttpTransport};
use crate::memory::ra_addr_to_nes;
use crate::util::{cchar_arr_to_string, cstr_to_string};

// ---------------------------------------------------------------------------
// Thread-locals bridging the C callbacks to Rust state.
// ---------------------------------------------------------------------------

/// The currently-installed memory read closure as a (fat) trait-object
/// pointer, or `None` when no `rc_client` call is in flight.
type ReadPtr = Option<*mut dyn FnMut(u16) -> u8>;

thread_local! {
    /// Currently-installed memory read closure, or `None`.
    static READ_CLOSURE: Cell<ReadPtr> = const { Cell::new(None) };

    /// Currently-installed HTTP transport pointer, or null.
    static TRANSPORT: Cell<*const HttpTransport> = const { Cell::new(std::ptr::null()) };
}

/// RAII guard that installs the read closure pointer for the duration of an
/// `rc_client` call and restores the previous value on drop (including on
/// panic/unwind).
struct ReadGuard {
    prev: ReadPtr,
}

impl ReadGuard {
    fn new<'a>(closure: &'a mut (dyn FnMut(u16) -> u8 + 'a)) -> Self {
        let ptr: *mut (dyn FnMut(u16) -> u8 + 'a) = closure;
        // SAFETY: erase the borrow's lifetime to store in the 'static-typed
        // thread-local. The pointer is only ever dereferenced (in
        // `read_trampoline`) while this guard is alive on the same thread, and
        // the guard's Drop restores the previous value, so the dereference can
        // never outlive `'a`.
        // A transmute, not a cast: `.cast()` needs a sized pointee, and an `as`
        // cast cannot lengthen a trait object's lifetime bound.
        #[allow(clippy::transmute_ptr_to_ptr)]
        let ptr: *mut dyn FnMut(u16) -> u8 =
            unsafe { std::mem::transmute::<*mut (dyn FnMut(u16) -> u8 + 'a), _>(ptr) };
        let prev = READ_CLOSURE.with(|c| c.replace(Some(ptr)));
        Self { prev }
    }
}

impl Drop for ReadGuard {
    fn drop(&mut self) {
        READ_CLOSURE.with(|c| c.set(self.prev));
    }
}

/// RAII guard installing the transport pointer for the duration of a call.
struct TransportGuard {
    prev: *const HttpTransport,
}

impl TransportGuard {
    fn new(t: &HttpTransport) -> Self {
        let ptr: *const HttpTransport = t;
        let prev = TRANSPORT.with(|c| c.replace(ptr));
        Self { prev }
    }
}

impl Drop for TransportGuard {
    fn drop(&mut self) {
        TRANSPORT.with(|c| c.set(self.prev));
    }
}

/// Run `f` with the currently-installed transport, if any. Used by the
/// `server_call` trampoline (in `http.rs`).
pub fn with_transport<R>(f: impl FnOnce(&HttpTransport) -> R) -> Option<R> {
    let ptr = TRANSPORT.with(Cell::get);
    if ptr.is_null() {
        None
    } else {
        // SAFETY: the pointer is non-null only while a `TransportGuard` keeps
        // the borrowed `HttpTransport` alive on this thread.
        Some(f(unsafe { &*ptr }))
    }
}

/// The read-memory trampoline handed to `rc_client_create`.
///
/// # Safety
/// `buffer` is valid for `num_bytes`. The thread-local closure (if installed)
/// is valid for the duration of the `rc_client` call by construction of
/// [`ReadGuard`].
extern "C" fn read_trampoline(
    address: u32,
    buffer: *mut u8,
    num_bytes: u32,
    _client: *mut ffi::rc_client_t,
) -> u32 {
    let result = std::panic::catch_unwind(|| {
        let Some(ptr) = READ_CLOSURE.with(Cell::get) else {
            return 0u32;
        };
        if buffer.is_null() {
            return 0u32;
        }
        // SAFETY: non-null pointer installed by ReadGuard, valid for this call.
        let closure: &mut dyn FnMut(u16) -> u8 = unsafe { &mut *ptr };
        let mut written = 0u32;
        for i in 0..num_bytes {
            match ra_addr_to_nes(address + i) {
                Some(nes_addr) => {
                    let byte = closure(nes_addr);
                    // SAFETY: i < num_bytes, buffer valid for num_bytes.
                    unsafe { *buffer.add(i as usize) = byte };
                    written += 1;
                }
                // Unmapped address: stop; rcheevos treats a short read as the
                // address being invalid past this point.
                None => break,
            }
        }
        written
    });
    result.unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Async completion bridge (login / load game).
// ---------------------------------------------------------------------------

/// Boxed one-shot completion: `Ok(())` on success, `Err(message)` on failure.
type CompletionFn = Box<dyn FnOnce(Result<(), String>)>;

/// The C completion trampoline for `rc_client_callback_t`. `userdata` is a
/// `Box<CompletionFn>` raw pointer created in the `begin_*` helpers.
///
/// # Safety
/// `userdata` is exactly the pointer produced by `Box::into_raw` in a
/// `begin_*` call and is consumed (freed) here exactly once.
extern "C" fn completion_trampoline(
    result: c_int,
    error_message: *const c_char,
    _client: *mut ffi::rc_client_t,
    userdata: *mut c_void,
) {
    let _ = std::panic::catch_unwind(|| {
        if userdata.is_null() {
            return;
        }
        // SAFETY: reconstitute the Box we leaked in the begin_* call.
        let cb: Box<CompletionFn> = unsafe { Box::from_raw(userdata.cast::<CompletionFn>()) };
        let outcome = if result == ffi::RC_OK {
            Ok(())
        } else {
            let msg = if error_message.is_null() {
                error_string(result)
            } else {
                cstr_to_string(error_message)
            };
            Err(msg)
        };
        (*cb)(outcome);
    });
}

fn error_string(code: c_int) -> String {
    // SAFETY: rc_error_str returns a static NUL-terminated string.
    let ptr = unsafe { ffi::rc_error_str(code) };
    cstr_to_string(ptr)
}

// ---------------------------------------------------------------------------
// Public safe types.
// ---------------------------------------------------------------------------

/// A safe, owned snapshot of one achievement (subset of `rc_client_achievement_t`).
#[derive(Debug, Clone, PartialEq)]
pub struct RaAchievement {
    /// The achievement's RA ID.
    pub id: u32,
    /// The achievement's title.
    pub title: String,
    /// What the player must do to earn it.
    pub description: String,
    /// The points it is worth.
    pub points: u32,
    /// `RC_CLIENT_ACHIEVEMENT_STATE_*` raw value (0 inactive, 1 active/locked,
    /// 2 unlocked, 3 disabled).
    pub state: u8,
    /// `true` if the user has earned this achievement (softcore and/or
    /// hardcore). Read from the canonical `rc_client_achievement_t.unlocked`
    /// bitmask (non-zero = earned) — the authoritative lock-state flag, separate
    /// from `state` (which also encodes inactive/disabled).
    pub unlocked: bool,
    /// `RC_CLIENT_ACHIEVEMENT_BUCKET_*` raw value (the bucket it was listed in).
    pub bucket: u8,
    /// Progress toward a measured achievement, as a percentage (0..=100);
    /// 0.0 for an achievement with no measured condition.
    pub measured_percent: f32,
    /// The same progress as rcheevos formats it for display (e.g. "3/10");
    /// empty when there is none.
    pub measured_progress: String,
    /// The proportion of players (0..=100) who have earned this achievement in
    /// softcore — the "rarity" the HUD shows. 0.0 until the server populates it.
    pub rarity: f32,
    /// The proportion of players (0..=100) who have earned this achievement in
    /// hardcore. 0.0 until the server populates it.
    pub rarity_hardcore: f32,
    /// The RA media-server URL of the unlocked (color) badge PNG. Empty if
    /// rcheevos has not populated it (e.g. before the game's badges resolve).
    pub badge_url: String,
    /// The RA media-server URL of the locked (greyed) badge PNG. Empty if
    /// rcheevos has not populated it.
    pub badge_locked_url: String,
}

/// A safe, owned snapshot of one leaderboard (subset of `rc_client_leaderboard_t`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaLeaderboard {
    /// The leaderboard's RA ID.
    pub id: u32,
    /// The leaderboard's title.
    pub title: String,
    /// What the leaderboard measures.
    pub description: String,
    /// `RC_CLIENT_LEADERBOARD_STATE_*` raw value.
    pub state: u8,
    /// `RC_CLIENT_LEADERBOARD_FORMAT_*` raw value.
    pub format: u8,
    /// `true` when a lower score ranks higher (e.g. a time).
    pub lower_is_better: bool,
}

/// A safe, owned snapshot of the user's game progress summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RaGameSummary {
    /// Achievements in the game's core (official) set.
    pub num_core_achievements: u32,
    /// Achievements in the unofficial set.
    pub num_unofficial_achievements: u32,
    /// Achievements the user has earned.
    pub num_unlocked_achievements: u32,
    /// Achievements this client cannot evaluate.
    pub num_unsupported_achievements: u32,
    /// Total points in the core set.
    pub points_core: u32,
    /// Points the user has earned.
    pub points_unlocked: u32,
}

/// A safe, owned snapshot of the logged-in user (subset of `rc_client_user_t`).
#[derive(Clone, PartialEq, Eq)]
pub struct RaUser {
    /// The name shown to other users.
    pub display_name: String,
    /// The account name used to log in.
    pub username: String,
    /// The login token (persist this to log in without a password next time).
    pub token: String,
    /// The user's hardcore score.
    pub score: u32,
    /// The user's softcore score.
    pub score_softcore: u32,
}

impl std::fmt::Debug for RaUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RaUser")
            .field("display_name", &self.display_name)
            .field("username", &self.username)
            .field("token", &"<redacted>")
            .field("score", &self.score)
            .field("score_softcore", &self.score_softcore)
            .finish()
    }
}

// ---------------------------------------------------------------------------
// RaClient
// ---------------------------------------------------------------------------

/// A safe wrapper owning an `rc_client_t` plus its HTTP transport.
///
/// `RaClient` is **not** `Send`/`Sync`: all `rc_client` calls and callback
/// bridging happen on one thread (the emulator/main thread). The HTTP worker
/// thread is internal and communicates only through channels.
pub struct RaClient {
    raw: *mut ffi::rc_client_t,
    transport: HttpTransport,
    /// The request of the last login begun. Harmless once it has been answered.
    login_request: Option<u64>,
    // Make the type !Send + !Sync explicitly.
    _not_send: std::marker::PhantomData<*const ()>,
}

// SAFETY: `RaClient` is `!Send` only by the `*mut rc_client_t` + `PhantomData<*const ()>`
// marker, not by any thread-affine state. The mobile bridge (v1.8.6) needs to move the
// session into the `UniFFI` object's `Mutex<Inner>`, so we assert `Send` here under the
// following invariants, all of which already hold in the existing single-thread design:
//
//   * Every `rc_client_*` call runs synchronously on the one thread that currently owns
//     the value; the C runtime invokes its read/server/event callbacks inline during that
//     same call (no rcheevos-spawned threads touch `raw`).
//   * The mobile bridge serializes ALL access to the session through its `Mutex`, so the
//     value is only ever touched from one thread at a time (an `&mut self` method holds
//     the lock for its whole duration). `Send` (not `Sync`) is exactly what that needs.
//   * The HTTP worker is channel-isolated: it never receives a pointer into `raw`; it only
//     exchanges owned request/response messages, so it is unaffected by which thread owns
//     the client.
//   * The read-closure / transport thread-locals are installed and removed within a single
//     call by their RAII guards (`ReadGuard` / `TransportGuard`), so they are per-call and
//     per-thread by construction — nothing thread-local outlives a method call.
//
// `Sync` is deliberately NOT asserted: concurrent shared access would violate the
// single-driving-thread contract.
unsafe impl Send for RaClient {}

impl RaClient {
    /// Create a new client. Spawns the HTTP worker thread, installs the
    /// read/server/event trampolines, and enables unofficial achievements off
    /// by default (hardcore on by default, matching rcheevos).
    #[must_use]
    pub fn new() -> Self {
        Self::with_transport(HttpTransport::new())
    }

    /// A client whose server calls go to `fetch` instead of the network: the
    /// HTTP seam the end-to-end tests drive with a scripted fake server.
    ///
    /// Public but hidden: the tests of `rustynes-ra`, the desktop and the mobile
    /// bridge use it too, and a crate cannot see another's `cfg(test)`. No
    /// shipped path calls it.
    #[doc(hidden)]
    #[must_use]
    pub fn with_fetch(fetch: http::Fetch) -> Self {
        Self::with_transport(HttpTransport::with_fetch(fetch))
    }

    /// The library's own handle, for the tests that call the C API directly.
    #[cfg(test)]
    pub(crate) const fn raw(&self) -> *mut ffi::rc_client_t {
        self.raw
    }

    fn with_transport(transport: HttpTransport) -> Self {
        // SAFETY: trampolines are valid function pointers with the rc_client ABI.
        let raw = unsafe { ffi::rc_client_create(read_trampoline, http::server_call_trampoline) };
        assert!(!raw.is_null(), "rc_client_create returned null");
        // SAFETY: raw is a valid client.
        unsafe {
            ffi::rc_client_set_event_handler(raw, events::event_handler_trampoline);
        }
        // v3.4.0 — memory may only be read from a call that installs the read
        // closure (`do_frame`, `idle`, `reset`, `deserialize_progress`). When a
        // game's data arrives, rcheevos checks every address its achievements
        // read by calling the read callback, and by default it does so from
        // the server-response callback, i.e. inside `poll_http_completions`,
        // where no closure is installed: every read returned 0 bytes, every
        // address was judged invalid, and every achievement of every game was
        // DISABLED at load (the end-to-end test below saw state 3 for its one
        // achievement). With background reads off, rcheevos queues that check
        // for the next `rc_client_idle` / `rc_client_do_frame`, which read the
        // live emulator (`rc_client_set_allow_background_memory_reads`, rcheevos
        // wiki).
        // SAFETY: raw is a valid client.
        unsafe {
            ffi::rc_client_set_allow_background_memory_reads(raw, 0);
        }
        Self {
            raw,
            transport,
            login_request: None,
            _not_send: std::marker::PhantomData,
        }
    }

    /// Drain HTTP completions, invoking any pending rcheevos server callbacks
    /// (and the async login/load completions they trigger) on this thread.
    ///
    /// Call this once per frame (or whenever convenient) so async work makes
    /// progress. The transport pointer is installed for the duration so a
    /// completion that issues a follow-up request can enqueue it.
    pub fn poll_http_completions(&mut self) {
        let _t = TransportGuard::new(&self.transport);
        self.transport.poll_completions();
    }

    /// Enable or disable unofficial achievements (evaluated at game load).
    pub fn set_unofficial_enabled(&mut self, enabled: bool) {
        // SAFETY: valid client.
        unsafe { ffi::rc_client_set_unofficial_enabled(self.raw, c_int::from(enabled)) };
    }

    /// Enable or disable hardcore mode.
    pub fn set_hardcore_enabled(&mut self, enabled: bool) {
        // SAFETY: valid client.
        unsafe { ffi::rc_client_set_hardcore_enabled(self.raw, c_int::from(enabled)) };
    }

    /// Whether hardcore mode is enabled.
    #[must_use]
    pub fn get_hardcore_enabled(&self) -> bool {
        // SAFETY: valid client.
        unsafe { ffi::rc_client_get_hardcore_enabled(self.raw) != 0 }
    }

    /// Drain the events raised since the last call into owned [`RaEvent`]s.
    #[must_use]
    pub fn take_events(&mut self) -> Vec<RaEvent> {
        events::drain_events()
    }

    /// Process one frame of achievement logic, reading memory through `read`.
    ///
    /// `read` maps a NES CPU-bus address (`$0000..=$FFFF`) to a byte — the
    /// caller's closure is typically `|nes_addr| nes.cpu_bus_peek(nes_addr)`.
    /// The RA-flat -> NES-address mapping is handled internally.
    pub fn do_frame(&mut self, read: &mut dyn FnMut(u16) -> u8) {
        let _r = ReadGuard::new(read);
        let _t = TransportGuard::new(&self.transport);
        // SAFETY: valid client; guards keep the closure + transport alive.
        unsafe { ffi::rc_client_do_frame(self.raw) };
    }

    /// Process the periodic queue while emulation is paused, reading memory
    /// through `read`.
    pub fn idle(&mut self, read: &mut dyn FnMut(u16) -> u8) {
        let _r = ReadGuard::new(read);
        let _t = TransportGuard::new(&self.transport);
        // SAFETY: valid client; guards keep the closure + transport alive.
        unsafe { ffi::rc_client_idle(self.raw) };
    }

    /// Reset all achievement/leaderboard state (call after the emulator resets).
    pub fn reset(&mut self, read: &mut dyn FnMut(u16) -> u8) {
        let _r = ReadGuard::new(read);
        let _t = TransportGuard::new(&self.transport);
        // SAFETY: valid client; guards keep the closure + transport alive.
        unsafe { ffi::rc_client_reset(self.raw) };
    }

    /// Whether a pause is currently allowed under the hardcore pause-gating
    /// rule (rcheevos throttles how often the player may pause in hardcore to
    /// prevent pause-abuse). Returns `(allowed, frames_remaining)`: when
    /// `allowed` is `false`, `frames_remaining` is the number of frames still
    /// required before a pause is permitted (0 when allowed).
    ///
    /// In softcore this always returns `(true, 0)`. Only call it when the user
    /// is actually trying to pause (the rcheevos contract is stateful — each
    /// call advances the throttle window).
    #[must_use]
    pub fn can_pause(&mut self) -> (bool, u32) {
        let mut frames_remaining: u32 = 0;
        // SAFETY: valid client; `frames_remaining` is a valid out-pointer.
        let ok = unsafe { ffi::rc_client_can_pause(self.raw, &raw mut frames_remaining) };
        if ok != 0 {
            (true, 0)
        } else {
            (false, frames_remaining)
        }
    }

    /// Serialize the runtime achievement progress into a byte buffer.
    #[must_use]
    pub fn serialize_progress(&mut self) -> Vec<u8> {
        // SAFETY: valid client.
        let size = unsafe { ffi::rc_client_progress_size(self.raw) };
        let mut buf = vec![0u8; size];
        // SAFETY: buf has `size` bytes of capacity.
        let rc = unsafe {
            ffi::rc_client_serialize_progress_sized(self.raw, buf.as_mut_ptr(), buf.len())
        };
        if rc != ffi::RC_OK {
            buf.clear();
        }
        buf
    }

    /// Deserialize previously-serialized runtime progress, reading current
    /// memory through `read`. Returns `Ok(())` on success.
    ///
    /// # Errors
    /// Returns the rcheevos error string if deserialization fails.
    pub fn deserialize_progress(
        &mut self,
        data: &[u8],
        read: &mut dyn FnMut(u16) -> u8,
    ) -> Result<(), String> {
        let _r = ReadGuard::new(read);
        let _t = TransportGuard::new(&self.transport);
        // SAFETY: valid client; `data` is read-only for the call and valid for
        // the length passed. The length matters: the blob comes from a file, and
        // until v3.8.2 this called the form without one, which let a truncated
        // file be read past its end.
        let rc = unsafe {
            ffi::rc_client_deserialize_progress_sized(self.raw, data.as_ptr(), data.len())
        };
        if rc == ffi::RC_OK {
            Ok(())
        } else {
            Err(error_string(rc))
        }
    }

    /// Get the current rich-presence message (empty if none).
    #[must_use]
    pub fn rich_presence(&mut self) -> String {
        let mut buf = vec![0u8; 256];
        // SAFETY: valid client; buffer valid for buf.len().
        let n = unsafe {
            ffi::rc_client_get_rich_presence_message(
                self.raw,
                buf.as_mut_ptr().cast::<c_char>(),
                buf.len(),
            )
        };
        let n = n.min(buf.len());
        // rcheevos NUL-terminates; trim to the reported length and any trailing NUL.
        buf.truncate(n);
        if buf.last() == Some(&0) {
            buf.pop();
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    /// Snapshot all achievements (core + unofficial) grouped by lock state.
    #[must_use]
    pub fn achievement_list(&mut self) -> Vec<RaAchievement> {
        // SAFETY: valid client.
        let list = unsafe {
            ffi::rc_client_create_achievement_list(
                self.raw,
                ffi::RC_CLIENT_ACHIEVEMENT_CATEGORY_CORE_AND_UNOFFICIAL,
                ffi::RC_CLIENT_ACHIEVEMENT_LIST_GROUPING_LOCK_STATE,
            )
        };
        let mut out = Vec::new();
        if list.is_null() {
            return out;
        }
        // SAFETY: non-null list owned by rcheevos until we destroy it.
        let list_ref = unsafe { &*list };
        if !list_ref.buckets.is_null() {
            for b in 0..list_ref.num_buckets as usize {
                // SAFETY: b < num_buckets.
                let bucket = unsafe { &*list_ref.buckets.add(b) };
                if bucket.achievements.is_null() {
                    continue;
                }
                for a in 0..bucket.num_achievements as usize {
                    // SAFETY: a < num_achievements; entries are non-null.
                    let ach_ptr = unsafe { *bucket.achievements.add(a) };
                    if ach_ptr.is_null() {
                        continue;
                    }
                    // SAFETY: non-null achievement pointer.
                    let ach = unsafe { &*ach_ptr };
                    out.push(RaAchievement {
                        id: ach.id,
                        title: cstr_to_string(ach.title),
                        description: cstr_to_string(ach.description),
                        points: ach.points,
                        state: ach.state,
                        unlocked: ach.unlocked != 0,
                        bucket: ach.bucket,
                        measured_percent: ach.measured_percent,
                        measured_progress: cchar_arr_to_string(&ach.measured_progress),
                        rarity: ach.rarity,
                        rarity_hardcore: ach.rarity_hardcore,
                        badge_url: cstr_to_string(ach.badge_url),
                        badge_locked_url: cstr_to_string(ach.badge_locked_url),
                    });
                }
            }
        }
        // SAFETY: destroy the list we created.
        unsafe { ffi::rc_client_destroy_achievement_list(list) };
        out
    }

    /// Snapshot all leaderboards (ungrouped).
    #[must_use]
    pub fn leaderboard_list(&mut self) -> Vec<RaLeaderboard> {
        // SAFETY: valid client.
        let list = unsafe {
            ffi::rc_client_create_leaderboard_list(
                self.raw,
                ffi::RC_CLIENT_LEADERBOARD_LIST_GROUPING_NONE,
            )
        };
        let mut out = Vec::new();
        if list.is_null() {
            return out;
        }
        // SAFETY: non-null list owned by rcheevos until we destroy it.
        let list_ref = unsafe { &*list };
        if !list_ref.buckets.is_null() {
            for b in 0..list_ref.num_buckets as usize {
                // SAFETY: b < num_buckets.
                let bucket = unsafe { &*list_ref.buckets.add(b) };
                if bucket.leaderboards.is_null() {
                    continue;
                }
                for l in 0..bucket.num_leaderboards as usize {
                    // SAFETY: l < num_leaderboards.
                    let lb_ptr = unsafe { *bucket.leaderboards.add(l) };
                    if lb_ptr.is_null() {
                        continue;
                    }
                    // SAFETY: non-null leaderboard pointer.
                    let lb = unsafe { &*lb_ptr };
                    out.push(RaLeaderboard {
                        id: lb.id,
                        title: cstr_to_string(lb.title),
                        description: cstr_to_string(lb.description),
                        state: lb.state,
                        format: lb.format,
                        lower_is_better: lb.lower_is_better != 0,
                    });
                }
            }
        }
        // SAFETY: destroy the list we created.
        unsafe { ffi::rc_client_destroy_leaderboard_list(list) };
        out
    }

    /// Get the user's game progress summary for the loaded game.
    #[must_use]
    pub fn user_game_summary(&self) -> RaGameSummary {
        let mut s = ffi::rc_client_user_game_summary_t {
            num_core_achievements: 0,
            num_unofficial_achievements: 0,
            num_unlocked_achievements: 0,
            num_unsupported_achievements: 0,
            points_core: 0,
            points_unlocked: 0,
            beaten_time: 0,
            completed_time: 0,
        };
        // SAFETY: valid client; `s` is a valid out-pointer.
        unsafe { ffi::rc_client_get_user_game_summary(self.raw, &raw mut s) };
        RaGameSummary {
            num_core_achievements: s.num_core_achievements,
            num_unofficial_achievements: s.num_unofficial_achievements,
            num_unlocked_achievements: s.num_unlocked_achievements,
            num_unsupported_achievements: s.num_unsupported_achievements,
            points_core: s.points_core,
            points_unlocked: s.points_unlocked,
        }
    }

    /// Get info about the logged-in user, or `None` if not logged in.
    #[must_use]
    pub fn user_info(&self) -> Option<RaUser> {
        // SAFETY: valid client.
        let ptr = unsafe { ffi::rc_client_get_user_info(self.raw) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: non-null user pointer owned by rcheevos.
        let u = unsafe { &*ptr };
        Some(RaUser {
            display_name: cstr_to_string(u.display_name),
            username: cstr_to_string(u.username),
            token: cstr_to_string(u.token),
            score: u.score,
            score_softcore: u.score_softcore,
        })
    }

    /// Begin an asynchronous password login. `on_done` fires during a later
    /// [`poll_http_completions`][Self::poll_http_completions] call.
    pub fn begin_login_password<F>(&mut self, username: &str, password: &str, on_done: F)
    where
        F: FnOnce(Result<(), String>) + 'static,
    {
        let user = CString::new(username).unwrap_or_default();
        let pass = CString::new(password).unwrap_or_default();
        let userdata = box_completion(on_done);
        let first = self.transport.next_id();
        let _t = TransportGuard::new(&self.transport);
        // SAFETY: valid client; strings valid for the call (rcheevos copies
        // what it needs); `userdata` is consumed by completion_trampoline.
        unsafe {
            ffi::rc_client_begin_login_with_password(
                self.raw,
                user.as_ptr(),
                pass.as_ptr(),
                completion_trampoline,
                userdata,
            );
        }
        self.note_login_request(first);
    }

    /// Remember the request a login has just made, if it made one: the first since
    /// `first`.
    const fn note_login_request(&mut self, first: u64) {
        if self.transport.next_id() > first {
            self.login_request = Some(first);
        }
    }

    /// Begin an asynchronous token login.
    pub fn begin_login_token<F>(&mut self, username: &str, token: &str, on_done: F)
    where
        F: FnOnce(Result<(), String>) + 'static,
    {
        let user = CString::new(username).unwrap_or_default();
        let tok = CString::new(token).unwrap_or_default();
        let userdata = box_completion(on_done);
        let first = self.transport.next_id();
        let _t = TransportGuard::new(&self.transport);
        // SAFETY: as in begin_login_password.
        unsafe {
            ffi::rc_client_begin_login_with_token(
                self.raw,
                user.as_ptr(),
                tok.as_ptr(),
                completion_trampoline,
                userdata,
            );
        }
        self.note_login_request(first);
    }

    /// Log out the current user. A login still without an answer fails now
    /// ("Login aborted"), and its answer, if one comes, is dropped: `rc_client` has
    /// one login state, and would take it for the next login's.
    pub fn logout(&mut self) {
        let _t = TransportGuard::new(&self.transport);
        // SAFETY: valid client.
        unsafe { ffi::rc_client_logout(self.raw) };
        // After the log out, so that rcheevos sees an aborted login.
        if let Some(id) = self.login_request.take() {
            self.transport.give_up(id);
        }
    }

    /// Begin loading a game from raw ROM bytes (console = NES). rcheevos hashes
    /// the bytes internally to identify the game. `on_done` fires during a later
    /// [`poll_http_completions`][Self::poll_http_completions] call.
    pub fn begin_load_game<F>(&mut self, rom: &[u8], on_done: F)
    where
        F: FnOnce(Result<(), String>) + 'static,
    {
        let userdata = box_completion(on_done);
        let _t = TransportGuard::new(&self.transport);
        // SAFETY: valid client; `rom` is read-only for the call (rcheevos hashes
        // it synchronously); `userdata` consumed by completion_trampoline.
        unsafe {
            ffi::rc_client_begin_identify_and_load_game(
                self.raw,
                ffi::RC_CONSOLE_NINTENDO,
                std::ptr::null(), // no file_path; identify from data
                rom.as_ptr(),
                rom.len(),
                completion_trampoline,
                userdata,
            );
        }
    }

    /// Unload the current game.
    pub fn unload_game(&mut self) {
        // SAFETY: valid client.
        unsafe { ffi::rc_client_unload_game(self.raw) };
    }
}

/// Box an `FnOnce` completion into the type-erased pointer the trampoline
/// expects, returned as a raw `*mut c_void` (`callback_userdata`).
fn box_completion<F>(f: F) -> *mut c_void
where
    F: FnOnce(Result<(), String>) + 'static,
{
    let boxed: CompletionFn = Box::new(f);
    // Double-box so the fat trait-object pointer fits a thin `*mut c_void`.
    let double: Box<CompletionFn> = Box::new(boxed);
    Box::into_raw(double).cast::<c_void>()
}

impl Default for RaClient {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RaClient {
    fn drop(&mut self) {
        // SAFETY: valid client; no callbacks are in flight on this thread and
        // the HTTP worker is shut down by `transport`'s Drop after this.
        unsafe { ffi::rc_client_destroy(self.raw) };
        // `transport` is dropped after this, joining the worker thread.
    }
}

#[cfg(test)]
mod tests {
    use super::{RaClient, RaUser};
    use crate::events::RaEvent;
    use std::cell::Cell;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    // ---- v3.4.0: an unlock earned offline reaches the server later ---------
    //
    // The responses below are the RetroAchievements API's JSON shapes for the
    // four calls an unlock needs (`login2`, `achievementsets`, `startsession`,
    // `awardachievement`), trimmed to the fields `rc_client` reads, with one
    // achievement whose trigger is "RAM byte $0000 equals 1".

    const LOGIN: &str = "{\"Success\":true,\"User\":\"User\",\"AvatarUrl\":\"\",\
        \"Token\":\"ApiToken\",\"Score\":10,\"SoftcoreScore\":0,\"Messages\":0}";
    const PATCH: &str = "{\"Success\":true,\"GameId\":1234,\"Title\":\"Test\",\"ConsoleId\":7,\
        \"ImageIconUrl\":\"\",\"RichPresenceGameId\":1234,\"RichPresencePatch\":\"\",\
        \"Sets\":[{\"AchievementSetId\":1111,\"GameId\":1234,\"Title\":null,\"Type\":\"core\",\
        \"ImageIconUrl\":\"\",\"Achievements\":[{\"ID\":5501,\"Title\":\"One\",\
        \"Description\":\"d\",\"Flags\":3,\"Points\":5,\"MemAddr\":\"0xH0000=1\",\
        \"Author\":\"a\",\"BadgeName\":\"00001\",\"Created\":1,\"Modified\":1}],\
        \"Leaderboards\":[]}]}";
    const SESSION: &str = "{\"Success\":true,\"Unlocks\":[],\"HardcoreUnlocks\":[]}";
    const AWARD: &str = "{\"Success\":true,\"Score\":15,\"SoftcoreScore\":0,\
        \"AchievementID\":5501,\"AchievementsRemaining\":0}";

    /// What the fake server saw.
    #[derive(Default)]
    struct Server {
        /// `awardachievement` calls received (failed ones included).
        awards: u32,
        /// How many of the first awards fail with a transport error.
        offline_awards: u32,
    }

    /// The `r=` method of a request (in the POST body, or the URL for a GET).
    fn method(url: &str, post: &str) -> String {
        url.split(['?', '&'])
            .chain(post.split('&'))
            .find_map(|kv| kv.strip_prefix("r="))
            .unwrap_or_default()
            .to_owned()
    }

    /// A fake RA server over the HTTP seam: answers each call with the canned
    /// JSON and, for the first `offline_awards` unlocks, fails the way a dead
    /// network fails (no HTTP response at all).
    fn fake_server(state: Arc<Mutex<Server>>) -> crate::http::Fetch {
        Box::new(move |req: &crate::http::Request<'_>| {
            let post = req
                .post
                .map_or_default(|p| String::from_utf8_lossy(p).into_owned());
            let body = match method(req.url, &post).as_str() {
                "login2" => LOGIN,
                "achievementsets" => PATCH,
                "startsession" => SESSION,
                "awardachievement" => {
                    let offline = {
                        let mut st = state.lock().unwrap();
                        st.awards += 1;
                        st.awards <= st.offline_awards
                    };
                    if offline {
                        return Err("connection refused (test: offline)".into());
                    }
                    AWARD
                }
                _ => "{\"Success\":true}",
            };
            Ok((body.as_bytes().to_vec(), 200))
        })
    }

    /// Drive `client` frame by frame (RAM byte 0 = `ram`) until `done` or
    /// `limit` elapses; returns the events raised meanwhile and whether `done`.
    fn pump(
        client: &mut RaClient,
        ram: &Cell<u8>,
        limit: Duration,
        mut done: impl FnMut(&mut RaClient) -> bool,
    ) -> (Vec<RaEvent>, bool) {
        let start = Instant::now();
        let mut events = Vec::new();
        loop {
            client.poll_http_completions();
            client.do_frame(&mut |a| if a == 0 { ram.get() } else { 0 });
            events.extend(client.take_events());
            if done(client) {
                return (events, true);
            }
            if start.elapsed() > limit {
                return (events, false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// v3.4.0 (`T-RA-HARDCORE`) — RA requires that "unlocks created while
    /// offline must be securely cached and sync to `RetroAchievements` when
    /// connectivity returns". `rc_client` keeps a failed unlock queued and
    /// re-sends it, provided the transport reports the failure as retryable.
    /// Here the network is down for the first two attempts: the unlock must be
    /// sent a third time, succeed, and raise Disconnected then Reconnected,
    /// with no server-error event (the pre-v3.4.0 outcome: one attempt, a
    /// "server error" toast, and the unlock never sent again).
    #[test]
    fn an_unlock_earned_offline_is_sent_when_the_network_returns() {
        let state = Arc::new(Mutex::new(Server {
            offline_awards: 2,
            ..Server::default()
        }));
        let mut client = RaClient::with_fetch(fake_server(Arc::clone(&state)));
        client.set_hardcore_enabled(false);
        let ram = Cell::new(0u8);
        let long = Duration::from_secs(10);

        client.begin_login_token("User", "ApiToken", |_| {});
        let (_, ok) = pump(&mut client, &ram, long, |c| c.user_info().is_some());
        assert!(ok, "the fake login never completed");

        // Any 16-byte header + PRG image identifies; the fake ignores the hash.
        let mut rom = vec![0u8; 16 + 0x4000];
        rom[..4].copy_from_slice(b"NES\x1a");
        rom[4] = 1;
        client.begin_load_game(&rom, |_| {});
        let (_, ok) = pump(&mut client, &ram, long, |c| {
            c.achievement_list()
                .iter()
                .any(|a| a.id == 5501 && a.state == 1)
        });
        assert!(ok, "the achievement never became active: {:?}", {
            client
                .achievement_list()
                .iter()
                .map(|a| (a.id, a.state))
                .collect::<Vec<_>>()
        });

        // A new trigger waits until it has evaluated false once, so run a few
        // frames with the byte at 0 before setting it.
        let mut frames = 0;
        let _ = pump(&mut client, &ram, long, |_| {
            frames += 1;
            frames > 10
        });
        // Trigger it, then wait out the back-off: immediate retry, then 1 s.
        ram.set(1);
        let (events, ok) = pump(&mut client, &ram, long, |c| {
            c.achievement_list().iter().any(|a| a.unlocked) && state.lock().unwrap().awards >= 3
        });
        // Let any further (wrong) retries show themselves.
        let (later, _) = pump(&mut client, &ram, Duration::from_millis(1500), |_| false);
        let awards = state.lock().unwrap().awards;
        let all: Vec<&RaEvent> = events.iter().chain(later.iter()).collect();
        assert!(
            ok,
            "the unlock was not re-sent: {awards} award call(s); {all:?}"
        );
        assert_eq!(awards, 3, "two failures, one success, nothing after");
        assert!(
            !all.iter().any(|e| matches!(e, RaEvent::ServerError { .. })),
            "an offline unlock was reported as a server error: {all:?}"
        );
        let disc = all.iter().position(|e| matches!(e, RaEvent::Disconnected));
        let reconn = all.iter().position(|e| matches!(e, RaEvent::Reconnected));
        assert!(
            matches!((disc, reconn), (Some(d), Some(r)) if d < r),
            "expected Disconnected then Reconnected: {all:?}"
        );
    }

    /// v3.2.0: the login token never reaches a `Debug` rendering, so logging a
    /// user (or a struct holding one) cannot leak the credential.
    #[test]
    fn a_users_debug_output_redacts_the_token() {
        let user = RaUser {
            display_name: "Shown".into(),
            username: "acct".into(),
            token: "s3cr3t-token-value".into(),
            score: 10,
            score_softcore: 20,
        };
        let shown = format!("{user:?}");
        assert!(
            !shown.contains("s3cr3t-token-value"),
            "token leaked: {shown}"
        );
        assert!(shown.contains("<redacted>"));
        assert!(
            shown.contains("acct") && shown.contains("Shown"),
            "the rest is kept"
        );
    }
}
