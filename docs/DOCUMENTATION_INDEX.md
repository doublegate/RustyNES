# RustyNES Documentation Index

**RustyNES version:** see the "Current release" line in [`STATUS.md`](STATUS.md)
(deliberately not repeated here: this line named v1.8.8 until v2.7.6).

This index maps the `docs/` tree for RustyNES — the cycle-accurate
NES/Famicom emulator. The single source of truth for the current release, test pass counts,
mapper coverage, feature flags, and version policy is [`STATUS.md`](STATUS.md).

---

## Subsystem specifications

The core "spec" docs — kept in sync with the code in the same PR as a change.

| Document | Subsystem |
|----------|-----------|
| [cpu-6502.md](cpu-6502.md) | 6502 CPU — opcodes, addressing modes, cycle-accurate bus interleaving, interrupts |
| [ppu-2c02.md](ppu-2c02.md) | 2C02 PPU — rendering pipeline, scrolling (Loopy), sprite evaluation, registers |
| [apu-2a03.md](apu-2a03.md) | 2A03 APU — 5 channels, frame sequencer, non-linear mixer, DMC DMA |
| [epsm.md](epsm.md) | EPSM (YMF288, v3.7.5) — the spec, from Yamaha's documents, the nesdev wiki and black-box measurements; access methods, registers, FM, SSG, the rhythm unit and its user-supplied ROM, timers, mixing, open questions |
| [scheduler.md](scheduler.md) | PPU-master-clock lockstep scheduler (dot-resolution timing) |
| [mappers.md](mappers.md) | Mapper system — 265 families (51 Core / 130 Curated / 84 BestEffort tiers; 181 accuracy-gated), banking, per-mapper IRQ, expansion audio |
| [cartridge-format.md](cartridge-format.md) | iNES / NES 2.0 / FDS parsing |
| [architecture.md](architecture.md) | Cross-cutting design (Bus owns mutable state, one-directional crate graph, determinism contract) |
| [frontend.md](frontend.md) | The `rustynes` desktop app (winit + wgpu + cpal + egui), audio engine, pacing, run-ahead, video filters (NES_NTSC / CRT / custom `.pal`), input devices (Power Pad, turbo, input-display overlay), per-game mirroring database, debugger devtools (trace logger, event viewer), Lua Script console |
| [android.md](android.md) | The Android app (v1.8.x "Android" line) — the `rustynes-mobile` UniFFI bridge + `rustynes-android` platform crate + the Jetpack Compose shell, wgpu `SurfaceView` renderer, AAudio, SAF, touch / gamepad input, adaptive / foldable / TV layouts, Play-services readiness |

## Cross-cutting references

| Document | Topic |
|----------|-------|
| [STATUS.md](STATUS.md) | **Single source of truth** — per-suite test pass counts, mapper matrix, feature flags, version policy |
| [modern-features.md](modern-features.md) | The platform around the core, feature by feature (v3.8.0): how each is built, its limits and status, how it differs from other emulators, with diagrams and plots |
| [testing-strategy.md](testing-strategy.md) | The six testing layers; test ROMs as the spec |
| [performance.md](performance.md) | Performance targets, measured baselines, optimization landings, PGO recipe |
| [benchmarks.md](benchmarks.md) | Full reproducible benchmark record (R1 master clock A/B, performance-pass baselines) |
| [compatibility.md](compatibility.md) | ROM-format + mapper + per-game compatibility status |
| [glossary.md](glossary.md) | NES hardware + emulation terminology |
| [build-and-tooling.md](build-and-tooling.md) | Build, feature flags, toolchain, CI |
| [nesdev-hardware-emulation-checklist.md](nesdev-hardware-emulation-checklist.md) | Hardware-behavior coverage checklist |
| [netplay-webrtc.md](netplay-webrtc.md) | Rollback netplay (UDP + browser WebRTC) design |
| [scripting.md](scripting.md) | Lua scripting `emu` API reference (sandboxed Lua 5.4, `scripting` feature, native-only) |
| [memory-export-interface.md](memory-export-interface.md) | Speedrun auto-timing (RetroAchievements-grammar RAM predicates, master-clock times, `rustynes speedrun`) and the memory-export shared-memory block's layout v1 (`memif` feature) |
| [mcp-server.md](mcp-server.md) | `rustynes-mcp`: the MCP server over the headless core (tools, forks and replay, security posture; ADR 0048) |
| [dap-debugger.md](dap-debugger.md) | `rustynes-dap`: source-level debugging of cc65 / llvm-mos homebrew over DAP and a GDB stub (ADR 0049) |
| [hazards.md](hazards.md) | `rustynes hazards`: the first read that depends on the power-on state (uninitialised RAM, open bus, clock alignment) |
| [homebrew-ci.md](homebrew-ci.md) | `rustynes test-rom` and the homebrew CI GitHub Action: Lua assertions and goldens pinned to an emulation epoch |
| [ghost-racing.md](ghost-racing.md) | Ghost races, same-seed challenges and the online half: use, the ghost-map format, the file formats, what is checked (ADR 0053) |
| [creator-tools.md](creator-tools.md) | The tools for TAS authors, ROM hackers and homebrew developers, with a pointer to each one's page |
| [latency-oracle.md](latency-oracle.md) | The Latency Oracle: how many frames pass from a button press to the picture changing |
| [ram-atlas.md](ram-atlas.md) | The RAM Atlas: what each work-RAM address is used for, from the reads and writes that touch it |
| [pixel-provenance.md](pixel-provenance.md) | Pixel provenance: from one pixel back to the tile, palette entry and CPU writes that made it |
| [divergence-lens.md](divergence-lens.md) | The Divergence Lens: where two runs of a game first differ, and why |
| [live-patch-recorder.md](live-patch-recorder.md) | The live patch recorder: ROM edits made while the game runs, kept as a BPS patch (`rustynes patch-regress` replays one) |
| [dump-check.md](dump-check.md) | `rustynes dump-check`: whether a ROM file is the dump it claims to be |
| [ppu-trace-tooling.md](ppu-trace-tooling.md) | PPU state-trace diagnostic tooling |
| [archive/hd-pack-troubleshooting-2026-06.md](archive/hd-pack-troubleshooting-2026-06.md) | A dated HD-pack troubleshooting record for one game (archived; kept as a record) |
| [ra-integration-request.md](ra-integration-request.md) | RetroAchievements allowlisting request template |
| [cheevos-browser.md](cheevos-browser.md) | Casual-mode browser RetroAchievements scaffolding (the off-by-default `browser-cheevos` feature, ADR 0015) |

---

## Provenance & licensing

RustyNES is distributed under **GPL version 3 (GPL-3.0-only)**, a derivative work of GPL emulators used beyond black-box oracles. These documents are the authoritative provenance/licensing record — **read the guardrails first; it is the project's most important development rule.**

| Document | Topic |
|----------|-------|
| [ai-emulator-provenance-guardrails.md](ai-emulator-provenance-guardrails.md) | **The reference firewall + provenance/attribution ruleset** — ingested into `AGENTS.md` as the top rule; PDF in `ref-docs/`. Reference emulators are black-box oracles (never read their source); the local reference-emulator clone is removed + firewall-gitignored; if you derive, attribute + keep the license compatible; never launder. |
| [originality-and-provenance.md](originality-and-provenance.md) | The honest §1 derivation table (RustyNES file → upstream emulator/file → license) + the incorporated-permissive-components and visual-influence records. |
| [provenance-failure-postmortem.md](provenance-failure-postmortem.md) | Forensic root-cause analysis of how GPL code was reproduced despite a black-box instruction and later laundered; the correction (relicense + re-attribute). PDF in `ref-docs/`. |
| [adr/0036-relicense-gplv3-derivative-work.md](adr/0036-relicense-gplv3-derivative-work.md) | The relicense decision (MIT/Apache → GPL-3.0-or-later). |
| [adr/0054-the-geranes-ports-and-gpl-version-3-only.md](adr/0054-the-geranes-ports-and-gpl-version-3-only.md) | The GeraNES credit, and why the whole is version 3 only since v3.8.0. |
| [adr/0055-what-our-text-names-is-credited.md](adr/0055-what-our-text-names-is-credited.md) | Every emulator our own comments or plans name as a source is credited, and marked uncertain where that is all we know. |
| Root `NOTICE`, `LICENSE` | Upstream attributions + the project license. |

---

## Subdirectories

| Directory | Contents |
|-----------|----------|
| [adr/](adr/) | Architecture Decision Records (Michael Nygard format), 0001–0055 — mapper dispatch, IRQ-timing coordination, save-state migration, VRC7 audio, DMC scheduler, TAS movie format, mapper tiering, the IPC / HD-Pack-Builder / i18n set (0016–0023), the mobile bridge + hybrid Android host (0024), the `foss` / `play` flavor split (0025), the iOS host and distribution (0026–0027), the v2.0.0 format break and one-clock timebase (0028–0029), the game database's limits (0031), Vs. DualSystem presentation (0032), the 2A03 revision (0033), the non-commercial and GPL-3.0-or-later decisions (0035–0036), the MiSTer core and its co-simulation (0037–0040), the v3.0.0 definition and its API break (0041–0043), movies and netplay carrying the emulation options (0044), the core timing epoch that guards them (0045), the per-session secret that authenticates netplay (0046), the speedrun memory-export block (0047), the MCP server over the headless core (0048), the debug adapter and GDB stub (0049), the MiSTer core's 50 Hz master clock (0050), per-game corrections that depart from hardware (0051), Lua debugging's budget hook (0052), a ghost that is checked rather than refused (0053), the GeraNES credit and GPL version 3 only (0054), and the credits for what our own text names (0055). |
| [audits/](audits/) | The source audits of v2.7.0 to v3.2.0 (core, frontend, libretro, RTL), each with a disposition that records what every finding came to. The older dated notes under `docs/audit/` are not in the repository. |
| [release-notes/](release-notes/) | Per-version release notes for the engine-lineage line that produced v1.0.0 (`v2.0.0` … `v2.8.0`). Kept as lineage history, not RustyNES release versions; the current release is named in the root `CHANGELOG.md` and [`STATUS.md`](STATUS.md). |
| [tooling/](tooling/) | Oracle / cross-emulator tooling setup (Mesen2 trace, AccuracyCoin extraction). |
| [user-guide/](user-guide/) | End-user docs — getting started, controls, configuration, debugger, save states/rewind, display/audio, file locations, compatibility, troubleshooting. |
| [archive/legacy-v0.8-docs/features/](archive/legacy-v0.8-docs/features/) | Legacy v0.8 design docs per feature (debugger, expansion audio, RetroAchievements, rewind, TAS, video filters, WASM) — historical; the shipped features are documented in the v1.0.0 docs above. |
| [dev/](dev/) | Developer guides — build, contributing, debugging, testing, style guide, architecture decisions, glossary. |
| [images/](images/STYLE.md) | Generated figures (blueprints, plots, graphs) and [`STYLE.md`](images/STYLE.md), the one color palette and type style every figure and Mermaid diagram follows. |
| [testing/](testing/) | Test-ROM catalogs, nestest golden-log methodology, PPU/game-ROM testing strategy, baselines audit. |
| [archive/legacy-v0.8-docs/](archive/legacy-v0.8-docs/) | The pre-synthesis documentation set (historical; superseded by the docs above). |

---

## External references

- [NESdev Wiki](https://www.nesdev.org/wiki/) — hardware specifications
- [NESdev Forums](https://forums.nesdev.org/) — technical discussions
- [TASVideos accuracy tests](https://tasvideos.org/EmulatorResources/NESAccuracyTests)
- [Visual 6502](http://visual6502.org/) / [Visual 2C02](https://www.nesdev.org/wiki/Visual_2C02)
- [nes-test-roms (GitHub)](https://github.com/christopherpow/nes-test-roms) · [Blargg's test ROMs](https://www.nesdev.org/wiki/Emulator_tests)

---

**Source of truth:** [STATUS.md](STATUS.md) · **Release history:** [`../CHANGELOG.md`](../CHANGELOG.md)
