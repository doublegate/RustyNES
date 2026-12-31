# RustyNES hosted services

One Cloudflare Worker (since v3.4.0, `T-HOSTED-NETPLAY` and `T-RA-PROXY`; the
spectate relay v3.7.0, `T-NETPLAY-EDGE-SPECTATE`; challenges v3.8.0,
`T-GHOST-RACE`) that gives the RustyNES clients five things they cannot get
from a static page:

| Route | What it is | Source |
| --- | --- | --- |
| `GET /signal` (or `/`) | The netplay lobby: the reference signalling room protocol over a WebSocket, in one Durable Object with the hibernation API | `src/lobby.ts`, `src/protocol.ts` |
| `POST /turn-credentials` | Short-lived Cloudflare Realtime TURN credentials, behind the spend guards (GET is refused: see "Spend guards") | `src/turn.ts`, `src/budget.ts` |
| `POST /ra/dorequest.php` | The browser RetroAchievements proxy (ADR 0015): an allowlisted forward with RustyNES's User-Agent, behind its own abuse guards | `src/ra.ts`, `src/budget.ts` |
| `GET /spectate/<match>` | The edge spectate relay (v3.7.0): one Durable Object per match fans out the match's confirmed inputs to its viewers, inputs only ([Spectate relay](#spectate-relay-v370)) | `src/spectate.ts` |
| `/challenge/...` | Same-seed races and the daily challenge (v3.8.0): seeds, shared races and unverified result boards ([Challenges](#challenges-v380)) | `src/challenge.ts`, `src/budget.ts` |
| `GET /healthz` | Liveness | `src/index.ts` |

**The service is public.** It runs at a `*.workers.dev` address that anyone on
the Internet can reach, not only RustyNES. Every limit below exists because of
that, and `PRIVACY.md` at the repository root says so to users.

## Contents

- [Design notes](#design-notes)
- [Spend guards](#spend-guards)
- [Local development and tests](#local-development-and-tests)
- [Deploy runbook](#deploy-runbook)
- [Verifying the live gates](#verifying-the-live-gates)
- [Rollback and the kill switches](#rollback-and-the-kill-switches)
- [Spectate relay (v3.7.0)](#spectate-relay-v370)
- [Challenges (v3.8.0)](#challenges-v380)

## Design notes

**The room protocol is ported, byte for byte.** `src/protocol.ts` is a port of
`crates/rustynes-netplay/src/signaling.rs` (RustyNES's own code), including the
reference parser's leniencies, so a client that works against
`examples/signaling_server.rs` works unchanged here. That is checked, not
asserted: `crates/rustynes-netplay/tests/hosted_signaling_vectors.rs` records
the reference's exact outbound frames for 12 scenarios (72 steps) into
`test/vectors/signaling-vectors.json` and fails if the Rust code stops
producing them; `test/conformance.test.ts` replays the same file against the
TypeScript relay, then end to end over real WebSockets into the Durable
Object, then again with the object evicted (its sockets hibernated) before
every sending step. Re-record after an intentional protocol change with
`RUSTYNES_SIGNALING_VECTORS_BLESS=1 cargo test -p rustynes-netplay --test hosted_signaling_vectors`.

**One lobby object, not one per room.** A client opens one socket to a fixed
URL and names a room only afterwards, and `list-rooms` / `quick-match` span
every room, so routing a socket to a per-room object would need a different
protocol. Signalling is a few small frames per session, far below one object's
throughput, and hibernated sockets cost no duration. `src/lobby.ts` explains
the alternative if that ever changes.

**Boundary rules the reference server does not have** (a public service needs
them; a well-formed client never meets them): frames over 16 KiB refused; room
codes `[A-Za-z0-9_-]{1,32}`; ROM hashes empty or up to 64 hex digits; a message
token bucket per socket; per-IP socket cap, connection-attempt rate and
room-creation rate; a global socket cap; browsers from any origin other than
the Pages site (and localhost) refused. A refusal is the reference's own shape:
an `error` frame, then the socket is closed.

**Whom a limit counts (v3.8.0).** "Per address" means per IPv4 address or per
IPv6 **/64**, everywhere: `networkOf` in `src/limits.ts` normalises before the key
is made, and an IPv4-mapped IPv6 address is its IPv4 one. Until #779 (after v3.7.6)
the key was the full address, so an IPv6 customer, who is given at least 2^64 of them, had no
per-address limit at all and could spend a daily cap alone. IPv4 callers keep the
keys and limits they had. Many people behind one /64 share its limits, as people
behind one IPv4 address already do.

One customer is often given a whole **/48**, which holds 65,536 /64s. The challenge
service limits it, and so do the older services since v3.8.0:

| Var | Value | What one /48 may use | Refusal |
| --- | --- | --- | --- |
| `LOBBY_MAX_CONNECTIONS_PER_V6_NET` | 128 | Lobby sockets, of 2,000 | 429 `too many connections from this network` |
| `SPECTATE_MAX_VIEWERS_PER_V6_NET` | 50 | Viewers of one match, of 200 | 429 `too many viewers from this network` |
| `V6_NET_DAILY_PERCENT` | 25 | The share of each daily cap: 125 of 500 TURN credentials, 125 of 500 new spectated matches, 12,500 of 50,000 RetroAchievements calls | 429 `rate-limited`, with a `Retry-After` that runs to 00:00 UTC |

A plain `0` switches one off. A missing or malformed value keeps the limit at the
number above, so a typo never removes it.

**If a provider shares one /48 between many customers**, they share these limits.
Some mobile carriers give each phone only a /64. It would show as players on one
carrier, over IPv6 only, who are refused while others are not:

- the lobby or a match refuses the connection with the text in the table (`... from
  this network`; the per-address limit says `... from this address`);
- TURN credentials are refused with `rate-limited` and a `Retry-After` that runs to
  00:00 UTC; the hourly limit never asks for more than 3,600 seconds. The counter is the key
  `net:<day>:day:<hash>` in the `global` instance of `Budget` (`net:<day>:sp-day:` in
  `budget` for matches, `net:<day>:ra-day:` in `ra`).

Set the one variable concerned to a larger number, or to `0`, in the dashboard
(**Workers & Pages > rustynes-hosted > Settings > Variables and Secrets**), and in
`wrangler.jsonc` so the next deploy keeps it. It applies to the next connection; the
/64 limits stay.

**Counting under concurrency (v3.8.0).** Only storage operations hold a Durable
Object's input gate shut, so a limit holds under concurrent requests only if nothing
else is awaited between reading its count and writing it. `Budget.admit` derives
every key before its first read; the lobby and the spectate relay compute theirs
before they count sockets, and then count and accept without any other await. The
tests send many requests at once with every digest slowed (`slowDigests`) and expect
exactly the limit.

**Privacy by construction.** The Worker never stores an IP address: the Durable
Objects keep a salted SHA-256 key (`src/limits.ts`) and only for as long as a
limit needs it. Nothing logs a request body, and Workers Logs are off in
`wrangler.jsonc`. RetroAchievements passwords and tokens pass through
`src/ra.ts` and are never stored or logged (a test spies on every console
method to prove it).

## Spend guards

Cloudflare bills Realtime TURN egress past the free monthly allowance to the
account that owns the TURN key, i.e. the maintainer's. Each guard is a var in
`wrangler.jsonc` and is pinned by a test in `test/turn.test.ts` (the
RetroAchievements rows in `test/ra.test.ts`).

| Guard | Var (deployed value) | Behaviour | Test |
| --- | --- | --- | --- |
| Per-IP rate limit | `TURN_PER_IP_PER_HOUR` (6) | 429 `rate-limited` with `Retry-After`; the window is in Durable Object storage, so it survives eviction | `limits one IP with 429 and Retry-After`, `keeps per-IP windows across an eviction` |
| Daily global cap | `TURN_DAILY_CAP` (500) | 503 `daily-cap` with `Retry-After` until 00:00 UTC; failed upstream mints are refunded | `caps credentials per UTC day across all callers, and resets the next day`, the eleven `... is a 502 and does not spend the budget` tests (which also assert no revocation was scheduled) |
| Short TTL, revocation at the TTL | `TURN_TTL_SECONDS` (10800, clamped 600-86400) | Credentials are asked to expire after 3 h, and the budget object asks Cloudflare to revoke each one when its TTL ends. Neither stops Cloudflare relaying for the credential, but both stop it being billed (measured 2026-10-21, `T-HOSTED-TURN-EXPIRY`) | `returns short-lived ICE servers and passes the TTL upstream`, `clamps the configured TTL`, the `revocation` tests |
| Kill switch | `TURN_ENABLED` (`"true"`; it was `"false"` in v3.4.1 and v3.4.2: "TURN is on again" below) | Anything else: 503 `turn-disabled`, no upstream call | `the kill switch refuses without calling upstream` |
| POST only | (none) | A GET is 405 before the budget is consulted, so another page cannot spend the cap through its visitors' browsers | `a GET with no Origin, as an <img> on another page sends it, is refused and spends nothing` |
| RA per-IP rate limit | `RA_PER_IP_PER_HOUR` (240) | 429 with `Retry-After`; in Durable Object storage (the `ra` instance) | `limits one address per hour with 429 and Retry-After` |
| RA login rate limit | `RA_LOGINS_PER_IP_PER_HOUR` (10) | `login2` calls only; 429 with `Retry-After` | `limits logins per address more tightly than other calls` |
| RA daily global cap | `RA_DAILY_CAP` (50000) | 503 with `Retry-After` until 00:00 UTC | `caps forwarded calls per UTC day across all addresses` |
| RA kill switch | `RA_ENABLED` (`"false"` until RetroAchievements answers the integration request) | Anything else: 503, no upstream call | `the kill switch refuses` |
| Room-creation rate (lobby) | `LOBBY_ROOMS_PER_IP_PER_MINUTE` (10) | `error` `rate limited`, then close | `test/lobby.test.ts`: `limits room creation per IP` |

**Why 3 hours.** A TURN allocation is kept alive by Refresh requests that
authenticate with the same credential; once it expires the next Refresh is
refused and the allocation lapses (RFC 8656 section 7, 10-minute default
lifetime). Neither RustyNES client re-fetches credentials mid-session, so the
TTL must outlive the session, as Cloudflare's own guidance says. Three hours
covers a long sitting with one game and is the shortest value that does; a
longer session drops its relay and reconnects through the lobby, which mints
fresh credentials. Shorter is better because the TTL is how long a leaked
credential stays usable. `src/turn.ts` has the full argument.

**Revocation at the TTL: it ends billing, not relaying (measured 2026-10-21).**
Cloudflare does not refuse a credential once the TTL it was minted with has
passed: on 2026-10-19 a 3-hour credential still obtained a relay 2 h 38 min
after its expiry, and 600 s ones minutes after theirs, although Cloudflare's
own page says an expired credential is disconnected. So the Worker asks
Cloudflare to revoke each credential when its TTL ends, through the revoke
endpoint, from the budget object's alarm. The revoke calls succeed, and the
revoked credentials are still accepted for new allocations too, so this does
NOT bound how long a credential works. It does bound what it costs: the
stricter test of 2026-10-21 ("TURN is on again" below) found no billed usage
at all for an expired or revoked credential's traffic. The retry policy: success is a 2xx, and a 404 is
taken as done (logged); a missing key, 401 or 403 is logged as an error and
retried hourly without counting as an attempt; any other failure is retried
with a delay starting at 5 minutes and doubling to an hour; an entry is
dropped, with an error log, only 48 hours past the credential's expiry.
`src/budget.ts`, "Revoking credentials when their TTL ends", has the details.

**Why POST only.** A request without `Origin` is served, because that is how
the native apps look. But a browser also omits `Origin` on a GET it sends
without CORS, such as an `<img src>` on any page, so a minting GET would let a
third-party page spend one credential of the shared daily cap per visitor. A
browser always sends `Origin` on a POST (the Fetch standard), so with POST only
every browser request either carries the RustyNES site's origin or is refused
with a 403. `src/turn.ts` has the detail; both RustyNES clients send POST.

**Why the RetroAchievements proxy has guards too.** Its Origin check keeps
other web pages out, but a program can send any `Origin`, and every call it
pushes through goes to retroachievements.org under RustyNES's shared
User-Agent. Unmetered, that is a path for credential stuffing (`login2`) and a
way to get that identity banned for every browser user. The guards count only
requests that would be forwarded (a refused call type costs nothing). The
defaults leave room for the casual runtime, which makes about one call a
minute while a game runs; `src/budget.ts` has the reasoning.

**TURN is on again (v3.5.0).** `TURN_ENABLED` was `"false"` in v3.4.1 and
v3.4.2 (the maintainer's decision of 2026-10-19): Cloudflare kept creating
relay allocations for credentials that were expired, and for credentials the
Worker had revoked through Cloudflare's own API (the revoke calls returned
204), while refusing a made-up credential. The stricter test of 2026-10-21
(`T-HOSTED-TURN-EXPIRY` in `to-dos/ROADMAP.md`, with a throwaway TURN key: two
relay-only peers moving a checksummed payload, usage read per credential from
`callsTurnUsageAdaptiveGroups`) measured:

- An expired credential (19 s, 14 min 46 s and 25 min past expiry) and a
  revoked one each relayed 5 MiB relay-to-relay with matching checksums, and
  each held a connection for 15 min (924 s, 28 of 28 pings delivered), past
  the 10-minute allocation lifetime, so refreshes succeed too.
- **Neither has a usage row at all**: Cloudflare does not bill an expired or
  revoked credential's traffic.
- A controlled re-run on a fresh key in a fresh browser profile ruled out the
  dead traffic being billed to another credential: an expired credential's
  5 MiB transfer and 6-minute hold (11 of 11 pings) and a valid credential
  never used both have no usage row, while a valid positive control on the
  same key shows 12,233,180 B egress.
- Deleting the TURN key never stops its credentials relaying (seen 5 s, 67 s
  and 8 min after deletion) and stops billing only within minutes: the runs
  5 s and 67 s after deletion, by a credential still within its TTL, were
  billed (15,976,704 B), the run 8 min after has no usage row. It is a slow
  billing stop, not a kill switch.

So the account's exposure is credentials within their TTL: at most
`TURN_DAILY_CAP` a day, `TURN_PER_IP_PER_HOUR` per address, each billed for
at most `TURN_TTL_SECONDS` before the Worker's revocation ends its billing.
That is what the guards above were sized for, and the maintainer switched TURN
back on (2026-10-20). Relaying past the TTL is Cloudflare's cost, not ours,
and nothing here relies on it continuing to be unbilled; telling Cloudflare
about it is still open.

**What the guards do not bound.** They bound how many credentials exist and
how long each is billed, not how many bytes one carries within its TTL, nor
how long it keeps relaying: neither its expiry nor its revocation stops
Cloudflare accepting it, only billing it (above). That is why the budget alert
below is a deploy prerequisite, not an option.

**What counts as an upstream failure.** Besides an HTTP error, a timeout or a
non-JSON body, `sanitizeIceServers` turns an answer with no usable TURN entry
into a 502 `turn-upstream` with the admission refunded: a `turn:` / `turns:`
entry whose `username` or `credential` is missing or the empty string is
dropped, and so is a STUN-only answer, which gives a client nothing its own
STUN default does not (v3.5.0, `T-HOSTED-TURN-SANITIZE`; an empty field used to
be returned as a usable credential). Tests: `refuses a turn:/turns: entry with
an empty username or credential, field by field` and the empty-field and
STUN-only `... is a 502` cases.

**What clients do when refused.** Every refusal is JSON
`{"error": code, "message": text}`. The Rust parser
(`crates/rustynes-netplay/src/hosted.rs`) turns it into
`HostedIceError::Refused`; the browser and the mobile apps then continue with
STUN only (a direct, hole-punched connection), and the browser shows the
message.

## Local development and tests

```bash
cd services/hosted
npm ci              # the exact tree in package-lock.json (all versions pinned)
npm run typecheck   # tsc --noEmit
npm test            # vitest in workerd, no network
npm run dev         # wrangler dev on http://localhost:8787 (local only)
```

`npm run dev` needs no Cloudflare login. Without secrets `/turn-credentials`
answers 503 `turn-not-configured`, which is the honest local result; to try
the mint locally, put the two secrets in `services/hosted/.dev.vars` (listed in
the repository `.gitignore`; never commit it). Point the web build at
the local service by setting `hosted_base_url = "http://localhost:8787"` in the
`[netplay]` config table, or `RUSTYNES_HOSTED_BASE=http://localhost:8787` when
building.

With `npm run dev -- --port 8799` running, the production Rust signalling
client can be checked against the Worker directly (a full join, peer-joined,
public-addr in both directions, peer-left):

```bash
RUSTYNES_HOSTED_LOBBY_URL=ws://127.0.0.1:8799/signal \
  cargo test -p rustynes-netplay --test hosted_lobby_live -- --ignored
```

After a deploy the same test takes `wss://<hosted base>/signal`.

The tests use Cloudflare's Vitest plugin against `wrangler.jsonc`, so the
bindings, Durable Objects and storage are the real runtime's. Only outbound
`fetch` (Cloudflare's TURN API, retroachievements.org) is mocked. CI runs the
same commands (`.github/workflows/hosted.yml`).

## Deploy runbook

Run by the maintainer, on the maintainer's Cloudflare account, from
`services/hosted/`. Nothing in this repository deploys automatically.

### 0. Before the first deploy: a budget alert

Do this first, so that a surprise is an email and not an invoice.

1. **What is billed.** Read on 2026-10-16:
   [Realtime pricing](https://developers.cloudflare.com/realtime/sfu/platform/pricing/)
   (page last updated 2026-09-22) and the
   [TURN FAQ](https://developers.cloudflare.com/realtime/turn/faq/). Realtime
   TURN costs **$0.05 per GB of egress** (data sent from Cloudflare to the TURN
   client, TURN overhead included). The **first 1,000 GB each month are free,
   shared with the Realtime SFU** (one allowance, not one each). Ingress is free,
   and Cloudflare's STUN is free and unlimited. The Worker and Durable Objects
   have their own pricing: on the Workers Free plan, exceeding a free daily
   limit makes further requests fail rather than bill; on Workers Paid, usage
   past the included amounts is billed
   ([Durable Objects pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/)).
   The plan's inference (`to-dos/archive/plans/v3.0-v3.6/v3.4.0-plan.md` row 1) is about 22 MB
   per player-hour, so 1,000 GB is roughly 45,000 relayed player-hours a month;
   only sessions that cannot connect directly use TURN at all.
2. **Set the alert.** In the dashboard: **Manage Account > Billing > Billable
   Usage > Set Budget Alert**, enter a dollar threshold (for example $1, so the
   first cent past the free tier is visible), **Create**. The same alert is
   under **Notifications > Add > Budget Alert**
   ([Budget alerts](https://developers.cloudflare.com/billing/manage/budget-alerts/),
   [changelog 2026-04-13](https://developers.cloudflare.com/changelog/post/2026-04-13-billable-usage-dashboard-and-budget-alerts/)).
   Know its limits: it is informational (it caps nothing), and usage is
   processed once a day, so it fires the day after the threshold is crossed.
   Pay-as-you-go accounts got a default $10 alert in mid-2026
   ([changelog 2026-06-15](https://developers.cloudflare.com/changelog/post/2026-06-15-budget-alerts-default-on/));
   check it exists and lower it.
3. **Know the backstop.** If spend runs away, the kill switch
   (`TURN_ENABLED`, below) stops new credentials within one deploy of a var;
   credentials already issued are not stopped by it. The Worker asks Cloudflare
   to revoke each one at the end of its TTL, and one can be revoked earlier
   through the TURN API's revoke endpoint. **Neither expiry nor revocation
   stops Cloudflare relaying for an issued credential, but both stop it being
   billed** (measured 2026-10-21, "TURN is on again" above), so for a leaked
   credential the stop is revoking it. Deleting the TURN key stops billing
   only within minutes (runs 5 s and 67 s after deletion were billed, one 8
   min after was not) and never stops relaying, so revocation is the quicker
   stop. The budget alert remains the backstop for everything else.

### 1. Log in and install

```bash
cd services/hosted
npm ci
npx wrangler login          # browser OAuth to the maintainer's account
npx wrangler whoami         # confirm the account before anything else
```

### 2. Create the TURN key

Dashboard: open the Realtime section
(<https://dash.cloudflare.com/?to=/:account/calls>, the link Cloudflare's
[Generate Credentials](https://developers.cloudflare.com/realtime/turn/generate-credentials/)
page gives), go to TURN, and create a key named `rustynes-hosted`. Cloudflare
shows the key's **Turn Token ID** and **API Token**; copy both straight into
the next step. (API alternative: the
[create TURN key](https://developers.cloudflare.com/api/resources/calls/subresources/turn/methods/create/)
endpoint.) A TURN key is a long-term secret: it stays in Worker secrets and is
never given to a client; clients only ever see the 3-hour credentials minted
from it.

### 3. Set the secrets

```bash
npx wrangler secret put TURN_KEY_ID          # paste the Turn Token ID
npx wrangler secret put TURN_KEY_API_TOKEN   # paste the API Token
```

On the first run the Worker does not exist yet; `wrangler secret put` offers to
create it, which is expected.

### 4. Review the vars, then deploy

Check `wrangler.jsonc` `vars` (origins, the spend guards, `RA_USER_AGENT`,
which must name the release being shipped), then:

```bash
npx wrangler deploy
```

The service is then at **`https://rustynes-hosted.<account-subdomain>.workers.dev`**,
where `<account-subdomain>` is the account's workers.dev subdomain (Workers &
Pages > Overview shows it). That URL is the **hosted base**.

### 5. Point the clients at it

- **Web build:** add the RA proxy base to `crates/rustynes-frontend/web/index.html`
  as `<meta name="rustynes-ra-proxy-base" content="https://rustynes-hosted.<sub>.workers.dev/ra">`
  (read by `web/cheevos/ra_glue.js`; only when the `browser-cheevos` build is
  shipped), and build the Pages site with
  `RUSTYNES_HOSTED_BASE=https://rustynes-hosted.<sub>.workers.dev` in the
  `trunk build` environment (`web.yml`), which makes the browser lobby default
  to the hosted lobby and fetch TURN credentials.
- **Android / iOS:** build the bridge with the same `RUSTYNES_HOSTED_BASE`.
  An empty signaling URL in Settings then means the hosted lobby, and a missing
  TURN trio means "ask the hosted service". A user's own URLs always win.
- The F-Droid build is made by F-Droid from source without that variable, so
  it never contacts the hosted lobby (`docs/android.md`, F-Droid
  anti-features).

## Verifying the live gates

The plan's gates for rows 1-3, in the order to run them. None can run in CI:
each needs the deployed service, real browsers or devices, or a real account.

1. **Smoke:** `curl https://rustynes-hosted.<sub>.workers.dev/healthz` prints
   `ok`; the `hosted_lobby_live` test above passes against
   `wss://rustynes-hosted.<sub>.workers.dev/signal`; `curl -i -X POST .../turn-credentials` returns 200 with `iceServers`, `ttl`
   10800 and an `expiresAt` three hours ahead; repeat it seven times from one
   address and the seventh is a 429; `curl -i .../turn-credentials` (a GET)
   is a 405.
2. **Two browsers through the hosted lobby (row 1):** open the Pages build in
   two browsers (two machines, or two profiles), load the same ROM, join the
   same room code. Both reach `InGame`; the frames stay in sync.
3. **A relayed session across two NATs (row 1):** two devices on networks that
   cannot hole-punch (two mobile carriers behind CGNAT usually qualify; or
   block UDP between them with a firewall). The session connects, and the
   relay is in use: `chrome://webrtc-internals` shows the selected candidate
   pair of type `relay`, and the native apps' netplay status reports
   `relayed`. Cloudflare's TURN analytics show the egress.
4. **Credentials expire (row 1):** take the `username`/`credential` from step 1
   and, more than 3 h later (plus a minute for the revocation alarm), try them
   in an ICE test page (for example the WebRTC samples' "Trickle ICE" page).
   **Expect a `relay` candidate anyway**: Cloudflare relays for expired and
   revoked credentials (found in v3.4.1, and again on 2026-10-21), so the
   candidate is not the check. To check it faster, deploy with
   `TURN_TTL_SECONDS` 600, mint one credential, redeploy the normal value, and
   test 11 minutes later. What the step verifies is billing:
   `callsTurnUsageAdaptiveGroups` grouped by `customIdentifier` or username
   shows no egress for the credential after its expiry or revocation
   (`T-HOSTED-TURN-EXPIRY`).
5. **Spend guards live:** set `TURN_ENABLED` to `false` in the dashboard (it
   deploys a new version of the same code); `/turn-credentials` answers 503
   `turn-disabled` and a browser session still connects directly. Set it back.
6. **RetroAchievements (row 2, RA-02):** the maintainer logs in from the
   Pages build with their own account and earns a casual unlock; the unlock
   appears on retroachievements.org. A hardcore request is refused by the proxy
   by design.
7. **The first month's traffic (row 1):** after 30 days, read the TURN egress
   (dashboard Realtime > TURN analytics, or the GraphQL Analytics API's
   `callsTurnUsageAdaptiveGroups` dataset, `sum { egressBytes }`, documented in
   [Replacing existing TURN](https://developers.cloudflare.com/realtime/turn/replacing-existing/))
   and the Billable Usage page, and record the measured bytes per relayed
   player-hour against the plan's 22 MB inference, in the v3.4.x release notes
   or `docs/netplay-webrtc.md` section 3.5. No usage forecast exists, so this
   is the first real number.

## Rollback and the kill switches

- **Stop TURN spend now:** dashboard **Workers & Pages > rustynes-hosted >
  Settings > Variables and Secrets**, set `TURN_ENABLED` to `false`, save
  (or edit `wrangler.jsonc` and `npx wrangler deploy`). Clients fall back to
  STUN only. Credentials already issued are not stopped by it: revoke them
  (each one's billing stops; the Worker does this at the TTL). Deleting the
  TURN key never stops them relaying and stops their billing only within
  minutes (measured 2026-10-21: billed 5 s and 67 s after deletion, not 8 min
  after).
- **Stop the RA proxy:** the same, with `RA_ENABLED` set to `false`.
- **Prefer a switch to a rollback.** Turn off the one service that misbehaves
  (`CHALLENGE_ENABLED`, `TURN_ENABLED`, `RA_ENABLED`) or set one /48 limit to `0`
  ("Whom a limit counts"). Roll back only in an emergency: the versions before
  deployment `f6f0f999` (2026-12-20) do not know the per-/48 day counts, so they
  never delete them, and `PRIVACY.md` promises they are gone within an hour after the
  day ends ("Rolling it back" under Challenges). After such a rollback, deploy the
  current version again soon.
- **Roll back a bad deploy:** `npx wrangler deployments list`, then
  `npx wrangler rollback <version-id>` (or the dashboard's Deployments tab).
  The Durable Objects keep their storage across versions. Cloudflare refuses a
  rollback past a deploy that created a Durable Object class
  ([Rollbacks, "Bindings"](https://developers.cloudflare.com/workers/versions-and-deployments/rollbacks/#bindings),
  read 2026-12-18), so the earliest version that can be returned to is the first
  one with migration `v2` (v3.7.0). Going back further means deploying fixed or
  older code forward, with the migrations and classes kept.
- **Take the whole service down:** `npx wrangler delete`. Clients built with a
  hosted base then fail to reach the lobby with a clear error, and users can
  enter their own signalling URL; nothing else in RustyNES depends on it.

## Spectate relay (v3.7.0)

`T-NETPLAY-EDGE-SPECTATE`, `src/spectate.ts`; the client side is
`crates/rustynes-netplay/src/edge.rs` (the viewer and the publisher) and
`edge_client.rs` (the WebSocket). The maintainer decided on 2026-11-08 to
deploy it live after the v3.7.0 merge and to re-run the live gates below.

### What it does

A player (the host) publishes its match to
`wss://<hosted base>/spectate/<match>?role=publish&key=<32-64 hex>`; any
number of viewers connect to `.../spectate/<match>?role=view`. The relay is
one Durable Object per match (`getByName("match:<id>")`), holding every
socket with the hibernation API.

- **Inputs only.** It carries two netplay wire frames (protocol 10): the
  match identity (`Sync`, tag 2, 89 bytes, magic `"RN10"`), and
  `ConfirmedInputs` (tag 10), every player's confirmed input for up to 64
  consecutive frames. A batch is appended to the match's log only if it
  continues it (no gap; an overlap that extends the log is fine, and only its
  new frames are stored and forwarded). A batch the relay must drop for the
  message rate or a gap closes the publisher (1008, with the reason): the
  publisher never resends, so every later batch would be a gap, and the
  netplay panel shows the reason instead of a silent stall. Anything
  else from the publisher is dropped and counted, never forwarded: a state
  checkpoint (tag 11), a checksum, a per-player input, a text frame, a frame
  over 512 bytes, a second identity. Viewers send nothing (`ping` is answered
  by the runtime without waking the object).
- **Joining mid-session.** A new viewer receives the identity and the whole
  log from frame 0, then the live feed, and catches up by running it locally:
  two to four bytes a frame on the relay, the CPU on the viewer.
- **Who publishes.** The first publisher of a match id claims it with its
  key; the object stores only the key's SHA-256. A reconnecting host presents
  the same key; any other key is refused (403), and a second simultaneous
  publisher too (409). The desktop keeps its key in
  `[netplay] edge_publish_key` (minted on the first publish), so a host that
  restarts inside the idle window can re-host its own match id, and the
  netplay panel shows a 403 or 409 in words. The claim is checked again after
  the admission RPC (an RPC to another object lets other requests in), so two
  first publishers racing for one id cannot both own it (vitest "two first
  publishers racing for a new match"). The desktop opens one publish
  connection per hosted session, from frame 0, and never reconnects one, so a
  new connection from the owner is a new match: the relay drops the previous
  identity and log and closes that match's viewers with "the match restarted".
- **Who watches.** Viewers present no key: anyone with the match id can
  watch. The desktop mints a fresh random 128-bit id (32 hex digits, the
  longest `MATCH_ID` allows) for each hosted session when none is typed, and
  does not store it (since v3.7.1), so a viewer given one match's id cannot
  follow the host to the next. It warns when a typed id is shorter than 22
  characters.
- **Storage.** The log is one storage row per published message (the native
  publisher sends 8-frame batches, `EdgePublisher::BATCH_FRAMES`, 7.5 a second
  at 60 Hz against the 30 a second the bucket admits), so an eviction loses
  nothing. A match with no publisher for `SPECTATE_IDLE_SECONDS`, counted from
  when the publisher left (v3.8.3; it was from its last input), is forgotten
  by its alarm: log, key hash and identity, leaving nothing stored. The
  address salt is written only once the object accepts a connection, so a
  viewer naming an id nobody claimed (a 404) stores nothing at all.

### Limits and cost

| Var | Default | What it bounds |
| --- | --- | --- |
| `SPECTATE_ENABLED` | `true` | the kill switch: anything else refuses every `/spectate` request at the Worker, before a Durable Object is reached (and the object refuses too) |
| `SPECTATE_MAX_VIEWERS` | 200 | viewers per match |
| `SPECTATE_MAX_VIEWERS_PER_IP` | 8 | viewers per client address per match |
| `SPECTATE_CONNECTS_PER_IP_PER_MINUTE` | 30 | connection attempts per address per match (in memory) |
| `SPECTATE_MATCHES_PER_IP_PER_HOUR` | 6 | NEW matches one address may claim (Budget object, swept like the TURN windows) |
| `SPECTATE_DAILY_MATCHES` | 500 | NEW matches per UTC day, all callers |
| `SPECTATE_MAX_FRAMES` | 216,000 | the longest log relayed (one hour at 60 Hz); past it the publisher is closed (1008) |
| `SPECTATE_IDLE_SECONDS` | 3,600 | how long a match without a publisher is kept |

The publisher also has a message token bucket (60 burst, 30 a second).

**What it costs** (Cloudflare's published Durable Objects pricing, read
2026-11-08 through the Cloudflare documentation): a WebSocket connection is
one request; incoming WebSocket messages are billed at 20 to 1; outgoing
messages (the fan-out to viewers) and the `ping` auto-response are free; with
the hibernation API, duration is billed only while a handler runs. A match
whose publisher sends one message a frame is about 216,000 incoming messages
an hour, 10,800 billed requests, with the 1 million monthly requests included
on the Workers Paid plan and $0.15 per million beyond; storage writes are one
row per message. Viewers cost their connection request and nothing per frame.
Read the Billable Usage page after the first week of real use and record it in
the release notes.

### Deploy

The class is new, so the deploy carries migration `v2`
(`new_sqlite_classes: ["Spectate"]`, in `wrangler.jsonc`). Then:

```bash
cd services/hosted
npm ci && npm run check
npx wrangler deploy
```

No secret is involved. `SPECTATE_ENABLED` is `true` in `wrangler.jsonc`; to
deploy it dark, set it to `false` first and switch it on in the dashboard.

### Live gates

Run in this order after the deploy (`<base>` is the hosted base):

1. **Health:** `curl https://<base>/healthz` prints `ok`, and
   `curl -i https://<base>/spectate/x` is a 426 (no upgrade), and
   `curl -i https://<base>/spectate/bad%20id` a 400.
2. **A mid-session join against the live endpoint:**

   ```bash
   RUSTYNES_SPECTATE_BASE=https://<base> \
     cargo test -p rustynes-netplay --test edge_live -- --ignored
   ```

   Two players run in the test process; the host publishes through the live
   relay; a viewer connects after 300 confirmed frames, receives the log from
   frame 0, and must match the players' confirmed digest for 300 frames.
   Expect about 15 to 30 s.
3. **Inputs only, live:** the vitest suite's `forwards inputs only` case is
   the proof; live, check that a viewer of the test's match received only
   frames whose first byte is 2 or 10 (the test asserts every frame decodes).
4. **The kill switch:** set `SPECTATE_ENABLED` to `false` in the dashboard
   (Workers & Pages > rustynes-hosted > Settings > Variables and Secrets);
   `curl -i -H 'Upgrade: websocket' https://<base>/spectate/x?role=view`
   answers 503 `disabled`, and step 2 fails at its first connect. Set it back
   to `true` and re-run step 2.

### Rollback

Set `SPECTATE_ENABLED` to `false` (immediate, no code change). `npx wrangler
rollback` cannot return to a version before `v2`, because that deploy created the
`Spectate` class ("Rollback and the kill switches" above).

## Challenges (v3.8.0)

`T-GHOST-RACE`, `src/challenge.ts`; the client is
`crates/rustynes-netplay/src/challenge.rs` and
`crates/rustynes-frontend/src/race/online.rs`. The user documentation is
`docs/ghost-racing.md`, the design ADR 0053.

| Route | Answer |
| --- | --- |
| `GET /challenge/daily` | `{"id":"d-YYYYMMDD","seed","closesAt"}`: one seed per UTC day for everyone, drawn when it is first asked for |
| `POST /challenge/races` | Body `{"rom","epoch","goal","limit","machine"}`; answers the new race as the next line does |
| `GET /challenge/races/<id>` | `{"id":"r-XXXXXXXX","seed","rom","epoch","goal","limit","closesAt"}`, and `"machine"` when the race was made with one |
| `GET /challenge/results?id&rom&epoch&goal&limit` | `{"verified":false,"seed","closesAt","results":[{"id","name","frames"}]}`, fastest first |
| `POST /challenge/results?...&name&frames` | Body: the `.rnm`. Answers the result's id |
| `GET /challenge/movies/<id>` | That result's `.rnm`, as a download |

**The machine** (v3.8.3) is 32 hex digits, a fingerprint of the region, board and stock
options that the maker's copy of the game gives, which its ROM hash leaves out. It is part
of a board's rules like the others: a race made with one has no board without it, and the
daily challenge has one for each. It may be left out, as every version before v3.8.3 does, and
then everything is as it was; the races stored before get a column that is empty. The
service compares it and cannot check it.

**It does not verify runs.** It has no ROM. It checks the `.rnm` header (ROM,
epoch, frame count, a power-on start) and the length, and says `"verified": false`
on every board. A run that declares Game Genie codes, a CPU overclock or extra
scanlines is answered 400 `not-stock` (v3.8.2): a race is run on the stock console.
That reads what the run says of itself, so a file edited to hide its help still gets a
place, until somebody replays it and it does not reach the goal. The client replays a run on the player's own ROM before it calls
it checked.

**Nothing is authenticated**, so a display name can be anyone's and a listed time
can be invented. Claiming one therefore takes as little as possible from anyone else:

- One source (an IPv4 address, or an IPv6 /48) holds at most 3 of a board's 50
  places. A better run replaces its own slowest.
- On a full board, a sender that already has a place can only replace its own slowest
  run, with a faster one. For a sender with none, the source with the most places
  gives up its slowest run. Only when every source has one place does the new run
  compete on time, against the slowest.
- So a run takes at most one place from others, only for a sender that had none, and
  however large it is. No source loses its only place so that another can hold more
  than one. A property test checks this over 1,600 random submissions.
- A result named in `CHALLENGE_HIDDEN` is deleted, so its place and bytes are free.

Who holds a place is a hash of the network made with a random salt of that one
challenge. It is in a table of its own (`holders`), is returned by no route, cannot
be matched to another challenge or to the keys of the other limits, and is deleted
with the salt within an hour of the board closing.

Places for runs "checked by another client" were considered and left out. A report
that a run checks out is as unauthenticated as the run, so anyone with a second
address could vouch for their own.

### Challenge limits

| Var or constant | Deployed | What it bounds | Test in `test/challenge.test.ts` |
| --- | --- | --- | --- |
| `CHALLENGE_ENABLED` | `true` (v3.8.0; `false` in the first deploy, `f6f0f999`) | The kill switch. Only `true` turns challenges on; with any other value every route answers 503 `disabled`, before a Durable Object is reached. An allowed `OPTIONS` preflight still answers 204 | `the kill switch refuses every route and method ...` |
| `CHALLENGE_RESULTS_PER_IP_PER_HOUR` | 10 | Runs one address may send | `limits runs per address per hour ...` |
| `CHALLENGE_RESULTS_PER_NET_PER_DAY` | 60 | Runs one source may send per UTC day | `limits one wider network per day ...` |
| `CHALLENGE_KIB_PER_NET_PER_DAY` | 1,024 | KiB of runs one source may send per UTC day | the same |
| `PLACES_PER_SOURCE` | 3 | Places one source holds on a board | `one source cannot fill a board ...` |
| `CHALLENGE_DAILY_RESULTS` | 1,000 | Runs sent per UTC day, all callers | `caps runs per UTC day ...` |
| `CHALLENGE_RACES_PER_IP_PER_HOUR` | 5 | New races per address | `limits new races ...` |
| `CHALLENGE_RACES_PER_NET_PER_DAY` | 20 | New races per source per UTC day | `limits one wider network per day ...` |
| `CHALLENGE_DAILY_RACES` | 200 | New races per UTC day, all callers | the same |
| `CHALLENGE_READS_PER_IP_PER_MINUTE` | 60 | Requests per address (in memory) | `limits reads per address ...` |
| `CHALLENGE_READS_PER_V6_NET_PER_MINUTE` | 600 | The same for one IPv6 /48 | `limits the requests of one IPv6 /48 ...` |
| `CHALLENGE_MAX_STORED_MIB` | 256 | Runs stored in all; past it a run is refused | `caps the bytes stored in all` |
| `BOARD_BYTES` | 4 MiB | Runs stored per board; past it room is made as for a full board | `bounds the bytes of one board ...` |
| `CHALLENGE_HIDDEN` | empty | Result ids to delete, comma-separated: an offensive name, a false time | `removes a result the operator names ...` |
| `MAX_MOVIE` | 216,929 B | One run; the body is read only up to it, and must end exactly where its own lengths say (options 32 B to 4 KiB, input events at most 32 KiB) | `refuses an oversized run ...`, `refuses a body that is not a run ...` |
| `MOVIE_FORMAT` | 10 | The one movie format taken. An older one (v3.7.6 and before) is answered 400 `old-version`, "recorded by an older version of RustyNES": a challenge is played on the current version, and the other players could not check the run. **A release that raises `MOVIE_FORMAT_VERSION` must raise this and be deployed with it** | `says that a run in an older file format ...` |
| Options | stock | No Game Genie code, no CPU overclock, no extra scanlines. Their places in the options are those of `MOVIE_FORMAT` 10, and `test/vectors/declared.json`, written by RustyNES's own tests, holds them to it | `refuses a run that declares codes ...` |
| `MAX_RACE_BODY` | 1 KiB | A new race's JSON | `refuses a malformed race` |
| `MAX_LIMIT_FRAMES` | 36,000 | The longest run a board takes (ten minutes) | the same |
| `BOARD_SIZE` | 50 | Results kept per board; a slower run is refused before it is counted | `keeps the best of a board ...` |
| (constants) | 1 h grace, 7 days open, 7 days kept | The life of a daily board, a race, and everything after it closes | `takes yesterday's runs ...`, `deletes everything a week after ...` |

A goal is at most 256 printable ASCII characters without spaces; a name is 1-16 of
`A-Z a-z 0-9 _ -` and inner spaces, so it cannot carry markup, a control character
or a direction override. Every value reaches SQL as a bound parameter.

### What it costs

Cloudflare's published pricing, read 2026-12-18: on Workers Paid, SQLite storage
includes 5 GB-months and then costs $0.20 per GB-month, and 50 million rows written
a month are included. The 256 MiB cap and the daily caps (1,000 runs and 200 races,
each a handful of rows) stay far inside both. What the limits do not bound is the
number of *requests* a caller can make, refused ones included, which is billed like
any Worker and Durable Object request; the kill switch is the stop for that.

### Deploying it

**Live since 2026-12-30: v3.8.3**, version `0ec448f0-e7ce-473e-bb60-991b2602434a`, deployed from the release commit
`8e640e65`; `f2b96b7e-9d22-41b3-9baa-5365d379198a` (2026-12-26, #844) is what a rollback returns to. It adds the machine (above) and keeps
a spectated match for its whole time after the publisher has left. A client of v3.8.3 works with an
older service too: that ignores the machine and says none.

Before it, all 42 settings in the dashboard equalled `wrangler.jsonc`, but for `RA_USER_AGENT`, which
names the release (`RustyNES/3.8.1` there and `RustyNES/3.8.3` in the file). After it, steps 1 to 3 below passed, and so did `edge_live`, one viewer who watches
a match; a wrong spectate id was answered 400, `/spectate/x` 426 and a `GET` for TURN credentials 405.
**Not tried live:** a session relayed between two networks, credentials that expire, and the switches
(step 4).

There is no migration and no secret. The first deploy of the challenge service, for v3.8.0,
added the `/challenge` routes, the `CHALLENGE_*` vars, and, in the `Budget` class, the methods behind them; the data
is in a new instance of that class named `challenge`, created on first use.

It was first deployed switched off (`CHALLENGE_ENABLED` `"false"`, deployment
`f6f0f999`, 2026-12-20), and `wrangler.jsonc` sets it to `"true"` from v3.8.0, when
the service opens (maintainer, 2026-12-20). Deployed switched off, the lobby, TURN, spectate and RetroAchievements routes behave as before for every IPv4
caller. What changes:

- one IPv6 /48 may hold 128 lobby sockets and 50 viewers of a match, and spend a
  quarter of each daily cap ("Whom a limit counts" above);
- the hourly clean-up no longer deletes a new day's counts when it runs past
  midnight UTC;
- the RetroAchievements proxy stops reading an oversized body at its limit even when
  the body declares no length (it is itself switched off);
- `/challenge/...` answers 503 `disabled` where it answered 404.

Before it, compare the variables in the dashboard with `wrangler.jsonc`: `wrangler
deploy` replaces every one with the file's, so a limit or switch changed only in the
dashboard goes back. Secrets stay. Note the version that is live
(`npx wrangler deployments list`), which is what a rollback returns to.

```bash
cd services/hosted
npm ci && npm run check
npx wrangler deploy
```

Every open WebSocket is closed as the objects start again: a room that is still
gathering has to be joined anew, and a match being watched through the spectate relay
is interrupted. The game itself goes between the players, not through the Worker.

Then, in order:

1. `curl https://<base>/healthz` prints `ok`, and the lobby still answers
   (`hosted_lobby_live`, "Local development and tests" above).
2. `curl https://<base>/challenge/daily` answers with today's id and seed:
   `wrangler.jsonc` ships `CHALLENGE_ENABLED` as `"true"` since v3.8.0, and the
   deploy applies it. Ask twice: the same id and seed both times. To deploy with
   the service closed, set it to `"false"` in `wrangler.jsonc` before deploying;
   this step then answers 503 `disabled`.
3. The whole path, from creating a race to a checked result (it leaves one race
   with one result, "Live test", which expires by itself):

   ```bash
   RUSTYNES_CHALLENGE_BASE=https://<base> \
     cargo test -p rustynes-frontend --lib a_live_service -- --ignored
   ```

4. Set `CHALLENGE_ENABLED` to `false`: step 2 answers 503 again. Set it back.

### Rolling it back

In this order: switch the feature off first, and roll the whole Worker back only in
an emergency. A version from before v3.8.0 never deletes the IPv6 /48 day counts
(below); `f2b96b7e`, the version before the one that is live, does, and it knows the stored
challenge runs too.

- **Stop it now:** `CHALLENGE_ENABLED` to `false` in the dashboard. Clients show
  the message and carry on with local racing.
- **Lift one /48 limit:** its variable to `0` ("Whom a limit counts" above).
- **Undo the deploy, in an emergency only:** `npx wrangler rollback <version-id>`. It is allowed, because
  the deploy creates no Durable Object class. With a version from before v3.8.0, two things
  are then left in storage that the older code does not delete. One is the day's counts for each IPv6 /48
  (`net:<day>:...`, pseudonymous), which `PRIVACY.md` says are gone within an hour
  after the day ends. They go when v3.8.0 or later is deployed again, but
  each instance of `Budget` sweeps only once its own service is used: TURN for
  `global`, a new spectated match for `budget`, and the RetroAchievements proxy for
  `ra`. While `RA_ENABLED` is `"false"` nothing reaches `ra`: it then gains no counts,
  and any it had from before a rollback stay until one request passes with the switch
  on. So prefer the two switches above to a rollback.

  The other is what the challenge service stored, if it was ever switched on. While
  rolled back, stored runs are unreachable but are not deleted: the older code's alarm does not know about them.
  Nor does it keep their sweep going. If the service is not coming back, its runs
  still have to be deleted:
  1. deploy this version again with `CHALLENGE_ENABLED` at `"true"`, as
     `wrangler.jsonc` ships it (the service is open until step 3), because a
     request refused by the switch never reaches the store;
  2. request `/challenge/daily` until it answers 200. That starts the hourly sweep;
  3. set the switch back to `false`. The sweep goes on by itself;
  4. leave this version deployed for 15 days. A race stays open for 7 days and is
     kept for 7 more, and the last sweep may come an hour after that.
