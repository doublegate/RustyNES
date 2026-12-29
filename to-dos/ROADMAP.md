# RustyNES — Roadmap

This is the entry point for project planning. Each phase below links to its overview file. Each phase contains sprints; each sprint contains tickets.

## At a glance (v3.8.2, 2026-12-27)

**Shipped:** 159 versions from v1.0.0 (2026-06-13) to **v3.8.2 "Fairlead"**
(2026-12-27), the ghost race made right and the audit of both projects acted on
([`plans/v3.8.2-plan.md`](plans/v3.8.2-plan.md)). **Next:** v3.8.3
([`plans/v3.8.3-plan.md`](plans/v3.8.3-plan.md)), the v3.9.x line, then
v4.0.0, then the v4.x lines. **Not established:** no hardware has run any MiSTer
bitstream (ADR 0043). Every forward item below carries a stable ticket ID; the Status
section further down is the release-by-release record.

<!-- Diagram source: ../docs/images/roadmap/at-a-glance.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="../docs/images/roadmap/at-a-glance-dark.svg"><img src="../docs/images/roadmap/at-a-glance-light.svg" alt="The roadmap at a glance: v3.8.2 Fairlead, current, 2026-12-27; on the MiSTer line, MiSTer core v3.8.2 (saves guarded against resets and loads, two new bitstreams), then v3.9.0 (RTL freeze, parity measure, the RC pair); beside it v3.9.x (distribution, signed leaderboards, v4.0 prep); both lead to the hardware release (the last v3.9.x: a board session, device runs), then v4.0.0 (enums non_exhaustive, MiSTer parity), v4.1-v4.5 (the power-user line, D33) and v4.6-v4.9 (agents and scale, D34)"></picture>

*What comes after v3.8.2, from [`plans/README.md`](plans/README.md) and the
line plans; no plan gives dates, so none are drawn.*

### Next planned work

| Ticket | What | Slot |
|---|---|---|
| `T-FDS-WRITE-CORNERS`, `T-DEBUG-REVIEW-774` | Review follow-ups slotted "v3.8.0" or "v3.8.0 or later" that did not land in the cut; carried (`T-CI-FRAMETIME-RETRY` was done in v3.8.1, `T-FDS-REFUSAL-REPORT` in v3.8.2) | v3.9.x |
| `T-LEADERBOARD-SIGNED` | Re-simulated, signed leaderboards | v3.9.0 |
| `T-MOBILE-DISTRIBUTION` | Android developer verification, iOS signing, the free store listings | v3.9.x |
| `T-API-ENUMS` | The remaining public enums `#[non_exhaustive]` (a trial in v3.9.x, the break in v4.0.0) | v3.9.x, v4.0.0 |
| `T-MISTER-OFFDIE-CHR-BANKWRITE`, `T-MISTER-WRITE-COMMIT-POINT`, `T-EPSM-DMC-SYNC-PARITY` | Questions only a board or a console can answer | the hardware release |
| The D33 rows (`T-DEBUG-REVERSE` to `T-RL-ENV`) and the D34 rows (`T-CORE-FORK` to `T-GPU-SEARCH`) | The power-user and agents-and-scale lines | v4.1-v4.9 |

The full open list is every row below whose slot is not marked done, and
[`DEFERRED-AND-CARRYOVER-FEATURES.md`](DEFERRED-AND-CARRYOVER-FEATURES.md),
"At a glance".

### The record in figures

![Blueprint-style overview on a navy grid: three panels for the shipped lines (v1.x, 31 versions, 2026-06-13 to 2026-07-01, in blue; v2.x, 105 versions, v2.0.0 Timebase to v2.9.9 Ballast, in green; v3.x, 23 versions, v3.0.0 Cornerstone to v3.8.2 Fairlead, in red, with v3.8.2 boxed in gold as current), joined by arrows to a dashed "Planned (no dates)" column of six steps from v3.9.0 to v4.6-v4.9; below, a v3.8.2 at-a-glance panel (AccuracyCoin 147/147, 265 mapper families, epoch 15, movie format 10, netplay protocol 10, GPL-3.0-only) and a maroon MiSTer panel (rungs 0 to 5 closed, rung 6 open with a warning mark: no hardware has run any bitstream, rung 7 banking green).](images/release-lines-blueprint.png)

*The release lines as a blueprint, drawn by agy from
[`images/src/FACTS.md`](images/src/FACTS.md) (how it was made:
[`images/README.md`](images/README.md)).*

<picture><source media="(prefers-color-scheme: dark)" srcset="images/release-timeline-dark.svg"><img src="images/release-timeline-light.svg" alt="Release timeline: each RustyNES version from v1.0.0 to v3.8.2 as a dot on its CHANGELOG date, one row per major.minor line with the count of versions in it; v1.x in blue, v2.x in green, v3.x in red; v3.8.2 &quot;Fairlead&quot; ringed in orange as current; a side panel lists the planned, undated steps v3.9.x, the hardware release, v4.0.0, v4.1-v4.5 and v4.6-v4.9."></picture>

*Every version with a heading in `CHANGELOG.md`, by date. Made by
[`images/make_roadmap_figures.py`](images/make_roadmap_figures.py); the data is
[`images/release-timeline.csv`](images/release-timeline.csv).*

<picture><source media="(prefers-color-scheme: dark)" srcset="images/ticket-slots-dark.svg"><img src="images/ticket-slots-light.svg" alt="Stacked bars of the ticket rows in this file by the release slot each names first, from v3.0 to v4.9, the hardware release and unscheduled: solid green for rows that say done, fixed or closed, hatched gray for open, built or planned rows; each bar is labelled done over total. v3.7 has 99 of 104 done, v3.8 148 of 153, and 46 rows are unscheduled, 7 of them closed."></picture>

*The 395 ticket rows in this file's tables, by slot, counted by the same
script ([`images/ticket-slots.csv`](images/ticket-slots.csv)). A row counts as
done when it says so; the tickets kept as headed sections (`T-ORACLE-001` and
the others above the tables) are not in the count.*

### Status markers

`[x]` / **done** / **Done in vX.Y.Z** = shipped, with the release and PR;
**built** / `[~]` = on a branch with gates passing, not released; a release
slot or `—` = open and planned there; **unscheduled** = open, no slot;
**closed** with a reason = will not be done. The same words are used in
[`DEFERRED-AND-CARRYOVER-FEATURES.md`](DEFERRED-AND-CARRYOVER-FEATURES.md) and
[`mister/`](mister/TASKS.md).

The phase bodies preserve the **engine-lineage** development history — the
internal engine line (v0.9.x → v2.x markers) whose increments produced the
RustyNES v1.0.0 technology. Those version markers are historical anchors, not
RustyNES releases of their own; the RustyNES production core shipped at
**v1.0.0**, and the **v1.1.0 → v1.10.0** feature/platform releases ship on top
of it, followed by the breaking **v2.0.0 "Timebase"** release (code-complete
as of 2026-07-03, tag pending).

**RustyNES release line:** `v0.1.0…v0.8.6` (the parent emulator) →
`v0.9.0…v0.9.7` (engine-lineage integration stages — the inbound cycle-accurate
engine being folded in, stage by stage) → **`v1.0.0`** (this synthesis: the
engine + the ported desktop-UX shell + production polish) → **`v1.1.0`
"Scriptable" → `v1.2.0` "Curator" → `v1.3.0` "Bedrock" → `v1.4.0` "Fidelity"**
(+ the `v1.4.1` patch) **→ `v1.5.0` "Lens" → `v1.6.0` "Studio" → `v1.7.0`
"Forge"** (+ the `v1.7.1` patch) **→ `v1.8.0` … `v1.8.9` "Atlas"** (the Android
platform train) **→ `v1.9.0` … `v1.9.9` "Workshop"** (the iOS/iPadOS TestFlight
train) **→ `v1.10.0` "Arcade"** (the native Libretro core) — all additive,
off-by-default feature/platform releases on the v1.0.0 core. The forward path
then landed the breaking **RustyNES `v2.0.0` "Timebase"** (the
one-clock/every-cycle-bus-access scheduler collapse, ADR 0002/0029, shipped
2026-07-03), the **v2.0.1 → v2.0.9 "Harbor"** mobile-finalization train, the
**v2.1.0 → v2.1.10 "Fathom"** accuracy line, the **v2.2.0 "Capstone"** milestone
that closed the "deepen the existing project" run, and the maintenance /
distribution / provenance patches **v2.2.1 → v2.2.5**, the **v2.2.6 → v2.3.0**
de-monetization + NESdev-remediation line, and the **v2.3.1 → v2.3.9** tooling /
measurement / gates line — of which **`v2.3.9` "Crucible" (what the gates actually
cover) closed that line** -- it was the shipped tag when this paragraph was
written, on 2026-08-20; the current release is named in the Status section
below. The freed **`v2.3.0`** slot is repurposed as the accuracy/fidelity
capstone of the **v2.2.6 → v2.3.0** "de-monetization + NESdev-remediation" line (see
below). **RustyNES is permanently open-source and income-free (ADR 0035): all planned
monetization is removed and the native apps are kept as free FOSS apps.** A **free**
mobile-app distribution (GitHub sideload today; optionally a free F-Droid / App Store
listing later) may still happen — with no ads, no tracking, and no paid unlock.
Where the detailed sections below carry the inbound engine's own `v1.x`/`v2.x`
tags, read them as upstream engine history (its v2.0–v2.8 line), which maps
onto the integration stages roughly as: engine v1.0.0 → RustyNES v0.9.0;
v1.1.0–v1.4.0 → v0.9.1; v1.5.0–v1.7.0 → v0.9.2; v2.0.0–v2.0.1 → v0.9.3;
v2.1.0–v2.2.0 → v0.9.4; v2.3.0–v2.5.0 → v0.9.5; v2.6.0–v2.7.1 → v0.9.6;
v2.8.0 → v0.9.7; the synthesis itself = **v1.0.0**.

> **Two distinct "v2.0"s — do not conflate them (historical note, both now
> resolved).** The engine-lineage **v2.0** (the master-clock work that took
> AccuracyCoin to **100.00%**) is *upstream engine history* and shipped as the
> **v1.0.0 production core**. The forward **RustyNES v2.0.0 "Timebase"**
> (ADR 0002/0029) was a *different* milestone — the one-clock/every-cycle-bus-
> access scheduler collapse — which **shipped as v2.0.0 on 2026-07-03** (see
> the "v2.0.0 'Timebase' — historical landing snapshot" section below for
> what shipped, including the one known gap: the MMC3 R1/R2
> IRQ-timing residual, by-design-deferred rather than closed). The engine's
> own `v1.x`/`v2.x` markers in the bullets and "Phases" sections remain
> historical anchors, **never** RustyNES release numbers.

## Status

- **Current release:** **RustyNES v3.8.2 "Fairlead"** — ghost races keep their speed and draw a ghost only when something says who the player is, save states, rewind and cheats work without a RetroAchievements login, a save comes back after a movie, and breakpoints and HD packs work in the default build; `EMULATION_EPOCH` rises from 14 to 15, so movies and netplay partners of v3.8.0 and v3.8.1 are refused with a reason (a player who joins one of those hosts sees a time-out); the MiSTer core's v3.8.2 is a new release-candidate pair in which a reset or a load no longer spoils a save, fitter seed 8 off the die and 10 on it, verified in simulation only (ADR 0043), with KI-1 kept as a known limit. Built on **v3.8.1 "Whetstone"** — a remediation release: the web demo draws in Chrome, the core runs slightly faster with the same output, the handbook is built with Zensical and its figures zoom, every figure follows the page's light or dark theme, and the MiSTer core's known defects of v3.8.0 are fixed in two rebuilt bitstreams; `EMULATION_EPOCH` stays 14. Built on **v3.8.0 "Slipstream"** — a feature release: race a recorded run as a ghost, same-seed and daily challenges, 43 more mapper families (265), the VRC7's FM sound, four-screen cartridges, the web version keeps your save, and emulation epoch 14. Built on **v3.7.6 "Readback"** — a bug-fix release: in-game saves of Famicom Disk System games, which failed with `ERR 24` in every older release tried (v1.2.0 to v3.7.5), now work, with the drive writing block gaps and its CRC as the hardware does; the default NES sound no longer cuts bass below 440 Hz; and eight carried tickets across scripting, debugging and HD packs are settled (`EMULATION_EPOCH` 12 to 13; the MiSTer core stays at v3.7.5). Built on **v3.7.5 "Sideband"** — the EPSM, the Expansion Port Sound Module: a Yamaha YMF288 in pure Rust, written from documentation and black-box measurements, with six FM channels, three SSG channels and six drums played from the user's own rhythm ROM; a debugger view with a mute per voice; a Linux binary aligned for speed; and emulation epoch 12 (the MiSTer core has no EPSM). Built on **v3.7.4 "Mosaic"** — the 2026-12 emulation-digest synthesis in five waves: the Tengen RAMBO-1 passing a hardware test suite 65 of 65, the MMC5's audio on its own frame clock, a 21 ms PPU open-bus decay by default, five mapper families (222 in all) among them Broke Studio's Rainbow, three Famicom input devices, Lua scripts debugged beside the program and emulation epoch 11, and on the MiSTer core the wave 3 changes ported to the RTL with new seed-11 bitstreams. Built on **v3.7.3 "Hallmark"** — AccuracyCoin re-synced to upstream `a4807f1` and still passed 147 of 147 with no emulator change, every config backup narrowed to owner-only access on Unix by each save that changes the settings (one that cannot be narrowed keeps its mode, with a warning), and the MiSTer core's unverified end-of-head FDS finding refuted by a new claim. Built on **v3.7.2 "Welcome"** — nine mapper families contributed by lordra9-svg (217 in all), a desktop binary that opens with no ROM and keeps three backups of its settings file (created owner-only on Unix), Rust 1.100.1 with egui 0.38, and three of the MiSTer core's four known FDS and save edges fixed (the save transfer across a cartridge load waits for hardware). Built on **v3.7.1 "Imprint"** — every file labelled with its copyright holder and licence (REUSE 3.3), the test ROMs whose authors stated no licence no longer called public domain, the licence notices shipped in the Android and iOS apps and on the web site, the MiSTer core's FDS drive and battery saves fixed, and a fresh spectator id for each hosted match. Built on **v3.7.0 "Spindle"** — the Famicom Disk System on the MiSTer core, spectators who join a match through the hosted relay, opt-in desync forensics, live ROM edits recorded as BPS patches, and the mobile extras. Built on **v3.6.2 "Latchkey"** — the latest AccuracyCoin, passed in full (147 of 147), and *Rad Racer*'s stray tiles at the right of the road and the horizon hidden by a switchable per-game correction that departs from hardware on purpose, raising the emulation epoch to 10. Built on **v3.6.1 "Threshold"** — every dependency at its newest compatible release in one change, the MMC5's background-fetch window ended where rendering ends in both cores, the MMC5 split's first two tiles taken from the right row, a TAStudio project bounded by its decoded size, and, on the MiSTer core, save states tied to their region and the MMC5 on PAL and Dendy. Built on **v3.6.0 "Octave"** — the noise channel plays at its documented pitch (about an octave higher than before, in every game that uses it; epoch 8), NSF files play again, the MiSTer core runs PAL and Dendy consoles at full speed, and a source-level homebrew debugger, audio stems, NSF ripping and libretro Core Options v2 arrive. Built on **v3.5.1 "Reprise"** — the MMC5's split-screen and extended-attribute CHR banks apply only while the PPU renders, in both cores, a key held while it is rebound is released, and devices and pipes are refused as files to open. Built on **v3.5.0 "Chorus"** — creator tools: movies record every input the core takes (.rnm format 7), Lua gains WebSockets and real shared memory, an MCP server, speedrun auto-timing and dump checks arrive, the MMC5 scanline IRQ is fixed (epoch 6), and the MiSTer core adds the MMC5, VRC6, Namco 163, VRC7 (silent) and Bandai FCG boards, off the die only. Built on **v3.4.2 "Countersign"** — the RetroArch core loads on Apple Silicon Macs again. Built on **v3.4.1 "Beacon"** — the hosted netplay lobby live with the browser and mobile builds pointing at it (the TURN relay deployed but held off: Cloudflare kept honouring expired and revoked credentials), the browser RetroAchievements build fixed (web RA held until RetroAchievements answers the integration request), version-named MiSTer release assets, and the MiSTer save engine's cartridge-change defects and v3.4.0's two build findings fixed. Built on **v3.4.0 "Waypoint"** — netplay authenticated and three and four players on the desktop, RetroAchievements hardcore held to RA's full block list, the hosted services shipped as code (deployed in v3.4.1), the window thread's CPU halved, and the MiSTer core's headline build made the off-die one, with save states, rewind and Phase F3a's boards. Built on **v3.3.0 "Plumbline"** — v3.2.0's leftovers settled and its claims re-measured: CHR-RAM writes go through the bank registers on seven boards, mapper 71 decodes its bank select as documented, v3.1.x Bandai states load again, a v3.2.0 performance figure is withdrawn, the IRQ trace goldens became a test, and, in simulation, the MiSTer core's off-die build reads CHR-RAM back and loads CHR correctly. Built on **v3.2.0 "Confluence"** — every v3.2.0 branch in both repositories brought into one release: 17 mapper families (208 in all), the VRC4 IRQ fix, an AI remediation branch audited change by change, netplay protocol 8, slim libretro states, and sixteen more boards on the MiSTer core. Built on **v3.1.0 "Bellwether"** — the AccuracyCoin re-sync and an honest 146/146, the CPU overclock and the sprite-limit option in movies and netplay, PAL emphasis, the alternate MMC3, rewind and run-ahead on the Vs. cabinet, and the MiSTer core matched to all of it. Built on **v3.0.1 "Mortar"** — a maintenance release: one game's graphics fixed, the MiSTer core's last MMC3 rule exception tested, Rust 1.99 everywhere, every unanswered bot review answered, and the plan to v4.0.0. Built on **v3.0.0 "Cornerstone"** — the API major: every break since v2.x in one place, a core timing epoch for movies and netplay, the last MMC3 timing gap closed in both cores, and a release-candidate MiSTer core. Built on **v2.9.9 "Ballast"** — the release candidate for v3.0.0: the audits re-run, MMC3 and MMC5 by their documentation, audio exact across save states, and the MiSTer core moved onto it. Built on **v2.9.8 "Vanguard"** — the preparation release for v3.0.0: v3.0.0's breaking changes landed early (a save identity that ignores the header, old states and movies refused, movies and netplay that record the machine, the API removals), every staged game was booted and the defects found were fixed, and the game database's corrections reach every platform. Built on **v2.9.7 "Tandem"** — the desktop's features on the web and on phones, the release binaries built with every native feature, and a PPU A12 fix found by real games: Acclaim's MC-ACC games, the J.Y. ASIC and mapper 91 now count at their documented rates. Built on **v2.9.6 "Roster"** — seventeen mapper families written from their NESdev pages (174 → 191), GTROM promoted to Curated with a modelled flash chip whose saves persist, mapper 4's NES 2.0 submappers corrected (MMC6, NEC, MC-ACC, T9552), and the local commercial suites re-baselined after drifting unread since about v2.0.0. Built on **v2.9.5 "Caliper"** — every open accuracy item measured, then fixed or closed: four fixes red first (the `apu_test` frame-counter coincidence, the composite 2C02 scanline-0 sprite glitch, OAM DMA filling the PPU I/O latch, KS7032 at `$6000`), 49 unreferenced test ROMs gated, the MMC3 M2-edge filter lever tried and refuted, and a save-state epoch (`PPU_SNAPSHOT_VERSION` 11). Built on **v2.9.4 "Plumb"** — the records made true, and CI made to run what it only linted: v3.0.0 decided as the API major with a release-candidate core (ADR 0043), CI now running 63 feature-gated tests it never ran, the eight fuzz targets and a 70% line-coverage floor, the mapper tiers, store status and deferred-features catalogue corrected against the code, and the OAM-decay model recorded as derived from Mesen2. Built on **v2.9.3 "Handset"** — the old review threads closed and the mobile run prepared: every dependency moved to its newest release (egui 0.36 with wgpu 30, rcheevos 12.5.0), all 244 review threads left unanswered on PRs #7-#97 answered and the ten findings that still held fixed (Action 53 multicarts rebuilt to the NESdev spec, and a ROM header editor that no longer rewrites bytes you did not edit or saves mappers from 16 up as the wrong mapper), and the Android unit tests and the iOS renderer added to CI. Built on **v2.9.2 "Candidate"** — the full audit acted on, and the release-candidate pair: all 32 findings of a fifth audit have a verdict and 16 are fixed, save states keep the cartridge RAM of twelve board families they used to drop, the MiSTer core no longer loses an NMI raised inside a DMA, and both bitstreams are cut for the SuperStation One session. Built on **v2.9.1 "Hone"** — what the optimisation bars measure, and what clears them: the A/B tool had been timing the old code on both sides of every code comparison and is fixed, a two-screen Vs. cabinet saves about 9x faster, the off-die MiSTer build keeps CHR in its own SDRAM bank, and both bitstreams are pinned at fitter seed 2 and rebuild byte-identically. Built on **v2.9.0 "Survey"** — every audit re-checked, and the SuperStation One surveyed: a Power Cycle no longer erases your save, the off-die MiSTer build boots without the menu core, and 39 new audit findings are fixed or dispositioned. Built on **v2.8.4 "Tether"** — the MiSTer core's SDRAM build, made trustworthy: its controller now reads data on the edge the memory presents it (every off-die read would have been wrong on hardware, and only the new SDRAM timing constraints could see it), the power-up sequence and CAS-latency-3 reads follow the datasheet, the arbiter can no longer return the wrong byte or lose a write, the off-die bitstream builds from a script, both builds are swept and pinned at fitter seed 5, and the co-simulation ladder runs all 165 gates from a clean checkout. Built on **v2.8.3 "Rivet"** — the MiSTer core's reset, area and comments, measured: every reset is released on the clock that uses it and the timing analysis now checks each release, the CPU is about 4% smaller by two exact rewrites the fit report confirmed, four false comments are corrected, and the co-simulation ladder runs from a fresh checkout (164 of its 165 gates; the last needs a hand-built ROM no generator produces). **No hardware has run any bitstream.**
- **Released: v3.8.2 "Fairlead"** (2026-12-27; [`plans/v3.8.2-plan.md`](plans/v3.8.2-plan.md), marked CUT), under `EMULATION_EPOCH` 15 with `last_release_epoch` moved to 15: ghost races keep their speed and draw a ghost only when something says who the player is, RetroAchievements hardcore counts only with a login, a save comes back after a movie, and breakpoints and HD packs work in the default build (#829 to #846). What each row of the plan came to is in its "Outcome" table. **Next: v3.9.0** ([`plans/v3.9.0-plan.md`](plans/v3.9.0-plan.md)).
- **Released: v3.8.1 "Whetstone"** (2026-12-23; [`plans/v3.8.1-plan.md`](plans/v3.8.1-plan.md), marked CUT), the remediation release: what v3.8.0's cut left open, with no emulator output moved, so `EMULATION_EPOCH` stays 14 and `last_release_epoch` with it. Oracle: code, CI and tooling (#808), figures and documents (#810, #818, #821, #823), the Zensical handbook and the web demo's picture in Chrome (#814, #816), the web demo measured (#817, #819, #820), and two byte-identical core speed-ups (#825). MiSTer: the three known issues of v3.8.0 and six smaller RTL defects, each pinned red first, the test bench's vacuous gates, and two rebuilt release-candidate bitstreams (seed 1 for both), verified in simulation only. **Next: v3.9.0** ([`plans/v3.9.0-plan.md`](plans/v3.9.0-plan.md)).
- **Released: v3.8.0 "Slipstream"** (2026-12-20; [`plans/v3.8.0-plan.md`](plans/v3.8.0-plan.md), marked CUT), under `EMULATION_EPOCH` 14 and `.rnm` format 10, with `last_release_epoch` moved to 14: 43 mapper families (222 to 265; #775, #781), four screens on every board that has them (#784), the late 2A03's repeated sample fetch and the MMC5A as options with four accuracy fixes (#782), the power-on hazard finder, headless ROM tests and the TAS branch tree (#780, #786). Also the VRC7's sound (#789), the levels of the Sunsoft 5B and the FDS (#793), ghost racing with challenges, the online service open from the release (#783, #797), the browser's saves through netplay and movies (#794) and its first visit after a deploy (#795), and the NSF player as its format page asks (#796). The power-on frame, Reset and the Vs. System follow their pages (#785). The whole is GPL-3.0-only (#788, ADR 0054). MiSTer: the nametable move (sibling #93), disk saves (sibling #94), the Vs. System, the VRC7's FM sound, NSF playback and the band-limited output; released with the core's v3.8.0 as two release-candidate bitstreams (headline seed 8, Lite seed 3), verified in simulation only. **Next: v3.8.1** ([`plans/v3.8.1-plan.md`](plans/v3.8.1-plan.md)), then v3.9.0 ([`plans/v3.9.0-plan.md`](plans/v3.9.0-plan.md)).
- **Released: v3.7.6 "Readback"** (2026-12-19), a bug-fix release without a plan of its own: Disk System saves (#776), the default output filter (#773), the carried small fixes (#774) and the baseline clean-up (#777), with `EMULATION_EPOCH` 13 and `last_release_epoch` moved to 13. RustyNES only; the MiSTer core follows in v3.8.0 (`T-MISTER-FDS-SAVE`).
- **Released: v3.7.5 "Sideband"** (2026-12-18; [`archive/plans/v3.7.x/v3.7.5-plan.md`](archive/plans/v3.7.x/v3.7.5-plan.md), marked CUT), the EPSM and nothing else of size (oracle #758 to #769), with `EMULATION_EPOCH` 12 and `last_release_epoch` moved to 12. The drums ship (D-3 reopened), from a ROM the user supplies. Carried on: no EPSM on the MiSTer core (`T-MISTER-EPSM`), the wiki's DMC-sync wording (`T-EPSM-DMC-SYNC-PARITY`, needs hardware), and no comparison with a real chip. **Next: v3.8.0** ([line plan](plans/v3.1-to-v4.0-line-plan.md)).
- **Released: v3.7.4 "Mosaic"** (2026-12-14; [`archive/plans/v3.7.x/v3.7.4-plan.md`](archive/plans/v3.7.x/v3.7.4-plan.md), marked CUT), the 2026-12 digest synthesis without EPSM, in five waves (oracle #704 to #744, sibling #84 to #90), with `EMULATION_EPOCH` 11 and `last_release_epoch` moved to 11. Its known issues at the cut: **KI-1 ships as a known issue (maintainer decision, 2026-12-14):** the MiSTer core cancels a battery write-back under way at a cartridge swap as well as a load, and the fix, letting that write-back finish, comes with the next sibling RTL change (`T-MISTER-KI1-WRITEBACK-FINISH`); KI-2 is hardware-only and stays listed; KI-3 (`T-BESTEFFORT-217-BOARDS`) is done as far as the documentation reaches (#744), with its review follow-ups ticketed in that row; KI-4's two upstream libretro PRs are prepared and maintainer-approved, and are opened right after the v3.7.4 release publishes, at the close of release preparation (after a fresh `git apply --check`, with the `.info` patch's `display_version` and mapper count synced to the release; `T-LIBRETRO-NOTICES`).
- **The v4.x lines after v4.0.0 (drafted 2026-10-17):** the power-user line v4.1.0-v4.5.0 ([`plans/v4.x-power-user-line-plan.md`](plans/v4.x-power-user-line-plan.md), D33), then the agents-and-scale line v4.6.0-v4.9.0 ([`plans/v4.x-agents-and-scale-line-plan.md`](plans/v4.x-agents-and-scale-line-plan.md), D34): language models playing the games, fuzzing and optimal-run search at scale, and a GPU lane core behind a measured go/no-go.
- **The line after v3.0.0 (drafted 2026-10-07):** [`plans/v3.1-to-v4.0-line-plan.md`](plans/v3.1-to-v4.0-line-plan.md) indexes v3.1.0 → v4.0.0, with one plan file per release and the maintainer's 29 decisions (D1-D29) tabled there. In order (D29 moved the hardware release to the end of v3.9.x the same day):
  - v3.0.1 "Mortar" (released 2026-10-07);
  - v3.1.0 "Bellwether" (2026-10-08): options, emphasis, the AccuracyCoin re-sync;
  - v3.2.0 to v3.8.0: oracle themes alongside MiSTer phases F1-F4, the MiSTer features verified in simulation;
  - v3.8.1 "Whetstone" (2026-12-23): the MiSTer core's Disk System same-cycle races (`T-MISTER-FDS-SAME-CYCLE-RACES`) and the other RTL defects found by review, known limits of v3.8.0, with new bitstreams; and everything else that did not block v3.8.0, in six sprints (S0 scope and salvage to S5 figures and documents) and a release gate ([`plans/v3.8.1-plan.md`](plans/v3.8.1-plan.md); tickets under "Tickets for v3.8.1" below);
  - v3.8.2 "Fairlead" (2026-12-27): the ghost race made right (its speed, and no wrong ghost), and the two outside audits of both projects acted on, with RetroAchievements checked against upstream and new MiSTer bitstreams ([`plans/v3.8.2-plan.md`](plans/v3.8.2-plan.md); its row numbers, such as 3.8.2-S1.3, are the stable IDs of its work). "Find my character" suggests who the player is in a game with no ghost map and the player confirms it ([ADR 0058](../docs/adr/0058-the-player-says-which-character-is-theirs.md)); its detector failed the 40-game test that would have let it act alone;
  - v3.9.0: the MiSTer RTL feature freeze and RC pair, mobile signing set up, and v4.0 preparation;
  - the hardware release, the last v3.9.x: the board session on that pair and the mobile device run, then the store listings; numbered after the session, no later than v4.0.0, with no feature RTL;
  - **v4.0.0**: the remaining public enums `#[non_exhaustive]`, plus MiSTer feature parity.

  Format breaks no longer need a MAJOR (D2; `VERSION-PLAN.md`). The tickets the line minted are under "Tickets for the v3.1 → v4.0 line" below.
- **Re-plan (maintainer, 2026-09-29):** the mobile device runs (`docs/mobile-v2.9.3-run-sheet.md`) and the SuperStation One board session, with the fixes each produces, move after v3.0.0 to a v3.x hardware-verification release. [ADR 0043](../docs/adr/0043-v3-is-the-api-major-and-a-release-candidate-core.md) makes **v3.0.0 the API major with a release-candidate core** (not hardware-verified), superseding ADR 0041's definition. The line from v2.9.4 is [`archive/plans/v2.x/v2.9.4-to-v3.0.0-line-plan.md`](archive/plans/v2.x/v2.9.4-to-v3.0.0-line-plan.md): records and CI, accuracy, mappers, targeted platform features, performance and the SDRAM arbiter, the release candidate, then v3.0.0.
- **Programme after v2.6.23 — the line to v3.0.0, the SuperStation One core** ([ADR 0041](../docs/adr/0041-hardware-release-is-v3.0.0.md), 2026-09-22). *(Superseded on 2026-09-29 by ADR 0043 and the re-plan bullet above: v3.0.0 is now the API major with a release-candidate core, and the board session and the hardware-verified core move to a later v3.x. What follows is the plan as it stood; the v2.7.x–v2.9.3 releases it describes have shipped.)* The first hardware-verified FPGA core is a new deliverable class, so it ships as a MAJOR version, and the board session moves from v2.7.0 to **v2.9.2** so that it measures the bitstream the audit lines produce rather than one they are about to replace. Three minor lines come first, each acting on AI-written audits in [`docs/audits/`](../docs/audits/README.md), every finding triaged against the code, pinned by a test that fails first, and gated: **v2.7.x** the core and frontend audits ([plan](archive/plans/v2.x/v2.7.x-core-frontend-audit-plan.md)); **v2.8.x** the libretro and RTL audits, and the off-die SDRAM build ([plan](archive/plans/v2.x/v2.8.x-libretro-rtl-audit-plan.md)); **v2.9.x** the re-audit, final seed sweeps, the release-candidate `.rbf` pair and the bring-up on the board ([plan](archive/plans/v2.x/v2.9.x-final-audit-and-hardware-plan.md)); **v3.0.0** the on-die `.rbf` as the headline, with the off-die `.rbf` as a labelled secondary ([plan](plans/v3.x-hardware-verification-plan.md), renamed 2026-10-05 from `v3.0.0-superstation-core-plan.md`). Features the older plans deferred "to v2.8+" are now deferred **past v3.0.0**, so each version number means one thing.
- **Shipped, inside v2.4.1 — v2.4.0 "Concordance".** It merged to `main` and was never tagged, because the workspace version never sat at 2.4.0 on any commit; v2.4.1 carries it. There is deliberately no `v2.4.0` tag. Its scope was: A concordance is an index of where every term actually occurs, and the release is scoped as one: reconcile what the project says about itself with what is true outside it. Four items, each traceable to a recorded deferral rather than newly invented — **(A)** the **owed upstream libretro sync** (`libretro-super` + `libretro/docs`), the one carried obligation with an outside deadline; **(B)** a core-side **timeline generation counter** replacing the last-seen-`cycle()` heuristic for stale telemetry (it covers a restore to a *later* state, which the heuristic cannot), deliberately **not** serialized, so it must land with its consumers and be AccuracyCoin-**verified**; **(C)** a **shared atomic-write helper**, lifting v2.3.9's seven properties out of `config.rs` and giving the Windows tail a real implementation rather than a portable spine; and **(D)** `skip_serializing_if` on `hd_packs` / `shader_presets`, which carry the same false byte-identity claim v2.3.9 corrected in prose only. Explicitly out of scope, and recorded as decisions rather than oversights: the remaining RAM Atlas exports (a cheat is a **write**, so it needs a locked-session predicate the watch export correctly does without), RAM Atlas per-game persistence (a restored verdict without its evidence is a claim that cannot be checked — this panel's whole argument in reverse), APU workstreams **D2 and D4** (unmeasured on purpose; their prior is a null, not an unknown), a CHANGELOG gate (**measured and rejected** — 62% false positives against the project's own history), and any store launch. See [`archive/plans/v2.x/v2.4.0-concordance-plan.md`](archive/plans/v2.x/v2.4.0-concordance-plan.md).
- **Programme after v2.4.0 — the v2.4.1 → v2.5.0 "Fabric" line, and the v2.6–v2.9 programme behind it** *(since 2026-09-22 the programme ends at v3.0.0; ADR 0041)*. An **independently-written NES core in SystemVerilog for MiSTer FPGA and the Retro Remake SuperStation One, verified against RustyNES as an oracle.** Not a port, and it cannot be one: a MiSTer core is SystemVerilog compiled by Quartus 17.0.2 into a Cyclone V bitstream. The reference firewall therefore extends to HDL — `NES_MiSTer` and `fpganes` `rtl/` are **strict black boxes**, instantiable as opaque modules to compare *outputs*, never readable as source. **v2.5.0 is scoped to "the 6502 rung closes"** — the co-simulation harness plus a cycle-exact 6502, gated, **as planned**, on nestest 0-diff and per-cycle bus equality — of which **per-cycle bus equality was achieved and nestest 0-diff was not**: it stops at a `$2002` read where *both sides address it* and only the data differs, because the DUT has no PPU. That and the 5 M-cycle window are **reclassified as rung-3 acceptance criteria** rather than carried as v2.5.0 debt — because the arithmetic does not support more: a from-scratch cycle-accurate NES core is **7–13 months FTE** against a two-to-four-week window at demonstrated cadence. PPU, APU and MiSTer integration are **v2.6–v2.9**; stating that now is better than discovering it at v2.4.6. The design is **replay, not lockstep** (the determinism contract makes a pre-recorded trace exactly the trace a lockstep run would produce, and `Nes` has no per-cycle step to lockstep *with*), **no DPI-C** (it would put `` `ifdef SIMULATION `` guards into RTL that must also pass Quartus — the exact construct that lets a simulated netlist drift from the synthesised one), and **hash first, capture on divergence** (a 4200-frame AccuracyCoin run is ~7.5 GB of per-cycle CSV; 4096-cycle hash checkpoints are ~480 KB). **Two risks are accepted in writing:** the core may be **declined as a duplicate** — `NES_MiSTer` already scores 121/125 on AccuracyCoin, and *real Famicom AV hardware also scores ~121/125*, so there is no published accuracy headroom; and **the oracle can be wrong**, since 141/141 is not "matches silicon", so every rung is labelled by whether it has an **independent** oracle. Retro Remake is a planned fallback home, not a contingency. See ADR 0037, `docs/mister.md`, and [`archive/plans/v2.x/v2.5.0-fabric-plan.md`](archive/plans/v2.x/v2.5.0-fabric-plan.md).
- **Programme after v2.5.0 — the v2.5.1 → v2.7.0 line: the rest of the console, and a contributable package.** The Fabric line is delivered and the 6502 rung is closed; this line builds the PPU, APU, mappers and MiSTer integration, and takes the core to a state worth submitting to MiSTer-devel. **Maintainer decisions, 2026-08-23:** hardware is **both boards eventually** — a DE10-Nano **plus the SDRAM add-on** (mandatory: the NES reads cartridge ROM directly and the onboard DDR3 is too slow) and a SuperStation One (128 MB integrated), with **one `.rbf` booting both** turning "SS1 runs MiSTer cores unmodified" from an inherited claim into a measured one; mappers are **the top six** — NROM, MMC1, UxROM, CNROM, MMC3, AxROM, ~90% of the licensed library by title count, explicitly **not** FDS, expansion audio, or the remaining ~168 families; and v2.7.0 is **scoped to what genuinely fits**, with the arithmetic stated up front (**rung 3 8–16 wk · rung 4 4–8 wk · rung 5 2–4 wk + a 4–12 wk tail · rung 6 2–4 wk · rung 7 4–8 wk = 20–40 weeks FTE** before the AccuracyCoin tail, across twenty release slots — **milestones, not dates**). **Rung 6 comes before rung 7 deliberately**: NROM at 327 Kb fits on-chip, so hardware bring-up needs no memory controller, and getting a board in the loop before writing the SDRAM controller de-risks the second largest technical item. Two v2.5.0 gates — **nestest 0-diff and the 5 M-cycle window** — are not carried as debt but reclassified as **rung-3 acceptance criteria**: both stop at a `$2002` read where *both sides address it* and only the data differs, because the DUT has no PPU. The contribution requirements were **fetched from the MiSTer-devel wiki rather than recalled**, and one line of it is the whole case for this programme: on AI-generated code the project asks for *"a minimum reasonable bar for readability and… evidence of quality and accuracy testing"* — the co-simulation apparatus **is** that evidence, and no incumbent core can show its equivalent. See [`archive/plans/v2.x/v2.7.0-mister-core-plan.md`](archive/plans/v2.x/v2.7.0-mister-core-plan.md), [`mister/`](mister/), and the four dated research files in `ref-docs/`. *Superseded 2026-09-22 by ADR 0041: the hardware-verified core and the contribution package are v3.0.0.*
- **Historical detail — v2.2.4** (2026-07-24) — a **libretro / RetroArch distribution** cut whose purpose is that the RustyNES core **builds and installs cleanly through the Libretro buildbot** (<https://git.libretro.com/libretro/RustyNES>) for in-RetroArch use. **Zero emulation-core changes** — the deterministic `#![no_std]` chip stack, save-state / TAS / netplay formats, and every golden vector are byte-identical to v2.2.3, so **AccuracyCoin holds 141/141 (100.00%)**, nestest 0-diff, by construction. The work is a libretro-completeness audit + metadata correction: the core is confirmed to inherit every v2.2.3 change automatically (the fast-dot-path default, the `PPU_SNAPSHOT_VERSION` 8 / APU v4 save-state schema handled transparently by the dynamic `snapshot_core_into` sizing, the `Mapper::mix_audio` i32 widening, the Zapper model, and the `mNNN_` mapper rename), and both buildbot cross-ABIs the GitHub gate models — `x86_64-pc-windows-gnu` and `aarch64-linux-android` — build clean. `rustynes_libretro.info` (the metadata RetroArch's core downloader reads) is corrected: **`disk_control` `false` → `true`** (the FDS multi-side Disk Control interface has been wired since the buildbot recipe landed, but was advertised as absent — the real fix), `display_version` `v1.0.0` → `v2.2.4`, and the mapper count `168` → `172`. Also: the reviewer-tooling standardization onto the shared Antigravity template rides along (`scripts/agy-review.sh` + workflow). Documented libretro follow-up: **core options** (region / overscan / palette / accuracy toggles) remain unexposed (`core_options = "false"` is accurate, not stale) — a deliberate future enhancement, not a v2.2.4 gap. See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.2.4]` + `docs/libretro/`.
- **Release line since v2.1.0:** the v2.1.x **"Fathom"** accuracy line (v2.1.0 → v2.1.10) → **v2.2.0 "Capstone"** (the milestone cut closing the "deepen the existing project" run) → **v2.2.1** (housekeeping) → **v2.2.2 "Conduit"** (build / distribution / CI-integrity) → **v2.2.3 "Datum"** (performance appraisal + the last two Holy Mapperel residuals closed) → **v2.2.4 "Cartridge"** (the libretro/RetroArch distribution cut) → **v2.2.5 "Colophon"** → **v2.2.6 "Almanac"** → **v2.2.7 "Timbre II"** → **v2.2.8 "Aperture II"** → **v2.2.9 "Studio II"** → **v2.3.0 "Datum II"** → **v2.3.1 "Plumb Line"** → **v2.3.2 "Lucid"** → **v2.3.3 "Cadence"** → **v2.3.4 "Ledger"** → **v2.3.5 "Manifest"** → **v2.3.6 "Sounding"** → **v2.3.7 "Overtone"** → **v2.3.8 "Parallax"** → **v2.3.9 "Crucible"** → the **v2.4.x "Fabric"** co-simulation line (**v2.4.1 "Fabric"** → **v2.4.2 "Cairn"** → **v2.4.3 "Touchstone"** → **v2.4.4 "Ignition"** → **v2.4.5 "Compass"** → **v2.4.6 "Abacus"** → **v2.4.7 "Keystone"** → **v2.4.8 "Palimpsest"** → **v2.4.9 "Plumbline II"** → **v2.5.0 "Rungwork"** → **v2.5.1 "Retrace"** → **v2.5.2 "Dormant"** → **v2.5.3 "Hysteresis"** → **v2.5.4 "Escapement"** → **v2.5.5 "Raster"** → **v2.5.6 "Vestige"** → **v2.5.7 "Collimation"** → **v2.5.8 "Blanking"** → **v2.5.9 "Overture"** → **v2.6.0 "Assay"** → **v2.6.1 "Interleave"** → **v2.6.2 "Witness"** → **v2.6.3 "Mainspring"** → **v2.6.4 "Rubric"** → **v2.6.5 "Muster"** → **v2.6.6 "Chassis"** → **v2.6.7 "Detent"** (the bitstream becomes a published, reproducible release artifact and a one-cycle disagreement is attributed rather than fitted away) → **v2.6.8 "Arrears"** (the gates the previous release fixed and never widened: four of six denied checkpoint streams had been passing unnoticed, three of them not run by the suite at all, and nestest widens 19x and gains the nine-field comparison that closes the gate's stated `nmi_line` blind spot) → **v2.6.9 "Abeyance"** (an exclusion hides improvement as well as regression -- both denied co-simulation streams close, and the larger one was a defect in the HARNESS rather than the console, carried for seven releases behind the phrase "by design") → **v2.6.10 "Inference"** (the cartridge meets the synthesiser, and simulation could not have asked the question -- rung 7's five boards had never been through Quartus, and `chr` written from two separate `always_ff` blocks could not infer as an M10K, so 128 KB stayed in flip-flops: 1,048,576 registers against roughly 166,000. The fix is behaviourally invisible -- 141 gates unchanged -- and the release carries the bitstream the previous one could not produce) → **v2.6.11 "Exposure"** (a picture is a gate the ladder did not have -- all 141 co-simulation gates green and two of six commercial games rendering wrong, because only THREE of those gates compare a framebuffer and all three ship CHR-ROM, so a CHR-RAM write taking the shared-pin composite address built for fetches was reached 9,600 times and compared never)) -> **v2.6.12 "Groundwork"** (the bitstream was an NROM-only console -- `emu.sv` left `cart_mapper`, `cart_prg_16k_banks` and `cart_chr_8k_banks` unconnected, so Quartus tied all three to GND and the fitted cartridge was mapper 0 with 8 KiB of PRG and 8 KiB of CHR against a declared 256 and 128; no gate could see it because `emu.sv` is not in the testbench file list, so all 142 gates exercised a correctly-configured cartridge, and Quartus said so three times in messages that cite an instance path rather than a file) -> **v2.6.13 "Slack"** (the cartridge outgrows the die -- an SDR SDRAM controller, a behavioural part model, a four-way arbiter and a console bridge written from the AS4C32M16SB-7 datasheet, and three consumers measured to three different budgets rather than the one figure the previous step assumed; the PPUDATA port leaves the shared bus through a handshake and that fix shipped a defect only a banked cartridge could see, the request carrying the raw PPU address where the mapper's translation was needed, so every banked-CHR board read bank zero; off the die the console passes 142 of 142 and it still ships on the die, because an off-die core cannot run without the add-on) -> **v2.6.14 "Docket"** (the submission checklist becomes auditable -- 30 boxes, 16 unticked and fourteen of those saying nothing about why, so an unticked box could not be told apart from work outstanding, work blocked elsewhere, and work already done and never ticked; the third case occurred five times. One box asked `docs/provenance.md` to state that no NES core was ever opened, which that document's own Do-not-self-certify section forbids, so it could only have been ticked by writing the sentence the provenance rules exist to prevent. Re-measuring the ticked half found two claims that had expired, the task board four delivered items never ticked and an SDRAM precondition the previous release did not follow, and its claim that MMC1 was unimplemented is retracted) → **v2.6.15 "Warrant"** (the claims the submission will make become checkable, and the instrument pays the oracle back — the `.rbf` name this core shipped would have distributed NOTHING, because `Distribution_MiSTer`'s builder skips any file whose stem does not end in `_` plus eight digits, so an accepted core would appear in the Cores table and ship nothing with no error anywhere; two of the four R1/R2 residuals ADR 0002 closed turn out never to have been IRQ-timing residuals, resting on an assertion blargg WITHDREW in the successor ROM; `sys/` verbatim, the `.qsf`'s single seed table and the bitstream name all become checks instead of claims; the nine rung-1 gates run in CI against a PINNED oracle commit, so the accuracy evidence stops being a document describing a check a reader cannot run; `cpu_interrupts_v2` lands on the DUT as the first INDEPENDENT interrupt oracle, five of five; and `T-ORACLE-001`'s opening claim is retracted — RustyNES does clock the MMC3 counter on the pre-render line, which `2-details` sub-test 8 has asserted all along) → **v2.6.16 "Interlock"** (the arbiter's numbers describe a stimulus, not the console: the gate's worst case issues a CHR and a PRG request on the same cycle and the running console never does — zero coincidences and a minimum separation of two over fifteen million SDRAM cycles — so both published figures are wrong about it in opposite directions, the CPU MEETING its deadline at 24 against 24 on all 240,303 requests where the gate said it missed by four, and the fetch reaching 23 against a derived 22 that a `CHR_LAT` sweep shows understates the real tolerance by at least nine cycles; the slot-scheduled arbiter this version was scoped around is therefore NOT built, and is still worth building because zero margin means one added cycle anywhere breaks the CPU) → **v2.6.17 "Terminus"** (a write lands where the cycle ENDS, and this core does not move to meet it. The AccuracyCoin and TriCNES oracles re-sync to upstream, and the battery grows 141 → 144 assigned tests across two new pages that RE-HOME eleven existing PPU tests, so a re-sync is not an append and a suite-keyed baseline has to be regenerated rather than extended. `OAM2Address` becomes a live counter through sprite fetch and the frozen fetch reads index 0 for every byte, closing two of the three new tests and carrying an approved SAVE-STATE EPOCH — `PPU_SNAPSHOT_VERSION` 8 → 9, so pre-v9 `.rns` states no longer load. The third names the dots its two `$2001` writes land on, which is how the core came to be measured TWO DOTS EARLY on both: a 6502 commits a write at phi2, the last of a CPU cycle's three PPU dots, and this core applies PPU register writes at M2-low, the first. The move was then MADE, measured against a first-difference control captured beforehand, and NOT ADOPTED — the write alone reads 141/144 and breaks the independent `ppu_vbl_nmi/10-even_odd_timing`, and the best combination found reads 142/144 against the 143/144 that ships, for a save-state epoch and six re-baselined goldens. `mask_for_skip_check` is PROVEN to be a compensation for the placement — under phi2 it needs one delay stage rather than two — and two of its three dependants are still un-re-derived, so adopting the mechanism now would replace a documented compensation with an undocumented one. `Misaligned OAM2 Address` was also found to be passing via TWO CANCELLING ERRORS, both since fixed independently. Ships one core fix nothing in the corpus could see — the misaligned-OAM `+4 & $FC` realignment, reached 114 times per battery run out of 56,953,944 out-of-range branches and pinned by a targeted test because no ROM's verdict moves — plus `terminus_control.rs` as a standing first-difference gate. The follow-up version the write-placement work had been scoped into is FOLDED here: that split existed because Terminus was to be a scheduler change with its own ADR and a full re-baseline, and the refutation means it is not — so v2.6.17 carries both). v2.6.18 "Errata" closes the last AccuracyCoin entry on top of it, and v2.6.19 "Accession" carried both into the FPGA core, v2.6.20 "Telltale" made the OAM2 counter observable, v2.6.21 "Steward" gave the core battery saves and gated CHR writes during rendering, v2.6.22 "Rigging" built the instruments a board would need before the board existed, v2.6.23 "Pulse" closed the CHR-during-rendering divergence by making the `$2007` access pulse the rendering pipeline's load instead of computing its own, and v2.7.0 "Palisade", the first of the ADR 0041 audit line, made a corrupt save state fail at restore rather than one tick later, stopped pulse 1 muting on the `$4001 = $08` sweep idiom, and gave the save-state fuzz target the reach to find five defects the audit had not, v2.7.1 "Keepsake" stopped six cartridge boards writing an empty battery save and moved every user file the frontend writes onto the atomic writer, v2.7.2 "Bankroll" gave MMC1, MMC5 and Namco 163 the banks their boards have and made `$6000-$7FFF` read open bus on the 205 board variants with nothing there, v2.7.3 "Hearth" made the desktop keep battery saves, closed three ways around the Lua sandbox, gated script HTTP destinations, and brought audio back after a device change, v2.7.4 "Pocket" kept the Android and iOS apps alive through an internal error, gave both battery saves, paused them and released audio when they leave the screen, and made their saves atomic, v2.7.5 "Tally" closed the core audit's twelve performance proposals (eleven by measurement, one adopted: the audio buffer keeps its capacity), deprecated 18 dead bus methods and `ApuBus`, and closed the core and frontend ledgers, v2.7.6 "Recount" measured alone the six deletions v2.7.5 had bounded only together (five zero; the sixth, never reached by the benchmarks before, bounds at 0.2%), turned three redundant fast-path stores into an assertion, and shipped the contributed libretro buildbot fixes and targets, v2.8.0 "Bulkhead" opened the v2.8.x libretro + RTL audit line: the libretro core unwinds and contains a panic at its own boundary, keeps save states the right size with a Zapper, withdraws its memory maps on unload, loads through the standard `retro_game_info` via a vendored binding, and the save state carries the internal data bus, v2.8.1 "Gasket" closed the libretro audit: Four Score, four described ports (the list now NULL-terminated, where RetroArch had read past it), the Zapper unplugged, unclipped expansion audio, UNIF, and a Makefile that honours its callers, v2.8.2 "Solder" corrected the MiSTer core's on-die RTL against the oracle and the wiki (MMC3 acknowledge, SNROM PRG-RAM, the triangle and noise reload drop, the `$2002` latch) and found the audit's MMC1 finding inverted: the emulator was the one ignoring a reset, and v2.8.3 "Rivet" released every reset on the clock that uses it, cut the CPU by about 4% with two exact rewrites the fit report confirmed, and made the ladder run from a fresh checkout (164 of its 165 gates, a claim v2.8.4 found overstated), and v2.8.4 "Tether" closed the v2.8.x line: it found every off-die read would have been sampled a clock late on hardware (the SDRAM model and controller shared the error, and only the new SDRAM timing constraints could see it) and fixed both, pinned both builds at fitter seed 5 after a sweep of each, and made the ladder run all 165 gates from a clean checkout, and v2.9.0 "Survey" opened the v2.9.x line by re-running all four audits (139 rows re-verified, none regressed, 39 new findings fixed or dispositioned), including a Power Cycle that erased the battery save and an off-die MiSTer build that hung under `bootcore=`, v2.9.1 "Hone" found that the A/B tool had been timing the old code on both sides and re-measured what it had rejected, made a Vs. cabinet save-state about 9x faster, moved the off-die build's CHR into its own SDRAM bank, and pinned both builds at fitter seed 2 with two byte-identical clean compiles each, v2.9.2 "Candidate" triaged a fifth, 32-finding audit of both repositories (16 fixed, each finding with its evidence in its ledger), made save states keep the cartridge RAM of twelve board families that dropped it, fixed the MiSTer CPU losing an NMI raised inside a DMA, and cut the release-candidate bitstream pair for the SuperStation One session, v2.9.3 "Handset" moved every dependency to its newest release, answered all 244 review threads left open on PRs #7-#97 and fixed the ten findings that still held (mapper 28 rebuilt, a header editor that writes only what you change), and prepared the mobile device run, which the maintainer then moved after v3.0.0 with the board session, v2.9.4 "Plumb" recorded v3.0.0 as the API major with a release-candidate core (ADR 0043), made CI run the feature-gated tests, fuzz targets and a coverage floor it had only linted or never had, and corrected the records against the code, v2.9.5 "Caliper" gave every open accuracy item an outcome: blargg's `apu_test` frame-counter coincidence, the composite 2C02's odd-frame scanline-0 sprite pixel, OAM DMA filling the PPU I/O latch and KS7032's `$6000` window fixed red first, 49 unreferenced test ROMs gated, the MMC3 M2-edge filter lever tried and refuted, and a save-state epoch (`PPU_SNAPSHOT_VERSION` 11), v2.9.6 "Roster" added seventeen mapper families from their NESdev pages (174 → 191), promoted GTROM to Curated with a modelled SST39SF040 whose saves persist, corrected mapper 4's NES 2.0 submappers (MMC6, NEC, MC-ACC, T9552), and re-baselined the local commercial suites, which had drifted unread since about v2.0.0, v2.9.7 "Tandem" brought the desktop's features to the web and phones (battery saves in the browser, Vs. DualSystem on web and mobile, FDS and NSF on mobile), made the release binaries the full native build, and fixed a PPU A12 defect real games exposed: the PPU reported one pulse per scanline where the console makes eight, so Acclaim's MC-ACC, the J.Y. ASIC and mapper 91 had counted eight times slow, v2.9.8 "Vanguard" carried v3.0.0's planned breaking changes ahead of it (a save identity that ignores the header, older save states and movies refused, movies and netplay that record the machine, the ADR 0042 API removals), booted every one of 748 staged dumps and fixed the defects that turned up, and made the game database's corrections reach every platform, v2.9.9 "Ballast", the release candidate for v3.0.0, re-ran all four audits and fixed what they found, raised the MMC3 IRQ by the NESdev rule (T-ORACLE-001) and gave the MMC5 the chip's CHR set selection (which fixed *Uchuu Keibitai SDF*), made audio exact across a save state, moved the MiSTer core's oracle pin onto it with the APU and PPU parity that opened, and cut the release-candidate bitstream pair at seed 6 (a seed-8 pair was withdrawn when the RTL changed after it), v3.0.0 "Cornerstone", the API major, gathered every break since v2.x in one place, made movies and netplay carry a core timing epoch so a version that emulates differently is refused with a reason (ADR 0045), took the last struct-extensibility breaks, closed blargg's `4-scanline_timing` in the emulator and the MiSTer core (T-MMC3-BG-A12), and shipped that core as a release candidate, not hardware-verified, and v3.0.1 "Mortar" unbanked *Famicom Yarou Vol.1*'s CHR-RAM (raising the emulation epoch to 2), reached the MiSTer core's odd-frame A12 exception with a new test ROM that found a one-cycle defect, moved the toolchain and the libretro buildbot to Rust 1.99, answered every bot review left since PR #1, recorded the shared Bisqwit NTSC pass as derived and moved the TriCNES source out of the repository, and wrote the plan to v4.0.0 (`to-dos/plans/v3.1-to-v4.0-line-plan.md`), and v3.1.0 "Bellwether" re-synced AccuracyCoin to upstream `f5f41dc2` and fixed the two defects it found (raising the epoch to 3), made the CPU overclock and the sprite-limit option work and travel with movies and netplay, corrected PAL emphasis and the alternate MMC3, gave the Vs. cabinet rewind and run-ahead, and matched the MiSTer core to all of it, including a `$2006` timing rule it had never been tested against, and v3.2.0 "Confluence" brought every v3.2.0 branch in both repositories into one release: 17 mapper families (191 to 208, with the Bandai Datach), the VRC4 IRQ mode read the right way round and the VRC2 and *Fire Hawk* mirroring fixes (raising the epoch to 4), an AI remediation branch audited change by change before anything was kept, netplay protocol 8, libretro states of about 16 KB, and sixteen more boards, the Four Score, the Arkanoid controller, Game Genie cheats and custom palettes on the MiSTer core, and v3.3.0 "Plumbline" settled v3.2.0's leftovers and re-measured its claims: CHR-RAM writes through the bank registers on seven boards and mapper 71's documented decode (raising the epoch to 5), v3.1.x Bandai states loading again, a withdrawn v3.2.0 performance figure, IRQ trace goldens that gate, and two off-die MiSTer fixes, v3.4.0 "Waypoint" authenticated every native netplay datagram (protocol 9, protection against off-path forgery), bounded the rollback window and brought three and four players to the desktop, held RetroAchievements hardcore to RA's full block list, shipped the hosted lobby, TURN credentials and RA proxy as code (deployed in v3.4.1), halved the window thread's CPU, moved to egui 0.37, and, on the MiSTer core, made the off-die build the headline, added save states and rewind held to the oracle cycle for cycle with a layout fingerprint, slot-scheduled the SDRAM arbiter and added MMC2/MMC4, FME-7 with 5B audio, VRC2/VRC4 and the Zapper, the epoch staying 5, and v3.4.1 "Beacon" put the hosted lobby live with the browser and mobile builds pointing at it, held the TURN relay off after Cloudflare kept honouring expired and revoked credentials (the RA proxy deployed switched off until RetroAchievements answers the integration request), fixed the browser RetroAchievements packaging, made the MiSTer release assets version-named, and fixed the save engine's two cartridge-change defects and v3.4.0's two build findings, the epoch still 5; v3.4.2 "Countersign" made the RetroArch core load on Apple Silicon Macs again by no longer stripping the arm64 build after the linker signs it, changing nothing else; v3.5.0 "Chorus" made movies record every input the core takes (`.rnm` format 7: the Zapper and the other expansion devices, the microphone, Vs. coins, disk swaps and barcode scans; netplay protocol 9 unchanged), gave Lua a WebSocket client and real shared memory, added an MCP server over the headless core (`rustynes-mcp`), speedrun auto-timing with a memory-export interface and `rustynes dump-check`, brought the desktop A/V sync offset, Multi-Disk bundles, rebindable peripheral keys, browser drag-and-drop and DualSystem in the embed, switched the hosted TURN relay back on, and fixed the MMC5 scanline IRQ, which came a whole line early (epoch 6); on the MiSTer core it added the MMC5, the VRC6 and Namco 163 with their audio, the VRC7 (silent; its FM moves to v3.8.0) and the Bandai FCG boards, all off the die only under the new Lite tier, and the Famicom keyboard, P2 microphone and Power Pad; v3.5.1 "Reprise" made the MMC5's split-screen and extended-attribute CHR banks apply only while the PPU renders, in both cores, released a key held while it is rebound, refused devices and pipes as files to open, and closed the rest of the v3.5.0 review's residue; v3.6.0 "Octave" put the noise channel at its documented pitch in both cores (about an octave higher; epoch 8), made NSF files play again, ran the MiSTer core's PAL and Dendy consoles at full speed, and added a source-level homebrew debugger, audio stems, NSF ripping and libretro Core Options v2; v3.6.1 "Threshold" moved every dependency to its newest compatible release in one change, ended the MMC5's background-fetch window where rendering ends in both cores, took the MMC5 split's first two tiles of a frame from the right row (an oracle defect the MiSTer core's new stimulus found), bounded a TAStudio project by its decoded size, and, on the MiSTer core, tied save states to their region and gave the MMC5 PAL's and Dendy's pre-render line, raising the epoch to 9 (v3.6.0 movies and netplay peers refused) though nothing recorded moved; v3.6.2 "Latchkey" re-synced AccuracyCoin to upstream `66e87112` and passed all 147 of its scored tests, and hid *Rad Racer*'s stray right-side tiles with a switchable per-game correction that departs from hardware on purpose (ADR 0051; a first attempt that changed every game's attribute read rested on a wrong diagnosis and was withdrawn), raising the epoch to 10; v3.7.0 "Spindle" brought the Famicom Disk System to the MiSTer core's off-die build, let spectators join a match from any point through the hosted relay, added opt-in desync forensics (netplay protocol 10, so v3.6.x peers are refused), recorded live PRG/CHR-ROM edits as BPS patches, and gave both mobile apps the desktop's equalizer, code database and correction switch, with box art, a widget and external display on iOS; nothing a frame, sample or bus cycle shows moved, so the epoch stays 10; v3.7.1 "Imprint" labelled every file with its copyright holder and licence (REUSE 3.3), stopped calling the test ROMs whose authors stated no licence public domain, shipped the licence notices in the Android and iOS apps and on the web site, fixed the MiSTer core's FDS drive and battery saves, and gave each hosted match its own spectator id; in the emulator again nothing a frame, sample or bus cycle shows moved, so the epoch stays 10, while the MiSTer core's FDS drive does change on purpose (the head stops at a side's end, `$4030.D6`), refusing v3.7.0's off-die save states; v3.7.2 "Welcome" added nine mapper families contributed by lordra9-svg (217 in all, 36 of them BestEffort), made the shared MMC3 save-state loader atomic, opened the desktop binary with no ROM and kept three backups of its settings file (created owner-only on Unix), moved to Rust 1.100.1 and egui 0.38, and fixed three of the MiSTer core's four known FDS and save edges; nothing a frame, sample or bus cycle shows moved, so the epoch stays 10; v3.7.3 "Hallmark" re-synced AccuracyCoin to upstream `a4807f1` and still passed 147 of 147 with no emulator change, narrowed every config backup to owner-only access on Unix on each save that changes the settings, warning about any it cannot narrow, and refuted the MiSTer core's unverified end-of-head FDS finding; again nothing a frame, sample or bus cycle shows moved, so the epoch stays 10; v3.7.4 "Mosaic" implemented the 2026-12 emulation-digest synthesis in five waves: the Tengen RAMBO-1 passes a hardware test suite 65 of 65, the MMC5's audio runs on its own frame clock, the PPU open-bus latch decays in about 21 ms by default, the FDS gains its DRAM-refresh watchdog, five mapper families arrive (222 in all, among them Broke Studio's Rainbow), and three Famicom input devices, a board composite stage, decoder-matrix palettes, Lua scripts as a debugger thread and a guest 6502 profiler arrive opt-in; frames, samples and bus cycles moved on purpose, so the epoch rose to 11, refusing v3.7.3 movies and netplay peers, and the MiSTer core took the wave 3 changes into its RTL with new seed-11 bitstreams; v3.7.5 "Sideband" added one thing, the EPSM: a Yamaha YMF288 on the expansion port, in pure Rust, with six FM channels, three SSG channels and six drums played from the user's own rhythm ROM, written from Yamaha's documents, the nesdev wiki and black-box measurements; only EPSM games changed, but their programs now see the chip's timer interrupt, so the epoch rose to 12, refusing v3.7.4 movies and netplay peers, and the MiSTer core took no EPSM and no RTL change, carrying v3.7.4's bitstreams; v3.7.6 "Readback" fixed what players would notice: Famicom Disk System games can save to their disk, which failed in every older release tried, and the default sound lost a 440 Hz high-pass the nesdev wiki had withdrawn, so the epoch rose to 13, refusing v3.7.5 movies and netplay peers, while the MiSTer core stayed at v3.7.5; v3.8.0 "Slipstream" lets a player race a recorded run as a ghost, adds same-seed and daily challenges and 43 mapper families (265 in all), and fixes the VRC7's FM sound, cartridges with four screens, the web version's saves and the length of the first frames after power-on, so the epoch rose to 14, refusing v3.7.6 movies and netplay peers; the MiSTer core's v3.8.0 adds NSF, the Vs. System, the VRC7's FM sound and the band-limited option, fixes Disk System saves, and ships two release-candidate bitstreams (ladders 496/0/9 and 398/0/4); v3.8.1 "Whetstone" closes what that cut left open without moving any output, so v3.8.0's movies, netplay peers and states still work: the web demo draws its picture in Chrome, two byte-identical changes make the core slightly faster, the handbook moves to Zensical, and the MiSTer core's known defects of v3.8.0 are fixed in two rebuilt release-candidate bitstreams; and v3.8.2 "Fairlead", the current release, acts on an audit of both projects: ghost races keep their speed and draw a ghost only when something says who the player is, RetroAchievements hardcore counts only with a login, a save comes back after a movie, and breakpoints and HD packs work in the default build, and the epoch rises to 15, refusing the movies and netplay peers of v3.8.0 and v3.8.1; the MiSTer core guards its saves against resets and loads, in two new release-candidate bitstreams. AccuracyCoin held **141/141** through v2.6.16, read **143/144 (99.31%)** at v2.6.17, where the upstream re-sync grew the battery to 144 assigned tests and `Frozen OAM2 Increment` was the single named failure, and read **144/144 (100.00%)** from v2.6.18 — **a score v3.1.0 showed was overstated**: the old ROM's `Misaligned OAM behavior` fail path fell through to a pass, hiding a real failure in every one of those releases; on upstream `f5f41dc2` the core reads **146/146** with that failure fixed, on upstream `66e87112` (v3.6.2) **147/147**, and on upstream `a4807f1` (v3.7.3 to v3.7.5) still **147/147** — and the number was never always *by construction*: v2.3.4, v2.3.7, v2.3.9, the rung-3 releases v2.5.4-v2.5.6 and v2.6.17 change the core, so for those it is **verified** rather than inherited, and saying which is which is the point. **Full per-release detail is in `CHANGELOG.md` and `docs/STATUS.md` (the single source of truth)** — the entries below (v2.1.0 "Fathom" was the prior anchor here; v2.0.8 → v2.0.1) are the older historical trail, retained rather than duplicated.
- **Historical detail — v2.0.8 "Harbor"** (2026-07-09) (the preceding release is v2.9.9 "Ballast"; see the release line above) — the eighth release of the **v2.0.x mobile-finalization train** and the **iOS release candidate** ("Harborlight"), the final release of the iOS finalization window (**v2.0.5 → v2.0.8**). A **host / iOS-only** cut: the cycle-accurate core is **unchanged and byte-identical to v2.0.7** (AccuracyCoin still **141/141, 100.00%**; nestest 0-diff; `#![no_std]` chip stack untouched). It stages the App Store scaffolding for v2.1.0: version-controlled **App Store Connect listing metadata** (`fastlane/metadata/ios/{en-US,es-ES}/`, mirroring the Android tree, files-only), a **dormant App Store `release` lane** in `fastlane/Fastfile` that stages the build + listing but **does not submit** (`submit_for_review: false`) and is **not** CI-wired (the interim channel stays **TestFlight**), and an **App-Review §4.7 self-audit** (no bundled/downloadable ROMs, ownership notice, searchable library, 4+ rating) in `docs/archive/ios/ios-v2.0.8-readiness.md`. Version bump (workspace `2.0.7 → 2.0.8`; iOS `MARKETING_VERSION → 2.0.8`). **No store submission** (that is v2.1.0); screenshots, real signing, the listing upload, and the App-Review submission are the **maintainer / v2.0.9 / v2.1.0** closeout. See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.0.8]` + `docs/archive/ios/ios-v2.0.8-readiness.md` + `to-dos/archive/plans/v2.x/v2.0.5-v2.0.8-ios-finalization-plan.md`.
- **Earlier in the train:** **RustyNES v2.0.7 "Harbor"** (2026-07-09) — the seventh release of the **v2.0.x mobile-finalization train** and the **third iOS finalization release** ("Trim"), continuing the iOS window (**v2.0.5 → v2.0.8**). A **host / iOS-only** cut: the cycle-accurate core is **unchanged and byte-identical to v2.0.6** (AccuracyCoin still **141/141, 100.00%**; nestest 0-diff; `#![no_std]` chip stack untouched). It wires the **App Store submission floor** (Apple mandates the **iOS 26 SDK / Xcode 26** for every App Store Connect upload from **2026-04-28**, so the tag-gated iOS CI now selects the newest Xcode 26.x on the runner — a build-SDK pin, non-breaking fallback on older images), **reconciles the deployment target `iOS 15.0 → 17.0`** to match the code's real API floor (`NavigationStack` iOS 16 + `.topBarTrailing` iOS 17, unguarded at 12+ sites — the prior 15.0 was never buildable), and **re-audits `PrivacyInfo.xcprivacy`** against the v2.0.6 crash reporter (no new data type / required-reason API — local-only, backup-excluded, off by default). Version bump (workspace `2.0.6 → 2.0.7`; iOS `MARKETING_VERSION → 2.0.7`). **TestFlight-only** (App Store + AltStore PAL deferred to v2.1.0); on-device profiling + the Xcode-26 archive are a **maintainer / v2.0.9** step. See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.0.7]` + `docs/archive/ios/ios-v2.0.7-readiness.md` + `to-dos/archive/plans/v2.x/v2.0.5-v2.0.8-ios-finalization-plan.md`.
- **Earlier in the train:** **RustyNES v2.0.6 "Harbor"** (2026-07-09) — the sixth release of the **v2.0.x mobile-finalization train** and the **second iOS finalization release** ("Parity"), continuing the iOS window (**v2.0.5 → v2.0.8**). A **host / iOS-only** cut: the cycle-accurate core is **unchanged and byte-identical to v2.0.5** (AccuracyCoin still **141/141, 100.00%**; nestest 0-diff; `#![no_std]` chip stack untouched), so no accuracy / save-state / determinism number moves. It adds a **new opt-in, privacy-first crash-reporting surface** (off by default — the iOS analogue of the Android v1.8.8 `CrashReporter`, closing the v1.9.9 iOS-applicable deferral): **Settings → Diagnostics** installs an uncaught-`NSException` handler that writes **local** crash logs the user can view + copy in-app — **nothing is uploaded**, so the "Data Not Collected" privacy label is unchanged (EN + ES); the handler re-checks the live opt-in at crash time so opting out stops new logs immediately. It also records the **feature-parity re-verification** of the v1.9.x host features (Game Center, CloudKit save sync, MFi controllers, capture / PiP, accessibility) against the unchanged v2.0.0 bridge surface. Version bump (workspace `2.0.5 → 2.0.6`; iOS `MARKETING_VERSION → 2.0.6`). **TestFlight-only** (App Store + AltStore PAL deferred to v2.1.0); on-device crash-capture verification is a **maintainer / v2.0.9** step. See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.0.6]` + `docs/archive/ios/ios-v2.0.6-readiness.md` + `to-dos/archive/plans/v2.x/v2.0.5-v2.0.8-ios-finalization-plan.md`.
- **Earlier in the train:** **RustyNES v2.0.5 "Harbor"** (2026-07-09) — the fifth release of the **v2.0.x mobile-finalization train** and the **first iOS finalization release** ("Landfall"), opening the iOS window (**v2.0.5 → v2.0.8**) that mirrors the Android v2.0.1 → v2.0.4 window. A **host / iOS-only** cut: the cycle-accurate core is **unchanged and byte-identical to v2.0.4** (AccuracyCoin still **141/141, 100.00%**; nestest 0-diff; `#![no_std]` chip stack untouched), so no accuracy / save-state / determinism number moves. It re-ports the frozen v1.9.9 SwiftUI / Metal app onto the v2.0.0 "Timebase" core: **(1)** the **pre-Timebase movie warning surfaced + localized on iOS** — a non-blocking notice on its own channel (multiplexed through a single alert that prefers an error when both are queued, **EN + ES**, drained via `EmulatorCore.drainWarnings()` → `NesController.drainWarningCodes()`, wording byte-identical to the Android v2.0.4 string) so loading a pre-v2.0.0 `.rnm` tells the user byte-exact framebuffer/audio reproduction isn't guaranteed across the ADR-0028 timebase change; **(2)** the **UniFFI-Swift binding surface re-confirmed** against the v2.0.0 bridge (`drainWarningCodes` / `HostWarning.preTimebaseMovie` / `moviePlay`, host-verified Swift emit); and the **version bump** (workspace `2.0.4 → 2.0.5`; iOS `MARKETING_VERSION 1.9.1 → 2.0.5`, realigned from the frozen v1.9.x default). **TestFlight-only** (App Store + AltStore PAL deferred to v2.1.0); the on-device closeout — the xcframework build on macOS (**Xcode 26 / iOS 26 SDK**), save-state migration from a v1.9.x install, and the AccuracyCoin / SMB / Zelda determinism smoke on Apple silicon — is a **maintainer / v2.0.9** step. See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.0.5]` + `docs/archive/ios/ios-v2.0.5-readiness.md` + `to-dos/archive/plans/v2.x/v2.0.5-v2.0.8-ios-finalization-plan.md`.
- **Earlier in the train:** **RustyNES v2.0.4 "Harbor" ("Slipway")** (2026-07-08) — the fourth release of the **v2.0.x mobile-finalization train** and the **Android release-candidate** milestone. A **host / Android-only** cut: the cycle-accurate core is **unchanged and byte-identical to v2.0.3** (AccuracyCoin still **141/141, 100.00%**; nestest 0-diff; `#![no_std]` chip stack untouched), so no accuracy / save-state / determinism number moves. It stages the RC scaffolding a maintainer needs to upload the Android app to a Play Console testing track: the `release` build type wired to the upload keystore with a **graceful debug-signing fallback** (keyless CI / local `assemble{Foss,Play}Release` still produces an installable — debug-signed, never shippable — RC artifact); debug-only **StrictMode** diagnostics (`DebugStrictMode`, thread + VM, log-only, `BuildConfig.DEBUG`-guarded, inert in release) as the host complement to the on-device crash-free-rate / ANR gate; version-controlled **fastlane Play Console listing metadata** (`fastlane/metadata/android/{en-US,es-ES}/`); an **R8/ProGuard final hardening review** (keep set confirmed complete, none loosened); and the **version bump** (workspace `2.0.3 → 2.0.4`; Android `versionCode 20003 → 20004` / `versionName → 2.0.4`). The `foss` flavor stays **behaviour-identical**. **No store submission** (that is v2.1.0); the on-device closeout — real-keystore signing, internal/closed testing track, crash-free-rate + ANR gate on hardware, live monetization runtime, the deferred per-feature gate migration — is a **maintainer / v2.0.9** step. See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.0.4]` + `to-dos/archive/plans/v2.x/v2.0.4-android-rc-plan.md`.
- **Earlier in the train:** **RustyNES v2.0.3 "Harbor" ("Keel")** (2026-07-08) — the third release of the **v2.0.x mobile-finalization train** and the one that makes the octal-latch accuracy work real at the shipped default. The **2-cycle-ALE PPU fetch model is promoted from the experimental `mc-ppu-2cycle-ale` flag to the unconditional, only PPU fetch path** (ADR 0030), so the shipped default now scores **AccuracyCoin 141/141 (100.00%, RAM-authoritative)** — both **"ALE + Read"** (`$0491`) and **"Hybrid Addresses"** (`$0492`) pass out of the box (previously an honest 139/141). This is the genuine two-dot fetch (even-dot ALE-drive + `octal_latch` load; odd-dot `(address & 0x3F00) | octal_latch` splice + read) where the latch *naturally* carries the stale byte (`copy_v_delay = 4` → NT splice `$2F19` for Hybrid; `$2007`-ALE overlap freeze → `$0FFF` for ALE+Read), replacing v2.0.2's whole-dot `+1 coarse-X` stand-in. **Both experiment flags retired** (`mc-ppu-2cycle-ale` + `mc-ppu-bus-addr-hybrid`); stand-in code deleted; `octal_trace` survives behind the new default-off `ppu-octal-trace`. Verified: **60-ROM oracle 60/60** with two documented re-blesses (SMB3, Uchuu Keibitai SDF — single-tile `$2006`-during-render shifts, more TriCNES-faithful, audio/cycle byte-identical), nestest 0-diff, mmc3 18/18, `ppu_sprites` 19/19; ~10% headless frame-cost rise (~4.15 ms/frame). **Save-state:** additive **`PPU_SNAPSHOT_VERSION` 4 → 5** tail (netplay-rollback determinism; pre-v5 `.rns` still load; forward-incompatible with ≤v2.0.2 but not an ADR-0028 epoch break). Also: the **Harbor Android foss/play monetization glue** (step 5 — AppLovin MAX + RevenueCat 8.10.0 `MonetizationGate`, gating/paywall/session/progress; no-op `foss` twin; both flavors assemble, dormant pending v2.0.9 on-device verify) + a **host-localizable mobile bridge-warning** API (`HostWarning` enum + `drain_warning_codes()`). See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.0.3]` + `to-dos/archive/plans/v2.x/v2.0.3-2cycle-ale-plan.md`.
- **Earlier in the train:** **RustyNES v2.0.2 "Harbor" ("Soundings")** (2026-07-08) — the second release of the **v2.0.x mobile-finalization train** and Harbor's **headline accuracy release**: the two new upstream AccuracyCoin PPU tests v2.0.1 documented as honest gaps — **"ALE + Read"** (`$0491`) and **"Hybrid Addresses"** (`$0492`) — are now **solved flag-on** by a whole-dot port of TriCNES's **octal-latch multiplexed-bus PPU model** (ADR 0030, commit `27c103c`), behind the pre-existing default-off `mc-ppu-bus-addr-hybrid` flag. **Shipped default stays honest 139/141 (98.58%), byte-identical to v2.0.1; flag-on the same build is verified 141/141 (100.00%)** (framebuffer 100%, nestest 0-diff, mmc3 A12 + IRQ all pass, `ppu_sprites` 19/19). The campaign corrected two ADR 0030 premises — **Mesen2 does NOT pass these tests** (both bytes `0x0A`; the correct oracle is TriCNES, the AccuracyCoin author's own MIT emulator, TriCNES (upstream) commit `9199870`), and **a whole-dot port suffices** (the full 2-cycle-ALE refactor was not required). Per the maintainer's **refine-then-promote** decision (ADR 0030), the flag ships **default-off** in v2.0.2 and is **promoted to default (shipped 141/141) in v2.0.3** — after the Hybrid `+1 coarse-X` approximation is reworked to a first-principles latch-carry model and gated on the 60-ROM commercial byte-identity oracle. No snapshot-format bump (`PPU_SNAPSHOT_VERSION` stays 4). **This release does not claim the shipped build is 141/141, nor that the flag is promoted.** See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.0.2]` + `to-dos/archive/plans/v2.x/v2.0.2-harbor-plan.md`.
- **Earlier in the train:** **RustyNES v2.0.1 "Harbor" ("Mooring")** (2026-07-08) — the first release of the **v2.0.x mobile-finalization train** on the v2.0.0 "Timebase" core: the Android core re-port + `foss`/`play` flavor-split scaffolding (ADR 0025), the **AccuracyCoin oracle re-sync** (catalog 144→146 rows / 139→141 assigned; measured honestly at **139/141, 98.58%** — the two new upstream PPU tests "ALE + Read" / "Hybrid Addresses" documented as gaps, then solved flag-on in v2.0.2 per ADR 0030), the **CI cost optimization** (heavy suite gated to `release/*` + a weekly cron), the **dependency sweep** (uniffi 0.32 / mlua 0.12 / wgpu-naga 29.0.4 / cc 1.2.66; wgpu 30 deferred on the egui 0.35 pin), and the **`mc-r1-dmc-abort-probe` housekeeping removal**. Every core change is behaviour-neutral, so the deterministic core is byte-identical to v2.0.0: the **139 passing** AccuracyCoin tests and nestest 0-diff are unchanged — only the *denominator* grew (139→141) as the oracle re-sync added the two new upstream PPU tests. See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[2.0.1]` + `to-dos/archive/plans/v2.x/v2.0.1-harbor-plan.md`.
- **Historical anchor — the last v1.x release:** **RustyNES v1.10.0 "Arcade"** (2026-07-01) — the native **Libretro core** (`crates/rustynes-libretro` builds `rustynes_libretro` for RetroArch: allocation-free video, batched-audio dynamic-rate sync, WRAM/SRAM RetroAchievements maps, deterministic rollback-ready save-states) plus the egui 0.34.3 → 0.35.0 dependency-tier refresh. It closed an unbroken additive/off-by-default chain running all the way back to v1.0.0: the **v1.1.0 → v1.7.1 "Forge"** desktop-feature line, the **v1.8.0 → v1.8.9 "Atlas"** Android platform train, and the **v1.9.0 → v1.9.9 "Workshop"** iOS TestFlight train (see the sub-bullets below for each). AccuracyCoin has held **100.00% (139/139)** and nestest **0-diff** through every one of these releases; mapper coverage is **172 families** (Core / Curated / BestEffort, CI honesty-gated). RustyNES ships as: a native desktop app (Linux/macOS/Windows), a WebAssembly build (browser demo), a native Android app (GitHub-sideload; Google Play deferred to v2.1.0), a native iOS/iPadOS app (TestFlight; App Store deferred to v2.1.0), and a native Libretro/RetroArch core. See `docs/STATUS.md` (single source of truth) + `CHANGELOG.md` `[1.10.0]`…`[1.0.0]`.
- **v2.0.0 "Timebase" — released 2026-07-03.** The forward architectural milestone this Status block used to describe as a distant, high-risk future refactor (see "The path to v2.0.0" below, now updated) has landed and shipped: the one-clock/every-cycle-bus-access scheduler promote (beta.1→beta.4, PRs #217-220), full Vs. `DualSystem` dual-console support with a real commercial-title boot (beta.5, PR #221), and the save-state/movie format break + the two capstone ADRs (rc.1, PR #222 — ADR 0028 save-state v3 + ADR 0029 the timebase architecture) are all merged to `main`. AccuracyCoin held 100% (139/139) at every gate across all five betas + rc.1. The MMC3 R1/R2 IRQ-timing residual was investigated exhaustively (21+ documented attempts total, including two dedicated 2026-07-02 campaigns) and is by-design-deferred beyond v2.0.0 with a mechanism-level explanation (ADR 0002's decision-update section) rather than closed — this is the one known gap in an otherwise complete cut. The tag + release-ceremony + binary publish are done, and the **v2.0.1 "Harbor" ("Mooring")** train now builds on it.
- **RustyNES feature/platform-release history (on the v1.0.0 core; all additive / off-by-default; AccuracyCoin held 100% (139/139) throughout):**
  - **v1.1.0 "Scriptable"** (2026-06-15) — full NES_NTSC composite + CRT/scanline shaders + `.pal` palette filters; NES Power Pad + turbo/autofire + an input-display overlay + a per-game nametable-mirroring override DB; debugger breakpoints + a cycle trace logger + an event viewer (behind `debug-hooks`); an NSF/NSFe player + a 5-band graphic EQ; and the flagship **Lua scripting engine** (`rustynes-script`, ADR 0010). See `CHANGELOG.md` `[1.1.0]`.
  - **v1.2.0 "Curator"** (2026-06-15) — library / compatibility / reach: mapper tiering (Core / Curated / BestEffort, ADR 0011) **51 → 87 families** behind a CI honesty gate; `.zip` loading + `.ips`/`.ups`/`.bps` soft-patching; a per-game DB + in-app ROM-Database editor; live NTSC knobs + a composable ShaderStack + CRT preset bank (ADR 0013) + a default-off HD-pack loader; Family BASIC keyboard / SNES mouse / Arkanoid-both-ports / Game-Genie code DB; Lua `onNmi`/`onIrq`/`setInput`; menu-bar UX + FontAwesome icons; web touch controls + Power Pad + an experimental wasm Lua piccolo backend (ADR 0012); a turn-key netplay `deploy/` bundle; and a PGO CI gate. The SMB3 World 1-1 sprite-flicker (a PPU OAM-row-corruption bug) and the Mapper 89 bus conflict were fixed. See `CHANGELOG.md` `[1.2.0]`.
  - **v1.3.0 "Bedrock"** (2026-06-16) — toolchain modernization (edition 2024 / Rust 1.96 / egui 0.34.3 + wgpu 29.0.3 + rfd 0.17.2); a frame-pacing fix; a Memory Compare panel + a menu/Settings reorg + per-setting auto-save; mapper coverage **87 → 101 families** + Vs. DualSystem header detection (NES 2.0 byte-13); HD-pack `<condition>`/`<background>` rules (ADR 0014); netplay desync diagnostics + niche peripheral aliases; and a PGO/BOLT CI gate. See `CHANGELOG.md` `[1.3.0]`.
  - **v1.4.0 "Fidelity"** (2026-06-16) + the **v1.4.1** patch (2026-06-16) — accuracy polish (triangle ultrasonic silence; the DMC-DMA ↔ controller-read conflict verified + documented); per-channel audio mixing; devtools finish (symbol-file `.sym`/`.mlb`/`.nl` loading + event breakpoints); browser QoL (wasm `.rnm` movie I/O + IndexedDB save-states); a measure-first perf pass (−8% on the rendering-heavy bench); a clap-4 styled `--help` + a `rustynes help` ratatui TUI (native-only); and mapper coverage **101 → 113 families** (boot-smoke verified). v1.4.1 added four more BestEffort boot/decode fixes (m92 / m94 / m145 / m147) + a screenshot-corpus tier reorg. See `CHANGELOG.md` `[1.4.0]` + `[1.4.1]`.
  - **v1.5.0 "Lens"** (2026-06-17) — the insight + scriptability + creator-tooling + polish release, eight additive workstreams: debugger visualization (Input Miniatures overlay, PPU event-viewer heatmap, per-scanline trace viewer, HD-pack per-pixel inspector); Lua dev/TAS API depth; creator/TAS tooling (a TASVideos compatibility pass, NSF waveform scope); frontend pacing & audio-sync perf; a native-UI overhaul + in-app Documentation pane; UX polish (named-palette editor, an "Enhancements" group with sprite-limit-disable/overclock staged-but-inert pending v2.0 per ADR 0002); accessibility (UI scaling, high-contrast + Okabe-Ito themes, keyboard-only nav); mapper breadth **113 → 123 families**; and casual-mode browser RetroAchievements *scaffolding* (ADR 0015, off-by-default `browser-cheevos`). See `CHANGELOG.md` `[1.5.0]`.
  - **v1.6.0 "Studio"** (2026-06-18) — the studio / TAS-tooling / debugger-depth / accuracy-and-breadth release: the TAStudio piano-roll TAS editor + `.fm2`/`.bk2` movie interop + Lua driving/data; Mesen2-class debugger depth (expression/conditional breakpoints + R/W/X watchpoints + a hex editor + RAM search); off-axis-accuracy verification; mapper breadth → **150 families** + the UNIF (`.unf`) loader; FDS-proper; A/V recording; HD audio; and the shader/filter ecosystem (LMP88959 NTSC/PAL + hqNx/xBRZ + constrained `.slangp`/`.cgp` import). See `CHANGELOG.md` `[1.6.0]`.
  - **v1.7.0 "Forge"** (2026-06-19) + the **v1.7.1** patch — the writable/programmable-tooling + accuracy + mapper-breadth + reach release (MAXIMAL A–H over five betas + a wave-2 reach pass): F accuracy hardening; G1 reusable-ASIC mappers **150 → 168 families**; A editing-capable tools + inline 6502 assembler; C debugger depth (callstack/step + `.dbg` source maps); B scriptable TAStudio (`tastudio.*`) + full Lua parity; E host IPC/automation behind the off-by-default `script-ipc` feature (ADR 0016); D Zwinder rewind + movie import; G2/G3 expansion-audio; G5 HD-Pack Builder (ADR 0017) + the real-Mesen `<tile>` loader fix (ADR 0018); plus the H1–H9 reach wave (browser-RA finish + RA HUD, spectator netplay, per-game `<rom>.json` overrides + DIP editor + lag counter (ADR 0019), audio depth (ADR 0020), web/wasm parity (ADRs 0021/0022), an i18n framework (ADR 0023), and the `full` maximal-native-feature build). v1.7.1 added seven bugfix/polish fixes. See `CHANGELOG.md` `[1.7.0]` + `[1.7.1]`.
  - **v1.8.0 … v1.8.9 "Atlas"** (2026-06-19 … 2026-06-20) — the **Android platform train** (the first *platform* releases; new crates `rustynes-mobile` UniFFI bridge + `rustynes-android` JNI glue + an `android/` Gradle/Compose app, ADR 0024). v1.8.0 foundation → v1.8.5 power-user (palette/HD-pack/`.zip`/movies) → v1.8.6 (Lua + RA + direct-IP/LAN netplay) → v1.8.7 "Connectivity completion" (CGNAT/TURN room-code netplay + robust hardware controllers P1–P4) → v1.8.8 "Atlas" (AGP9/Gradle9 + Window-Size-Class adaptive + edge-to-edge/Material You; EN/ES i18n; box-art library; Baseline Profiles + R8 full-mode; capture/MP4-clip + PiP/tile/shortcuts/Glance-widget; TV/Leanback + a11y; Play Games cloud-saves/achievements + Play-Integrity + update/review/vitals, all default-off) → **v1.8.9** (13-PR Dependabot consolidation; a then-dormant `rustynes-monetization` crate wired into the Android build — **since removed permanently in v2.2.6 per ADR 0035; it never went live**). See `CHANGELOG.md` `[1.8.0]`…`[1.8.9]`.
  - **v1.9.0 … v1.9.9 "Workshop"** (2026-06-25 … 2026-06-26) — the **iOS/iPadOS TestFlight train**, mirroring the Android arc release-for-release on the byte-identical core (new crates `rustynes-ios` Metal/CoreAudio shim reusing `rustynes-mobile` verbatim, ADR 0026). v1.9.0 "Sunrise" foundation (SwiftUI shell + xcframework) → v1.9.4 "Lens" (full wgpu→Metal renderer + WGSL shader stack) → v1.9.6 "Link" (Lua + RetroAchievements + LAN netplay) → v1.9.7 "Relay" (CGNAT/TURN room-code netplay + iCloud/CloudKit save-state sync) → v1.9.8 "Horizon" (accessibility + EN/ES i18n + ReplayKit + Game Center + the dormant StoreKit seam, ADR 0027 §4.7 compliance) → **v1.9.9 "Workshop"** (creator/power tools: Cheats, a FOSS-gated read-only debugger, a touch TAStudio piano-roll, foreign movie import, host-side audio-depth DSP — the final pre-Timebase readiness gate). Distributed by TestFlight only; App Store deferred to v2.1.0 alongside Google Play. See `CHANGELOG.md` `[1.9.0]`…`[1.9.9]`.
  - **v1.10.0 "Arcade"** (2026-07-01) — the native **Libretro core** (`crates/rustynes-libretro`, RetroArch integration) + the egui 0.34.3 → 0.35.0 dependency-tier refresh. See `CHANGELOG.md` `[1.10.0]`.
- **Historical — the v2.0.0 tag itself, shipped 2026-07-03.** All development work for v2.0.0 "Timebase" is merged to `main` (see the bullet above); the only remaining step is the release ceremony (pre-release gate checklist, tag, `release-auto.yml` binary publish).
- **Engine-lineage — the "optimized performance" pass** (folded into v1.0.0): a frontend + build performance pass — a Performance panel + CSV "Logging" checkbox; a lock-free SPSC audio ring + **dynamic rate control**; a **display-sync pacing matrix** (`auto|display|vrr|wallclock`) + **late input latch**; a **snapshot fast path** (36→14.6 µs) + **run-ahead** (default 1, persistent timeline byte-identical); **mapper-caps + pixel-LUT + fat-LTO + SIMD** (**−26%** rendering-heavy bench, −16% nestest); a **dedicated emulation thread** (default-ON `emu-thread`, lock-free `SharedInput`, netplay-pause TOCTOU-closed) + best-effort Linux priority elevation; and a browser **AudioWorklet** + **rAF display-sync**. See `docs/release-notes/v2.8.0.md` (engine-line detail).
- **Engine-lineage — the master-clock milestone:** the engine's v2.0 line made the R1 `u64` master clock the default (AccuracyCoin 90.65%→**100.00%**, region-exact 3.2:1 PAL via the unified DMA engine) and then removed the legacy integer-lockstep scheduler (R1 is the only path; the `mc-r1-*` flags no longer exist). See `docs/audit/v2.0-phase7f-r1-default-promotion-2026-06-10.md`.

> **The bullets that follow (down to the engine-lineage Phase 6 entry) are the
> inbound engine's own release line — its `v1.x`/`v2.x` tags + 2026-05-2x dates.
> They are *engine history*, folded into the RustyNES v1.0.0 core; they are NOT
> the RustyNES v1.x feature releases listed at the top of this Status block.**

- **Engine-lineage phase:** **engine v1.7.0 (2026-05-25)** — **niceties milestone**: Four Score 4-player support (bus `$4016`/`$4017` 24-read multiplex of 4 controllers + adapter signature; opt-in, OFF by default = byte-identical two-controller reads; a P3/P4 keyboard + gamepad rebind UI + a "Four Score" toggle), GameShark-style raw RAM cheats (`Nes::poke_ram` applied caller-side after `run_frame`, alongside the v1.6.0 Game Genie support; a `RawCheat` `$addr=$value [if $compare]` section in the cheat panel persisted per-ROM), and an in-app graphics/audio/rewind settings panel. **Additive, independent of the deferred v2.0 master-clock axis**; AccuracyCoin held **90.65%**, oracle 60/60, sacred trio + B4 byte-identical, determinism preserved. Workspace `--features test-roms`: **702 strict + 10 ignored**. See `docs/audit/gap-analysis-remediation-plan-2026-05-25.md` §2 + `CHANGELOG.md` `[1.7.0]`.
- **Engine-lineage phase:** **engine v1.6.0 (2026-05-25)** — **frontend-polish milestone** (the engine's v2.0.0 plan's original v1.5.0 content, deferred when Phase 7 took that slot). **Additive, independent of the deferred v2.0 master-clock axis**; AccuracyCoin held **90.65%**, oracle 60/60, sacred trio + B4 byte-identical, determinism preserved. Landed across 6 sprints: (0) `x86_64-apple-darwin` release target dropped (ADR 0009, Aug-2027 runner sunset); (1) Game Genie cheats (core `rustynes-core/src/genie.rs` runtime overlay — off by default, not in the save-state — + a debugger cheat panel with per-ROM persistence); (2) in-app gamepad rebinding UI (config-driven `[input.gamepad1/2]` + P2 keyboard rows + axis-as-dpad; serde default = the legacy Xbox layout); (3) controls/configuration doc-sync; (4) browser (wasm) `.rnm` movie download/upload + localStorage save-states; (5) a non-flaky frame-time regression CI gate + a rendering-heavy `flowing_palette` bench. Workspace `--features test-roms`: **688 strict + 10 ignored**. See `docs/audit/gap-analysis-remediation-plan-2026-05-25.md` + `CHANGELOG.md` `[1.6.0]`.
- **Engine-lineage phase:** Phase 7 — **engine v1.5.0 (2026-05-24)**: **Nesdev Accuracy Hardening** (the genuinely-skipped phase; see numbering note below). Coverage + region validation + developer ergonomics + documented scope closure — **additive only**, AccuracyCoin held at **90.65%**, oracle 60/60, sacred trio + B4 byte-identical. Landed across 4 sprints: (1) blargg `instr_misc`/`instr_timing`/`cpu_reset` corpus wired (+8 strict); (2) seeded power-on RAM randomization developer mode (`Nes::from_rom_with_power_on_seed`; default path unchanged) + NMI/IRQ B-flag + `$4015` open-bus guards; (3) automated PAL/Dendy timing gates (per-region constant table + frame-structure integration test); (4) VRC2/4 + M34 NINA-001 submapper fixtures (replacing the rotted `vrc24test`) + `compatibility.md` platform-scope closure (FDS plan, Vs/PC10, PPU variants, input devices, long-tail policy). Workspace `--features test-roms`: **661 strict + 10 ignored**. Deferred to v2.0 (master-clock axis): C1 IRQ-sample, `$2002` sub-cycle, SH\* internal-bus, stale-shifter, `$2007` rendering, FDS code, PAL 3.2:1 CPU:PPU ratio. See `docs/audit/phase-7-*` + `CHANGELOG.md` `[1.5.0]`.
- **Engine-lineage phase:** Phase 10 — **engine v1.4.0 (2026-05-24)**: **TAS movie recording/playback**. Deterministic `.rnm` record/replay + save-state branching (ADR 0008: `RNESMOV1` header + ROM SHA-256 + optional `.rns` start point + per-frame input stream); `MovieRecorder`/`MoviePlayer` in `rustynes-core` (no_std) + record/play/branch hotkeys (`F6`/`F7`/`F8`) + a read-only REC/PLAY egui overlay; native `.rnm` save/load (wasm I/O is a follow-up). No API break (additive `Nes::buttons` getter; `run_frame` byte-for-byte unchanged) → oracle 60/60, AccuracyCoin 90.65%, B4 + sacred trio preserved. Determinism proven by byte-identical round-trip tests; **636 strict + 8 ignored**. Clean-room from Mesen2 `Core/Shared/Movies/` + FCEUX `.fm2` + TetaNES `.replay`. Delivered across Sprints 4.1 (core) + 4.2 (frontend UI). The prior **Phase 9 — v1.3.3 RELEASED (2026-05-24)**: bug-fix patch (frontend-only; native unchanged, pixel-identical) closing two wasm/GitHub-Pages issues + a native pacing refinement — (1) wasm/Pages severe stutter + freezes (v1.3.2 regression): the wasm idle path busy-looped on `ControlFlow::Poll` alongside the rAF loop + a missing `request_redraw()` re-arm could stall it; fixed to `ControlFlow::Wait` + an unconditional rAF re-arm; (2) wasm/WebGL2 palette wrong: wgpu-hal double-encodes sRGB on the GL surface, so the GL pipeline now stays UNORM (zero conversion, matches the correct canvas-2D path); native keeps sRGB → pixel-identical; (3) native residual stutter: chunked pacer sleep + 2 ms spin margin. Both wasm fixes need browser confirmation. Workspace **616 strict + 6 ignored** (unchanged). The prior **v1.3.2 RELEASED (2026-05-24)** closed two v1.3.1 follow-ups: dead keyboard input after the config migration (`parse_keycode` legacy keycode aliases) + a first wasm rAF-pacing attempt. **v1.3.1 RELEASED (2026-05-24)** was a bug-fix patch on the v1.3.0 WebAssembly milestone with three fixes (no API break, no accuracy change): (1) green/garbage left-edge column while scrolling — BG attribute (palette) shifters were one tile out of phase with the pattern shifters (`086ce4d` regression), now 16-bit + lockstep (AccuracyCoin-neutral; PPU save-state v1→v2); (2) stutter / non-smooth framerate — configurable present mode (default `Mailbox`) + a native sleep-then-spin frame pacer replacing the jittery `ControlFlow::WaitUntil` cadence (user-confirmed smooth); (3) legacy `config.toml` now migrated in place (backup + loud summary) instead of silently dropped. MM3 MMC3 stage-select shear investigated, confirmed not-a-regression, deferred to v2.0 (C1 axis). Oracle 60/60; AccuracyCoin 90.65%; B4 + sacred trio preserved. See `CHANGELOG.md` `[1.3.1]`. **v1.3.0 (2026-05-24)** landed the WebAssembly target: `wasm32-unknown-unknown` frontend in two flavours (`wasm-winit` default = full winit+wgpu+egui, 2.12 MiB gzip; `wasm-canvas` ~316 KB embed), GitHub Pages deploy (`https://doublegate.github.io/RustyNES/`), CI `wasm` clippy job + 5 MiB size-budget gate, all Pages actions on Node 24 — delivered across Sprints 1.1 → 1.2 → 1.3 → 1.4a → 1.4b → 1.4c → 2.
- **Engine-lineage phase:** Phase 8 — **engine v1.2.0 (2026-05-24).** DMC DMA scheduler refactor landed under default-off cargo feature `dmc-get-put-scheduler` introducing Mesen2's canonical get/put cycle alternation model alongside the v1.1.0 phase-agnostic scheduler via the parallel-implementation pattern (ADR 0007). AccuracyCoin DMA cluster under flag-on: **6/10 match baseline** (closing 4 → 0 deferred to v1.2.x patches or v2.0 master-clock absorption). Default build bit-identical to v1.1.0.
- **Engine-lineage — earlier work:** **engine v1.1.0 (2026-05-25)** — VRC7 OPLL FM audio via clean-room pure-Rust port of `emu2413 v1.5.9` (MIT); ADR 0006 supersedes ADR 0004; *Lagrange Point* plays with audio. (engine v1.1.0 was an engine v2.0.0-release-plan milestone slotted between Phase 6 and Phase 8, **not** the ROADMAP's Phase 7 — see the numbering note below.) Phase 6 — **engine v1.0.0 (2026-05-23)**: AccuracyCoin gate CLEARED at 90.65% (126/139); T-60-001 C1 IRQ-timing residuals (3 `cpu_interrupts_v2` sub-ROMs + `mmc3_test_2/4` #3) deferred to the master-clock-precise scheduling refactor (Session-29 empirically falsified Option A global PPU-position shift; 17 documented rollbacks). [That engine-lineage master-clock work subsequently landed in the RustyNES v1.0.0 core, taking AccuracyCoin to 100%.]
- **Phase-numbering note:** the shipped releases v1.1.0 → v1.4.0 were sequenced from the v2.0.0 release plan and back-labelled in the detailed sections as v1.1.0 (VRC7) → Phase 8 (v1.2.0 DMC) → Phase 9 (v1.3.0 wasm) → Phase 10 (v1.4.0 TAS). **Phase 7 — Nesdev Accuracy Hardening (below) was authored but never executed**; it is now being executed as **v1.5.0**. See `docs/audit/phase-7-assessment-2026-05-24.md` for the full intent-vs-accomplished-vs-completable disposition.
- **Current state (historical snapshot; see the Status section at the top for the live answer):** at the time this bullet was written, **RustyNES v2.2.6 "Almanac" was the latest release** (see the Status section at the top; the v2.2.4 "Cartridge" libretro-cut detail there is historical). `docs/STATUS.md` + `CHANGELOG.md` carry the authoritative v2.1.0 → v2.2.6 line. **v2.0.0 "Timebase" shipped 2026-07-03** — the paragraph below describing it as "code-complete, tag pending" is retained as a historical snapshot of that release's landing, not a current-state claim. Every accuracy, compatibility, platform, netplay, RetroAchievements, FDS, Vs/PC10, and performance milestone in the engine-lineage history above is folded into the v1.0.0 core; the v1.1.0 → v1.7.x feature releases then layered (in order) the Lua scripting engine + visual filters/peripherals/devtools/NSF, the library/compatibility/reach pass, the toolchain modernization + Memory-Compare + Vs.-DualSystem detection, the accuracy-and-finish pass, the insight/scriptability/creator-tooling/polish pass, the studio/TAS-tooling/debugger-depth pass, and the writable/programmable-tooling "Forge" pass; the v1.8.x train ported the whole core to Android, the v1.9.x train ported it to iOS/iPadOS, and v1.10.0 added the native Libretro core. Mapper coverage rose **51 → 172 families** across these releases, all additive / off-by-default, with AccuracyCoin holding **100% (139/139)** the entire time. v2.0.0 then landed the one-clock/every-cycle timebase promote + full Vs. `DualSystem` support + the save-state/movie format break — the first genuinely BREAKING release since v1.0.0, by design (ADR 0028/0029). The engine-lineage version markers (v0.9.x → v2.x) in the bullets above and the phase bodies are upstream history, not RustyNES releases.

**v2.0.0 "Timebase" — historical landing snapshot (shipped 2026-07-03; this section was written as it landed). What shipped (2026-07-01 → 2026-07-03):**

The forward architectural milestone this section used to describe as a distant, XL/HIGH-risk future refactor has landed, across beta.1 → beta.5 → rc.1 (PRs #217-222). What was originally scoped as workstreams A-F in `to-dos/archive/plans/v2.x/v2.0.0-master-clock-plan.md`:

- **A — the one-clock, every-cycle-bus-access timebase (beta.1 → beta.4, PRs #217-220).** Collapsed the five-counter substrate (`Cpu::master_clock`, `Cpu::cycles`, `LockstepBus::cycle`, `LockstepBus::ppu_clock`, `Apu::cpu_cycle`) to ONE canonical counter; made every CPU instruction cycle a real bus access (no busless filler cycles, matching Mesen2's `StartCpuCycle → Read → EndCpuCycle` split-around-the-access model); a cycle-accurate warm-reset sequence. Promoted to the shipped default in beta.4 (BREAKING by design, ADR 0029). AccuracyCoin held 100% (139/139) at every gate.
- **B — residual closure (beta.3 + the 2026-07-02 bounded-effort campaign).** R3 (`apu_reset/len_ctrs_enabled`) closed — reclassified as a harness bug, not a core residual. R4 (`apu_reset/4017_written`) closed via the cycle-accurate reset. R5 (DMC-DMA span) found already-closed pre-beta.1. **R1/R2 (the MMC3 IRQ-timing bracket) investigated exhaustively — 21+ documented attempts total (17 historical + 4 new on 2026-07-02) — and by-design-deferred beyond v2.0.0**, not closed: a mechanism-level finding (the bracket measures a differential interval invariant to any consistent batch re-phasing) explains why every phase/order lever has failed, and identifies the true fix as needing a genuinely finer-than-CPU-cycle scheduler granularity. See ADR 0002's 2026-07-02 decision-update for the full evidence trail and the DO-NOT-RETRY list.
- **C — full Vs. `DualSystem` dual-core support (beta.5, PR #221).** The four `DualSystem` cabinet boards (Tennis, Mahjong, Wrecking Crew, Balloon Fight) now construct and run as genuine two-console pairs via the `Emu` enum front door — core-and-test-harness-only this release (frontend dual-console rendering deferred). **Vs. Balloon Fight boots to a legible, correct attract-mode screen** on a combined dump assembled from a legitimately-owned MAME romset (the previously-circulating "GVS" dumps are provably incomplete — MAME `maincpu` region only, confirmed by CRC32 cross-reference). Wrecking Crew is inconclusive (cross-wiring demonstrably active, but no confirmed title screen); Tennis and Mahjong remain infrastructure-only (no local sub-CPU dump available). This retires the "not yet emulated" DualSystem deferral this section used to carry.
- **D — the breaking-API/save-state/doc-baseline close (rc.1, PR #222).** `CPU_SNAPSHOT_VERSION` 2→3 + `save_state::FORMAT_VERSION` 1→2 (ADR 0028 — clean rejection of pre-v2.0.0 `.rns` slot files, no migration code, per ADR 0003's own MAJOR-boundary policy) and `MOVIE_FORMAT_VERSION` 1→2 (warn-not-reject for `.rnm` movies — input replay still works, the bit-identical guarantee is flagged unverified across the boundary). ADR 0029 formalizes the one-clock timebase as the canonical architecture, superseding the dot-lockstep framing; `docs/architecture.md` got the same banner treatment `docs/scheduler.md`/`docs/cpu-6502.md`/`docs/apu-2a03.md` already had.
- **E — mapper breadth.** Frozen at **172 families** for the v2.0.0 cut (no mapper work landed in the v2.0.0 line — confirmation, not a change).
- **F — perf re-baseline.** Done in beta.4; both configurations clear the 16.639 ms NTSC deadline with wide margin.

**Remaining:** the tag + release-ceremony + binary publish. Once tagged, v2.0.0 becomes the prerequisite the mobile finalization train below has been waiting on.

**Beyond v2.0.0 — the mobile finalization train (maintainer decision, 2026-06-23; unchanged by v2.0.0's completion, just now unblocked):** *(History. The joint store launch never happened; as of v2.9.4 Android ships as GitHub-sideload APKs and iOS through TestFlight, and a free store listing waits until after the v3.x hardware-verification release, per [ADR 0043](../docs/adr/0043-v3-is-the-api-major-and-a-release-candidate-core.md).)*

- **The Android (v1.8.x) and iOS (v1.9.x) apps ship together, after v2.0.0 — the v2.0.1 → v2.1.0 finalization train.** Both apps were deliberately held back from their app stores until the v2.0.0 "Timebase" core landed, so they can finalize and launch **together**: **v2.0.1–v2.0.4** = final Android additions/modifications/enhancements/fixes re-ported onto the v2.0.0 core; **v2.0.5–v2.0.8** = the same iOS finalization; **v2.0.9** = true correctness checks + ready-for-release verification for *both* apps. Until then the apps continue as **GitHub-sideload** (Android) and **TestFlight** (iOS v1.9.0–v1.9.9, already complete) only. Full plan: [`archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md`](archive/plans/v2.x/v2.0.x-mobile-finalization-plan.md).
  - **No monetization (ADR 0035, v2.2.6).** The previously-planned ad-supported freemium model (AppLovin MAX + RevenueCat, a one-time "Remove Ads" unlock, rewarded-ad session extensions, premium features) is **removed permanently** — RustyNES is open-source and income-free forever. The `rustynes-monetization` crate is deleted. The native apps remain **free FOSS apps** (no ads, no tracking, every feature unlocked). Any future store listing is a **free** app.
  - **The `foss` / `play` Android flavor split (ADR 0025, amended by 0035).** A **`foss`** flavor (default — no Google SDKs; the F-Droid + sideload artifact) and a **`play`** flavor (the *free* Google-Play services — Play Games achievements, Cast, Integrity, in-app update, cloud save; no ads, no billing). The service subsystems live behind `src/play/` façades (no-op in `src/foss/`).
- **Beyond v2.1.0 (separate initiatives, no fixed version yet).**
  - **The R1/R2 MMC3 IRQ-timing axis** — the one open technical gap from v2.0.0 (see above). Next credible avenue per the 2026-07-02 campaign: M2-edge-precise (not CPU-cycle-integer) `gap >= 3` low-time accounting on the falling edge, an axis distinct from everything tried so far — genuinely untested, flagged for a future dedicated session rather than squeezed into any near-term release.
  - **Vs. Tennis and Vs. Mahjong DualSystem boot** — needs the missing sub-CPU program dumps (not available locally as of v2.0.0; Balloon Fight and Wrecking Crew's dumps were sourced from a legitimately-owned MAME romset).
  - **Vs. DualSystem frontend integration** — dual-console rendering + 4-port input routing; core-only as of v2.0.0. *Since shipped on desktop and in the libretro core; the web build and the mobile bridge are v2.9.7 in the [line plan](archive/plans/v2.x/v2.9.4-to-v3.0.0-line-plan.md).*
  - **Browser / wasm Lua** maturity (the native Lua engine is feature-complete; the wasm piccolo backend, ADR 0012, is explicitly not byte-parity with native mlua).
  - **Finishing browser RetroAchievements** — the v1.5.0 scaffolding (ADR 0015, off-by-default `browser-cheevos`) needs the auth-proxy deploy, the wasm trampoline marshalling, and a live-browser verify; native RA is unaffected. Plus the live RA-account allowlisting pass with the RA team (the `RustyNES/<ver>` User-Agent is already sent; the allowlisting itself is a request, not a code change).
  - **Long-tail mapper coverage** toward the full ~300-mapper set + **100% TASVideos** compatibility.
- **Engine-lineage forward-roadmap history (folded into the v1.0.0 core; retained for context — NOT a RustyNES release plan):** the inbound engine's own roadmap completed engine v2.6.0 (Vs/PC10 RGB game-verified, +11 mappers→51, N-peer netplay, real-BIOS FDS), engine v2.7.0 (RetroAchievements via the vendored rcheevos FFI; the Vs.-System per-game DIP/2C04-palette DB; deployable browser WebRTC netplay), and engine v2.7.1 (netplay-hardening + live verification, the `power_cycle` cold-boot desync fix, the >2-player browser WebRTC mesh, RA fixes, the MMC6 PRG-RAM fix, the NTSC-filter WGSL crash fix, Vs. DualSystem detection groundwork). All of this is present in the RustyNES v1.0.0 core; stock NES is byte-identical and AccuracyCoin is 100%.
- **Done:** Phases 1-4 complete; Phase 5 Sprints 1-3 shipped — Frontend MVP, save state + rewind + TOML rebinding, egui debugger overlay (CPU/PPU/OAM/APU/memory/mapper panels + in-app rebind modal closing T-52-007), simplified Blargg-style NTSC wgsl post-pass, release workflow + README badges. **Regression-prevention buildout closed (2026-05-17):** 21-ROM permissive baselines + 60-ROM commercial-ROM oracle (54 strict + 6 ignored across 15 mappers) + 81-PNG visual corpus + permanent `scripts/regression-bisect/` tooling + `docs/audit/` decision-rationale tier. Real-game regression on SMB / Excitebike / Kid Icarus closed by the FSM dot-64 reset fix on `accuracy-stabilization` (`834be9e`). Residual accuracy gaps tracked in `CHANGELOG.md` `[Unreleased]` → "Investigated and rolled back". (Historical note: when this bullet was written, v1.0.0 was still gated on the C1 IRQ-timing rework + AccuracyCoin ≥ 90% (then 69.78%) + multi-OS smoke + the 6 ignored commercial ROMs. All of those resolved: **v1.0.0 released** (the 90.65% gate was an interim engine-lineage milestone), the 6 ROMs are strict-passing, and the master-clock refactor (the engine-lineage "v2.0" axis) **shipped as the v1.0.0 default core**, closing the C1 + sub-cycle residuals — the default build measures **AccuracyCoin 100%**. See `docs/audit/gap-analysis-remediation-plan-2026-05-25.md` for the historical trajectory.)
- **Status matrix (single source of truth):** see [`docs/STATUS.md`](../docs/STATUS.md) for the per-test-ROM-suite pass count, mapper coverage matrix, feature flag state, and version policy. This roadmap intentionally keeps a short summary only.
- **Deferred / carryover backlog:** see [`DEFERRED-AND-CARRYOVER-FEATURES.md`](DEFERRED-AND-CARRYOVER-FEATURES.md) for the consolidated catalogue of every deferred, carried-over, manual-verify, and not-yet-implemented feature (reconciled against `main`), grouped by theme with target releases and source plans/ADRs.

## Phases

> **Reminder:** the `v1.x`/`v2.x` version tags inside the Phase bodies below are
> **engine-lineage** markers (the inbound engine's own line, dated 2026-05-2x),
> retained as historical anchors. They are **not** the RustyNES v1.1.0 → v1.8.8
> feature/platform releases (dated 2026-06-1x) tracked in the Status block above,
> and the
> Phase-body "v2.0" deferrals refer to the *engine's* master-clock work that
> already shipped in the RustyNES v1.0.0 core — distinct from the forward
> **RustyNES v2.0.0** timebase refactor (ADR 0002) in "The path to v2.0.0".

### Phase 1 — Foundation

**Goal:** Empty Cargo workspace builds cleanly with CI green; cartridge parser passes round-trip tests; CPU executes the nestest golden log without diverging.

**Exit criterion:** `cargo test --workspace` green; `nestest.nes` golden-log compare passes; iNES + NES 2.0 parser handles the test ROM corpus without errors.

**Estimated duration:** 4-6 weeks

[Phase 1 overview](archive/phase-1-foundation/overview.md)

Sprints:

- [Sprint 1 — Workspace + CI + lints](archive/phase-1-foundation/sprint-1-workspace.md)
- [Sprint 2 — Cartridge parser (iNES + NES 2.0)](archive/phase-1-foundation/sprint-2-cartridge.md)
- [Sprint 3 — CPU core: official opcodes](archive/phase-1-foundation/sprint-3-cpu-official.md)
- [Sprint 4 — CPU core: unofficial opcodes + nestest](archive/phase-1-foundation/sprint-4-cpu-unofficial.md)

---

### Phase 2 — Graphics + Timing

**Goal:** PPU renders correct pictures for NROM, MMC1, UxROM, AxROM, CNROM, GxROM titles; lockstep scheduler operational; blargg PPU test ROMs pass.

**Exit criterion:** `ppu_vbl_nmi/*`, `ppu_open_bus`, `sprite_overflow_tests/*`, `oam_read`, `oam_stress` all pass; visual diff against Mesen2 reference for a curated demo set.

**Estimated duration:** 6-8 weeks

[Phase 2 overview](archive/phase-2-graphics-timing/overview.md)

Sprints:

- [Sprint 1 — PPU bus, registers, memory map](archive/phase-2-graphics-timing/sprint-1-ppu-bus.md)
- [Sprint 2 — Background rendering + scrolling](archive/phase-2-graphics-timing/sprint-2-background.md)
- [Sprint 3 — Sprite evaluation + rendering + sprite-zero hit](archive/phase-2-graphics-timing/sprint-3-sprites.md)
- [Sprint 4 — Lockstep scheduler + DMA + simple mappers (NROM, UxROM, CNROM, AxROM, GxROM, MMC1)](archive/phase-2-graphics-timing/sprint-4-scheduler-mappers.md)

---

### Phase 3 — Audio + Polish

**Goal:** APU produces correct audio; lookup-table mixer and analog filter chain in place; band-limited synthesis emits at host sample rate; CPU illegal opcodes complete.

**Exit criterion:** `apu_test/*`, `apu_mixer/*`, `dmc_dma_during_read4/*`, `cpu_interrupts_v2/*` all pass.

**Estimated duration:** 4-6 weeks

[Phase 3 overview](archive/phase-3-audio-polish/overview.md)

Sprints:

- [Sprint 1 — APU channels (pulse 1, pulse 2, triangle, noise)](archive/phase-3-audio-polish/sprint-1-apu-channels.md)
- [Sprint 2 — DMC channel + DMC DMA + frame counter](archive/phase-3-audio-polish/sprint-2-dmc-frame.md)
- [Sprint 3 — Mixer + filters + band-limited synthesis](archive/phase-3-audio-polish/sprint-3-mixer.md)

---

### Phase 4 — Mapper Coverage

**Goal:** Top-25 mappers implemented; MMC3 IRQ accuracy validated; MMC5 (no audio); audio extension mappers (VRC6, Sunsoft 5B, Namco 163) functional.

**Exit criterion:** Per-mapper boot test passes for one ROM per supported mapper; `mmc3_test_2/*`, `mmc3_irq_tests/*`, `vrc24test`, holy_mapperel pass; AccuracyCoin pass rate ≥ 80%.

**Estimated duration:** 6-8 weeks

[Phase 4 overview](archive/phase-4-mapper-coverage/overview.md)

Sprints:

- [Sprint 1 — MMC3 (the defining mid-life mapper)](archive/phase-4-mapper-coverage/sprint-1-mmc3.md)
- [Sprint 2 — MMC2/MMC4 + Color Dreams + CPROM + BNROM/NINA + Camerica + VRC1](archive/phase-4-mapper-coverage/sprint-2-misc-mappers.md)
- [Sprint 3 — VRC2/4/6 + Sunsoft FME-7 + Namco 163](archive/phase-4-mapper-coverage/sprint-3-vrc-extended.md)
- [Sprint 4 — MMC5 (without audio extension)](archive/phase-4-mapper-coverage/sprint-4-mmc5.md)

---

### Phase 5 — Frontend + Tooling

**Goal:** `rustynes` binary playable end-to-end with save state + rewind + debugger overlays + NTSC filter; CI publishes signed binaries on tag.

**Exit criterion:** Binary builds and runs on Linux/macOS/Windows; passes manual smoke test of compatibility-difficulty corpus; release pipeline green.

**Estimated duration:** 4-6 weeks

[Phase 5 overview](archive/phase-5-frontend-tooling/overview.md)

Sprints:

- [Sprint 1 — winit + wgpu + cpal frontend (minimum viable player)](archive/phase-5-frontend-tooling/sprint-1-frontend-mvp.md)
- [Sprint 2 — Save state + rewind + input bindings](archive/phase-5-frontend-tooling/sprint-2-save-rewind.md)
- [Sprint 3 — Debugger overlays (egui) + NTSC filter + release pipeline](archive/phase-5-frontend-tooling/sprint-3-debugger-release.md)

---

---

### Phase 6 — v1.0.0 Closeout (SUPERSEDED — accuracy closed by the engine-lineage master-clock work)

> **Superseded.** The engine-lineage continued past this closeout plan: the
> master-clock refactor took AccuracyCoin to **100.00% (139/139)** and the C1
> IRQ-timing + sub-cycle residuals these sprints chased were closed (or
> documented-deferred) along the way. The sprint backlog below was **not**
> executed as written; it is retained as the historical gate plan. RustyNES
> ships at **v1.0.0** with the accuracy bar fully cleared.

**Original goal (historical):** close all open v1.0.0 gates and ship the v1.0.0
tag.

**Original exit criterion (historical):** `cargo test --features test-roms`
shows the C1 `cpu_interrupts_v2/{2,3,5}` + `mmc3_test_2/4-scanline_timing`
sub-test #3 flipped + AccuracyCoin ≥ 90% + multi-OS release-artifact smoke test
green + the 6 `#[ignore]`'d commercial ROMs investigated. (All resolved by the
engine-lineage work; AccuracyCoin is now 100%.)

[Phase 6 overview](archive/phase-6-v1-closeout/overview.md)
[Phase 6 v1.0.0-final sprint backlog](archive/phase-6-v1.0.0-final/overview.md)
— ordered six-sprint plan to close the AccuracyCoin 90% gate + the 4
C1 IRQ-timing residuals (Sprint 1: Implied-Dummy + DMC coordinated;
Sprint 2: APU put/get phase; Sprint 3: sprite-eval residuals;
Sprint 4: PPU misc residuals; Sprint 5: C1 axis attempt 17;
Sprint 6: SH* unstable stores).

Tickets (informal — formal sprint files when work begins). The `[~]` markers
below are **historical**: they record each ticket's state *at this superseded
phase*, not now — all were closed or documented-deferred by the engine-lineage
master-clock work (current AccuracyCoin **100.00%**). They are not live TODOs.

- [~] **T-60-001 — Coordinated CPU/Bus/PPU IRQ-sample-timing rework
  (Track C1). DEFERRED to v1.x.** 11 independent fix attempts rolled
  back across multiple sessions; no empirical breakthrough on the
  canonical CPU `T_last - 1` IRQ-sample-point axis. Residuals:
  `cpu_interrupts_v2/{2-nmi_and_brk, 3-nmi_and_irq, 5-branch_delays_irq}`
  - `mmc3_test_2/4-scanline_timing` sub-test #3. Infrastructure landed
  (ADR-0002 Decision section + per-CPU-cycle IRQ tracing fixture + 6
  golden baseline traces + M2-phase plumbing + Phase B4 reload-pending
  discriminator). Does not affect any real game; commercial game
  compatibility intact. Carries forward to v1.x roadmap.
- [~] **T-60-002 — Push AccuracyCoin pass rate from 69.78% to ≥ 90%.
  IN PROGRESS at 82.73%** (Cascade B closed 2026-05-19 in commit
  `9b0c81c` + Cascade A partial closure 2026-05-19 via OAMADDR reset
  during dots 257-320 in `f29f7ca` + session-6 `$2004` dots 1-64 `$FF`
  in `6c2664e` + session-7 OAMADDR-walks-during-eval + $4-aligned
  `$2004` write in `c230489` + session-7 RMW ABS,X/Y unfixed-address
  dummy read in `32d5b18` + **session-8 BG-pipeline cycle-9 reload +
  post-emit shift in `086ce4d` (architectural closure of Cascade A's
  `VerifySpriteZeroHits` step-2 geometric puzzle per
  `docs/audit/cascade-a-investigation-2026-05-19.md`)**; trajectory
  `64.03% → 67.63% → 69.06% → 69.78% → 76.98% → 78.42% → 79.14% →
  79.86% → 82.73%`, exceeds CI floor of 0.60 by 22.7pp and
  **CLEARED the v0.9.x 80% target by 2.7pp**). **Cascade B
  (DMC DMA halt-cycle precision) CLOSED** — all 8 tests in "APU
  Registers and DMA tests" flipped + 3 net side-benefit flips
  elsewhere; +11 tests. **Cascade A (Sprite Zero Hit BG-pipeline
  geometry) PARTIALLY CLOSED** — the load-bearing architectural
  axis (BG shift-register cycle-9 reload + post-emit shift per
  Mesen2 + nesdev wiki) landed in session 8, flipping 4 tests
  (Sprite 0 Hit behavior, Sprite overflow behavior, Suddenly
  Resize Sprite, $2007 read w/ rendering). The remaining 24
  failing tests cluster as documented in
  `docs/audit/accuracycoin-readme-analysis-2026-05-17.md`'s
  2026-05-19 addendum +`docs/audit/cascade-a-investigation-2026-05-19.md`'s
  RESOLUTION section:
  - **Cascade A residuals — 10 tests (post-BG-pipeline-fix):** 4
    sprite-eval ($2002 flag timing, Arbitrary Sprite zero, Misaligned
    OAM behavior, OAM Corruption) + 6 PPU misc (Stale BG/Sprite
    Shift Regs, BG Serial In, Sprites On Scanline 0, $2004/$2007
    Stress Tests). Cluster gated on stale-shift-register modeling +
    post-B8 sprite-FSM interactions + $2002 sub-cycle flag timing.
    The session-8 BG-pipeline fix closed the geometric root cause
    (`VerifySpriteZeroHits` step-2) but left these subtler
    cycle-precision residuals for future sessions.
  - **C1 IRQ-timing axis — 5 tests (4 × `cpu_interrupts_v2/{2..5}` +
    `mmc3_test_2/4` sub-test #3) — DEFERRED, see T-60-001.**
  - **Internal-bus model — ~5 tests** (`CPU Behavior :: Open Bus
    [error 9]`, 5 × SH*opcodes `[error 7]`, `CPU Behavior 2 ::
    Implied Dummy Reads [error 2]`). Requires internal-vs-external
    bus model rework that previously regressed Internal Data Bus
    Test 2. The SH* tests are "Coupled to Cascade B" per audit but
    they did NOT flip when Cascade B landed — confirming SH*
    address corruption needs an explicit RDY-low-2-cycles rule
    rather than just DMC DMA halt modeling.
  - **APU residuals — 5 tests** (Frame Counter IRQ, DMC Channel,
    APU Register Activation, Controller Strobing/Clocking). Each
    is a distinct $4015 RMW / put-vs-get-cycle bracket; bundled
    with the internal-bus-model rework above.
  - **PPU residuals — 2 tests** (Rendering Flag Behavior,
    `$2007` read w/ rendering). Distinct from Cascade A.

  **Realistic v1.0.0 trajectory**: if the remaining Cascade A
  geometric residual (VerifySpriteZeroHits step-2; characterisation
  reproducer at `crates/rustynes-ppu/src/ppu.rs` landed in `b629ace`) closes
  without regressing baselines, pass rate would advance
  `79.86% → ~88%`. The v1.0.0 90% gate remains contingent on Cascade A
  full closure + C1 IRQ-timing axis. T-60-002 carries forward to v1.x
  roadmap with the 79.86% baseline.
- [x] **T-60-003a — long-intro budget extensions (CLOSED, 2026-05-17)**:
  Mr. Gimmick + Tiny Toon Adventures 2 flipped from `#[ignore]`'d to
  passing via the `LONG_INTRO_START_3600` input script (idle 3600 →
  START tap → free-run 240, captures at f3661 / f3901). Commit `7fa2c90`.
  Ignored count: `6 → 4`.
- [x] **T-60-003b/c — CLOSED (2026-05-17)**: all 4 remaining stuck
  ROMs flipped via 2 architectural mapper fixes. Root cause: VRC2 /
  VRC4 / VRC6 / MMC4 mapper impls were missing the `$6000-$7FFF`
  WRAM read/write paths. Reads returned 0; writes silently dropped.
  Konami's save-bearing titles stalled in save-validation. Fixes:
  - commit `895e426`: VRC2/VRC4/VRC6 8 KiB `prg_ram` field added +
    read/write paths in `crates/rustynes-mappers/src/m022_vrc2.rs` +
    `m021_vrc4.rs` +
    `m024_vrc6.rs`. Flipped Esper Dream 2, Mouryou Senki Madara,
    Ganbare Goemon 2.
  - commit `42f31ff`: MMC4 same pattern in
    `crates/rustynes-mappers/src/m010_mmc4.rs`. Flipped Fire Emblem Gaiden.

  **T-60-003 is now FULLY CLOSED — all 6 originally-stuck commercial
  ROMs strict-passing. Commercial-roms count: 60 strict + 0 ignored.**
- [ ] T-60-004 — Multi-OS release-artifact smoke test (T-51-009 carried
  forward from Phase 5 Sprint 1). The `v1.0.0-rc1` tag triggers the
  GitHub Actions release workflow which produces Linux/macOS/Windows
  artifacts. User to smoke-test each on a representative ROM (e.g.,
  nestest.nes) before promoting to `v1.0.0`. PENDING USER VERIFICATION.
- [~] **T-60-005 — `v1.0.0` tag + release notes. SUPERSEDED by
  `v1.0.0-rc2`** (2026-05-22). The rc2 tag captures the
  post-Mesen2-alignment release-candidate state with the four C1
  IRQ-timing residuals + the ~20 non-C1 AccuracyCoin residuals
  explicitly carried forward into the
  `to-dos/phase-6-v1.0.0-final/` sprint backlog. The final `v1.0.0`
  tag is gated on AccuracyCoin ≥ 90% + T-60-001 closure (4 C1
  residuals flipped). Sprint 1 of the v1.0.0-final backlog targets
  the Implied-Dummy + DMC DMA coordinated fix that Session-19 surfaced
  as the highest-leverage entry point. Prior rc1 tag remains as the
  pre-Mesen2-alignment baseline.

---

### Phase 7 — Nesdev Accuracy Hardening (COMPLETE — v1.5.0, 2026-05-24)

**Outcome:** all 4 sprints landed; +25 strict tests, AccuracyCoin held at
90.65% (additive only; the master-clock-axis residuals are explicitly deferred
to v2.0). See `docs/audit/phase-7-assessment-2026-05-24.md` + the per-sprint
audit docs (`docs/audit/phase-7-sprint-{2,3,4}-*.md`).

**Goal:** close the hardware-accuracy and documentation gaps identified by
`ref-docs/nesdev-wiki-technical-report.md` and
`docs/nesdev-hardware-emulation-checklist.md`.

**Exit criterion:** all stock NES/Famicom behaviors in the Nesdev-derived
checklist are implemented, explicitly out of scope, or guarded by tests; missing
Nesdev-indexed test categories are vendored or replaced with licensed fixtures;
PAL/Dendy and remaining AccuracyCoin residuals have automated coverage; platform
expansion scope is documented.

[Phase 7 overview](archive/phase-7-nesdev-accuracy-hardening/overview.md)

Sprints:

- [Sprint 1 — Source and test corpus closure](archive/phase-7-nesdev-accuracy-hardening/sprint-1-source-test-corpus.md)
- [Sprint 2 — CPU, DMA, and internal bus closure](archive/phase-7-nesdev-accuracy-hardening/sprint-2-cpu-dma-internal-bus.md)
- [Sprint 3 — PPU residuals and region variants](archive/phase-7-nesdev-accuracy-hardening/sprint-3-ppu-region-variants.md)
- [Sprint 4 — Mapper, expansion audio, and platform variants](archive/phase-7-nesdev-accuracy-hardening/sprint-4-mappers-expansion-platforms.md)

### Phase 8 — v1.2.0 DMC DMA Scheduler (COMPLETE; broader accuracy residuals deferred)

**Scope reconciliation:** the original v2.0.0 plan framed v1.2.0 as a broad
"accuracy residuals" milestone (sprite-eval + PPU-misc + APU edge cases +
6 ignored commercial ROMs → AccuracyCoin ~97%). What **actually shipped** as
v1.2.0 was a narrower, focused slice: the **DMC DMA get/put scheduler**
landed behind a default-off cargo feature via the parallel-implementation
pattern (ADR 0007). The broader accuracy residuals were **not** done and are
**deferred to v1.6 / v2.0** (several fall out of the v2.0 master-clock
refactor for free); AccuracyCoin remains **90.65%**, not the 97% the original
plan targeted for v1.2.0.

**Exit criterion (MET, as shipped):** v1.2.0 tag landed with
`dmc-get-put-scheduler` parallel-implementation in place (default-off),
equivalence harness shipped, AccuracyCoin DMA cluster matching v1.1.0
baseline at 6/10 under the flag (the remaining 4 — `DMA + $4015 Read`,
`DMC DMA + OAM DMA`, `Explicit/Implicit DMA Abort` — deferred to v2.0
absorption; ADR 0007 option c). Default build bit-identical to v1.1.0; no
regression to the 60-ROM oracle, sacred trio, or B4 invariant.

[Phase 8 overview](archive/phase-8-v1.2.0-accuracy-residuals/overview.md)

Sprints:

- [Sprint 3 — DMC get/put scheduler parallel implementation](archive/phase-8-v1.2.0-accuracy-residuals/sprint-3-dmc-get-put-scheduler.md)
  — Sprint 3.1-3.5 + iter 3 (DMC abort path port) all LANDED. ADR 0007 written.
  v1.2.0 tag landed 2026-05-24.

> **Deferred to v1.6 / v2.0** (tracked here so it isn't lost): (a) DMC get/put
> completion 6/10 → 10/10 + default-on promotion (ADR 0007); (b) the broader
> AccuracyCoin residuals — sprite-eval ($2002 flag timing, Arbitrary Sprite
> zero, Misaligned OAM, OAM Corruption), PPU-misc (Stale BG/Sprite shift regs,
> BG Serial In, Sprites On Scanline 0, $2004/$2007 Stress), APU edge cases
> (Frame Counter IRQ #7, DMC, Reg Activation, Controller Strobing), and the
> 6 ignored commercial ROMs (mapper-026 VRC6b pair shares one bug). Many are
> on the C1 IRQ-sample-point axis and close with the v2.0 master-clock refactor.
> See `docs/STATUS.md` version policy for the full residual list.

### Phase 9 — v1.3.0 WebAssembly Target + v1.3.1/.2/.3 patches (COMPLETE)

**Goal:** Ship a `wasm32-unknown-unknown` build of the frontend that runs in
the browser, per the v2.0.0 release plan. No API break (the chip stack is
already `no_std + alloc`).

**Exit criterion (MET):** v1.3.0 tag landed; the frontend builds for wasm32
in two flavours (`wasm-winit` default + `wasm-canvas` embed); a GitHub Pages
demo is live at `https://doublegate.github.io/RustyNES/`; CI gates a
wasm32 clippy build + a 5 MiB compressed size budget. Workspace tests
preserved (599+6 ignored); AccuracyCoin 90.65%, commercial oracle 60/60,
sacred trio + B4 invariant — all preserved bit-identically.

Sprints (all LANDED): 1.1 scaffolding → 1.2 entry point + browser host →
1.3 canvas-2D MVP → 1.4a audio + save state → 1.4b winit/wgpu/egui
unification → 1.4c audio on the unified path → 2 GitHub Pages deploy + CI
wasm32 gate + size budget. See `docs/audit/v1.3-sprint-*.md`.

**Follow-on patches (COMPLETE):** v1.3.1 (left-edge BG attribute-shifter
palette fix + native present-mode/sleep-spin stutter fix + legacy
`config.toml` migration), v1.3.2 (legacy keycode-name aliases fixing
post-migration dead input + first wasm rAF pacing attempt), v1.3.3 (wasm
`ControlFlow::Wait` + unconditional rAF heartbeat fixing the Pages
stutter/freeze regression + WebGL2 UNORM palette fix + native chunked-sleep
pacing). All frontend-only; native pixel-identical; 616 strict + 6 ignored;
AccuracyCoin 90.65% preserved. See `docs/audit/v1.3.x-*.md`.

### Phase 10 — v1.4.0 TAS Movie Recording/Playback (COMPLETE)

**Goal:** Frame-perfect input recording + playback with save-state branching,
per the v2.0.0 release plan. Exposes the already-met determinism contract
(same seed + ROM + input ⇒ bit-identical framebuffer + audio). No API break.

**Exit criterion (MET):** byte-identical record → replay (framebuffer +
audio FNV-1a + cycle count) proven by integration tests on a committed CC0
ROM; save-state-branch replays deterministically; record/play/branch UI
wired (`F6`/`F7`/`F8`); the `.rnm` movie format is versioned for
forward-compat (ADR 0008, layered on ADR 0003). 636 strict + 8 ignored;
oracle 60/60; AccuracyCoin 90.65%; B4 + sacred trio preserved.

Sprints (LANDED): **4.1** — core movie infra in `crates/rustynes-core/src/movie.rs`
(`MovieRecorder`/`MoviePlayer`, `.rnm` serialize/deserialize, the additive
read-only `Nes::buttons` hook; `run_frame` untouched), ADR 0008, +13 tests.
**4.2** — frontend `crates/rustynes-frontend/src/movie_ui.rs` (record/play/branch
hotkeys, `MovieUi` state machine in the frame loop, native `rfd` `.rnm`
save/load, read-only egui REC/PLAY overlay), +7 tests. Clean-room from
Mesen2 `Core/Shared/Movies/` (structural, GPL-3.0) + FCEUX `.fm2` + the
local TetaNES clone (upstream TetaNES) + nesdev TAS. wasm `.rnm` file I/O
deferred to a v1.4.x follow-up (UI compiles + no-ops on wasm). See
`docs/adr/0008-tas-movie-format.md`.

### Release engineering (v1.x)

- [x] **CI: `macos-15-intel` runner sunset — August 2027.** *(OBSOLETE, closed
  at v3.1.0, records item DOC-05 / CI-05: nothing uses the label. The
  `x86_64-apple-darwin` release target was dropped in v1.6.0 (ADR 0009; the
  note at `.github/workflows/release.yml:72`), and v3.0.1 moved the remaining
  macOS jobs to `macos-15`. The entry is kept as written below.)* GitHub will
  decommission the `macos-15-intel` label after that date (per
  `actions/runner-images#13045`). Plan: migrate to `cargo-zigbuild`
  cross-compile from Linux, or drop `x86_64-apple-darwin` from the
  release binary matrix. Non-blocking forward reminder. The Session-22
  `macos-13` → `macos-15-intel` migration (commit `a9333ba`,
  `.github/workflows/release.yml` +
  `docs/audit/ci-release-workflow-macos-x86_64-2026-05-22.md`) resolved
  the prior deprecation; this entry tracks the next deadline.

---

## Cross-phase dependencies

- Phase 2 Sprint 4 depends on Phase 1 complete (CPU core).
- Phase 3 depends on Phase 1 (CPU) and Phase 2 Sprint 4 (scheduler) complete; Sprint 2 of Phase 3 depends on Phase 2 Sprint 4 (DMA).
- Phase 4 depends on Phase 2 (PPU) for mapper-PPU integration; Phase 3 (APU) for audio-extension mappers.
- Phase 5 depends on all previous phases.
- Phase 7 depends on the Phase 6 closeout decision for which v1.0 residuals
  carry forward. It also depends on the Nesdev checklist staying current with
  upstream source pages and local `docs/STATUS.md` pass counts.

## Deferred — MiSTer framework surface this core does not use (opened v2.6.12)

The v2.6.12 audit of `rtl/emu.sv`'s `hps_io` tie-offs asked, of each one,
whether it was a feature a NES core should offer. Nine were. They are filed
here with IDs so the tie-offs read as decisions rather than omissions.

**The result of annotating them is itself the finding: every one is blocked,
and not one of them is blocked on effort.** Four are deferred past v3.0.0 by the
approved plan; three cannot be *verified* by anything in this repository because
every route to them runs through `hps_io`, which needs the HPS; and two wait on
a subsystem that does not exist yet.

**Amended at v2.6.13, and the amendment is a retraction.** "Blocked" was too
strong for two of them, and the research that showed it is
`ref-docs/2026-09-02-mister-sdram-hardware-reference.md`:

- **`T-MISTER-SAVE`'s blocker was wrong.** Its implementation is unblocked; only
  its verification is rung 6, which is what the ticket said before v2.6.12
  "corrected" it. Scheduled for v2.6.13.
- **`T-MISTER-SDRAM-SZ` is scheduled too**, behind the SDRAM controller that
  v2.6.13 builds -- and its semantics turn out to be a validity bit rather than
  a size, which is a different and better-defined ticket than it looked.

The rest stand. So the list is still largely the rung-6 agenda, but "close these
tickets" no longer resolves *entirely* to "attach a board".

A caution recorded with them: these were originally filed under the heading
below, which says they are cases where the DUT is *more accurate than the
oracle*. None of them is. That was a filing error in the same session that
minted them, and it is corrected rather than quietly moved, because a ticket
under a wrong heading is read by its heading.

### T-MISTER-SAVE — battery-backed save RAM is not persisted

**DONE v2.6.21, in simulation**: battery saves go to `<rom>.sav` over the SD block interface, not over the upload path discussed below, and v3.7.x to v3.8.2 fixed what later reviews found in them. No board has written one. The history below is kept as it was.

**Owner-facing summary.** `rtl/cart/cart.sv` has 8 KiB of PRG-RAM and the MiSTer
core does nothing to persist it. Every MMC1 or MMC3 game with a battery —
*Zelda*, *Final Fantasy*, *Kirby's Adventure*, *Crystalis* — writes saves there
and **loses them at power-off**. This is the only item in the group with a
user-visible cost, and it is the highest-value one.

**Mechanism.** MiSTer offers two routes, both via `hps_io`
([framework docs](https://mister-devel.github.io/MkDocs_MiSTer/developer/hps_io/)):
the `sd_*` block interface with `img_mounted` / `img_size`, or the simpler
`ioctl_upload_req` / `ioctl_din` NVRAM path. Both ports are tied off in
`rtl/emu.sv` today, with a comment naming this ticket.

**Acceptance.** A battery game's SRAM survives a power cycle on hardware.

**MEASURED at v2.6.15 — can a gate reach `hps_io` at all?** v2.6.12 attempted
this ticket and refuted its own attempt on the grounds that "every save route
terminates in `hps_io`, which no gate here instantiates". That is a claim about
whether it CAN be instantiated, and it had not been tested. It now has:

```console
$ verilator --lint-only -Isys --top-module hps_io -GCONF_STR=1 sys/hps_io.sv
%Error-PROCASSWIRE: sys/hps_io.sv:299:14: Procedural assignment to wire ...
   ... 11 errors, chiefly PROCASSWIRE at one line, plus 71 warnings
```

So it is **close, and not free**. Without a `CONF_STR` value it stops at one
error — that parameter has no default — and with one supplied it reaches
elaboration and produces eleven, nearly all `PROCASSWIRE` from a single line
assigning four `wire`s procedurally. Verilator treats that as an error where
Quartus does not.

That makes the choice a real one rather than a guess, which is the point of
measuring it:

- **Instantiate the real `hps_io`** — needs `-Wno-PROCASSWIRE` and a handful of
  siblings. Suppressing errors in vendored framework code to build a testbench
  is a decision, not a flag: it weakens the lint gate for every file compiled in
  that invocation, and `sys/` is the one tree this project may not fix at
  source.
- **Model the protocol instead** — a stimulus model of `sd_*` and
  `ioctl_upload_req`/`ioctl_din` written from the framework's port
  documentation. Narrower, no suppression, and it tests the CORE's side of the
  contract, which is the side that can be wrong here. Against it: a model of an
  interface can agree with the core about a protocol they both misread, which is
  the "agreement about an unasked question" failure this project has hit before.

**Recommended: the model, with the real module as a later cross-check** — the
same shape as `tb/sdram_model.sv`, which is a behavioural part written from a
datasheet and states in `docs/sdram.md` exactly what it cannot see. One enabler
serves three tickets: this one, `T-MISTER-SAVESTATE`, and `T-MISTER-CHEATS`
through `ioctl` index routing.

**RETRACTED at v2.6.13 — the blocker below was WRONG, and the ticket's original
text was right.** v2.6.12 recorded this as blocked because "there is no
OSD-close signal to flush on". The MiSTer developer documentation states the
contract in one line and it needs no such signal:

> `ioctl_upload_req` -- set to 1 to ask the HPS to initiate an NVRAM save, for
> autosave, **HPS only reads this when the OSD is open**

The core raises the request and the HPS collects it while the OSD is open. The
same page puts this project's case explicitly on that path -- *"Use ioctl upload
for: smaller NVRAM/save files"* -- with the `sd_*` block interface reserved for
virtual hard drives; the declaration is the `F` option's `S` modifier
(`F[S][#],{Ext}...`, "core supports save files"). Both routes are present in our
vendored `hps_io.sv`.

**So the implementation is unblocked and only the verification is rung 6** --
which is what this ticket said before v2.6.12 "corrected" it. The error is
recorded rather than erased because it shipped in a release: reasoning from the
absence of a signal in the framework SOURCE to "the mechanism cannot work"
skipped reading the PROTOCOL that uses it, and one page of vendor documentation
settled what a session of source-reading had concluded backwards. Scheduled for
**v2.6.13**. Full account: `ref-docs/2026-09-02-mister-sdram-hardware-reference.md`.

The superseded reasoning, kept so the retraction has a subject:

- ~~**There is no OSD-close signal to flush on.** This `sys/` vintage exposes no
  `OSD_STATUS` output, and MiSTer's convention is to write the save when the
  user leaves the OSD. The nearest available signal, `buttons`, is already the
  reset button at `rtl/emu.sv`'s reset expression -- so the obvious trigger is
  both wrong and, being a plausible-looking wrong, exactly the kind that
  ships.~~ **Refuted: no core-side trigger is required at all.**
- ~~**The NVRAM route is not self-contained.**~~ `hps_io.sv:152` does say
  `ioctl_upload_req // request to save (must be supported on HPS side for
  specific core)`, and that quote is accurate -- but the support it refers to
  **is** the standard autosave mechanism above, reached by declaring the save
  file with the `F` option's `S` modifier. Read as a blocker, it was read
  wrongly.
- **Neither route is reachable by any gate here.** `sd_*` and `ioctl_*` both
  terminate in `hps_io`, which the co-simulation testbench does not instantiate
  and cannot drive. **This one still stands**, and it is the whole of what
  remains: the *verification* is rung 6.

What that leaves is an ordinary rung-6-pending feature rather than a blocked
one, and this project ships those -- the entire bitstream is rung-6-pending. The
half that CAN be gated here is the cartridge's own save port: request raised,
`ioctl_din` presenting the byte at `ioctl_addr`, the save-index download
restoring it, and PRG-RAM round-tripping byte-identically. The `hps_io` half is
disclosed as unverified, the same way every other downstream-of-the-gates
property in this programme is.

**Scheduled for v2.6.13** (`to-dos/archive/plans/v2.x/v2.6.13-plan.md`, item E). Hardware
acceptance -- a save surviving a power cycle -- still needs a board.

### T-MISTER-4PLAYER — Four Score / four controllers

**DONE v3.2.0, in simulation**, gated against an oracle golden recorded with the adapter. The history below is kept as it was.

`joystick_2` and `joystick_3` are unconnected. A real NES accessory
(*Bomberman II*, *Gauntlet II*, *Super Off Road*). Needs the Four Score's serial
protocol in `controller.sv`, which currently models two ports.

**BLOCKED — deferred by the approved plan**, which names "Four Score" in its
*explicitly out of scope until after v3.0.0* list. The oracle models it
(`bus_snapshot.rs` carries `four_score`, its per-port index and signature), so
a gate is buildable -- but it also needs an exporter stimulus flag and a ROM
that reads four ports, neither of which exists. **Unblocks after v3.0.0.**

### T-MISTER-PADDLE — the Arkanoid Vaus controller

**DONE v3.2.0, in simulation**, gated the same way. The history below is kept as it was.

`paddle_0` / `spinner_0`. A real NES peripheral — and *Arkanoid* is one of the
six titles in the v2.6.11 montage, so the core renders a game it cannot yet be
played with properly.

**BLOCKED — same class as T-MISTER-4PLAYER**: a peripheral input device, and
the plan defers that class past v3.0.0. **Unblocks after v3.0.0.**

### T-MISTER-ZAPPER — the light gun

**DONE v3.4.0, in simulation** (Phase F3a row 9): the Zapper on port 2, aimed with the mouse, gated against oracle goldens from `nes_golden_export --zapper` on and off the die. The feel is checked on the board at the hardware release (D29). The history below is kept as it was.

The ORACLE already implements it (`Nes::set_zapper`, with the beam-relative
light model added at v2.2.3), so this is a wiring question on the DUT side
rather than a modelling one.

**BLOCKED — deferred by the approved plan**, which names "Zapper" in its
*explicitly out of scope until after v3.0.0* list. Note that "the oracle already models
it" makes this *cheaper*, not *unblocked* -- a gate still needs a stimulus the
exporter cannot currently produce. **Unblocks after v3.0.0.**

### T-MISTER-SAVESTATE — the framework has save states and this core has none

**DONE v3.4.0, in simulation** (FB-4): four DDR3 slots and rewind, every console register in a scan chain and every memory on a byte port, held to the oracle's golden by `ss-roundtrip-gate` on both builds, with `state-coverage-gate` over all RTL. The framework's HPS side is modelled from its documentation and has not run on a board. The history below is kept as it was.

**Opened v2.6.13 by the framework audit.** MiSTer defines a save-state contract:
a core declares `SS{base addr}:{savestate size}` in its CONF_STR, the framework
reserves four slots in **DDR3**, and each slot opens with a 64-bit control word
whose low half is a change detector and whose high half is the size in 32-bit
words. The documentation notes saves "are performed rather quickly after the
write occurs, and **do not require opening of the OSD**".

**This is the largest capability gap between the oracle and the DUT.** RustyNES
the emulator has had save states since v1.0 -- `Nes::snapshot`, the `.rns`
format, a versioned per-chip schema and a standing schema audit -- and the
MiSTer core has nothing. The oracle even knows how to serialise every chip, so
the *content* of a save state is a solved problem here; only the transport is not.

**BLOCKED on DDR3, which this core declines.** All ten `DDRAM_*` ports are tied
off and three sit in `unused_misc`. That is the dependency, and it is also the
scheduling constraint: **v2.6.13 brings up SDRAM, and bringing up DDR3 in the
same release would make any timing regression impossible to attribute.**

**Unblocks after v2.6.13.** Wants its own release.

### T-MISTER-CHEATS — no cheat menu

**DONE v3.2.0, in simulation**: Game Genie codes, by the oracle-gated rung this ticket asks for. The history below is kept as it was.

**Opened v2.6.13.** The CONF_STR offers `C[,{Text}]`, "enables a cheat menu
entry". RustyNES ships a full Game Genie implementation plus a header-robust
code database; the DUT has neither.

Worth noting for whoever takes it: because the oracle already decodes Game Genie
codes, this is a good candidate for an **oracle-gated** rung -- apply a code on
both sides and compare the bus, exactly as every other rung works -- rather than
a feature verified by playing a game.

**Unblocks:** any time. Not blocked on hardware.

**CONSIDERED AND DEFERRED AT v2.6.20, with a reason that is new.** The ticket
is right that this wants an oracle-gated rung -- apply a code on both sides and
compare the bus -- and a rung is new RTL, a new golden, and mutation coverage:
a release's subject, not an addition to one. v2.6.20's subject was the DUT
absorbing v2.6.17 and v2.6.18, and a half-built rung is worse than none,
because a gate that exists reads as coverage.

### T-MISTER-OSD — five status bits of a hundred and twenty-eight

**DONE, in simulation**: aspect ratio, integer scaling through `video_freak`, crop and palettes in v2.9.8, the custom palette and more sprites per line in v3.2.0, the region in v3.6.0, the Vs. page and the band-limited sound in v3.8.0. Nobody has seen the menu on a board. The history below is kept as it was.

**Opened v2.6.13.** This core uses `status[0]`, `status[2:1]` and `status[4:3]`
and nothing else, so **123 bits of user-facing options are unoffered**: region,
overscan, palette selection, per-mapper toggles, audio mixing. Alongside that,
`sys/video_freak.sv` is not instantiated (which is why only two of the four
aspect-ratio entries exist -- our own CONF_STR comment says so), `video_freezer`
is not either, and the OSD is flat because `P` sub-pages are unused.

Filed as ONE ticket rather than five because they are one piece of work. An
options surface added a bit at a time produces a menu nobody designed, and the
`P` pages only matter once there is enough to page.

**Unblocks:** any time. `AUDIO_MIX`, `LED_DISK` and `jn` are split out of it and
land in v2.6.13, being one line each.

**CONSIDERED AND DEFERRED AT v2.6.20, AND THE SIZING RULE THAT CAME OUT OF IT
IS THE USEFUL PART.** Two things make this expensive at the END of a release
and cheap at the start, and only one of them was known before:

1. **Nothing in this repository can verify an options surface.** It sits below
   every gate's compare surface by construction -- the PPU gate compares the
   pre-palette index, so aspect ratio, scaling and the OSD are all downstream
   of it -- and rung 6 has no board. Shipping it means shipping behaviour no
   gate here can see, on a release whose whole character is measured rather
   than asserted.

2. **AN RTL CHANGE RE-OPENS THE SEED SWEEP, AND v2.6.20 MEASURED WHAT THAT IS
   WORTH.** `RustyNES.qsf` requires that every published seed table describe
   ONE RTL, so instantiating `video_freak` supersedes the table and costs five
   full compiles plus a shipping compile. That used to read as bookkeeping. It
   is not: v2.6.20's re-sweep moved every row and changed which seed is picked
   (3 -> 1), and the first attempt at it had to be discarded entirely because it
   recompiled in place and measured each seed against the previous one's
   leftover placement database. A late RTL addition therefore does not merely
   cost six compiles -- it costs five CLEAN ones, and it can invalidate the pin
   the release already chose.

**So options-surface work belongs at the START of a release, before the sweep,
not appended after timing has closed.** That is a scheduling fact rather than a
judgement about the ticket, and it applies to any late RTL addition.

### T-MISTER-SDRAM-SZ — report SDRAM presence and size

`sdram_sz[1:0]` reports none / 32 / 64 / 128 MB. **Needed the moment the SDRAM
controller lands**, which is the next major item: a core that assumes the
DE10-Nano's add-on is present on a board without it should say so rather than
misbehave.

**LANDED v2.6.13** (`rtl/sdram_presence.sv`). The controller exists, so the
declaration has something behind it -- and the ticket turned out to be about
**bit 15**, not about `[1:0]`. The word powers up as `0x0000`, so "the HPS has
not answered yet" and "there is no board" are the same two bits; a core that
reads only the size announces an absent add-on on a machine that has one, every
time, until the HPS replies. `absent` is therefore deliberately not `!present`:
both are false while the answer is unknown, and the arbiter's `ready` is gated
on `usable`, so no access is granted against memory nothing has confirmed
exists. The gate is exhaustive over all 65,536 values against an independent
model, and six mutations are caught, including the ticket's own defect.

### T-MISTER-DIRECTVIDEO — analog I/O board output

`direct_video` is asserted when HDMI is wired as VGA. Users running MiSTer on a
CRT through the analog board are a large fraction of the audience.

**BLOCKED — rung 6.** The RTL is one assignment; the acceptance is a picture on
a CRT through the analog I/O board, which no gate here can produce. Landing the
assignment without it would repeat v2.6.6's `VGA_SL` defect, where two OSD
options did nothing because the signal they fed was tied to zero and nothing
looked. **Unblocks on hardware plus an analog I/O board.**

### T-MISTER-KEYBOARD / T-MISTER-MENUMASK / T-MISTER-VMODE

**All three are DONE, in simulation**: MENUMASK in v2.6.13, KEYBOARD in v3.5.0 (FB-11), VMODE with PAL and Dendy in v3.6.0 (FB-7). The history below is kept as it was.

The Famicom Family BASIC keyboard (`ps2_key`, niche); conditional OSD entries
(`status_menumask`, polish); and a runtime NTSC/PAL switch (`new_vmode`, which
needs PAL timing to exist first).

**MENUMASK LANDED v2.6.13** (`rtl/osd_menumask.sv`): the Reset entry is greyed
out whenever the console is already held in reset -- no cartridge, or a mapper
this core cannot decode -- because a menu entry that does nothing when selected
reads as a working feature. Gated on the computed VALUE against the `CONF_STR`
`D0` polarity, which needs no display; only the appearance still needs eyes.

**The other two stay blocked.** KEYBOARD is a peripheral input device,
the class the plan defers past v3.0.0. VMODE needs PAL timing, which this core does
not implement at all; a switch between one mode and a mode that does not exist
is not a partial feature.

**MENUMASK is no longer rung 6, and the reason it was filed there is worth
keeping.** It was recorded as "OSD behaviour, verifiable only by looking at an
OSD", which conflated two different things. `status_menumask` is a **value this
core computes** -- `mapper_ok` already exists and is exactly the condition a mask
would encode -- and a gate can assert the computed value with no display
anywhere. Only whether the greyed-out entry LOOKS right needs eyes, and that is
a much smaller claim than "the feature is unverifiable". **Scheduled for
v2.6.13** (plan item F). The general lesson: "verified by looking at it" is
often true of the *presentation* and false of the *computation*, and filing the
whole ticket under the former is how something cheap gets deferred for releases.

**None of these landed in v2.6.12**, and after annotation that is a measurement
rather than a scoping choice: 4 are deferred past v3.0.0 by the approved plan, 3
are unverifiable without a board, and 2 wait on unwritten subsystems.

**Amended at v2.6.13.** The framework audit added three more tickets
(`T-MISTER-SAVESTATE`, `T-MISTER-CHEATS`, `T-MISTER-OSD`) and moved three of the
original nine off the blocked list: **SAVE** (blocker refuted), **SDRAM-SZ**
(behind the controller v2.6.13 builds) and **MENUMASK** (promoted -- the mask is
a computed value, not a picture). So of twelve tickets, **three are scheduled for
v2.6.13, two are unblocked and unscheduled, and seven remain blocked** on the
post-v3.0.0 line, on hardware, or on DDR3. They are named
with IDs so the tie-offs in `emu.sv` read as decisions rather than omissions.
The full table, including what is genuinely *not applicable* to a NES, is in
`RustyNES_MiSTer/docs/rung6-integration.md`.

## Deferred — oracle accuracy items the co-simulation found (opened v2.6.9)

The MiSTer co-simulation is a two-way instrument. These are cases where the
**DUT is measurably more accurate than RustyNES itself**, which ADR 0037
anticipated in writing ("the oracle can be wrong") and which the ladder is
supposed to surface rather than absorb.

### T-ORACLE-001 — MMC3 IRQ timing (FIXED v2.9.9 to sub-test 9; mechanism RETRACTED v2.6.15)

**v2.9.9: fixed as far as sub-test 9.** The late IRQ was the oracle's `$C001`
reload discriminator, not the sample point: the page's reload rule plus the IRQ
output deferred to the next per-cycle hook (a rise caught up after the CPU's
access is seen a cycle later, one before it in its own cycle) moves both
`4-scanline_timing` ROMs from sub-test 3 to sub-test 9 and makes
`mmc3_test/5-MMC3` pass, with AccuracyCoin and nestest unchanged. ADR 0002's
2026-10-03 update has the sweep and the trace evidence, and its 2026-10-05
correction the deferral's exact shape. The sibling gate `mapper4mmc3irq065` can now be
registered at the next pin move. Sub-test 9 (`$2000=$10`) stayed open at
v2.9.9; it and sub-test 12 close for v3.0.0 under T-MMC3-BG-A12, below.

**v2.9.5 "Caliper" measurement, added above the older text.** Two candidate
causes are now ruled out on this core, and the residual stands:

- **The A12 rise is at dot 260**, the dot the NESdev MMC3 page names ("the IRQ
  counter should decrement on PPU cycle 260"). `ppu.rs` emits slot 0's sprite
  pattern fetch, and with it the rise, at `dot == 260`. The fetch placement is
  not what makes the IRQ late.
- **The M2-edge low-time filter is refuted.** The smallest low time at an
  IRQ-clocking rise on this ROM is 91 CPU cycles, and filter thresholds 2-4 give
  identical results (ADR 0002, v2.9.5 update).

What is left is the sample-point axis that ADR 0002 already searched, and v2.9.5
does not reopen it. The sibling gate `mapper4mmc3irq065` stays unregistered until
the oracle moves.

**Owner-facing summary, rewritten v2.6.15.** RustyNES fails
`mmc3_test_2/4-scanline_timing` at sub-test **3**; the MiSTer co-simulation DUT
fails at sub-test **12**. On this ROM the DUT is the more accurate of the two,
and that part stands.

**The mechanism is NOT known, and the fix is NOT known.** This summary used to
say both were. The pre-render A12 claim below is refuted — RustyNES clocks the
counter 241 times per frame, which `mmc3_test_2/2-details` sub-test 8 asserts
and it passes — so the diagnosis that named a missing clock is gone, and with it
the fix built on it. What survives is a bounded measurement: sub-tests 2 and 3
bracket the IRQ to **one PPU dot**, RustyNES passes "should occur later" and
fails "should occur sooner", so its IRQ is late by **at least a dot** and the
ROM says nothing about how much more.

Note the direction, because it rules out the second half of the proposed fix
too: **registering `/IRQ` makes the assertion LATER**, and this residual is
already late. Whatever closes it must move the assertion earlier, which the
recorded fix does not.

It remains a CORE change if it is ever attempted, so it still needs its own
version — but v2.6.15 did **not** attempt it, and nothing here should be read as
a plan that is ready to execute.

#### RETRACTED, v2.6.15: claim 1 is false, and claim 2 is not what it looks like

**RustyNES clocks 241 times per PPU frame**, which is 240 visible lines plus the
pre-render line. `mmc3_test_2/2-details` sub-test 8 is, in the ROM's own words,
*"Counter should be clocked 241 times in PPU frame"* — it loads the counter with
241, renders one frame, asserts the IRQ is still clear, clocks once by hand and
asserts it is set, so 240 clocks fails it and 242 fails it. **RustyNES passes
it**, and has for every release this suite has run.

The claim came from `--ppu-state-trace`, and this ticket's own *instrument traps*
section below says why that instrument cannot answer the question: it **carries
no CHR address column**, so it reports what the sprite state was and never what
address was driven. A trace that cannot see an A12 rise was read as evidence
that no rise occurred. `ppu.rs`'s sprite-fetch dispatch has stated the opposite
intent in a comment since v2.0 — the dummy fetch *"must run on both visible
scanlines and the pre-render line"* and contributes *"the 241st A12 rising edge
per frame"* — and the v2.2.3 fast dot path cannot bypass it, being gated on
`cached_visible` and `dot <= 256`.

Claim 2's measurement (1,250,873 against 1,250,760) stands as a measurement. Its
*label* does not: 113 CPU cycles is about a scanline, but "about a scanline late"
was inferred from the missing pre-render clock, and there is no missing clock.
What the ROM pins is narrower — `4-scanline_timing` #2 and #3 bracket the IRQ to
**one PPU dot** at 6976 dots after the VBL flag is set, and RustyNES passes #2
("should occur later") while failing #3 ("should occur sooner"), so its IRQ is
late by at least one dot and the ROM says nothing about how much more.

**Two of the four residuals this ticket proposed to fix are not IRQ-timing
residuals at all** — `mmc3_test_v1/5` #2 and `/6` #2 rest on an assertion the
author withdrew in the successor ROM. Measured, reverted, and written up in
ADR 0002's v2.6.15 decision update, which also narrows the R1/R2 residual set
from four sub-tests to two.

The text below is preserved as issued rather than edited, because it was cited
in the v2.6.15 plan and in this file, and a retracted claim that leaves no trace
is how the retraction gets re-derived.

#### The claim, and how each part was measured

1. **RETRACTED — see above. RustyNES never clocks the MMC3 counter on the
   pre-render line.** Its own
   PPU state trace for `4-scanline_timing` shows scanline 261 with `mask=24`
   (rendering on), `ctrl=8` (sprites at `$1000`), `spr_count=0`, and no clock —
   while scanline 0, with *identical* sprite state, clocks normally. The
   omission is keyed to the pre-render line, not to the sprite count.
2. **So its `/IRQ` is a scanline late**: cycle **1,250,873** against the DUT's
   **1,250,760**, on CPU streams that are identical up to that point.
3. **The clock is required.** The NESdev MMC3 page: filtered A12 "oscillates
   exactly one time per scanline and **241 times per frame**", and sprite
   patterns are fetched "even if no sprites are visible". 241 = 240 visible +
   pre-render. Suppressing the clock in the DUT fixed `4-scanline_timing`
   sub-test 2 and **broke** `2-details` sub-test 8, the 241-clock test — so any
   fix must keep the clock.
4. **The remaining error is one CPU cycle, not one scanline.** blargg's `cli`
   for sub-test 2 is fetched at cycle 1,250,755, so `end_` runs cli(755-756)
   nop(757-758) nop(759-760) `inc irq_flag`(761-765). The A12 rise is at
   1,250,759. Asserting combinationally raises `/IRQ` at 1,250,760 — inside the
   second nop — so the handler beats the `inc`. One cycle later it lands after
   it, which is what the ROM asks for.

#### Reproducing it before changing anything

```bash
O=~/Code/OSS_Public-Projects/RustyNES; C=$O/crates/rustynes-cosim
OUT=~/.cache/rustynes-cosim/blargg-mmc3; mkdir -p "$OUT"   # NOT /tmp: it is tmpfs
B=$O/tests/roms/blargg/mmc3_test_2

# (a) the oracle's own IRQ assertion + the ROM's cli, from one export
cargo run -q --manifest-path "$C/Cargo.toml" --bin nes_golden_export -- \
  --rom "$B/4-scanline_timing.nes" --out "$OUT" --frames 60 --irq-trace 2000000
#   then scan the .obs.bin: writes to $E001, rises of (flags>>2|flags>>3),
#   and opcode fetches (bus_addr == pc) of $58 (CLI).

# (b) the pre-render line's sprite state -- needs the feature, it is off by default
cargo run -q --manifest-path "$C/Cargo.toml" --features ppu-state-trace \
  --bin nes_golden_export -- --rom "$B/4-scanline_timing.nes" --out "$OUT" \
  --frames 45 --ppu-state-trace 200000 --pst-frames 42:43 \
  --pst-scanlines 255:261 --pst-dots 250:330
```

**Two instrument traps that cost time and will cost it again.**
`--fetch-trace` **excludes sprite pattern fetches** — a full line records 154 of
the 170 fetches, the missing 16 being exactly the 8 sprites x 2 pattern fetches
— so it cannot see this A12 rise at all, and its sprite window shows only the
garbage `$2xxx` nametable fetches. And `--ppu-state-trace` carries no CHR
address column, so it answers *what the sprite state was*, never *what address
was driven*. The question was settled by the `/IRQ` timing plus the wiki, not by
either trace.

#### The fix, ported from the DUT, in this order

1. **Drive A12 from the pre-render line's sprite-pattern fetches.** Control:
   `2-details` sub-test 8 must still pass — it is the 241-clock assertion and it
   is what catches over- or under-counting.
2. **Register the `/IRQ` output** so the assertion the CPU samples trails the
   counter reaching zero by one CPU cycle. On the DUT this is
   `rtl/cart/cart.sv`'s `mmc3_irq_out`; here it is whatever `Mapper::irq()`
   feeds. A 0..8-cycle sweep on the DUT picked **1** uniquely — 0 fails at
   sub-test 2, 2-5 overshoot to sub-test 3 — so sweep rather than assume, and
   report the shape.

#### Acceptance

- `mmc3_test_2` reported **before and after**, per ROM, by status byte. Target:
  `4-scanline_timing` past sub-test 3; `1`, `2`, `3`, `5` still `$00`;
  `6-MMC3_alt` still failing (it is NEC rev B and this project models Sharp rev
  A — if it starts passing, the default revision has silently flipped).
- **AccuracyCoin re-measured at 141/141** via the RAM decoder — the authoritative
  line is `AccuracyCoin (RAM): pass rate = 100.00% over 141 assigned tests`; the
  framebuffer decoder's 121 is the known-buggy one and is not the figure to
  quote. nestest re-run. Neither may be asserted "by construction": this changes
  the core.
- Then **regenerate `mapper4mmc3irq065`'s golden** in the sibling and re-measure.
  It sits at **570 of 178,676** diverging cycles today (940 on nine fields),
  first at cycle **60,329**, entirely MMC3 IRQ timing. If the theory is right it
  goes to **0** and the gate can be registered — it is deliberately unregistered
  now, with its reason and numbers in `tb/regress.sh`.
- The sibling's `blargg-mmc3-gate` expectations must be revisited: they assert
  the DUT's verdicts **exactly, including the failures**, so a change in either
  console shows up as a gate failure rather than drifting.

#### What would refute this, and the standing risk

If driving the pre-render rise moves `4-scanline_timing` to sub-test 2 rather
than past 3, the clock is not the missing piece and the diagnosis is wrong —
that is precisely how the DUT's first two candidate fixes died (a flag-vs-zero
reload rule, refuted by `2-details` sub-test 7; and suppressing the clock,
refuted by sub-test 8). **Test against the ROM, not against the other console.**

The standing risk is the reverse of the usual one: RustyNES is the *oracle* for
every rung, so changing its MMC3/PPU behavior invalidates every golden that
exercises them. Regenerate and re-run the full co-simulation suite, not just the
MMC3 gates.

#### Related escape hatches to re-check in the same pass

Running `cargo test -p rustynes-test-harness --features test-roms --test mmc3`
shows this is not one isolated hatch. The **older** `mmc3_test` (v1) suite
carries the same ADR 0002 F5.0 closure on three more tests:

- `mmc3_test_v1_4_scanline_timing_strict` — ignored, "unmoved on the
  one-clock/every-cycle substrate"
- `mmc3_test_v1_5_mmc3_strict` — ignored, closed with R1
- `mmc3_test_v1_6_mmc6_strict` — ignored, closed with R1

All three were closed for the same stated reason as sub-ROM 4 of `mmc3_test_2`,
and all three are IRQ-timing tests on the same counter. If the pre-render A12
rise is the mechanism, they are the natural place to look for it to pay off
twice, so re-run the whole file before and after and report every `_strict` /
`_currently_fails` pair rather than only the one that prompted the work. Each
`_currently_fails` probe asserts the failure SHAPE by message, so a change that
moves a residual without closing it will fail loudly rather than silently pass —
that is the behaviour to preserve when updating them.

#### Where the prior record lives, unaltered

`crates/rustynes-test-harness/tests/mmc3.rs` records this residual as "CLOSED
by-design-permanent (ADR 0002 F5.0, 2026-07-09)". That call was made without
this mechanism in hand and is left in place, with a dated note beside it. When
the fix lands, flip `mmc3_test_2_4_scanline_timing_strict` off `#[ignore]` only
if it genuinely passes; otherwise update the `_currently_fails` probe's expected
sub-test, which is asserted by name and will fail loudly if the shape changes.

## T-MAPPER-DUMPS — stage real dumps for the v2.9.6 families (v2.9.7)

v2.9.6 "Roster" landed 17 mapper families on unit tests, a synthetic CC0 boot
fixture per board (`roster_boards.rs`) and a 31-mutant proof, but on no real
game. The maintainer's library index (`scripts/coverage/.library-index.json`)
lists dumps for 16 of the 18 new ids (every one but 194 and 195), and also
StarTropics II (mapper 4 submapper 1, MMC6) and nine Acclaim titles on
submapper 3 (MC-ACC). The library's recorded root was not on this machine
at the v2.9.6 cut, and the maintainer chose to ship without it (2026-09-30).

When it is reachable: stage one or two dumps per family into the gitignored
`tests/roms/external/mapper-NNN-*/`, run `external_coverage`, look at each
boot, and bless a snapshot per ROM. A board that fails to boot a real game is a
finding against the page's reading and gets fixed before its snapshot is kept.
The MC-ACC titles have been done: v2.9.7 booted six from a local library,
which found the PPU A12 defect and, once it was fixed, promoted 4.3 to Curated
(`docs/STATUS.md`). What stays open is the 17 v2.9.6 families. Commercial dumps
are never committed; only the `.snap` files are.

**v2.9.8:** done for the families the library holds. 44 dumps are pinned with a
`.snap` and a screenshot each. Booting them found three defects, all fixed red
first: mapper 153's CHR-RAM aliasing, non-power-of-two images on the MMC3-based
boards (mapper 191), and the `$4017` frame-IRQ inhibit (mapper 105). Four dumps
carry the wrong mapper in their header and are recorded in `docs/mappers.md`,
not pinned. *Famicom Jump II* (153) waits for a reset on zeroed WRAM, as its page
documents, and is in `KNOWN_BLANK`. Until the game-database NES 2.0 guard landed
later in v2.9.8, the vendored database had been rewriting this dump to mapper
16, so its first baseline was taken on the wrong board; it was re-taken on 153,
and it is still blank there. *Famicom Yarou 54* is T-GA23C-POWERON.
Mappers 194 and 195 still have no dump.

## T-MMC3-BG-A12 — the PPU's A12 stream for the MMC3 (found v2.9.9, FIXED v3.0.0)

blargg `4-scanline_timing` failed at sub-test 9, then (after the first fix)
12, both `$2000=$10` cases. Two PPU details the NESdev pages document were
missing: the background fetches reported A12 two dots after the MMC3 page's
"PPU cycle 324", and a visible line's dot 0 did not drive "the same CHR
address that is later used to fetch the low background tile byte", nor did
the odd-frame skip replace scanline 0's. ADR 0002's 2026-10-05 decision update
has the evidence.

**Fixed in v3.0.0** (held on branch `fix/mmc3-subtest9` through v2.9.9 at the
maintainer's direction, then cherry-picked onto the v3.0.0 release branch as
`eb7b9039`, `8ad04117`, `654d9c2e`). Both ROMs pass all 13 sub-tests, in the
emulator and on the MiSTer core. The landing checklist, closed:

- [x] Landed on `main` with v3.0.0 (#586), by cherry-pick rather than rebase.
- [x] The local commercial suites (2026-10-05, on this branch's final state):
      `external_real_games` 60/0, `external_extended` 137/0, and
      `external_coverage` 1 of 744 moved. That one is *Super New Year Cart
      15-in-1* (mapper 45): cycles -3, and its status bar, torn at a raster
      split on the old code, now draws whole (frames 900 and 1100 compared side
      by side). Re-blessed with its screenshot. Re-run on the v3.0.0 branch:
      60/0, 137/0, 6/0.
- [x] The `.rns` epoch: `PPU_SNAPSHOT_VERSION` 12 refuses v11 states; recorded
      in v3.0.0's notes with the other breaks.
- [x] Sibling RTL: branch `fix/ppu-a12-mmc3` (2026-10-05). Only the dot-0 rule
      was needed: the RTL's bus already presented the background pattern at
      the instant the oracle's dot 324 describes, and moving it a dot earlier
      failed sub-test 8. The new `mmc3_a12` passes all six blargg MMC3 ROMs
      (`4-scanline_timing` `$00`), and removing the rule gives `$0C` (CAUGHT).
      The gate's expectation is moved to `$00`. Landed on the sibling's v3.0.0
      branch as `e1175d0`.
- [x] Sibling: the oracle pin moved to the v3.0.0 branch (`88ba813`);
      `VERIFY=1 fetch-goldens` found every artifact identical, and both
      ladders ran from a frozen worktree, nothing skipped: 199/0/1 on-die,
      200/0/1 off-die.

## T-GA23C-POWERON — mapper 45's register-2 power-on value (found v2.9.8, FIXED v3.0.0)

**Fixed for v3.0.0** (maintainer, 2026-10-05). Power-on, a soft reset and a
`$6001` write all set the outer registers to `[$00, $00, $0F, $00]`
(`M45_RESET_REGS` in `mmc3_boards.rs`), so CHR-AND passes every MMC3 CHR bit.
The value comes from the two menus' own code (below), not from trying values:
any CHR-AND from `$A` to `$F` satisfies them, and `$F` matches the PRG-AND's
inverted encoding, where 0 is the full window. *Famicom Yarou 54* now draws its
"54 in 1" menu and *Vol.5* its scenery. Pinned by
`m45_power_on_and_reset_pass_every_mmc3_chr_bit`; reverting any of the three
sites fails it. The record of the search follows.

*Famicom Yarou 54* (mapper 45, GA23C) boots to a blue screen while the board's
other four dumps run. An earlier investigation traced it to the outer registers'
state before the first write (register 2 in particular), and the NESdev page
says a reset clears them without giving a power-on or reset value. Its baseline pins the
blue frame, recorded in `docs/mappers.md`'s mapper 45 row, rather than a guessed
value. The frame has
too many colours for `KNOWN_BLANK`'s blank test, which the list's ratchet would
reject. Close it from documentation or a hardware measurement, never by trying
values until the game boots (maintainer, 2026-10-01).

**v2.9.9 search, still open.** Nothing found gives a value. The vendored
`INES_Mapper_045.md` and its talk page say only that `$6001` "resets the outer
bank registers as a soft reset would, clearing the 'Lock' bit"; the live wiki
page (fetched 2026-10-03) says the same, and its Notes name no power-on state.
Web searches for GA23C / mapper 45 power-up or reset values found no forum
measurement. One lead was a dump note attributed to CaH4e3 calling the cart
copy protected, seen through DCEmu's "New NES dumps by CaH4e3" threads; those
URLs now redirect off-site (checked 2026-10-04, #583 review asked for the
citation). The primary source is CaH4e3's own page,
<https://cah4e3.shedevr.org.ru/dumping_2011.php>, whose 15 August 2011 entry
for *Famicom Yarou 54 (Unl) [!]* says "Generic 45 mapper, now able to read
whole PRG rom with my new equipment, so all games now working fine": the dump
is called a standard mapper 45, and the earlier one incomplete. The
copy-protection remark in search summaries is about other versions on mappers
116 and 187; it was not found on the 2010 or 2011 page. The local dump is the
`[!]` one (1 MiB PRG + 1 MiB CHR), so the protection lead is weaker than it
looked, and a blue screen from the `$5000-$5FFF` DIP read, whose setting picks
the menu, remains. The next step is
therefore black-box: trace the boot's CPU reads in `$5000-$7FFF` and find where
it parks, before any register value is questioned again.

**v3.0.0 black-box trace (2026-10-05): the DIP lead is refuted, and a second
dump has the same defect.** The probe used the core's `debug-hooks` access log
(every CPU access, indexed and indirect included) over 300 frames:

- *Famicom Yarou 54* makes **no** access to `$5000-$7FFF` at all. It does not
  read the DIP and does not write an outer register. It does not park: its main
  loop at `$C988` waits on an NMI flag (`$0397`) and its NMI runs every frame.
  The only mapper writes are the MMC3 CHR banks, R0-R5 = 0, 2, 4, 5, 6, 7,
  every frame.
- The reset vector sits in PRG bank `$3F`, the power-on bank (`$F2A8`). That
  bank's only `$6000` stores are the four at `$EEC0-$EED2`. They belong to the
  game-launch routine, which copies itself to `$0100` and writes the outer
  registers from a per-game table at `$0560-$0563`. That routine runs only once
  a game is chosen. **The menu therefore draws under the power-on outer state.**
- Under our power-on state (all four registers 0), CHR-AND is 0. Every MMC3 CHR
  bank then maps to one 1 KiB page, so the menu's tiles and font collapse onto
  each other.
- **The same holds for *Famicom Yarou Vol.5 7-in-1*** (128 KiB CHR-ROM): same
  CHR banks, no `$6000` write before rendering. Its committed screenshot is
  **not** a working menu: font glyphs ("ABCDEFGHIJKL", "012 3456") fill the
  grass and clouds, where scenery tiles belong. v2.9.8's corpus review accepted
  it as running. *Vol.1* is CHR-RAM, and *Super 3-in-1* and *Super New Year
  Cart* write all four outer registers before they enable rendering (frames 1
  and 2), which is why those three are correct under any power-on value.

So two dumps from the same series assume CHR-AND passes at least 3 bits
(`$A` or more) before any write. That rules out the all-zero power-on value,
but does not pin a value. The maintainer chose `$F`.

## T-GA23C-CHRRAM — *Famicom Yarou Vol.1*'s CHR-RAM is uploaded unbanked (found v3.0.0, FIXED v3.0.1)

**Fixed in v3.0.1, from a document.** NESdev's mapper 372 page describes that
board as "INES Mapper 045 but with one bit of outer bank register #2 working
as a CHR-ROM/RAM switch" and documents the RAM side as "CHR-RAM (1,
unbanked)". That is the GA23C family's own CHR-RAM wiring, and it is what the
trace below requires. A mapper 45 board with CHR-RAM now addresses it
straight from PPU A10-A12 (`mmc3_boards.rs`, `chr_target`). Pinned by
`m45_chr_ram_is_unbanked`, which replays the traced upload-then-bank sequence
and fails without the fix. Only *Vol.1* moved among the five local mapper 45
dumps (the other four have CHR-ROM); its menu now draws, and
`EMULATION_EPOCH` rose to 2 with it. The original analysis follows.

*Famicom Yarou Vol.1 7-in-1* (mapper 45, 256 KiB PRG, CHR-RAM) shows noise,
both before and after T-GA23C-POWERON. Its committed screenshot was noise in
v2.9.8 too, and that review accepted it as running. Traced on 2026-10-05:

- The menu writes all 8 KiB of pattern data through `$2007` (1,024 writes into
  each 1 KiB window) while every MMC3 CHR register is still 0.
- It then displays with R0-R5 = 0, 2, 4, 5, 6, 7.
- Under MMC3 CHR banking, that upload lands in banks 0-1 only, whatever the
  outer registers hold, so banks 2-7 are never written.

The program behaves as if this cart's CHR-RAM is addressed straight from PPU
A10-A12, bypassing the MMC3's CHR banks. The mapper 45 page does not mention
CHR-RAM at all. Open: fix only from a document or a hardware measurement, as
for T-GA23C-POWERON. (The document turned out to be the mapper 372 page.)

## T-NTSC-PROVENANCE — is the Bisqwit-style NTSC pass derived from Bisqwit's published code? (raised v3.0.1, CLOSED v3.0.1: recorded as derived)

**Closed in v3.0.1 (maintainer, 2026-10-07: treat it as derived).** The answer
was already in the tree: `BISQWIT_WGSL` is generated verbatim from
`rustynes-frontend`'s `ntsc_bisqwit.rs`, whose header and section 1 row have
long recorded its tables as ported from Bisqwit's C via Mesen2's
`BisqwitNtscFilter`. The "independent" sentence sat on a copy of that same
code. `lib.rs` now carries a `// Provenance:` header and its own section 1
row, `NOTICE` names the generated file, and `provenance_record_audit.rs` lost
its one exception (`ROW_WITHOUT_HEADER` is empty; deleting the new header
fails the audit). The record below is kept as it was raised.

`crates/rustynes-gfx-shaders/src/lib.rs` (around line 311) documents the
Bisqwit-style composite NTSC post-pass as "an independent implementation of
the NES composite signal model documented at the NESdev wiki ('NTSC video');
no third-party emulator code is incorporated". Two problems, found while
restoring the softened Sunsoft 5B comment in v3.0.1:

- The sentence is a self-certification, which
  `docs/ai-emulator-provenance-guardrails.md` forbids as a finished claim.
- The NESdev "NTSC video" page carries Bisqwit's own published code, and the
  pass is named after him, so whether the WGSL derives from that code is a
  real question. If it does, it needs the same treatment as every other
  derived region (a site note, a `// Provenance:` header, a section 1 row in
  `docs/originality-and-provenance.md`, `NOTICE`), and the code's licence on
  that page decides compatibility.

Not changed in v3.0.1: deciding it needs a careful comparison of the pass
against the published code (the wiki page is public documentation, so reading
it is permitted) and a maintainer decision, not an edit to the sentence.

## T-SPECTATOR-HISTORY — the spectator's input history grows without bound (found v2.9.9, FIXED v3.0.0)

**Fixed for v3.0.0.** `history` is a `VecDeque` whose front is the frame
shown next. Shown frames are released, and an input more than
`MAX_SPECTATOR_BUFFER_FRAMES` (65,536) past the shown frame is dropped. Inputs
that arrive before a matching `Sync` are still buffered, as NF-15 requires
(the relay may forward the `Sync` late), so ingestion was bounded rather than
stopped. Pinned by `the_input_history_is_bounded_and_releases_shown_frames`;
removing either the cap or the release fails it.

**And a dropped input is reported, not waited on** (CodeRabbit on #588, before
the merge). The players acknowledge each other, not the spectator, so an input
dropped at the cap is never resent. The first fix therefore let a spectator
play every frame it kept and then wait at the gap forever, with no reason
given. The test above stopped after 64 shown frames, short of the gap. The
first dropped frame is now recorded. When playback reaches it with its input
still missing, `SpectatorSession::stream_lost` reports that frame and
`advance` stops, which is terminal like `mismatch`. The desktop frontend fails
the session with the reason. Pinned by
`a_spectator_that_drops_input_at_the_cap_reports_it`, with the cap lowered to
32 through a test-only field. Not recording the drop and not reporting it are
each CAUGHT. The original analysis follows.

Raised by the agy review of #583 (2026-10-05) and confirmed by reading the
code. It was already true on `main`; the v2.9.9 change gates *playback* on a
matching Sync, not *ingestion*. `SpectatorSession`
(`crates/rustynes-netplay/src/spectator.rs`) keeps `history: Vec<FrameInputs>`
append-only, one slot per frame. `MAX_SPECTATOR_FRAME_LOOKAHEAD` (1024) stops
one packet jumping to an attacker-chosen index. But `recompute_confirmed` runs
before the Sync gate in `advance`, so the confirmed horizon, and with it the
lookahead window, advances whenever every player's input for the next frame
arrives, whether or not anything is shown. A peer streaming contiguous inputs
faster than real time therefore grows the history at about 9 bytes a frame,
bounded only by its send rate, and a stream that never sends a matching Sync
is never consumed at all.

Fix from the spectator's own position, not from a new magic number:

- keep a window from `current_frame` (a shown frame is never revisited) to
  `current_frame + delay + MAX_SPECTATOR_FRAME_LOOKAHEAD`, and drop inputs
  outside it;
- store the history as a ring, or rebase it as frames are shown;
- stop ingesting inputs, not only stop showing them, while unsynced or after a
  mismatch.

Pin it red first: a test that streams N frames of inputs without a Sync and
asserts that the history length stays within the window.

## T-EMULATION-EPOCH — refuse a peer or movie from a core that emulates differently (found v2.9.9, FIXED v3.0.0)

Found by the v3.0.0 breaking-changes survey (2026-10-05). T-MMC3-BG-A12
changes how MMC3 games with the background at `$1000` emulate. Yet nothing
would refuse:

- a v2.9.9 netplay peer, since `PROTOCOL_VERSION` is still 5 and
  `config_digest` (`crates/rustynes-core/src/hardware_options.rs`) holds no
  core version;
- a v2.9.9 movie, since `.rnm` format 4 is still accepted.

A mixed-version session would desync, and an old movie would replay under the
new timing. Neither would say why. **Decision (maintainer, 2026-10-05):** add
a reusable core timing epoch, plus `PROTOCOL_VERSION` 6 and `.rnm` format 5.
Design and bump rule in
[ADR 0045](../docs/adr/0045-a-core-timing-epoch-guards-movies-and-netplay.md).
A refusal must name "a different emulator version", not "settings differ".

**Fixed in v3.0.0** (`dde7e080`, with review follow-ups `d9885a58` and
`7f845171`): `EMULATION_EPOCH` = 1, `.rnm` format 5 (older formats refused),
netplay protocol 6 (`"RNE6"`, older RustyNES `Sync`s refused with a reason).
Both mesh peers name the mismatch, and movie playback checks the epoch, not
only parsing. The text above is the problem as found.

## T-API-EXTENSIBLE — the last struct-extensibility breaks before 4.0 (FIXED v3.0.0)

`Cartridge`, `BoardDescription`, `HardwareOptions` and `Movie` are exhaustive
structs with all-public fields. So every field added after v3.0.0 would be
another API break, as `nametable_wiring_bits` was at v2.9.9. **Decision
(maintainer, 2026-10-05):** make all four `#[non_exhaustive]` and give them
constructors, following `Header::default()` and `FrameInput::new`. Replace the
literal constructions (`core/src/bus.rs`, `mappers/src/lib.rs`, the tests). In
the same break, **rename `MapperError::Truncated`** to a length-mismatch
variant: since v2.9.9 it also reports too-long states (MMC3, the CPU snapshot),
and "truncated" says the opposite. Both were raised in #583's review, and
recorded here so they live in the repository and not only in a PR thread.

**Fixed in v3.0.0:** `Cartridge`, `BoardDescription` and `HardwareOptions`
(`b93a0851`) and `Movie` (`dde7e080`) are `#[non_exhaustive]`, with
`Cartridge::synthetic` and `Movie::new`; `MapperError::Truncated` is
`MapperError::WrongLength`.

## T-EMPHASIS-MODEL — PPUMASK emphasis from the documented composite model (v2.9.8)

Found by the MiSTer core's first `palette-gate` (v2.9.8): the emulator dimmed
the other two channels to 13/16 per set emphasis bit, compounding, and the core
dimmed each channel once to 3/4. Neither is the hardware, which attenuates the
composite signal with one attenuator armed on 6, 10 or 12 of the 12 colour
phases (`nesdev_wiki/NTSC_video.xhtml`). The maintainer asked for a better,
documented model shared by both, before v3.0.0, in v2.9.8 if best placed there.

Done in v2.9.8: `crates/rustynes-ppu/src/emphasis.rs` models the page's
measured levels, phases and decode, and supplies the CHANGE emphasis makes as a
512-entry delta added to the FBX base; the core's `palette.sv` carries the same
512 colours. Open beyond it, as choices rather than defects: the page's
differential phase distortion, and the PAL/Dendy red-green swap.

## T-MMC5-8X8-SET — the MMC5 CHR set in 8x8 sprite mode (found v2.9.7, FIXED v2.9.9)

**v2.9.9: fixed, and wider than the ticket.** The MMC5 now decodes the PPU's
`$2000` / `$2001` itself (`Mapper::notify_ppu_register_write`), uses only the A
set in 8x8 mode, the B set for background fetches in 8x16 mode while rendering,
and the last-written set for `$2007` (A set for reads under extended
attributes), per the page and the hardware tests on the thread it cites
(loopy's and Sour's results). Writing it from the page's table also exposed two
deviations the ticket did not name: sprite fetches ignored `$5101` (always
1 KiB banks), and the 8/4/2 KiB modes masked the register and indexed 1 KiB
banks, reading B registers the table does not use. Ten mutants caught. Of the
six local MMC5 dumps, five are unchanged and *Uchuu Keibitai SDF* is fixed
(T-COMMERCIAL-GARBLE below). The other titles the ticket names (Just Breed,
Metal Slader Glory, the remaining Koei titles) have no local dump.

`MMC5.md`: "When using 8x8 sprites, only registers $5120-$5127 are used.
Registers $5128-$512B are completely ignored." `m005_mmc5.rs` does the opposite:
in 8x8 mode it reads the background set `$5128-$512B` for every fetch. Games that
program both sets identically cannot tell the difference, which is presumably
why nothing has shown it. Fix from the page, pin it with a unit test, and run the
commercial MMC5 corpus (Castlevania III, Just Breed, Metal Slader Glory, the Koei
titles) before and after; any title whose frames move gets looked at.

## T-COMMERCIAL-GARBLE — two commercial titles render garbage (found v2.9.6, CLOSED v2.9.9)

**v2.9.9: *Uchuu Keibitai SDF* fixed** by T-MMC5-8X8-SET's `$2007` rule. The
game keeps non-pattern data in CHR-ROM and reads it through `$2007` (the MMC5
page names it for this); it selects 8x16 sprites and writes the A set last, so
the MMC5 serves `$2007` from the A set. The model always read through the B
set, so the intro drew from the wrong bank: frames 200, 300 and 600 were tile
garbage and are now the launch tube and the starfield, rendered and looked at.
Both titles are now fixed, so the ticket is closed.

**v2.9.7:** *Time Diver: Avenger* fixed (mapper 250's IRQ is the MMC3 scanline
counter). *Uchuu Keibitai SDF* localised to its intro (frames 120-400) and the
MMC5 state it sets up, not yet fixed; see `docs/accuracy-ledger.md`.

Found by looking at every title whose frame moved in the v2.9.6 commercial
re-baseline, and confirmed identical on v2.0.0, so neither is a regression from
the v2.x line:

- **Time Diver: Avenger** (mapper 250, Nitra): the title is correct, but the
  in-game background fills with wrong tiles (runs of `K`, `J`, `A`).
- **Uchuu Keibitai SDF** (MMC5): the intro frame at 300 is garbage, and the
  game is correct from "READY" on.

Each is to be reproduced headless, localised to a frame and a register write,
and fixed from the mapper's NESdev page, or recorded in
`docs/accuracy-ledger.md` with the cause if it proves to be the game or the
dump.

## Tickets for the v3.1 → v4.0 line (minted 2026-10-07)

Minted from the line plan,
[`plans/v3.1-to-v4.0-line-plan.md`](plans/v3.1-to-v4.0-line-plan.md). Each row
names the release slot that owns it and the backlog ID from the 2026-10-06
surveys. The release plans hold the gates. An existing ticket is reused, not
re-minted: `T-PS-dual-runahead` (ADR 0032; **DONE v3.1.0**), `T-MISTER-SAVESTATE`,
`T-MISTER-CHEATS`, `T-MISTER-ZAPPER`, `T-MISTER-4PLAYER`, `T-MISTER-PADDLE`,
`T-MISTER-KEYBOARD`, `T-MISTER-VMODE`, `T-MISTER-OSD` and
`T-MISTER-DIRECTVIDEO` keep their sections above.

| Ticket | What | Backlog | Slot |
| --- | --- | --- | --- |
| `T-ECOSYSTEM-WATCH` | Every minor: the wgpu/egui pair, rcheevos, the libretro build image, the Android/iOS policy calendar, the Rust pin. The AccuracyCoin upstream diff left this list on 2026-12-26 (`T-UPSTREAM-LICENCE-CHANGE`) | ecosystem survey | every minor |
| `T-LIBRETRO-TOOLCHAIN` | Drop the libretro build's Rust 1.96 pin if a branch pipeline on 1.99 passes all 15 jobs (D5). **Dropped in v3.0.1** (pipeline 119614, 15/15); **CLOSED v3.1.0**: the first `main` pipeline after the merge, 119931, ran 15/15 green | LR-02 | v3.0.1 |
| `T-ACCURACYCOIN-RESYNC-2610` | Re-sync AccuracyCoin to upstream HEAD (two new tests and a "Misaligned OAM Behavior" fix since 2026-09-19) and triage red first (D25). **DONE v3.1.0**: `f5f41dc2`, 146/146; two defects fixed red first (write-refused DMC load DMA, misaligned sprite evaluation, the latter a false pass on the old ROM) | ecosystem 7 | v3.1.0 |
| `T-EPOCH-FINGERPRINT` | A committed panel of output hashes that fails CI when it moves without an `EMULATION_EPOCH` rise. **DONE v3.1.0** (`tests/epoch_fingerprint.rs`, ADR 0045 amendment) | CI-02 | v3.1.0 |
| `T-CPU-OVERCLOCK` | The CPU-multiplier overclock, in `HardwareOptions`, movies and netplay (D22) **DONE v3.1.0** | FE-01 | v3.1.0 |
| `T-SPRITE-LIMIT` | "Disable sprite limit", render-only, carried like the overclock (D22) **DONE v3.1.0** | FE-02 | v3.1.0 |
| `T-PAL-EMPHASIS` | The PAL/Dendy emphasis red/green swap **DONE v3.1.0** | ACC-01 | v3.1.0 |
| `T-COMPOSITE-ARTIFACTS` | Differential phase distortion and inter-pixel artifacts, an opt-in video option (D20) **DONE v3.1.0** (differential phase; the inter-pixel artifacts already existed in the signal-decode pass) | ACC-02 | v3.1.0 |
| `T-MMC3-NEC-OVERRIDE` | The NEC rev B MMC3 as a per-game or config override (D20) **DONE v3.1.0** | ACC-13 | v3.1.0 |
| `T-MAPPER-BREADTH-V3` | The missing families with real titles, both cores (D26). **v3.2.0 part DONE**: 17 oracle families (191 -> 208), 16 MiSTer boards; **v3.8.0 part DONE**: 43 more oracle families (222 -> 265; batch A #775, batch B #781), each with a local dump booted to a picture that was looked at; the rest of the list is not built. The MiSTer half, FB-1, waits for a release after the hardware session. Scanned and listed on 2026-12-18 in [`plans/v3.8.0-plan.md`](plans/v3.8.0-plan.md), "Mappers" | MAP-03, MAP-05, FB-1 | v3.2.0, v3.8.0 (oracle **done**) |
| `T-KNOWN-BLANK` | Triage the 52 KNOWN_BLANK dumps. **v3.2.0**: 41 remain; 10 Famicom-only carts boot on the Famicom model (`FAMICOM_WIRED`). **Triage done in v3.8.2:** the 42 cartridge entries were each run for 3,600 frames on both console models. 25 are not defects of the core, 5 are images altered for another board, 12 stay open, each needing a trace against its board's documentation (`docs/compatibility.md`) | ACC-08, ACC-09 | v3.8.2 (**done**, #838) |
| `T-CURATED-EVIDENCE` | BestEffort → Curated on local-dump evidence under D23's record. **DONE v3.2.0**: 47, 121, 154, 191 and 243 (`docs/compatibility.md`) | MAP-01 | v3.2.0 |
| `T-DUMP-CORPUS` | Every implemented family with a dump in `$RUSTYNES_ROM_LIBRARY/` gets a recorded boot; nothing committed but snapshots (D21). **DONE v3.2.0**: the gap was the families with a library dump and nothing staged (154, 243, 268, 290; `external_coverage.rs` snapshots every staged dump), now staged and blessed | MAP-02 | v3.2.0 |
| `T-PHI2-WRITE` | Reopen PPU register write placement against the v2.6.17 conditions (D20). **REFUTED v3.3.0**: 145/146 at best on the current battery (`docs/accuracy-ledger.md`) | ACC-03 | v3.3.0 |
| `T-SPRITE0-STALE` | The sprite-0 stale shifter and the internal/external bus split (D20). **CLOSED v3.3.0**: no failing test or documented behaviour to attempt against (`to-dos/archive/plans/v3.0-v3.6/v3.3.0-plan.md` row 8) | ACC-04 | v3.3.0 |
| `T-HOSTED-NETPLAY` | A Cloudflare Worker lobby (Durable Objects) and Cloudflare TURN (D19). **Built v3.4.0**: `services/hosted/` (rooms in Durable Objects, short-lived TURN credentials minted by the Worker, the signalling vectors shared with the native server; 111 tests). Shipped undeployed; the deploy and the live gates (a two-browser session, a relayed session across two NATs, credential expiry, the first month's traffic) move to v3.4.1 (maintainer, 2026-10-17) | NET-04, NET-02, NET-03 | v3.4.0 (code), v3.4.1 (deploy) |
| `T-HOSTED-TURN-EXPIRY` | TURN credentials outlive their TTL (found v3.4.1, 2026-10-19): Cloudflare accepted new relay allocations with a 3-hour credential 2 h 38 min past expiry and a 600 s test credential 6.6 min past it, against its documented behaviour. v3.4.1 added revocation at the TTL (the Worker, a Durable Object alarm; `960ff9f1`, `2f78987e`), and the revoke calls succeed (204, seen in `wrangler tail`), but revoked credentials still allocated too, while a made-up one is refused. TURN is deployed OFF (maintainer, 2026-10-19). **DONE v3.5.0** (the stricter test, 2026-10-21, a throwaway TURN key, maintainer-authorised; TURN back ON, maintainer 2026-10-20): two relay-only peers in one Chromium page moved a checksummed 5 MiB payload relay-to-relay on an expired credential (19 s, 14 min 46 s and 25 min past expiry) and on a revoked one (79 s after a 204 revoke), all checksums matching, and each held a connection for 15 min (924 s, 28 of 28 pings, past the 10-minute allocation lifetime, so refreshes succeed). **Billing stops at expiry and at revocation**: `callsTurnUsageAdaptiveGroups` has no usage row at all for the expired or revoked credentials' traffic, while a valid control was metered. A controlled re-run on a fresh key and browser profile refuted dead traffic being billed to another credential: an expired credential (5 MiB transfer plus a 6-minute hold) and a never-used valid credential have no usage rows, while a valid positive control on the same key shows 12,233,180 B egress. **Key deletion stops billing within minutes and never stops relaying**: the in-TTL control credential relayed 5 s, 67 s and 8 min after its key was deleted; the runs at 5 s and 67 s were billed (15,976,704 B egress), the run at 8 min has no usage row. So the account's exposure is credentials within their TTL, which the per-IP and daily limits bound and the Worker's revoke-at-TTL ends; `services/hosted/README.md` carries the table under its v3.5.0 heading, "TURN is on again". Still open, not gating: telling Cloudflare that expired/revoked credentials keep relaying, and an optional usage circuit breaker over the same dataset. The full log is the gitignored `salvaged/evidence/v3.5.0-turn/turn-expiry-test-2026-10-21.md`. Gate met by its second arm ("billing is shown to stop"); the first arm (no `relay` candidate after expiry) still fails, by Cloudflare's behaviour | (found in the v3.4.1 live gates) | v3.5.0 |
| `T-MOBILE-RELAY-VALIDATE` | One relay-URL validator for Android, iOS and the Rust transport (Antigravity on #618, v3.4.1). Android checks a custom signaling URL with a regex, iOS with `URL(string:)` and a host check; both refuse an empty host, but the regex still accepts a malformed port (`wss://h:notaport`) or an unclosed IPv6 literal, which then fails only at connect. Export a validator from `rustynes-mobile` backed by the parser `rustynes-netplay` connects with, and call it from both apps. Gate: one table of URLs, accepted or refused identically by the Rust validator, the Android and the iOS checks **DONE v3.5.0**: `rustynes_netplay::signaling_client::validate_signaling_url`, the parser the connect path now uses, exported as `np_validate_relay_url`; both apps call it and parse nothing. The probe found the connect path dialled the default port for a non-numeric, out-of-range or empty port; refused now. Table: `crates/rustynes-netplay/testdata/relay_urls.tsv` (40 rows), run against the parser and the export, plus a source check of both apps. The Kotlin and Swift halves are not compiled by this gate | (#618 review) | v3.4.2 |
| `T-HOSTED-TURN-SANITIZE` | `sanitizeIceServers` accepts a `turn:` / `turns:` entry with an empty-string `username` or `credential` (Antigravity on #618, v3.4.1). Refuse it, and treat a response with no usable TURN entry as an upstream failure (refund, 502). TURN is off in production, so this lands before `T-HOSTED-TURN-EXPIRY` switches it on. Gate: a vitest case per empty field, with the refund asserted **DONE v3.5.0**: empty `username` / `credential` refused, and no usable TURN entry (a STUN-only answer included) is a refunded 502 `turn-upstream`; a vitest case per field and scheme, the refund and the absent revocation asserted | (#618 review) | with `T-HOSTED-TURN-EXPIRY` |
| `T-WEB-RA-PROXY-LAZY` | `ra_glue.js` reads `RA_PROXY_BASE` once at module import while `rcheevosBase()` resolves at `loadModule()`, so a page that sets the proxy base after import gets a working module and a proxy that fails closed (Antigravity on #618, v3.4.1). Resolve both at `ra_init()`. Browser RA is held off (D31), so this lands when it is enabled **DONE v3.5.0** (ahead of D31): the proxy base is resolved at `ra_init()`, kept for a live session, re-read after `ra_shutdown()`; `services/hosted/test/ra-glue.test.ts`. The live-session rule is not testable in workerd (no `rcheevos.wasm`) | (#618 review) | with D31 |
| `T-RA-PROXY` | The browser RA proxy, on the same account (D19). **Built v3.4.0**, rate-limited (per address, per address for logins, and a daily cap, all `wrangler.jsonc` vars, kept as proposed for the v3.4.1 deploy); the live browser login and unlock are the maintainer's (D31) | RA-01, RA-02 | v3.4.0 (code), v3.4.1 (deploy) |
| `T-RA-HARDCORE` | RetroAchievements hardcore compliance, then the application (D25). **Built v3.4.0**: one rule table enforced on desktop and the mobile bridge, the iOS debugger step refused, the User-Agent in RA's three-part shape, the request rewritten; the application is the maintainer's to send (D31) | RA-03 | v3.4.0 |
| `T-RA-HARDCORE-RESUME` | Android's auto-resume of the on-background state goes through `load_state`, so in hardcore it is refused and the game starts from power-on; RA asks a resumed session to drop to casual instead. A maintainer decision: keep the refusal, or resume and drop to casual. **Decided 2026-11-08: keep the refusal**; the app says in one line why the game restarted **DONE v3.7.0** (`c4714847`): `AutoResume.decide` skips the load in hardcore and the status bar says why; JVM test `MobileExtrasTest`. iOS has no auto-resume path, so nothing was needed there | v3.4.0's audit | v3.7.0 |
| `T-NETPLAY-MESH-NATIVE` | Native 3-4 player netplay over `mesh_net.rs`, then mobile. **Desktop DONE v3.4.0** (direct IP and LAN, over the authenticated mesh with the Four Score); mobile (MOB-09) follows | NET-01, MOB-09 | v3.4.0 |
| `T-MOVIE-INPUT-STREAM` | The Zapper, microphone, Vs. coins and FDS events in `.rnm`. **DONE v3.5.0** (`.rnm` format 7, `rustynes_core::ExtraInput`; every expansion device and Datach scans too; netplay unchanged) | CR-03 | v3.5.0 |
| `T-MMC5-LATCH-VBLANK` | The MMC5's split-screen and ExGrafix CHR bank latches survive VBlank (found in the v3.5.0 sibling review). In the oracle, `split_chr_bank_latch` and `ex_chr_bank_latch` are cleared only by the next nametable fetch or a `$5104` write, and the MiSTer core matches it, so a `$2007` CHR read during VBlank uses the last rendered tile's bank. The NESdev MMC5 page suggests hardware may not; settle it from the page and a test ROM, not from either core. Gate: a stimulus that reads CHR through `$2007` in VBlank after a split or ExGrafix scanline, with the expected bank stated from documentation, passing in both cores. The same change corrects `mmc5.sv`'s scanline-detection comment ("the read after three matching nametable reads"), left alone at v3.5.0 so the tagged tree matched the compiled one **Oracle DONE v3.5.1**: the page answers it (both are substitutions to background fetches while rendering; `$2007` uses "the last set of registers written to"), so the oracle was wrong; both overrides now apply only inside the rendering-fetch predicate the B-set choice uses, with a red-first unit test per latch. The split's nametable substitution had the same defect (found by the sibling's `mapper5latch490` stimulus: a `$2007` nametable read after a split frame returned ExRAM) and is gated by the same predicate, red test first. The sibling half, with a `$2007`-in-VBlank stimulus, is the sibling's v3.5.1 work | (#69 review) | v3.5.1 (**done**; confirmed at v3.8.2, where the plan had listed it again) |
| `T-WIN-SCRIPT-IPC-CI` | The OS shared-memory store's Windows and Apple code was compiled by `full-build` and tested by no CI job (found v3.5.0): the `test` matrix reaches Windows and macOS only on a full run and without `script-ipc`. **Wired 2026-10-23** (the v3.5.0 post-release PR): both `full-build` legs (Windows and macOS) run the `shm::`, `script_host::` and `memif::` tests on the `full` build, each group must show a passing test, and Windows must pass the grow test by name. Closes when that step has passed once on both **DONE v3.5.1**: passed on both legs in #625's final run (CI 40042068313: Windows 33 passed with the grow-recovery test, macOS 35 passed); its first run had found a macOS-only test-fixture defect, fixed in #625 | (#624 review) | v3.5.1 |
| `T-V350-REVIEW-RESIDUE` | Antigravity suggestions on #624 and #69 not taken at v3.5.0, each to be confirmed or refuted against the code: a device key's latched state across a rebind; `lua_eval` from the MCP server while a real-time run is going; reads of user-chosen ROM, patch and splits paths with no size bound; and in the sibling, the dead `x_hit_q` register and the `nt_ovr` / IRQ outputs not gated by the board select. Gate: each item closed with a failing test and its fix, or with the reason it does not apply **DONE v3.5.1** (verdicts in `to-dos/archive/plans/v3.0-v3.6/v3.5.1-plan.md`): the rebind latch and the unbounded user-file reads confirmed and fixed; `lua_eval` mid-run refuted and pinned by a test; the sibling's dead `x_hit_q` removed and its ungated `nt_ovr` / IRQ refuted as unreachable and documented at the site | (#624, #69 review) | v3.5.1 |
| `T-TAS-PROJECT-DECODE-BOUND` | A `.rnmproj` is bounded at 1 GiB on read and write since v3.5.1, but its DECODED size is not: `TasEditor::load_rnmproj` expands each five-byte frame record into a `FrameInput` and builds an `ExtraInput` vector, so a valid project near the bound can need several GiB (`CodeRabbit` on #630). Not a regression (before v3.5.1 the load read the file unbounded). Bound the aggregate decoded allocation from the header's record counts before allocating, or keep the log in its compact form. Gate: a synthetic project whose declared counts exceed the decode budget is refused before allocation, and a real large project still opens. **DONE v3.6.1**: a 1 GiB decoded budget (`RNMPROJ_DECODE_BUDGET`) charged from every log's and marker list's count before decoding, across the main log and all branches | (#630 review) | v3.6.1 |
| `T-MISTER-PAL-MMC5-PRERENDER` | The MiSTer core's MMC5 opens its fetch window (`rwin`) and computes the split row (`sl_tick`, `sp_ysum`) against scanline 261, NTSC's pre-render line, but PAL and Dendy pre-render on line 311 (Copilot on sibling #71, v3.6.0). Pass the region's pre-render line through `nes_top` and `cart` to `mmc5.sv`, together with `T-MMC5-WINDOW-END`'s change to the same window. Gate: an MMC5 split stimulus on PAL and on Dendy, goldens from the oracle's PAL / Dendy export. **DONE v3.6.1**: `line50` through `cart` to `mmc5.sv`; stimuli `mapper5windowpal492` / `mapper5windowdendy493`, bus and frame gates, mutant W2 caught | (sibling #71 review) | v3.6.1 |
| `T-MISTER-REGION-SAVESTATE` | Save states and rewind captures are not tied to the region they were made in: the header checks only the build layout (`ss_fingerprint`), and `region_run` is excluded from console state, so a state saved under PAL loads under NTSC with PAL counters and APU periods; and a region change during a save or capture resets the console's scan chain while `u_ss` keeps shifting, which can scramble the capture (Codex and Copilot on sibling #71, v3.6.0). Record and check the region in the header, invalidate the rewind ring on a region change, and route the change through the save engine's cancellation path. Gate: a scenario that saves under PAL, switches to NTSC and is refused, and one that switches mid-capture. **DONE v3.6.1**: the header's bits 31:30 carry the region (`ld_region`), the fingerprint format moved to 2, a region change holds `cart_change` until the engine is idle; `ss-engine-gate` case 10 and `emu-hps-gate` steps 9-10, mutants caught | (sibling #71 review) | v3.6.1 |
| `T-MISTER-FITTER-PRESSURE` | The MiSTer core's timing margin has thinned to where a seed sweep can come up empty (v3.6.0 release, 2026-11-04). At BUILD_DATE 261104, on RTL identical in logic to the cut's, the pinned seed 4 went from closing off-die at +0.118 ns (261028) to -0.273 ns: no seed in 1-8 closed off-die, and of 16 only 10, 14 and 15 closed both builds (shipped at 15: off-die +0.186 / +0.078, on-die +0.354 / +0.114). Nearly every miss is setup in the framework's HDMI scaler clock (`pll_hdmi` counter[0], the ascal path, slow 1100 mV -40 C), not in the core. The fit is 75-76% of ALMs on both builds and 65% of block-memory bits (470 of 553 RAM blocks) on-die, while `RustyNES.qsf` still justified `OPTIMIZATION_MODE "Aggressive Performance"` with a stale 53% / 12% figure (corrected at v3.6.0; its off-die ALM count reads 31,920, a sweep compile, against the release compile's 31,928). Measure, on one RTL and date, Aggressive Performance against Balanced / High Performance Effort, with and without `FITTER_EFFORT "STANDARD FIT"`, over seeds 1-8 on both builds, and record the closing-seed count and median worst setup for each; also look at what in the on-die build fills the M10K blocks. Gate: the qsf states the measured comparison and the chosen settings, and an eight-seed sweep closes both builds at a majority of seeds, or the ticket records why that is not achievable without RTL changes. **Result (v3.6.1, PARTIAL):** measured and recorded in the sibling `RustyNES.qsf`; the setting moved to High Performance Effort + STANDARD FIT, which closed on-die at 5 of 8 seeds and off-die at 3 of 4 on v3.6.1's RTL at 261105 (Aggressive Performance: 0 of 4 off-die). The majority gate did NOT hold one release later, on either of v3.6.2's two RTL revisions at 261107. On the first (sibling `590555b`) seeds 1, 2, 5 and 7 failed both builds and seed 3 closed both (on-die +0.319, off-die +0.030; that sweep stopped there by the maintainer's decision). On the release RTL (`7bfc8c1`, after the fourth save-engine race was fixed) seed 7 is the only seed of 1-8 measured closing both (on-die +0.262, off-die +0.100), seed 3 misses on-die (-0.080), and seeds 5 and 6 close on-die and miss off-die (-0.276, -1.136): one changed RTL line moved seed 7's off-die setup by +0.564 ns. The M10K question was not looked at. Open for the next fitter-sensitive release, **which is v3.7.0** (FDS adds RTL) **v3.7.0 measured, still PARTIAL** (sibling `93411b2`): at seed 7 with the FDS, the off-die build closes (+0.195 / +0.116 ns, 31,201 ALMs) and the on-die build, which carries no FDS, misses setup by 0.044 ns on the HDMI PLL clock (TNS -0.077). The M10K move was not needed. The release seed sweep decides the seed; the cause of the per-line seed swings is still unexplained **v3.7.0 release sweep: still PARTIAL, and worse** (sibling `c0bba2c`, `RustyNES.qsf`): at BUILD_DATE 261111 on the release RTL the on-die build, which carries no FDS, closed at none of seeds 1-8 (seeds 4-7 within -0.089 ns), where v3.6.2's RTL closed it at five; the off-die build closed at five of eight. Of seeds 1-16 only 11, 12 and 15 closed both, and 15 shipped (off-die +0.226 / +0.078, on-die +0.399 / +0.116); the worst path in both is the framework's HDMI scaler clock (`pll_hdmi`). After the sibling's v3.7.0 review fixes (`0635bd5`), the 261112 sweep (running on 2026-11-12, worktrees `RustyNES_MiSTer-wt-v370-q-{on,on2,off,off2}`) had, on the raw Quartus logs of its twelve finished compiles (seeds 1-3 and 5-7 of each build; not yet through `check_timing`), one that closes: on-die seed 5 (+0.172 setup). The other on-die seeds miss setup by 0.031 to 0.422 ns; every finished off-die seed misses setup (by 0.143 to 0.233 ns), or at seed 3 hold (-0.723 ns). **Moved to v3.8.0 as its entry item** (`plans/v3.8.0-plan.md`, row E1), with `T-MISTER-VRAM-M10K`, before Phase F4c adds RTL. **v3.7.4 measurements:** wave 4 (sibling #88, BUILD_DATE 261212, seeds 1-6) closed the off-die build on seed 4 only, five of six missing on `pll_hdmi`; wave 5 (sibling #89, 261213, seeds 1-12 on both builds) closed both builds on seeds 6 and 11 only, and pinned 11 (off-die +0.106 / +0.117 ns at 33,536 ALMs, 80%; on-die +0.119 / +0.113 ns at 30,126, 72%), with off-die seeds 3 and 4 now missing on the console clock (`emu\|pll`), not only `pll_hdmi`. The cause of that shift is not established: between the two fits `cart:u_cart` grew 21 ALMs and `nes_top:u_nes` 471, and the per-seed evidence kept only summary reports. Antigravity's idea on sibling #89, for the next RTL change and unmeasured: latch a 1-bit `m180_oversize` flag at load rather than compare `prg_16k_banks > 8` combinationally ahead of the PRG slot mux **v3.8.0: the gate is met** (E1, sibling #93, `0776530`, merged there and not yet released). With the nametable in block RAM (`T-MISTER-VRAM-M10K`) an eight-seed sweep at a build date pinned to 261218 closed each build at seven of eight seeds and both at six; v3.7.4's closed them at four and five of twelve, and both at two. The mean worst setup over seeds 1-8 went from -0.108 to +0.291 ns on-die and from -0.197 to +0.247 ns off-die. ALMs fell from 72% to 57% on-die and from 80% to 63-67% off-die. Each build now has a seed pin of its own (1 on-die, 8 off-die, for the study). The two misses left are on the framework's HDMI clock, and the spread from seed to seed (0.53 and 0.78 ns) is unchanged: the whole distribution moved up. `AUTO_SHIFT_REGISTER_RECOGNITION OFF` helped at the three seeds tried and is recorded, not adopted. The sweep was a study; the v3.8.0 RTL, with four more features, gets its own at the release gate | (v3.6.0 release) | v3.6.1, continued v3.7.0; v3.8.0 (**done**, sibling #93; the release sweep decides the seeds) |
| `T-NETPLAY-UI-SYNC-FLAKE` | **Closed in v3.6.0.** `netplay_ui::tests::three_players_from_the_ui_stay_in_sync` failed twice on CI's macOS runner (run 41705170666, 2026-11-03: "peer 1 differs from the host at frame 13") and passed on its third attempt, on main's v3.5.1 rerun, on every other platform and in 89 netplay-only plus 24 full-suite local runs. Cause, a real desync rather than the harness: every frontend calls `RollbackSession::add_local_input` once per tick with the buttons held on that tick, and a tick on which `advance` stalled leaves `current_frame` in place, so the next call named the same frame again; the session overwrote its own cell and sent the new value while each peer had kept the first. Only a stalled tick with changed buttons hits it, which on loopback means a slow runner. Fixed in the session: the first local input recorded for a frame is final, as a remote one already was. Gate: `mesh_sync::a_stalled_tick_does_not_re_author_the_local_input` (2 and 3 peers, 14-poll latency against an 8-frame window), which desyncs at frame 60 without the fix | (v3.6.0 CI) | v3.6.0 |
| `T-MMC5-WINDOW-END` | The MMC5's background-fetch window (`render_window` in `m005_mmc5.rs`, `rwin` in `mmc5.sv`) opens at each rendered line's dot 0 and closes only on `notify_vblank()` (`CodeRabbit` on #630, v3.5.1). Two consequences for v3.5.1's outside-rendering gate: a `$2007` access on post-render line 240 with rendering on can still take the split or extended-attribute substitution, and on a frame where a `$2002` read suppresses the VBL flag the PPU skips `notify_vblank()`, so the window stays open through that vertical blank. The page-faithful in-frame flag already drops a few dots into line 240 (the three-idle-M2 rule in `notify_cpu_cycle`); close the window there too, in both cores, and keep the PPU's mapper notification independent of the CPU-visible flag. Gate: a stimulus with a `$2007` read on line 240 and one after a suppressed VBL, expected values from the page, passing in both cores; the change must leave every committed frame and golden as it is, or raise the epoch. **DONE v3.6.1**: the window also closes on the idle rule with rendering on, and `notify_vblank` / `o_vbl_set` fire on every frame; MiSTer stimulus `mapper5window491`, oracle unit tests; on the way the oracle's pre-render split row (`scanline < 0` never held) was fixed too | (#630 review) | v3.6.1 |
| `T-RADRACER-COHERENT-COPY` | *Rad Racer* draws stray right-side tiles (line 139 in the sand, lines 107-139 at the horizon band) when its mid-scanline `$2006` copies land inside a background fetch group; the hardware does too (a 2012 nesdev report). **Built v3.6.2**: a per-game correction, on by default for the game's three dumps (headerless CRC32 `8B9D3E9C`, `654F4E90`, `02589598`) and switchable off, holds such a copy to the next group boundary (ADR 0051). Recorded in `.rnm` format 8, the netplay digest and the libretro options record. The MiSTer core does not implement it | maintainer, 2026-11-06 | v3.6.2 (**done**, ADR 0051; confirmed at v3.8.2, where the plan had listed it again) |
| `T-MISTER-REGION-RACE` | Three possible races in the MiSTer save engine on a region change (Copilot on sibling #72, v3.6.1; reported, not yet confirmed). (1) `ss_region_hold` clears when the engine is idle while the clock switch (`clk_pending` / `clk_busy`) still holds the console in reset, so a Save in the same OSD update as a region switch may freeze and save a chain being cleared. (2) On a PAL to Dendy change there is no PLL switch, so reset releases while a load or save waits on DDR, and the engine may shift one chain bit before `cart_change` abandons it. (3) A request pulse emitted on the edge that sets the hold is ignored by the engine while the policy has already cleared it, so no `done` is reported; Copilot proposes holding `ss_claim` on `region_change` and the hold. The maintainer shipped v3.6.1's bitstreams as built (2026-11-06) and listed these as known issues. Confirm or refute each with an HPS-harness stimulus; fix each one confirmed, with its mutant caught. **DONE v3.6.2** (sibling `5b85e16`): all three CONFIRMED by the `emu-hps-gate` scenario `ssrace` before any RTL changed, on both builds. Unfixed: (1) the chain moved on 1,079 clocks while the console was in reset (1,077 off the die); (2) a running console's chain moved on 53 clocks over 300 PAL/Dendy changes (54 off the die); (3) the save queued on the hold's edge got no `done`. Fixed: the hold also waits for `clk_pending` and `clk_busy` low, it is a term of the console's reset, and `region_change` and the hold are in `ss_claim`; after, 0 / 0 / every request answered. Four mutants, each reverting one fix, all CAUGHT (on the die); fingerprints unmoved. **A FOURTH race, found in the release's own review** (Antigravity on sibling #73): the engine's `cart_change` lagged `region_change` by a clock while the console's reset took it at once, so a request under way took one live step against a reset console (a save at word 0 emptied the slot it should have kept). Fixed in sibling `6e824e8` as `region_change && ss_busy` (an idle engine still accepts a request issued the edge before; the first draft, `b45b8cb`, dropped it, caught by `ssrace` claim 3); `ssrace` claim 4 catches the original wiring (slot emptied at offset 12) | sibling #72, #73 | v3.6.2 |
| `T-MISTER-MMC5-IDLE-STIM` | A sibling stimulus for the MMC5 idle-count restart on a rendering re-enable inside post-render line 240 (sibling `2b8db87`): rendering off long enough to saturate `det_idle`, on again inside line 240 with `rwin` open, then a CHR-bank probe after three idle CPU cycles, and a mutant that removes the restart (Copilot on sibling #72). Until then only the oracle's `a_re_enable_without_fetches_still_closes_the_fetch_window` covers the rule. **DONE v3.6.2** (sibling `a9f2344`): stem `mapper5idle495` (off the die), rendering off from line 100 and on again inside line 240, then a CHR-set probe; mutant W3 (the restart removed) CAUGHT at cycle 295,377 | sibling #72 | v3.6.2 |
| `T-MISTER-NMI-VBL-EDGE` | The MiSTer core and the oracle take an NMI one instruction apart at one alignment (sibling `a9f2344`, found while writing `mapper5idle495`, 2026-11-06). The stimulus's first draft, which started rendering right after `_mmc5window`'s waits, matched cycle for cycle through 206,078, then the core read the NMI vector at 206,084 against the oracle's 206,088: the NMI was taken one `LDA` of the polling loop earlier, in the first frame after the NMI enable at 176,330, whose VBL poll saw the flag at 176,300. The 8x8 and 8x16 variants fail alike. One or two more frames of wait, or 20 more NOPs, and the two agree on every cycle, so it is the VBL edge against the CPU's NMI sampling at a sub-cycle alignment. The committed stimulus waits one more frame and so does not cover it; the first draft reproduces from `mkmapper.py` without that wait. Either core may be wrong, and a game that lands on that alignment would run differently. Gate: the first draft as a stimulus of its own; the side that disagrees with the documented NMI timing (`nesdev_wiki`, the blargg `vbl_nmi_timing` / `ppu_vbl_nmi` suites, which both cores pass) found and fixed, or the case recorded as undocumented with evidence **EXAMINED v3.7.0, not fixed** (sibling `57eaf4d`): the draft is now stimulus `mapper5nmivbl547`. The NMI arrives during a taken branch that crosses a page; the MiSTer core takes it at the branch's end and the oracle one instruction later. `CPU_interrupts` reads either way and both cores pass AccuracyCoin, so neither is changed. It runs off the die as an expected failure graded both ways, pinned to its first divergence. Moving the cross-page poll is the maintainer's decision. **CLOSED in v3.7.4:** the oracle side moved, from the wiki's `CPU_interrupts` (a page-crossing taken branch polls before C2 and before C4, and either poll takes the interrupt; wave 3D, #715), so the oracle now takes the NMI where the MiSTer core does (no RTL change), and `mapper5nmivbl547` passes off the die as an ordinary stem (sibling #87 and the wave 4 integration, #88) | sibling `a9f2344` | v3.7.0; closed v3.7.4 |
| `T-MOBILE-GAME-CORRECTIONS` | The Android and iOS apps have no switch for v3.6.2's per-game picture correction (ADR 0051): the core turns the *Rad Racer* coherent-copy hold on by default for the dumps `game_corrections` lists, the desktop exposes `[enhancements] disable_game_corrections` and libretro `rustynes_game_corrections`, and `rustynes-mobile` sets neither, so a phone or tablet always shows the corrected picture and can never show the console's own. Add the option to the UniFFI bridge and both apps' settings, carried in movies and netplay as the desktop does (the field is in `HardwareOptions` and `.rnm` format 8). Gate: a bridge test that loads a listed dump with the option off and gets the uncorrected frame, and the option in each app's settings screen **DONE v3.7.0** (`c4714847`, `3111e06d`): `set_game_corrections_enabled` in the bridge and a settings switch on both apps; the bridge gate matches a bare core over all 1,101 frames of the *Rad Racer* run, with the dash on 0 frames with the correction and 56 without | (v3.6.2 post-release) | v3.7.0 |
| `T-MISTER-DOWNLOAD-GO-DROP` | The MiSTer save engine's `cart_change` takes `rom_download` unqualified, while v3.6.2 qualified the region change with `ss_busy` (sibling `6e824e8`) so an idle engine still accepts a request the policy issued on the edge before. A ROM download rising on that exact edge would drop the request with no `done` (Antigravity on sibling PR #73, round 3). Declined for v3.6.2: such a request belongs to the cartridge being replaced, the policy already clears every queued request while a download runs (`ss_running`), nothing consumes `done` yet, and the change would have cost another set of release compiles. Decide whether both abort sources should obey one handshake; a stimulus aiming a download at the dispatching edge (as `ssrace` claim 3 aims a region change) would settle it. Same release, also deferred: `rtl/ppu2c02.sv`'s comment cites a shortened title for the attribute-read disclosure section of the sibling's `docs/provenance.md`, which does not match that section's heading (any `rtl/` edit after the release compile invalidates its timing reports) **DONE v3.7.0** (sibling `8fc569e`): a stimulus (`ssrace` claim 5) confirmed the drop; downloads now abandon only a request under way, on their own clock, and an idle engine sees them a clock later; the FDS image and BIOS loaders count as downloads. The old wiring's mutant is caught. The `ppu2c02.sv` citation is fixed in the same commit | (v3.6.2 sibling review) | v3.7.0 |
| `T-LIBRETRO-OPTIONS-V2` | Core Options v2 and float-audio negotiation, behind capability checks | ecosystem 3 | v3.6.0 (**done**, #631: Core Options v2 with the v0 fallback) |
| `T-LIBRETRO-CONSOLES` | Switch, PS Vita and 3DS investigated for the libretro core (D28) | LR-04 | v3.6.0 (**done**, #631: no-go recorded for Switch, PS Vita and 3DS) |
| `T-ANDROID-API37` | `ACCESS_LOCAL_NETWORK` for LAN netplay, lifecycle-safe background audio, `targetSdk` 37. **Built v3.6.0** (`LocalNetwork.kt`, `audioMayPlay`; JVM-tested by `LocalNetworkAccessTest`, mutants caught): LAN host and join ask first and start only on a grant; room-code play exchanges public addresses and is not asked for; audio only while the activity is started, no foreground service. On two API 37 emulators: the prompt, a refusal opening no socket, and a LAN session in game on both (run-sheet L1, L2). Device rows L1-L5 open | ecosystem 5 | v3.6.0 |
| `T-MOBILE-EXTRAS` | iOS box art, widget and external display; EQ and cheat DB on both apps; the live Kotlin TODOs (D24) **DONE v3.7.0** (`c4714847`, `3111e06d`), except zero-copy (`T-MOB-06-ZEROCOPY`). The Swift compiled in the iOS workflow's Simulator build (run 42950085751); no device has run it (run-sheet rows X1-X3, H1, F1, W1-W3, E1-E4) | MOB-07, MOB-08 | v3.7.0 |
| `T-MOB-06-ZEROCOPY` | The zero-copy framebuffer. UniFFI 0.33, which passes `&mut [u8]`, is in the tree, so nothing blocks it. **Judged in v3.8.2 (S4.17) and not taken:** two to three days, and it cannot be finished without a phone. The bridge half is small (`run_frame_into`, `sub_framebuffer_into`). The rest is ownership: both apps keep the array a frame returns, for save-slot pictures, screen capture, casting and pausing (`CpuFrame.kt`, `Capture.kt`, `Cast.kt`, `EmulatorCore.swift`), so a buffer written in place needs a pool of two or three with a clear owner each. What it saves is one 245,760-byte copy and one allocation a frame, about 15 MB/s; whether a player can notice has to be measured on a device first | MOB-04 | unscheduled |
| `T-MISTER-VRC7-OPLL` | The VRC7's OPLL FM synthesis on the MiSTer core (deferred from v3.5.0, maintainer, 2026-10-21, D15). v3.5.0 ships mapper 85 with banking, WRAM and IRQ, off-die only, and silent: the public documentation does not determine the modulation depth, the envelope steps, the sine/exponent table resolution and DAC curve, the tremolo depth, the LFO shapes, the key-on reset or the percussive release (the sibling's `docs/rung7-mappers.md`, F3b section, lists each with what the pages do say). The oracle's `opll.rs` is Provenance-headered, so rungs 1-3 first (documentation, the open Internet, a black-box comparison of the oracle's audio output) and rung 4 only through an ADR 0037 amendment naming the maintainer **Done (v3.8.0)** (released in the sibling's v3.8.0, 2026-12-21): six FM channels on mapper 85, off-die only, written from Yamaha's and the NESdev wiki's documents and from black-box measurement of the oracle. It equals the oracle over 887,675 samples of 128 register programs. Two departures follow the wiki and not the oracle of that day: `$E000` bit 6 silences the sound, and the level is 11 dB over the 2A03's square. On a VRC7 game the 2A03 is 6 dB quieter than on other games, to leave room. What no document states is listed as BestEffort in the sibling's `docs/rung7-mappers.md` | FB-12 | v3.8.0 (released) |
| `T-MOBILE-DISTRIBUTION` | Android developer verification, iOS signing, and the free store listings (D18) | MOB-02, MOB-03 | v3.9.x |
| `T-CABINET-OVERCLOCK-DECAY-STATE` | A Vs. DualSystem cabinet's save state does not round-trip byte for byte at CPU overclock x2 (found by the v3.6.0 libretro work; ignored test `a_cabinet_state_round_trips_byte_for_byte_under_the_overclock`): 64 bytes differ ten frames after a restore, the two consoles' 32 OAM-decay ages, each one higher. Cause, from `rustynes-ppu`'s snapshot: the ages are stored as `dot_counter / 3 - timestamp` and rebuilt against the live, unserialized `dot_counter`, so the integer division drops the counter's phase mod 3, and the overclock's PPU-less CPU cycles put save and restore at different phases. x1 and a single console at x2 happen to align. The decay model is off by default, so play is unaffected, but RetroArch netplay compares state checksums. A fix serializes the phase or keeps the decay clock in dots; either is a save-state or behaviour change in a Mesen2-derived region (`ppu.rs`'s Provenance header covers the decay model), so it is a decision, not a patch. **Decided 2026-11-08: store the full dot phase, with no snapshot-version bump** (the phase rides in two always-zero bits of the first decay age, so v3.6.x states still load; no epoch rise; the derived region keeps its attribution) **DONE v3.7.0** (`7b3cb690`): the test `a_cabinet_state_round_trips_byte_for_byte_under_the_overclock` is no longer ignored and passes | v3.6.0 libretro work | v3.7.0 |
| `T-SCRIPT-WS-BOUNDS` | Lua WebSockets (#624 review): the outbound queue (`script_host.rs`, `channel::<WsOut>()`) is unbounded, so a script that sends faster than the socket drains grows memory without limit; and `ws_thread` reports `open: true` before the handshake completes **DONE v3.7.6**: the queue holds at most 1,024 messages and 4 MiB, and drops what does not fit (`docs/scripting.md`). The handshake half did not reproduce: `open` was already reported only after it completed, now pinned by a test | closed-PR review sweep (#654, 2026-11-12) | v3.7.6 |
| `T-DUMPCHECK-UNESCAPE` | `dump_check::unescape` is quadratic in the input length (#624 review); the input is a user-chosen DAT capped at 64 MiB, so a pathological file stalls the check **DONE v3.7.6**: linear, with the old function kept in the tests as the oracle | closed-PR review sweep (#654, 2026-11-12) | v3.7.6 |
| `T-MCP-OBSERVE-NAMETABLE` | The MCP server's `observe` always reports nametable 0 (`rustynes-mcp` `session.rs:618`), whatever the PPU's base-nametable bits select (#624 review) **DONE v3.7.6**: it reports the table PPUCTRL bits 0-1 select | closed-PR review sweep (#654, 2026-11-12) | v3.7.6 |
| `T-HDPACK-REGULAR-FILE` | HD-pack loads (`rustynes-hdpack` `hdpack.rs`, `hd_audio.rs`) skip the regular-file check and per-file byte caps that v3.5.1 gave every other user-named read, so a FIFO in a pack hangs the load (#630 review) **DONE v3.7.6**: both loaders use the v3.5.1 reader, and folder files take the archive per-entry limit of 64 MiB; a pack archive itself has no size limit | closed-PR review sweep (#654, 2026-11-12) | v3.7.6 |
| `T-DEBUGGER-MMC5-SPLIT-PEEK` | The debugger's nametable view during an MMC5 vertical split shows the byte `ppu_peek` returns, which follows the per-tile CHR latches mid-line; the #630 reply promised this ticket and it was never filed **DONE v3.7.6**: the view draws the board's mapping whatever tile is in progress, the split's own table is a fifth choice, and mapper 163's view no longer latches A9. `ExGrafix`'s per-tile CHR banks and mapper 682's window split are still not drawn | closed-PR review sweep (#654, 2026-11-12) | v3.7.6 |
| `T-NSFRIP-TXS-RESERVE` | `nsf-rip`'s tracer loses the active call when a routine reserves stack space across `$00` with `TSX` / `DEX` / `TXS` (from `S = $02` to `$FE`): before a wrap a loaded `S` is taken as it stands, so `$FE` reads as a stack climbed past every call. v3.7.5 does the same. Telling it from `LDX #$FE` / `TXS` needs X followed from the `TSX`. Gate: a trace that writes the APU with the space reserved keeps the call. **Done in v3.8.2:** `S` is followed through `TSX`, X and A; `LDX #n` / `TXS` still abandons the call | CodeRabbit on #774 | v3.8.2 (**done**, #845) |
| `T-DEBUG-REVIEW-774` | Edge cases from the last reviews of #774, none worse than v3.7.5. NSF ripper: a `PLA` at the top of a fresh stack before a `JSR` leaves an abandoned call in the chain; repeated setup calls can outvote a driver seen in single calls; `pick_init` ignores an init that writes only `$4015`, still proposes one in RAM when a single call encloses the setup writes, and drops a ROM init when a repeated RAM helper wins (#778 review). Lua debugger: a stop handler that returns while an outer call unwinds is dropped; a handler that fails while a step completes lets the step run again; `f() + f()` on one line stops in the second call. Gate: a red test for each one taken | CodeRabbit and Antigravity on #774 | v3.9.x (carried again at v3.8.1: eight separate ripper and Lua-debugger cases, each needing its own red test; none is a small fix) |
| `T-FOUR-SCREEN-HOOKS` | **Done (v3.8.0).** Four-screen cartridges gave the PPU two nametables from v1.0.0 on: the PPU falls back to its 2 KiB of CIRAM unless the board answers `nametable_fetch` / `nametable_write`, and mappers 4, 99, 151 and 206 only reported four screens. The bus now holds the second 2 KiB for any such board (`docs/mappers.md`, "Four-screen boards"), pinned by `four_screen_tests` over every mapper number. The MiSTer core had the same fault (`T-MISTER-FOUR-SCREEN`: done in the sibling's v3.8.0) | PR #781 review | v3.8.0 (**done**, #784) |
| `T-GAMEDB-MIRRORING-206` | The game database cannot correct the mirroring of mapper 206 and 88, whose pages call it fixed, because `has_hardwired_mirroring` is `false` there (ADR 0031's safe default). **Measured for v3.8.0 and not changed:** of the 71 local dumps under 206 or 88, eight would follow a row that differs from their header, all eight with NES 2.0 headers. The table files 206 games as mapper 4, where its `Horizontal` is no statement about a solder pad. In seven of the eight the header says vertical and the row horizontal; of those, 6cfd47fd, 8c22d4ba and 9fd37ad1 lose text, a scoreboard or scenery under the row, and the other four showed no difference in 3,000 frames. Only 52b0729e is right in the table: its header lacks the four-screen bit and its walls are wrong. A fix may therefore trust the `FourScreen` value alone, only for an image whose own header says 206, by setting header bit 3 before the core parses it. Until then the player can choose `FourScreen` for it in the ROM Database editor (ADR 0031, addendum). Do not widen it: the table also says `FourScreen` for mapper 0, 4, 78 and 137 games that have two screens or that the wiki's list of four-screen games omits. An iNES 1.0 copy of the same image is rewritten to mapper 4 by its row and needs the bit as well. **Done in v3.8.2** for the one game the wiki names: the database gives its header the four-screen bit, and its older save states load. Nothing else was widened | four-screen PR | v3.8.2 (**done**, #843, epoch 15) |
| `T-MIRRORING-SETTING-HOSTS` | Android, iOS and the libretro core have no per-game mirroring setting, so a player there cannot give four screens to a cartridge whose header lacks the bit, as the desktop and the browser can since v3.8.0. Both hosts can call `rustynes_gamedb::set_player_mirroring`, which holds the rules (ADR 0031, addendum). For libretro: a core option, off by default, with four screens as its one other value; changing it must refuse or rebuild a running movie or netplay session as the other hardware options do. **Done in v3.8.2:** the core option `rustynes_mirroring` (`cartridge`, `four_screens`), recorded in every save state, and "Four screens (this game)" in the Android and iOS settings, kept per game | four-screen PR | v3.8.2 (**done**, #838) |
| `T-MISTER-FOUR-SCREEN` | The MiSTer core has the fault `T-FOUR-SCREEN-HOOKS` fixed in the oracle: `rtl/ines_header.sv` leaves header bit 3 unread and the PPU has 2 KiB of nametable RAM, so mappers 4 and 206 alias `$2800` onto `$2000` on a four-screen cartridge (`docs/rung7-mappers.md` there says "Four-screen is not built"). No golden stem uses a four-screen image, so the ladder cannot see it: the port needs a stimulus of its own. The core supports neither 99 nor 151 **Done (v3.8.0)** (released in the sibling's v3.8.0, 2026-12-21): two more M10Ks beside the console's nametable RAM, shown while the mirroring in force is the header's. Four stems, two pictures and a save-state gate of its own, eight mutants caught; they need goldens of an oracle with #784. Mapper 99 came with the Vs. System; 151 is in `T-MISTER-VS-BOARDS` | four-screen PR | v3.8.0 (released) |
| `T-MISTER-FDS-SAVE` | The MiSTer core matches the RustyNES whose Disk System saves failed with `ERR 24`. **Confirmed in simulation (2026-12-19):** on the RTL of v3.7.0 to v3.7.5 every save the real BIOS tried failed, and it damaged the disk: a byte too many was stored at the end of each block, and the next OSD opening wrote that disk to the game's `.sav`. The notes of v3.7.5 and v3.7.6 carry a warning and how to recover (delete the `.sav`). Port the v3.7.6 drive corrections (gaps, the controller's CRC, the motor, `$4024`/`$4026` while the disk registers are off). Gate: in co-simulation the BIOS's `WriteFile` answers 00 and the file is in the written image; then the README's claim about disk saves is true **Done (v3.8.0)** (released in the sibling's v3.8.0, 2026-12-21): the controller sends its CRC where that byte was stored. With the real BIOS on 15 disks, 16 saves failed before and all 16 answer 00 and read back now. A synthetic gate runs in the sibling's CI, and one with the real BIOS where it and the disks are present. The off-die ladder is 449 / 0 / 10 against goldens of v3.7.6's drive; no hardware has run it | found for v3.7.6 (#776) | v3.8.0 (released) |
| `T-MISTER-NSF` | FB-14: NSF playback on the MiSTer core, on both builds. **Done (v3.8.0)** (released in the sibling's v3.8.0, 2026-12-21): the OSD's *Load NSF*, a player written from the NESdev wiki, one screen of text, the header's play rate, bank switching, and each expansion chip the build has. A PAL tune runs on the PAL console. Refused with a message: NSFe, and the NSF2 features that change playback (`T-MISTER-NSFE-NSF2`). Save states are off while a tune is loaded | FB-14, the v3.8.0 plan | v3.8.0 (released) |
| `T-MISTER-NSFE-NSF2` | NSFe files, and NSF2 tunes that need the timer interrupt, a non-returning INIT or no PLAY, on the MiSTer core. The NSF player refuses both with a message. Gate: one tune of each kind plays as the oracle plays it, or the departure is recorded | `T-MISTER-NSF` | unscheduled: a release after v3.8.2, not named yet (maintainer, 2026-12-26) |
| `T-NSF-PLAY-RATE` | Four places where the oracle's NSF player departs from the wiki's `NSF` page, found while the MiSTer core's player was written (sibling ledger 3.152). (1) A play period within 2 CPU cycles of an NTSC frame is played at the frame rate, not at its own (`Nsf::nonstandard_play_period_cycles`). (2) A PAL tune is called at 50 Hz on the NTSC console, so its pitch is the NTSC clock's. (3) Work RAM is not cleared before INIT, as the page asks. (4) `$5FF6` and `$5FF7`, which bank an FDS tune's `$6000-$7FFF`, are not built. The MiSTer core follows the page in all four. Gate: a red test for each one taken; (1) and (2) change what existing files play, so they need an `EMULATION_EPOCH` rise. **DONE v3.8.0**, all four, under epoch 14, which v3.8.0 already has. With them: a long PLAY is not entered twice, `$4015` and the banks are set before every INIT, the MMC5's and FDS's read ports answer, and a save state keeps the expansion chips (`docs/mappers.md`, "NSF player"). Not built: NSF2's non-returning INIT and IRQ | the MiSTer NSF player (2026-12-19) | v3.8.0 (**done**) |
| `T-MISTER-VS` | FB-15: the Vs. UniSystem on the MiSTer core. **Done (v3.8.0)** (released in the sibling's v3.8.0, 2026-12-21): the nine PPU types the NES 2.0 header names, the four 2C04 palettes, four screens, 2 KiB at `$6000`, eight DIP switches, coin and service, with mapper 99 on the headline build and the cabinet around mappers 1, 2 and 206 on both. 238 ALMs by `quartus_map`. An iNES 1.0 dump names no PPU, so the player chooses it in the OSD | FB-15, the v3.8.0 plan | v3.8.0 (released) |
| `T-MISTER-VS-BOARDS` | The Vs. System boards the MiSTer core refuses: mappers 67, 75 and 151, and the DualSystem (two consoles in one cabinet, refused when the header says so) | `T-MISTER-VS` | unscheduled: a release after v3.8.2, not named yet (maintainer, 2026-12-26) |
| `T-MISTER-VS-PROTECTION` | The few Vs. games with a protection chip, on the MiSTer core | `T-MISTER-VS` | unscheduled: a release after v3.8.2, not named yet (maintainer, 2026-12-26) |
| `T-MISTER-VS-GUN` | The Vs. System's light gun on the MiSTer core. It is another device than the Zapper the core has | `T-MISTER-VS` | unscheduled: a release after v3.8.2, not named yet (maintainer, 2026-12-26) |
| `T-MISTER-WARM-RESET-CPU` | What the CPU and the APU keep through the console's Reset button (`CPU_power_up_state`: A, X, Y and the flags, S less three; the APU's `$4017` mode). The MiSTer core gives them their power-on values, which a program can see. The PPU's half, V, OAMADDR and the vertical-blank flag, was released in v3.8.0 (sibling ledger 3.146). Gate: a reset scenario that reads each back, with a mutant | the MiSTer warm reset (2026-12-19) | v3.8.2 (**done**: sibling #107; all eight of blargg's reset ROMs pass, five did before; sibling ledger 3.171) |
| `T-MISTER-M001-SUB7` | Mapper 1 submapper 7, the KS-7058, on the MiSTer core: it keeps the header's nametable arrangement, where the core lets the MMC1 register set it. RustyNES has it since v3.8.0 (#781) | #781 | v3.8.2 (**done**: sibling #107; stem `mapper1sub7629`) |
| `T-MISTER-BAND-LIMITED` | FB-17: a band-limited output stage for the MiSTer core. **Done (v3.8.0)** (released in the sibling's v3.8.0, 2026-12-21): an OSD option on both builds, off by default, flat to 20 kHz and 80 dB down from 28 kHz, written from documentation with its tolerances committed before the RTL. The aliases of the highest pulse tones fall from about -25 to -75 dB. No hardware has played it; a spectrum capture at the hardware release decides the default | FB-17, the v3.8.0 plan | v3.8.0 (released) |
| `T-DAP-DEFERRED-BP-RACE` | A 6502 breakpoint the client removes at a Lua stop can stop the machine once more: the removal is queued, and if the frame the Lua callback ran after ended exactly on that address, the engine reports the breakpoint before the server has applied the removal. At any other address the queue is drained first. v3.7.5 does the same. Gate: the removal applies before the breakpoint is looked at. **Done in v3.8.2** | CodeRabbit on #774 | v3.8.2 (**done**, #845) |
| `T-DAP-STACK-DEPTH` | The debugger orders two values of the 6502's `S` without knowing whether the stack wrapped between them, and takes a difference of 240 or more for a wrap (`climb` in `rustynes-dap`'s `engine.rs`). A single function with 240 bytes on the stack is then misread, and so is a wrapped stack that grew by more than 16 bytes. Following `S` per instruction would settle it, as `nsf-rip` does, but the engine runs whole frames between stops. Gate: a 250-byte descent and a 100-byte push across the wrap both keep the caller. **Done in v3.8.2:** the engine follows `S` through every instruction, from the core's trace ring, with the ripper's follower (`rustynes_core::stack_follow`). Limit: a `TXS` across the wrap in a bank switched out within the same run can be misread (`docs/dap-debugger.md`) | CodeRabbit on #774 | v3.8.2 (**done**, #845) |
| `T-MMC5-SPLIT-PREFETCH-ROW` | During an MMC5 vertical split, screen columns 0 and 1 are drawn one scanline late: `fetch_nt` passes `bg_split_state` the line the fetch is made on, and those two tiles are fetched at dots 321-336 of the line before (the pre-render line already passes 0). The wiki gives the split "a separate v-split scanline counter" without saying at which fetch it advances; if it advances with the in-frame detection, after those two fetches, this is what the chip does. Needs a source or a hardware capture, and moves frames and the MiSTer goldens if it changes. That `$5104` modes 2 and 3 disable the split, which the wiki does state, is fixed in v3.8.0 (`T-MMC5-SPLIT`, #782). **Looked at for v3.8.2 and held** for that reason | found by the v3.7.6 nametable-view test | needs a hardware recording |
| `T-DAP-REVIEW-631` | Nine #631 findings left open: the S-register wrap in `nsf_rip` and the debugger, `nsf_rip`'s call-chain ids, GDB `vCont`, GDB SIGINT with `swbreak`, Android audio focus, two iOS `DurableWrite` items, the stems error paths, and the dap-fixture churn (each listed in the #631 sweep comment) **DONE v3.7.6**: all nine hold and are fixed. The Android audio-focus and iOS changes are checked by reading and by the iOS source audit only; neither app was built | closed-PR review sweep (#654, 2026-11-12) | v3.7.6 |
| `T-MISTER-CLOSED-PR-SWEEP` | The sibling findings the sweep recorded on MiSTer #64-#73 (each PR's sweep comment lists them with locations on `a18f191`): among them `want_cap` held on a collision (`emu.sv`), FME-7 WRAM without a battery bit, mapper 21 submapper 0 ignoring VRC4's W bit, `key_alt` stuck across the OSD, `pll_region` S_DONE_WR's guard, six F3b module gates absent from hosted CI, and `ss_mutations.json` R1 no longer applying | closed-PR review sweep (#654, 2026-11-12) | v3.8.2 (**done**: sibling #107; sibling ledger 3.172 and 3.173) |
| `T-MISTER-FDS-SIDE-BOUND` | The MiSTer FDS drive wrote past a side's end: through the next side's bytes in SDRAM, then wrapped at 65,536 onto the side's own start; the OSD could select a side the image lacks; a headered download of under one side was accepted. Known issue in the v3.7.0 bitstreams. **FIXED on sibling `feat/v3.7.1-fds-fixes` `0db3130`** (the documented end-of-head: ready drops and the head re-seeks; a missing side is no disk; under 65,500 bytes refused), `emu-hps-gate` fds claims 12-14, each red first. **Corrected 2026-11-14 (`1dca747`):** the re-seek with the motor held matched neither the pages nor the oracle; the drive now stops at the side's end, `$4030.D6` (end of head) rises, and nothing more is stored until a motor restart (maintainer's choice, "bound fix + D6"; probes `fdsprobe551`/`fdsprobe552`, claim 18). The off-die save-state fingerprint moves D4E792FE -> 6C9E7051, so v3.7.0 off-die states are refused | Antigravity on sibling #74 (2026-11-12) | v3.7.1 |
| `T-MISTER-FDS-DIRTY-RESET` | The FDS disk's dirty flag cleared on the console reset, so a disk write followed by a reset before the OSD opened was never saved. Known issue in the v3.7.0 bitstreams. **FIXED on sibling `feat/v3.7.1-fds-fixes` `2df4f50`** (`fds_save` keeps its own sticky copy in the system's reset), `emu-hps-gate` fds claim 11, red first. `save_ctl`'s `bram_dirty` shared the reset, so a cartridge's battery save was lost the same way in every MiSTer release: **FIXED** on the same branch (`039c7a6`) with the same sticky copy (the `blargg` scenario now holds the console in reset across the OSD open; red on the old RTL) | Antigravity on sibling #74 (2026-11-12) | v3.7.1 |
| `T-MISTER-FDS-SAVE-ABORT` | `mounted_ok` outlived a cartridge change, so an FDS loaded later with no mount of its own could be saved into the previous image's vdisk: **FIXED** (`2df4f50`, claim 9 reworked, red first; safe because every load through the `FS3` entry remounts, `user_io.cpp`; MGL and boot autoload not verified). FDS RAM writes also wrote `cart.sv`'s PRG-RAM and set `bram_dirty`: **FIXED** (`ram_writable` gated by `!is_fds`; the first check was blind, a $6000 write added to `fdshpsread` made it see the defect). The BIOS-download hang is **REFUTED**: `host_req` is held as a level and the reset clears the port's `h_done`, so the request is served again (claim 10, landing the download with a request out, passes on the unchanged RTL; its `h_done` mutant fails it); withdrawn from both v3.7.0 release bodies and the sibling README on 2026-11-12 | Antigravity on sibling #74 (2026-11-12) | v3.7.1 |
| `T-MISTER-FDS-DRIVE-EDGES` | Drive edge cases Antigravity raised on sibling #74 (2026-11-12). **FIXED on sibling `feat/v3.7.1-fds-fixes` `347c8c3`**, each settled by a run: a write continued from a read paused inside a block dropped 8 of its 19 bytes (now ends at `$4025.4`; claim 15); a program holding the drive enabled with the motor stopped hung a `.sav` load and a write-back (the host port is free while the motor is stopped, which stores nothing; claim 16); the write clock ran through a restart's re-seek at a stale offset (it waits for ready; a restart with the head at the start is ready at once; bus stems `fdsprobe528`/`fdsprobe527`, the oracle's behaviour on points the pages leave open, maintainer's choice 2026-11-13). `crc_err` is unreachable with `.fds` images; the eject counter was not needed. The "gate gap" here said `fdsedge550` compared only /IRQ rises; it is bus-gated, and its program reads block 3 back for only 16 bytes (corrected 2026-11-12) | Antigravity on sibling #74 (2026-11-12) | v3.7.1 |
| `T-MISTER-FDS-RAW-STREAM` | The oracle's FDS side is a raw stream built from the image's blocks at load (block, CRC, 100-byte gap; 121 since v3.7.6, where a write can also extend it), ending about 100 transfers (read) / about 200 (write, uncharacterised) after the ORIGINAL last block; the `.fds` zero fill is not part of it. The MiSTer core keeps its 65,500-byte side (ledger 3.138, maintainer 2026-11-14). Model it, or settle it on hardware (`T-FDS-WIKI-DIVERGENCE`). Evidence: `salvaged/evidence/v3.7.1-fds-side-end/`. **Also (CodeRabbit on #742, recorded at the v3.7.4 docs sweep):** until v3.7.6 the oracle rebuilt the wire from the saved raw side on every state load, so a write that landed only on the wire (a CRC or gap position outside the side's blocks) was lost across a save and restore. That half was the oracle's and is closed: FDS state version 6 restores the written wire (`T-FDS-STATE-WIRE-EDITS`). What is open here is the MiSTer side alone **Done (v3.8.0)** (released in the sibling's v3.8.0, 2026-12-21): the head's place is counted on a wire of 72,300 bytes, with 121-byte gaps and 4,902 bytes before the first block. A write ends where the oracle's does, to the cycle, and a read 100 bytes after the last block (stems `fdsgap572`, `fdstrail574`). What stays a departure is recorded in the sibling's ledger 3.138: its medium is the image's blocks, not the bytes that went by | measured 2026-11-14 (sibling #77); #742 review | v3.8.0 (released) |
| `T-MISTER-SAVE-XFER-ACROSS-LOAD` | `save_ctl.sv` lets a battery write-back (`S_SAVE`) or load (`S_LOAD`) already under way run across a cartridge download (`abort`) and the next mount (`mount_now`). `fds_save.sv` stops one instead. If `Main_MiSTer` mounts the new cartridge's `.sav` on vdisk 0 before serving the rest of a pending write, the old game's remaining blocks land in the NEW game's file. A load in flight can also write the old file into the new cartridge's running PRG-RAM, and a switch to an FDS image cuts `save_ctl` off the vdisk mux for its 2^24-clock watchdog (`save_busy` holds save states and rewind for about 0.8 s). The window is the few milliseconds a write-back takes after the OSD opens. Every core-side remedy loses data in some case: abandoning a transfer leaves the old file half-written, and holding the download with `ioctl_wait` deadlocks unless the framework serves SD while it waits. Settle the framework's ordering on hardware, then choose. Found by Antigravity on sibling PR #77 (third round, on 15df0d0); not reproduced. The same round's three narrow suggestions ride with this ticket: guard `fds.sv`'s read-to-write handoff on `!sk`, so a read not yet started is not treated as mid-block; clear `spun` and `eoh` when the disk is ejected; and match `check_golden_provenance.py`'s `mkfds` fallback by stem before `bios_sha256`. **Added 2026-11-15** (Antigravity's fifth round on sibling PR #77, on `22747c0`; maintainer: ticket, merge #77), verified at the code where stated: (a) `fds.sv`: a write that reaches the side's end sets `eoh` but leaves `ph` in `P_DATA` (or the phase it was in), so a switch to READ without a motor restart takes `ph_rd = P_DATA` and `rd_byte = disk_q` at `side_base + 65500`, the next side's first byte, instead of `$00` (verified; the review's fix: `ph <= P_TRAIL` wherever a write sets `eoh`); (b) `save_ctl.sv`: `starting` and `S_IDLE` do not wait on `mount_now`, unlike `fds_save`'s `go`, so an OSD save requested on the very clock a mount with a file arrives starts `S_SAVE` and writes the old RAM into the newly mounted file before the load (verified); (c) `fds_save.sv`: a save start clears `dirty` and `disk_dirty`, and a size-0 mount (`!load_ok`) that abandons `S_SFILL`/`S_STX` leaves both clear with the modified disk still in SDRAM, so the unsaved writes are never saved (from the review; not traced). Gate for each: an `emu-hps-gate` or `save_ctl` claim that fails first, a mutant, both ladders. **v3.7.2 (2026-12-09), the riders built on sibling `feat/v3.7.2-fds-save-edges`:** (a) `f06ddc4`, `ph <= P_TRAIL` on both write paths that set or find `eoh` (fds claim 23); (b) `b34fd2b`, `starting` and `S_IDLE` wait out `mount_now` and `start_req` is kept for that clock (`save-gate` mount-race case); (c) traced in `f06ddc4` and real: a size-0 mount that abandons `S_SFILL`/`S_STX` raises `disk_dirty` again, so the next OSD opening writes the disk back whole (fds claim 27); the three suggestions: the `!sk` handoff to `P_SEEK` (claim 26), `spun` and `eoh` cleared while no disk is in (claims 24-25), both in `f06ddc4`, and `pick_fds()` by stem first (`0850090`, `check_golden_provenance.py` self-test). Each claim failed on the pre-fix RTL and caught its mutant, re-run independently on 2026-12-09; the ladders ran once on the merged v3.7.2 RTL (sibling `9e4e633`): on-die 356 / 0 / 4, off-die 428 / 0 / 12. **Not built at v3.7.2, and its confirmation still blocked on hardware (v3.7.4 built a simulation-tested mitigation; see the end of this row):** the headline, a write-back or load under way across a download and the next mount. Whether `Main_MiSTer` serves the rest of a pending write before it mounts the new `.sav` can only be measured on the board, and every core-side remedy loses data in some case; v3.7.4 wave 4 (KI-1) designs and tests a mitigation in simulation regardless, and only the board confirmation, with the choice it settles, waits for hardware | ticketed 2026-11-14 (maintainer: ticket, do not change in v3.7.1); riders built 2026-12-09 | v3.7.2: riders **DONE** on sibling `feat/v3.7.2-fds-save-edges` (merges with v3.7.2); headline: v3.7.4 wave 4 designs and tests a mitigation in simulation as known issue KI-1 (`archive/plans/v3.7.x/v3.7.4-plan.md`); only its confirmation on a board stays hardware-blocked (D29). **Simulation half done in v3.7.4 (sibling #84):** from the mount's edge `save_ctl` requests no further block, withdraws an untaken request and lets a block in flight finish, then loads the new file from block 0; a write-back cut short this way is not retried against the new cartridge (claim B6, `save-gate` case 11, mutants K1-K6 caught). That cuts a write-back as well as a load, where the plan's KI-1 row had proposed letting a write-back finish. **Maintainer decision (2026-12-14):** v3.7.4 ships that cancel-both behaviour as a known issue; the fix is `T-MISTER-KI1-WRITEBACK-FINISH`, with the next sibling RTL change, and this row keeps only the board confirmation |
| `T-MISTER-SYS-RESYNC` | Re-vendor the sibling's `sys/` (the MiSTer framework, MiSTer-devel/Template_MiSTer) from the pin `3ea1134` to upstream. Upstream is 5 commits ahead (9c8eadb framebuffer parameters in `emu_ports.vh`, afd7808 analog audio pins from registers, 5dda373 `yc_out` registers the sine values rather than their indexes, 76dd8f5 per-player force-feedback request in `hps_io`, e901a9f analog RT/LT input), touching 6 files (`emu_ports.vh`, `hps_io.sv`, `mcp23009.sv`, `sys_analog.tcl`, `sys_top.v`, `yc_out.sv`); none changes a licence line (checked for the REUSE work, sibling #79). `emu_ports.vh` is the `emu` module's port list, so the sync can change the core's interface, and `sys_top.v` changes every bitstream. Gate: `tb/sys_manifest.sha256` and `docs/sys-vendoring.md` updated to the new pin; `REUSE.toml`'s per-file `sys/` labels re-read against the new headers; Verilator lint and pin-check, `emu-hps-gate` and both ladders as before; a seed sweep with both builds closing timing. The YC-output and analog-audio fixes can only be confirmed on hardware (D29), and are recorded so. **Decided 2026-11-15 (maintainer: re-vendor if it does not break anything; scheduled after v3.7.1 ships, on its own branch, because the builds close timing at few seeds and a framework change can move that)** | sibling #79 review | v3.7.2: **DONE** on sibling `feat/v3.7.2-fds-save-edges` (`c57e878`, Template_MiSTer `3ea1134` to `d6324f2`: six upstream commits, seven files, `tb/sys_manifest.sha256` re-pinned, no licence line changed; `rtl/emu.sv` sinks the new `LFB_*` inputs and ties the force-feedback inputs to 0, no status bit or OSD entry changed). One seed-7 compile per build after it missed setup on the HDMI scaler clock inside unchanged `sys/` files (on-die -0.376 ns, off-die -0.139 ns; `47f01d4`), so the release cut's seed sweep had to close both builds: at BUILD_DATE 261210 seeds 1 and 5 of 1-6 closed both, and seed 1 ships (off-die +0.160 / +0.078 ns, on-die +0.198 / +0.051 ns; sibling `14d0ba6`), so nothing is reverted. The YC-output and analog-audio fixes can only be confirmed on hardware (D29) |
| `T-REUSE-FOLLOWUPS` | The non-blocking suggestions from the last review rounds of the licensing PRs, left for a small follow-up so they did not start another round (oracle #664, #665; maintainer rule: merge on green). (1) `provenance_record_audit.rs`: the effective annotation of a `// Provenance:` file must also list a `DoubleGate` holder, or an `aggregate` entry naming only the upstream holder silently drops the project's copyright (the `.rs` files carry no in-file copyright line). (2) `ci.yml` `ci-success`: check `needs.reuse.result == 'success'` explicitly, like `changes`. (3) Decide one convention for derived files' licence expressions: `palette_gen.rs` is `GPL-3.0-or-later AND ISC` while the MIT- and LGPL-derived files record their upstream licence only in `SPDX-FileComment`; either add `AND MIT` / `AND LGPL-2.1-or-later` to those or state why ISC is different. (4) `scripts/agy-review-selftest.sh` (oracle, sibling and the reviewer template): also assert `AGY_LOCK_WAIT` is at least one review's worst-case hold (retries x per-attempt cap + the pauses), not only that the sum fits `timeout-minutes`. (5) `AGY-REVIEWER.md` / the template README: say that 1860 s is sized for one review ahead in the queue, not two. **DONE v3.7.2**: (1)-(3) in the oracle (the `DoubleGate`-holder check and `every_derived_file_names_its_non_gpl_upstream_licence_in_its_expression`, each shown red on a planted entry; `ci-success` checks `needs.reuse.result`; MIT- and LGPL-derived files now `GPL-3.0-or-later AND MIT` / `AND LGPL-2.1-or-later`, convention in `REUSE.toml` section 3 and `docs/originality-and-provenance.md`). (4) and (5) were already in place before this row was worked: the oracle by #671, the sibling by its #81, and the reviewer template at its `02c3048` (`lock_verdict` with a must-fail 300 s case; "sized for ONE review ahead in the queue") | #664 / #665 final review rounds | v3.7.2: **DONE** (#697 for items 1-3; items 4 and 5 arrived with the reviewer re-sync, #671, and #697 runs the selftest in CI's `lint` job) |
| `T-PROV-BUS-MESEN2` | `rustynes-core/src/bus.rs` cited Mesen2 source (`NesControlManager::WriteRam`, `IRQSource::External`, `IsVsMainConsole`) while its `// Provenance:` header, §1 row and `NOTICE` entry named only TriCNES. Maintainer approved the audit 2026-12-12. **DONE v3.7.4** (docs/comments only, #735): header, §1 row, `NOTICE` and `REUSE.toml` now attribute Mesen2; the repo-wide scan is `docs/originality-and-provenance.md` §9 (open questions for the maintainer: `length.rs`, `cpu/src/bus.rs`, `hdpack.rs`, `nes.rs`, the snapshot files, `zwinder.rs`, `vs_db.rs` and others). Follow-up `T-PROV-OPEN-QUESTIONS`: the maintainer decides each §9 row (attribute under §1 or record under §3). Outside human review of the attribution is still recommended | the v3.7.4 provenance audit | v3.7.4 |
| `T-PROV-OPEN-QUESTIONS` | Decide each row of `docs/originality-and-provenance.md` §9: attribute under §1 (header, row, `NOTICE`, `REUSE.toml`) or record under §3 as consulted for documented behaviour. Check the TetaNES, BizHawk and MAME licences. **PARTLY DONE v3.7.4** (docs/comments only, #737): every row classified (derived / comparison / uncertain) and moved to §9 (the section Resolved in v3.7.4) except two; TetaNES (MIT OR Apache-2.0) and BizHawk (MIT) licences checked from their top-level licence files and attributed; `frame_counter.rs` and `unif.rs` headers extended. Remaining: `vs_db.rs` (MAME licence not established, escalated: `T-PROV-VSDB-MAME`) and the session-24 record in git history (`T-PROV-SESSION24-HISTORY`); the scan extensions are `T-PROV-SCAN-EXTEND`. **DONE v3.7.4** (#741): both remaining rows decided by the maintainer on 2026-12-13 and handed off (`T-PROV-SESSION24-HISTORY` done; `T-PROV-VSDB-MAME` partly done, its remainder in `T-PROV-VSDB-PENDING`); the scan extensions stay with `T-PROV-SCAN-EXTEND` | `T-PROV-BUS-MESEN2` | v3.7.4 |
| `T-PROV-VSDB-MAME` | `crates/rustynes-core/src/vs_db.rs` takes DIP defaults and PPU assignments from MAME `src/mame/nintendo/vsnes.cpp`. MAME's top-level `COPYING` gives the whole GPL version 2 and leaves per-file licences to file headers, which are source and were not read, so the file's licence (and its compatibility with GPL-3.0-or-later) is not established. Decide: establish the licence by a permitted route, treat the data as unprotectable facts, or re-derive it from another source. **PARTLY DONE v3.7.4** (the re-derivation pass; what still depends on MAME is carried by `T-PROV-VSDB-PENDING`) (#741; maintainer's decision 2026-12-13: re-derive from public documentation): all 57 values (19 rows x DIP default, PPU type, `dual_system`) checked against the NESdev wiki, John's Arcade's Vs. PPU list and the manufacturers' operator manuals, no emulator source opened; each row names its source; 37 sourced, 19 pending (kept), 1 differing and held back (TKO Boxing PPU: Data East's manual says RP2C04-0004, the row keeps RP2C04-0003; ignored red test). Sourcing table: `docs/originality-and-provenance.md` §9. Remainder: `T-PROV-VSDB-PENDING` | `T-PROV-OPEN-QUESTIONS` | v3.7.4 |
| `T-PROV-SESSION24-HISTORY` | `docs/audit/session-24-phase3-controller-strobing-2026-05-23.md` reproduces part of Mesen2's `WriteRam`; it left the tracked tree in `7aecf60e` (2026-06-13) and survives in git history and an untracked local copy outside git (annotated there v3.7.4, so invisible to clones). Decide whether anything more is needed for the history copy. **DONE v3.7.4** (#741): the maintainer decided on 2026-12-13 not to rewrite history; `docs/originality-and-provenance.md` §9 records that `4e1844f7` carries a verbatim Mesen2 (GPL-3.0-or-later) excerpt of `NesControlManager::WriteRam`, compatible with the project licence and deliberately left in place | `T-PROV-OPEN-QUESTIONS` | v3.7.4 |
| `T-PROV-RESAMPLER` | `crates/rustynes-frontend/src/resampler.rs` cites Mesen2 `SoundResampler.cpp` and ares `ruby/audio/audio.cpp` as "the same shape"; #737 classified it a comparison. **DONE v3.7.4** (#741): attributed on uncertainty at the maintainer's direction (2026-12-13): `// Provenance:` header, §1 row, `NOTICE`, `REUSE.toml` (`GPL-3.0-or-later AND ISC`); ares ISC confirmed from its top-level LICENSE | `T-PROV-OPEN-QUESTIONS` | v3.7.4 |
| `T-PROV-TETANES-MIT` | Record the maintainer's election of MIT from TetaNES's MIT OR Apache-2.0 dual licence. **DONE v3.7.4** (#741): confirmed 2026-12-13, recorded in §1, `NOTICE` and `REUSE.toml` | `T-PROV-OPEN-QUESTIONS` | v3.7.4 |
| `T-PROV-VSDB-PENDING` | The `vs_db.rs` values no public source was found for (13 DIP defaults, 6 `dual_system` flags; listed in `docs/originality-and-provenance.md` §9 "Still open"), and the held-back TKO Boxing PPU (Data East's manual: RP2C04-0004; row: RP2C04-0003; ignored test `tko_boxing_documented_ppu_is_2c04_0004`). The pending values, and the kept TKO value, are still MAME's (`vsnes.cpp`, licence not established), and the PPU types sourced only to the wiki's lists and John's Arcade, and the four `dual_system` flags sourced only to John's Arcade (Wrecking Crew and Balloon Fight, two rows each), are not shown to be independent of MAME. Find operator manuals for the pending games; decide the TKO value, which moves Vs. output (an `EMULATION_EPOCH` bump and a MiSTer golden re-export). **TKO decided for v3.7.4 (maintainer, 2026-12-13):** the row keeps RP2C04-0003, so no Vs. output moves in v3.7.4, and the manual's RP2C04-0004 stays pinned red by the ignored test `tko_boxing_documented_ppu_is_2c04_0004`; a later release may revisit it with the epoch rise and re-export it would need. **The 19 pending values are DONE v3.8.0** (maintainer, 2026-12-19, ADR 0055): 13 DIP defaults dropped to 0 (7 change), Mahjong's flag sourced, 5 flags at the default. Only the TKO value stays open | `T-PROV-VSDB-MAME` | the maintainer's call (TKO: kept for v3.7.4) |
| `T-PROV-SCAN-EXTEND` | Extend the §9 citation scan to multi-line citations, citations that name no emulator, and the whole `docs/` tree (carried from `T-PROV-OPEN-QUESTIONS`). **DONE v3.8.0:** `scripts/provenance/citation_scan.py`, its tests, the triaged list beside it, and a CI gate on every change, docs-only ones included. Its questions are `T-PROV-SCAN-QUESTIONS` | `T-PROV-OPEN-QUESTIONS` | v3.7.x |
| `T-FDS-WIKI-DIVERGENCE` | **Done (v3.7.6):** rows 1-10 each settled by a page, a test ROM or a hardware dump; nine fixed, row 4 already right (`docs/accuracy-ledger.md`, "The FDS batch"). Rows 11 and 12 unchanged. `EMULATION_EPOCH` went to 13 once for v3.7.6, with the output filter (#773), and these rows ship under that rise. The MiSTer core was already on the page's side in the rows it implements; its drive and registers follow v3.7.6's in `T-MISTER-FDS-SAVE`, and its FDS goldens are re-exported when v3.8.0's pin moves. The MiSTer FDS work (Phase F4b, sibling `cef0080`) compared the oracle's FDS outputs with the NESdev pages and found ten places where they differ. They are listed in the sibling's `docs/oracle-vs-documentation.md` ledger 3.137: `$4020-$402F` / `$4034-$403F` read `$00`, not open bus; `$4030.D3` always 0, not the `$4025.D3` arrangement; a block's CRC returns the bytes written to `$4024`, not the CRC register; the disk IRQ in write mode is unprobed; gain changes take effect at once, not only at wave position 0; master volumes 2/3, 2/4 and 2/5 are rounded; `$4087.6` force carry does not step every clock; the `$4089.7` hold stops the wave; `$4023.1` is ignored; wave-RAM reads return bits 7-6 = 00, not 01. The MiSTer core follows the pages, and the gating stimuli avoid every row, so neither core is checked there. Check each row against a public FDS test ROM or published hardware evidence before changing anything. Then fix the confirmed rows in one change with one `EMULATION_EPOCH` rise, and re-export the MiSTer FDS goldens. `fds.rs` is Provenance-headered, so each fix is written from the page, never by rewording the derived region. Gate: per row, a red test from the evidence, then green; unconfirmed rows recorded with the reason. **Decided 2026-11-08 (maintainer): a ticket for v3.8.0; v3.7.0 ships as built and names the divergence in its notes** **Two more rows, 2026-11-12** (sibling `b4eda18`, recorded in `3aef852`): the v3.7.0 review measured, by black-box bus trace against the pinned oracle `9c62143c`, two places the NESdev pages do not address. (11) A read resumed just before a run of `$00` bytes: the oracle passes over them, the MiSTer core delivers them. (12) A block overwritten from inside, then read back past its old length: the oracle returns the bytes as written with no CRC, the MiSTer core synthesises a CRC at the length the header gives. The maintainer chose option A (keep the MiSTer core's behaviour, record both, build neither); ledger 3.137 lists options A-D, what building each would take, and the trigger to reopen (a game or disk tool that reaches either case, or hardware evidence). Rows 11 and 12 belong to this ticket, but are not fixed by it unless that trigger fires | v3.7.0 MiSTer FDS (ledger 3.137) | v3.7.6 |
| `T-PROV-SCAN-QUESTIONS` | Decide the rows under "Found by the wider scan" and "Still open" in `docs/originality-and-provenance.md` §9 (the lines of `scripts/provenance/citation_reviewed.tsv` marked `open`): attribute, or record the reason. **DONE v3.8.0** (maintainer, 2026-12-19): the GeraNES ports, the JV001 chip and blip_buf's licence name (ADR 0054), then every other question (ADR 0055): what our text or plans name is credited, and the citations v2.3.0 reworded are restored. A second pass added the NSF player and other "follows X's approach" wordings, and seven frontend files whose GeraNES citations v2.3.0 reworded. No emulator source is opened, and no comment is reworded or removed before a decision. Still open in §9: the TKO Boxing PPU type | `T-PROV-SCAN-EXTEND` | v3.8.0 **v3.8.1:** one more question, commit `6ce5baa3`, answered by the maintainer on 2026-12-21: the postmortem has an addendum and four APU files are credited to Mesen2 on uncertainty (#812) |
| `T-PROV-GERANES-REWRITE` | Rewrite the GeraNES-derived boards from public documentation, without any emulator's source, one file at a time, so that a file can be GPL-3.0-or-later again. As we read the licences, two things hold the whole at version 3, GeraNES and the Game Genie tables from libretro-database (CC BY-SA 4.0), so for the whole those tables must also be replaced, or kept apart as data. 47 files: 25 with 63 boards (ADR 0054), and 22 credited on uncertainty, 13 of them in the frontend and netplay (ADR 0055) (of the boards, 28 and 111 are already rewritten, 132 and 185 in part). The maintainer decides when a file is done. Not planned for a release | ADR 0054 | unscheduled |
| `T-TEST-COVERAGE-PARALLEL` | `external_coverage_boot_smoke` (`crates/rustynes-test-harness/tests/external_coverage.rs`) is one `#[test]` that boots every staged commercial ROM in a serial loop, so it runs on one core: 6,493 s (about 108 minutes) of the v3.7.0 full release suite, while cargo runs test binaries one at a time and the other cores sit idle. Each boot builds its own `Nes`, and determinism holds per ROM, so the boots can run in parallel without changing a result: split the list across `std::thread::scope` workers (no new dependency), keep the per-ROM `catch_unwind`, and sort the combined failure list so the report stays deterministic. Snapshot names are already explicit, so they do not depend on the thread. Gate: on the full local corpus, the parallel sweep reports exactly the serial sweep's per-ROM results (the same snapshots, the same failure list, including a planted failure), and its wall time is measured and recorded. **Decided 2026-11-11 (maintainer): post-release, not in the v3.7.0 release PR** (changing a gate mid-release would mean re-running the suite to prove it). **CODE LANDED, MEASUREMENT PENDING** (maintainer 2026-11-11: write the code now, measure later): `parallel_map_ordered` + `RUSTYNES_COVERAGE_JOBS`, its ordering test mutation-checked; a smoke run on the 7 mapper-007 ROMs gave the same outcome and SKIP lines serially (53.2 s) and on 4 workers (17.0 s, on a loaded machine, so not a measurement). Still to do on a quiet host: the full-corpus serial-vs-parallel equality run with a planted failure, and the recorded wall times. **Slotted 2026-11-12:** v3.7.1 if the maintainer cuts it (`archive/plans/v3.7.x/v3.7.1-plan.md`), else v3.8.0 **DONE v3.8.0 (2026-12-19, on `65cc79ae`):** 955 staged ROMs, one changed baseline planted. Serial and 4 workers gave the same 8 skips, the same failure list (the planted one and nothing else) and the same output for it, byte for byte. Wall time 7,402 s serial against 1,573 s on 4 workers, 4.7 times. The host was shared, with a load average of 11-20 in the parallel run and up to 63 in the serial one, so that ratio flatters the workers; CPU time was 103 minutes against 109, so the threads add no work | v3.7.0 full-suite run | v3.8.0 |
| `T-MISTER-LADDER-PARALLEL` | The sibling's co-simulation ladder (`tb/regress.sh`, 2,621 lines) runs every stimulus in series, each one a single-threaded Verilator model, so a ladder uses about one core of twenty: the v3.7.0 off-die ladder was about 40% through after five hours. The models build in parallel (`-j 0`); only the runs are serial. First, time every stimulus and record the table. Then run independent stimuli from a job pool (`wait -n` or `xargs -P`), longest first, after every model is built; give each stimulus its own scratch and output paths; print each stimulus's output in registry order, so the PASS / FAIL / XFAIL tally and the log read exactly as before; and refuse to run beside a mutation harness, which rewrites the RTL. Also measure, and adopt only on evidence: `-O3 -march=native`, clang, PGO of the Verilated C++ (now `-O2`), and Verilator `--threads` (likely a loss on a design this small). Do not change `--x-initial`, which alters what an uninitialised register holds. `OBJCACHE=ccache` speeds rebuilds only. Gate: on both builds the parallel ladder gives the serial ladder's verdict for every stimulus, a planted FAIL included, and the wall times are recorded; the sibling's CI ladder adopts the pool too. **Decided 2026-11-11 (maintainer): post-release, not inside v3.7.0's ladder runs**. **CODE LANDED, MEASUREMENT PENDING** (maintainer 2026-11-11: write the code now, measure later): sibling branch `feat/v3.7.1-ladder-parallel` adds `LADDER_JOBS` (default 1, the serial path unchanged), per-gate SCRATCH, the first gate of each target in the foreground, per-ROM locks, ordered replay before TOTAL, barriers before the VRC6 audio copy and `sdram-budgets`, and the refusal beside `tb/mutate.sh`. Its functions, driven against a throwaway Makefile, gave a log identical to the serial one and 4.60 s against 1.57 s on 4 jobs. Still to do on a quiet host: the per-stimulus timing table, longest-first ordering, the full serial-against-pool verdict comparison on both builds with a planted FAIL, the build-flag measurements, and the CI ladder. **MEASURED 2026-11-12, PARTIAL** (sibling `ee28245`, README): both ladders ran through the pool (`89a0609` cherry-picked onto the review fixes' RTL `0635bd5` in a throwaway worktree) at `LADDER_JOBS=6`: on-die 356 / 0 / 4 in 1 h 25 min, off-die (`USE_SDRAM=1`) 425 / 0 / 12 in 2 h 51 min, golden provenance 295 / 0 in both, against about ten hours serial for the v3.7.0 off-die ladder. Every verdict, in order, equals the serial run of the same gates on the previous commit `fc81dd1` (355 / 0 / 4 and 421 / 0 / 12); the only differences are the gates `0635bd5` added. That is the maintainer's chosen comparison, not a same-commit one: the serial runs on `0635bd5` were stopped at his request. Still to do: a same-commit serial-against-pool run with a planted FAIL, the per-stimulus timing table and longest-first ordering, the build-flag measurements, and `ladder.yml` (a `jobs` input, default 6, and a timeout of about twice the pooled off-die run; it is 300 minutes now) **Still open on 2026-12-19:** the same three leftovers. The pool itself ran v3.8.0's ladders so far, at 8 and at 6 gates at a time (E1 and the Disk System branch) | v3.7.0 ladder runs | v3.7.1 (the pool and `ladder.yml`'s `jobs` input, sibling #76, with the same-commit pooled-against-serial equality on a planted FAIL); the per-stimulus timing table, longest-first ordering and the build-flag measurements: unscheduled |
| `T-MOBILE-FORENSICS-DEADLINE` | On the mobile bridge, a netplay session that ends on a checksum mismatch with desync forensics on stays in `netplay_ended`, its UDP socket and forensic buffers included, until `np_forensics()` produces a report or the host calls `np_leave()`. If the peer did not opt in or stops answering, nothing reclaims it. The desktop drops the ended session after `FORENSICS_DEADLINE` (10 s, `NetplayUi::tick_investigating`). Give the bridge the same deadline, so `np_forensics()` reports "no report" and releases the session once it passes. Gate: a bridge test where the peer never answers, which sees the session released after the deadline and the socket closed. Found by Antigravity on #646 (round 5) | v3.7.0 review (#646) | v3.7.1 (**done**, #659) |
| `T-CI-TESTROMS-LTO` | `test-roms` compiles about 55 release test binaries with the workspace's `lto = "fat"`, `codegen-units = 1`: 7 min 56 s of compile before about 12.5 min of tests (main run 43133040884), the critical path of every accuracy PR. A CI-only `CARGO_PROFILE_RELEASE_LTO` / `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` override changes no assertion, but may slow the tests by losing cross-crate inlining, sign unknown. Gate: the job dispatched twice with and twice without the override on a quiet day; adopted only on a consistent net gain in both pairs (`docs/agents/ci-and-release.md`, the 2026-11-12 cost audit, PR #650) | CI cost audit (#650) | **Measured and rejected in v3.7.2 (2026-12-09, #698).** `thin` (lto=thin, codegen-units=16) lost in both pairs: runs 48435638199 / 48440298672 job 1739 s against 1135 s, runs 48443358358 / 48446625441 1316 s against 1131 s, slower to compile and to test each time, identical 1,791 / 0 / 5. The `test_roms_profile` dispatch input and the build/run step split stay; table in `docs/agents/ci-and-release.md` (deferred from v3.7.1 on 2026-11-15) |
| `T-ACCURACYCOIN-RESYNC-2612` | Re-sync AccuracyCoin from `66e87112` (v3.6.2) to upstream `a4807f1` and pass every new or changed test in both cores (maintainer, 2026-12-09). **DONE v3.7.3** (#701): nine upstream commits, catalog unchanged (152 rows, every result address the same), 147/147 with no emulator change; the mirror and all 34 sub-test ROMs rebuilt from `a4807f1` (an unpatched build reproduces upstream's ROM byte for byte), `ppu-misc-2004-stress` retargeted from the `$2007` stress test it ran to `$2004 Stress Test` (`$048C`); epoch fingerprint one New, nothing Moved, so the epoch stays 10. MiSTer core: battery status bytes identical to the oracle on all 147 scored entries, the `$2004` sub-test passing on both builds, ladders on-die 356 / 0 / 4 and off-die 428 / 0 / 12 | v3.7.3 plan rows 1-4, 7-8 | v3.7.3 (#701; sibling v3.7.3, `ddd70fa` at the cut) |
| `T-CONFIG-BACKUP-NARROW` | A config backup already at 0644 kept that mode through rotation, leaving a RetroAchievements token readable by other local users (v3.7.2 review follow-up). **DONE v3.7.3** (#700): on Unix (off Unix the narrowing is a no-op, and backups inherit the directory's access), every existing backup slot is narrowed by each save that changes `config.toml` (a save of unchanged bytes touches no backup; group, other, execute, setuid, setgid and sticky bits cleared, nothing added) through an `O_NOFOLLOW \| O_NONBLOCK` descriptor and `fchmod`, so a symlinked slot is never followed; a slot that cannot be narrowed warns and does not fail the save; four of its seven tests fail on the previous code | v3.7.2 review | v3.7.3 (#700) |
| `T-DEPS-2612` | The dependency check against the current registries and the stale Dependabot branches of the closed #682-#686. **DONE v3.7.3** (#702): `ahash` 0.8.17, `cpufeatures` 0.3.2, `hybrid-array` 0.4.16 and `siphasher` 1.0.5, semver-patch lockfile updates only, no manifest changed; the four `dependabot/*` branches deleted | v3.7.3 plan row 6 | v3.7.3 (#702) |
| `T-MISTER-FDS-EOH-SEEK` | Antigravity's unverified finding on sibling #82: `fds.sv:887`'s write-mode E-rise rule (`if (ph != P_DATA \|\| sk) ph <= P_SEEK;`) does not exclude P_TRAIL, so past a side's end an E edge in write mode moves the drive to P_SEEK with no motor restart. **REFUTED v3.7.3** (sibling `4ba4dcb`, claim 28, stimulus first): the mechanism is real, the defect is not, because past the end of the side every reader of `ph` gives what P_TRAIL gives (every byte `$00`, `$4030.D6` set, not ready, the next side untouched, block 1 after a restart); the review's guard as a positive control changes no observed value, and the oracle at `41630c23` reads the same. No RTL logic changed. With it, the #82 deferrals: the inert `\|\| sk` / `!sk` guards documented (removing either leaves the whole `fds` scenario byte-identical), the two provenance `find` gates fail closed, claims 24 and 25 tightened; `fds-mutants` 3 of 3 caught | sibling #82 review | v3.7.3 (sibling `4ba4dcb`, `b8aa412`) |
| `T-CI-ANDROID-ONE-NDK` | Android CI compiles the same Rust three times per run: `kotlin-unit-tests` and `gradle-bundle` re-run cargo-ndk through Gradle's `cargoNdkBuild` after `cross-build` has built and uploaded the libraries (`docs/agents/ci-and-release.md`, PR #650). Feed the uploaded `.so` files to Gradle with a property that skips `cargoNdkBuild` and `uniffiBindgen`. Gate: one cargo-ndk build per run, the app and its JVM tests unchanged. **DONE in v3.7.1** (#651, `9cfc9f40`) | CI cost audit (#650) | merged #651 (`9cfc9f40`) |
| `T-CI-CACHE-PR-EVICT` | After #650 fixed the cargo cache, the oracle's Actions cache reached 103 entries and 9.42 GB of the 10 GB per-repository limit (2026-11-12), `main`'s `v1-rust-*` caches 117-908 MB each; PR-scoped caches therefore evict `main`'s warm ones. A `pull_request: closed` job deletes only that PR's `refs/pull/<n>/merge` caches | CI cost audit follow-up (2026-11-12) | v3.7.1 (**done**, #658) |
| `T-CI-MAIN-CACHE-SIZE` | `main` alone held 21 Actions caches, 9.86 GB of the 10 GB limit (2026-11-12, after every PR cache had been evicted), so any PR's caches evict `main`'s warm ones within hours whatever `T-CI-CACHE-PR-EVICT` does at close. Measure which keys are largest (the `v1-rust-*` caches were 117-908 MB each), then trim what they save (target dirs per job, duplicate keys) until `main` fits with headroom; record before and after. **DONE v3.8.0, the saving verified only from the sizes until the next release runs:** 2026-12-19, 32 entries and 10.737 GB, at the cap. Each release saved four entries of 2.75 GB that no later release ever found, and two weekly jobs saved 1.5 GB more; none of those jobs keeps a cargo cache now, nor do the seven libretro legs and the `no_std` build (1.27 GB, almost all registry crates they do not open). `main` then holds 9.47 GB, 1.27 GB under the cap. Numbers and the next levers: `docs/agents/ci-and-release.md` | `T-CI-CACHE-PR-EVICT` measurement (2026-11-12) | v3.8.0 (**done**, #787) |
| `T-LIBRETRO-NOTICES` | The libretro core ships without the licence and the third-party notices. The desktop archives carry `LICENSE` and `NOTICE` (release.yml), and since #664 so do the Android and iOS apps and the web site, but the core is built and distributed by the libretro buildbot from `.gitlab-ci.yml`, whose central ci-templates ship only the core library and its archive; `rustynes_libretro.info` carries only `license = "GPLv3+"`. The core contains the same MIT- and ISC-licensed derived code (TriCNES, emu2413, Lua, ares ...), whose licences require their notices in every copy, and the GPL requires its text with the binary. Options: ask libretro whether ci-templates or the `.info` can carry a notices file; or state in the libretro docs page (docs.libretro.com, synced through `docs/libretro/UPSTREAM_SYNC.md`) where the notices are, with a link to `NOTICE`. Gate: a buildbot core archive, or the page every core's users are pointed to, carries or links both texts. Found 2026-11-15 by the notice audit on #664 | #664 notice audit | v3.7.4 (pulled forward 2026-12-10: a v3.7.3 known issue, plan KI-4). **In-repo half done (v3.7.4, #727):** the core embeds `LICENSE` and `NOTICE` as exported symbols and logs where they are; the `.info` `notes` links both. The `libretro-super` `.info` and docs-page diffs are prepared for the maintainer, not submitted; the maintainer approved (2026-12-12) opening those two upstream PRs during v3.7.4 release prep, after re-checking each diff against upstream. **At the cut (2026-12-14):** both are opened right after the v3.7.4 release publishes, at the close of release preparation, with the `.info` patch's `display_version` and mapper count synced to the release; this row stays open until both are opened. **Done:** both were opened on 2026-12-14 and merged on 2026-12-19 (`docs/libretro/UPSTREAM_SYNC.md`) |
| `T-ICONS-PACK` | The icon pack's "RN" cartridge art as the icon of every build: window, Windows `.exe` (embedded `.ico`), macOS `RustyNES.app` (new, ad-hoc signed), Linux `share/` (`.desktop` + hicolor), web, Android, iOS, README and docs site. Help -> About keeps the old gear-and-peripherals art (#656) | maintainer, 2026-11-12 | v3.7.1 (**done**, #656) |
| `T-FRONTEND-HIDDEN-REDRAW` | The hidden-window follow-ups to #655 (Antigravity round 2). `record_lock_gap` still runs on skipped redraws. A `needs_nes` debugger panel's shell textures upload before `acquire_frame`, staging writes that are never submitted while the window is hidden. `detached.rs` matches `get_current_texture` itself, with a wildcard that swallows `Validation`, and uploads before checking, so it should use `acquire_frame` | #655 review (2026-11-12) | v3.7.1 (**done**, #657; found done at v3.8.2, where the plan had listed it again) |
| `T-TOOLCHAIN-1100` | Move `rust-toolchain.toml` and `.gitlab-ci.yml`'s `RUSTUP_TOOLCHAIN` to Rust 1.100 once it is stable (CI's `libretro-cross` job fails if the two differ). The beta canary has been red since at least 2026-10-19 on clippy's `needless_range_loop` at `opll.rs`; that is fixed on #650 (`08f16335`). Gate: every clippy feature set and the full suite on 1.100, and a libretro buildbot branch pipeline green on all 15 jobs before the merge (`docs/agents/libretro.md`) | CI cost audit (#650), `T-ECOSYSTEM-WATCH` | v3.7.1: **DONE** (`chore/v3.7.1-rust-1.100`; 1.100.0 stable 2026-11-12; every gate met; the Windows x64 buildbot job needed a `dlltool`-built `libsynchronization.a`, then pipeline 135698 passed all 15 jobs) |
| `T-API-ENUMS` | The remaining public enums `#[non_exhaustive]`, the v4.0.0 API break (D3) | the backlog's MAJOR section | v3.9.x trial, v4.0.0 |

## Power-user line (D33, minted 2026-10-17)

The maintainer's selection from a research synthesis of what the field lacks and what RustyNES's deterministic core and co-simulated MiSTer twin make possible (line plan D33). S and M items are placed in v3.5.0-v3.9.0; L items form the v4.x line in [`plans/v4.x-power-user-line-plan.md`](plans/v4.x-power-user-line-plan.md). Two M items are placed in v4.x by dependency, not size: `T-A11Y-NARRATION` needs the per-game RAM schemas that `T-GHOST-RACE` and `T-SPEEDRUN-MEMIF` start, and `T-RL-ENV` reuses `T-MCP-SERVER`'s fork API. Each item's gate is in its release's plan. Prior art for every item was read from documentation only (the provenance firewall); `T-STATE-SHARED-MISTER` and `T-EDU-EXPLAIN-FRAME` are designed from RustyNES's own state spec and RTL, never from another MiSTer core.

| Ticket | What | From | Slot (size) |
| --- | --- | --- | --- |
| `T-SPEEDRUN-MEMIF` | Speedrun auto-timing: start/end as RAM predicates (the Lua / RA condition grammar), time counted in master-clock cycles, splits exported, and a stable, documented memory-export interface (over CR-02's shared memory) that LiveSplit-style tools read without per-version base addresses **DONE v3.5.0**: `rustynes speedrun` and `--splits` time a run in master-clock cycles from RetroAchievements-grammar RAM conditions; `--memif` (the `memif` feature) publishes the fixed-layout block of `docs/memory-export-interface.md` (ADR 0047), which `scripts/memif/reference_splitter.py` reads from the contract alone | D33 research synthesis | v3.5.0 (S) |
| `T-MCP-SERVER` | An MCP server over the headless core: read/write RAM, step, breakpoints, screenshot, and `fork(state) -> run(inputs) -> diff`, every experiment reproducible by replay; agent-supplied Lua is untrusted and sandboxed **DONE v3.5.0**: `rustynes-mcp` (ADR 0048, `docs/mcp-server.md`), 25 declared tools over stdio including pause, the observation layers and `fork_create` / `fork_run` / `fork_diff`; every fork is an `.rnm` that `movie_verify` replays byte for byte; Lua is sandboxed read-only and there is no network listener | D33 research synthesis | v3.5.0 (S-M) |
| `T-PRESERVE-DUMP-VERIFY` | Dump verification and quality report: the headerless SHA-256 against a user-supplied No-Intro DAT, the header against the NES 2.0 database, overdump (mirrored-half) detection, and a header that disagrees with the board's observed behaviour. **DONE v3.5.0**: `rustynes dump-check` (`docs/dump-check.md`); planted fixtures (good, overdump, two wrong headers, a database mismatch) get the right verdicts, no DAT or database is shipped, and on 443 local dumps the behaviour rules raise no false positive (their recall on a real wrong header is unmeasured) | D33 research synthesis | v3.5.0 (S) |
| `T-DEBUG-DAP` | Source-level debugging from VS Code / LLDB over the Debug Adapter Protocol and a GDB stub: cc65 `.dbg` (already parsed) and llvm-mos DWARF, breakpoints, stepping by source line, locals where the debug info has them **DONE v3.6.0**: `rustynes-dap` (ADR 0049, `docs/dap-debugger.md`), a DAP server on stdio and a read-only loopback GDB stub over the core's own exec breakpoints; a scripted DAP client stops a cc65 and an llvm-mos build of `tests/roms/dap/dapdemo.c` at a source breakpoint, steps a line and reads a parameter, a local and a global, and CI's `dap-fixtures` job reruns that against a fresh build with pinned toolchains. No released GDB or LLDB has a MOS target, so the stub is driven by a protocol client in the tests only; cc65 records no C types | D33 research synthesis | v3.6.0 (M) |
| `T-AUDIO-STEMS` | Per-channel and expansion-audio stem export (pulse 1/2, triangle, noise, DMC, VRC6, N163, FDS, MMC5, 5B as separate WAVs in one pass) and trace-assisted NSF ripping (find the per-frame $4000-$4017 driver, propose init/play addresses) | D33 research synthesis | v3.6.0 (S-M) (**done**, #631: `rustynes stems` and `rustynes nsf-rip`) |
| `T-NETPLAY-DESYNC-FORENSICS` | Automatic desync forensics: on a checksum mismatch, peers exchange states (opt-in) and a report names the first diverging subsystem byte and frame **DONE v3.7.0**: opted-in peers exchange per-frame section digests and, at the first differing frame, the differing `.rns` section bodies (protocol 10, `docs/netplay-session.md` section 4); a planted RAM byte the gameplay checksum never sees is reported at its frame, `BUS` and its CPU address (`tests/desync_forensics.rs`). The mobile apps' UI for it is not written (the bridge has `np_set_desync_forensics` / `np_forensics`) | D33 research synthesis | v3.7.0 (S-M) |
| `T-NETPLAY-EDGE-SPECTATE` | Edge-relayed spectators: a Durable Object fans out confirmed inputs only; each viewer simulates locally and can seek, rewind and switch views **BUILT v3.7.0, deploy pending**: `services/hosted/src/spectate.ts` relays the identity and `ConfirmedInputs` only (protocol 10), `rustynes-netplay`'s `EdgeSpectator` / `EdgePublisher` / `EdgeRelayClient` join mid-session from frame 0 or a checkpoint and match the players' digest; vitest and Rust loopback gates pass. Live deploy and gates after the merge (`services/hosted/README.md` "Spectate relay"). The desktop netplay panel publishes a hosted match under a relay match id and watches one by that id; it has no seek or rewind buttons yet (the client supports both), and the mobile apps have no spectating UI. A publisher-claim race found by the push's security review is fixed (`6a8f88f9`) **DEPLOYED 2026-11-11** from the merge `9c62143c`: against the live endpoint a viewer joining after 300 confirmed frames matched the players for all 300 (`edge_live`), the relay carried only inputs and syncs, and with the kill switch off viewers were refused with HTTP 503 (`.github/release-notes/v3.7.0.md`). After the release, #648 (`1b605a22`) gives each hosted match a fresh spectator id in place of v3.7.0's saved one, which let anyone once given it watch every later match (ADR 0046 addendum; unreleased). Still without a ticket or a slot: seek and rewind buttons in the desktop panel, and spectating on mobile and in the browser | D33 research synthesis | v3.7.0 (M) |
| `T-HACK-BPS-RECORDER` | A live-patch recorder that writes debugger edits (PRG/CHR/RAM pins) as a BPS patch with metadata, and regression replay of reference movies against a patched ROM reporting the first divergent frame and its cause **DONE v3.7.0 (library and command)**: `patch_recorder` writes PRG/CHR edits as BPS from the public specification and RAM pins to a raw-cheat sidecar named and hashed in the metadata; `rustynes patch-regress` locates a planted regression at its frame and RAM address (`docs/live-patch-recorder.md`). The debugger feeds it: the Memory panel's PRG-ROM and CHR-ROM views edit the ROM live through `Nes::debug_poke_rom` (maintainer, 2026-11-08: a live write API), refused during netplay, a movie, `TAStudio` and RetroAchievements hardcore, with Save patch and Reset edits; a movie recording, a `TAStudio` session and switching hardcore on are refused while an edit exists | D33 research synthesis | v3.7.0 (S-M) |
| `T-HOMEBREW-HAZARDS` | Homebrew hazard finder: run a ROM under K power-on seeds, CPU/PPU alignments and RAM-init patterns and report the first read whose result depends on them; an FPGA-safe check that runs it through the co-simulated MiSTer RTL and reports divergence (never certifying hardware); and a homebrew CI GitHub Action (headless runs, Lua assertions, golden-frame/audio diffs on a pinned epoch). **DONE v3.8.0 but for the RTL check**: `rustynes hazards` ([`docs/hazards.md`](../docs/hazards.md)), `rustynes test-rom` and `.github/actions/homebrew-ci` ([`docs/homebrew-ci.md`](../docs/homebrew-ci.md)); five planted faults are each flagged at the right read and a clean ROM is not. The action has not yet run on a GitHub runner | D33 research synthesis | v3.8.0 (M) |
| `T-HOMEBREW-HAZARDS-RTL` | The FPGA-safe half of `T-HOMEBREW-HAZARDS`: run the ROM through the co-simulated MiSTer RTL and report the first divergence, never certifying hardware. Deferred at v3.8.0 because the RTL and its Verilator testbench are in the sibling repository; this repository has the golden export and `checkpoint_diff`, and no new RTL is needed. Design: [`docs/hazards.md`](../docs/hazards.md), "Through the MiSTer RTL" | v3.8.0 S5 | unscheduled: a release after v3.8.2, not named yet (maintainer, 2026-12-26) |
| `T-LUA-TAS-EVENTS` | `docs/scripting.md` promised `tastudio:ongreenzoneinvalidated` and `onbranchload`, and the desktop never called either. **Done in v3.8.2** (S4.17): the editor notes the first frame a batch of edits made stale and the branches it loaded, and the script pump tells the script with the next frame, outside the emulator lock, whoever made the edit | CodeRabbit on #780 | v3.8.2 |
| `T-LUA-TAS-CELLS` | `tastudio:onqueryitembg`, `onqueryitemtext`, `onqueryitemicon` and `clearIconCache` are accepted and never asked: the script crate can answer for a cell (`query_tas_cell`), but the piano roll draws without asking it. It needs the script engine, or answers collected before the pass, handed through `DebuggerOverlay` to `tastudio_panel::show`, a limit on Lua calls per redraw, a cache keyed on the editor's revision, and an icon set | v3.8.2 S4.18 | unscheduled |
| `T-AUDIO-MENU-VOLUME` | Settings > Audio offers a "Menu" volume beside "Game". It is the volume while no game is loaded, and nothing sounds then. Until v3.8.2 it was by mistake the volume games started at. Decide: remove it, or give it a meaning (the interface's own sounds, or a paused game). **Done in v3.8.2: removed** (maintainer, 2026-12-26). A settings file that has the key still loads | v3.8.2 S4.18 | v3.8.2 (**done**, #842) |
| `T-TAS-BRANCH-TREE` | TAS branch tree: branches as a tree with diff and merge of input ranges between branches, all scriptable from Lua. **DONE v3.8.0**: `tastudio/branches.rs`, the panel and `tastudio:addbranch` / `savebranch` / `removebranch` / `diffbranches` / `mergebranch` ([`docs/frontend.md`](../docs/frontend.md), "the branch tree"); a merged range gives exactly the expected input log, and a merged branch replays it | D33 research synthesis | v3.8.0 (M) |
| `T-GHOST-RACE` | Ghost racing (a lockstep second instance replays a recorded run; its player sprites, chosen by a per-game RAM map, are composited translucently), first of all with no network: a local `.rnm`, personal bests kept per ROM and start, and same-seed challenges exchanged as files. A ghost from another emulation epoch is raced while its checkpoints match and stopped when they do not, and its time stays on record (ADR 0053). Online, as an addition: the daily challenge, shared races and result boards through the hosted Worker. **DONE v3.8.0** (#783, #797); the Worker's challenge service is not deployed (`docs/ghost-racing.md`). Desktop only; browser and mobile have no slot yet | D33 research synthesis; maintainer, 2026-12-18 | v3.8.0 (M) |
| `T-LEADERBOARD-SIGNED` | Re-simulated, signed leaderboards: a submission is ROM hash + epoch + seed + inputs + a client signature; a Worker or batch verifier re-runs it headless and checks the RAM end condition; disputes use a per-N-frame state-hash chain bisected to the first differing frame | D33 research synthesis | v3.9.0 (M) |
| `T-DEBUG-REVERSE` | Reverse debugging: reverse step and reverse watchpoints ("run back until $07A0 changes") by checkpoint and deterministic replay, and backward dataflow queries that extend Pixel Provenance past the CPU write to where the value came from | D33 research synthesis | v4.1.0 (L) |
| `T-NETPLAY-CROSSPLAY` | Browser-to-native cross-play: a browser peer and a desktop or Android peer in one rollback session over WebRTC on both sides, through the hosted TURN | D33 research synthesis | v4.1.0 (M-L) |
| `T-TAS-CONSOLE-VERIFY` | Console verification: TAStm32 export with per-poll (sub-frame) input and a declared power-on RAM model, and a three-way check (software, the MiSTer RTL's per-frame CRCs, a real console) | D33 research synthesis | v4.2.0 (L). The software leg's import side has a gate since v3.7.4 (#734, `tas_bk2_replay.rs`); export, per-poll input and the RTL and console legs remain |
| `T-STATE-SHARED-MISTER` | One save-state format shared by the MiSTer core and the software (pause on MiSTer, continue on a phone), designed from RustyNES's own state spec and RTL only, plus content-addressed cross-device state sync | D33 research synthesis | v4.2.0 (L) |
| `T-VIDEO-PPU-INTERP` | PPU-level frame interpolation for 120/240 Hz displays: midpoint frames re-rendered from interpolated sprite and scroll positions, per-game opt-in, falling back on raster effects | D33 research synthesis | v4.3.0 (L) |
| `T-A11Y-NARRATION` | Accessibility: game-state narration from RAM through per-game schemas (OCR only as a fallback), colour-vision remaps of the 64-colour palette per deficiency type, and RAM-triggered assist modes outside hardcore | D33 research synthesis | v4.3.0 (M) |
| `T-EDU-EXPLAIN-FRAME` | "Explain this frame": a dot-level timeline of CPU events, PPU fetches and mapper IRQs beside the co-simulated RTL waveform, and interactive wasm lessons on the real core | D33 research synthesis | v4.4.0 (M-L) |
| `T-DEBUG-MOBILE-WEB` | Full debugger parity on Android, iOS and the web (not read-only): breakpoints, stepping, memory editing, the PPU and APU viewers | D33 research synthesis | v4.4.0 (L) |
| `T-RL-ENV` | A vectorised reinforcement-learning environment: PyO3 Gymnasium, N headless instances, cheap state forks, deterministic seeds, cycle-accurate (with an honest throughput benchmark) | D33 research synthesis | v4.5.0 (M) |

## Agents-and-scale line (D34, minted 2026-10-17)

Language models play the games, the core runs at scale to fuzz them, and a search finds the optimum run (line plan D34). The line follows the power-user line in [`plans/v4.x-agents-and-scale-line-plan.md`](plans/v4.x-agents-and-scale-line-plan.md), which carries each gate and the rules: the CPU core stays the oracle, the GPU path is integer-only and built outside the workspace, and the two GPU releases wait on `T-GPU-SPIKE`'s measured go/no-go. Prior art (NeSLE, CuLE, Go-Explore, IJON, learnfun/playfun) was read from papers and READMEs only (the provenance firewall).

| Ticket | What | From | Slot (size) |
| --- | --- | --- | --- |
| `T-CORE-FORK` | Cheap forks and batches on the CPU: `Nes: Clone`, an audio-off mode that keeps APU timing, a batch step over many instances | D34 request | v4.6.0 (M) |
| `T-AI-PLAY` | `rustynes-agent`: language models play the games over `T-MCP-SERVER`, with OpenAI-compatible (LM Studio, Ollama, llama.cpp, vLLM, OpenRouter), Anthropic and Gemini adapters, layered observations and turn-based play | D34 request | v4.6.0 (L) |
| `T-AI-EVAL` | Episode manifest, transcript and `.rnm`; RAM-predicate scoring at fixed frame and token budgets; an offline public benchmark on homebrew and test ROMs | D34 request | v4.6.0 (M) |
| `T-GAME-FUZZ` | Game fuzzing on the CPU batch: coverage, state maxima, RAM novelty; crash, softlock, uninitialised-read and open-bus detectors; findings as `.rnm` | D34 request | v4.7.0 (L) |
| `T-TAS-SEARCH` | Optimal-run search (brute force, beam, Go-Explore) with per-game RAM objectives, every run validated from power-on under several alignment seeds | D34 request | v4.7.0 (L) |
| `T-LANE-CORE` | `rustynes-lane`: an integer-only, allocation-free core with enum mappers (six boards first), state-hash-equal to the full core, building for host and `nvptx64` | D34 request | v4.8.0 (L) |
| `T-GPU-SPIKE` | Lane-core throughput on the RTX 3090 against the CPU batch; an ADR records go or no-go against a threshold set beforehand | D34 request | v4.8.0 (M) |
| `T-GPU-BATCH` | The lane core on CUDA (`cudarc` host, one thread per instance) with continuous CPU canary lanes | D34 request | v4.9.0 (L, if go) |
| `T-GPU-SEARCH` | Fuzzing and optimal-run search dispatched to the GPU batch, every result re-validated on the full core | D34 request | v4.9.0 (M, if go) |

Minted 2026-10-14 by the v3.2.0 consolidation, from the Round 2 audit ledger
([`docs/audits/v3.2.0-round2-audit-disposition.md`](../docs/audits/v3.2.0-round2-audit-disposition.md))
and the sibling's integration. Slots are proposals for the maintainer.

| Ticket | What | Source | Slot |
| --- | --- | --- | --- |
| `T-NETPLAY-DATAGRAM-AUTH` | A per-session secret on every netplay datagram. The source-address filters the import added were reverted: they ended a session on a NAT rebinding and authenticated nothing. **DONE v3.4.0**: protocol 9 (`"RNE9"`, ADR 0046), HMAC-SHA-256 over a key from every peer's share, sequence numbers against replay, a rebinding peer followed; protection against off-path forgery, not against an observer of the handshake | NET-R2-07 | v3.4.0, with `T-HOSTED-NETPLAY` |
| `T-ANDROID-AUDIO-NONBLOCKING` | Non-blocking `AudioTrack` writes with explicit pacing; v3.2.0 kept the blocking write, which is the pacing today. **Built v3.6.0** (`AudioPacing.kt`: `AudioPacer`, `AudioQueue`): `WRITE_NON_BLOCKING` through the `ByteBuffer` overload, the remainder kept, the loop sleeping to a two-frame fill with a two-frame cap and a stalled-head fallback; `AudioPacingTest` runs it against a simulated DAC. The drift check on a device (run-sheet L4) is what closes it | AND-R2-01 | v3.6.0, with `T-ANDROID-API37` |
| `T-ANDROID-GPU-FRAMESKIP` | Skip the CPU frame conversion on the GPU render path while keeping screenshots and clips working; needs a device to measure **DONE v3.7.0** (`c4714847`): `CpuFrame` converts only when something reads the frame (screenshots, clips and the external display still get it); `CpuFrameTest` covers it. The throughput gain is unmeasured until a device runs row F1 | AND-01 | v3.7.0 |
| `T-MAPPER71-DECODE` | Mapper 71's bank select: the oracle also decodes it at `$8000-$BFFF`, while the NESdev page, and the MiSTer core that follows it, take `$C000-$FFFF` only (sibling `docs/oracle-vs-documentation.md` 3.64). No gate exercises the difference, and which one a game needs is unsettled. **DONE v3.3.0**: Kevin Horton's Camerica notes settle it for the page (`$C000-$FFFF` only; the BF9097's mirroring at `$8000-$9FFF`); the oracle now matches the MiSTer core | sibling 3.64 | v3.3.0 |
| `T-ROUND2-UNTRIAGED` | The 11 Round 2 findings the import never applied, CORE-R2-01 first (it broke determinism when tried; a red test before any change). **v3.3.0**: all 11 triaged; CORE-R2-01 and -07 fixed, the netplay four and MOB-R2-01 deferred with tickets, CORE-R2-04 and -06 rejected on their bounds, CORE-R2-03 and -05 rejected on aligned-build A/Bs (-05 measured slower) | Round 2 ledger | v3.3.0 (**done**, #611: all eleven triaged) |
| `T-MISTER-VRAM-M10K` | The 2 KiB nametable is 16,384 register bits; three read sites and a write need a port plan before it can move to block RAM without a latency change **Not taken in v3.7.0**: with the FDS, the off-die build closes at seed 7 (sibling `93411b2`), so the escalation was not needed. **Proposed 2026-11-12 for v3.8.0's entry item** with `T-MISTER-FITTER-PRESSURE`: the on-die build closed at none of seeds 1-8 at v3.7.0's release date (sibling `c0bba2c`), and on the review-fix RTL the 261112 sweep had closed one compile of the twelve finished on 2026-11-12 **DONE for v3.8.0** (sibling #93, merged there and not yet released): the RAM is two 1 KiB M10K halves, both read every clock, with CIRAM A10 selecting after the registers, because a mapper write can move it just before a dot edge. No latency changes: the old array and the new path agreed at 1,854,758,444 dot edges, the ladders are at their baselines (363 / 0 / 4 and 440 / 0 / 11), and six mutants are caught. No M10K more is used: Quartus already kept a second copy for the save engine | RTL-R2-02 | v3.8.0 (**done**, sibling #93) |
| `T-MISTER-OFFDIE-CHRRAM` | Off-die, a `$2007` CHR-RAM read soon after a write returns `$00` in simulation (pre-existing; `mapper13cprom206`, `mapper119tqrom230` are XFAILs). **DONE v3.3.0** (sibling `2d62c23`): the read's address was captured a dot late and read the next byte; both gates pass off the die | sibling `docs/HARDWARE_TESTING.md` | v3.3.0 |
| `T-MISTER-LOAD-CHRWE` | Can `cart.sv`'s `chr_we_o` fire during a ROM download (left open at the v3.3.0 backlog merge)? Yes: every loader CHR byte was echoed onto the off-die CHR-RAM strobe and written again at the PPU's address; the co-simulation loader's held enable hid it. **DONE v3.3.0** (sibling `afa3b18`): the strobe carries PPU writes only; `cart-xs-gate` drives both loader shapes | v3.3.0 backlog review | v3.3.0 |
| `T-PERF-MAPPER-READ-DRIFT` | MMC5 and FME-7 `cpu_read` are 4.7% and 6.1% slower than at `c922ed40` (two runs each) with neither function changed. Find the cause (disassembly, alignment) before believing any later mapper-dispatch A/B on those boards, and measure whether a real MMC5 or FME-7 frame moves. **Closed in v3.3.0: code placement.** The read functions disassemble byte-identical, and with forced alignment all three reads agree with `c922ed40` within 0.7%. Plain builds swing -4% to +22% with mixed signs. This also withdraws v3.2.0's MMC3 9% gain | [`docs/performance.md`](../docs/performance.md), the v3.3.0 section | v3.3.0 |
| `T-VRC4-CHRRAM-BANKING` | A CHR-RAM VRC2/VRC4 image writes pattern bytes unbanked (`addr % len`) but reads them banked (`chr_offset`), so it cannot read back what it wrote. Find which form a CHR-RAM VRC board takes, then red test and fix (an emulation change). **DONE v3.3.0**: writes banked like reads on VRC1/2/4/6, N163, FME-7 and NINA-001, held by `tests/chr_ram_read_back.rs` on every board; epoch 5 | #608's review (m252) | v3.3.0 |
| `T-HISTORY-DISK-SWAP` | An FDS disk swap, like a Datach scan (cleared since #604's review), is input a `.rnm` does not record; clear the history timeline on it too. **DONE v3.3.0** (`EmuCore::swap_disk`). **Superseded v3.5.0** by `T-MOVIE-INPUT-STREAM`: a `.rnm` records the swap and the scan, so neither clears the timeline any more | #604's review | v3.3.0 |
| `T-MAPPER-PEEK-DEDUP` | About 60 boards carry a `ppu_read` body identical to their `ppu_peek`; have `ppu_read` call `ppu_peek` where it has no side effect, with a byte-identity check and an `ab_check.sh` A/B (the PPU hot path). **Done in v3.8.2:** 135 boards had two copies of the same text. `Mapper::ppu_read` now calls `ppu_peek` by default, and 175 boards no longer say so themselves; 1,144 lines fewer, no golden moved, and the instruction counts of the benched frames are the same | #604's review | v3.8.2 (**done**, #838) |
| `T-DATACH-EXT-EEPROM-BATTERY` | The Datach cartridge's own X24C01 is not persisted across sessions: `Mapper::sram` exposes one slice. Needs a battery-file format and host persistence on every frontend. **DONE v3.4.0**: one board image, 24C02 `$000-$0FF` then X24C01 `$100-$17F` (384 bytes on *Battle Rush*), so every host persists it; `Mapper::accepts_save_len` / `load_save_data` still take the 256-byte v3.3.0 save; states byte-identical (hash-pinned); `docs/mappers.md` mapper 157 | #604's review | v3.4.0 |
| `T-DATACH-SHARED-MAIN-UNIT` | `INES_Mapper_157` asks for the main unit's 24C02 in its own file, shared by every Datach game as the hardware shares it; RustyNES saves it per game. Needs a per-console store on all four hosts keyed by something other than the ROM hash (RetroArch offers one save buffer per content: a save-directory file, as the FDS disk save does). **Looked at for v3.8.2 and moved (maintainer, 2026-12-24):** the add-on's 256 bytes are shared by its games on the hardware, and RustyNES keeps one copy per game. The work is several days, and it needs a rule for a player whose games already hold different copies. Proposed, not decided: the first one loaded seeds the shared file, and the others are copied aside | v3.4.0 `T-DATACH-EXT-EEPROM-BATTERY` | unscheduled: a release after v3.8.2, not named yet |
| `T-EEPROM-NO-BATTERY-BIT` | Five of the six local Datach dumps (all but *Battle Rush*) and the local mapper-159 *Magical Taruruuto-kun* dump have no header battery bit, so no host persists their EEPROM at all, although an EEPROM is non-volatile whatever the header says. Raising `has_battery` for EEPROM boards (as `parse` already does for the self-flashable 30 / 111) also changes Power Cycle, which keeps battery saves. **Done in v3.8.2** for mappers 16, 157 and 159 | v3.4.0 `T-DATACH-EXT-EEPROM-BATTERY` | v3.8.2 (**done**, #843, epoch 15) |
| `T-EEPROM-MOVIE-CLEAR` | `clear_save_data` (power-on movie, netplay start) clears a Bandai 24C02 / X24C01 main chip to `$00`, not an EEPROM's erased `$FF`, which power-on and v3.4.0's cartridge-chip clear use. Changing it moves every Bandai EEPROM movie, so it needs an `EMULATION_EPOCH` rise. **Done in v3.8.2:** a cleared EEPROM reads `$FF` | v3.4.0 `T-DATACH-EXT-EEPROM-BATTERY` | v3.8.2 (**done**, #843, epoch 15) |
| `T-S5B-PAGE` | The oracle's Sunsoft 5B departs from `Sunsoft_5B_audio` four ways, measured from the exporter's `--ext-audio-trace` (sibling `docs/oracle-vs-documentation.md` 3.82): a tone half period of 16P + 1 cycles where the page gives 16P, an envelope step of 16E + 1, a `$07` mixer decode that fits an interleaved layout rather than the page's `--CB Acba`, and `$E000` writes applied while `$C000` is nonzero. `m069_sunsoft_fme7.rs` carries a `// Provenance:` header, so the fix follows that file's rules; red tests from the page first; an `EMULATION_EPOCH` rise (it moves every 5B sample). The sibling's `mapper69s5btimed349` is an expected failure graded both ways and starts passing when this lands. **Done in v3.8.2**, red first from the page, and a fifth departure found by comparing the noise bit for bit: it repeated every 15 bits, not every 131,071 | v3.4.0 sibling F3a | v3.8.2 (**done**, #843, epoch 15) |
| `T-MISTER-OFFDIE-CHR-BANKWRITE` | Off the die, a CHR bank write that lands during a pattern fetch shows the old bank: *Ganbare Goemon Gaiden* (VRC4) writes `$D001` mid-line 131, the cartridge commits it two master clocks before the PPU latches the byte, and the SDRAM read needs about four (block RAM answers in one). 8 px of the frame-30 golden; 12 of 18 rendered frames differ (sibling `docs/rung7-mappers.md`, `frame25goemongaiden363` XFAIL, attributed). The arbiter cannot serve it; a fix needs a speculative read of the post-write address during the write cycle, or an earlier commit point (see `T-MISTER-WRITE-COMMIT-POINT`). What the board does is not established | v3.4.0 sibling Goemon attribution | the hardware release (end of v3.9.x, D29), measured on the board first |
| `T-MISTER-WRITE-COMMIT-POINT` | Where in the CPU cycle a cartridge register write takes effect. This core commits at the end of the cycle; the oracle's output shows it earlier (sibling ledger 3.85, OPEN: on-die with 256 KiB CHR, frames 26 and 28 of *Goemon Gaiden* differ by 6 and 4 px). The nesdev CPU pinout page puts write data on the bus only during phi2, which bounds it without picking the point. Moving it shifts every mapper's write timing, so it is settled by measurement, not by the oracle | v3.4.0 sibling Goemon attribution | the hardware release (D29) |
| `T-VRC4-SWAP-WRAM` | The oracle's VRC4 departs from `VRC2_and_VRC4` twice (sibling 3.83): the PRG swap mode follows the register with the chip's A0 set, not `$9002` (and never follows register 2 on the NES 2.0 VRC4a/b/e/f wirings), and `$6000` reads RAM with the W bit clear where the page gives open bus. Red tests from the page; the swap decode moves any game using mode 1 (none in the local corpus), so check the coverage sweep and raise the epoch if a frame moves. **Done in v3.8.2:** with the W bit clear, `$6000-$7FFF` is open bus on mapper 21, and on 23 and 25 with NES 2.0 submapper 1 or 2. The swap mode had been corrected in v3.7.4. Assumed: the bit starts clear | v3.4.0 sibling F3a | v3.8.2 (**done**, #843, epoch 15) |
| `T-IOS-DURABLE-WRITE` | iOS persistence uses `.atomic` writes with no `fsync` of the file or its directory (FDS saves, battery, overrides, movies, HD packs, palettes): one shared durable-write helper, the Swift counterpart of the desktop's `atomic_write.rs`. **Built v3.6.0** (`DurableWrite.swift`; every Swift file write routed through it, the six sites named here and the rest), pinned by `ios_source_audit.rs` (20 of 20 mutants caught). Not compiled on Linux: the iOS workflow's Simulator build is the first compile, run-sheet T13 the device check | #605's review | v3.6.0 |
| `T-IOS-FDS-PERIODIC` | iOS flushes an FDS disk only on backgrounding and game switches; the battery timer exists only for battery games. A once-a-second disk check like Android's (added in #605's review). **Built v3.6.0** (`AppModel.startFdsPoll`, `FdsDiskSaver`: off the main actor, a failed write retried), pinned by `ios_source_audit.rs`; uncompiled as above, run-sheet T14 | #605's review | v3.6.0 |
| `T-XS-M185-CHRCS` | The MiSTer core's extra-sprite port ignores mapper 185's CHR chip-select (visible only with the >8-sprite option, CHR disabled and rendering on). Match the oracle's behaviour by a black-box stimulus first. **DONE v3.3.0** (sibling `d8503da`): the port captures the enable with its slot copy and answers a declined read with the floating bus, as the fetch path does. Gated by the module test `cart-xs-gate`, because a frame against the oracle cannot separate it from ledger 3.61's `$FF` | sibling #59's review | a MiSTer F-phase release |
| `T-M116-STATE-SLIM` | Mapper 116 (Somari) builds a whole `Mmc1` only for its shift register and four registers, so every state, rewind frame and netplay snapshot carries about 10 KiB of that MMC1's unused CHR-RAM and VRAM. A register-only MMC1 core, as `Mmc3::register_core` is for its MMC3 half; it changes 116's state layout, so it rides a release that may break it. **DONE v3.3.0**: `Mmc1::register_core`, 22,600 -> 4,168 bytes, and v3.2.0 states still load (no break) | #604's review (agy) | v3.3.0 |
| `T-SAVE-DIRTY-CLEAR` | The flash boards' `is_save_data_dirty` shortcut goes unused after a `.sav` load or the first write, because no frontend calls `clear_save_data_dirty`: call it after attaching a save and after a write known to be current (safe either way; performance only). **DONE v3.3.0**: `BatteryPolicy::due_and_mark_clean` on desktop and web, with a failed write retried | #604's review (agy) | v3.3.0 |
| `T-NETPLAY-ROLLBACK-WINDOW` | Netplay's rollback window: per-frame snapshots over the unconfirmed frames (bounded, and read) so a confirmation that held its predictions advances the checkpoint without a replay; checkpoints without the framebuffer; a faster state digest; frame-indexed vectors pruned to the window. **DONE v3.4.0**: a held confirmation replays nothing, every per-frame store is bounded, the digest is about 15 times faster; one tick of a latent two-peer session 20.78 ms to 8.1-8.9 ms | Round 2 NET-R2-01, -02, -05, -09 | v3.4.0, with `T-HOSTED-NETPLAY` |
| `T-NETPLAY-PING` | A round-trip time for a netplay match, shown on the desktop, Android and iOS. Nothing can measure one today: no message is answered, and the figure shown while connecting until v3.8.1 was the time until the peer's next keep-alive. It needs a message that is echoed, sent by a session every second or so, and so a new netplay protocol number; take it with the next change that raises one. The mobile bridge keeps an empty `ping_ms` for it | v3.8.2 S4.16 | unscheduled |
| `T-LIBRETRO-EMU-OPTIONS` | The emulation options v3.1.0 added (CPU overclock, sprite limit) as libretro core options; they change what a movie or netplay session records, so the core must report them like the desktop does | Round 2 LIB-R2-02 | v3.6.0, with `T-LIBRETRO-OPTIONS-V2` (**done**, #631) |
| `T-CI-FEATURE-POWERSET` | Feature-combination clippy is enumerated by hand, so a new feature is unlinted until someone adds a line. Measure whether `cargo hack --feature-powerset` (with the mutually exclusive script backends declared) covers the workspace in CI time. **DONE v3.4.0**: depth 2 is 345 `cargo check` runs (657 s on 8 local jobs), too long for every PR, so `.github/workflows/feature-powerset.yml` runs it weekly and on demand, outside `CI success`. Its first run found `rustynes-apu`'s `std` feature unbuildable on its own (fixed: the crate loads `std` under it); all 345 pass after. The wasm32-only features are excluded (host target), so the script backends never meet | survey CI-03 | v3.4.0 |
| `T-WIKI-REFRESH` | The GitHub wiki was last updated 2026-06-29, before v2.0.0, and still describes the retired lockstep scheduler: bring it to the current release or replace its pages with pointers into `docs/`. **DONE 2026-10-15** (wiki `c7cf397`: every page rewritten short with links into the repository; the licence corrected from MIT/Apache to GPL-3.0-or-later) | survey DOC-10 | v3.3.0 |
| `T-FCG-EEPROM-STATE` | v3.2.0's Bandai FCG state version 3 (the EEPROM protocol record) refused every v3.1.x state of mappers 16, 153 and 159. Read version 2 again, restoring the chip idle and deterministically. **DONE v3.3.0** (red first against blobs a v3.1.0 checkout wrote) | maintainer, 2026-10-15 | v3.3.0 |
| `T-SURVEY-UNTICKETED` | Triage the 25 items of the line plan's oracle survey that no plan, ticket or CHANGELOG entry names (ACC-11/12/14, AV-01..03, CI-03/06, CR-04/05, DOC-10, LR-01/05/06/07, MAP-04/06, NET-05, PERF-01..03, PROV-01..04; PROV-01 shipped as `T-NTSC-PROVENANCE` under its ticket name): ticket each, or record why not. The survey lived only in session scratch until v3.2.0. **DONE v3.3.0**: all 25 dispositioned in the survey file; two new tickets | [`archive/plans/research/v3.1-line-survey-oracle-backlog.md`](archive/plans/research/v3.1-line-survey-oracle-backlog.md) | v3.3.0 |

## Tickets for v3.7.4, v3.7.5 and later (minted 2026-12-10)

Minted from the 2026-12 digest synthesis,
`docs/digests/analysis/SYNTHESIS-2026-12.md`; the plan is
[`archive/plans/v3.7.x/v3.7.4-plan.md`](archive/plans/v3.7.x/v3.7.4-plan.md), which holds the waves, the
gates and the ten maintainer decisions (MD-1 to MD-10). The Backlog column
gives the synthesis ID. ACC-05 keeps its line-plan name and moves from v3.8.0
into v3.7.4 as `T-FDS-REFRESH-WATCHDOG`.

| Ticket | What | Backlog | Slot |
| --- | --- | --- | --- |
| `T-CPU-BRANCH-NMI-PIN` | Pin the taken-branch NMI delay with a test and a mutant; fix the self-contradicting comment at `cpu.rs:787-789` | AO-7, D12 | v3.7.4 wave 1 (**done**, #705; the page-crossing branch's C4 NMI poll it found landed in wave 3D, #715) |
| `T-FUZZ-PATCH-APPLY` | A `patch_apply` fuzz target for IPS (with RLE), BPS and UPS | TI-1 | v3.7.4 wave 1 (**done**, #705) |
| `T-FDS-LEDGER-WATCHDOG-ROW` | `docs/accuracy-ledger.md:46` states the FDS watchdog condition wrongly (counters reset while `$4023.D0 = 0`; the IRQ needs D7 = 1) | D13 | v3.7.4 wave 1 (**done**, #705) |
| `T-HEADER-HORI-TRACK` | NES 2.0 expansion code `$50` (Hori Track) in `header.rs` | IN-1 | v3.7.4 wave 1 (**done**, #705; code `$06` followed in #726) |
| `T-STATE-CONTROLLER-MISMATCH` | A save state made with another controller type (Zapper, Four Score) is refused cleanly | IN-6 | v3.7.4 wave 1 (**closed**, #705: behaviour kept by maintainer decision, 2026-12-10; a state restores the device it was recorded with, pinned by three tests) |
| `T-ACCURACYCOIN-RP2A03H` | AccuracyCoin run under `Cpu2A03Revision::Rp2A03H`; any divergence recorded in ADR 0033 | AO-8 | v3.7.4 wave 1 (**done**, #705: 147 of 147 under H, every result byte identical; ADR 0033 amended) |
| `T-PPU-OAMADDR-REGION-GATE` | The OAMADDR-write corruption region gate pinned by a PAL negative test | AO-9 | v3.7.4 wave 1, deferred to wave 3 (**done**, #715: the corruption arms on NTSC and Dendy only) |
| `T-FIREWALL-RESEARCH-TREES` | MesenCE binaries as a black-box oracle; emu-russia/breaks, teaguecl and rainbow-net per-tree rules in `docs/agents/provenance-firewall.md` (MD-4, MD-5). **DONE in the v3.7.4 plan PR** | RS-1 | v3.7.4 wave 1 (**done**, #704; the MD-5 amendment folded into the per-repository lists in #724) |
| `T-WIKI-MIRROR-REFRESH-2612` | Refresh the gitignored `nesdev_wiki/` mirror (dated 2026-05-23) for the pages the synthesis needs. **DONE in the v3.7.4 plan PR**: 24 pages via `download_missing_nesdev_pages.py --pages`, verifier 0 unresolved | RS-3 | v3.7.4 wave 1 (**done**, #704) |
| `T-M132-READ-DECODE` | Mapper 132 reads decode with the wiki's `$E100` mask; the GeraNES comment replaced by the wiki citation, history recorded (MD-7) | MP-2, D6 | v3.7.4 wave 1 (**done**, #706; the 136 half in #709) |
| `T-M184-CHR-MSB` | Sunsoft-1 (184) forces the MSB of the upper CHR bank | MP-3, D7 | v3.7.4 wave 1 (**done**, #706) |
| `T-FCG-SDA-DIRECTION` | Bandai LZ93D50 `$800D` bit 7 (direction) gates SDA, for the 24C02 and the mapper-157 X24C01 | MP-4, D5 | v3.7.4 wave 1 (**done**, #706) |
| `T-VRC2-6000-LATCH` | VRC2 `$6000-$6FFF` is a 1-bit latch on boards without RAM | MP-5, D14 | v3.7.4 wave 1 (**done**, #706; sibling #86) |
| `T-M185-SUBMAPPER0` | Mapper 185's submapper-0 rule re-derived from the wiki, the Mesen2 citation replaced, history recorded (MD-7) | MP-6, D10 | v3.7.4 wave 1 (**done**, #706; not ported to the sibling, its narrower divergence in sibling ledger 3.60) |
| `T-MAPPERS-552-183-487-595` | Four documented mappers: 552, 183, 487, 595 (217 families to 221) | MP-7 | v3.7.4 wave 2 (**done**, #709: 221 families) |
| `T-RAMBO1-TEAGUECL` | RAMBO-1 (64) against the teaguecl suite (six MIT ROMs, 65 tests, committed; `hdl/` never opened) | MP-1, D11 | v3.7.4 wave 2 (**done**, #710: 65 of 65; the epoch rose to 11) |
| `T-MMC5-AUDIO-240HZ` | MMC5 envelope and length on a fixed M2/7424 divider, phase 0 at power-on (MD-9) | AO-1, D2 | v3.7.4 wave 3 (**done**, #712) |
| `T-MMC5-PCM` | MMC5 PCM: 8-bit `$5011`, the `$00` IRQ, the `$5010` read, the read-mode latch; the oracle-vs-sibling `$5010` stem | AO-2, TI-4, D3 | v3.7.4 wave 3 (**done**, #712; the local `mmc5_pcmread_test` probe in #716; the `$5010` stem `mapper5pcm407` in sibling #85) |
| `T-MMC3-C001-OR` | MMC3 `$C001` double write ORs the counter with `$80` (Sharp) or `$FF` (NEC), BestEffort (MD-8) | AO-3, D4 | v3.7.4 wave 3 (**done**, #713) |
| `T-FDS-REFRESH-WATCHDOG` | The FDS DRAM-refresh watchdog (ACC-05, moved from v3.8.0) | AO-5 | v3.7.4 wave 3 (**done**, wave 3C, #711; sibling #84) |
| `T-PAL-OAM-REFRESH` | The 2C07's forced OAM refresh across scanlines 265-310 | AO-6, D8 | v3.7.4 wave 3 (**done**, #715) |
| `T-PPU-OPEN-BUS-DECAY` | Open-bus decay default about 21 ms (38,400 CPU cycles), a hardware option; joint with the sibling, one epoch rise (MD-3). The stale "~600 ms" comment at `ppu.rs:2926` is corrected earlier, in wave 1 | AO-4, D1 | v3.7.4 wave 3 (**done**, #715; the comment in #705; the sibling in #87) |
| `T-MISTER-MMC5-AUDIO-DIVIDER` | The sibling's MMC5 audio on the same divider; the recorded departures removed | AM-1 | v3.7.4 wave 4 (**done**, sibling #85) |
| `T-MISTER-MMC3-C001-OR` | The `$C001` OR quirk in the sibling's MMC3, with a stem and a mutant | AM-2 | v3.7.4 wave 4 (**done**, sibling #86, with the VRC2 latch; Sharp mask only, the core decodes no NEC revision; the VRC4 `$9000` decode already matched) |
| `T-MISTER-OPEN-BUS-DECAY` | The sibling's decay constant to the MD-3 default; the circular "at least 523 ms" rationale retired | AM-3 | v3.7.4 wave 4 (**done**, sibling #87) |
| `T-MISTER-FDS-WATCHDOG` | The FDS watchdog in the sibling's RTL | AM-4 | v3.7.4 wave 4 (**done**, sibling #84, with KI-1) |
| `T-DBG-DMC-INTERNALS` | DMC shifter, bits and bytes remaining, address and DMA pending in the APU panel, MCP and DAP | DB-1 | v3.7.4 wave 5 (**done**, #730) |
| `T-TRACE-SYNC-BIT` | An observation-only SYNC bit in the trace and co-sim columns | DB-2 | v3.7.4 wave 5 (**done**, #730: opt-in `nes_golden_export --sync`; the sibling's adoption is a follow-up, `T-MISTER-SYNC-COLUMN`) |
| `T-GUEST-PROFILER` | Inclusive and exclusive cycles per JSR target and interrupt handler, over DAP and MCP, behind a feature | DB-3 | v3.7.4 wave 5 (**done**, #730: the `guest-profiler` feature) |
| `T-DBG-CONTROLLER-SHIFT` | A controller strobe and shift-register view | DB-5 | v3.7.4 wave 5 (**done**, #730) |
| `T-MISTER-SYNC-COLUMN` | Adopt the oracle's opt-in SYNC column in the sibling: `tb/checkpoint.h` accepts flag bit 4, the RTL drives SYNC gated off during DMA halt and transfer cycles, and the goldens are exported with `--sync` | DB-2 follow-up (#730) | unscheduled, at the maintainer's choice (not taken in v3.8.2: it needs every golden exported again with `--sync`, which belongs to a re-pin) |
| `T-LUA-DAP-THREAD` | Lua debugging as a DAP thread (native only) | DB-4 | v3.7.4 wave 5 (**done**, #736) |
| `T-LUA-DAP-EVENT-LOGS` | Keep the core's exec / access / interrupt logs across partial `run_frame` calls and instruction steps, so a debugged Lua script's `onExec` / `onRead` / `onWrite` / `onNmi` / `onIrq` callbacks see whole frames under `rustynes-dap` (#736 review) | DB-4 follow-up | v3.7.4 wave 5 (**done**, #736) |
| `T-LUA-DAP-FOLLOWUPS` | The Lua DAP thread's review follow-ups (#736): a step kept across the `emu.run` driver's yield and across sibling `onFrame` callbacks, tail calls and coroutine identity in step over / out, a Lua `pause` or `continue` that leaves a 6502 step intact, deferred answers before a step's `stopped`, retiring a thread with no script entry, zero-based client line numbers, a stop handler's destructor run by engine teardown that reinstalls a clone-holding handler (re-forming the `State` cycle), and a shadow stack kept across an `onFrame` `emu:setState` that moves PC / S without a timeline change (`docs/dap-debugger.md`, "Not done"). Added at the v3.7.4 docs sweep from Antigravity's non-blocking items on #736 (rounds 14:52 to 16:20 UTC, 2026-12-13): `State::swap_handler` stores `has_handler` after the `handler` lock is dropped, so concurrent `set_handler` / `teardown` calls can leave the flag out of order with the handler (`lua_debug.rs`, about line 295); the stale constant-mask comments on `ScriptEngine::new_debuggable` (`rustynes-script` `lib.rs:254`, "widens to line events only while something is armed") and `State::line_events` (`lua_debug.rs:183`, "only an armed hook asks for them"), where the hook always requests line events and serves them only while armed (ADR 0052); a per-line `String` allocation of the chunk name in `on_line` while anything is armed; `stop.frames().len()` in the DAP `scopes` request clones the whole frame vector for a bounds check (`rustynes-dap` `lua.rs`, about line 476; a `LuaStop::frame_count` would do); `source.lines().count()` does not count a lone CR as a line break, as Lua's lexer does, so breakpoints past line 1 of a CR-only script are refused (`lua.rs`, about line 122); a custom `LuaStopHandler::on_stop` that panics into a host that catches the unwind leaves `has_handler` / `armed_now` set with no handler (the DAP adapter does not catch it); `LuaStop::children` stops at `MAX_CHILDREN` (256) entries with no truncation marker, and locals / upvalues at `MAX_VARS`; and the nitpicks: the duplicate `frameId` comment in the `evaluate` arm and the redundant block around the `getlocal` loop in `LuaStop::lookup` (the CONTRIBUTING / SECURITY comma nitpicks were fixed in the sweep itself) **DONE v3.7.6**: every item held and is fixed. Two step cases remain that Lua records too little to decide (`docs/dap-debugger.md`, "Not done") | DB-4 follow-up | v3.7.6 |
| `T-COMPOSITE-BOARD-STAGE` | The board-level composite output stage as an optional filter, from published schematics. **DONE v3.7.4** (#738): `BoardStage` FIR behind the signal-decode `board_stage` knob, default off | VC-1 | v3.7.4 wave 5 |
| `T-PALETTE-DECODER-MATRICES` | Palette presets from datasheet decoder matrices. **DONE v3.7.4** (#738): textbook and Sony CXA1870S Japan / USA presets in the palette selector | VC-2 | v3.7.4 wave 5 |
| `T-SIGNAL-DECODE-LEFT-EDGE` | The signal-decode pass's main window loop uses a truncating `% 8`, so the leftmost pixels decode with a wrong subcarrier phase (found in the #738 review; red `#[ignore]` test pinned). Fixing it changes the pass's output, so it needs a maintainer decision. **DONE v3.7.4** (#740, maintainer-approved 2026-12-13): non-negative `floor - col * 8` index in the main loop, shader and CPU mirror; the test is un-ignored | VC-1 follow-up | v3.7.4 wave 5 (**done**, #740) |
| `T-HORI-TRACK-DEVICE` | The Hori Track device, BestEffort | IN-2 | v3.7.4 wave 5 (**done**, #739: `$4017` D1 beside the P2 pad; ID bits and post-report reads are BestEffort picks) |
| `T-FAMICOM-DATA-RECORDER` | The Famicom Data Recorder, WAV or TAP, with movie and snapshot support | IN-3 | v3.7.4 wave 5 (**done**, #739: WAV only, since the wiki defines no Famicom TAP format; Family BASIC SAVE/LOAD round trip passes; the Family BASIC keyboard scan fixed on the way) |
| `T-FAMICOM-NETWORK-CONTROLLER` | The Famicom Network Controller (NES 2.0 `$3B`) | IN-4 | v3.7.4 wave 5 (**done**, #739) |
| `T-POWERPAD-GESTURE-CHECK` | `powerpadgesture` run locally, result recorded | IN-5 | v3.7.4 wave 5 (**done**, #739: CONFIRMED-CORRECT, `docs/accuracy-ledger.md`) |
| `T-RAINBOW-682` | Rainbow (682), BestEffort and tiered, Wi-Fi stubbed; only `NES/mapper-doc.md` read (MD-1). **DONE v3.7.4** (#731 tier 1, banking and both IRQs; #732 tiers 2-3, audio and the extended video modes). Remaining: the ESP Wi-Fi link is stubbed by decision (MD-1), and the sprite-window read batching is a recorded approximation (`docs/accuracy-ledger.md`) | MP-8 | v3.7.4 wave 5 |
| `T-TAS-CONSOLE-VERIFIED` | 3-5 console-verified TASVideos movies replayed under `commercial-roms` | TI-2 | v3.7.4 wave 5 (**done**, #734: five movies, four replayable, all four DESYNC and recorded) |
| `T-TAS-DESYNC-TRIAGE` | Why the four console-verified movies desync. **Done in v3.8.0** (`docs/accuracy-ledger.md`, "TI-2"): *Lolo 2* never did; 10-Yard Fight and Adventure Island leave the recording at its core's power-on timing, where RustyNES and MesenCE agree; Alfred Chicken started with `T-PPU-POWER-ON-PARITY`, and a part of it stays the recorder's. Staging 7280M's dump (SHA-1 D3F8CFD7...) is still open | TI-2 follow-up | v3.8.0 (**done**) |
| `T-PPU-POWER-ON-PARITY` | The odd-frame dot skip fell on the first, third and fifth frames after power-on; the wiki's power-up table and Visual 2C02 page make the first frame an even one. **Done in v3.8.0**: the parity is a toggle of its own (`docs/accuracy-ledger.md`, "TI-2"). The MiSTer core needs `frame_odd` to reset to 1 | T-TAS-DESYNC-TRIAGE | v3.8.0 (**done** here; MiSTer follows) |
| `T-PPU-WARM-RESET` | The Reset button follows the wiki for each console (maintainer, 2026-12-19). **Done in v3.8.0** here: on the front-loading NES model Reset restarts the PPU's picture, parity, colour phase and scroll as well; on the Famicom model the PPU runs on. The MiSTer core already restarts them, and has no Famicom mode | T-PPU-POWER-ON-PARITY | v3.8.0 (**done** here) |
| `T-VS-PAGES` | **Done (v3.8.0).** The Vs. System as its nesdev pages give it: no short frame on the RGB PPUs, the 40 KiB mapper 99 board's second `$8000` bank, open bus from its empty CHR socket, and the cabinet's 2 KiB of RAM on every UniSystem image (`docs/mappers.md`) | MiSTer FB-15 (ledger 3.149) | v3.8.0 (**done**) |
| `T-VS-DUAL-RAM-OWNER` | **Done (v3.8.0).** The shared 2 KiB of a Vs. DualSystem answers one CPU at a time, by the main CPU's `$4016` bit 1, as nesdev "Vs. System" gives it. The belief that one game deadlocks under it was wrong: both combined dumps run frame for frame the same (`docs/mappers.md`) | T-VS-PAGES | v3.8.0 (**done**) |
| `T-PAL-FILTER-PHASE` | On PAL and Dendy the composite filter's phase alternates with the frame number. `NTSC_video`: "PAL and Dendy instead have an even number of color cycles per frame, so the color phase alignment does not change from frame to frame". Cosmetic, filter only. **Done in v3.8.2:** the phase stands still on PAL and Dendy; no framebuffer moves | T-PPU-POWER-ON-PARITY | v3.8.2 (**done**, #845) |
| `T-MOBILE-CHIP-REVISIONS` | Offer the late 2A03's repeated sample fetch (`Nes::set_dmc_unexpected_reload`) and the MMC5A (`Nes::set_mmc5_revision`) in the Android and iOS settings, as the desktop and the libretro core do. Needs a `rustynes-mobile` call, both apps' settings screens and their strings. **Done in v3.8.2** in both apps, off by default, in English and Spanish. The Swift was written without a compiler here; the iOS workflow builds it | ACC-10, AO-12 | v3.8.2 (**done**, #845) |
| `T-MMC5-SPLIT` | The MMC5 split in ExRAM modes 2 and 3 (**done**, v3.8.0); tile columns 0 and 1 drawn with the row of the line before, which the wiki page does not settle (`docs/accuracy-ledger.md`) | v3.8.0 review | open: needs a capture from a cartridge |
| `T-MESENCE-CHANGELOG-CHECKS` | MesenCE 2.2.0 changelog entries turned into wiki-sourced checks and black-box comparisons (MD-4) | RS-2 | v3.7.4 wave 5 (**done**, #734) |
| `T-FDSMON-LICENCE` | `fdsmon`'s licence checked before any use as an FDS smoke ROM | RS-4 | v3.7.4 wave 5 (**done**, #734: no licence, not used) |
| `T-OAM-DECAY-WINDOW-OBS` | *Battletoads* with OAM decay on, observed and recorded; the window stays (MD-10) | AO-10, D9 | v3.7.4 wave 5 (**done**, #729: *Battletoads* stage 1 hangs with decay on; window unchanged) |
| `T-PPU-VARIANTS-READBACK` | Palette and OAMDATA readback per PPU variant audited against `PpuRevision` | AO-11 | v3.7.4 wave 5 (**done**, #729: the Vs. RGB PPUs reading palette RAM deferred there, fixed in v3.8.0) |
| `T-MMC5A-REVISION` | An optional MMC5A revision | AO-12 | v3.7.4 wave 5 (**done**, #729: `Mmc5Revision::Mmc5A`, opt-in; a frontend control in v3.8.0) |
| `T-N163-SOUNDRAM-INIT` | The N163 sound-RAM init ROMs run locally | AO-13 | v3.7.4 wave 5 (**done**, #729) |
| `T-WIKI-EDIT-AUDIT-2611` | The 2026-11 wiki edits (mappers 179, 345, 359, 016, the Bandai FCG pinout, MMC5) audited against the code | AO-14 | v3.7.4 wave 5 (**done**, #729) |
| `T-LOWPRIO-MAPPER-CHECKS` | Namco 108 power-on, 180 oversize PRG, 16 save size, 168 CHR-NVRAM, BNROM bus conflicts, the DMC-DMA extra joypad clock | AO-15 | v3.7.4 wave 5 (**done**, #729: 180 oversize and BNROM bus conflicts fixed, the 180 rule ported in sibling #89; mapper 16 submapper 5's EEPROM deferred there, fixed in v3.8.0) |
| `T-MISTER-FPGA-PEER-COMPARE` | The FPGA AccuracyCoin ranking read by hand and compared | AM-5 | v3.7.4 wave 5 (**done**, #734: no comparable sibling score until a bitstream runs on hardware) |
| `T-FDS-TOBIDASE-FILECOUNT` | **Done (v3.7.6): the game plays** (`docs/accuracy-ledger.md`, "The FDS batch"). *Tobidase Daisakusen* (FDS) rewrites its file-amount block after Start and retries for ever on "PLEASE WAIT" (MesenCE shows "PLACE SIDE B"). #734 fixed the `$4025.D4` CRC-transfer write; the re-read still gets `$00 $00` CRC bytes and a `$02` where the next block's `$03` should be. Model how the controller frames a rewritten block, from documentation | #717 follow-up | v3.7.6 |
| `T-FDS-D4-POSITION` | The `$4025.D4` CRC-transfer write stored or dropped a `$4024` byte by whether the head sat inside an image block or in a synthesized gap (MiSTer sibling ledger 3.141, `fdswrite544`) | sibling port of #734 | v3.7.4 wave 5 (**done**, #742, AO-16: position-independent; the `$55`/`$5B` readback was the image block's re-synthesized CRC). **Reversed in v3.7.6; do not restore it.** At the end of every block the BIOS writes `$4024` once more and only then sets D4 (`EndOfBlkWrite`). #742 stored that byte where the CRC belongs, which would fail the BIOS's read-back with error 27 once the gap is written. It is not what broke disk saves: they already failed with error $24 in every release tried back to v1.2.0. A D4-set transfer now always sends the CRC register, at any position. The MiSTer core and its `fdswrite544` stimulus still follow #742 (sibling ledger 3.141) |
| `T-EEPROM-BATTERY-GATE` | A battery round trip through the 24C02 of mapper 16/5 and the Datach main unit, over I2C from the wiki | digest follow-up | v3.7.4 wave 5 (**done**, #734) |
| `T-AGY-TEMPLATE-733-FOLLOWUPS` | The non-blocking items from agy's final round on #733, for the `antigravity-pr-review` template, then a re-sync: the `_nn_drift` check fails on unmatched names or zero matches; `set +e` in the SIGPIPE drain subshells; the denied-host allowlist drops space, `LC_ALL=C sort -u` after `cut`; `here` through `readlink -f "$0"`; the trap-order check ignores comment lines; the #733 CHANGELOG wrap. **DONE here v3.8.0** (selftest 456 to 461 checks, each changed line confirmed by a mutant); the two scripts changed in this repository first, so the template still needs the same patch | #733 follow-up | v3.8.0 |
| `T-EPSM-YM2608-RUST` | EPSM (NES 2.0 console type `3` in byte 7, extended console type `$4` in byte 13's low nibble): the board's YMF288 (OPN3-L), a YM2608 without ADPCM-B, reimplemented in pure Rust from Yamaha's documentation; no ymfm dependency (MD-2). v3.7.5's sole focus; plan [`archive/plans/v3.7.x/v3.7.5-plan.md`](archive/plans/v3.7.x/v3.7.5-plan.md); spec [`docs/epsm.md`](../docs/epsm.md); rhythm samples user-supplied, D-1 | AU-2 | v3.7.5 (**done**, #758 to #769) |
| `T-AUDIO-NSFE-LEVELS` | **Done (v3.8.0, maintainer 2026-12-19).** The Sunsoft 5B (-1.30 dB at volume 12) and the FDS (+7.00 dB) are at the levels of `nesdev_wiki/NSFe.xhtml`. The Namco 163 and the APU triangle stay (`docs/apu-2a03.md`, "Sunsoft 5B and FDS levels") | the VRC7 level fix | v3.8.0 (**done**) |
| `T-MISTER-EPSM` | The EPSM (YMF288) on the MiSTer core. Deferred from v3.7.5, which changes no RTL: the fitter margin was thin (`T-MISTER-FITTER-PRESSURE`) and the comparable VRC7 FM was itself deferred (`T-MISTER-VRC7-OPLL`). Both have changed for v3.8.0: by `quartus_map`, the core with v3.8.0's features is 27,147 ALMs and 194 M10Ks off-die, where the same estimate gives v3.7.5's 33,705 ALMs (its fitted count is 33,536). Whether the YMF288 then fits is not measured. v3.7.5's sibling work is a re-pin and `VERIFY=1` showing no stem moved; plan [`archive/plans/v3.7.x/v3.7.5-plan.md`](archive/plans/v3.7.x/v3.7.5-plan.md) | AU-2 | unscheduled: a release after v3.8.2, not named yet (maintainer, 2026-12-26) |
| `T-EPSM-RHYTHM-DECODER` | The EPSM rhythm unit's ADPCM decoder and the user-supplied rhythm-ROM loading (frontend and libretro). Deferred by D-3 (2026-12-15), **reopened 2026-12-17**: the step table is published (Dialogic, 1988) and the rest was measured on a black-box emulator with our own data ([`docs/epsm.md`](../docs/epsm.md), "Rhythm unit"). BestEffort. Still open: a real chip, and whether the YMF288's samples equal the YM2608's (question 2) | AU-2 | v3.7.5 (**done**, #764, #766) |
| `T-EPSM-DMC-SYNC-PARITY` | The nesdev wiki's DMC DMA sync (`STx $4015` / `STx zp` / `STx zp`) is said to leave the next instruction on a PUT cycle. Measured with `tests/roms/epsm/epsm_sync_probe.nes` (the wiki's controller-strobe method), MesenCE 2.2.1 (black box, MD-4) and RustyNES both leave a GET cycle, with identical results on all four probe cases, while both agree with the wiki's OAM DMA sync. RustyNES matches the reference, so the EPSM OUT1 latch rule stands and the DMC-synced G2 test pads three cycles. Open: whether hardware follows the wiki's wording; if it does, both emulators mis-time DMC-synced EPSM programs (the wiki lists a program that uses this sync). Needs a hardware run of the probe ROM | AU-2 | needs hardware |
| `T-LUMACODE-CAPTURE` | Pixel-exact ground-truth captures with a Lumacode PPU digitizer compared against oracle frames: real-console PPU evidence that can adjudicate the open-bus decay and other PPU claims. It does not close ADR 0043's hardware-verification gap, which still needs the MiSTer board session and the mobile device runs. The hardware will be bought, no deadline (MD-6) | TI-3 | future, no release |
| `T-M136-TXC-FOLLOWUPS` | Mapper 136 (Sachen 3011): the legacy `$00` write replayed on a read of a `$4100` mirror (`addr & $0103 == $0100`, kept by #709 so no behaviour moved), and the shared TXC accumulator's three-bit split where the wiki's 136 increments bits 0-3 and inverts 0-3 and 4-5 separately (`docs/mappers.md`, "136 (Sachen 3011), read decode"). Minted in the v3.7.4 audit of #709's final Antigravity round, which asked for a ticket to cite | #709 review | **done (v3.7.4 wave 5)**: the JV001 rewritten from `INES_Mapper_136` (`docs/mappers.md`, "v3.7.4 wave 5") |
| `T-WEB-SW-FOLLOWUPS` | What the reviews of #795 left about the web version's service worker. (1) Store a response only with status 200, not any `ok` one. (2) A redirect as the fallback page: a host that sends `/` to `/index.html`. (3) Run the browser scenarios in CI; the 41 checks of #795 were run by hand in Chromium against real builds, and unit tests with mocked caches would not have shown the fault that mattered. Gate: each taken one has a scenario that fails without it. **Done in v3.8.2**, all three, with 23 service worker scenarios in CI | #795 reviews | v3.8.2 (**done**, #846) |
| `T-CI-FRAMETIME-RETRY` | The relative frame-time gate (`scripts/bench_relative_check.sh`) should run a failing bench a second time, once, before it fails. On `main`, 2026-12-20 (`854497d3`, documents and strings only), `nestest_fast` read +12.10 % against its 10 % limit, and -0.47 % on the rerun of the same commit. A real regression fails twice. Gate: a planted slowdown still fails; one slow first run passes and is reported | `main` after #791 | v3.8.1 (**done**: one more A/B of both commits when the first fails, the second decides, a pass on the rerun is a warning and a step-summary line; `scripts/bench_relative_check-selftest.sh` in CI's lint job, 11 checks: a 25 % slowdown fails after the rerun, a +12.5 % first run that reruns flat passes and is reported, a contended rerun keeps the first failure, a missing estimate fails without a rerun; each guard's mutant caught) |
| `T-VRC7-FOLLOWUPS` | Small items from the reviews of #789: the debugger's VRC7 row in a build without `mapper-audio`, a test that the sound resumes after `$0F` bit 2, and the test that reads fixed snapshot offsets. **Done in v3.8.2:** all three | #789 reviews | v3.8.2 (**done**, #845) |
| `T-PROV-SCAN-FOLLOWUPS` | From the last review of #792. The crate-level licence audit counts the GeraNES files only, so it would let `rustynes-frontend` say "or later" while the CC BY-SA 4.0 Game Genie tables are in it; the citation scan joins sentences across `?` and `!`, misses "the A and the B", and reads a hyphenated file name from its last part; its time-bound test can fail on a slow runner; MAME's `vsnes.cpp` header was not read, so its entry rests on the README; and *Vs. Mahjong*'s DualSystem flag rests on a search engine's quotation. Gate: a test for each rule changed. **Done in v3.8.2** but for two that stay as they are: MAME's header may not be opened (the firewall), and no better public source was found for the DualSystem flag | #792 reviews | v3.8.2 (**done**, #846) |
| `T-VS-RAM-FOLLOWUPS` | From the last review of #785, none of which changes a game. (1) `read_out1` ignores bytes after its 45 and takes levels other than 0 and 1, times out of order, and a first level that disagrees with `main_bit1`: refuse a damaged DualSystem state. (2) `vs_ram_read` / `vs_ram_write` end in a wildcard arm and ask twice which site answers: name every site. (3) `take_vs_mainsub_edge` leaves `vs_4016_first` set on the sub console, where nothing reads it. (4) On a board with its own 8 KiB, `sram()` is 8 KiB and the CPU's window 2 KiB: check that no debugger, cheat or RetroAchievements view takes one for the other, and decide whether a 2 KiB `.sav` from another emulator loads. (5) `VsRamOwner::has_access` gives an access older than its five entries the oldest entry's level: say so in its comment. (6) Two test helpers: `wait(1)` underflows, and the light gun's target is counted as whole. Gate: a red test for (1); the rest by inspection. **Done in v3.8.2:** (1) refuses a damaged list, a write in the future included; (2), (3) and (6) tidied; (4) checked; (5) had been done already. Whether a 2 KiB `.sav` from another emulator loads on a board model with 8 KiB is a decision, not a repair: it is refused, as before | #785 review | v3.8.2 (**done**, #845) |
| `T-DMC-DMA-READ-ALIGNMENT` | Four ROMs fail: `dma_4016_read`, `dma_2007_read`, `double_2007_read` of `dmc_dma_during_read4`, and `read_joy3/thorough_test` (measured outputs and the allowed ones: `docs/accuracy-ledger.md`). Reported as passing from v1.0.0 to v3.8.2 by tests that could not fail; found in v3.8.3. A fix changes what a program reads, so it needs a rise of the emulation epoch | v3.8.3 audit (TO-01, UN-04) | v3.8.3 (tests); the fix needs a decision on the epoch |
| `T-FDS-REFUSAL-REPORT` | A refused disk save (`Nes::take_disk_save_refusal`) is not always reported. Reporting only: the saved image is the same either way. (1) The reason is recorded when the motor stops or the disk comes out, so a program closed after a given-up block with the motor still on saves the old image without saying why. (2) Run-ahead, and a failed restore, load a snapshot, which clears a reason the host has not read yet. (3) Only the desktop and libretro builds log it; the Android and iOS apps do not ask. Gate: a test for each of the first two, and a log line on both phones. **Done in v3.8.2:** a game closed in the middle of a write says so, the reason is carried over the state that run-ahead loads each frame, a state that fails to load no longer clears it, and both phone apps ask and log it. A damaged or unreadable disk save is no longer written over on any of those hosts | CodeRabbit on #776 | v3.8.2 (**done**, #838) |
| `T-FDS-WRITE-CORNERS` | Corners of the Disk System write path that the BIOS cannot reach, from the last review of #776. A program that stays in write mode across blocks and is cut off loses the block it had just finished (the previous image stays whole); a shorter rewrite on a disk with its own block order can drop a data block that has no header; a file that grows into the gap before an orphaned empty data block is refused; `disk_dirty` is set before the image changes, so an autosaving host may write an unchanged file; `$4023.D1` = 0 sets the volume envelope's disable bit, which the wiki only guesses at. Gate: a red test for each one taken, and `fds_bios_save` stays green | CodeRabbit and Antigravity on #776 | v3.9.x (carried again at v3.8.1: each item changes the FDS write path, and the `$4023.D1` one can move audio samples, which v3.8.1 may not do at `EMULATION_EPOCH` 14) |
| `T-FDS-STATE-WIRE-EDITS` | **Done (v3.7.6): FDS state version 6 carries the wire.** Before it, the oracle's FDS save state did not carry edits that existed only on the synthesized wire image. `rebuild_wire()` rebuilt the wire from the saved raw side on every state load (`crates/rustynes-mappers/src/fds.rs`), so a byte written at a CRC or gap position outside the side's blocks was lost across a save and restore, and a read afterwards differed from an uninterrupted run. This predated #742 for writes with `$4025.D4` clear; #742 extended it to a byte latched through `$4024`. Gate: a save-state round trip after such a write reads the written byte, with a mutant that drops it caught. Also noted under `T-MISTER-FDS-RAW-STREAM`, where it was first recorded | CodeRabbit on #742 | v3.7.6 |
| `T-BESTEFFORT-217-BOARDS` | v3.7.3 known issue KI-3: v3.7.2's BestEffort boards are unverified (196's iNES 1.0 heuristic, 199's FS309 bank registers, 558's EEPROM not modelled, 222's *Super Bros. 8* split). The plan put it in wave 2 ("implement what the refreshed wiki mirror documents for each, test first"); no v3.7.4 PR touched those four boards (`git log v3.7.3..main` on `m196_mrcm.rs`, `m199_fs309.rs`, `m558_yc0309.rs`, `m222_ctc31.rs` is empty), so it is open at the docs sweep (2026-12-14). **Done as far as the documentation reaches (v3.7.4, #744):** 558's Yànchéng 93C66 EEPROM is modelled from the page plus the part's datasheet and battery-saved (512-byte PRG-NVRAM picks it); 196 and 199 match every statement on their pages; 222's page defers to FCEUX's source, so the *Super Bros. 8* split stays open. All four stay BestEffort, each reason recorded at the site, in `docs/mappers.md` and in STATUS. Six 196 and two 222 local dumps boot; no 199 or 558 dump exists locally. What remains needs a dump (558 Yànchéng, 199) or a black-box output oracle (222). **Deferred from #744's final Antigravity round** (non-blocking, each to be checked against the code when taken): `Yc0309::load_state` should check the version byte before the length, so a future layout of a different size reports `UnsupportedVersion` rather than `WrongLength`; `board_len` should move inside the `if self.eeprom.is_some()` branch that alone uses it; tests that extra SK clocks in `Phase::Done` with CS still high are ignored, and for the `"save"` entries in `Yc0309::debug_info()`; nitpicks: parenthesize the `data_out == Some(true) && phase == Phase::Idle` term inside `!(...)` in `eeprom_93c66.rs` (about line 419) or bind it to a local `showing_ready`, and compare `prg_nvram_size` against a `u32` constant in `nvram_selects_eeprom` rather than casting it to `usize` | plan KI-3 | v3.7.4 (#744, done as far as the documentation reaches); the review follow-ups in v3.8.0: **both tests added** (`crates/rustynes-mappers/tests/yc0309_93c66_eeprom.rs`); the `load_state` order, `board_len` and the two nitpicks are edits to `m558_yc0309.rs` and `eeprom_93c66.rs`. The mapper branches they waited for have merged (#775, #781, #784), so nothing holds them; still open **v3.8.1: the four source edits done**: `Yc0309::load_state` reads the version before the length (red first: a longer blob of a newer version was `WrongLength`), `board_len` moved into the branch that uses it, the `showing_ready` local in `eeprom_93c66.rs`, and `nvram_selects_eeprom` compares as `u32` |
| `T-MISTER-REGION-P22` | The sibling's `region_mutations.json` P22 ("a region change does not reset the console") is NOT CAUGHT: `emu-region` passes with `region_change` removed from the reset term, at v3.7.3 (`5dad357`) as well. A stimulus or claim that sees the reset | sibling #88 | v3.8.1 (**done**, S2.8) |
| `T-MISTER-SS-MUTANT-FINDS` | The sibling's `ss_mutations.json` R1 (mutant 0), R5 (mutant 1) and R10 are PATCH-ERROR: their `find` strings no longer occur in `rtl/emu.sv` / `rtl/savestate.sv`, neither changed since v3.7.2. Re-aim each at its current source and re-run `make -C tb mutants` | sibling #88 | v3.8.1 (**done**, S2.8) |
| `T-MISTER-APU-MUTANT-MISSES` | The six `tb/apu_mutations.json` rows sibling #88 retired as stimulus-blind (the controller mask's bit 4, the ninth-read fill, the DMA halt's held bus value, point C's `ce` gate, open bus ignoring writes, a DMA read leaving the open-bus latch); each returns with a stimulus that reaches its distinguishing case | sibling #88 | v3.8.2 (**done**: sibling #107; the stimulus `apumiss630` reaches all six, mutants M1 to M6, and found one more difference, ledger 3.175) |
| `T-MISTER-M180-NES2-COMMENT` | `rtl/cart/cart.sv`'s mapper 180 comment quotes `UxROM`'s "an NES 2.0 header must be used" sentence, while `m180_bank` checks only the bank count (an iNES 1.0 image past 128 KiB also gets the whole byte). Recorded in the sibling's `docs/rung7-mappers.md`, ledger 3.142 and CHANGELOG Known issues; amend the comment at the next `rtl/` edit, so the v3.7.4 seed-11 bitstreams stay built from the RTL in the tree | Antigravity on sibling #89 | v3.8.0 (**done**: the comment says the header is not checked, sibling #95; found done at v3.8.1's sweep) |
| `T-ANCHOR-AUDIT-QUOTED-VERSION` | `release_anchor_audit`'s codename check reads any `"` within 40 characters after the current version as an opening codename quote, so a quoted phrase that ends in the version (a section title such as "Resolved in" followed by the version) fails the cut once that version becomes current. The v3.7.4 cut reworded such a phrase in this file rather than fix the parser. Fix: accept a codename quote only where the shape `vX.Y.Z "Name"` (whitespace, then the quote) holds, with a red test on the v3.7.4 phrase and a mutant **DONE v3.7.6**: the quote must be separated from the version by whitespace | Antigravity on the v3.7.4 release PR | v3.7.6 |
| `T-MISTER-KI1-WRITEBACK-FINISH` | **Closed, would do harm (maintainer, 2026-12-20):** by the time the next cartridge's mount reaches the core, the MiSTer framework has switched the host file to the next game, so a write-back allowed to finish would write the old game's RAM into the next game's `.sav`. Cut-both stays, as a known limit: a save is cut short only when a game is started before MiSTer's "Saving..." message has gone, and the CHANGELOG and README of both repositories say so. No RTL change. Was: v3.7.4 known issue KI-1: from the next cartridge's mount `save_ctl` stops a battery write-back already under way as well as a load (sibling #84), and does not retry it, where the plan's KI-1 row proposed letting the write-back finish and cancelling only the load. Whether a cut write-back can leave the outgoing game's `.sav` part old and part new is not established. Fix: let a write-back under way finish before the new mount is accepted and cancel only a load, with a `save_ctl` / `save-gate` claim that fails first on the v3.7.4 RTL, a mutant caught, both ladders, and a new seed sweep with the bitstreams. Whether `Main_MiSTer` switches the host file no earlier than the core accepts the mount stays the board question of `T-MISTER-SAVE-XFER-ACROSS-LOAD` | maintainer decision, 2026-12-14 (v3.7.4 cut) | the next sibling `rtl/` change |

## Tickets for v3.8.1 (minted 2026-12-21)

Minted for the remediation release on v3.8.0, in two passes on 2026-12-21: the
first draft of the plan (from the release survey) and its Sprint 0 rewrite, which
consolidated every open point of the v3.8.0 session. The plan,
[`plans/v3.8.1-plan.md`](plans/v3.8.1-plan.md), holds each ticket's evidence,
source and acceptance criterion; the Row column names its row there. The MiSTer
tickets were first listed in the sibling's CHANGELOG `[Unreleased]` and are
mirrored here. Tickets carried from earlier releases keep their own rows above.

| Ticket | What | Row | Slot |
| --- | --- | --- | --- |
| `T-SLIP-STRAYS` | Stray ignored files in the main checkout (maintainer, by hand) | S0.2 | v3.8.1 (**done** 2026-12-23: read and deleted) |
| `T-REVIEW-800-REPLIES` | Replies owed on oracle #800 (agy rounds 22:15, 22:26, 06:05, 06:20; CodeRabbit's findings) | S0.3 | v3.8.1 (**done**: one comment on #800, 2026-12-21) |
| `T-REVIEW-95-ROUNDS` | Map sibling #94's and #95's open review items to their plan rows, on the PRs | S0.4 | v3.8.1 (**done**: one comment on each of the two sibling PRs, 2026-12-21) |
| `T-PROV-MISTER-NSF-VRC7` | **Closed (maintainer, 2026-12-21):** the disclosed `nsf.rs` read needs no ADR note (the sibling may read the oracle); the OPLL envelope article is fine as disclosed | S0.5 | closed |
| `T-SALVAGE-V380` | Salvage the v3.8.0 scratch tree with a manifest, then delete it once the maintainer confirms | S0.6 | v3.8.1 (**done**, 2026-12-21: evidence kept with a manifest, the scratch tree deleted) |
| `T-FIG-BUILD-DRIVER` | **Done (v3.8.0, f48b379a):** the figure rebuild driver is in the tree; verify only | S0.7 | v3.8.0 (done) |
| `T-MISTER-FDS-SAME-CYCLE-RACES` | The off-die build's three one-cycle FDS races, tests first, plus #94's comment, document and test-bench items | S1.1-S1.3, S1.13, S2.6, S3.3 | v3.8.1 (**done**: sibling #97; claims 15 to 17 red first, mutants D41 to D45 caught, no FDS stem moved, BIOS saves 16 of 16 in both builds) |
| `T-MISTER-BL-OFFSET-WIDTH` | The band-limited option's 29-bit remainder overflows on a second jump (ledger 3.157) | S1.4 | v3.8.1 (**done**: sibling #98; a 30-bit remainder, mutant A20) |
| `T-MISTER-NSF-BIOS-LOAD` | A BIOS load during an NSF tune boots the tune as NROM (ledger 3.158) | S1.5 | v3.8.1 (**done**: sibling #98; mutant N30) |
| `T-MISTER-NSF-MMC5-READS` | An MMC5 tune's reads of `$5010` and `$5015` see open bus | S1.6 | v3.8.1 (**done**: sibling #98; mutant N31) |
| `T-MISTER-NSF-BANKS-INDEX` | `nsf.sv` indexes `banks [6:15]` with 0..5 below `$6000` | S1.7 | v3.8.1 (**done**: sibling #98; `nsf-bank-x-gate`, mutant N33) |
| `T-MISTER-NSF-HEADER-BYTE0` | `nsf_header.sv` drops byte 0 when `start` and `wr` share a clock | S1.8 | v3.8.1 (**done**: sibling #98; mutant N32) |
| `T-MISTER-PPU-WARM-HOLD-SYNC` | The warm-reset hold puts the asynchronous `rst_n` in a synchronous enable | S1.9 | v3.8.1 (**done**: sibling #98; `ppu_warm`, a synchronous clear, and `check_async_hold.py`; ledger 3.146 corrected) |
| `T-MISTER-ZAPPER-LINE0` | The light line's `0 - 1` at scanline 0, dot 0 | S1.10 | v3.8.1 (**done**: sibling #98; mutant P19) |
| `T-MISTER-OSD-VS-PAGE` | The Vs. System OSD page stays open on a refused ROM | S1.11 | v3.8.1 (**done**: sibling #98; mutant V24) |
| `T-MISTER-2C05-OPEN-BUS` | A 2C05 `$2002` read does not refresh open-bus bits 4:0 with the ID (measure the oracle first) | S1.12 | v3.8.1 (**done**: measured, not changed; the oracle and the core agree, ledger 3.159) |
| `T-MISTER-VRC7-FM-COMMENT` | `[M]` citations for `vrc7_fm.sv`'s `quiet` threshold and tremolo constants | S1.14 | v3.8.1 (**done**: sibling #101) |
| `T-MISTER-V380-NITPICKS` | Small RTL and harness tidying from #95's review | S1.14 | v3.8.1 (**done**: sibling #101) |
| `T-MISTER-NSF-CALLS-GATE` | `check_nsf.py`'s call comparison can pass vacuously or crash | S2.1 | v3.8.1 (**done**: sibling #101; 27 self-test cases, mutant N36; its later review items are `T-MISTER-NSF-CALLS-GATE-FOLLOWUPS`) |
| `T-MISTER-NSF-MUT-N12-N13` | Mutation rows N12 and N13 test other than their names | S2.2 | v3.8.1 (**done**: sibling #101) |
| `T-MISTER-VRC7-PULSE-CHECK` | The mid-sample `$E000` check cannot see a pulse ignored; row S50's name | S2.3 | v3.8.1 (**done**: sibling #101; rows S57 and S58) |
| `T-MISTER-CPU-MAIN-NSF` | `cpu_main.cpp` against the RTL: song 0 and clamping, `--nsf-chips`, `FM_LATE` | S2.4 | v3.8.1 (**done**: sibling #101) |
| `T-MISTER-RUN-MUTANTS-LOAD` | `run_mutants.py`'s `load()` error sentinel, `KeyError`, no self-test | S2.5 | v3.8.1 (**done**: sibling #101; eleven self-test tables) |
| `T-AGY-SIBLING-GATE` | The sibling's agy check is green whatever it finds | S2.7 | v3.8.2 (**done**: sibling #100 made the review post an `agy-review` status, a required check since 2026-12-23; on sibling #107 a blocking finding turned it to `failure` on 2026-12-26, and only the maintainer's recorded acknowledgement of that commit let it pass) |
| `T-MISTER-RENDER-GRAPHS-DEAD` | Remove the sibling's dead copy of `render_graphs.py` | S2.9 | v3.8.1 (**done**: sibling #101) |
| `T-MISTER-MDLINT-QUARTUS` | `quartus/README.md`'s five MD014 findings | S2.10 | v3.8.1 (**done**: sibling #96, with a markdownlint CI job) |
| `T-MISTER-V381-REPIN` | Re-pin, VERIFY, ladders, mutants, the seed rule and the v3.8.1 bitstreams | S3.1-S3.4 | v3.8.1 (**done**: pin `b88c1958`, `VERIFY=1` 339 of 339, both bitstreams on both releases) |
| `T-FRONTEND-INPUT-DOC` | `input.rs`'s backtick text | S4.1 | v3.8.1 (**done**: module doc, `SysAction::ToggleDebug` and the test comment name the RetroAchievements read-out) |
| `T-PPU-TRACE-LUA-V4` | `mesen2_ppu_trace.lua` writes schema v1; the diff tool needs v4 | S4.2 | v3.8.1 (**done** for the byte layout: the script writes schema 4, 123-byte records, and `ppu_trace_diff` loads them; checked with a stubbed `emu` table, not in Mesen2, so `cpu.cycleCount` is unconfirmed. `ppu_trace_diff` now also compares `oam_bus_copybuffer` and `data_buffer`; `docs/ppu-trace-tooling.md`) |
| `T-NSF-STATE-EXPANSION` | NSF save states keep the expansion chips (state v3) | S4.3 | done in v3.8.0 (#796); **verified v3.8.1**: `an_nsf_state_at_every_frame_changes_nothing` (six expansion chips, VRC7 included) and `save_state_keeps_every_chip_and_the_play_phase` pass on `main` 9f2e4ca0 |
| `T-GITIGNORE-RNCHALLENGE` | `.gitignore` lacks `/*.rnchallenge` | S4.4 | v3.8.1 (**done**: `/*.rnchallenge`; `git check-ignore -v race.rnchallenge` names it) |
| `T-CI-CACHE-CLEANUP-POLICY` | Replace the `pull_request_target` cache cleanup with a scheduled job on `main` (decided) | S4.5 | v3.8.1 (**done**: daily cron and `workflow_dispatch` on `main`, no `pull_request_target`, no checkout, `actionlint` clean; a read-only dry run against the live API on 2026-12-21 found one closed PR's cache, 108 MB, of 44 caches at 10.76 GB. After the merge the dispatched run and the scheduled ones succeeded; the one of 2026-12-23 deleted 12 caches of 4 closed PRs, 877,253,440 bytes) |
| `T-CI-PERSONAL-PATH-PARITY` | `personal_path_audit` passed locally and failed on CI: make both see the same files | S4.6 | v3.8.1 (**done**; the cause of the one miss cannot be found any more, closed at v3.8.2) |
| `T-SAFETY-ATTR-NOTES` | SAFETY coverage figures and `#[unsafe(no_mangle)]` notes (optional) | S4.8 | v3.8.1 (**done**. Recount on 9f2e4ca0, `unsafe {`/`fn`/`impl`/`extern` lines with `SAFETY` or `# Safety` in the 14 lines above: ios 38/38, cosim 31/31, frontend 55/56, cheevos 55/58, libretro 92/97, android 7/7, script 1/1. Every `unsafe` BLOCK is covered (`clippy::undocumented_unsafe_blocks` gates that); the uncovered lines are `unsafe extern` declaration blocks, one `unsafe extern "C" fn` pointer type and `unsafe extern "C" fn` definitions whose inner blocks carry the notes, and `RaClient`'s `unsafe impl Send`, whose note is 20 lines up. The "ios 25/38, cosim 16/31" figure is quoted nowhere in the tree. `#[unsafe(no_mangle)]`: ios 15/15, cosim 15/15, android 7/7 noted; libretro's two statics now carry a `// SAFETY:` note too) |
| `T-TOOLS-PUBLIC-HARNESSES` | The browser save harness, service-worker matrix and lock probe as public tests. **Done in v3.8.2:** the saves and the service worker in `tests/web/`, in Chromium and Firefox, and a test that forces the emulation lock's hand-over | S4.9 | v3.8.2 (**done**, #846) |
| `T-MAPPERS-B-FOLLOWUPS` | #775/#781 review leftovers (314, 245, 262, 233, 254, buffers) | S4.13 | v3.8.1 (**done**: 314's size test (`m314_refuses_wrong_sizes`), 245's pending-IRQ refusal (`m245_refuses_a_state_with_a_pending_irq`) and the reused buffer in `four_screen_headers.rs` were already on `main`; 262's `$6000` limit: a limit of `$8000` was caught, one of `$7000` survived, and `m262_register_decode_and_jumper` now writes `$6100` and `$7100` too, which catches both; 997bbb9a and 935aa436 under 233 were examined in v3.8.0 (`docs/mappers.md`, the v3.8.0 UNIF paragraph: 935aa436 is a mis-headered NROM collection, excluded); 55245071 (254 read as 14): decided, no override, `docs/mappers.md`) |
| `T-PERF-WALLCLOCK-380` | v3.8.0's wall-clock A/B against v3.7.6, never measured | S4.14 | v3.8.1 (**done** 2026-12-23): two idle-host runs; `flowing_palette_fast` reproduces at +1.83 % and +1.70 %, the other three workloads flip sign (`docs/performance.md`) |
| `T-WEB-PERF` | The web demo felt much slower than before: measure, profile, fix | S4.17 | v3.8.1 (**done**: `scripts/perf/web_demo_bench.py`, `web_profile_breakdown.py` and their tests. No regression: neither earlier build drew in Chrome. The core is 78.7% of the main thread. The renderer is 1.55-1.74x native CPU per frame (the core alone about 1.22-1.37x), measured at load 22-49. Run-ahead 0 and `+simd128` changed nothing; the idle-machine figure and Firefox moved to `T-WEB-FIREFOX-SLOW`) |
| `T-WEB-FIREFOX-SLOW` | Playwright's Firefox 148 runs the demo at about 10 emulated frames a second, on WebGPU and on WebGL2 alike, old build and new: diagnose on a user's Firefox and on an idle machine | S4.17, S4.18 | v3.8.1 (**done**, diagnosed, no emulator or frontend change: the slow Firefox is Playwright's build. It runs WebAssembly without the optimising compiler (`wasm_baselinejit` off fails with "no WebAssembly compiler available", with or without automation), and about 3x slower than Mozilla's baseline-only figure even so; why was not established. Mozilla's Firefox 162, unautomated, ran the demo at 58.7-60.7 emulated Hz on WebGL2, WebGPU and headless alike, against 15.9-24.8 for Playwright's build. A Gecko profile puts the core at 74.2% of the main thread, 12.8 ms a frame against 62.5 ms in Playwright's build, with Chrome's shape (`run_ppu_to` 20.4%). Measured at load 14-28, `docs/performance.md`. No idle-host figure: the load never fell under 14. Moved out: the idle-host Chrome and Firefox figures to `T-WEB-IDLE-BASELINE`, and `T-WEB-FIREFOX-WEBGL-CADENCE`) |
| `T-WEB-FIREFOX-WEBGL-CADENCE` | On the WebGL2 path (which Firefox took on the Linux test host), Mozilla's Firefox 162 fired `requestAnimationFrame` only 31-44 times a second while the demo emulated 59; on WebGPU it fired 60-64. Measured at load 14-20 with a callback probe, not a picture count. The picture count has a probe since v3.8.2 (#846); the figure is still owed. **Measured in v3.8.2, no fault:** 114.7 to 117.0 pictures a second on WebGL2 in eight runs on an idle machine, at 60 emulated; the low rate was the busy machine (`docs/performance.md`, "v3.8.2 release") | S4.18 | v3.8.2 (**done**, measured) |
| `T-WEB-IDLE-BASELINE` | The web demo has no figure from an idle host: `T-WEB-PERF` and `T-WEB-FIREFOX-SLOW` were both measured at load 14-49. **Measured in v3.8.2:** Chromium 159 60.1 emulated and 119 presented; Mozilla's Firefox 162 60.1 and 115 to 117, on WebGL2 and on WebGPU. The load was under 1.5 before each set and passed 2 in some of the Firefox runs, by the runs themselves (`docs/performance.md`, "v3.8.2 release") | S4.17, S4.18 | v3.8.2 (**done**, measured) |
| `T-CORE-HOTPATH-V381` | Byte-identical speed-ups of the core's hot paths, mainly for the web demo | S4.19 | v3.8.1 (**done**: two adopted, `Ppu::tick_general` on wasm32 and the frame-event guard. Under V8 the core takes 3.6-3.9% less time a frame, natively `full_frame` 0.6-3.5% less; output identical on the 361 test ROMs. Seven candidates rejected, three of them on timing after their instruction counts fell. Found: the shipped core always carries `debug-hooks`, 4.2-5.0% of its instructions, never benched before; `ab_check.sh --both-features`, `scripts/perf/wasm_core_bench/`. `docs/performance.md`) |
| `T-WEB-WASM-OPT-INLINE` | binaryen `-ocimfs 300` (limit one-caller inlining) cut the wasm32 core's instructions by another 1.0% on top of `tick_general`; it is a whole-page build flag (`crates/rustynes-frontend/web/index.html`) and was not timed. Counted in v3.8.2 (#846): the same output on 361 ROMs, 0.4% to 0.5% fewer instructions; not timed, and the flag is unchanged. **Timed in v3.8.2 and rejected:** the core within 0.5% either way, the renderer 0.1 to 0.5 ms a frame dearer, the page 1.4% smaller compressed | S4.19 | v3.8.2 (**done**, rejected) |
| `T-MISTER-RELEASE-RBF-BUILD-DATE` | `scripts/release-rbf.sh` refuses a bitstream built on an earlier day, so a release staged the next day skips it and its checks are run by hand: add a `--build-date` option | sibling #105 review | v3.8.2 (**done**: sibling #107; `--build-date YYYYMMDD`) |
| `T-WASM-CORE-BENCH-FOLLOWUPS` | `scripts/perf/wasm_core_bench/`: a CI build of it (it sits outside the workspace), one source for the `wasm-opt` flags it shares with the web build, paired per-round ratios. In the core: `handle_frame_events` taking only the two flags it uses, and an explicit native inline for `Ppu::tick_general` after a native A/B. **The tool's half came with v3.8.2** (#846). Open: the two changes in the core, which need a native A/B Looked at again in v3.8.3: neither change alters what the emulator does, both touch its hottest loop, and only two quiet-machine runs of `ab_check.sh` can say whether they help | #825 review | v3.9.0, with its quiet-machine timing |
| `T-FIG-EMBED-FONT-HARDENING` | `embed_font.py`'s refusal of an SVG that already has an `@font-face` scans the whole file: limit it to `<style>` elements, so a label holding that text is not refused (no diagram has one) | #823 review | v3.8.2 (**done**, #846) |
| `T-FIG-PIP-HASHES` | Pin the diagram font tooling's Python packages by hash, not by version alone | #822 review; maintainer 2026-12-22 | v3.8.2 (**done**, #846) |
| `T-DOCS-VIEWER-FOLLOWUPS` | The review items left open on the handbook's figure viewer (click to zoom and pan). **Done in v3.8.2;** one item, the order of `showModal`, was wrong | #816 review | v3.8.2 (**done**, #846) |
| `T-DOCS-SITE-BUILD-HARDENING` | The review items left open on the Zensical site build. **Done in v3.8.2** but for the shader count (`T-GFX-SHADER-COUNT`) | #814 review | v3.8.2 (**done**, #846) |
| `T-WEB-BENCH-FOLLOWUPS` | The review items left open on `scripts/perf/web_demo_bench.py` and its profile breakdown. **Done in v3.8.2;** its tests run in CI | #817 review | v3.8.2 (**done**, #846) |
| `T-WEB-SELFBENCH-HARDENING` | `web_demo_selfbench.py`: the server's shutdown can hang on a stalled client; the wrapper's exit status, its lock file, and the regular-file and permission checks. **Done in v3.8.2;** the shutdown does not hang, and a test holds that | #820 review | v3.8.2 (**done**, #846) |
| `T-FRONTEND-WS-BUDGET-FOLLOWUPS` | The script WebSocket's inbound budget: a bound for zero-byte messages and for many sockets, and a deterministic test in place of the sleep after a drain. **Done in v3.8.2:** a message counts 64 bytes more than its text, and at most eight sockets may be connecting, open or closing | #815 review | v3.8.2 (**done**, #845) |
| `T-AGY-MERGE-SCRIPT-HARDENING` | `scripts/ci/pr-merge-ready.sh`, here and in the MiSTer core: tests for a missing status and for the legacy fallback, a PR with an empty diff, a review stamped in the same second as the reply, and two PRs that share one head commit and so one review status. **Done in v3.8.2 here;** the MiSTer core's copy follows at its re-pin | #811 review | v3.8.2 (**done**, #846) |
| `T-MISTER-NSF-VRC7-ORACLE-TRACE` | Compare the MiSTer core's NSF VRC7 writes with a trace from RustyNES, not with the expected list alone. The obstacle: the two players reach INIT at different cycles, so the traces cannot be aligned as they are | MiSTer v3.8.1 test-bench track | v3.8.2 (**done**: sibling #107; RustyNES's chip is given the core's own writes: 3,616 moves of the sum, equal in cycle and value; mutant N39) |
| `T-MISTER-NSF-CALLS-GATE-FOLLOWUPS` | The NSF call gate's remaining review items: a beat that stalls after the cutoff, the DMC due check, the VRC7 pulse counter, `run_mutants.py`'s input validation, and row N13's wording | MiSTer v3.8.1 test-bench track | v3.8.2 (**done**: sibling #107; a stalled beat and a DMC tune's missing writes now fail) |
| `T-MISTER-ASYNC-HOLD-ARRAYS` | Six registers and memories that an asynchronous reset holds, as it held the three `T-MISTER-PPU-WARM-HOLD-SYNC` fixed: the PPU's `oam`, `palette` and `sec_oam`, and the CPU's `jammed`, `ptr_lo` and `rmw_val` | MiSTer v3.8.1 RTL track | v3.8.2 (**done**: sibling #107; the CPU's three registers are cleared by the reset; the PPU's memories were already right) |
| `T-MISTER-ZAPPER-LINE50-WIRING` | The light gun's `line50` input is wired in `nes_top.sv` and right by reading, but no gate exercises that connection | MiSTer v3.8.1 RTL track | v3.8.2 (**done**: sibling #107; the harness holds the gun's line against the PPU's on every run, mutant P24) |
| `T-MISTER-RUN-MUTANTS-BUILD-STEP` | `tb/mutate_apu.sh` has no build step, so in a fresh clone its unmutated baseline fails for want of `tb/roms/*.nes`; and its `INSTR_DIR` default is right only beside RustyNES | S3.2, 2026-12-22 | v3.8.2 (**done**: sibling #107; the APU table is `run_mutants.py`'s, `make -C tb apu-mutants`) |
| `T-MISTER-REGRESS-SILENT-SKIP` | `tb/regress.sh` counts a skipped battery of 5 or 6 gates as one skip: without the blargg `cpu_interrupts_v2` and MMC3 ROMs it prints a line for each and ends "SKIPPED: 3" (with `fds-bios-save`), so 11 missing gates read as 2. And in a fresh clone `golden-provenance` runs before the NSF tunes it needs exist, and fails | S3.2, 2026-12-22 | v3.8.2 (**done**: sibling #107; skips are counted one by one, and `NO_SKIPS=1` allows none) |
| `T-MISTER-FDS-SAVE-GATE-DEFAULT` | `fds-bios-save-gate` tests two disks by default (its output says "3 runs on 2 disks") and needs `FDS_DISKS=0` for all of them (16 runs): decide whether to change the default | S3.2, 2026-12-22 | v3.8.2 (**done**: sibling #107; every disk by default, 16 runs on 15 disks) |
| `T-MISTER-FDS-4023-STROBE-PROBE` | Measure on RustyNES that a `$4023` write clearing D0 on the exact cycle of a disk transfer stops that transfer, as v3.8.1's fix makes the MiSTer core do. The fix follows the drive's measured rule, that a register write comes before the transfer of its cycle, but this write was not measured by itself: it needs a single-shot probe timed to the cycle from ready | sibling ledger 3.156 item 2; sibling #97 | v3.8.2 (**done**: sibling #107; measured on RustyNES's drive a cycle at a time: v3.8.1's fix is right) |
| `T-FIG-DARK-262C36` | Every dark rendering on background `#262C36` (maintainer, 2026-12-21) | S5.1 | v3.8.1 (done) |
| `T-DOCS-README-MERMAID-MOVE` | Move the README's Mermaid overview below the Architecture table (maintainer, 2026-12-21) | S5.2 | v3.8.1 (done) |
| `T-FIG-SCRIPT-PATHS` | Figure scripts write to the working directory | S5.3 | v3.8.1 (done) |
| `T-FIG-SCRIPT-ROBUSTNESS` | Figure-script review items: font paths, `write_dark`, `build_blueprints.sh`, the mkdocs hook and others | S5.4 | v3.8.1 (done) |
| `T-FIG-PLOT-LABELS` | Plot labels and dates from data, not hand-typed | S5.5 | v3.8.1 (done) |
| `T-FIG-ACCURACYCOIN-PLOT` | The AccuracyCoin plot's points against `docs/STATUS.md` | S5.6 | v3.8.1 (done) |
| `T-FIG-REDRAW-381` | The redraw leftovers of the v3.8.0 figure pass, both repositories | S5.7-S5.15 | v3.8.1 (**done**: fixes applied, the rest recorded as `STYLE.md` exceptions; the maintainer decided S5.12, recolour, and S5.13, keep, on 2026-12-21) |
| `T-FIG-MERMAID-381` | Two Mermaid art-direction rows not confirmed applied | S5.16 | v3.8.1 (done) |
| `T-FIG-TITLECASE-UNIFY` | One title-case rule and checker in both repositories | S5.17 | v3.8.1 (done) |
| `T-FIG-AGY-ORIGINALS` | Tracked agy originals and the numbers they carry | S5.18 | v3.8.1 (done) |
| `T-FIG-CRATES-ORTHO` | `crates.svg` layout (optional) | S5.19 | v3.8.1 (closed: ortho and polyline tried, reason in `crates.dot`) |
| `T-DOCS-EPSM-CHIP-NAME` | "EPSM (YM2608)" where the project models the YMF288 | S5.20 | v3.8.1 (done) |
| `T-PROV-ADR0018-NOTE` | A dated firewall note in ADR 0018 (no rewording) | S5.21 | v3.8.1 (done) |
| `T-DOCS-CHANGELOG-380-KNOWN` | CHANGELOG `[3.8.0]` Known issues, `docs/mister.md`'s known limits and the release body completed | S5.22 | v3.8.1 (done in #801) |
| `T-PROV-SIBLING-READS` | The firewall doc records that the sibling may read the oracle; porting a Provenance region carries its licence | S5.29 | v3.8.1 (done) |
| `T-DOCS-NEXT-IS-381` | "Next" is v3.8.1, not v3.9.0 | S5.23 | v3.8.1 (done) |
| `T-DOCS-RELNOTES-381` | Release-note wording and the notes files against the published bodies | S5.24 | v3.8.1 (**done**: the notes files and the published bodies agree) |
| `T-DOCS-RELEASE-LINE-MISTER` | `release-line.md`'s v3.8.0 MiSTer clause and its stale link | S5.25 | v3.8.1 (done) |
| `T-DOCS-PLAN-KI1-ROW` | Dated annotations in the frozen v3.8.0 plan | S5.25 | v3.8.1 (done) |
| `T-DOCS-LINKS-381` | Live broken links in both repositories | S5.26 | v3.8.1 (done) |
| `T-DOCS-MKDOCS-NAV` | mkdocs pages outside the nav; the Material banner | S5.26 | v3.8.1 (done) |
| `T-DOCS-MERMAID-BROWSER-CHECK` | Mermaid on the mkdocs site in a networked browser | S5.26 | v3.8.1 (done) |
| `T-DOCS-ZENSICAL` | Move the documentation site from Material for MkDocs (end of life 2027-05-05) to Zensical; the two MkDocs hooks become a pre-build step | S5.30 | v3.8.1 (done) |
| `T-DOCS-MERMAID-IMAGES` | Every Mermaid diagram rendered to a light and a dark SVG (dark ground `#212830`) and embedded with a `<picture>`; sources, pinned renderer and CI drift check; each diagram audited against the code at v3.8.0; the plain-text box drawings converted | S5.31 | v3.8.1 (done) |
| `T-DOCS-MERMAID-FONTS` | Every Mermaid diagram SVG embeds a deterministic subset of DejaVu Sans (the glyphs it draws), measured in the same pinned faces, so labels keep their metrics in any viewer; every render at most 830 px wide, checked in CI; the sibling's NSF diagram re-laid out and checked against its RTL | S5.34 | v3.8.1 (**done**: #823, sibling #104) |
| `T-DOCS-FIGURE-LIGHTBOX` | A handbook figure opens in a zoomable, pannable view when clicked | S5.32 | v3.8.1 (done) |
| `T-DOCS-API-THEME` | The API documentation (rustdoc) wears the handbook's colours, fonts and logo | S5.33 | v3.8.1 (done) |
| `T-DOCS-PROSE-VS-CODE` | The prose the diagram audit found disagreeing with the code corrected; markdownlint made a real CI gate | S5.35 | v3.8.1 (done) |
| `T-DOCS-RELEASE-GATES-MARKDOWNLINT` | Draw the new `markdownlint` CI job in the release-gates diagram (`docs/images/modern-features/release-gates.mmd`), re-rendered after track B6's font re-render | S5.35 | v3.8.1 (**done**: #823) |
| `T-MISTER-DOCS-V380-CONTRADICTIONS` | Two sibling documents that contradict the code | S5.27 | v3.8.1 (**done**: sibling #101) |
| `T-DOCS-800-QUALIFIERS` | CodeRabbit's unanswered qualifiers on #800 | S5.28 | v3.8.1 (done) |
| `T-DOCS-MD060-TABLES` | MD060 (`table-column-style`) was never live: its configured style `leading_and_trailing` is an MD055 value, so the rule could not report (found 2026-12-21; now `"MD060": false` in both repositories). Normalise the tables (3,438 findings in 149 oracle files, 1,662 in 23 sibling files with style `any`, mostly `\|---\|` delimiters), then turn MD060 on with a valid style and show it failing on a planted table | dependency sweep, 2026-12-21 | v3.9.0 |

## Tickets for v3.8.2 (minted 2026-12-26)

What the reviews and the work of v3.8.2 left. The plan,
[`plans/v3.8.2-plan.md`](plans/v3.8.2-plan.md), says what became of each of its rows.
None of these can lose a save or draw a wrong picture unless its row says so. The two
tickets that S4.18 minted, `T-LUA-TAS-CELLS` and `T-AUDIO-MENU-VOLUME`, are in the
power-user table, and `T-NETPLAY-PING` is with the netplay ones.

| Ticket | What | Source | Slot |
| --- | --- | --- | --- |
| `T-RA-LOGIN-FOLLOWUPS` | What the reviews of the hardcore change left. **A defect a player can meet:** Android's Cheats sheet saves the list it reads from the bridge, which is empty in hardcore, so changing a tick there loses the saved ticks (v3.8.1 does the same). The iOS save-state loader asks for the setting and not for hardcore being in force, so a game that stayed casual still refuses to load. A new login waits behind an abandoned one for up to its 30 seconds; a request given up before it started should be skipped. A token login refused at once, and a change of account, settle only at the next poll. A Power Cycle in TAStudio applies cheat edits that were waiting. The second copy of the ROM the bridge keeps for a later login is not measured on large images. A line on the phones when hardcore is ticked and not in force. Tests: `cfg!(test)` against a Cargo feature for the guard that keeps test builds off the real server, assertions that read the source text, and a fake server that holds its answer until a fast-forward burst has begun | #839 reviews | unscheduled |
| `T-SAVES-HOSTS-FOLLOWUPS` | The browser's notice after a restore that another game has overtaken; on the phones, the lost-write notice when a session lasts less than a second, and refusals logged while saving is off; the exception's text in the Android notice, and a log line of `GameConfig.update` written before the copy is; the order of two checks in `power_cycle_console`; the name of a FIFO in a libretro test; the iOS four-screen setting in a key migration that succeeds late | #838 reviews | unscheduled |
| `T-FINDER-FOLLOWUPS` | "Find my character": the pictures of a question are held until the next draw after the window or game is closed; whether a camera shift over the seam is safe when two runs have cut as often as each other needs a recording that shows it (today no ghost is drawn there); a witness with no kind of sprite in common uses up tests; `clear_way` hides the real error; the button test goes on after the processor has jammed; a run under 5 seconds is preferred to a longer kept one; "Saved." is shown when there is no data folder; small points of `finder-lab.sh` and of `Follower::step`'s allocation, the last after a measurement | #836 reviews | unscheduled |
| `T-RACE-BENCH-FOLLOWUPS` | `scripts/perf/race_bench.py`: check its files and for another open RustyNES before the builds, name an unreadable cargo settings file, read the clock after the lock in the driver, and hold races to the upper speed limit too. None can turn a slower build into a pass | #837 reviews | unscheduled |
| `T-RACE-ONLINE-BOARD` | The online race service looks only at the size of a run's options, not at what they say. A run that declares cheat codes, an overclock or another board is listed, and rejected only by the players who press **Check**. A challenge from the service does not say which machine it is for either. Needs a change of `services/hosted/src/challenge.ts` and a deployment, so a decision of the maintainer. **Done in v3.8.2** for what gives an advantage: the submit route answers 400 `not-stock` to a run that declares codes, an overclock or extra scanlines, checked against seven runs that RustyNES's own test writes. The console model, chip revisions, Four Score and DIP switches are still taken, because they say which console it is; a run from another board is refused by the player who checks it, with that reason | #840 | v3.8.2 (**done**, #844) |
| `T-RACE-ONLINE-MACHINE` | A challenge from the online service does not say which machine it is for (`machine: None` in `race/online.rs`). Two players whose copies have different headers can race on different boards, and only a check of the run refuses it, with the reason; a challenge file is refused before the start. Needs a field in `services/hosted/src/challenge.ts` and a deployment | #847 review | unscheduled |
| `T-GHOST-SILENT` | The ghost's console makes sound that is thrown away (S1.9 of the plan). Measure it first; if it is worth it, switch off only the output stage, never the timers, the interrupts or the DMC. **Gate:** machine state identical with it on and off, on base and expansion sound. **Measured in v3.8.2 and not built:** the output stage is 3.3% to 4.8% of the ghost's own instructions, on a thread that has time to spare, and a switch would cost every player a test in the APU's per-cycle path (`docs/performance.md`) | plan S1.9 | v3.8.2 (**done**: measured, left as it is, #845) |
| `T-HDPACK-CONTENT-AT-FETCH` | An HD pack that names a tile by its 16 bytes is matched through the CHR banks mapped at the end of the frame, for the tile and for the conditions on its neighbours. A game that switches banks inside a frame can miss a match. Keep the bytes, or a hash of them, when the PPU fetches the tile. **Gate:** a synthetic frame with a bank switch in the middle, red first, and the cost with a pack loaded | #834 | unscheduled |
| `T-HDPACK-RESTORE-PREFETCH` | After a loaded state, a step back or a refused load, up to the first 16 pixels of the top line are drawn in the original graphics for one picture, because no save state holds the identity of the tiles already fetched | #834 | unscheduled |
| `T-FRONTEND-REVIEW-834` | Small points of #834: a shader preset picked by hand that is exactly the game's own one; refresh only the empty slots of the save-state window; several frames caught up in one turn count as one for RetroAchievements; maintainer scripts with fixed names under `/tmp`; arithmetic on an HD pack's texel coordinates that is not checked on a 32-bit target | #834 reviews | unscheduled |
| `T-CI-COVERAGE-SLOW` | The coverage job took 25 to 80 minutes for the same code on hosted runners, against a limit of 90. Split it or raise the limit, after comparing the test groups of a slow and a fast run. **Done in v3.8.2:** twelve tests to a process, because the threads of one process count in the same memory. 19 to 43 minutes in the first four hosted runs | #835's runs | v3.8.2 (**done**, #846) |
| `T-CI-BENCH-IDENTICAL-CODE` | The speed job failed `core:flowing_palette_fast` by +58.7% on #840 (run 51953760337, attempt 1, AMD EPYC 9V45), although no file that bench compiles differed; the same code read +0.11% on a Xeon 8370C (run 51942636927). Its message says "is not runner noise". Compare the two bench binaries: when they are identical, a difference is the machine, and the row has no verdict. Time the base against itself on a failing row before calling it a failure. **Gate:** two identical binaries never fail, and a planted slowdown still does. **Done in v3.8.2:** two binaries always differ, because each holds its build path, so the check compares the source files; on #840's commits it leaves `core` and `shipped` out and times `frontend`. A change to one core file can still meet the effect of code placement | #840 | v3.8.2 (**done**, #846) |
| `T-CI-BENCH-ZEN5-PLACEMENT` | On an AMD EPYC 9V45 (Zen 5) the speed of a program depends on the memory pages its file was given. 32 copies of one bench binary, byte for byte the same, each kept a speed of its own over three rounds: 12 took about 2.2 ms for `shipped:flowing_palette_fast`, 20 took 3.2 to 5.1 ms (2026-12-28, run 52346152162). Two EPYC 9V74 and a Xeon 6975P-C did not do it. It failed the speed job after the merge of v3.8.2 (+140%, run 52339189226) and probably #840's. Open: which structure of the processor it is, whether a Ryzen of the same generation does it too, and whether a smaller or huge-page-backed hot path avoids it. **Gate:** the speed job times several copies of each binary, or says "no verdict" when copies differ, and a planted slowdown still fails **The gate is built for v3.8.3:** a row that fails twice is decided on six fresh copies of each program; if every copy of the newer program is over the limit against every copy of the older, it fails; otherwise, if copies of one program are further apart than the limit, the answer is "no verdict"; otherwise it fails if the medians of the copies are further apart than the limit. A row whose rerun was too noisy to judge is the exception: there the first failure stands. The slowest copy of each program is left out. The self-test has a slow-down that must still fail. **Still open:** which part of the processor it is, and whether a desktop Zen 5 does it. Hosted machines give no processor counters, so this needs such a processor at hand | #847's merge | the gate v3.8.3 (**built**); the cause when a Zen 5 machine is at hand |
| `T-CI-REVIEW-HELPERS` | Left from the reviews of #847 and the MiSTer release: a self-test for `pr-review-round.sh` and `pr-thread-answer.sh`; an empty-diff pull request, a second review comment and an API failure told from "no review yet"; the exit code when a thread stays unresolved; the archive's sentinel read by one rule in the gate and the helper; `pr-merge-ready.sh` takes an acknowledgement from any collaborator, where the reviewer's own handler asks for write access, and does not apply its cutoff to every status it reads **Built for v3.8.3:** all of it, with `scripts/ci/review-helpers-selftest.sh`; an acknowledgement counts only if its writer may write here and the reviewer answered that it took it | #847 review | v3.8.3 (**built**) |
| `T-UPSTREAM-LICENCE-CHANGE` | AccuracyCoin changed its licence upstream on 2026-12-24 (commit `8fcf360a`, MITNC-1.0). **Decided (maintainer, 2026-12-26):** RustyNES and the MiSTer core keep the copy they have, `a4807f1` under the MIT License, and take nothing newer. Recorded in `tests/roms/LICENSES.md` | ecosystem look for v3.8.2 | v3.8.2 (**done**, decided) |
| `T-RACE-CORRECTNESS-FOLLOWUPS` | What the last review of #840 left: a race key that gives way without a word, race keys bound in the browser, a waiting run at quit and in a covered window, the performance log's mean past 1,023 frames, a wrong "no personal best", and one helper for two refusals. **All done in v3.8.2.** Tidying that was left is in `T-MARK-FOLLOWUPS` | #840 reviews | v3.8.2 (**done**, #842) |
| `T-MARK-FOLLOWUPS` | "Mark my character": `Solver::held` tries bytes before forms, so the simpler reading of two equal ones does not always win (measure the recordings again after a change); `first_to_race` can hide a later run's reason behind the first one's; a note stays on the frame when a solve cannot start; the menu entry's letter case and the button names left in English in the Spanish texts; two percentages of `finder_lab` with different bases. From #840: a goal's addresses taken from its condition instead of an evaluation, one console less for "Start from here", and tests that read the source | #842, #840 reviews | unscheduled |
| `T-WEB-NO-GRAPHICS-MESSAGE` | A browser without WebGL shows a black canvas, and the reason stands only in its console. Say it on the page | #846 | unscheduled |
| `T-WEB-ROM-LABEL` | The web version's status bar says "ROM: (no ROM)" while a game is loaded | #846 | unscheduled |
| `T-WEB-SAVE-NOTE` | The web version's console says that saving needs a Power Cycle after netplay, although it resumes by itself there | #846 | unscheduled |
| `T-RA-PROXY-PATH` | The example RetroAchievements proxy (`scripts/cheevos/auth_proxy_stub.py`) joins a request's path to the upstream address as text. Parse and check it first. **Gate:** a test with malformed request targets. **Done in v3.8.2:** the target is compared and never used, `POST /dorequest.php` is the only call served, and no redirect is followed (`scripts/cheevos/test_auth_proxy_stub.py`). It had been so since v1.5.0 | #846, by reading | v3.8.2 (**done**, #846) |
| `T-WEB-TOOLS-FOLLOWUPS` | What the reviews of #846 left; none of it changes what a visitor of the published site sees. `sw.js` on a host that redirects the bare address asks for `index.html` up to three times a visit and leaves a stalled request open, and an older worker may tidy the shared cache while a new one installs. `tests/web/test_saves.py`: the signalling server's port is not reserved, its start is not waited for and its early exit not named. The example proxy: its hardcore check looks for a piece of text and so misses an encoded one, and it has no answer 411 and no limit on the size of an answer. `build_docs_site.py`: `.mjs` files, a `data:` address holding `/*`, a comment inside `@import`, the last of two equal attributes. `pr-merge-ready.sh`: ask the permission API who may acknowledge. Small points of `citation_scan.py`, `coverage.py`, `bench_relative_check.sh`, `web_demo_bench.py`, `web_demo_selfbench.py`, the wasm benchmark's build and the licence audit | #846 reviews | unscheduled |
| `T-NETPLAY-MOBILE-ROOM-CODE-CHECK` | On the phones, joining a room drops the running session and then reads the room code, so a mistyped code ends the match (`np_join_room` in `rustynes-mobile`). Read the code first. **Gate:** a wrong code leaves a running session as it was | #845 | unscheduled |
| `T-NETPLAY-MOBILE-REPLACE-ORDER` | The same order for every way to start a session: the old one ends before the new transport is known to start, for example when its port is taken. It is so on purpose, because what waits for the old session has to count before the new one takes its identity. See whether the transport can be opened first. With it goes a desync report of the ended session that nobody has collected: it is dropped when the new host cannot open its port | #845 and #843, last reviews | unscheduled |
| `T-DUALSYSTEM-REFUSED-LOAD-HISTORY` | Vs. DualSystem: a save state refused for its `OUT1` part after the main console was restored brings the emulated machine back whole, but leaves the timeline number raised and the diagnostic history cleared. An older failure path does the same | #845, last review | unscheduled |
| `T-EPOCH15-FOLLOWUPS` | What the last review of #843 left; none of it reaches the emulation. The stack follower of the debugger and the NSF ripper (`stack_follow.rs`): forget X and A also when an RTS or RTI turns out not to have run; measure the distance of a kept place in wrapping arithmetic; an ADC on a kept place can come out a page off. The restore in `bus.rs` should take `take_two_screens_of_the_state` in every case, and `as_four_screens` should ask for `&[u8; 0x800]`. A mesh netplay test looks for a free port before it uses it | #843, last review | unscheduled |
| `T-BENCH-SHIPPED-TELEMETRY` | The `shipped` set of CI's speed check and of `ab_check.sh` leaves the per-pixel record for HD packs on, which the programs switch off unless a pack is loaded or the HD-Pack Builder records. So the set timed v3.8.2 as 2 to 9% slower than v3.8.1 where an ordinary game is faster. Time the set with the record off, as the programs run, and add one row with it on. **Gate:** the rows with the record off count as many instructions as the desktop program's core, and a slow-down planted in the record alone fails the one row and not the others **Built for v3.8.3:** the `shipped` rows switch the record off as the programs do, `nes_run_frame_nestest_fast_hd` has it on, and both commits are timed by the newer one's bench. The count of instructions is still to be repeated on a quiet machine at the cut | release timing of v3.8.2 | v3.8.3 (**built**) |
| `T-DOCS-SITE-PIP-HASHES` | `scripts/docs-site-requirements.txt` pins its packages by version only; pin them by hash, as the diagram font tools are **Built for v3.8.3:** every package with its hashes, and `pip install --require-hashes` | #846 | v3.8.3 (**built**) |
| `T-CI-BOLT-PROFILE` | The optional BOLT job of `pgo.yml` (off by default, never part of a release) builds the instrumented `rustynes`, and then `scripts/pgo/run.sh` builds over it before BOLT optimizes, so the instrumented program is never run. `rustynes` cannot run without a window, so the job needs a program that can, or has to go. **Gate:** the job fails when BOLT read no profile | #858 | unscheduled |
| `T-CI-SCRIPT-POLISH` | What the last reviews of #858 and the MiSTer #111 left. None of it gives a wrong verdict on what the repository holds today, or loses data. **Wiki script:** an upload named "Next page" stops the refresh; a redirect to an address that is not allowed reads as a network error; an empty title in a listing is asked for; the date in `process_raw_nesdev_pages.py` should be read from the footer alone; filling in a missing page keeps the whole page where the page is a redirect; a backslash in a title. **Review helpers:** an answer from GitHub without the pull request ends with jq's exit code and not 2; two small repetitions; the self-test of `pr-merge-ready.conf` should fail with a message and tell the two repositories apart; `pr-review-round.sh` asks for the status also when the round is there already; `EVERY_CHECK` is not checked for 0 or 1, and has no option for a repository given with `-R`. **PGO:** ROMs named and not numbered in `pgo_trainer --time`; `CARGO_TARGET_DIR` in `run.sh`; a machine without `model name`; only code symbols, of functions that the training ran, in the profile's share; arguments that `pgo_trainer` does not know. **Others:** `macos-app.sh` against a universal binary with one half that names no oldest system (we ship one architecture); the audit of bare tags does not read a `ref:` over several lines; the patches test of `rustynes-cheevos` reads one line of `REUSE.toml`; a folder named like a script in the handbook; `ab_check.sh` against a base without the bench file; `run_gates.sh --only` names tools it does not need; `sed -i` in `install-verilator.sh` on macOS; the citation list accepts a count of 0 and stops with a traceback at a digit like `²`; one pattern in `build_docs_site.py` made by replacing text | #858, sibling #111 | unscheduled |
| `T-GFX-SHADER-COUNT` | The shader test in `gfx.rs` counts a list built in the same test, so a shader left out of the list is not noticed | #814 review, #846 | unscheduled |
| `T-MISTER-FDS-MENU-SIDES` | The MiSTer core's menu offers four disk sides; an image can have more | S6.18, sibling #107 | unscheduled |
| `T-MISTER-OSD-REFUSAL-MESSAGES` | The MiSTer core refuses a disk image, a missing BIOS and a save state without a message on the OSD | S6.18, sibling #107 | unscheduled |
| `T-MISTER-DIVIDERS` | Two dividers in the MiSTer core's logic, for the CHR size in `cart.sv` and in `palette.sv`, could be cheaper. Each needs a fit of its own to be judged | S6.18, sibling #107 | unscheduled |
| `T-GHOST-POSTFILTER-OVERLAY` | A ghost is not drawn under the Bisqwit NTSC filter, a shader that reads the console's colour numbers, or an HD pack; the race window says so. Draw it over the finished picture instead. Named in the release notes since v3.8.0 without a ticket | release notes v3.8.0, v3.8.2 | unscheduled |
| `T-MISTER-PAL-YC` | A PAL line for the MiSTer's `yc.txt`, which sets the colour carrier of composite and S-Video. The NTSC line is written; PAL has a video clock and a carrier of its own. The number can be derived now, and only a board with an analog output shows that it is right. Named in v3.6.0's release notes without a ticket | release notes v3.6.0 | v3.9.0, seen at the hardware release |
| `T-MOBILE-FORENSICS-UI` | The bridge of the phone apps can report where two netplay consoles parted (`np_set_desync_forensics`, `np_forensics`, since v3.7.0), and no screen of either app asks for it | v3.8.2 S4.18 | unscheduled |
| `T-FDS-ENVELOPE-SPEED` | `$4083` bit 7 of the Disk System's sound: the wiki gives three answers on one page (`docs/accuracy-ledger.md`, "Open: `$4083.7`"), so the faster envelopes are not modelled. Needs a recording of the hardware | release notes v3.8.2 | needs hardware |
| `T-2A03H-DOUBLE-HALT` | Whether a late 2A03 really leaves out the second halted read when a DMC and an OAM transfer meet (`Cpu2A03Revision`, ADR 0033, an option that is off): it rests on one description. Needs a console with that chip | line plan v3.1 to v4.0 | needs hardware |

## Open questions blocking planning

None block the v3.1.0 start. The open maintainer decisions are tabled under
"Still open" in [`plans/v3.1-to-v4.0-line-plan.md`](plans/v3.1-to-v4.0-line-plan.md),
each asked at the release that needs it. *(The sentence this replaced, "None
block Phase 1", dated from the original phase plan.)*
