# Browser RetroAchievements (casual-only)

> v1.5.0 "Lens" Workstream G. Implements the buildable parts of the ADR 0015
> carryover. **EXPERIMENTAL, casual-only, off by default.** Hardcore is
> native-only. Native RetroAchievements (`docs` + `crates/rustynes-cheevos`) is
> unaffected.

This is the spec for running RetroAchievements (RA) in the WebAssembly frontend.
It is the browser analog of the native RA integration, but with three structural
constraints that the design works around honestly rather than papering over.

## Why the browser is different

| Constraint | Native | Browser | Resolution |
|---|---|---|---|
| rcheevos is C | linked via `cc` into the binary | cannot link a `wasm32-unknown-emscripten` `.a` into a `wasm32-unknown-unknown` cdylib | a separate Emscripten **side module** + a `#[wasm_bindgen]` bridge |
| RA identity is an HTTP `User-Agent` | set on the `ureq` agent | browsers FORBID scripts setting `User-Agent` | an **auth proxy** injects it server-side |
| Hardcore integrity | trustworthy | DevTools can patch the running wasm + memory | **casual-only, structurally** (no hardcore path at any layer) |

## Architecture

<!-- Diagram source: images/cheevos-browser/architecture.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/cheevos-browser/architecture-dark.svg"><img src="images/cheevos-browser/architecture-light.svg" alt="Browser RetroAchievements: the Rust frontend in wasm32-unknown-unknown (src/wasm_cheevos.rs, BrowserRaSession, with no hardcore API) talks through ra_glue.js to the Emscripten rcheevos side module (web/cheevos/rcheevos.*, rc_client_* exports, the hardcore toggle not exported), and sends the RA server calls by fetch to the maintainer-hosted auth proxy, which injects the User-Agent, refuses hardcore and forwards them to retroachievements.org"></picture>

- **`scripts/cheevos/build_rcheevos_wasm.sh`** compiles rcheevos to the side
  module with `emcc` (same sources/defines as the native `build.rs`). Output is
  gitignored — rebuild on demand.
- **`crates/rustynes-frontend/web/cheevos/ra_glue.js`** (committed) is the loader
  plus the casual-only host surface the Rust bridge imports. As of v1.7.0 "Forge"
  H1 it implements the rc_client **wasm trampoline marshalling**: the
  read-memory / server-call / event-handler callbacks are registered with
  `addFunction`, `ra_init` creates the client + installs the event handler, the
  server-call trampoline marshals an `rc_api_request_t` → an auth-proxy `fetch` →
  an `rc_api_server_response_t` (so rcheevos sees a normal completion), and
  `ra_do_frame(readByte)` drives a frame and returns a JSON event array.
- **`crates/rustynes-frontend/src/wasm_cheevos.rs`** (behind the default-OFF,
  wasm-only `browser-cheevos` feature) owns `BrowserRaSession` and renders the
  caveat. It has **no hardcore field or API**.

## Casual-only is structural (the load-bearing invariant)

Hardcore unlocks cannot be trusted in a browser, so casual is the only honest
mode. It is enforced at **three independent layers** — each alone keeps hardcore
impossible:

1. The Emscripten module **never exports `rc_client_set_hardcore_enabled`** — the
   only entry point that turns hardcore on is unreachable from JS.
2. `ra_glue.js` exposes **no hardcore method** and never calls the toggle.
3. `BrowserRaSession` has **no hardcore state and no API** to enable it;
   `hardcore_blocks()` is `const false` (the browser RA path never blocks the
   soft affordances — there is no hardcore session to protect).

The auth proxy adds a fourth backstop: it refuses to forward a hardcore award
(`enforce_casual_only`).

## Auth proxy contract

RA identifies/allowlists clients by the HTTP `User-Agent`
`RustyNES/<crate-ver> (<OS> <arch>) rcheevos/<rcheevos-ver>` (the `RA_USER_AGENT` const in
`crates/rustynes-cheevos/src/http.rs`; a native regression test guards the
leading `RustyNES/` token). Browsers forbid setting it, so every server call from
the browser is routed through a small proxy that injects the header server-side.

- **Spec / config:** `scripts/cheevos/auth-proxy.example.toml`.
- **Reference stub (stdlib-only Python):** `scripts/cheevos/auth_proxy_stub.py` —
  injects the `User-Agent`, enforces CORS to the page origin, and refuses
  hardcore awards. It is configured from a TOML file **or** (as of v2.1.10)
  purely from environment variables, so the same script drives both local dev and
  the container deploy. Run it for local development:

  ```bash
  # File-driven:
  python3 scripts/cheevos/auth_proxy_stub.py --config scripts/cheevos/auth-proxy.example.toml
  # Env-driven (no config file):
  RA_PROXY_BIND=127.0.0.1:8092 RA_ALLOWED_ORIGINS='http://127.0.0.1:8081' \
    RA_USER_AGENT='RustyNES/3.4.0 (Web wasm32) rcheevos/12.5.0' \
    python3 scripts/cheevos/auth_proxy_stub.py
  ```

- **Deployable stack (v2.1.10 "Web Parity"):** `deploy/` now ships the proxy as a
  first-class `ra-proxy` compose service (`deploy/Dockerfile.raproxy` runs the
  same stub, env-configured) behind the shared Caddy TLS reverse proxy, which
  exposes it at `https://<DOMAIN>/ra/*`. See `deploy/README.md` §"Browser
  RetroAchievements (auth proxy)". The proxy holds **no RA secret** — it injects
  only the non-secret identity header; the user's own login transits at request
  time. Configuration is env-only (`RA_USER_AGENT` / `RA_ALLOWED_ORIGINS` /
  `RA_UPSTREAM` / `RA_ENFORCE_CASUAL`), never a committed credential.

- **Request shape** the glue produces: the server-call trampoline forwards each
  rcheevos request **verbatim** — it takes the path + query of the rcheevos-built
  URL and re-targets it at the proxy origin (`<proxy base><path?query>`),
  POSTing the `post_data` body with the rcheevos `content_type`. The proxy's one
  job is to send that body on to upstream RA and inject the identifying
  `User-Agent` header. The one path rcheevos asks for is `/dorequest.php`, and
  the reference stub serves no other: it never builds the upstream address from
  the request's own (`scripts/cheevos/test_auth_proxy_stub.py`). Since v3.8.3 it
  takes what the hosted one takes (the table below): a form from an allowed page, with one
  of the eight request types and no hardcore, however that is spelled. It reads the form,
  and sends on what it read. It has limits on the size of a request and of an answer, on the
  time a connection may take (45 seconds in all) and on their number (64). rcheevos itself drives the login (`rc_client_begin_login_with_*`)
  through this same path; the glue never sends a password anywhere except as part
  of the rcheevos login request body, and only the returned token is persisted.

**Where the proxy base comes from (v3.4.0; read at `ra_init()` since v3.5.0).** The glue no longer carries a
hard-coded constant to edit. The PAGE sets the base, in this order:
`<meta name="rustynes-ra-proxy-base" content="https://…/ra">` in `index.html`,
then `globalThis.RUSTYNES_RA_PROXY_BASE` (local development), then the glue's
`HOSTED_RA_PROXY_BASE` (empty in the repository). A URL parameter is
deliberately not one of them, so a crafted link cannot send a user's password
to someone else's proxy, and anything but `https://` (or `http://` to
localhost / 127.0.0.1) is ignored, because the login request carries the
password. The glue reads these when `ra_init()` starts a session, not when it
is imported (v3.5.0, `T-WEB-RA-PROXY-LAZY`: until v3.4.2 a module-level
constant, so a page that set the base after the import got a proxy that failed
closed); a live session keeps the base it started with until `ra_shutdown()`.
`services/hosted/test/ra-glue.test.ts` pins all of these rules except the last:
the test runtime has no `rcheevos.wasm`, so a live session never exists there.
Until a base is set, `BrowserRaSession::proxy_configured()` is `false`, server
calls fail closed, and the UI shows the "not configured" caveat.

## The hosted proxy (v3.4.0, `T-RA-PROXY`)

The proxy now has a hosted implementation on the same Cloudflare Worker as the
netplay lobby: `services/hosted/src/ra.ts`, at `<hosted base>/ra/dorequest.php`
(so the proxy base is `<hosted base>/ra`). It implements the contract above
and is stricter than the reference stub.

**It is deployed switched off.** `RA_ENABLED` has been `"false"` since the
v3.4.1 deploy (the maintainer's decision of 2026-10-18, recorded in
`services/hosted/wrangler.jsonc`): browser RetroAchievements waits for
RetroAchievements' answer to the integration request
([`ra-integration-request.md`](ra-integration-request.md)), and the Pages build
is compiled without `browser-cheevos`, so nothing is forwarded under the
RustyNES User-Agent until then. Every call is refused with 503 while it is
off; the rules below apply as they stand once it is switched on.

| Rule | Hosted proxy | Reference stub |
| --- | --- | --- |
| Origin | `https://doublegate.github.io`, plus localhost in development; a request with no `Origin` or another one is refused (403) | CORS header only for allowlisted origins |
| Path and method | `POST /ra/dorequest.php` only, form body, no query string, body at most 64 KiB | `POST /dorequest.php` only (404; 400 for a query), body at most 64 KiB. Up to v3.8.1 any path, which let a raw request choose another host |
| Request types | `r=` must be one of the eight the vendored rc_client 12.5 uses on the casual runtime path (`login2`, `gameid`, `achievementsets`, `patch`, `startsession`, `ping`, `awardachievement`, `submitlbentry`); editor, upload and account-wide calls are refused | anything |
| Form shape | every field name must be letters, digits and `_`, and `r` and `h` may each appear at most once (else 400); the body sent upstream is the parsed set re-serialised, never the raw bytes. RetroAchievements' PHP keeps the LAST value of a repeated field where `URLSearchParams` returns the FIRST, so `r=login2&r=submitcodenote` would otherwise pass the allowlist and run the editor call; `name[]` (a PHP array) and `.` or a space in a name (folded to `_`) are refused for the same reason | forwarded verbatim |
| Hardcore | any `h` parameter other than `0` is refused (403), parsed as a form field | substring test `b"h=1" in body`, which also refuses e.g. a hash value containing `h=1` |
| User-Agent | `RA_USER_AGENT` var, refused unless it starts `RustyNES/` | `RA_USER_AGENT` env |
| Credentials | never stored or logged (no console output; Workers Logs off); upstream headers such as `Set-Cookie` not passed back | not logged |
| Rate limits | per client address (an IPv4 address, or an IPv6 /64 since v3.8.0): `RA_PER_IP_PER_HOUR` (240) forwarded calls and `RA_LOGINS_PER_IP_PER_HOUR` (10) `login2` calls per rolling hour (429); `RA_DAILY_CAP` (50000) forwarded calls per UTC day across all callers (503), of which one IPv6 /48 may spend a quarter (429 past it; `V6_NET_DAILY_PERCENT`, v3.8.0; [`netplay-webrtc.md`](netplay-webrtc.md) §3.5); all with `Retry-After`. Only a call that would be forwarded counts. The Origin check stops other pages, not other programs, so these bound what a program sending the Pages `Origin` can push through the shared User-Agent (credential stuffing, a ban of that identity) | none |

All of it is pinned by `services/hosted/test/ra.test.ts` (forwarding with the
User-Agent, status pass-through, every refusal with the upstream never called,
the hash-value false positive, the kill switch, the three rate limits, and a spy on every console
method proving neither the password nor the token is logged). What remains is
the live gate, which only the maintainer can run with their own account: a
browser login and a casual unlock through the deployed Worker (RA-02;
`services/hosted/README.md` "Verifying the live gates", step 6).

## Building + enabling

```bash
# 1. Build the rcheevos side module (emcc must be on PATH).
export PATH=/usr/lib/emscripten:$PATH
./scripts/cheevos/build_rcheevos_wasm.sh

# 2. Build the Rust frontend with the feature on (wasm-only, default OFF).
cargo build -p rustynes-frontend --target wasm32-unknown-unknown --features browser-cheevos
#   ... or `trunk build --release --features browser-cheevos`, then copy
#   rcheevos.js + rcheevos.wasm into dist/cheevos/. No <script> tag: the glue is
#   bundled by #[wasm_bindgen(module = ...)]. (Until v3.4.1 this said to add one,
#   and an empty data-cargo-features in index.html made trunk ignore --features.)
#   Full steps, measured in a browser: web/cheevos/README.md.
```

## Status + remaining maintainer-manual steps

**Done (in-tree, buildable):** the build track (proven with `emcc` 6.0.0), the
three-layer structural casual gating, the auth-proxy contract + stub, the loud
in-UI caveat, and — **as of v1.7.0 "Forge" H1** — the full `ra_glue.js` rc_client
**trampoline marshalling** (read-memory / server-call / event-handler via
`addFunction`, the request → proxy `fetch` → response bridge, client create +
event-handler install, and the `ra_do_frame` per-frame driver) plus the Rust
bridge methods (`begin_login` / `load_game` / `do_frame`) over it. The side-module
build script now also exports `set_event_handler` and the `getValue` / `setValue`
/ `HEAPU8` runtime methods the marshalling reads/writes the rcheevos structs with.
Off by default, so the shipped native + wasm builds are byte-identical and
AccuracyCoin holds **141/141** — this sentence read "139/141 (the two newest
upstream PPU tests are known gaps)" until v2.3.5, which was true when written
and stopped being true at **v2.0.3**, where promoting the 2-cycle-ALE PPU fetch
model to the unconditional default closed both gaps. The point the sentence is
making is unchanged and is the one that matters here: this feature is off by
default, so the shipped native and wasm builds are byte-identical and the
accuracy figure is whatever the core scores independently of it (147/147 as
of v3.8.0; `docs/STATUS.md` has the current figure).

**v2.1.10 "Web Parity" update — the auth proxy is now a deployable service.**
The deploy stack (`deploy/`) gained a first-class `ra-proxy` compose service
(`deploy/Dockerfile.raproxy`) behind the shared Caddy TLS proxy at
`https://<DOMAIN>/ra/*`, env-configured (no committed config or secret). The
reference stub grew env-var configuration so one script serves both local dev and
the container. `docker compose up` now brings the proxy up alongside signaling +
STUN/TURN. What remains is genuinely un-CI-able: standing the stack on a real host
and a live RA login (below).

**Not built yet (checked for v3.8.4): the program does not use the bridge.** `App` makes a
`BrowserRaSession` and asks it for the caveat banner, and nothing calls its `init`,
`begin_login`, `load_game` or `do_frame`; there is no login in the page. So a build of
the full page (`wasm-winit`) with `browser-cheevos` shows the banner, which says that the proxy is not configured whatever the
page is told, and nothing else. Until v3.8.4 this page said that only the two steps below
were left. They come after that work (`T-BROWSER-RA-WIRING`).

**Maintainer-manual (no headless path — ADR 0015), once it is wired:**

1. **Stand the proxy up on a real host** — `docker compose up` in `deploy/` with
   `RA_USER_AGENT`/`RA_ALLOWED_ORIGINS` set (TLS via Caddy), and coordinate the
   exact `User-Agent` + casual-only intent with the RA team. Then set
   `<meta name="rustynes-ra-proxy-base">` in the page to `https://<DOMAIN>/ra`
   (the glue's `resolveProxyBase()` reads it). The
   service + config are code-complete (`deploy/README.md` §"Browser
   RetroAchievements"); only running it on a live host + the RA-team coordination
   remain. Since v3.4.0 the hosted Worker is the other way to stand it up
   (above); it is deployed, switched off until RetroAchievements answers.
2. **Live-browser verification with a real RA account** — build with
   `--features browser-cheevos`, build the side module and copy it into
   `dist/cheevos/` (`web/cheevos/README.md`, "Wiring it into the page"; this
   step said to add a `<script>` tag to `web/index.html`, which is not needed),
   log in through the deployed proxy,
   and confirm a casual unlock in a real browser. CI cannot do this (it needs a
   human, a live RA login, and the deployed proxy). This is the acceptance gate
   for flipping ADR 0015 to fully Implemented; native RA is unaffected. The
   copy-paste runbook is `deploy/README.md` §"Browser RA live-verify checklist".
