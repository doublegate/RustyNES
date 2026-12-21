# Release plans

Verbatim copies of the planning documents along the RustyNES line — the public
**v1.0.0** synthesis through the in-development **v1.6.0**, the **forward plans**
(v1.7.0 → v2.0.0, in design), the upstream **engine-lineage** (`v2.x`) plans that
produced the v1.0.0 cycle-accurate core (under [`engine-lineage/`](engine-lineage/)),
and the per-release **research dives** that fed the forward plans (under
[`research/`](research/README.md)). They are kept exactly as authored (historical
/ reference, not maintained prose), so this folder is exempt from the markdownlint
gate — the same treatment `ref-docs/` and the archive trees get.

> **Authoritative current state lives elsewhere.** For "where the project is
> right now" read [`docs/STATUS.md`](../../../docs/STATUS.md) (per-suite pass counts
> + the mapper matrix), [`CHANGELOG.md`](../../../CHANGELOG.md) (per-version detail),
> and [`../ROADMAP.md`](../../ROADMAP.md) (the forward roadmap). These plans are the
> *intent* captured before each release; some scope shifted during execution.

## The line to v3.0.0 (current)

v3.0.0 is the API major and a release-candidate FPGA core, not yet
hardware-verified ([ADR 0043](../../../docs/adr/0043-v3-is-the-api-major-and-a-release-candidate-core.md),
which supersedes [ADR 0041](../../../docs/adr/0041-hardware-release-is-v3.0.0.md)'s
definition); verifying the core on the SuperStation One is a later v3.x
release. The minor lines before it act on the four audits in
[`docs/audits/`](../../../docs/audits/README.md).

| Plan | Release | Status |
|---|---|---|
| [`v2.7.x-core-frontend-audit-plan.md`](v2.x/v2.7.x-core-frontend-audit-plan.md) | v2.7.x — the core and frontend audits | Shipped |
| [`v2.7.0-palisade-plan.md`](v2.x/v2.7.0-palisade-plan.md) | v2.7.0 "Palisade" — untrusted save-state input stops at the boundary; the pulse-1 sweep clamp | **Shipped** |
| [`v2.8.x-libretro-rtl-audit-plan.md`](v2.x/v2.8.x-libretro-rtl-audit-plan.md) | v2.8.x — the libretro and RTL audits, and the off-die build | Shipped |
| [`v2.9.x-final-audit-and-hardware-plan.md`](v2.x/v2.9.x-final-audit-and-hardware-plan.md) | v2.9.x — re-audit, optimise, and the bring-up on the board | Shipped through v2.9.3; the board and device work moved after v3.0.0 (2026-09-29) |
| [`v2.9.0-survey-plan.md`](v2.x/v2.9.0-survey-plan.md) | v2.9.0 "Survey" — every audit re-checked, the SuperStation One surveyed, the v3.0.0 API decision (ADR 0042) | **Shipped** |
| [`v2.9.2-candidate-plan.md`](v2.x/v2.9.2-candidate-plan.md) | v2.9.2 "Candidate" — the full audit (AUD-01..AUD-32) acted on, and the release-candidate `.rbf` pair for the board | Released 2026-09-28 |
| [`v2.9.3-handset-plan.md`](v2.x/v2.9.3-handset-plan.md) | v2.9.3 "Handset" — the mobile device checklist, and what can be proven before it | Released 2026-09-29; the device run moved after v3.0.0 |
| [`v2.9.4-to-v3.0.0-line-plan.md`](v2.x/v2.9.4-to-v3.0.0-line-plan.md) | v2.9.4 → v3.0.0 — finish the line, then the API major with a release-candidate core (ADR 0043) | **Shipped**: v2.9.4 to v2.9.9 (v2.9.8 carrying v3.0.0's breaks) and v3.0.0 |
| [`v2.9.4-plumb-plan.md`](v2.x/v2.9.4-plumb-plan.md) | v2.9.4 "Plumb" — the records made true, and CI made to run what it only linted | Released 2026-09-29 |
| [`v2.9.5-caliper-plan.md`](v2.x/v2.9.5-caliper-plan.md) | v2.9.5 "Caliper" — every open accuracy item measured, then fixed or closed | Released 2026-09-29 |
| [`v2.9.6-roster-plan.md`](v2.x/v2.9.6-roster-plan.md) | v2.9.6 "Roster" — seventeen mapper families from their NESdev pages, GTROM flash saves | Released 2026-09-30 |
| [`v2.9.7-tandem-plan.md`](v2.x/v2.9.7-tandem-plan.md) | v2.9.7 "Tandem" — the desktop's features on web and mobile, `full` release binaries, real-game MC-ACC evidence | Released 2026-09-30 |
| [`v2.9.8-vanguard-plan.md`](v2.x/v2.9.8-vanguard-plan.md) | v2.9.8 "Vanguard" — v3.0.0's breaks landed early, every staged game looked at, the database's corrections on every platform, the MiSTer menu, performance re-measured | Released 2026-10-03 |
| [`v2.9.9-rc-plan.md`](v2.x/v2.9.9-rc-plan.md) | v2.9.9 "Ballast" — the release candidate: re-audit, sibling pin move and RTL parity, four accuracy tickets, performance leads, the libretro sync prepared, the RC bitstream pair | Released 2026-10-05 |
| [`v3.0.0-cornerstone-plan.md`](v3.0-v3.6/v3.0.0-cornerstone-plan.md) | v3.0.0 "Cornerstone" — the API major and the release-candidate core: T-MMC3-BG-A12 in both repositories, the core timing epoch, the last extensibility breaks, the notes restating every break, the libretro submission, joint tags | Released 2026-10-06; the libretro submission follows the tag |
| [`v3.x-hardware-verification-plan.md`](../../plans/v3.x-hardware-verification-plan.md) | v3.x — the SuperStation One core verified on hardware (written as the v3.0.0 plan under ADR 0041; renamed 2026-10-05) | Planned; its bring-up gate is that release's starting point (ADR 0043) |
| [`v2.7.0-shakedown-plan.md`](v2.x/v2.7.0-shakedown-plan.md) | v2.7.0 "Shakedown" — the board session as first planned | **Superseded** by ADR 0041; strands A–F carried into the v2.9.x plan |
| [`v2.7.0-mister-core-plan.md`](v2.x/v2.7.0-mister-core-plan.md) | v2.5.1 → v2.7.0 — the MiSTer core ladder | **Superseded** by ADR 0041 |

## Public-release plans

| Plan | Release | Status |
|---|---|---|
| [`v1.0.0-synthesis-plan.md`](v1.x/v1.0.0-synthesis-plan.md) | v1.0.0 — the synthesis that harvested the engine line into the public repo | Shipped |
| [`v1.2.0-curator-plan.md`](v1.x/v1.2.0-curator-plan.md) | v1.2.0 "Curator" — library breadth + compatibility + reach | Shipped |
| [`v1.3.0-bedrock-plan.md`](v1.x/v1.3.0-bedrock-plan.md) | v1.3.0 "Bedrock" — foundation + breadth | Shipped |
| [`v1.3.0-toolchain-modernization-plan.md`](v1.x/v1.3.0-toolchain-modernization-plan.md) | v1.3.0 Workstream A — edition 2024 + MSRV bump + the egui / wgpu / rfd dependency tier | Shipped (sub-plan) |
| [`v1.4.0-fidelity-plan.md`](v1.x/v1.4.0-fidelity-plan.md) | v1.4.0 "Fidelity" — compatibility + finish (+ the v1.4.1 patch) | Shipped |
| [`v1.5.0-lens-plan.md`](v1.x/v1.5.0-lens-plan.md) | v1.5.0 "Lens" — insight + scriptability + creator tooling + polish | Shipped |
| [`v1.6.0-studio-plan.md`](v1.x/v1.6.0-studio-plan.md) | v1.6.0 "Studio" — TAS authoring + debugger depth + accuracy + breadth | **In development** |

> **v1.1.0** has no plan here — its staging folder was archived under
> [`../archive/`](../README.md) (see `to-dos/archive/v1.1.0-features/`).

## Forward plans (in design)

Synthesized from the reference-mining dives in [`research/`](research/README.md)
(BizHawk/FCEUX, Mesen2/GeraNES, ares/higan/TriCNES/puNES + accuracy/breadth/niche/perf,
Android, iOS, and the v2.0.0 master-clock analysis), with the keystone scope
decisions locked by the maintainer. Not yet started.

| Plan | Release | Scope decision |
|---|---|---|
| [`v1.7.0-forge-plan.md`](v1.x/v1.7.0-forge-plan.md) | v1.7.0 "Forge" — writable + programmable tooling, on the current scheduler | **Maximal** (full A–H) |
| [`v1.8.0-android-plan.md`](v1.x/v1.8.0-android-plan.md) | v1.8.0 — Android app | **Hybrid** (Rust core + wgpu `SurfaceView` + Compose) + focused MVP; factors the shared `rustynes-mobile` bridge. **Engineering spec; the store launch is deferred — see the mobile-finalization plan below.** |
| [`v1.9.0-ios-plan.md`](v1.x/v1.9.0-ios-plan.md) | v1.9.0 — iOS / iPadOS app | **SwiftUI + wgpu→Metal** reusing the shared bridge; same focused MVP. **Now the *interim* iOS foundation (sideload / TestFlight); release finalization moves to v2.0.5–v2.0.8.** |
| [`v2.0.0-master-clock-plan.md`](v2.x/v2.0.0-master-clock-plan.md) | v2.0.0 "Timebase" — one-clock + every-cycle-bus-access rewrite | **Full rewrite + aggressive residual closure**; the mobile-finalization train (v2.0.1 → v2.1.0) follows it |
| [`v2.0.x-mobile-finalization-plan.md`](v2.x/v2.0.x-mobile-finalization-plan.md) | v2.0.1 → v2.1.0 — mobile finalization + joint store launch | **Deferred mobile launch (maintainer, 2026-06-23):** Android final v2.0.1–v2.0.4, iOS final v2.0.5–v2.0.8, both-apps readiness v2.0.9, **joint Google Play + App Store launch v2.1.0** |
| [`v2.0.4-android-rc-plan.md`](v2.x/v2.0.4-android-rc-plan.md) | v2.0.4 "Harbor" — Android release candidate | **Shipped** — host-scaffolding RC on the byte-identical v2.0.3 core |
| [`v2.0.5-v2.0.8-ios-finalization-plan.md`](v2.x/v2.0.5-v2.0.8-ios-finalization-plan.md) | v2.0.5 → v2.0.8 — iOS finalization onto the v2.0.0 core | **In design** — host-scaffolding window mirroring the v2.0.4 Android RC pattern; on-device gates flagged for v2.0.9 |

> **Versioning note:** v2.0.0 is *not* "add a master clock" — that already
> shipped (it is today's only scheduler). v2.0.0 collapses the five-counter
> substrate to one clock with every-cycle bus access, which is what makes the
> last accuracy residuals representable. It is the one release licensed to break
> save-state / cross-version determinism.
>
> **Mobile-launch note (2026-06-23):** the Android (v1.8.x) and iOS (v1.9.0) apps
> are held back from their app stores until **after v2.0.0**, then finalized
> across **v2.0.1–v2.0.8**, verified for both in **v2.0.9**, and launched
> **together at v2.1.0** (so they ship on the v2.0.0 core rather than re-releasing
> after the breaking timebase change). Until then: Android = GitHub sideload,
> iOS = TestFlight. See [`v2.0.x-mobile-finalization-plan.md`](v2.x/v2.0.x-mobile-finalization-plan.md).

## Engine-lineage plans (`engine-lineage/`) — upstream history

The v1.0.0 production core descends from an extensively-planned accuracy program
(the private "RustyNES_v2" engine, whose internal milestones ran a `v2.0–v2.8`
line). These are that program's planning + research documents — folded into the
v1.0.0 core, **not** public RustyNES releases.

> **Versioning caveat:** the engine-lineage "v2.0" below (the master-clock work
> that reached AccuracyCoin 100%) **already shipped as the v1.0.0 core**. The
> *future* RustyNES **v2.0.0** is the separate fractional-timebase refactor
> (ADR 0002) — see [`../ROADMAP.md`](../../ROADMAP.md). Do not conflate them.

| Plan | Topic |
|---|---|
| [`engine-lineage/v2.0.0-release-path.md`](engine-lineage/v2.0.0-release-path.md) | The engine's v2.0.0 release path (master-clock default + scheduler). |
| [`engine-lineage/accuracycoin-remediation.md`](engine-lineage/accuracycoin-remediation.md) | Remediating the last AccuracyCoin failures toward 100%. |
| [`engine-lineage/real-game-regression-recovery.md`](engine-lineage/real-game-regression-recovery.md) | Real-game rendering regression recovery. |
| [`engine-lineage/v2.0-residual-closure-strategy.md`](engine-lineage/v2.0-residual-closure-strategy.md) | Residual-closure strategy: sweeps + cross-emulator audit. |
| [`engine-lineage/dmc-dma-subcycle-rewrite.md`](engine-lineage/dmc-dma-subcycle-rewrite.md) | DMC-RDY sub-cycle DMA halt/arming rewrite. |
| [`engine-lineage/dma-cycle-count-fix-design.md`](engine-lineage/dma-cycle-count-fix-design.md) | Per-DMA Mesen-exact OAM/DMC cycle-count fix design. |
| [`engine-lineage/v2.6.0-known-gap-research.md`](engine-lineage/v2.6.0-known-gap-research.md) | v2.6.0 five-known-gap research (read-only). |
| [`engine-lineage/retroachievements-research.md`](engine-lineage/retroachievements-research.md) | RetroAchievements integration research (read-only). |
| [`engine-lineage/v2.6.0-netplay-deployment-research.md`](engine-lineage/v2.6.0-netplay-deployment-research.md) | v2.6.0 netplay deployment-gap investigation (read-only). |

Other plans in the developer-local plans dir belong to unrelated projects (a
game remaster, a system-optimization pass) and are not copied here.
