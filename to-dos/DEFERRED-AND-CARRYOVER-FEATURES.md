# RustyNES — Deferred / Carryover / Incomplete Feature Catalogue

> **Purpose.** A single follow-up backlog that reconciles **every** deferred,
> carried-over, manual-verify, staged-but-inert, and not-yet-implemented feature
> surfaced across the whole RustyNES development history (v1.0.0 synthesis →
> v1.2.0 "Curator" → v1.3.0 "Bedrock" → v1.4.0 "Fidelity" → v1.5.0 "Lens" →
> v1.6.0 "Studio" → v1.7.0 "Forge" → v1.8.0 … v1.8.8 "Atlas" (the Android train)
> → the v1.9.0 iOS plan → v2.0.0 "Timebase" → the v2.0.x mobile-finalization
> train) against the **current code on `main`**. Items already shipped since they
> were written are excluded; everything below was verified still-outstanding.
>
> **Amended 2026-08-20 (review on #427).** That sentence describes the file as it
> was FIRST built and no longer describes the file. Resolved items are now
> **retained** and marked `[x]` with the evidence that closed them — a release, a
> commit, a file, a test — rather than being deleted. Two reasons, both learned
> here: a struck entry with its evidence is a closure a reader can *disagree
> with*, where a deleted one is unreviewable; and the same item was twice
> re-proposed after being silently dropped. So: `[ ]` is open, `[x]` is closed
> **and cited**, and absence means it was never catalogued rather than that it was
> finished.
>
> **Re-targeted 2026-10-07 for the v3.1 → v4.0 line.**
> [`plans/v3.1-to-v4.0-line-plan.md`](plans/v3.1-to-v4.0-line-plan.md) now
> schedules what was still open, under maintainer decisions D1-D28. Each entry
> that changed carries a dated `(2026-10-07 ...)` annotation naming the release
> slot and the ticket. Two entries were closed against the tree, not the prose:
>
> - R1 (§6b) shipped as `T-MMC3-BG-A12` in v3.0.0;
> - §7's six header/size mismatches were adjudicated, as refusals, in v2.9.6.
>
> The rest of the 2026-10-06 backlog survey's stale-entry list (the ROADMAP,
> `docs/compatibility.md`, `docs/mappers.md` and others) is v3.1.0's records
> item.
>
> **Reconciled against `main` at v2.9.3 (2026-09-29) for v2.9.4.** Every open
> box and `[~]` below was re-checked against the tree, not against the prose;
> each change carries a dated `(2026-09-29 ...)` annotation naming the file and
> symbol that was read. Targets for what remains follow the approved line plan,
> [v2.9.4 → v3.0.0](archive/plans/v2.x/v2.9.4-to-v3.0.0-line-plan.md) (ADR 0043); an item
> that plan does not name is marked **unscheduled**. Two findings are worth
> stating up front. **Most of what was still open had shipped months earlier:**
> nine §1/§2/§4/§5/§12 entries landed in **v1.8.9 "Backlog"** (2026-06-25) or
> v1.7.0, and every §9 mobile entry landed in the v1.8.x / v1.9.x trains, so the
> 2026-08-20 sweep below carried them open without re-reading them. **And that
> sweep's §11d claim that "no `merge_group` trigger exists in any workflow" was
> false** — the trigger has been in `.github/workflows/ci.yml` since v1.6.0; what
> is missing is the queue itself in the repository ruleset.
>
> **Swept 2026-08-20, against `main` @ `fdfb2c04` (v2.3.9 "Crucible").** The
> v2.3.5 → v2.3.9 window was reconciled entry by entry. **Eleven** entries were
> struck; each carries the evidence inline — a file that exists, a workflow line
> number, or a test that says so — rather than a bare `[x]`, so the closure can be
> disagreed with.
>
> **Most of what this sweep found was stale by far more than five releases.** The
> whole of §6a — the four items (A1–A4) that define the timebase rewrite — shipped
> in **v2.0.0 "Timebase" on 2026-07-03**, six weeks and roughly twenty releases
> before this sweep, and §6's own preamble still described AccuracyCoin as
> "100% / 139/139" when it has been an exact **141/141** since v2.0.3. A backlog
> that lists the project's designated MAJOR release as pending is not merely
> untidy; it is actively misleading about what the emulator is.
>
> **Three entries were closed by something other than what they proposed**, and
> are struck with that distinction stated rather than quietly ticked: the
> feature-combo clippy gap is closed by *enumerating* the combos in CI rather than
> by adopting `cargo-hack`; `merge_group` is still open but its companion clause
> (a light PR matrix) shipped and the entry is narrowed; and R3 turned out to be a
> **harness artifact** rather than an emulation residual, which is a different
> kind of "fixed".
>
> **Not swept: §7 (mapper / coverage gaps) below the entries already dated
> v2.3.4.** Those need a ROM corpus to adjudicate, and asserting them from the
> source alone would be the exact over-claim this catalogue exists to avoid.
>
> **Reconciled against `main` @ `de682d8` on 2026-06-19** (the v1.7.0 "Forge"
> baseline; the entries below remain the authoritative deferred backlog).
>
> **Current state (2026-06-23).** v1.7.0 "Forge" (+ the v1.7.1 patch) and the full
> Android train **v1.8.0 … v1.8.8 "Atlas"** have since **shipped**; **v1.8.9** is
> now in development (Dependabot consolidation #180, the dormant
> `rustynes-monetization` crate — later removed entirely per ADR 0035, RustyNES
> is permanently open-source and income-free — a held UX fix). Mapper coverage is **168
> families**. Most of the v1.7.0 H reach/polish items that this file lists as
> "beta.5 / not yet on `main`" (audio depth, per-game `<rom>.json` overrides + DIP
> editor + lag counter, web/wasm parity, i18n, spectator netplay, browser-RA HUD,
> the `full` native build) **landed in v1.7.0**; the genuinely-future items
> (v2.0.0 accuracy residuals, mobile follow-ups, long-tail mappers, the
> maintainer-manual verifies) remain outstanding as listed. The **mobile-launch
> deferral** + the **`foss`/`play` flavor split** below are the current canonical
> forward framing.
>
> **v1.8.9 reconciliation (2026-06-23).** A full re-verification of §1–§5, §7, §8,
> §11, §12 against current `main` reclassified every item; the per-item markers
> below are updated to match. Three buckets:
>
> - **Shipped (now `[x]`):** movie import `.fcm`/`.fmv`/`.vmv`/`.fm2`/`.bk2` (§1i;
>   `.mc2` rejected by design — PCE format), wasm-Lua done-as-designed (§2b, ADR
>   0012), spectator netplay (§3c), the RA `ra_glue.js` trampoline (§4a), audio
>   depth/H3 (§5a; per-APU-channel volume is an intentional v2.0 deferral),
>   mappers→168 + zero-library present + m176 FK23c defined + m30/m80/m185
>   blank-boot + `.zip`/`.7z`/`.fds` harness (§7a/b/c/d/g), per-game/DIP/lag H4 +
>   i18n H5 + **web/wasm H6** (§8a/b/c), the `full` alias (§11f), Kid Icarus FDS
>   (§12b).
> - **Open + CI-doable → the v1.8.9 "Backlog" beta train** (additive/off-by-default,
>   core byte-identical, AccuracyCoin held — 139/139 then, an exact 141/141 since v2.0.3): the §1 creator tooling (Virtual
>   Pad, Input Macros, BasicBot, multi-viewport, A/V codec depth, FDS Firmware
>   Manager, Multi-Disk Bundler, Batch Runner, `.fm2` rerecord-count export), §2
>   `userdata` SQLite, §4d RA-HUD visual finish, §5b HD-pack spatial conditions, §7
>   UNIF board-map + remaining broken-boots + ASIC-cluster continuation, §11 CI
>   hardening (cargo-hack / arm64 leg / per-job skips / nextest), §12a NSF-viz depth,
>   plus the `deny.toml` stale-advisory cleanup.
> - **`[M]` maintainer-manual (cannot be CI-certified):** live WebRTC matrix +
>   cross-NAT UDP (§3a/b), RA auth-proxy deploy + live-account verify + allowlisting
>   (§4b/c/e), A/V-recording + shader/NTSC + HD-audio output verifies (§5c/d/e), m176
>   `.WXN` re-staging + remaining-broken-boot snapshot re-bless (§7), the `merge_group`
>   adoption decision (§11d) — listed under their themes below.

## At a glance (v3.8.1, 2026-12-23)

The catalogue is a closed-and-cited record: most entries are `[x]` with the
release that closed them. What is still open, everywhere in the file, is listed
here; the forward schedule for each is in [`ROADMAP.md`](ROADMAP.md) (ticket
IDs) and [`plans/`](plans/README.md).

| Entry | Section | Marker | Where it stands |
|---|---|---|---|
| Live RA-account allowlisting | §4 | `[ ]` | A request to the RetroAchievements team, not code; maintainer-manual |
| Next reusable-ASIC BMC/pirate cores | §7 | `[~]` | Passed its count: 265 families at v3.8.0 (#775, #781); new boards only with a dump (maintainer rule) |
| Zero-library mappers (29, 39, 81, 174, 179) | §7 | `[~]` | No committed coverage until a legal dump or homebrew exists |
| Broken-boot residuals | §7 | `[ ]` | Remaining broken boots and multicart/Vs.-menu captures; see the entry |
| Full ~300-mapper set + TASVideos compatibility | §7 | `[ ]` | The original v1.0.0 bar, pursued incrementally; 265 families at v3.8.0 |
| Mobile egui debugger surface | §9 | `[~]` | iOS has a native read-only debugger; Android none |
| `merge_group` | §11 | `[ ]` | Narrowed 2026-08-20: the light PR matrix shipped; the `merge_group` trigger itself is still open |

Entry counts per section, computed from the markers in this file:

| Section | `[ ]` open | `[~]` partial | `[x]` closed |
|---|---|---|---|
| §1 Creator / TAS tooling | 0 | 0 | 9 |
| §2 Debugger / scripting depth | 0 | 0 | 2 |
| §3 Netplay | 0 | 0 | 1 |
| §4 RetroAchievements | 1 | 0 | 2 |
| §5 Audio / Video | 0 | 0 | 2 |
| §6 Accuracy → v2.0.0 "Timebase" | 0 | 0 | 17 |
| §7 Mapper / coverage gaps | 2 | 2 | 5 |
| §8 Reach / polish | 0 | 0 | 3 |
| §9 Mobile | 0 | 1 | 7 |
| §10 Maintainer-manual verifies | 0 | 0 | 0 |
| §11 CI / tooling follow-ups | 1 | 0 | 7 |
| §12 Misc / smaller deferrals | 0 | 0 | 5 |
| **Total** | **4** | **3** | **60** |

## How to read this

- Each item: **name** — what it is · why deferred · where tracked (plan / ADR /
  doc) · target release · relevant files/crates.
- Status markers:
  - `[ ]` open / not started
  - `[~]` in flight or partially landed (scaffolding present, finish pending)
  - `[M]` maintainer-manual — cannot be CI-self-certified (needs a device,
    a live account, a GPU/audio device, or a hosted deploy)
  - `[x]` resolved / rejected — already landed, or deliberately decided
    against (kept here for the record)
- Plan cross-links are relative to this file (`to-dos/`):
  [v1.6.0](archive/plans/v1.x/v1.6.0-studio-plan.md) ·
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) ·
  [v1.8.0](archive/plans/v1.x/v1.8.0-android-plan.md) ·
  [v1.9.0](archive/plans/v1.x/v1.9.0-ios-plan.md) ·
  [v2.0.0](archive/plans/v2.x/v2.0.0-master-clock-plan.md) ·
  [v2.0.x mobile finalization](archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md).

> **Mobile-launch deferral (maintainer, 2026-06-23).** The Android (v1.8.x) and iOS
> (v1.9.0) **app-store launches** are deferred to **after v2.0.0 "Timebase"**:
> Android finalized across v2.0.1–v2.0.4, iOS across v2.0.5–v2.0.8, both verified in
> v2.0.9, and **launched jointly at v2.1.0**. Until then the apps ship as Android
> **GitHub-sideload** + iOS **TestFlight** only; the Play-services / Integrity /
> Chromecast flags stay default-off. The old Google-Play "Workstream P" task is now a
> v2.1.0 line item. See
> [v2.0.x mobile finalization](archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md).
>
> **`foss` / `play` Android flavor split (ADR 0025).** Split the Android build into
> a **`foss`** flavor (default — no Google SDKs, no ads, no tracking; the **F-Droid** +
> sideload artifact) and a **`play`** flavor (optional free Google Play services —
> Cast / Play Games / Integrity / update-review — for Google Play). F-Droid
> requires a Google-/ad-free build, so the flavor is the only way to reach that channel.
> Billing and the AppLovin + RevenueCat monetization glue originally planned for the
> `play` flavor were dropped — RustyNES is permanently open-source and income-free
> (ADR 0035), so both flavors ship free with no ads, no tracking, and no paid unlock.
> The `rustynes-monetization` crate built in v1.8.9 has since been removed entirely.
> Status: the flavor split lands with the mobile finalization train; there is **no
> fixed store-launch timeline** — any free store listing is a later, unversioned step
> (ADR 0035).
>
> *(2026-09-29: the v2.0.x → v2.1.0 store timeline above did not happen. Both
> apps still ship as GitHub sideload + TestFlight; app stores and F-Droid are now
> targeted **after the v3.x hardware release** per the
> [line plan](archive/plans/v2.x/v2.9.4-to-v3.0.0-line-plan.md) "After v3.0.0 — External".)*
>
> *(2026-10-07: placed by the maintainer (D18, and ADR 0035's amendment of that
> date). Mobile signing and the free store listings come at about **v3.9.x**,
> right before v4.0.0's final activities. That covers Android developer
> verification, which is global from 2027 and covers sideloads too, and iOS
> signing so that TestFlight uploads run. D29, later the same day, put the v3.x
> hardware release itself at the end of v3.9.x, so "after the v3.x hardware
> release" above now means the last v3.9.x: signing is set up at v3.9.0, and
> the listings follow the hardware release's device run.)*

---

## 1. Creator / TAS tooling (v1.7.0 H9 + breadth)

These are the v1.7.0 "Forge" **H9 power-user niceties** the plan scopes as S–M
each but that are **not present in `crates/` on `main`** (verified absent: no
`virtual_pad`, `basic_bot`, `multi-viewport`, `firmware_manager`, `multi_disk`,
`batch_runner` symbols). They are slated for beta.5 (the H reach/polish train).

*(2026-09-29: that "verified absent" was true on 2026-06-19 and false four days
later — every entry below except the A/V-sync half and the named multicart
bundler shipped in the v1.8.9 "Backlog" beta train.)*

- `[x]` **Virtual Pad** — *(shipped v1.8.9, commit `05d17bd5`;
  `crates/rustynes-frontend/src/virtual_pad.rs`, `VirtualPad` — a translucent
  on-screen controller overlay whose held buttons fold into the per-frame
  input.)* a clickable on-screen controller that feeds
  `SharedInput` (BizHawk parity). Source: [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H9.
  Target: **v1.7.x (beta.5)**. Files: `crates/rustynes-frontend/src/` (new
  input-overlay module) + `SharedInput`.
- `[x]` **Input Macros / templates** — *(shipped v1.8.9, commit `b8666971`;
  `crates/rustynes-frontend/src/input_macros.rs`, `InputMacro` / `MacroBank`,
  held by the TAStudio panel at `debugger/tastudio_panel.rs`.)* record/replay short input macros that feed
  the TAStudio piano-roll pattern-paint. Source: [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md)
  H9 (pairs with the v1.6.0 piano-roll). Target: **v1.7.x (beta.5)**. Files:
  `crates/rustynes-frontend/src/tastudio*` + input layer.
- `[x]` **BasicBot** — *(SHIPPED, earlier than this sweep's window: v1.8.9-beta.4,
  commit `91ef3b70` "feat: BasicBot control panel (Tools -> BasicBot)". Evidence:
  `crates/rustynes-frontend/src/debugger/basic_bot_panel.rs` exists, and
  `docs/user-guide/analysis-tools.md` documents it as present in the Tools →
  Analysis submenu.)* a save-state-anchored brute-force search tool (pairs with
  the B1 `tastudio.*` API + Lua `frameadvance`). Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H9. Target: **v1.7.x (beta.5)**. Files:
  frontend + `crates/rustynes-script`.
- `[x]` **Multi-monitor / detachable tool windows** — *(SHIPPED v2.3.0 "Datum II",
  commit `be4fbef0`. Evidence: `crates/rustynes-frontend/src/detached.rs`, whose
  `DetachedManager` creates **real OS windows**, each with its own
  `egui_winit::State` and `egui_wgpu::Renderer` over a `winit` window — so the
  Windows-10 trapped-window report is genuinely closed, not the v2.2.9 stopgap
  where `show_viewport_immediate` merely **embedded** the panel in the single main
  viewport.*
  *
  **Correction, review on #427:** this entry first cited
  `set_embed_viewports(false)` as the mechanism. That is wrong — the string
  appears in `detached.rs` exactly once, in a comment explaining why egui's
  native multi-viewport path was **rejected** (an immediate viewport is rendered
  by a re-entrant callback needing `&ActiveEventLoop`, valid only during event
  dispatch). Citing an API the module explicitly does not call, having read the
  name in the comment that rules it out, is the same failure this sweep exists to
  correct — committed while performing it. The closure itself stands; only the
  attribution was wrong.)* egui multi-viewport
  so the debugger/TAStudio panels can pop out into OS windows. Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H9. Target: **v1.7.x (beta.5)**. Files:
  `crates/rustynes-frontend/src/debugger/`.
- `[x]` **A/V dump-options depth (codec / sync)** — *(v3.5.0, `FE-03`: the sync
  half, an A/V sync offset in Settings → Recording. Earlier state:)* *(2026-09-29: the CODEC half
  shipped v1.8.9, commit `a87a732a`: `crates/rustynes-frontend/src/av_record.rs`
  `VideoCodec` (H.264 / H.265 / VP9) + `AvRecordOptions` (CRF, preset, AAC
  bitrate). No user-facing A/V-sync control exists — `AvRecordOptions` has no
  sync field. Remaining: the sync half. Target: **unscheduled**.)* extend the v1.6.0 `av_record`
  ffmpeg tap with codec selection + A/V-sync controls. Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H9 (`av_record.rs` exists; the depth does
  not). Target: **v1.7.x (beta.5)**. Files:
  `crates/rustynes-frontend/src/av_record.rs`.
- `[x]` **FDS Firmware Manager** — *(shipped v1.8.9, commit `6b7abfab`;
  `crates/rustynes-frontend/src/fds_firmware.rs`, `BiosStatus` + `classify()`
  (8 KiB gate + SHA-256 match), surfaced in `debugger/settings_panel.rs`.)* FDS BIOS hash-verify/resolve UI (supports the
  v1.6.0 FDS-proper work). Source: [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H9.
  Target: **v1.7.x (beta.5)**. Files: frontend FDS handling.
- `[x]` **Multi-Disk Bundler** — *(v3.5.0, `FE-04`: `.rnbundle` manifests with
  named slots, `crates/rustynes-frontend/src/bundle.rs`. FDS slots merge into one
  disk set whose sides the Disk Side submenu lists by name; cartridge slots fill
  an Emulation → Multicart submenu; File → New Multi-Disk Bundle… writes one.
  Earlier state:)* *(2026-09-29: the FDS half shipped v1.8.9,
  commit `2f06b1bc`: an Emulation → Disk Side submenu inserts any side directly
  (`set_disk_side` in `crates/rustynes-frontend/src/app.rs`, menu in
  `ui_shell.rs`). No NAMED slot management and nothing for multicarts exists.
  Remaining: the bundler proper. Target: **unscheduled**.)* named FDS / multicart slot management. Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H9. Target: **v1.7.x (beta.5)**. Files:
  frontend FDS / cart loader.
- `[x]` **Batch Runner (headless)** — *(shipped v1.8.9, commit `322ef7c6`;
  `crates/rustynes-test-harness/src/bin/batch_runner.rs` over the reusable
  `coverage::run_rom_headless` helper in `src/coverage.rs`.)* consolidate the ad-hoc per-mapper
  screenshot/movie-verify scripts into a first-class headless mode (reuses the
  boot-smoke harness + screenshot corpus). Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H9 + the Batch-Runner reuse note. Target:
  **v1.7.x (beta.5)**. Files: `scripts/`, `crates/rustynes-test-harness/`.
- `[x]` **Broad movie-format import (G4 remainder)** — *(shipped; v1.8.9 reconcile:
  `.fcm`/`.fmv`/`.vmv` in `legacy_movie.rs`, `.fm2`/`.bk2` in `movie_interop.rs`; `.mc2`
  rejected by design as a PC-Engine format. The only remainder — `.fm2` rerecord-count
  on export — is a v1.8.9 beta.2 item.)* — the G4 commit landed the
  legacy importer, but the full TASVideos pre-`.fm2` corpus breadth (`.fcm`,
  Famtasia `.fmv`, VirtuaNES, Mednafen `.mc2`) + `.fm2`/`.bk2` export hardening
  (rerecord count, MD5/SHA hashing) should be confirmed/finished. Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) G4. Target: **v1.7.x**. Files:
  `crates/rustynes-frontend/src/movie.rs`.

---

## 2. Debugger / scripting depth

The v1.7.0 A/B/C/E debugger + scripting workstreams are merged on `main`; what
remains are the optional/SQLite tails and any beta.5 polish.

- `[x]` **`userdata.*` SQLite backend (E3 optional)** — *(shipped v1.8.9,
  commit `72c0ff63`; the default-off `script-sqlite` feature in
  `crates/rustynes-script/Cargo.toml` (bundled `rusqlite`),
  `crates/rustynes-script/src/userdata_sqlite.rs`, and
  `userdata_save_sqlite` / `userdata_load_sqlite` in `src/lib.rs`.)* the `userdata` KV store is
  in scope; the optional SQLite-backed persistence was scoped "optional / later"
  by the maintainer. Source: [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) E3 + Maintainer
  decisions. Target: **TBD (v1.7.x or later)**. Files: `crates/rustynes-script`.
- `[x]` **Browser / wasm Lua maturity** — *(done-as-designed; v1.8.9 reconcile: the
  `piccolo` backend ships in `piccolo_backend.rs` + `wasm_script.rs`; per ADR 0012 the
  per-access callbacks are intentionally no-ops on wasm — non-parity is the design, not a
  finish-pending.)* — the native mlua engine is
  feature-complete; the wasm piccolo hooks are **no-ops in the browser** (ADR
  0012, explicitly *not* byte-parity with native mlua). v1.7.0 H6 targets
  "Lua-in-browser." Source: [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H6 +
  [ROADMAP](ROADMAP.md) "Beyond v2.0.0". Target: **v1.7.x (beta.5) / TBD**.
  Files: `crates/rustynes-frontend` (wasm), `crates/rustynes-script` (piccolo),
  `docs/adr/0012-wasm-lua-piccolo-backend.md`.

---

## 3. Netplay

- `[M]` **Live 2–4-player browser WebRTC netplay matrix** — the full deploy
  bundle (signaling + Caddy TLS + coturn) builds and is turn-key, and the wire
  protocol/lobby are unit-tested, but a live N-browser run on a real host/domain
  has **no headless path**. Walk the `deploy/README.md` checklist (2-tab →
  2-machine → 4-player + ops/DNS/TLS/TURN-bandwidth) and flip
  `docs/netplay-webrtc.md` §4 "Pending" → "Verified". Source:
  `docs/netplay-webrtc.md` §4; the long-standing v1.2.0-era **F3** carryover.
  Target: **maintainer-manual**. Files: `deploy/`, `docs/netplay-webrtc.md`,
  `crates/rustynes-netplay`. *(2026-09-29: still open —
  `docs/netplay-webrtc.md` still reads "live verification pending". Target:
  **after v3.0.0**, with the hosted netplay signalling in the line plan's
  "External" list.)*
- `[M]` **Real cross-NAT UDP traversal** — needs a STUN server + two real NATs;
  unverifiable in CI. Source: `docs/netplay-webrtc.md` §4. Target:
  **maintainer-manual**. *(2026-09-29: still open; target **after v3.0.0**
  with the hosted signalling, as above.)*
  *(2026-10-07: both `[M]` entries above are scheduled in **v3.4.0** as
  `T-HOSTED-NETPLAY`. The hosting is Cloudflare (maintainer decision D19): a
  Worker with Durable Objects for the lobby, and Cloudflare TURN with
  short-lived credentials. Native 3-4 player netplay over `mesh_net.rs`
  (`T-NETPLAY-MESH-NATIVE`) lands in the same release.)*
- `[x]` **Spectator netplay (H8)** — *(shipped; v1.8.9 reconcile: complete in
  `crates/rustynes-netplay/src/spectator.rs` — `SpectatorSession<T: Transport>`,
  receive-only, determinism-safe, `MAX_SPECTATOR_FRAME_LOOKAHEAD` DoS bound, unit-tested;
  wired in `netplay_ui.rs`.)* a determinism-safe read-only extension of the
  rollback stack (pairs with the live-matrix verify + adaptive input buffer +
  auto config-resync). Source: [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H8.
  Files: `crates/rustynes-netplay`, frontend Netplay panel.

---

## 4. RetroAchievements (browser — the ADR 0015 carryover)

Native RA is shipped and unaffected. The browser (casual-only) path landed as
*scaffolding* in v1.5.0 behind off-by-default `browser-cheevos`; finishing it is
the v1.7.0 **H1/H2** workstream + a maintainer-manual deploy/verify.

- `[x]` **`ra_glue.js` rc_client trampoline marshalling** — *(shipped; v1.8.9
  reconcile: `crates/rustynes-frontend/web/cheevos/ra_glue.js` implements all
  three trampolines — read-memory, server-call, event-handler — via `addFunction`, plus the
  session-epoch use-after-free guard, `ra_init`/`ra_do_frame`/`ra_begin_login`/`ra_load_game`.
  The auth-proxy DEPLOY + live verify remain `[M]` below.)* Source: ADR 0015;
  `docs/cheevos-browser.md` §Status; [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H1.
  Files: `crates/rustynes-frontend/web/cheevos/ra_glue.js`, `scripts/cheevos/`.
- `[M]` **Auth-proxy deploy** — stand up a host + TLS + hardened CORS origin and
  point `RA_PROXY_BASE` at it (until set, `proxy_configured()` is `false`).
  Source: `docs/cheevos-browser.md` §Auth proxy contract; ADR 0015. Target:
  **maintainer-manual**. Files: `scripts/cheevos/auth-proxy.example.toml`,
  `scripts/cheevos/auth_proxy_stub.py`, `crates/rustynes-frontend/web/cheevos/ra_glue.js`.
  *(2026-09-29: the service side is code-complete since v2.1.10 — an `ra-proxy`
  compose service, `deploy/Dockerfile.raproxy`, behind the shared Caddy TLS —
  but `RA_PROXY_BASE` is still `""` at `ra_glue.js:40`, so no host is live.
  Target: **after v3.0.0**, external hosting on the same `deploy/` stack as the
  line plan's hosted netplay signalling.)*
- `[M]` **Live-browser verify with a real RA account** — no headless path;
  mirrors the v1.2.0 F1/F3 carryovers the maintainer accepted. Source: ADR 0015;
  `docs/cheevos-browser.md` §Status. Target: **maintainer-manual**.
  *(2026-09-29: still open; follows the proxy deploy above, **after v3.0.0**.)*
- `[x]` **RA HUD completion (H2)** — *(shipped v1.7.0, commit `f1d17246`, and
  completed in v1.8.9, commit `822d764b` (the on-screen leaderboard-tracker
  overlay). Evidence: `crates/rustynes-frontend/src/debugger/cheevos_panel.rs`
  carries `challenges`, `progress`, `scoreboards: Vec<ScoreboardView>`,
  `measured_progress` and `rarity`; pause-gating is
  `RaClient::can_pause` over `rc_client_can_pause` in
  `crates/rustynes-cheevos/src/client.rs`, called by `App::ra_pause_gate` in
  `crates/rustynes-frontend/src/app.rs`.)* surface data RustyNES already decodes then
  drops: leaderboard scoreboard (#N of M), progress/challenge indicators,
  progress-bars/buckets/rarity, hardcore **pause-gating** (`rc_client_can_pause`).
  Source: [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H2. Target: **v1.7.x (beta.5)**.
  Files: `crates/rustynes-cheevos`, frontend RA panel.
- `[ ]` **Live RA-account allowlisting pass** — the `RustyNES/<ver> rcheevos/<ver>`
  User-Agent is already sent; allowlisting with the RA team is a request, not a
  code change. Source: [ROADMAP](ROADMAP.md) "Beyond v2.0.0". Target:
  **maintainer-manual**. *(2026-09-29: still open; the line plan lists
  "RetroAchievements allowlisting" under **after v3.0.0 — External**.)*
  *(2026-10-07: the three entries above are scheduled in **v3.4.0**: the proxy
  on Cloudflare as `T-RA-PROXY` (D19), and RA hardcore compliance as
  `T-RA-HARDCORE` (D25).
  - RA's current requirement page asks for a privacy policy, offline unlock
    queueing, and hardcore blocks on Lua and TAS playback as well as the usual
    ones.
  - It also specifies a User-Agent format that `RustyNES/<ver> rcheevos/<ver>`
    may not match.
  - `docs/ra-integration-request.md` still says v1.8.8 and MIT/Apache.)*

---

## 5. Audio / Video (v1.7.0 H3 + HD-pack parity)

- `[x]` **Audio depth (H3)** — *(shipped; v1.8.9 reconcile: stereo panning + Schroeder
  reverb + crossfeed in `audio_dsp.rs`, the 20-band ISO third-octave EQ in `eq.rs`, the
  output-device picker in `audio.rs` + `settings_panel.rs`; all bypass to byte-identical at
  defaults. Per-APU-channel context volume is an intentional v2.0 deferral, not a gap.)*
  stereo panning, reverb/crossfeed, output device picker, 20-band EQ. Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H3. Files:
  `crates/rustynes-frontend/src/{audio,audio_dsp,eq}.rs` +
  `crates/rustynes-frontend/src/debugger/settings_panel.rs`.
- `[x]` **Full Mesen HD-pack parity** — *(shipped v1.8.9 "Backlog", whose
  CHANGELOG entry records "every Mesen2 HD-pack form now implemented"; the
  spatial predicates (`TileNearby` / `TileAtPos` / `SpriteNearby` /
  `SpriteAtPos` / `PositionCheckX/Y`) and palette matching are listed in the
  module docs of `crates/rustynes-hdpack/src/hdpack.rs`.)* beyond the shipped `<condition>` /
  `<background>` rules + HD audio: neighbor predicates / palette-key matching /
  the remaining Mesen rule set. Source:
  [v1.5.0](archive/plans/v1.x/v1.5.0-lens-plan.md) + [v1.4.0](archive/plans/v1.x/v1.4.0-fidelity-plan.md)
  deferrals. Target: **TBD**. Files: `crates/rustynes-frontend/src/hdpack.rs`,
  `crates/rustynes-core` PPU tile-source export.
- `[M]` **A/V recording playback verify** — the v1.6.0 `av_record` tap is gated
  off and CI cannot exercise the codec/mux path; live recording playback is a
  maintainer manual-check. Source: CHANGELOG `[Unreleased]`; v1.6.0 release notes.
  Target: **maintainer-manual**. Files: `crates/rustynes-frontend/src/av_record.rs`.
- `[M]` **Shader / NTSC visual output verify** — shader and filter output can't be
  verified headlessly; documented as a maintainer manual-verify. Source: CHANGELOG
  `[Unreleased]`. Target: **maintainer-manual**.
- `[M]` **HD-audio (`<bgm>`/`<sfx>` OGG) playback verify** — no audio device in
  CI. Source: CHANGELOG `[Unreleased]`. Target: **maintainer-manual**.

*(2026-09-29: all three `[M]` verifies above are still open and appear nowhere
in the line plan — **unscheduled**. Note the shipped release binaries omit the
`av-record` and `hd-pack` features entirely; the plan's v2.9.7 `full` release
variant is what would put the first two in front of a user at all.)*

---

## 6. Accuracy → v2.0.0 "Timebase" (the master-clock rewrite, ADR 0002)

> **Swept 2026-08-20 — §6a is DONE.** All four items (A1-A4) shipped in
> **v2.0.0 "Timebase"** on 2026-07-03; they are struck below with their evidence.
> What remains open in this section is §6b's residuals R1, R2, R4 and R5 plus the
> sub-cycle items in §6c. **Two figures in the paragraph below were wrong and are
> corrected here rather than left as historical texture:** AccuracyCoin is an
> exact **141/141 (100.00%)** on the RAM decoder — not 139/139 — and has been
> since **v2.0.3**, and the section's framing of the timebase rewrite as a future
> release is six weeks and ~20 releases out of date.
>
> *(2026-09-29: of that list only **R1** (maintainer decision at v2.9.5) and the
> sprite-0 stale-shifter item are still open in §6b; R2, R4, R5, the `$2002`
> race, the `$2007` read and PAL alignment are closed below with evidence. In
> §6c the CPU-multiplier overclock is the one open build item.)*
>
> *(2026-10-07, v3.1.0 records item DOC-01: **R1 shipped** in v3.0.0 as
> `T-MMC3-BG-A12` (§6b's `[x]` below), and **the CPU-multiplier overclock
> shipped** in v3.1.0 as `T-CPU-OVERCLOCK` (`Nes::set_cpu_overclock`). The
> sprite-0 stale shifter is the one item left in §6b; the line plan schedules
> it as ACC-04 in **v3.3.0**, with ACC-03. AccuracyCoin was 146/146 at upstream
> `f5f41dc2` (v3.1.0), 147/147 at `66e87112` from v3.6.2, and is 147/147 at
> `a4807f1` since v3.7.3; `docs/STATUS.md`.)*

All remaining hard-tier accuracy residuals share **one root cause** and converge
on the v2.0.0 one-clock + every-cycle-bus-access refactor. They are **outside the
AccuracyCoin oracle** (zero production-ROM impact; AccuracyCoin was an exact
**141/141** on the shipping default core at the time, up from 139/139 when this
paragraph was written, was 146/146 from v3.1.0 and is 147/147 since v3.6.2 (at upstream `a4807f1` since v3.7.3), the earlier figures each
including the masked `Misaligned OAM behavior` failure — the denominator grew in the v2.0.1 re-sync and v2.0.3 closed the two new
tests). The maintainer's standing decision through v1.7.0
is "keep deferring" point-fixes (ADR 0002 stop-condition; 15+ documented
rollbacks); v2.0.0 is the one release licensed to break save-state/determinism and
take this on. See [v2.0.0 plan](archive/plans/v2.x/v2.0.0-master-clock-plan.md) and
`docs/adr/0002-irq-timing-coordination.md`.

### 6a. The timebase rewrite itself

- `[x]` **One monotonic master clock (A1)** — *(SHIPPED v2.0.0 "Timebase",
  2026-07-03, ADR 0029. `SystemBus::cycle` is now the ONE canonical per-cycle
  counter; `Cpu::cycles` and `Apu::cpu_cycle` are **assigned** from it rather than
  independently incremented.)* collapse the five-counter substrate
  (`Cpu::master_clock`, `Cpu::cycles`, `SystemBus::cycle`/`ppu_clock`,
  `Apu::cpu_cycle` + `apu_phase`/`put_cycle` parity + DMC byte-timer) to a single
  `master_clock: u64` with everything else derived by fixed arithmetic. Target:
  **v2.0.0**. Files: `crates/rustynes-cpu/src/cpu.rs`,
  `crates/rustynes-core/src/bus.rs`, `crates/rustynes-apu/src/apu.rs`.
- `[x]` **Every cycle is a bus access (A2)** — *(SHIPPED v2.0.0 "Timebase",
  ADR 0029. Every instruction cycle is a real bus access — no busless filler — and
  DMA is the unified per-cycle-interleaved engine rather than a separate stepping
  mode. This was the "make-or-break stop-or-go gate" below; it went.)* replace the `dispatch()`-length +
  `idle_tick` burn-loop and the `dma-cycle-budget` hack with a per-cycle
  read/write/dummy-read model (interleaved DMA). The make-or-break beta.2
  stop-or-go gate. Target: **v2.0.0**. Files: `crates/rustynes-cpu/src/cpu.rs`,
  `crates/rustynes-core/src/bus.rs`.
- `[x]` **Reload arm invisible to its own cycle (A3)** — *(SHIPPED v2.0.0.
  Evidence: `pending_dmc_dma_next` exists at `crates/rustynes-apu/src/apu.rs:117`
  and is carried in the APU snapshot, so it survives save-state round-trip.)*
  `pending_dmc_dma_next` latch promoted at the next boundary. Target: **v2.0.0**. Files:
  `crates/rustynes-apu/src/apu.rs`.
- `[x]` **Cycle-accurate reset (A4)** — *(SHIPPED v2.0.0. The warm reset is a
  clocked sequence including the `$4017` re-write — see `docs/cpu-6502.md` +
  `docs/apu-2a03.md`.)* replace the function-call `Nes::reset()`
  with a real reset sequence (reset-vector-delay cycles + frame-counter re-arm).
  Target: **v2.0.0**. Files: `crates/rustynes-core/src/nes.rs`.

### 6b. The residuals it unlocks (R1–R5)

- `[x]` **R1 — `mmc3_test_2/4` #3 (1-CPU-cycle "IRQ sooner" bracket)** —
  *(CLOSED v3.0.0 "Cornerstone" as `T-MMC3-BG-A12`, `to-dos/ROADMAP.md`: both
  4-scanline ROMs pass all 13 sub-tests.
  `crates/rustynes-test-harness/tests/mmc3.rs:119-120`
  `mmc3_test_2_4_scanline_timing_strict` and `:201-202`
  `mmc3_test_v1_4_scanline_timing_strict` are plain `#[test]`s, with no
  `#[ignore]`. Verified 2026-10-07. The annotations below are history.)* the
  CPU `T_last-1` IRQ-sample M2 sub-cycle phase; the integer 3-dots-per-cycle
  timebase **cannot represent** it. **The 17-rollback graveyard / hard target with
  a bounded-effort escape hatch** (fall back to by-design `#[ignore]` rather than
  risk a 16th rollback of the sacred 100%). Site: `tests/m004_mmc3.rs:64,167`. Target:
  **v2.0.0 (escape-hatch-able)**. *(2026-09-29: the escape hatch was taken.
  `crates/rustynes-test-harness/tests/mmc3.rs:97` and `:200` carry
  `#[ignore = "R1 escape-hatched (v2.0.0 beta.3) ... CLOSED by-design-permanent
  (ADR 0002 F5.0, 2026-07-09)"]`; `tests/m004_mmc3.rs` no longer exists. Left
  open rather than ticked because the line plan reopens it: whether to try the
  "M2-edge low-time filter" lever or keep R1 by-design is a maintainer decision
  at **v2.9.5**.)*
- `[x]` **R2 — `mmc3_test_2/4` #2 reload-to-0 cadence + MMC6 variant** —
  *(CLOSED v2.6.15, commit `2f1b3227`, and not as an IRQ-timing fix: both pins,
  `crates/rustynes-test-harness/tests/mmc3.rs:220` and `:240`, were reclassified
  `SUPERSEDED ASSERTION` — blargg withdrew the assertion in the successor ROM
  `mmc3_test_2/5-MMC3`, which PASSES, and the second ROM is the alternate-revision
  (Crystalis) board this project deliberately does not model. The line plan's
  v2.9.5 M2-edge decision names R1/R2 together; only R1 is still a timing
  question.)* same M2
  sub-cycle axis as R1. Site: `tests/m004_mmc3.rs:187,207`. Target: **v2.0.0
  (escape-hatch-able)**.
- `[x]` **R3 — `apu_reset/len_ctrs_enabled` (FAIL #3)** — *(CLOSED v2.0.0 beta.3,
  and **not** in the way this entry predicted. `crates/rustynes-test-harness/tests/apu_reset.rs:107`
  records it verbatim: the FAIL #3 was a **harness artifact**, not an emulation
  residual, so A4 was not what fixed it. Worth keeping visible — a residual that
  dissolves under a corrected measurement is a different outcome from one the
  refactor closed, and conflating the two inflates what the refactor is credited
  with.)* needs A4's cycle-accurate reset. Site: `tests/apu_reset.rs:113`.
  Target: **v2.0.0**.
- `[x]` **R4 — `apu_reset/4017_written` (FAIL #3)** — *(CLOSED v2.0.0 beta.3,
  Workstream A4, default from beta.4: the cycle-accurate reset re-issues the
  retained `$4017` value 2 clocked cycles into the reset delay.
  `apu_reset_4017_written` in `crates/rustynes-test-harness/tests/apu_reset.rs`
  is a live asserting test, not `#[ignore]`d.)* same cycle-accurate-reset
  axis. Site: `tests/apu_reset.rs:138`. Target: **v2.0.0**.
- `[x]` **R5 — DMC reload-DMA span `Y=3` vs hardware `Y=4`** — *(CLOSED, pinned
  v2.0.0 beta.1, commit `05bfad6a`:
  `crates/rustynes-test-harness/tests/dma_timing_pin.rs` pins AccuracyCoin
  `CheckDMATiming` Y = **4** plus the `$50-$5F` DMC-during-OAM landing sweep. Its
  CHANGELOG entry records that ground-truth measurement found R5 already closed
  on the shipping core before the rewrite.)* five-counter parity
  drift; falls out naturally once A2+A3 hold. Target: **v2.0.0**.
- `[x]` **`$2002` / NMI-suppression sub-cycle race** — *(CLOSED before it was
  listed: `crates/rustynes-test-harness/tests/vbl_nmi_timing.rs` (added v1.7.0,
  commit `9e880865`) records that `5.nmi_suppression.nes` "already PASSES
  strictly" and keeps it as a live asserting pin; `ppu_vbl_nmi_06_suppression` in
  `tests/ppu_vbl_nmi.rs` passes too. The related PPU-register-write half-dot
  residual is a separate, measured item — `docs/accuracy-ledger.md`
  "PPU register write placement", slated for measurement in **v2.9.5**.)* part of the same fractional
  timebase; representable only post-rewrite. Source: [v2.0.0
  plan](archive/plans/v2.x/v2.0.0-master-clock-plan.md) Out-of-scope; ADR 0002. Target:
  **v2.0.0**.
- `[x]` **`$2007` rendering blocking-read sub-cycle** — *(modelled in the v1.0.0
  production core: `ppudata_sm_countdown` with the deferred `v`-increment
  (`ppudata_v_inc_pending`) in `crates/rustynes-ppu/src/ppu.rs`, documented as
  "verified complete" in `docs/ppu-2c02.md` §PPUDATA; AccuracyCoin
  `$2007 Stress Test` and, since v2.0.3, `ALE + Read` both pass inside the
  144/144.)* the PPUDATA state-machine
  reload / `v`-increment glitch. Source: CHANGELOG `[Unreleased]`; ADR 0002.
  Target: **v2.0.0**.
- `[x]` **Exact PAL 3.2:1 fractional alignment** — *(closed by construction:
  the master-clock region dividers in `crates/rustynes-core/src/bus.rs`
  (`region_dividers()`, "NTSC 12/4, PAL 16/5, Dendy 15/5") date from the v1.0.0
  core and survived v2.0.0 unchanged; `docs/accuracy-ledger.md` records PAL
  frame-counter timing modelled in v2.1.5 with `pal_apu_tests` 10/10.)* already integer-correct on the
  shipping core; the v2.0.0 plan preserves the dividers exactly (NTSC ÷12/÷4, PAL
  ÷16/÷5). Listed as a residual closed-by-construction. Target: **v2.0.0**.
- `[x]` **Sprite-0 stale-shifter / internal-vs-external bus-split** — lowest-value;
  ares omits it; partly entangled with the v2.0 axis. Attempt only if a Mesen2
  single-cycle trace oracle is wired and a real game demands it. Source:
  [v1.5.0](archive/plans/v1.x/v1.5.0-lens-plan.md); [v2.0.0
  plan](archive/plans/v2.x/v2.0.0-master-clock-plan.md). Target: **v2.0.0 / leave documented**.
  *(2026-09-29: still open and still documented —
  `docs/nesdev-hardware-emulation-checklist.md` "residual stale-shifter cases
  tracked". Falls in the **v2.9.5** accuracy release by theme, but is not a named
  item there; the attempt-only-if-a-game-demands-it condition stands.)*
  *(2026-10-07: the maintainer lifted that condition (D20): the item is to be
  attempted without a motivating game, in **v3.3.0** as `T-SPRITE0-STALE`. It is
  kept only if AccuracyCoin stays all-pass; otherwise it is recorded as refuted.
  [Line plan](plans/v3.1-to-v4.0-line-plan.md).)*
  *(2026-10-15, v3.3.0: CLOSED with nothing to attempt against. No test fails
  in this area and none of the ignored expected-fail probes concerns it; see
  [`v3.3.0-plan.md`](archive/plans/v3.0-v3.6/v3.3.0-plan.md) row 8.)*

### 6c. Other v2.0-axis items

- `[x]` **CPU-multiplier overclock** — distinct from the F3 dot-resolution
  scanline-insert overclock (which shipped off-by-default in v1.7.0 beta.1);
  needs the timebase rewrite. The v1.5.0 "Enhancements" group's
  **sprite-limit-disable + overclock** controls are **staged-but-inert** pending
  this. Source: [v1.5.0](archive/plans/v1.x/v1.5.0-lens-plan.md) D; [v1.7.0
  plan](archive/plans/v1.x/v1.7.0-forge-plan.md) F3 note; ADR 0002. Target: **v2.0.0**. Files:
  frontend Enhancements settings group; `crates/rustynes-cpu`.
  *(2026-09-29: still open, and the UI is still inert. No CPU-multiplier exists
  anywhere in the tree. Worse than "staged": the core HAS the F3 hook
  (`Nes::set_extra_scanlines`, `crates/rustynes-core/src/nes.rs`, pinned by
  `tests/extra_scanlines.rs`), but nothing in `rustynes-frontend` calls it, so the
  Settings "Overclock (extra scanlines)" field in
  `debugger/settings_panel.rs` persists `overclock_scanlines` to `config.toml`
  and does nothing; `disable_sprite_limit` has no core hook at all. Both are
  labelled "currently inert" in the UI. Target: **unscheduled**.)*
  *(2026-09-30, v2.9.7: the scanline overclock field is now wired to
  `Nes::set_extra_scanlines`, held at 0 under a movie or netplay; see
  `docs/frontend.md`. The CPU-multiplier overclock and the sprite-limit
  toggle stay open.)*
  *(2026-10-07: both are scheduled for **v3.1.0** (maintainer decision D22):
  `T-CPU-OVERCLOCK` and `T-SPRITE-LIMIT`. Both go in `HardwareOptions`, so
  movies and netplay carry them, with one `.rnm` format and protocol bump. The
  sprite limit is render-only, so the overflow flag and evaluation timing stay
  exact.)*
  *(2026-10-08: **shipped in v3.1.0**, both. `Nes::set_cpu_overclock(1..=4)`
  (`T-CPU-OVERCLOCK`) runs the CPU k times faster with the APU, the mapper
  counters and the PPU timers at the stock rate, exact on every region; the
  sprite-limit option (`T-SPRITE-LIMIT`) draws the dropped sprites behind the
  eight the console shows. Both ride in `HardwareOptions` (`.rnm` format 6,
  protocol 7) and apply to both consoles of a Vs. DualSystem cabinet.)*
- `[x]` **Full Vs. DualSystem dual-core (C)** — *(shipped v2.0.0 "Timebase"
  beta.5, commit `9fe44a19`: `crates/rustynes-core/src/vs_dualsystem.rs`,
  `pub enum Emu` (Single / Dual); desktop presentation v2.1.2 (`render_dual` in
  `crates/rustynes-frontend/src/gfx.rs`, ADR 0032); libretro v2.1.10
  (`crates/rustynes-libretro/src/lib.rs`). Remaining elsewhere, not in this
  entry's scope: the desktop dual save state (`T-PS-dual-savestate`) and
  DualSystem on web and mobile, all **v2.9.7** in the line plan.)*
  *(2026-09-30, v2.9.7: the desktop dual save state is done; see ADR 0032's
  amendment.)* second CPU + PPU + bus
  arbitration, surfaced via an `Emu { Single, Dual }` enum API break. Detection
  shipped (v1.3.0 D2) + a frontend note; full emulation has no committable
  test-ROM oracle. Design: `docs/audit/vs-dualsystem-design-2026-06-11.md`.
  Source: [v2.0.0 plan](archive/plans/v2.x/v2.0.0-master-clock-plan.md) C. Target: **v2.0.0
  (or a v1.x point release — open maintainer decision)**. Files: new
  `crates/rustynes-core/src/vs_dualsystem.rs`.
- `[x]` **Breaking-API + save-state v3 cleanup (D)** — *(shipped v2.0.0 per
  [ADR 0028](../docs/adr/0028-v2-0-0-save-state-and-movie-format-break.md):
  `Cpu::restore` rejects any other CPU-section version, `.rns` carries
  `FORMAT_VERSION = 2` in `crates/rustynes-core/src/save_state.rs`, and `.rnm`
  warns rather than rejects (`MOVIE_FORMAT_VERSION` 1 → 2). None of the named
  experiment flags survives in any `Cargo.toml`. The ADR numbers 0016/0017 went
  to unrelated decisions (script IPC, the HD-pack builder); the break is recorded
  in ADR 0028 plus the ADR 0002 update. The NEXT API break is
  v3.0.0 (ADR 0042 / ADR 0043).)* CPU section v2→v3, `.rns`
  `FORMAT_VERSION` bump with clean-reject of v1.x slots (no migration code), `.rnm`
  honest verify-replay break, retire the dead experiment feature flags
  (`cpu-c1-attempt-17-access-reorder`, `ppu-2002-read-end-flags`, the `mc-r1-*` /
  `dmc-get-put-scheduler` stubs), ADRs 0016/0017 + a 0002 update. Source:
  [v2.0.0 plan](archive/plans/v2.x/v2.0.0-master-clock-plan.md) D; ADR 0003. Target:
  **v2.0.0**.
- `[x]` **OAM / open-bus DRAM decay** — *(overtaken: the "do not implement"
  below was reversed. Optional OAM decay shipped v2.1.4 (F2.3), commit
  `09e91360`, opt-in and default-OFF: `oam_decay_cycles` in
  `crates/rustynes-ppu/src/ppu.rs`, the `[emulation] oam_decay` toggle in
  `crates/rustynes-frontend/src/config.rs`, documented in `docs/ppu-2c02.md`
  §"OAM decay". PPUSTATUS open-bus decay is a documented coarse approximation in
  the same doc.)* by-design omission; no game depends.
  Document only; do not implement. Source:
  [v1.4.0](archive/plans/v1.x/v1.4.0-fidelity-plan.md), [v1.5.0](archive/plans/v1.x/v1.5.0-lens-plan.md).
  Target: **by-design (documented)**.

### 6d. By-design non-targets (recorded for completeness — do NOT implement)

- `mmc3_test_2/6` (NEC rev B) — RustyNES defaults to Sharp rev A; mutually
  exclusive (R6). *(2026-10-07: the default stays rev A. An opt-in per-game or
  config override that runs the ROM under NEC is scheduled for **v3.1.0** as
  `T-MMC3-NEC-OVERRIDE` (D20). The NEC variant has been selectable by NES 2.0
  submapper since v2.9.6.)*
- `cpu_reset` full-protocol ×2 (interactive) — needs an externally-timed reset the
  headless handler can't supply (R7).

---

## 7. Mapper / coverage gaps

Mapper coverage is **191 families** on `main` at v3.0.0 (51 Core / 109 Curated / 31 BestEffort, honesty-gated). Gaps
are ROM-availability/coverage and a detection follow-up — none affect the oracle.

> Corrected 2026-08-14 (v2.3.4 Workstream D): this said **168**, the pre-v2.2.3
> figure. Counted from the tree rather than from another document —
> `mapper_tier()` in `crates/rustynes-mappers/src/tier.rs` is the authoritative
> supported list (it returns `None` for anything `parse` does not support), and
> its match arms name **172** distinct families including mapper 0. That agrees
> with `docs/STATUS.md`, which remains the single source of truth for the
> published number.

- `[~]` **Next reusable-ASIC BMC/pirate cores (G1 continuation → ~170–185)** —
  *(150 → 168 shipped in v1.7.0 beta.1; the → ~170–185 continuation is a
  v1.8.9 beta.6 item where free dumps exist.)*
  FK23C / COOLBOY / MINDKIDS / Sachen / Waixing / Kaiser clusters, honesty-gated.
  The long-tail toward the full ~300–370 set continues incrementally. Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) G1; [v2.0.0 plan](archive/plans/v2.x/v2.0.0-master-clock-plan.md)
  E. Target: **v1.7.x → v2.0+**. Files: the per-board `crates/rustynes-mappers/src/mNNN_<board>.rs` modules (these were `sprintN.rs` until the v2.2.3 rename).
  *(2026-09-29: breadth is **174 families** (v2.3.4 added 154 and 243). The
  continuation stays partial; the next batch — 37/47, 12, 44/45/49,
  74/191/192/194/195, 105, 115/121, 163, 228, 83/91/153 over the existing MMC3
  and FCG/MMC1 cores — is **v2.9.6** in the line plan.)*
  *(2026-10-07: v2.9.6 shipped 17 families (174 → 191). The next batch is
  ranked by real titles (maintainer decision D26): 8 (FFE), 158, 207, 116,
  114/182/215, 197, 165, 172/173, 230, 235, 252, in **v3.2.0**
  (`T-MAPPER-BREADTH-V3`). The long tail continues in **v3.8.0**. Each family is
  first checked against the maintainer's library in `$RUSTYNES_ROM_LIBRARY/` (D21).
  [Line plan](plans/v3.1-to-v4.0-line-plan.md).)*
  *(2026-12-19: **265 families** on `main`. v3.2.0 shipped 17 (191 → 208), v3.7.2
  nine (217), v3.7.4 five (222), and v3.8.0 has 43 page-written boards in two
  batches (#775, #781). The boards still missing from its list are in the
  [v3.8.0 plan](plans/v3.8.0-plan.md), "Mappers".)*
- `[~]` **Zero-library mappers (no freely-available ROM)** — families 28, 29, 31,
  39, 81, 174, 179 have no freely-available dump, so they have no committed
  screenshots (register-decode unit-tested only). Source: the standing
  mapper-ROM-coverage policy. Target: **backfill via homebrew if available / TBD**.
  Files: `tests/roms/external/`, `screenshots/`. *(2026-09-29: partly wrong
  when written. **28** and **31** have had committed coverage snapshots since
  v1.6.0 (commit `c286e632`):
  `crates/rustynes-test-harness/tests/snapshots/external_coverage__mapper_028_Action53_*.snap`
  and `..._mapper_031_INL_NSF_2a03puritans.snap`, plus
  `screenshots/besteffort/mapper-031-INL-NSF/`. Still none for **29, 39, 81,
  174, 179** (`tests/roms/external/mapper-029-RET-CUFROM/` exists but is empty).
  Target: **v2.9.6** tier promotions, where a legal homebrew ROM exists.)*
  *(2026-10-07: v3.2.0's dump-corpus sweep (`T-DUMP-CORPUS`, D21) searches
  `$RUSTYNES_ROM_LIBRARY/` for 29, 39, 81, 104, 174, 179, 238, 261, 194, 195 and the 16
  high-id boards. A local dump now counts as evidence for promotion when the
  committed record names the title, the hash, the frames checked and a
  screenshot (D23, `T-CURATED-EVIDENCE`). The dumps themselves are never
  committed.)*
- `[x]` **`m176` Waixing FS005 detection follow-up** — three `.WXN` Chinese dumps
  are misdetected as m30 (UNROM-512). Not an m30 bug. Source: the blank-boot-fixes
  memory note. Files: `crates/rustynes-mappers`, frontend `game_db`.
  **DONE (2026-08-14, v2.3.4 Workstream B) for two of the three ROMs; the third is
  recorded as an honest residual below.**

  FS005 (submapper 2) is implemented in `m176_bmc_fk23c.rs` from the NESdev wiki
  page alone -- no reference-emulator source was consulted for any of it, unlike
  the FK23C banking transforms in the same file, which remain a disclosed Mesen2
  derivation. What the submapper adds: the `$A001` RAM Configuration Register
  (32 KiB banked WRAM, the register-window disable, and the mapper-195-like mixed
  CHR-ROM/CHR-RAM mode), two-bit `$A000` mirroring with single-screen pages gated
  on that register, the `$46`/`$47` bank-select swap (which does *not* apply to
  `$06`/`$07`), and PRG A21-A25 from `$5xx0.3/7` + `$5xx2.5/6/7`. The
  MMC3-compatible registers also moved from the stock `$E001` decode mask to the
  board's documented `$E003`, so a write to `$9FFF` no longer aliases `$8001`.

  Detection is a dispatch rule rather than a game-database entry, because the
  header is self-refuting rather than merely unusual: **mapper 30 with any
  CHR-ROM at all cannot be UNROM-512**, which is a CHR-RAM-only board. Genuine
  mapper-30 images declare zero CHR-ROM and are untouched -- `Wampus` and
  `PROTO DERE.NES` still take the m30 path and their baselines did not move.

  Result: `Mo Shen Fa Shi` and `Shui Hu Zhuan` boot to their title screens and
  menus (previously blank). `Chu Liu Xiang` went blank -> a flat grey frame: it
  is no longer stuck before the PPU is enabled, but it renders no tiles, and it
  is **not** fixed.

  A static scan of all three PRG images narrows it. Every one of them stores to
  the protection triple `$5000`/`$5010`/`$5013` and writes `$A001` 13-29 times, so
  the copy-protection path is exercised by the two that work — it is not the
  differentiator. The one structural difference is the mirroring register:

  | ROM | `STA $A000` sites | boots |
  | --- | ---: | --- |
  | `Mo Shen Fa Shi` | 2 | yes |
  | `Shui Hu Zhuan` | 4 | yes |
  | `Chu Liu Xiang` | **0** | no |

  `Chu Liu Xiang` never writes `$A000` at all, so it runs on whatever the register
  powers up as. The wiki gives that as **`$00` = Vertical**, while `Fk23c::new`
  seeds `mirroring` from the iNES header (Horizontal here) — and on a board that
  *has* a mirroring register the header bit describes nothing. That is the
  leading hypothesis and it is cheap to test.

  It is deliberately **not** applied yet: wrong mirroring produces a scrambled or
  duplicated screen, not an empty one, so it does not on its own explain a frame
  with no tiles. Changing power-on state to chase a hypothesis that cannot be
  observed on the only ROM that exercises it would be a speculative edit with no
  measurement behind it. The next step is a CPU trace of where `Chu Liu Xiang`
  ends up, not another guess.

  <details>
  <summary><b>Historical — how this item was scoped, before FS005 existed.</b>
  Superseded by the status above; kept because two of its conclusions were
  wrong and the record of that is worth more than a tidy entry.</summary>

  An earlier pass in this same workstream recorded this as "blocked on ROM
  availability" after `find -iname '*.wxn'` returned zero files. **That was
  wrong.** The `.WXN` above is the `(Wxn)` tag in the FILENAME, not a file
  extension: the three dumps are `Chu Liu Xiang (Ch) (Wxn).nes`, `Mo Shen Fa Shi
  (Ch) (Wxn).nes` and `Shui Hu Zhuan (Ch) (Wxn).nes`, staged under
  `tests/roms/external/mapper-030-UNROM512/` precisely *because* they are
  misdetected. All three booted blank at the time this was written; two boot
  correctly now.

  The misdetection is objectively provable from the headers: each declares
  **mapper 30 with 256 KiB of CHR-ROM**, and UNROM-512 has no CHR-ROM at all, so
  the header cannot be describing the board it claims. That reasoning still
  holds and is what the shipped detection rule uses.

  What blocked the fix was that the destination board was not implemented.
  NESdev `INES_Mapper_176` describes mapper 176 as the 8025 enhanced-MMC3
  chipset with incompatible variants split by NES 2.0 submapper: **submapper 1 is
  BMC-FK23C, which is what `m176_bmc_fk23c.rs` implemented; these Waixing dumps
  need submapper 2, `WAIXING-FS005`.** The parenthetical characterisation of
  FS005 here as "swapped outer-bank registers, extra WRAM, its own address mask"
  was a guess from the wiki's summary table and is **imprecise**: the swap is of
  MMC3 bank-select values `$46`/`$47` only, and the address mask is a solder-pad
  setting shared with the other submappers. See the board table in
  `docs/mappers.md` for what it actually is.

  </details>
- `[x]` **Harness cannot see game-database fixes (v2.3.4 Workstream B).** The
  coverage harness loads ROMs with `Nes::from_rom(&bytes)` and never applies the
  per-game database, while the frontend rewrites the header first via
  `game_db::apply_header_overrides`. So any fix delivered through the DB is
  invisible to the regression net, and the ROM boots correctly for users while
  the harness reports it blank.

  Confirmed on **Seicross**: PR #127 fixed it by adding a DB entry setting
  mapper 185 **submapper 4** (`game_database.txt`: `F05FF0A, NTSC, 185, 4, ...`),
  and the staged dump is plain iNES with no submapper field of its own — so
  under the harness it loads as submapper 0 and hangs in its copy-protection
  loop. The fix is real; the net simply cannot observe it. Options: teach the
  harness the frontend load path (needs `game_db` reachable from the harness —
  it currently lives in `rustynes-frontend`), or record these as
  harness-limited. Until then, treat a blank boot on a DB-covered ROM as
  unproven rather than as a defect. Files:
  `crates/rustynes-test-harness/tests/common/mod.rs` (`load_nes`),
  `crates/rustynes-frontend/src/game_db.rs`.

  **RESOLVED (2026-08-14): the harness now takes the frontend load path.** The
  database was extracted from `rustynes-frontend` into its own `rustynes-gamedb`
  crate, which the harness depends on; `load_nes` applies
  `apply_header_overrides` before `Nes::from_rom`, exactly as the frontend does.
  `rustynes-frontend` re-exports it as `crate::game_db`, so no call site moved,
  and the user-overlay path became injectable (`set_overlay_dir`) rather than
  hard-wired to the frontend's config directory, so the harness cannot
  accidentally pick up a developer's local overrides.

  **Seicross now renders under the harness**, closing the loop on PR #127. So
  does `AV Pachi-Slot` (DB maps m148 -> m3), which had been blank. The risk this
  introduces was measured rather than assumed: 25 staged ROMs have their
  mapper or submapper changed by the DB, all 25 were run, and none went blank.
- `[ ]` **Broken-boot residuals (blank/incomplete render)** — the v1.6.0 E-mapper
  coverage pass documented broken-boot cases (e.g. around m50/51/205/245/290 +
  m244/250 + some Vs.System multicart/menu titles). The m30/m80/m185 blank-boot
  fixes landed; remaining broken-boots + the multicart/Vs-menu `capture_override`
  boot-smoke polish are open. Source:
  `docs/archive/testing/v1.6.0-e-mapper-coverage-2026-06-18.md`; the blank-boot-fixes memory
  note; the coverage-harness reuse note. Target: **v1.7.x / follow-up**. Files:
  `crates/rustynes-test-harness/tests/external_coverage.rs`, `screenshots/`.

  **Boot-panic characterisation (2026-08-14, v2.3.4 Workstream B).** These were
  being carried as "~60 boot panics". That number was wrong: it conflated insta
  snapshot mismatches with actual panics. Classifying every `panicked at` line in
  the full sweep by its panic *site* gives 42 insta snapshot assertions (baseline
  drift, not failures to run), 6 load rejections, and **one real defect**:

  | class | count | detail |
  | --- | ---: | --- |
  | insta snapshot assertion | 42 | baseline drift; resolved by re-blessing |
  | load rejected | 6 | see the corrected corpus-wide figures below |
  | **arithmetic overflow inside a mapper** | **1** | **`m016_bandai_fcg.rs`: `attempt to add with overflow`** |

  **Correction: the load-rejection count above is from a FILTERED run and is
  wrong as a corpus figure.** A full unfiltered sweep reports **37**, and 25 of
  those turned out to be the game-database mapper-0 defect (see the entry above),
  not board-size problems at all. After that fix the corpus-wide total is **12**,
  in three classes, none of them a defect in existing code:

  | class | count | detail |
  | --- | ---: | --- |
  | ~~mapper not implemented~~ | ~~5~~ **0** | **243** and **154** are now IMPLEMENTED (see below); all 5 ROMs boot |
  | header/size mismatch — needs a per-board decision | 6 | CPROM (m13) x3 "expects 32 KiB PRG, got 16384/131072"; m58 `Study and Game 32-in-1` "CHR-ROM size 0"; m146 `Lucky 777` x2 (`.nes` + `.zip`) "16384 is not a non-zero multiple of 32 KiB" |
  | corrupt dump | 1 | `vs-system/VS Castlevania Hack.nes` — "rom magic bytes do not match" |

  **Mappers 154 and 243 were newly surfaced gaps, and are now CLOSED.** They
  became visible precisely because the database is now applying its *legitimate*
  non-zero overrides through the harness: `Devil Man` is headered m88 and the DB
  correctly corrects it to 154, and the Sachen 74LS374N set is headered m150 and
  corrected to 243. The corpus could never see either before.

  Both are implemented (v2.3.4), taking mapper breadth to **174 families**.
  Neither needed a new type. 154 is mapper 88 plus a one-screen nametable bit, so
  it is a third `Namco118Board` variant; 243 is the same ASIC as mapper 150 on a
  different PCB -- NESdev says so under its Errata -- so it is a `Sa020aBoard`
  variant with a different bank decode. `Devil Man` boots to its intro cutscene
  and `Honey Peach` to gameplay, verified by looking at the frames; all 17 ROMs
  under `mapper-088-` and `mapper-150-` now pass the sweep with zero failures.
  Both are `BestEffort`: their dumps are staged but not redistributable.

  The six header/size mismatches remain an **unadjudicated** per-board question
  (reject as today, mirror/pad the image, or treat the header as advisory), not a
  bug to fix generically.

  The last one was a genuine bug and is **fixed**: the Bandai FCG I2C EEPROM byte
  address is a `u8` advanced as `(self.addr + 1) & self.addr_mask()`, and
  `addr_mask()` is `0xFF` on every chip but the X24C01 — so the mask was written
  to express a counter that rolls over, but the add traps on the wrap first in a
  debug build. Now `wrapping_add(1)`, which is what the hardware ring does; the
  mask still confines the X24C01 to seven bits.

  Recording all of this so the count stops being folded into "panics".

  *(2026-09-29: still open. `Chu Liu Xiang` still renders no tiles
  (`docs/mappers.md` "remains open"), and the six header/size mismatches are
  still unadjudicated. Target: **v2.9.6**, the mapper release.)*
  *(2026-10-07: the header/size mismatches **are** adjudicated, by v2.9.6:
  rejected. `UNSUPPORTED` in
  `crates/rustynes-test-harness/tests/external_coverage.rs:141-182` refuses
  each by name with a typed reason: three CPROM, m58 *Study and Game*, two m146
  *Lucky 777*, and a non-iNES Vs. hack. *Chu Liu Xiang* is still blank and sits
  in the KNOWN_BLANK list. It is scheduled for **v3.2.0** as `T-KNOWN-BLANK`,
  with a CPU trace first and the mirroring-register power-on hypothesis to
  test.)*
- `[x]` **`m301` / `m348` UNIF board-map entries** — *(done; verified against the
  tree 2026-08-14, v2.3.4 Workstream D: `unif.rs:246` maps board `"8157"` -> 301
  and `unif.rs:270` maps `"830118C"` -> 348, both covered by the board-map tests
  at `unif.rs:513` / `:540`. This entry was stale, not open — it had been
  completed and never checked off, which is why §7 was re-read against the code
  rather than trusted as prose.)* Source: v1.6.0 fix train;
  [v2.0.0 plan](archive/plans/v2.x/v2.0.0-master-clock-plan.md) E (UNIF).
  Target: **v1.7.x → v2.0+**. Files: `crates/rustynes-mappers` UNIF board map.
- `[x]` **Snapshot re-bless after blank-boot fixes** — *(done; v1.8.9 reconcile: commit
  `c286e63` re-blessed the `external_coverage` snapshots after the m30/m80/m185 fixes. Any
  FUTURE broken-boot fixes in beta.6 will need their own re-bless — that residual stays `[M]`.)*
  Source: the blank-boot-fixes memory note.
- `[x]` **`.zip`/`.7z`/`.fds` coverage-harness support (#59)** — *(shipped; v1.8.9
  reconcile: `external_coverage.rs` discovers `.zip`/`.7z`/`.fds` and `tests/common/mod.rs`
  `load_nes()` unwraps archives + routes FDS through `Nes::from_disk()`.)* mirror the
  frontend load dispatch so it can screenshot archived/FDS ROMs. Source: v1.7.0
  beta.5 carryover (#59). Files:
  `crates/rustynes-test-harness/tests/external_coverage.rs` +
  `crates/rustynes-test-harness/tests/common/mod.rs`.
- `[ ]` **Full ~300-mapper set + 100% TASVideos compatibility** — the original
  ambitious v1.0.0 bar, redefined down to "production-quality + hardware-accurate"
  and pursued incrementally ever since. Source:
  [v1.0.0 synthesis](archive/plans/v1.x/v1.0.0-synthesis-plan.md); [ROADMAP](ROADMAP.md).
  Target: **long-tail / no fixed version**. *(2026-09-29: unchanged — 174
  families; **v2.9.6** adds the next batch, the rest stays long-tail.)*
  *(2026-10-07: 191 families at v3.0.0. Breadth now follows real titles (D26):
  **v3.2.0**, then **v3.8.0** for the long tail. "100% TASVideos" stays a
  direction, not a gate. The 2026-10-06 ecosystem survey found no fixed
  TASVideos NES compatibility set to measure against: its NESAccuracyTests page
  is a results table, and which emulators it currently accepts was not
  verified.)*
  *(2026-12-20: 265 families since v3.8.0; 222 in v3.7.4 to v3.7.6.)*

---

## 8. Reach / polish (v1.7.0 H4/H5/H6) — not yet on `main`

- `[x]` **Per-game `<rom>.json` config overrides + DIP editor + lag counter
  (H4)** — *(shipped; v1.8.9 reconcile: `crates/rustynes-frontend/src/per_game.rs` (the
  `<rom>.json` overlay, region/mapper/submapper/mirroring/DIP, data-dir overlay wins over the
  sibling); lag counter in `emu.rs` + `ui_shell.rs`. Determinism firewall: overrides flow
  through the v1.2.0 game-DB path; the core + harness never read files.)* Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H4. Files: `crates/rustynes-frontend/src/per_game.rs`.
- `[x]` **i18n framework (H5)** — *(shipped; v1.8.9 reconcile:
  `crates/rustynes-frontend/src/i18n.rs` — compile-time string catalogs, `tr(Key::*)` +
  `CURRENT_LOCALE` atomic, English (byte-identical default/fallback) + Spanish; wasm-safe.
  Further per-panel string conversion can continue per the established pattern.)* Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H5. Files: `crates/rustynes-frontend/src/i18n.rs`.
  *(2026-09-29: the framework stays closed; moving the remaining literal strings
  in the deeper panels to EN/ES is **v2.9.7** in the line plan.)*
- `[x]` **Web / wasm parity (H6)** — *(shipped; v1.8.9 reconcile: File System Access
  API + `?settings=` in `wasm_io.rs` + `wasm_share.rs`, Gamepad API in `wasm_gamepad.rs`,
  PWA/offline via `crates/rustynes-frontend/web/manifest.webmanifest` +
  `crates/rustynes-frontend/web/sw.js`.)* File System Access API,
  Gamepad API, PWA/offline, base64 `?settings=` share-links. Source:
  [v1.7.0](archive/plans/v1.x/v1.7.0-forge-plan.md) H6. Files: `crates/rustynes-frontend` (wasm) + `web/`.

---

## 9. Mobile (v1.8.0 Android / v1.9.0 iOS) — entirely future

Both mobile plans are locked but unstarted (no mobile crates on `main`). Each
ships a focused MVP and defers the same heavyweight subsystems to a follow-up
mobile point release.

*(2026-09-29: this preamble is three months stale — `rustynes-mobile`,
`rustynes-android`, `rustynes-ios` and the `android/` + `ios/` apps are all on
`main`, and every entry below shipped except the Android debugger surface. What
is genuinely open for mobile is not catalogued here: FDS/NSF loading on the
bridge, Vs. DualSystem on mobile and the SOCD switch (**v2.9.7**), the device
run and the iOS first compile (**after v3.0.0**, line plan "Mobile"), and the
app stores (**after the v3.x hardware release**).)*

*(2026-10-07: FDS/NSF loading, Vs. DualSystem and the SOCD switch shipped on
the bridge at v2.9.7; their device rows are T1-T12 of the run sheet. In the
[v3.1 → v4.0 line plan](plans/v3.1-to-v4.0-line-plan.md):

- the device run belongs to the hardware release (ADR 0043 Decision 2), which
  D29 placed at the end of v3.9.x, so the stores ("after the v3.x hardware
  release", above) come at the end of v3.9.x too;
- the mobile extras are **v3.7.0** (D24): iOS box art, widget and external
  display, and the EQ and cheat database on both apps;
- the zero-copy framebuffer (MOB-06) follows UniFFI 0.33;
- Android API 37 is **v3.6.0**;
- signing and the store listings are **v3.9.x** (D18).)*

- `[x]` **v1.8.0 "Android" MVP** — *(shipped v1.8.0, commit `e83f8d35`:
  `crates/rustynes-mobile` (UniFFI bridge) + `crates/rustynes-android` (JNI/NDK
  host) + the Compose app under `android/`; ADR 0024.)* a hybrid + focused-MVP Android frontend.
  Source: [v1.8.0 plan](archive/plans/v1.x/v1.8.0-android-plan.md). Target: **v1.8.0**.
- `[x]` **v1.9.0 iOS / iPadOS MVP** — *(shipped v1.9.0 "Sunrise", commit
  `aecbb1b3`: `crates/rustynes-ios` + the SwiftUI app under `ios/RustyNES/`
  over the same `rustynes-mobile` bridge; ADR 0026. Interim TestFlight only.)* SwiftUI + Metal over a shared
  `rustynes-mobile` bridge; cross-device `.rns` + battery-SRAM portability is
  in-scope. Source: [v1.9.0 plan](archive/plans/v1.x/v1.9.0-ios-plan.md). Target: **v1.9.0**.
- `[x]` **Mobile Lua scripting** — *(shipped: bridge v1.8.6, commit `f0fde6ea`
  (`load_script` / `drain_script_log` in `crates/rustynes-mobile/src/lib.rs`
  over `rustynes-script`); Android host in `android/.../MainActivity.kt`; iOS
  v1.9.6 "Link", commit `b24a46fe` (`ios/RustyNES/AppModel.swift`).)* deferred on both platforms (mlua/ NDK + arm64
  cross-compile work; gated behind a later increment / "Developer" toggle).
  Source: [v1.8.0](archive/plans/v1.x/v1.8.0-android-plan.md), [v1.9.0](archive/plans/v1.x/v1.9.0-ios-plan.md).
  Target: **v1.8.x / v1.9.x**.
- `[x]` **Mobile RetroAchievements** — *(shipped: bridge v1.8.6, commit
  `e9d0802b` (`ra_login_password` / `ra_login_token` / `ra_achievement_list` in
  `crates/rustynes-mobile/src/lib.rs` over the extracted `rustynes-ra`); iOS
  v1.9.6, `ios/RustyNES/RetroAchievementsModel.swift`.)* deferred on both (needs a Compose / SwiftUI
  OAuth login UI + keychain token + privacy disclosure over the cross-compiled
  rcheevos). Source: [v1.8.0](archive/plans/v1.x/v1.8.0-android-plan.md),
  [v1.9.0](archive/plans/v1.x/v1.9.0-ios-plan.md). Target: **v1.8.x / v1.9.x**.
- `[x]` **Mobile netplay** — *(shipped: direct-IP / LAN v1.8.6, commit
  `a9ff2f8e` (`np_join`), and room-code CGNAT/TURN v1.8.7, commit `b44fbf48`
  (`np_host_room` / `np_join_room`), both in `crates/rustynes-mobile/src/lib.rs`
  over `rustynes-netplay`'s `netplay-client`; iOS v1.9.6,
  `ios/RustyNES/NetplayModel.swift`. Live cross-NAT verification is still the
  §3 `[M]` item.)* deferred on both; the transport is the blocker (mobile
  NAT/CGNAT + iOS background limits) → local Wi-Fi / GameKit / TURN later; ties to
  the desktop TURN carryover in §3. Source:
  [v1.8.0](archive/plans/v1.x/v1.8.0-android-plan.md), [v1.9.0](archive/plans/v1.x/v1.9.0-ios-plan.md).
  Target: **v1.8.x / v1.9.x**.
- `[~]` **Mobile egui debugger surface** — *(2026-09-29: iOS has a native
  read-only debugger instead of an egui embed — `ios/RustyNES/DebuggerView.swift`
  (CPU registers, disassembly, RAM hex, step-frame), v1.9.9 "Workshop", commit
  `70a971bf`. Android has no debugger surface; the egui spike in
  `crates/rustynes-android/src/lib.rs` was replaced. Remaining: an Android
  surface, if wanted. Target: **unscheduled**.)* *(2026-10-07: wanted (D24). The
  Android debugger is scheduled with the zero-copy bridge (MOB-06), in **v3.7.0**
  or the first release after UniFFI 0.33 releases `&mut [u8]`.)* kept only as an optional sideload
  power-user overlay (Android) / a future hybrid embed (iOS), not a first-class
  mobile surface. Source: [v1.8.0](archive/plans/v1.x/v1.8.0-android-plan.md),
  [v1.9.0](archive/plans/v1.x/v1.9.0-ios-plan.md). Target: **v1.8.x / v1.9.x**.
- `[x]` **iCloud / cross-device save-state sync** — *(shipped v1.9.7 "Relay",
  commit `6c8ac609`: `ios/RustyNES/CloudSaveStateSync.swift`
  (`CloudSaveStateSync` over the CloudKit private database) plus
  `CloudConfigSync.swift`.)* a future note in the iOS plan
  (the format is platform-independent; the sync layer is not built). Source:
  [v1.9.0 plan](archive/plans/v1.x/v1.9.0-ios-plan.md). Target: **TBD**.
- `[x]` **Host-localizable bridge warnings (warning-code enum)** — *(iOS half
  shipped v2.0.5, commit `2cd53129`: `EmulatorCore.drainWarnings()` in
  `ios/RustyNES/EmulatorCore.swift` maps each `HostWarning` through
  `String(localized:)`, with EN + ES entries in
  `ios/RustyNES/Localizable.xcstrings`. **Desktop/wasm half: v3.5.0 (`FE-06`).** The
  enum and its English text moved to `rustynes-core` (`rustynes_core::HostWarning`,
  module `host_warning`), the surface the desktop and browser share with the
  bridge; the bridge declares it to UniFFI as a remote enum (generated Kotlin /
  Swift identical apart from doc comments, C header identical). Measured on the
  way: the desktop and browser carried NO copy of either message (`rg` over
  `crates/rustynes-frontend/src` finds neither text), because neither warning has
  a producer there: `PreTimebaseMovie` is produced nowhere since v2.9.8, and
  `RecoveredFromInternalError` needs an unwinding panic, which the desktop's and
  browser's release profile (`panic = "abort"`) never has. So there was no
  literal to migrate; a desktop or browser warning added later takes its code and
  English from the core.)* the
  `rustynes-mobile` bridge previously handed the host a pre-composed *English*
  advisory string for the pre-v2.0.0 movie/epoch notice (`movie_play` →
  `drain_warnings`). **Bridge + Android DONE (v2.0.3 + v2.0.4):** v2.0.3 added the
  stable `HostWarning` code/enum + `drain_warning_codes()` (with `drain_warnings()`
  preserved verbatim so existing hosts are unbroken); v2.0.4 wired the **Android**
  host to drain the codes and resolve each through a device-locale string resource
  (`host_warning_pre_timebase_movie`, en + es) after a `.rnm` load. **Remaining:** the
  **iOS** half (`Localizable`) — v2.0.5–v2.0.8 iOS train — and, optionally, migrating
  the desktop/wasm frontends off their own English literals onto the same code (they
  stay in parity today because `HostWarning::message()` is byte-identical). Files:
  `crates/rustynes-mobile/src/lib.rs`, `android/app/src/main/.../MainActivity.kt`,
  `android/app/src/main/res/values{,-es}/strings.xml`. Target: **iOS half v2.0.5–v2.0.8**.

---

## 10. Maintainer-manual verifies (CI cannot self-certify)

Consolidated cross-reference of every item that needs a human, a device, a live
account, or a hosted deploy (all also listed under their theme above).

- `[M]` **F1 — on-device touch UX** — the web touch-control layer can't be
  exercised headlessly; verify on a real touch device. Standing since
  [v1.2.0](archive/plans/v1.x/v1.2.0-curator-plan.md). Target: **maintainer-manual**.
- `[M]` **F3 — live-netplay host/TURN connectivity matrix** — see §3; flip
  `docs/netplay-webrtc.md` §4 to "Verified" afterward. Standing since
  [v1.2.0](archive/plans/v1.x/v1.2.0-curator-plan.md). Target: **maintainer-manual**.
- `[M]` **Browser RA auth-proxy deploy + live-account verify** — §4 (ADR 0015).
  Target: **maintainer-manual**.
- `[M]` **A/V recording, HD-audio, shader/NTSC visual output** — §5; no codec /
  audio / GPU-validation path in CI. Target: **maintainer-manual**.
- `[M]` **GPU-timing crash-fix verify** — the v1.5.0 `TIMESTAMP_QUERY_INSIDE_ENCODERS`
  startup-crash fix can't be exercised on headless CI; re-test the release binary.
  Source: v1.5.0 release notes. Target: **maintainer-manual**.
- `[M]` **egui render / pointer-event verify** — v1.6.0 release carryover; headless
  CI can't exercise GPU render or egui pointer events. Target: **maintainer-manual**.
- `[M]` **Snapshot re-bless after blank-boot fixes** — §7. Target:
  **maintainer-manual**.

*(2026-09-29: every `[M]` above is still open. Targets: F1 on-device touch UX
→ **v3.x hardware-verification release (ADR 0043)** with the other device runs;
F3 and the browser-RA deploy/verify → **after v3.0.0**, external hosting (line
plan); the A/V, HD-audio, shader/NTSC, GPU-timing and egui-render verifies →
**unscheduled**. The snapshot re-bless is a standing chore, not a single item:
the original re-bless is done (§7, commit `c286e632`) and each future
broken-boot fix re-blesses its own snapshots, which next applies in **v2.9.6**.)*

*(2026-10-07, DOC-01: F1 and the other device runs belong to the hardware
release, which D29 placed at the end of v3.9.x; F3 and the browser-RA deploy
are **v3.4.0** (hosting, D19); the A/V, HD-audio, shader/NTSC, GPU-timing and
egui-render verifies stay **unscheduled**. The "next applies in v2.9.6" above
is history: v2.9.6 shipped, and the re-bless rule is now enforced by the epoch
fingerprint gate (`T-EPOCH-FINGERPRINT`, v3.1.0), which fails a moved output
until the epoch rises.)*

---

## 11. CI / tooling follow-ups (proposed, not yet implemented)

- `[x]` **`cargo-hack` mutually-exclusive feature clippy in CI** — *(CLOSED by a
  DIFFERENT mechanism than proposed, so read the distinction rather than the tick.
  `cargo-hack` was never adopted; instead the combos are **enumerated explicitly**
  in `.github/workflows/ci.yml` — `scripting` (line 286), `scripting,hd-pack`
  (288), `retroachievements` (290), `full` (297), `rustynes-mappers
  --no-default-features` (311), and three wasm32 combos including
  `browser-cheevos` (483, 485, 491). The coverage gap the entry describes is
  closed; the powerset tool is not in use, and enumeration means a NEW feature is
  not covered until someone adds a line. That residual risk is the reason this is
  struck with an explanation instead of silently.)* the
  `scripting` / `scripting,hd-pack` / `retroachievements` (and the new
  `script-ipc` / `browser-cheevos`) clippy combos ran **only locally / in the
  pre-commit hook**, and the gap that mattered (`--fix` can strip cfg-gated code
  another feature needs) is closed — by enumeration in the CI lint job rather
  than by a feature powerset. Source: the CI-optimization memory note (PR #120
  proposals). Files: `.github/workflows/ci.yml`.
- `[x]` **Free arm64 CI leg** — *(SHIPPED, commit `b39889cc`. Evidence:
  `ubuntu-24.04-arm` is in BOTH matrix arms of `.github/workflows/ci.yml`
  (lines 249 and 252), so it runs on the light PR matrix as well as the full one;
  `test (ubuntu-24.04-arm)` was observed green on PR #426.)* `ubuntu-24.04-arm`
  was free on public repos and ran in parallel, which is why it was proposed.
  Source: CI-optimization note.
- `[x]` **`dorny/paths-filter` per-job skips** — *(CLOSED v2.3.9 "Crucible". The
  `CI success` aggregator this entry names as the prerequisite exists at
  `.github/workflows/ci.yml:712`, `always()` over all nine job groups; the `lint`
  job and its siblings gate on `needs.changes.outputs.code`; and v2.3.9 added a
  SECOND filter step so `test-roms` is path-gated at review time. The reason it
  needed two steps is worth carrying: `predicate-quantifier` is **step-level**,
  `code` needs `every` for its `!` exclusions to work at all, and `accuracy` is a
  list of ALTERNATIVES that becomes unsatisfiable under `every` — a one-step fix
  would have silently disabled the accuracy battery while repairing the other
  gate.)* needs a `ci-success` aggregator job. A doc-only paths-filter gate landed
  in #124; the broader per-job skips followed.
- `[ ]` **`merge_group`** — *(NARROWED 2026-08-20: the companion clause, a light
  PR matrix, has **shipped**. `.github/workflows/ci.yml:246-252` selects
  `["ubuntu-latest", "ubuntu-24.04-arm"]` for a regular PR and the full four-OS set
  otherwise — with `release/*` head branches deliberately taking the FULL matrix,
  which is why a release PR still runs macOS and Windows. Only the merge queue
  itself remains, and no `merge_group` trigger exists in any workflow.)* the
  highest runner-minute saver but higher risk; maintainer decision pending.
  Source: CI-optimization note. Target: **TBD (maintainer decision)**.
  *(CORRECTED 2026-09-29: "no `merge_group` trigger exists in any workflow" was
  false when written. `.github/workflows/ci.yml:29` has carried `merge_group:`
  since v1.6.0 (commit `91e634e1`, #120), with a comment that it is inert until
  the queue is enabled and routes a queued PR to the full four-OS matrix. What
  is actually missing is the queue: the repository's only ruleset,
  "Protect (Default)", has `deletion`, `non_fast_forward` and
  `required_status_checks` rules and no `merge_queue` rule (read via
  `gh api repos/doublegate/RustyNES/rulesets` on 2026-09-29). So the remaining
  work is one repository setting, still a maintainer decision. Target:
  **unscheduled**.)*
  *(2026-10-07: offered to the maintainer with the v3.1 → v4.0 planning
  decisions, and not chosen (D25 took the AccuracyCoin re-sync, the v1.8.x
  checklist and RA hardcore approval, and left the merge queue out). It stays
  open and unscheduled; turning it on is still one repository setting.)*
- `[x]` **`cargo-nextest` adoption** — *(REJECTED, WONT-FIX in v1.8.9-beta.1,
  commit `a4b494cd`. The NOTE on the `test` job in `.github/workflows/ci.yml`
  records why: nextest runs `cargo metadata --all-features` internally, which
  this workspace cannot resolve — `scripting` (mlua) and `script-wasm`
  (piccolo) are mutually exclusive — and it offers no override, so it exits 101
  before running a test.)* ~1.3–1.5× test speedup but needs a separate
  `cargo test --doc` step and no retries. Source: CI-optimization note. Target:
  **TBD**.
- `[x]` **`full` native feature alias (#54)** — *(shipped; v1.8.9 reconcile: the `full`
  feature in `crates/rustynes-frontend/Cargo.toml` + the `full-run`/`full-build` aliases in
  `.cargo/config.toml`.)* an umbrella feature for the maximal native build. Source: v1.7.0
  beta.5 carryover. Files: `crates/rustynes-frontend/Cargo.toml`, `.cargo/config.toml`.
  *(2026-09-29: the alias stays closed; PUBLISHING `full` release binaries
  beside the default ones is a separate, open item — **v2.9.7**, a maintainer
  decision in the line plan.)*
- `[x]` **Re-sync the vendored `100thCoin/AccuracyCoin` test-ROM oracle** — DONE in
  the **v2.0.1 AccuracyCoin re-sync PR**. Re-synced to upstream `main` commit
  `71f57fb` (2026-06-26): re-extracted `SOURCE_CATALOG.tsv` (**144 -> 146 rows /
  139 -> 141 assigned tests**), replaced the runtime `.nes` with the upstream build
  (ca65 toolchain present but the upstream ships a prebuilt ROM), bumped the
  `catalog_has_exactly_146_entries` + `entry_by_index_is_zero_based` drift-guards +
  the rustdoc, corrected the stale `README.md` extraction-recipe pointer (now an
  inline recipe: walk `Suite_*`/`table` blocks, resolve each `result_symbol` to its
  `result_X = $ADDR`), and re-verified the pass rate. The two existing-test upstream
  fixes (`"$2002 Flag Timing"` page-boundary, `"Sprites On Scanline 0"` error code)
  folded in cleanly with no change to RustyNES's result. The two new PPU tests were
  added: `"ALE + Read"` (`$0491`) and `"Hybrid Addresses"` (`$0492`). **Outcome: the
  v2.0.0 core PASSES 139 of the 141 assigned tests — it FAILS the two new ones** (the
  8 pre-existing PPU-Misc tests still pass, so nothing regressed); honest headline is
  now **139/141 (98.58%)**, down from 139/139 only because the denominator grew.
  Files: `tests/roms/AccuracyCoin/`, `tests/roms/accuracycoin/`,
  `crates/rustynes-test-harness/src/accuracy_coin_catalog.rs`.

- `[x]` **Pass the two new AccuracyCoin PPU tests — `"ALE + Read"` + `"Hybrid Addresses"`** —
  *(CLOSED v2.0.3, by the first of the two routes this entry names. The 2-cycle-ALE
  fetch model was promoted from the experimental `mc-ppu-2cycle-ale` flag to the
  unconditional, only PPU fetch path (ADR 0030), both experimental flags were
  retired, and the shipped default has scored an exact **141/141 (100.00%)** on the
  RAM decoder ever since — verified again on this tree by
  `accuracycoin_pass_rate_meets_floor`. The `139/141` and "100% / 139/139" figures
  elsewhere in this file predate that and are wrong.)*
  the accuracy gap opened by the v2.0.1 re-sync above. Both hinge on the PPU **octal
  latch** (the 74LS373 that multiplexes PA0-7 with the CHR data bus via the ALE
  signal; `AccuracyCoin.asm:2541-2614` is the authoritative cycle-level spec, nesdev
  `PPU_rendering.xhtml:65,116,195-201`): a mid-render `LDA $2007` leaves a **stale
  octal-latch value** that corrupts the next background pattern fetch address
  (`{new PAR high 6}:{stale low 8}`), and a mid-fetch `STA $2006` composes a **hybrid
  address** (`{new v high 6}:{octal-latch low 8}`, e.g. `$2F19`). RustyNES's
  single-step fetch model already has the `$2007`-during-render machinery
  (`render_data_bus` + `ppudata_sm_countdown`, passes `$2007 Stress`) but **no
  persistent PPU-bus-address register** and **no `$2006` render-time hook** — so the
  fix needs an `octal_latch`/`bus_addr` pair fed from every fetch (snapshot v5) plus
  the two register-path hooks. Reference: **Mesen2** models both via a single
  `_ppuBusAddress` (+ 3-dot-delayed `v`, bus not re-synced during render); **ares**
  models only the `$2007` side (`io.busAddress`); **higan** blocks `$2007` during
  render. **ATTEMPTED in v2.0.1 and deferred — see [ADR 0030](../docs/adr/0030-accuracycoin-ale-read-hybrid-addresses-octal-latch.md).**
  *(Everything from here to the end of this entry describes that FIRST,
  reverted attempt. It is kept because it is the reason the SECOND attempt took
  the shape it did: the 2-cycle-ALE refactor named at its end as one of two
  possible routes is exactly what v2.0.3 then built and shipped. Read it as the
  record of a rejected approach, not as open work -- the item is closed above,
  and the `139/141` figures below are the state during that attempt.)*
  The bounded attempt added the `octal_latch` + one-shot hybrid-fetch hook and confirmed
  the tracking is inert (still 139/141), but RustyNES's single-step fetch model does not
  hold the per-cycle multiplexed-bus low byte the tests probe, so the corruption lands on
  the wrong tile; the attempt was reverted in full (no format churn). Reproducing it needs
  either a **2-cycle-ALE fetch refactor** or **Mesen2's persistent-`_ppuBusAddress` +
  3-dot-delayed-`v` model** — both invasive, high-regression-risk fetch-path rewrites,
  deferred to a dedicated accuracy session (land Hybrid Addresses first via the Mesen2
  model, then ALE+Read). Target: a future accuracy session. Files:
  `crates/rustynes-ppu/src/{ppu.rs,snapshot.rs}`.

---

## 12. Misc / smaller deferrals

- `[x]` **NSF waveform visualizer depth** — *(shipped v1.8.9-beta.5, commit
  `86274b38`: a master (mixed) scope and per-channel peak VU meters on top of the
  v1.5.0 per-channel scope, in
  `crates/rustynes-frontend/src/debugger/nsf_panel.rs`.)* an NSF waveform *scope* shipped in
  v1.5.0 C; broader eye-candy visualization over the NSF player was noted as a
  lower-priority deferral. Source: [v1.3.0](archive/plans/v1.x/v1.3.0-bedrock-plan.md). Target:
  **TBD**.
- `[x]` **Kid Icarus FDS side-B post-registration re-entry** — *(resolved; v1.8.9
  reconcile: closed by the v1.6.0 "Studio" FDS-proper work — the timed disk-head position
  model + `$4032` auto-insert + per-game CRC quirk table close the side-B post-registration
  replay; see CHANGELOG `[1.6.0]`.)* Source: [v1.3.0](archive/plans/v1.x/v1.3.0-bedrock-plan.md).
- `[x]` **ROM pre-warming** — evaluated and effectively moot: the v1.0.0 core's
  run-ahead / display-sync pacing supersede the parent's pre-warming idea. Source:
  [v1.0.0 synthesis](archive/plans/v1.x/v1.0.0-synthesis-plan.md). Status: **resolved (no
  action)**.
- `[x]` **Custom window chrome** — rejected as a poor fit (RustyNES keeps native
  OS decorations). Source: [v1.3.0](archive/plans/v1.x/v1.3.0-bedrock-plan.md). Status:
  **rejected (no action)**.
- `[x]` **Niche peripherals (mic / Hyper Shot / Barcode / R.O.B. / OEKA)** —
  by-design avoid; the niche peripherals worth doing (Family Trainer / Subor
  keyboard / Konami+Bandai Hyper Shot aliases) already shipped in v1.3.0. Source:
  [v1.4.0](archive/plans/v1.x/v1.4.0-fidelity-plan.md). Status: **by-design (no action)**.

---

## Provenance

Sources reconciled: all per-version plans (now `to-dos/plans/` and `archive/plans/`), `archive/plans/research/`,
and `archive/plans/engine-lineage/`; `CHANGELOG.md` `[Unreleased]`; `to-dos/ROADMAP.md`;
`docs/STATUS.md`; `docs/adr/0002`, `0003`, `0012`, `0015`; `docs/netplay-webrtc.md`
§4; `docs/cheevos-browser.md`; the RustyNES project memory bank
(`MEMORY.md` + the per-version + policy notes); and a grep reconciliation of
`crates/` feature flags, modules, and mapper tiers on `main` @ `de682d8`.
Excluded: everything already shipped (VRC7/OPLL audio per ADR 0006; the v1.7.0
beta.1–4 A/B/C/D/E/F/G workstreams; Game Genie encoder UI / movie `.srt` / `.tbl`
per the maintainer's instruction; `cpu_interrupts_v2` 5/5 strict since v1.3.0;
the m30/m80/m185 blank-boot fixes).
