//! Off-thread HTTP transport for rcheevos server calls.
//!
//! rcheevos issues server calls through a `rc_client_server_call_t` callback.
//! It is asynchronous: rcheevos hands us a request plus a completion callback
//! (`rc_client_server_callback_t`) + opaque `callback_data`, and expects us to
//! invoke that completion later with the server response.
//!
//! ## Threading model
//!
//! A single worker thread owns a [`ureq::Agent`] and performs the blocking
//! HTTP. The `server_call` trampoline merely enqueues a [`HttpJob`] (it never
//! blocks the emulator thread and never touches the `rc_client`). The worker
//! sends each [`HttpCompletion`] back over a channel.
//!
//! The `rc_client` completion callback is **never** invoked on the worker — that
//! would re-enter rcheevos from the wrong thread. Instead
//! [`HttpTransport::poll_completions`] drains the completion channel on the
//! main thread and invokes each `rc_client_server_callback_t` there, building a
//! stack [`rc_api_server_response_t`] that borrows the response bytes for the
//! duration of the call.
//!
//! The `rc_client` callback pointer + `callback_data` stay with the transport, on
//! the main thread, under the request's number; the worker sees the number only.
//! So a request can be [given up](HttpTransport::give_up): rcheevos is told at
//! once that it failed, and a later answer finds nobody waiting. `rc_client` needs
//! that for a login. It has one login state, so the answer to an abandoned login
//! would be taken for the next one's (v3.8.2).
//!
//! ## Offline unlocks (v3.4.0, `T-RA-HARDCORE`)
//!
//! RA's compliance page requires that "unlocks created while offline must be
//! securely cached and sync to `RetroAchievements` when connectivity returns"
//! (<https://docs.retroachievements.org/general/hardcore-compliance-requirements.html>,
//! section A). `rc_client` already does the caching: an award or leaderboard
//! submission whose server call fails RETRYABLY is kept in its scheduled
//! queue and re-sent from `rc_client_do_frame` / `rc_client_idle` (first retry
//! at once, then 1 s, 2 s, ... capped at 120 s), raising
//! `RC_CLIENT_EVENT_DISCONNECTED` while anything is pending and
//! `RC_CLIENT_EVENT_RECONNECTED` once it all went through
//! (<https://github.com/RetroAchievements/rcheevos/wiki/rc_client-integration>,
//! "Server Errors"). This transport does not duplicate that queue. Its one job
//! is to report a transport failure (no network, DNS, TLS, refused, timeout)
//! as `RC_API_SERVER_RESPONSE_RETRYABLE_CLIENT_ERROR` with the error text as
//! the body. Until v3.4.0 it reported `RC_API_SERVER_RESPONSE_CLIENT_ERROR` (-1)
//! with an empty body, which rcheevos treats as a final error from the
//! server: an unlock earned while offline raised a server-error toast and was
//! never sent again. The queue is in memory, so an unlock still pending when
//! the program exits is lost; see `docs/frontend.md` for why that is left to
//! `rc_client`.
//!
//! The blocking exchange itself is a [`Fetch`] the worker owns: `ureq` in the
//! shipped build, a scripted fake server in the tests (the HTTP seam the
//! end-to-end retry test drives).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::os::raw::c_void;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use crate::ffi;

/// A queued HTTP request handed off to the worker thread.
struct HttpJob {
    /// Its key in [`HttpTransport::waiting`].
    id: u64,
    url: String,
    /// `Some` => POST with this body, `None` => GET.
    post: Option<Vec<u8>>,
    content_type: String,
}

/// Whom to give the answer to a request: rcheevos' completion callback and its
/// `callback_data`. Stays on the driving thread; the worker knows a request by its
/// number only.
#[derive(Clone, Copy)]
struct Waiting {
    /// NULL is allowed, and then nobody is told.
    callback: ffi::rc_client_server_callback_t,
    callback_data: *mut c_void,
}

// SAFETY: `callback_data` is never dereferenced here, only given back to rcheevos,
// once, by the thread that drives the client. It may move with the client it belongs
// to, whose own `Send` (`RaClient`) states why that is sound.
unsafe impl Send for Waiting {}

/// One request as the [`Fetch`] sees it.
pub struct Request<'a> {
    /// The full request URL.
    pub url: &'a str,
    /// `Some` => POST with this body, `None` => GET.
    pub post: Option<&'a [u8]>,
    /// The POST body's content type (empty for a GET).
    pub content_type: &'a str,
}

/// The blocking exchange the worker performs: `Ok((body, http_status))` for
/// any HTTP response (a 4xx / 5xx included, with its body), `Err(text)` for a
/// transport failure that produced no HTTP response at all.
pub type Fetch = Box<dyn FnMut(&Request<'_>) -> Result<(Vec<u8>, i32), String> + Send>;

/// A completed HTTP exchange ready to be delivered to rcheevos.
struct HttpCompletion {
    id: u64,
    body: Vec<u8>,
    http_status_code: i32,
}

/// Owns the worker thread and the channels bridging it to the main thread.
pub struct HttpTransport {
    job_tx: Option<Sender<HttpJob>>,
    completion_rx: Receiver<HttpCompletion>,
    worker: Option<JoinHandle<()>>,
    /// The number of the next request.
    next_id: Cell<u64>,
    /// The requests rcheevos has had no answer to. Each is taken out when it is
    /// answered, so none is answered twice.
    waiting: RefCell<HashMap<u64, Waiting>>,
    /// The requests given up that the worker has not come to yet. It leaves them out.
    given_up: Arc<Mutex<HashSet<u64>>>,
}

impl HttpTransport {
    /// Spawn the worker thread with a fresh `ureq::Agent`.
    pub(crate) fn new() -> Self {
        // A test here never reaches the real server. The other crates' tests link
        // this one as it ships, so each has its own guard where it makes a session.
        if cfg!(test) {
            return Self::with_fetch(Box::new(|_| Err("no network in tests".into())));
        }
        Self::with_fetch(ureq_fetch())
    }

    /// Spawn the worker thread around `fetch` (the shipped build passes
    /// [`ureq_fetch`]; the tests pass a scripted fake server).
    pub(crate) fn with_fetch(fetch: Fetch) -> Self {
        let (job_tx, job_rx) = std::sync::mpsc::channel::<HttpJob>();
        let (completion_tx, completion_rx) = std::sync::mpsc::channel::<HttpCompletion>();

        let given_up = Arc::<Mutex<HashSet<u64>>>::default();
        let skip = Arc::clone(&given_up);
        let worker = std::thread::Builder::new()
            .name("ra-http".into())
            .spawn(move || worker_loop(&job_rx, &completion_tx, &skip, fetch))
            .expect("spawn ra-http worker thread");

        Self {
            job_tx: Some(job_tx),
            completion_rx,
            worker: Some(worker),
            next_id: Cell::new(0),
            waiting: RefCell::default(),
            given_up,
        }
    }

    /// The number the next request will get. Those a call into rcheevos makes are
    /// the ones from what this was before it.
    pub(crate) const fn next_id(&self) -> u64 {
        self.next_id.get()
    }

    /// Enqueue a request (called from the `server_call` trampoline).
    fn enqueue(&self, url: String, post: Option<Vec<u8>>, content_type: String, who: Waiting) {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.waiting.borrow_mut().insert(id, who);
        let job = HttpJob {
            id,
            url,
            post,
            content_type,
        };
        if let Some(tx) = &self.job_tx {
            // If the worker is gone, drop the job: rcheevos will time the
            // request out on its own (we simply never call the completion).
            let _ = tx.send(job);
        }
    }

    /// Drain completed exchanges and invoke their rcheevos callbacks on the
    /// current (main) thread.
    pub(crate) fn poll_completions(&self) {
        while let Ok(done) = self.completion_rx.try_recv() {
            // Given up after the worker had it, and answered then.
            lock(&self.given_up).remove(&done.id);
            self.answer(done.id, &done.body, done.http_status_code);
        }
    }

    /// Answer request `id` now, as failed, if it has had no answer yet. What the
    /// server says to it later is dropped, and if it has not been asked yet it is not
    /// (v3.8.3): the next request does not wait behind it. One that is under way does
    /// keep the worker for as long as it takes, at most its timeout.
    pub(crate) fn give_up(&self, id: u64) {
        if self.waiting.borrow().contains_key(&id) {
            lock(&self.given_up).insert(id);
        }
        let why = b"given up";
        self.answer(id, why, ffi::RC_API_SERVER_RESPONSE_CLIENT_ERROR);
    }

    /// Invoke the callback of request `id`, unless it has been invoked.
    fn answer(&self, id: u64, body: &[u8], http_status_code: i32) {
        // Not borrowed during the call, which may make the next request.
        let who = self.waiting.borrow_mut().remove(&id);
        // rcheevos may pass a NULL completion callback.
        let Some((callback, callback_data)) =
            who.and_then(|w| w.callback.map(|f| (f, w.callback_data)))
        else {
            return;
        };
        // rcheevos may look at the first byte of a body whose length is 0
        // (v12.5.0 does, for every reply), and the pointer of an empty slice
        // may dangle: an empty reply crashed the process until v3.8.2. Hand
        // it an empty C string instead.
        let start = if body.is_empty() {
            c"".as_ptr()
        } else {
            body.as_ptr().cast::<std::os::raw::c_char>()
        };
        let response = ffi::rc_api_server_response_t {
            body: start,
            body_length: body.len(),
            http_status_code,
        };
        // The callback and its data are as rcheevos gave them, used once, as it
        // expects; `response` points at `body`, which outlives this call, or at a
        // static empty string.
        callback(&raw const response, callback_data);
    }
}

impl Drop for HttpTransport {
    fn drop(&mut self) {
        // Close the job channel so the worker loop exits, then join it -- but
        // only briefly (v2.7.4, audit MOB-04).
        self.job_tx = None;
        if let Some(worker) = self.worker.take() {
            join_or_detach(worker, DROP_GRACE);
        }
    }
}

/// How long `Drop` waits for the worker before detaching it (v2.7.4, MOB-04).
/// An idle worker is blocked in `recv` and exits as soon as the job channel
/// closes, so this covers the normal case; only a request in flight outlives it.
const DROP_GRACE: std::time::Duration = std::time::Duration::from_millis(100);

/// Join `worker` if it finishes within `grace`; otherwise let it go.
///
/// Before v2.7.4 `Drop` joined unconditionally, and a request in flight to an
/// unreachable `RetroAchievements` server held the dropping thread (a logout, a
/// ROM change; on mobile, the UI thread) for up to the 30 s request timeout.
/// Detaching is safe: the worker owns its agent and the request; when the
/// request returns, sending the completion fails because the receiver is gone,
/// and it exits. It never calls the rcheevos callback -- only
/// [`HttpTransport::poll_completions`] does, on the caller's thread, and that
/// receiver is dropped with `self`. Returns whether it joined.
fn join_or_detach(worker: JoinHandle<()>, grace: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + grace;
    while !worker.is_finished() {
        if std::time::Instant::now() >= deadline {
            return false; // dropping the handle detaches the thread
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let _ = worker.join();
    true
}

/// The operating-system name for the User-Agent's system-information clause,
/// chosen at compile time. RA's format is
/// `EmulatorName/v1.0.0 (OSName 10.0) core_name/v0.5.0`, where the
/// parenthesised system information is optional; the OS VERSION is not known
/// at compile time and has no portable runtime query, so the clause carries
/// the OS and the CPU architecture, which RA's own examples show is accepted
/// free-form ("PCSX/v2.5.103 (Microsoft Windows 10+)").
#[cfg(target_os = "linux")]
macro_rules! ra_os {
    () => {
        "Linux"
    };
}
#[cfg(target_os = "android")]
macro_rules! ra_os {
    () => {
        "Android"
    };
}
#[cfg(target_os = "macos")]
macro_rules! ra_os {
    () => {
        "macOS"
    };
}
#[cfg(target_os = "ios")]
macro_rules! ra_os {
    () => {
        "iOS"
    };
}
#[cfg(target_os = "windows")]
macro_rules! ra_os {
    () => {
        "Windows"
    };
}
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "windows"
)))]
macro_rules! ra_os {
    () => {
        "Unknown"
    };
}

/// The CPU architecture for the same clause (`x86_64`, `aarch64`, ...).
#[cfg(target_arch = "x86_64")]
macro_rules! ra_arch {
    () => {
        "x86_64"
    };
}
#[cfg(target_arch = "aarch64")]
macro_rules! ra_arch {
    () => {
        "aarch64"
    };
}
#[cfg(target_arch = "x86")]
macro_rules! ra_arch {
    () => {
        "x86"
    };
}
#[cfg(target_arch = "arm")]
macro_rules! ra_arch {
    () => {
        "arm"
    };
}
#[cfg(not(any(
    target_arch = "x86_64",
    target_arch = "aarch64",
    target_arch = "x86",
    target_arch = "arm"
)))]
macro_rules! ra_arch {
    () => {
        "other"
    };
}

/// The `RetroAchievements` client identification string (HTTP `User-Agent`).
///
/// RA's documented format (compliance requirements, section C,
/// <https://docs.retroachievements.org/general/hardcore-compliance-requirements.html>;
/// the `rc_client` guide's "User-Agent Header" section gives the same shape as
/// `<product>/<product-version> (<system-information>) <extensions>`):
///
/// ```text
/// EmulatorName/v1.0.0 (OSName 10.0) core_name/v0.5.0
/// ```
///
/// - **product**: `RustyNES/<crate version>` — required, unique, no spaces,
///   numeric and incrementing. RA recognizes the client by this token; an
///   unrecognized one has its hardcore unlocks turned into casual ones until
///   RA validates it ("contact `RAdmin`", per the guide).
/// - **system information**: `(<OS> <arch>)` from the build target (v3.4.0;
///   before it the UA had no system clause). Optional in RA's format.
/// - **extension**: `rcheevos/<version>`, the clause the guide recommends
///   (`rc_client_get_user_agent_clause`), from the vendored library via
///   `RCHEEVOS_VERSION` (emitted by `build.rs` from `rc_version.h`), so it
///   stays correct across a re-vendor. One core, so no core clause.
///
/// Result on a Linux x86-64 build: `RustyNES/3.4.0 (Linux x86_64) rcheevos/12.5.0`.
pub const RA_USER_AGENT: &str = concat!(
    "RustyNES/",
    env!("CARGO_PKG_VERSION"),
    " (",
    ra_os!(),
    " ",
    ra_arch!(),
    ") rcheevos/",
    env!("RCHEEVOS_VERSION")
);

/// The TLS settings every `ureq` agent in this crate is built with: rustls
/// over *ring*.
///
/// ureq 3.6 made aws-lc-rs its default rustls provider. With only its
/// `rustls-no-provider` feature enabled (see `Cargo.toml`) it has no provider to
/// fall back on and fails the request instead, so each agent names *ring*, the
/// provider every target has built since v1.8. Per agent, not through a
/// process-wide `CryptoProvider::install_default` that another crate could race.
///
/// `expect(deprecated)`, on that one call: rustls 0.23.48 deprecates `ring::default_provider`
/// because *ring* has no post-quantum key exchange. Adopting aws-lc-rs (and the
/// C build it brings to every desktop, mobile and libretro target) is a
/// maintainer decision recorded in `docs/agents/dependencies.md`, not one a
/// dependency sweep takes on its own. The provider KIND is named too
/// (`TlsProvider::Rustls`, today's default), so a later default or a unified
/// `native-tls` feature cannot switch it underneath the *ring* provider (v3.7.4
/// audit of #696's final Antigravity round).
fn ring_tls() -> ureq::tls::TlsConfig {
    #[expect(
        deprecated,
        reason = "ring has no post-quantum key exchange; see above"
    )]
    let ring = rustls::crypto::ring::default_provider();
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(ring))
        .build()
}

/// The one `ureq::Agent` [`ureq_fetch`] uses: *ring* TLS, RA's User-Agent and a
/// 30 s request timeout. Its own function so a test can read the built config.
fn ra_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(ring_tls())
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .user_agent(RA_USER_AGENT)
        // We hand rcheevos the real status code + body for 4xx/5xx, so do NOT turn
        // those into transport errors (ureq 3's `StatusCode` error drops the body).
        .http_status_as_error(false)
        .build()
        .into()
}

/// The shipped [`Fetch`]: [`ra_agent`] behind rcheevos' request callback.
fn ureq_fetch() -> Fetch {
    let agent = ra_agent();
    Box::new(move |req: &Request<'_>| {
        let result = req.post.map_or_else(
            || agent.get(req.url).call(),
            |post| {
                agent
                    .post(req.url)
                    .header("Content-Type", req.content_type)
                    .send(post)
            },
        );
        // With `http_status_as_error(false)` a non-2xx response is still
        // `Ok(resp)`, so `read_response` reports the real status + body (e.g. a
        // 401/403/429 JSON body) exactly as RA wants. Only a transport error
        // (DNS, TLS, refused, timeout, ...) lands in the `Err` arm.
        result.map(read_response).map_err(|e| e.to_string())
    })
}

/// The set, whatever became of a thread that held it: it is whole after every change.
fn lock(set: &Mutex<HashSet<u64>>) -> MutexGuard<'_, HashSet<u64>> {
    set.lock().unwrap_or_else(PoisonError::into_inner)
}

fn worker_loop(
    job_rx: &Receiver<HttpJob>,
    completion_tx: &Sender<HttpCompletion>,
    given_up: &Mutex<HashSet<u64>>,
    mut fetch: Fetch,
) {
    // Exits when the job sender is dropped (transport Drop).
    while let Ok(job) = job_rx.recv() {
        if lock(given_up).remove(&job.id) {
            continue; // It has had its answer.
        }
        let (body, status) = perform(&mut fetch, &job);
        lock(given_up).remove(&job.id);
        let _ = completion_tx.send(HttpCompletion {
            id: job.id,
            body,
            http_status_code: status,
        });
    }
}

/// Perform one exchange, returning `(body, http_status_code)` for rcheevos.
///
/// An HTTP response passes through unchanged. A transport failure becomes
/// [`crate::ffi::RC_API_SERVER_RESPONSE_RETRYABLE_CLIENT_ERROR`] with the error
/// text as the body: rcheevos then keeps an unlock or leaderboard entry queued
/// and re-sends it when the network returns (see the module docs), and shows
/// the text if a client-initiated call (login, game load) fails outright.
fn perform(fetch: &mut Fetch, job: &HttpJob) -> (Vec<u8>, i32) {
    let req = Request {
        url: &job.url,
        post: job.post.as_deref(),
        content_type: &job.content_type,
    };
    transport_response(fetch(&req))
}

/// Map one fetch outcome onto the `(body, status)` pair rcheevos receives.
fn transport_response(outcome: Result<(Vec<u8>, i32), String>) -> (Vec<u8>, i32) {
    outcome.unwrap_or_else(|e| {
        let text = if e.is_empty() {
            "network request failed".to_owned()
        } else {
            e
        };
        (
            text.into_bytes(),
            ffi::RC_API_SERVER_RESPONSE_RETRYABLE_CLIENT_ERROR,
        )
    })
}

/// Consume a ureq 3 `Response<Body>`, returning `(body_bytes, http_status_code)`.
fn read_response(mut resp: ureq::http::Response<ureq::Body>) -> (Vec<u8>, i32) {
    let status = i32::from(resp.status().as_u16());
    // RA API bodies are small JSON; ureq's 10 MB default read cap is plenty. A read
    // error hands rcheevos the status with an empty body.
    let body = resp.body_mut().read_to_vec().unwrap_or_default();
    (body, status)
}

/// The `extern "C"` server-call trampoline installed on the `rc_client`. It
/// enqueues the request onto the worker thread and returns immediately.
///
/// # Safety
/// `request` is valid for the call. `client` carries our [`crate::client::Inner`]
/// pointer via `rc_client_get_userdata`, installed in
/// [`crate::client::RaClient::new`].
pub extern "C" fn server_call_trampoline(
    request: *const ffi::rc_api_request_t,
    callback: ffi::rc_client_server_callback_t,
    callback_data: *mut c_void,
    _client: *mut ffi::rc_client_t,
) {
    let _ = std::panic::catch_unwind(|| {
        if request.is_null() {
            return;
        }
        // SAFETY: valid for this call.
        let req = unsafe { &*request };

        let url = crate::util::cstr_to_string(req.url);
        let content_type = crate::util::cstr_to_string(req.content_type);
        let post = if req.post_data.is_null() {
            None
        } else {
            // SAFETY: NUL-terminated string valid for this call.
            let cstr = unsafe { std::ffi::CStr::from_ptr(req.post_data) };
            Some(cstr.to_bytes().to_vec())
        };

        let who = Waiting {
            callback,
            callback_data,
        };
        crate::client::with_transport(|t| t.enqueue(url, post, content_type, who));
    });
}

#[cfg(test)]
mod tests {
    use super::ra_agent;

    /// v3.7.2: ureq 3.6 defaults to aws-lc-rs, and with `rustls-no-provider`
    /// an agent that names no provider fails every HTTPS request. This builds
    /// [`super::ra_agent`], the agent `ureq_fetch` ships,
    /// and checks that agent's OWN TLS config, not the helper's: a provider is
    /// set, and it is *ring*'s (the same key-exchange groups, none of them the
    /// post-quantum ML-KEM hybrid aws-lc-rs's default offers first).
    #[test]
    fn the_shipped_agent_uses_the_ring_provider() {
        let agent = ra_agent();
        assert_eq!(
            agent.config().tls_config().provider(),
            ureq::tls::TlsProvider::Rustls
        );
        let provider = agent
            .config()
            .tls_config()
            .unversioned_rustls_crypto_provider()
            .as_ref()
            .expect("the agent names a rustls provider");
        #[expect(deprecated, reason = "ring has no post-quantum key exchange")]
        let ring = rustls::crypto::ring::default_provider();
        let names = |p: &rustls::crypto::CryptoProvider| {
            p.kx_groups
                .iter()
                .map(|g| format!("{:?}", g.name()))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(provider), names(&ring));
        assert!(!names(provider).iter().any(|n| n.contains("MLKEM")));
    }

    /// v3.8.3: a request given up while another one is under way is never sent, and the
    /// next one is asked right after.
    #[test]
    fn a_request_given_up_before_it_is_sent_is_left_out() {
        use super::{HttpTransport, Waiting, lock};
        let (asked_tx, asked) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let mut http = HttpTransport::with_fetch(Box::new(move |r| {
            let _ = asked_tx.send(r.url.to_string());
            let _ = wait.recv();
            Ok((Vec::new(), 200))
        }));
        let nobody = Waiting {
            callback: None,
            callback_data: std::ptr::null_mut(),
        };
        let ask = |url: &str| {
            let id = http.next_id();
            http.enqueue(url.into(), None, String::new(), nobody);
            id
        };
        let patience = std::time::Duration::from_secs(10);
        ask("first");
        assert_eq!(asked.recv_timeout(patience).as_deref(), Ok("first"));
        let abandoned = ask("abandoned");
        ask("next");
        http.give_up(abandoned);
        for _ in 0..2 {
            let _ = go.send(());
        }
        assert_eq!(asked.recv_timeout(patience).as_deref(), Ok("next"));
        // Given up once it is answered, or twice, it leaves nothing behind.
        http.give_up(abandoned);
        while !http.waiting.borrow().is_empty() {
            http.poll_completions();
            std::thread::yield_now();
        }
        http.give_up(0);
        assert!(lock(&http.given_up).is_empty());
        // Nor does one whose answer has come and was not looked at yet.
        let late = ask("late");
        let _ = go.send(());
        // It is there: seen, and put back for the poll.
        let done = http
            .completion_rx
            .recv_timeout(patience)
            .expect("an answer");
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(done).expect("goes in");
        http.completion_rx = rx;
        http.give_up(late);
        assert_eq!(lock(&http.given_up).len(), 1);
        http.poll_completions();
        assert!(lock(&http.given_up).is_empty());
    }

    /// v2.7.4 (MOB-04): a worker still busy is detached after the grace period
    /// instead of joined; one that finishes in time is joined.
    #[test]
    fn a_busy_worker_is_detached_not_joined() {
        let busy = std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_secs(5)));
        let start = std::time::Instant::now();
        assert!(!super::join_or_detach(busy, super::DROP_GRACE));
        assert!(start.elapsed() < std::time::Duration::from_secs(1));

        let quick = std::thread::spawn(|| {});
        assert!(super::join_or_detach(quick, super::DROP_GRACE));
    }
    use super::RA_USER_AGENT;

    /// The `RetroAchievements` User-Agent must identify the client as `RustyNES`
    /// (the token RA allowlists by) with a version, and carry a non-empty
    /// canonical `rcheevos/<version>` clause. Guards against a name/version
    /// regression (e.g. a stray "`RustyNES` v2" or a dropped rcheevos version).
    #[test]
    fn ra_user_agent_identifies_rustynes_with_versions() {
        // Leading client token: `RustyNES/<version>`, version present (not bare).
        let client = RA_USER_AGENT
            .split(' ')
            .next()
            .expect("user-agent has a leading token");
        let (name, version) = client
            .split_once('/')
            .expect("client token is name/version");
        assert_eq!(name, "RustyNES", "RA identifies the client by this name");
        assert!(!version.is_empty(), "client version must be present");
        assert!(
            !RA_USER_AGENT.contains("RustyNES v2") && !RA_USER_AGENT.contains("RustyNES_v2"),
            "no stale v2 identifier"
        );

        // Canonical rcheevos clause with a non-empty version.
        let clause = RA_USER_AGENT
            .split(' ')
            .find_map(|t| t.strip_prefix("rcheevos/"))
            .expect("user-agent carries an rcheevos/<version> clause");
        assert!(!clause.is_empty(), "rcheevos version must be present");
        assert!(
            clause
                .split('.')
                .all(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty()),
            "rcheevos version is dotted digits, got {clause:?}"
        );
    }

    /// v3.4.0 — the User-Agent has RA's documented three-segment shape,
    /// `Name/version (system information) extension`, with the product token
    /// first, a numeric incrementing version, a non-empty system clause naming
    /// this build's OS, and the extension last.
    #[test]
    fn ra_user_agent_has_the_documented_three_segment_shape() {
        let (product, rest) = RA_USER_AGENT
            .split_once(' ')
            .expect("product token, then the rest");
        let version = product.strip_prefix("RustyNES/").expect("RustyNES/ first");
        assert!(
            version
                .trim_start_matches('v')
                .split('.')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())),
            "the product version is numeric, got {version:?}"
        );
        assert_eq!(version, env!("CARGO_PKG_VERSION"), "the crate version");
        let system = rest
            .strip_prefix('(')
            .and_then(|r| r.split_once(") "))
            .map(|(sys, _)| sys)
            .expect("a parenthesised system clause after the product");
        let os = system.split(' ').next().unwrap_or_default();
        assert!(!os.is_empty(), "an OS name");
        if cfg!(target_os = "linux") {
            assert_eq!(os, "Linux");
        }
        assert!(
            RA_USER_AGENT.ends_with(concat!(" rcheevos/", env!("RCHEEVOS_VERSION"))),
            "the rcheevos extension is last: {RA_USER_AGENT}"
        );
        assert!(
            !RA_USER_AGENT.contains("  "),
            "no empty segment: {RA_USER_AGENT}"
        );
    }

    /// v3.4.0 — a transport failure (no HTTP response at all) is reported to
    /// rcheevos as RETRYABLE, with the error text as the body, so an unlock
    /// earned offline stays queued (`rc_client_should_retry` returns 1 only
    /// for this status among the client-provided ones). An HTTP response,
    /// even a 503, passes through unchanged for rcheevos to judge.
    #[test]
    fn a_transport_failure_is_reported_as_retryable_with_its_text() {
        let (body, status) = super::transport_response(Err("connection refused".into()));
        assert_eq!(
            status,
            crate::ffi::RC_API_SERVER_RESPONSE_RETRYABLE_CLIENT_ERROR
        );
        assert_eq!(body, b"connection refused");
        let (body, _) = super::transport_response(Err(String::new()));
        assert!(!body.is_empty(), "an empty error still carries text");
        let (body, status) = super::transport_response(Ok((b"busy".to_vec(), 503)));
        assert_eq!((body.as_slice(), status), (&b"busy"[..], 503));
    }
}
